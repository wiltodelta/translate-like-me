use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tlm_platform::{
    AudioInputRoute, AudioInputTransport, DictationInputBoost, DictationInputBoosting,
    DictationInputVolumeControl, DictationMuting, DictationOutputControl, DictationOutputMute,
    EXTERNAL_MIC_DATA_SOURCE, HotKeyEvent, HotKeyRegistrationSpec, HotKeyTargetKind, MemoryPreferences,
    NSEVENT_FLAG_COMMAND, NSEVENT_FLAG_CONTROL, NSEVENT_FLAG_FUNCTION, NSEVENT_FLAG_OPTION,
    NSEVENT_FLAG_SHIFT, NSEVENT_TYPE_SCROLL_WHEEL, OptionAction, OptionKeyGesture, PcmStreamFormat,
    PreferencesStore, copy_has_settled, forward_bridge_option_action, interrupted_copy_mark,
    load_and_resample_16k, query_focused_ax, reload_hotkeys, resolve_input_route_with, set_hotkey_dispatcher,
};

struct FakeOutputControl {
    state: Arc<Mutex<FakeOutputState>>,
}

struct FakeOutputState {
    device: u32,
    uid: String,
    muted: HashMap<u32, bool>,
    available: bool,
    settable: bool,
    writes: usize,
}

impl FakeOutputControl {
    fn new(device: u32, uid: &str, initially_muted: bool) -> (Box<Self>, Arc<Mutex<FakeOutputState>>) {
        let mut muted = HashMap::new();
        muted.insert(device, initially_muted);
        let state = Arc::new(Mutex::new(FakeOutputState {
            device,
            uid: uid.to_string(),
            muted,
            available: true,
            settable: true,
            writes: 0,
        }));
        (
            Box::new(Self {
                state: Arc::clone(&state),
            }),
            state,
        )
    }
}

impl DictationOutputControl for FakeOutputControl {
    fn default_output(&self) -> Option<u32> {
        Some(self.state.lock().unwrap().device)
    }
    fn is_muted(&self, device: u32) -> Option<bool> {
        let st = self.state.lock().unwrap();
        if st.available {
            st.muted.get(&device).copied()
        } else {
            None
        }
    }
    fn set_muted(&self, device: u32, muted: bool) -> bool {
        let mut st = self.state.lock().unwrap();
        if !st.available || !st.settable {
            return false;
        }
        st.writes += 1;
        st.muted.insert(device, muted);
        true
    }
    fn uid_of(&self, device: u32) -> Option<String> {
        let st = self.state.lock().unwrap();
        if device == st.device {
            Some(st.uid.clone())
        } else {
            None
        }
    }
    fn device_by_uid(&self, uid: &str) -> Option<u32> {
        let st = self.state.lock().unwrap();
        if st.available && uid == st.uid {
            Some(st.device)
        } else {
            None
        }
    }
}

#[test]
fn dictation_output_mute_handles_hold_already_muted_user_unmute_and_crash_recovery() {
    let speakers = 41u32;
    let (ctrl, state) = FakeOutputControl::new(speakers, "speakers-uid", false);
    let store: Arc<dyn PreferencesStore> = MemoryPreferences::new();
    let mut mute = DictationOutputMute::new(ctrl, Arc::clone(&store));

    mute.engage();
    assert_eq!(state.lock().unwrap().muted.get(&speakers), Some(&true));
    assert_eq!(
        store.get_string(DictationOutputMute::KEY).as_deref(),
        Some("speakers-uid")
    );
    mute.release();
    assert_eq!(state.lock().unwrap().muted.get(&speakers), Some(&false));
    assert!(store.get_string(DictationOutputMute::KEY).is_none());
    assert_eq!(state.lock().unwrap().writes, 2);

    let (ctrl_muted, state_muted) = FakeOutputControl::new(speakers, "speakers-uid", true);
    let store_muted: Arc<dyn PreferencesStore> = MemoryPreferences::new();
    let mut mute_already = DictationOutputMute::new(ctrl_muted, Arc::clone(&store_muted));
    mute_already.engage();
    mute_already.release();
    assert_eq!(state_muted.lock().unwrap().muted.get(&speakers), Some(&true));
    assert_eq!(state_muted.lock().unwrap().writes, 0);

    mute.engage();
    state.lock().unwrap().muted.insert(speakers, false);
    mute.release();
    assert_eq!(state.lock().unwrap().muted.get(&speakers), Some(&false));
    assert_eq!(state.lock().unwrap().writes, 3);

    mute.engage();
    {
        let mut st = state.lock().unwrap();
        st.device = 99;
        st.muted.insert(99, true);
        st.muted.insert(speakers, true);
    }
    let mut relaunched = DictationOutputMute::new(
        Box::new(FakeOutputControl {
            state: Arc::clone(&state),
        }),
        Arc::clone(&store),
    );
    relaunched.recover_interrupted();
    assert_eq!(state.lock().unwrap().muted.get(&99), Some(&false));
    assert_eq!(state.lock().unwrap().muted.get(&speakers), Some(&true));
    assert!(store.get_string(DictationOutputMute::KEY).is_none());
}

#[test]
fn audio_resampler_preserves_duration_phase_active_channel_and_amplitude() {
    for &rate in &[
        8_000.0, 16_000.0, 24_000.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0,
    ] {
        let path = write_test_wav(rate, 1, None, |f, _| {
            0.2 * (2.0 * std::f64::consts::PI * 437.0 * (f as f64) / rate).sin() as f32
        });
        let loaded = load_and_resample_16k(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.samples.len(), 20_000, "Rate {rate} Hz");
        assert!(loaded.samples.iter().all(|v| v.is_finite()));
    }

    let opp = write_test_wav(16_000.0, 2, None, |f, ch| {
        let s = 0.2 * (2.0 * std::f64::consts::PI * 437.0 * (f as f64) / 16_000.0).sin() as f32;
        if ch == 0 { s } else { -s }
    });
    let opp_samples = load_and_resample_16k(&opp).unwrap().samples;
    let _ = std::fs::remove_file(&opp);
    let energy =
        opp_samples.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / (opp_samples.len() as f64);
    assert!(energy > 0.01);

    let dc = write_test_wav(48_000.0, 3, None, |f, ch| match ch {
        0 => 0.0,
        1 => 0.4,
        _ => 0.2 * (2.0 * std::f64::consts::PI * 437.0 * (f as f64) / 48_000.0).sin() as f32,
    });
    let dc_samples = load_and_resample_16k(&dc).unwrap().samples;
    let _ = std::fs::remove_file(&dc);
    let mean = dc_samples.iter().map(|&v| v as f64).sum::<f64>() / (dc_samples.len() as f64);
    assert!(mean.abs() < 0.001);
    let peak = dc_samples[512..dc_samples.len() - 512]
        .iter()
        .fold(0.0f32, |a, &v| a.max(v.abs()));
    assert!((peak - 0.2).abs() < 0.003);

    let empty = write_test_wav(48_000.0, 1, Some(0), |_, _| 0.0);
    let empty_samples = load_and_resample_16k(&empty).unwrap().samples;
    let _ = std::fs::remove_file(&empty);
    assert!(empty_samples.is_empty());
}

fn write_test_wav(
    rate: f64,
    channels: u32,
    frames_opt: Option<usize>,
    mut sample_fn: impl FnMut(usize, usize) -> f32,
) -> std::path::PathBuf {
    use std::io::Write;
    let path = std::env::temp_dir().join(format!("tlm-resample-{}.wav", uuid::Uuid::new_v4()));
    let frames = frames_opt.unwrap_or((rate * 1.25) as usize);
    let fmt = PcmStreamFormat {
        sample_rate: rate,
        channels,
    };
    let ch = fmt.channels as u16;
    let rate_u32 = fmt.sample_rate.round() as u32;
    let bytes_per_frame = 4u32 * (ch as u32);
    let data_bytes = (frames as u32) * bytes_per_frame;
    let mut f = std::fs::File::create(&path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36u32 + data_bytes).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&3u16.to_le_bytes()).unwrap();
    f.write_all(&ch.to_le_bytes()).unwrap();
    f.write_all(&rate_u32.to_le_bytes()).unwrap();
    f.write_all(&(rate_u32 * bytes_per_frame).to_le_bytes()).unwrap();
    f.write_all(&(bytes_per_frame as u16).to_le_bytes()).unwrap();
    f.write_all(&32u16.to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&data_bytes.to_le_bytes()).unwrap();
    let mut buf = Vec::with_capacity(frames * (ch as usize) * 4);
    for frame in 0..frames {
        for c in 0..(ch as usize) {
            buf.extend_from_slice(&sample_fn(frame, c).to_le_bytes());
        }
    }
    f.write_all(&buf).unwrap();
    path
}

fn make_route(device: u32, uid: &str, transport: AudioInputTransport, rate: f64) -> AudioInputRoute {
    AudioInputRoute {
        device,
        uid: uid.to_string(),
        channels: 1,
        sample_rate: Some(rate),
        data_source: None,
        transport,
        follows_system: true,
    }
}

#[test]
fn option_key_gesture_and_bluetooth_route_bypass_invariants() {
    for key in [58u16, 61u16] {
        let mut g = OptionKeyGesture::new(key, 0);
        assert_eq!(
            g.flags_changed(key, NSEVENT_FLAG_OPTION),
            Some(OptionAction::Press)
        );
        assert_eq!(
            g.handle_event(NSEVENT_TYPE_SCROLL_WHEEL, 0, NSEVENT_FLAG_OPTION, 2),
            None
        );
        assert_eq!(
            g.handle_event(NSEVENT_TYPE_SCROLL_WHEEL, 0, NSEVENT_FLAG_OPTION, 0),
            Some(OptionAction::Cancel)
        );
        assert_eq!(g.flags_changed(key, 0), None);
        assert_eq!(
            g.flags_changed(key, NSEVENT_FLAG_OPTION),
            Some(OptionAction::Press)
        );
        assert_eq!(g.flags_changed(key, 0), Some(OptionAction::Release));
    }

    for (mod_key, flag) in [
        (55u16, NSEVENT_FLAG_COMMAND),
        (56, NSEVENT_FLAG_SHIFT),
        (59, NSEVENT_FLAG_CONTROL),
        (63, NSEVENT_FLAG_FUNCTION),
    ] {
        let mut g = OptionKeyGesture::new(61, 0);
        assert_eq!(
            g.flags_changed(61, NSEVENT_FLAG_OPTION),
            Some(OptionAction::Press)
        );
        assert_eq!(
            g.flags_changed(mod_key, flag | NSEVENT_FLAG_OPTION),
            Some(OptionAction::Cancel)
        );
        assert_eq!(g.flags_changed(61, 0), None);
        assert_eq!(
            g.flags_changed(61, NSEVENT_FLAG_OPTION),
            Some(OptionAction::Press)
        );
        assert_eq!(g.flags_changed(61, 0), Some(OptionAction::Release));
    }

    let mut held_at_init = OptionKeyGesture::new(61, NSEVENT_FLAG_OPTION);
    assert_eq!(held_at_init.flags_changed(61, NSEVENT_FLAG_OPTION), None);
    assert_eq!(held_at_init.flags_changed(61, 0), None);
    assert_eq!(
        held_at_init.flags_changed(61, NSEVENT_FLAG_OPTION),
        Some(OptionAction::Press)
    );

    let built_in = make_route(77, "built-in", AudioInputTransport::BuiltIn, 48_000.0);
    let usb = make_route(90, "usb", AudioInputTransport::Usb, 48_000.0);
    let airpods = make_route(95, "airpods", AudioInputTransport::Bluetooth, 24_000.0);
    let resolved =
        resolve_input_route_with(
            None,
            &|_| None,
            &|| Some(95),
            &|| vec![90, 77, 95],
            &|id| match id {
                77 => Some(built_in.clone()),
                90 => Some(usb.clone()),
                95 => Some(airpods.clone()),
                _ => None,
            },
        )
        .unwrap();
    assert_eq!(resolved.device, 77);
    assert!(!resolved.follows_system);
}

#[cfg(target_os = "macos")]
#[test]
fn focused_ax_query_deserializes_live_cshim_payload() {
    let pid = std::process::id() as i32;
    let raw = query_focused_ax(pid, std::time::Duration::from_millis(200), false)
        .expect("live Objective-C AX query must deserialize into RawFocusedAxQuery");
    assert_eq!(raw.pid, pid);
    assert!(!raw.rejected);
}

struct FakeInputVolumeState {
    device: u32,
    uid: String,
    volume: f32,
    writes: Vec<f32>,
}

struct FakeInputVolumeControl(Arc<Mutex<FakeInputVolumeState>>);

impl FakeInputVolumeControl {
    fn new(device: u32, uid: &str, volume: f32) -> (Box<Self>, Arc<Mutex<FakeInputVolumeState>>) {
        let state = Arc::new(Mutex::new(FakeInputVolumeState {
            device,
            uid: uid.to_string(),
            volume,
            writes: Vec::new(),
        }));
        (Box::new(Self(Arc::clone(&state))), state)
    }
}

impl DictationInputVolumeControl for FakeInputVolumeControl {
    fn input_volume(&self, device: u32) -> Option<f32> {
        let s = self.0.lock().unwrap();
        (s.device == device).then_some(s.volume)
    }

    fn set_input_volume(&self, device: u32, volume: f32) -> bool {
        let mut s = self.0.lock().unwrap();
        if s.device != device {
            return false;
        }
        s.volume = volume;
        s.writes.push(volume);
        true
    }

    fn device_by_uid(&self, uid: &str) -> Option<u32> {
        let s = self.0.lock().unwrap();
        (s.uid == uid).then_some(s.device)
    }
}

#[test]
fn dictation_input_boost_raises_quiet_builtin_respects_user_changes_and_recovers_after_crash() {
    let built_in = make_route(
        77,
        "BuiltInMicrophoneDevice",
        AudioInputTransport::BuiltIn,
        48_000.0,
    );

    // 1) Quiet built-in mic (27.5%) boosts to 55% and restores on release:
    let store: Arc<dyn PreferencesStore> = MemoryPreferences::new();
    let (ctrl, state) = FakeInputVolumeControl::new(77, "BuiltInMicrophoneDevice", 0.275);
    let mut boost = DictationInputBoost::new(ctrl, Arc::clone(&store));
    boost.engage(&built_in);
    assert!((state.lock().unwrap().volume - DictationInputBoost::TARGET_VOLUME).abs() < 1e-5);
    assert!(store.get_string(DictationInputBoost::KEY).is_some());
    boost.release();
    assert!((state.lock().unwrap().volume - 0.275).abs() < 1e-5);
    assert!(store.get_string(DictationInputBoost::KEY).is_none());

    // 2) Skips muted (0%), already loud (>=55%), Bluetooth, USB, and 3.5 mm external jack ('emic'):
    for (route, vol) in [
        (built_in.clone(), 0.0),
        (built_in.clone(), 0.60),
        (make_route(90, "usb", AudioInputTransport::Usb, 48_000.0), 0.20),
        (
            make_route(95, "airpods", AudioInputTransport::Bluetooth, 24_000.0),
            0.20,
        ),
        (
            AudioInputRoute {
                data_source: Some(EXTERNAL_MIC_DATA_SOURCE),
                ..built_in.clone()
            },
            0.20,
        ),
    ] {
        let s: Arc<dyn PreferencesStore> = MemoryPreferences::new();
        let (c, st) = FakeInputVolumeControl::new(route.device, &route.uid, vol);
        let mut b = DictationInputBoost::new(c, Arc::clone(&s));
        b.engage(&route);
        assert!(st.lock().unwrap().writes.is_empty());
        assert!(s.get_string(DictationInputBoost::KEY).is_none());
    }

    // 3) Respects manual user slider change during hold:
    let store_user: Arc<dyn PreferencesStore> = MemoryPreferences::new();
    let (ctrl_user, state_user) = FakeInputVolumeControl::new(77, "BuiltInMicrophoneDevice", 0.25);
    let mut boost_user = DictationInputBoost::new(ctrl_user, Arc::clone(&store_user));
    boost_user.engage(&built_in);
    state_user.lock().unwrap().volume = 0.80;
    boost_user.release();
    assert!((state_user.lock().unwrap().volume - 0.80).abs() < 1e-5);
    assert!(store_user.get_string(DictationInputBoost::KEY).is_none());

    // 4) Crash recovery on relaunch restores boosted volume:
    let store_crash: Arc<dyn PreferencesStore> = MemoryPreferences::new();
    let (ctrl_c1, state_c) = FakeInputVolumeControl::new(77, "BuiltInMicrophoneDevice", 0.275);
    let mut before_crash = DictationInputBoost::new(ctrl_c1, Arc::clone(&store_crash));
    before_crash.engage(&built_in);
    drop(before_crash);
    assert!((state_c.lock().unwrap().volume - DictationInputBoost::TARGET_VOLUME).abs() < 1e-5);
    let mut relaunched = DictationInputBoost::new(
        Box::new(FakeInputVolumeControl(Arc::clone(&state_c))),
        Arc::clone(&store_crash),
    );
    relaunched.recover_interrupted();
    assert!((state_c.lock().unwrap().volume - 0.275).abs() < 1e-5);
    assert!(store_crash.get_string(DictationInputBoost::KEY).is_none());
}

#[test]
fn reload_releases_a_dictation_hold_whose_bridge_monitor_is_gone() {
    let actions = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&actions);
    set_hotkey_dispatcher(Box::new(move |event| {
        if let HotKeyEvent::Dictation(action) = event {
            seen.lock().unwrap().push(action);
        }
    }));
    let bridge_hold = [HotKeyRegistrationSpec {
        key_code: 61,
        modifiers: 2048,
        is_option_only: true,
        event: HotKeyTargetKind::Dictation {
            use_bridge_option: true,
        },
    }];

    reload_hotkeys(&bridge_hold);
    forward_bridge_option_action(OptionAction::Press);
    reload_hotkeys(&[]);
    assert_eq!(
        *actions.lock().unwrap(),
        [OptionAction::Press, OptionAction::Release]
    );

    actions.lock().unwrap().clear();
    reload_hotkeys(&bridge_hold);
    forward_bridge_option_action(OptionAction::Press);
    forward_bridge_option_action(OptionAction::Release);
    reload_hotkeys(&[]);
    assert_eq!(
        *actions.lock().unwrap(),
        [OptionAction::Press, OptionAction::Release],
        "A finished hold is not released twice"
    );
}

#[test]
fn interrupted_copy_is_undone_unless_the_change_may_be_the_users() {
    assert_eq!(interrupted_copy_mark("pointer", 8, 8), Some(8));
    assert_eq!(interrupted_copy_mark("application", 8, 8), Some(8));
    assert_eq!(interrupted_copy_mark("keyboard", 8, 8), None);
    assert_eq!(interrupted_copy_mark("pointer", 8, 9), None);
}

#[test]
fn blank_copy_waits_for_the_app_to_finish_writing() {
    assert!(copy_has_settled(Some("text"), Duration::ZERO));
    assert!(!copy_has_settled(None, Duration::from_millis(40)));
    assert!(!copy_has_settled(Some(" "), Duration::from_millis(40)));
    assert!(copy_has_settled(None, Duration::from_millis(100)));
}
