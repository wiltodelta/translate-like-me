use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use tlm_core::models::{
    DictationModel, DictationModelFiles, FLUID_SPEECH_CODES, LocalModel, LocalModelFiles, QWEN_LANGUAGES,
};
use tlm_platform::{
    HotKeyRegistrationSpec, HotKeyTargetKind, available_storage_important, copy_key_code,
    forward_bridge_option_action, launch_at_login_enabled, list_available_microphones,
    open_accessibility_settings, open_privacy_settings, paste_key_code, pasteboard_get_string,
    pasteboard_set_string, pause_hotkeys, physical_memory_bytes, prompt_for_accessibility, reload_hotkeys,
    resolve_live_input_route, set_hotkeys_paused, set_launch_at_login,
};

pub(crate) fn local_files_from(params: &Value) -> LocalModelFiles {
    let storage_override = params.get("availableStorageOverride").and_then(Value::as_i64);
    if let Some(base) = params.get("base").and_then(Value::as_str) {
        let storage_fn: tlm_core::models::local_model::AvailableStorageFn = match storage_override {
            Some(ov) => Arc::new(move |_| Some(ov)),
            None => Arc::new(available_storage_important),
        };
        LocalModelFiles::new(PathBuf::from(base), storage_fn)
    } else if let Some(ov) = storage_override {
        LocalModelFiles::new(LocalModelFiles::live().base, Arc::new(move |_| Some(ov)))
    } else {
        LocalModelFiles::live()
    }
}

pub(crate) fn dictation_files_from(params: &Value) -> DictationModelFiles {
    if let Some(base) = params.get("base").and_then(Value::as_str) {
        DictationModelFiles::new(PathBuf::from(base))
    } else {
        DictationModelFiles::live()
    }
}

pub(crate) fn dispatch(method: &str, params: &Value) -> Option<Result<Value, String>> {
    dispatch_inner(method, params).transpose()
}

fn dispatch_inner(method: &str, params: &Value) -> Result<Option<Value>, String> {
    let val = match method {
        "localModels.info" => {
            let m_raw = params
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("gemma-4-12b");
            let m = LocalModel::parse(m_raw).ok_or("Invalid local model")?;
            let static_only = params.get("staticOnly").and_then(Value::as_bool) == Some(true);
            let mem = params
                .get("physicalMemory")
                .and_then(Value::as_u64)
                .unwrap_or_else(|| if static_only { 0 } else { physical_memory_bytes() });
            let repos: Vec<Value> = m
                .repositories()
                .into_iter()
                .map(|r| {
                    let files_json: Vec<Value> = r
                        .files
                        .into_iter()
                        .map(|(name, bytes)| json!({ "name": name, "bytes": bytes }))
                        .collect();
                    json!({
                        "repository": r.repository,
                        "revision": r.revision,
                        "files": files_json,
                    })
                })
                .collect();
            let (installed, remaining, root_str, drafter_str) = if static_only {
                (false, m.download_bytes(), String::new(), None)
            } else {
                let files = local_files_from(params);
                (
                    files.is_installed(m),
                    files.remaining_bytes(m),
                    files.root_for(m).to_string_lossy().into_owned(),
                    files
                        .drafter_root_for(m)
                        .map(|p| p.to_string_lossy().into_owned()),
                )
            };
            Ok(json!({
                "title": m.title(),
                "repository": m.repository(),
                "revision": m.revision(),
                "downloadBytes": m.download_bytes(),
                "loadsThroughVlm": m.loads_through_vlm(),
                "minimumMemory": m.minimum_memory(),
                "installedMinimumMemory": LocalModelFiles::installed_minimum_memory(m, std::path::Path::new(&root_str)),
                "installedUsesLegacyQwen": !static_only
                    && installed
                    && LocalModelFiles::installed_uses_legacy_qwen(m, std::path::Path::new(&root_str)),
                "fits": m.fits(mem),
                "maskedTokens": m.masked_tokens(),
                "stopTokens": m.stop_tokens(),
                "isInstalled": installed,
                "remainingBytes": remaining,
                "root": root_str,
                "drafterRoot": drafter_str,
                "repositories": repos,
                "verifiedRevisions": LocalModelFiles::verified_revisions(m),
            }))
        }
        "localModels.default" => {
            let mem = params
                .get("physicalMemory")
                .and_then(Value::as_u64)
                .unwrap_or_else(physical_memory_bytes);
            Ok(json!({ "model": LocalModel::default_model(mem) }))
        }
        "localModels.prompt" => {
            let m_raw = params
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("gemma-4-12b");
            let m = LocalModel::parse(m_raw).ok_or("Invalid local model")?;
            let system = params.get("system").and_then(Value::as_str).unwrap_or("");
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            let legacy_qwen = params.get("legacyQwen").and_then(Value::as_bool).unwrap_or(false);
            Ok(json!({
                "prompt": m.prompt_for(system, text, legacy_qwen),
                "head": m.prompt_head_for(system, legacy_qwen),
                "maxTokens": LocalModel::max_tokens(text.chars().count()),
            }))
        }
        "localModels.removeControlTokens" => {
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "text": LocalModel::removing_control_tokens(text) }))
        }
        "localModels.update" | "localModels.activate" | "localModels.cleanUp" => {
            let model = params
                .get("model")
                .and_then(Value::as_str)
                .and_then(LocalModel::parse)
                .ok_or("Invalid local model")?;
            let files = local_files_from(params);
            match method {
                "localModels.activate" => {
                    files.activate_model(model)?;
                    Ok(json!({"ok": true}))
                }
                "localModels.cleanUp" => {
                    files.clean_up_model(model)?;
                    Ok(json!({"ok": true}))
                }
                _ => {
                    let staged = files.staged_model_roots(model);
                    Ok(json!({
                        "pending": files.model_update_pending(model),
                        "stagedRoot": staged.as_ref().map(|part| &part.0),
                        "stagedDrafter": staged.as_ref().and_then(|part| part.1.as_ref()),
                    }))
                }
            }
        }
        "localModels.remove" => {
            let m_raw = params
                .get("model")
                .and_then(Value::as_str)
                .ok_or("Missing model")?;
            let m = LocalModel::parse(m_raw).ok_or("Invalid local model")?;
            let files = local_files_from(params);
            files.remove(m)?;
            Ok(json!({ "ok": true }))
        }
        "dictationModels.updatePending"
        | "dictationModels.activateUpdate"
        | "dictationModels.cleanUpUpdate" => {
            let model = params
                .get("model")
                .and_then(Value::as_str)
                .and_then(DictationModel::parse)
                .ok_or("Invalid dictation model")?;
            let files = dictation_files_from(params);
            match method {
                "dictationModels.activateUpdate" => {
                    files.activate_update(model)?;
                    Ok(json!({"ok": true}))
                }
                "dictationModels.cleanUpUpdate" => {
                    files.clean_up_update(model)?;
                    Ok(json!({"ok": true}))
                }
                _ => Ok(json!({"pending": files.update_pending(model)})),
            }
        }
        "dictationModels.info" => {
            let m_raw = params.get("model").and_then(Value::as_str).unwrap_or("turbo");
            let m = DictationModel::parse(m_raw).ok_or("Invalid dictation model")?;
            let static_only = params.get("staticOnly").and_then(Value::as_bool) == Some(true);
            let (downloaded, root_str, folder_str, tok_root_str, det_root_str) = if static_only {
                (false, String::new(), String::new(), None, String::new())
            } else {
                let files = dictation_files_from(params);
                if let Some(paths) = files.installed_paths(m) {
                    (
                        true,
                        paths.root.to_string_lossy().into_owned(),
                        paths.folder.to_string_lossy().into_owned(),
                        paths.tokenizer.map(|p| p.to_string_lossy().into_owned()),
                        paths
                            .detector
                            .parent()
                            .unwrap_or(&paths.detector)
                            .to_string_lossy()
                            .into_owned(),
                    )
                } else {
                    (
                        files.is_downloaded(m),
                        files.root_for(m).to_string_lossy().into_owned(),
                        files.folder_for(m).to_string_lossy().into_owned(),
                        files.tokenizer_root(m).map(|p| p.to_string_lossy().into_owned()),
                        files.detector_root().to_string_lossy().into_owned(),
                    )
                }
            };
            Ok(json!({
                "title": m.title(),
                "repository": m.repository(),
                "revision": m.revision(),
                "variant": m.variant(),
                "requiredFiles": m.required_files(),
                "isDownloaded": downloaded,
                "root": root_str,
                "folder": folder_str,
                "tokenizerRoot": tok_root_str,
                "tokenizer": m.tokenizer().map(|t| json!({
                    "repository": t.repository,
                    "revision": t.revision,
                })),
                "detectorRoot": det_root_str,
                "detectorModel": DictationModel::DETECTOR_MODEL,
                "detectorRepository": DictationModel::DETECTOR_REPO,
                "detectorRevision": DictationModel::DETECTOR_REVISION,
                "fluidSpeechCodes": FLUID_SPEECH_CODES,
                "qwenLanguages": QWEN_LANGUAGES,
            }))
        }
        "dictationModels.unsupported" => {
            let m_raw = params.get("model").and_then(Value::as_str).unwrap_or("turbo");
            let m = DictationModel::parse(m_raw).ok_or("Invalid dictation model")?;
            let idents: Vec<String> = params
                .get("identifiers")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            Ok(json!({ "unsupported": m.unsupported(&idents) }))
        }
        "dictationModels.covering" => {
            let pref_raw = params
                .get("preferring")
                .and_then(Value::as_str)
                .unwrap_or("fluid-speech-pro");
            let pref = DictationModel::parse(pref_raw).unwrap_or(DictationModel::FluidSpeechPro);
            let idents: Vec<String> = params
                .get("identifiers")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            Ok(json!({ "model": DictationModel::covering(&idents, pref) }))
        }
        "dictationModels.remove" => {
            let m_raw = params
                .get("model")
                .and_then(Value::as_str)
                .ok_or("Missing model")?;
            let m = DictationModel::parse(m_raw).ok_or("Invalid dictation model")?;
            let files = dictation_files_from(params);
            files.remove(m)?;
            Ok(json!({ "ok": true }))
        }
        "platform.promptAccessibility" => {
            prompt_for_accessibility();
            Ok(json!({ "ok": true }))
        }
        "platform.openAccessibilitySettings" => {
            open_accessibility_settings();
            Ok(json!({ "ok": true }))
        }
        "platform.openPrivacySettings" => {
            let pane = params
                .get("pane")
                .and_then(Value::as_str)
                .unwrap_or("Accessibility");
            open_privacy_settings(pane);
            Ok(json!({ "ok": true }))
        }
        "platform.loginItem" => {
            if let Some(enabled) = params.get("setEnabled").and_then(Value::as_bool) {
                let requires_approval = set_launch_at_login(enabled)?;
                Ok(json!({
                    "enabled": launch_at_login_enabled(),
                    "requiresApproval": requires_approval,
                }))
            } else {
                Ok(json!({ "enabled": launch_at_login_enabled() }))
            }
        }
        "platform.clipboard" => {
            if let Some(text) = params.get("setText").and_then(Value::as_str) {
                pasteboard_set_string(text);
                Ok(json!({ "ok": true }))
            } else {
                Ok(json!({ "text": pasteboard_get_string() }))
            }
        }
        "platform.keyCodes" => {
            let only_paste = params.get("onlyPaste").and_then(Value::as_bool) == Some(true);
            Ok(json!({
                "copyKey": if only_paste { 8 } else { copy_key_code() },
                "pasteKey": paste_key_code(),
            }))
        }
        "platform.microphones" => {
            let (available, automatic_name) = list_available_microphones();
            Ok(json!({
                "available": available,
                "automaticName": automatic_name,
            }))
        }
        "platform.micResolve" => {
            let pref = params.get("preferred").and_then(Value::as_str);
            let route = resolve_live_input_route(pref);
            Ok(json!({ "device": route.map(|r| r.device) }))
        }
        "platform.hotkeysReload" => handle_hotkeys_reload(params),
        "platform.hotkeysPause" => {
            let paused = params.get("paused").and_then(Value::as_bool).unwrap_or(true);
            if paused {
                let bridge_opt = pause_hotkeys();
                Ok(json!({
                    "active": bridge_opt.is_some(),
                    "keyCode": bridge_opt.flatten()
                }))
            } else {
                set_hotkeys_paused(false);
                Ok(json!({ "ok": true }))
            }
        }
        "platform.hotkeysForwardBridgeOption" => {
            let code = params.get("action").and_then(Value::as_i64).unwrap_or(0);
            let act = match code {
                0 => tlm_platform::OptionAction::Press,
                1 => tlm_platform::OptionAction::Release,
                _ => tlm_platform::OptionAction::Cancel,
            };
            forward_bridge_option_action(act);
            Ok(json!({ "ok": true }))
        }
        _ => return Ok(None),
    };
    val.map(Some)
}

fn handle_hotkeys_reload(params: &Value) -> Result<Value, String> {
    let Some(items) = params.get("specs").and_then(Value::as_array) else {
        return Err("Missing specs array".into());
    };
    let mut specs = Vec::with_capacity(items.len());
    for item in items {
        let key_code = item.get("keyCode").and_then(Value::as_u64).unwrap_or(0) as u32;
        let modifiers = item.get("modifiers").and_then(Value::as_u64).unwrap_or(0) as u32;
        let is_opt = item.get("isOptionOnly").and_then(Value::as_bool).unwrap_or(false);
        let kind_str = item.get("kind").and_then(Value::as_str).unwrap_or("");
        let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let use_bridge = item
            .get("useBridgeOption")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let event = match kind_str {
            "dictation" => HotKeyTargetKind::Dictation {
                use_bridge_option: use_bridge,
            },
            "pair" => HotKeyTargetKind::Pair(id),
            "preset" => HotKeyTargetKind::Preset(id),
            _ => continue,
        };
        specs.push(HotKeyRegistrationSpec {
            key_code,
            modifiers,
            is_option_only: is_opt,
            event,
        });
    }
    let bridge_update = reload_hotkeys(&specs);
    let update_json = match bridge_update {
        None => Value::Null,
        Some(None) => json!({ "active": true, "keyCode": Value::Null }),
        Some(Some(k)) => json!({ "active": true, "keyCode": k }),
    };
    Ok(json!({ "bridgeOptionUpdate": update_json }))
}
