use serde_json::{Value, json};
use tlm_core::edition::AppEdition;
use tlm_core::first_run::FirstRunRecommendations;
use tlm_core::languages::{LanguagePair, Languages};
use tlm_core::local_engine::preparation_system_prompts;
use tlm_core::models::{DictationModel, LocalModel, LocalModelFiles};
use tlm_core::rewrite::{Rewrite, RewritePreset};
use tlm_core::settings::{HarnessChoice, Provider, Settings};
use tlm_core::shortcut::{
    KeyCombo, carbon_modifiers_from_nsevent, fixed_key_label, is_option_only, menu_key_equivalent,
    modifier_glyph_prefix, nsevent_modifiers_from_carbon,
};
use tlm_core::translator::Translator;
use tlm_platform::{
    MacUserDefaults, MicrophoneDevice, PreferencesStore, app_bundle_identifier, physical_memory_bytes,
    standard_preferences,
};

fn store_for(params: &Value) -> std::sync::Arc<dyn PreferencesStore> {
    #[cfg(target_os = "macos")]
    {
        if let Some(ptr) = params.get("defaultsPtr").and_then(Value::as_u64)
            && ptr != 0
        {
            return std::sync::Arc::new(unsafe { MacUserDefaults::from_raw_defaults(ptr as usize) });
        }
        if let Some(suite) = params.get("suiteName").and_then(Value::as_str)
            && !suite.is_empty()
        {
            return std::sync::Arc::new(MacUserDefaults::with_suite(suite));
        }
    }
    let _ = params;
    standard_preferences()
}

fn parse_edition(params: &Value) -> AppEdition {
    let arg = params.get("edition").and_then(Value::as_str);
    let compiled_mas = params
        .get("compiledForAppStore")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    AppEdition::resolve(app_bundle_identifier().as_deref(), arg, compiled_mas)
}

pub(crate) fn dispatch(method: &str, params: &Value) -> Option<Result<Value, String>> {
    dispatch_inner(method, params).transpose()
}

fn dispatch_inner(method: &str, params: &Value) -> Result<Option<Value>, String> {
    let val = match method {
        "settings.bootstrap" => {
            let store = store_for(params);
            let preset_name = params
                .get("defaultPresetName")
                .and_then(Value::as_str)
                .unwrap_or("Improve Text");
            let mem = params
                .get("physicalMemory")
                .and_then(Value::as_u64)
                .unwrap_or_else(physical_memory_bytes);
            let suggestions = params
                .get("suggestions")
                .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok());
            FirstRunRecommendations::apply(&*store, suggestions.as_deref(), mem, preset_name);
            Settings::persist_language_pairs(&*store);
            Settings::move_style_into_pairs(&*store);
            let service =
                app_bundle_identifier().unwrap_or_else(|| "com.wiltodelta.translatelikeme".to_string());
            Settings::remove_api_keys(&*store, &service);
            Ok(json!({ "ok": true }))
        }
        "settings.firstRunApply" => {
            let store = store_for(params);
            let preset_name = params
                .get("defaultPresetName")
                .and_then(Value::as_str)
                .unwrap_or("Improve Text");
            let mem = params
                .get("physicalMemory")
                .and_then(Value::as_u64)
                .unwrap_or_else(physical_memory_bytes);
            let suggestions = params
                .get("suggestions")
                .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok());
            FirstRunRecommendations::apply(&*store, suggestions.as_deref(), mem, preset_name);
            Ok(json!({ "ok": true }))
        }
        "settings.moveStyleIntoPairs" => {
            let store = store_for(params);
            Settings::move_style_into_pairs(&*store);
            Ok(json!({ "ok": true }))
        }
        "settings.persistLanguagePairs" => {
            let store = store_for(params);
            Settings::persist_language_pairs(&*store);
            Ok(json!({ "ok": true }))
        }
        "settings.removeApiKeys" => {
            let store = store_for(params);
            let service = params
                .get("service")
                .and_then(Value::as_str)
                .map(String::from)
                .or_else(app_bundle_identifier)
                .unwrap_or_else(|| "com.wiltodelta.translatelikeme".to_string());
            Settings::remove_api_keys(&*store, &service);
            Ok(json!({ "ok": true }))
        }
        "settings.get" => handle_settings_get(params),
        "settings.set" => handle_settings_set(params),
        "settings.localFallback" => {
            let langs: Vec<String> = params
                .get("languages")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let mem = params
                .get("physicalMemory")
                .and_then(Value::as_u64)
                .unwrap_or_else(physical_memory_bytes);
            if params.get("useLiveStorage").and_then(Value::as_bool) == Some(true) {
                let model =
                    FirstRunRecommendations::available_local_fallback(&langs, &LocalModelFiles::live());
                Ok(json!({ "model": model }))
            } else {
                let storage = params.get("availableStorage").and_then(Value::as_i64);
                let installed = params.get("installed").and_then(Value::as_bool).unwrap_or(false);
                let model = FirstRunRecommendations::local_fallback(&langs, mem, storage, installed);
                Ok(json!({ "model": model }))
            }
        }
        "shortcut.info" => {
            let key_code = params.get("keyCode").and_then(Value::as_i64).unwrap_or(0) as i32;
            let modifiers = params.get("modifiers").and_then(Value::as_i64).unwrap_or(0) as i32;
            let combo = KeyCombo { key_code, modifiers };
            let menu = menu_key_equivalent(combo).map(|(k, f)| json!({ "key": k, "flags": f }));
            Ok(json!({
                "isOptionOnly": is_option_only(combo),
                "modifierPrefix": modifier_glyph_prefix(modifiers),
                "fixedKeyLabel": fixed_key_label(key_code),
                "nseventFlags": nsevent_modifiers_from_carbon(modifiers),
                "menuEquivalent": menu,
            }))
        }
        "shortcut.carbonModifiers" => {
            let flags = params.get("flags").and_then(Value::as_u64).unwrap_or(0);
            Ok(json!({ "modifiers": carbon_modifiers_from_nsevent(flags) }))
        }
        "languages.all" => Ok(serde_json::to_value(Languages::all()).map_err(|e| e.to_string())?),
        "languages.normalized" => {
            let code = params.get("code").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "code": Languages::normalized(code) }))
        }
        "languages.displayNameInLocale" => {
            let code = params.get("code").and_then(Value::as_str).unwrap_or("");
            let loc = params.get("locale").and_then(Value::as_str).unwrap_or("en");
            Ok(json!({ "displayName": Languages::display_name_in_locale(code, loc) }))
        }
        "languages.codeForPreferred" => {
            let ident = params.get("identifier").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "code": Languages::code_for_preferred(ident) }))
        }
        "languages.suggestions" => {
            if params.get("system").and_then(Value::as_bool) == Some(true) {
                Ok(json!({ "codes": Languages::system_suggestions() }))
            } else {
                let preferred: Vec<String> = params
                    .get("preferred")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let keyboards: Vec<String> = params
                    .get("keyboards")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                Ok(json!({ "codes": Languages::suggestions(&preferred, &keyboards) }))
            }
        }
        "languages.newPair" => {
            let existing: Vec<LanguagePair> = params
                .get("after")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let suggestions: Vec<String> = params
                .get("suggestions")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_else(Languages::system_suggestions);
            let pair = Languages::new_pair(&existing, &suggestions);
            serde_json::to_value(pair).map_err(|e| e.to_string())
        }
        "languages.setting" => {
            let pair: LanguagePair =
                serde_json::from_value(params.get("pair").cloned().ok_or("Missing pair")?)
                    .map_err(|e| e.to_string())?;
            let is_first = params.get("isFirst").and_then(Value::as_bool).unwrap_or(true);
            let code = params.get("code").and_then(Value::as_str).unwrap_or("");
            serde_json::to_value(Languages::setting(pair, is_first, code)).map_err(|e| e.to_string())
        }
        "rewrite.systemPrompt" => {
            let preset: RewritePreset =
                serde_json::from_value(params.get("preset").cloned().ok_or("Missing preset")?)
                    .map_err(|e| e.to_string())?;
            Ok(json!({ "prompt": Rewrite::system_prompt(&preset) }))
        }
        "translator.systemPrompt" => {
            let pair: LanguagePair =
                serde_json::from_value(params.get("pair").cloned().ok_or("Missing pair")?)
                    .map_err(|e| e.to_string())?;
            Ok(json!({ "prompt": Translator::system_prompt(&pair) }))
        }
        "translator.isEcho" => {
            let result = params.get("result").and_then(Value::as_str).unwrap_or("");
            let source = params.get("source").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "isEcho": Translator::is_echo(result, source) }))
        }
        "translator.cleaned" => {
            let raw = params.get("raw").and_then(Value::as_str).unwrap_or("");
            match Translator::cleaned(raw) {
                Ok(text) => Ok(json!({ "text": text })),
                Err(err) => Ok(json!({ "translatorError": err })),
            }
        }
        "translator.preparationSystems" => {
            let pairs: Vec<LanguagePair> = params
                .get("pairs")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let presets: Vec<RewritePreset> = params
                .get("presets")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            Ok(json!({ "systems": preparation_system_prompts(&pairs, &presets) }))
        }
        "shortcut.optionGesture" => {
            use tlm_platform::OptionKeyGesture;
            let op = params.get("op").and_then(Value::as_str).unwrap_or("init");
            match op {
                "init" => {
                    let key_code = params.get("keyCode").and_then(Value::as_u64).unwrap_or(58) as u16;
                    let flags = params.get("initialFlags").and_then(Value::as_u64).unwrap_or(0);
                    let state = OptionKeyGesture::new(key_code, flags);
                    Ok(json!({ "state": state }))
                }
                "flagsChanged" => {
                    let mut state: OptionKeyGesture =
                        serde_json::from_value(params.get("state").cloned().ok_or("Missing state")?)
                            .map_err(|e| e.to_string())?;
                    let key_code = params.get("keyCode").and_then(Value::as_u64).unwrap_or(0) as u16;
                    let flags = params.get("flags").and_then(Value::as_u64).unwrap_or(0);
                    let action = state.flags_changed(key_code, flags);
                    Ok(json!({ "state": state, "action": action }))
                }
                "cancel" => {
                    let mut state: OptionKeyGesture =
                        serde_json::from_value(params.get("state").cloned().ok_or("Missing state")?)
                            .map_err(|e| e.to_string())?;
                    let action = state.cancel();
                    Ok(json!({ "state": state, "action": action }))
                }
                "handleEvent" => {
                    let mut state: OptionKeyGesture =
                        serde_json::from_value(params.get("state").cloned().ok_or("Missing state")?)
                            .map_err(|e| e.to_string())?;
                    let ev_type = params.get("eventType").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let key_code = params.get("keyCode").and_then(Value::as_u64).unwrap_or(0) as u16;
                    let flags = params.get("flags").and_then(Value::as_u64).unwrap_or(0);
                    let momentum = params.get("momentumPhase").and_then(Value::as_u64).unwrap_or(0);
                    let action = state.handle_event(ev_type, key_code, flags, momentum);
                    Ok(json!({ "state": state, "action": action }))
                }
                _ => Err(format!("Unknown shortcut.optionGesture op: {op}")),
            }
        }
        _ => return Ok(None),
    };
    val.map(Some)
}

fn handle_settings_get(params: &Value) -> Result<Value, String> {
    let store = store_for(params);
    let edition = parse_edition(params);
    let field = params.get("field").and_then(Value::as_str).unwrap_or("all");
    match field {
        "provider" => Ok(json!(Settings::provider(&*store, edition))),
        "localModel" => {
            let mem = params
                .get("physicalMemory")
                .and_then(Value::as_u64)
                .unwrap_or_else(physical_memory_bytes);
            Ok(json!(Settings::local_model(&*store, mem)))
        }
        "dictationModel" => Ok(json!(Settings::dictation_model(&*store))),
        "dictationMicrophone" => Ok(json!(Settings::dictation_microphone(&*store))),
        "dictationEnabled" => Ok(json!(Settings::dictation_enabled(&*store))),
        "resultPolishingEnabled" => Ok(json!(Settings::result_polishing_enabled(&*store))),
        "dictationShortcut" => Ok(json!(Settings::dictation_shortcut(&*store, edition))),
        "dictationVocabulary" => Ok(json!(Settings::dictation_vocabulary(&*store))),
        "languagePairs" => Ok(json!(Settings::language_pairs(&*store))),
        "storedPairs" => Ok(json!(Settings::stored_pairs(&*store))),
        "initialPairs" => Ok(json!(Settings::initial_pairs(&*store))),
        "legacyPair" => Ok(json!(Settings::legacy_pair(&*store))),
        "rewritePresets" => Ok(json!(Settings::rewrite_presets(&*store))),
        "grokDefaultModel" => Ok(json!(Settings::grok_default_model(&*store))),
        "antigravityModels" => Ok(json!(Settings::antigravity_models(&*store))),
        "didCompleteFirstRun" => Ok(json!(Settings::did_complete_first_run(&*store))),
        "canRecommendProvider" => Ok(json!(Settings::can_recommend_provider(&*store))),
        "harnessPick" => {
            let p_raw = params
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("anthropic");
            let p = Provider::parse(p_raw).ok_or("Invalid provider")?;
            Ok(json!(Settings::harness_pick(&*store, p)))
        }
        _ => Err(format!("Unknown settings field: {field}")),
    }
}

fn handle_settings_set(params: &Value) -> Result<Value, String> {
    let store = store_for(params);
    let field = params
        .get("field")
        .and_then(Value::as_str)
        .ok_or("Missing field")?;
    let val = params.get("value").cloned().unwrap_or(Value::Null);
    match field {
        "provider" => {
            let p: Provider = serde_json::from_value(val).map_err(|e| e.to_string())?;
            Settings::set_provider(&*store, p);
        }
        "recommendedProvider" => {
            let p: Provider = serde_json::from_value(val).map_err(|e| e.to_string())?;
            Settings::store_recommended_provider(&*store, p);
        }
        "localModel" => {
            let m: LocalModel = serde_json::from_value(val).map_err(|e| e.to_string())?;
            Settings::set_local_model(&*store, m);
        }
        "dictationModel" => {
            let m: DictationModel = serde_json::from_value(val).map_err(|e| e.to_string())?;
            Settings::set_dictation_model(&*store, m);
        }
        "dictationMicrophone" => {
            let mic: Option<MicrophoneDevice> = serde_json::from_value(val).map_err(|e| e.to_string())?;
            Settings::set_dictation_microphone(&*store, mic.as_ref());
        }
        "dictationEnabled" => {
            let en = val.as_bool().unwrap_or(false);
            Settings::set_dictation_enabled(&*store, en);
        }
        "resultPolishingEnabled" => {
            Settings::set_result_polishing_enabled(&*store, val.as_bool().unwrap_or(false));
        }
        "dictationShortcut" => {
            let sc: Option<KeyCombo> = serde_json::from_value(val).map_err(|e| e.to_string())?;
            Settings::set_dictation_shortcut(&*store, sc);
        }
        "dictationVocabulary" => {
            let v = val.as_str().unwrap_or("");
            Settings::set_dictation_vocabulary(&*store, v);
        }
        "languagePairs" => {
            let pairs: Vec<LanguagePair> = serde_json::from_value(val).map_err(|e| e.to_string())?;
            Settings::store_pairs(&*store, &pairs);
        }
        "rewritePresets" => {
            let presets: Vec<RewritePreset> = serde_json::from_value(val).map_err(|e| e.to_string())?;
            Settings::set_rewrite_presets(&*store, &presets);
        }
        "grokDefaultModel" => {
            Settings::set_grok_default_model(&*store, val.as_str());
        }
        "antigravityModels" => {
            Settings::set_antigravity_models(&*store, val.as_str());
        }
        "didCompleteFirstRun" => {
            Settings::set_did_complete_first_run(&*store, val.as_bool().unwrap_or(false));
        }
        "harnessPick" => {
            let p_raw = params
                .get("provider")
                .and_then(Value::as_str)
                .ok_or("Missing provider")?;
            let p = Provider::parse(p_raw).ok_or("Invalid provider")?;
            let pick: HarnessChoice = serde_json::from_value(val).map_err(|e| e.to_string())?;
            Settings::set_harness_pick(&*store, p, &pick);
        }
        _ => return Err(format!("Unknown settings field: {field}")),
    }
    Ok(json!({ "ok": true }))
}
