//! Host platform abstractions for Translate Like Me (macOS native services behind clean traits).

pub mod audio_devices;
pub mod audio_hal;
pub mod audio_input_boost;
pub mod audio_mute;
pub mod ax_selection;
pub mod bridge_client;
pub mod bridge_ipc;
pub mod cstr_util;
pub mod desktop;
pub mod hotkeys;
pub mod http;
pub mod locale_tis;
pub mod log;
pub mod option_gesture;
pub mod prefs;
pub mod process;

pub use audio_devices::{
    AudioInputRoute, AudioInputTransport, MicrophoneDevice, audio_device_by_uid, audio_device_name,
    audio_device_uid, default_input_device, default_output_device, list_available_microphones,
    mic_authorization_status, mic_is_authorized, read_audio_input_route, request_mic_permission,
    resolve_input_route_with, resolve_live_input_route, visible_audio_devices,
};
pub use audio_hal::{
    AuhalInputGraph, InputAudioGraph, LoadedResampledAudio, PcmStreamFormat, load_and_resample_16k,
};
pub use audio_input_boost::{
    CoreAudioInputVolumeControl, DictationInputBoost, DictationInputBoosting, DictationInputVolumeControl,
    EXTERNAL_MIC_DATA_SOURCE,
};
pub use audio_mute::{
    AudioInputWatching, CoreAudioOutputControl, DictationMuting, DictationOutputControl, DictationOutputMute,
    SystemAudioInputObserver,
};
pub use ax_selection::{
    PasteboardSnapshotHandle, PromisedPasteReceiptHandle, RawFocusedAxQuery, SelectionActivityHandle,
    app_bundle_id_for_pid, ax_is_trusted, copy_has_settled, copy_selection_live, focused_pid,
    frontmost_app_localized_name, interrupted_copy_mark, open_accessibility_settings,
    pasteboard_change_count, pasteboard_get_string, pasteboard_set_string, prompt_for_accessibility,
    query_focused_ax, resolve_paste_destination,
};
pub use bridge_client::UnixBridgeClient;
pub use bridge_ipc::{PeerSecurityPolicy, UnixBridgeServer, verify_unix_peer};
pub use desktop::{
    app_bundle_identifier, application_support_dir, available_storage_important, bundle_short_version,
    enclosing_app_bundle, group_container_dir, home_dir, launch_at_login_enabled, open_app_by_bundle_id,
    open_privacy_settings, open_url, physical_memory_bytes, set_launch_at_login, system_free_size,
};
pub use hotkeys::{
    HotKeyEvent, HotKeyRegistrationSpec, HotKeyTargetKind, forward_bridge_option_action, pause_hotkeys,
    reload_hotkeys, set_hotkey_dispatcher, set_hotkeys_paused,
};
pub use http::{DownloadFailure, DownloadResponseMeta, HttpDownloader, SystemHttpDownloader};
pub use locale_tis::{
    CanonicalTagInfo, KVK_ANSI_C, KVK_ANSI_V, PlatformLanguageEntry, ScalarProps, anchored_match_utf8_len,
    ascii_latin_lowercased, available_system_languages, canonical_and_maximal_tag, copy_key_code,
    english_language_name_for_code, interface_locale_identifier, key_code_typing, keyboard_languages,
    localized_language_display_name, nl_dominant_language, nl_leading_lexical_tag, paste_key_code,
    preferred_languages, strings_case_insensitive_equal, uchar_props,
};
pub use log::{LogLevel, Logger};
pub use option_gesture::{
    NSEVENT_FLAG_COMMAND, NSEVENT_FLAG_CONTROL, NSEVENT_FLAG_FUNCTION, NSEVENT_FLAG_OPTION,
    NSEVENT_FLAG_SHIFT, NSEVENT_TYPE_FLAGS_CHANGED, NSEVENT_TYPE_SCROLL_WHEEL, OptionAction,
    OptionHoldMonitor, OptionKeyGesture,
};
#[cfg(target_os = "macos")]
pub use prefs::MacUserDefaults;
pub use prefs::{MemoryPreferences, PreferencesStore, remove_legacy_keychain_keys, standard_preferences};
pub use process::{
    OutputAnsweredPredicate, ProcessFailure, ProcessOutput, ProcessRunSpec, clear_thread_signal_mask,
    is_executable_file, run_process, spawn_thread,
};
