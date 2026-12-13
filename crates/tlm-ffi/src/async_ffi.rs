use std::collections::HashMap;
use std::ffi::{CString, c_char};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};
use tlm_core::dictation::DictationVocabulary;
use tlm_core::harness::adapters::{CliEngines, CliInvocation};
use tlm_core::harness::status::EngineStatus;
use tlm_core::models::hub::HubClient;
use tlm_core::models::{DictationModel, DictationPrepareError, LocalModel, LocalModelFiles};
use tlm_core::selection::{LiveDictationAccess, PasteDelivery};
use tlm_core::settings::{HarnessChoice, Provider};
use tlm_core::translator::SignInDetector;
use tlm_platform::{request_mic_permission, spawn_thread, standard_preferences};

use crate::core_models::{dictation_files_from, local_files_from};

pub type TlmProgressFn = Option<extern "C" fn(usize, f64)>;
pub type TlmCompletionFn = Option<extern "C" fn(usize, *const c_char)>;

static NEXT_TASK_ID: AtomicU64 = AtomicU64::new(1);
static ACTIVE_TASKS: OnceLock<Mutex<HashMap<u64, Arc<AtomicBool>>>> = OnceLock::new();

fn tasks_map() -> &'static Mutex<HashMap<u64, Arc<AtomicBool>>> {
    ACTIVE_TASKS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn register_task() -> (u64, Arc<AtomicBool>) {
    let id = NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed);
    let flag = Arc::new(AtomicBool::new(false));
    tasks_map().lock().unwrap().insert(id, Arc::clone(&flag));
    (id, flag)
}

pub(crate) fn finish_task_and_reply(
    task_id: u64,
    ctx: usize,
    done_cb: TlmCompletionFn,
    payload: Result<Value, String>,
) {
    tasks_map().lock().unwrap().remove(&task_id);
    let envelope = match payload {
        Ok(ok) => json!({ "ok": ok }),
        Err(err) => json!({ "error": err }),
    };
    let s = serde_json::to_string(&envelope)
        .unwrap_or_else(|_| r#"{"error":"serialization failed"}"#.to_string());
    if let Some(cb) = done_cb
        && let Ok(cs) = CString::new(s)
    {
        cb(ctx, cs.as_ptr());
    }
}

pub(crate) fn cancel_task_by_id(task_id: u64) {
    if let Some(flag) = tasks_map().lock().unwrap().get(&task_id) {
        flag.store(true, Ordering::Release);
    }
}

pub(crate) fn spawn_guarded_reply<F>(task_id: u64, ctx: usize, done_cb: TlmCompletionFn, work: F)
where
    F: FnOnce() -> Result<Value, String> + Send + 'static,
{
    spawn_thread(move || {
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err("Internal async task panic".into()));
        finish_task_and_reply(task_id, ctx, done_cb, res);
    });
}

pub(crate) fn start_async_call(
    method_ptr: *const c_char,
    params_ptr: *const c_char,
    ctx: usize,
    progress_cb: TlmProgressFn,
    done_cb: TlmCompletionFn,
) -> u64 {
    let method = crate::handles_ffi::opt_cstr(method_ptr).unwrap_or_default();
    let params_opt = crate::handles_ffi::opt_cstr(params_ptr);
    let (task_id, cancel) = register_task();
    spawn_guarded_reply(task_id, ctx, done_cb, move || {
        let parsed = match params_opt.as_deref() {
            Some(raw) => {
                serde_json::from_str::<Value>(raw).map_err(|e| format!("Invalid params JSON: {e}"))?
            }
            None => json!({}),
        };
        run_async_method(&method, &parsed, &cancel, ctx, progress_cb)
    });
    task_id
}

fn run_async_method(
    method: &str,
    params: &Value,
    cancel: &AtomicBool,
    ctx: usize,
    progress_cb: TlmProgressFn,
) -> Result<Value, String> {
    let emit_progress = |frac: f64| {
        if let Some(cb) = progress_cb {
            cb(ctx, frac);
        }
    };
    match method {
        "cli.run" => {
            let p_raw = params
                .get("provider")
                .and_then(Value::as_str)
                .ok_or("Missing provider")?;
            let provider = Provider::parse(p_raw).ok_or("Invalid provider")?;
            let system = params.get("system").and_then(Value::as_str).unwrap_or("");
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            let dir = params.get("directory").and_then(Value::as_str).map(PathBuf::from);
            let res = if let Some(binary) = params.get("binary").and_then(Value::as_str) {
                let choice: HarnessChoice = params
                    .get("choice")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let inv = CliInvocation::build(provider, system, text, &choice)
                    .ok_or("Local provider has no CLI")?;
                inv.run(binary, dir.as_deref(), Some(cancel))
            } else {
                let store = standard_preferences();
                CliEngines::run(system, text, provider, &*store, None, Some(cancel))
            };
            let mapped = res.map_err(|err| match err {
                tlm_core::translator::TranslatorError::Failed { ref message }
                    if SignInDetector::matches(message) =>
                {
                    tlm_core::translator::TranslatorError::NotSignedIn { provider }
                }
                other => other,
            });
            match mapped {
                Ok(answer) => Ok(json!({ "text": answer })),
                Err(err) => Ok(json!({ "translatorError": err })),
            }
        }
        "engine.checkStatus" => {
            let p_raw = params
                .get("provider")
                .and_then(Value::as_str)
                .ok_or("Missing provider")?;
            let provider = Provider::parse(p_raw).ok_or("Invalid provider")?;
            let store = standard_preferences();
            let check = if let Some(binary) = params.get("binary").and_then(Value::as_str) {
                EngineStatus::readiness_with_binary(binary, provider, &*store, Some(cancel))
            } else {
                EngineStatus::check(provider, &*store, &LocalModelFiles::live(), Some(cancel))
            };
            Ok(json!({
                "readiness": check.readiness,
                "recordedModels": check.recorded_models,
            }))
        }
        "localModels.download" => {
            let m_raw = params
                .get("model")
                .and_then(Value::as_str)
                .ok_or("Missing model")?;
            let model = LocalModel::parse(m_raw).ok_or("Invalid local model")?;
            let files = local_files_from(params);
            let hub = HubClient::default();
            match files.download(model, &hub, Some(cancel), emit_progress) {
                Ok(()) => Ok(json!({ "ok": true })),
                Err(err) => Ok(json!({ "localModelError": err })),
            }
        }
        "dictationModels.prepareSnapshots" => {
            let m_raw = params.get("model").and_then(Value::as_str).unwrap_or("turbo");
            let model = DictationModel::parse(m_raw).ok_or("Invalid dictation model")?;
            let download = params.get("download").and_then(Value::as_bool).unwrap_or(true);
            let component = params.get("component").and_then(Value::as_str).unwrap_or("all");
            let files = dictation_files_from(params);
            let hub = HubClient::default();
            if component == "models" {
                return match files.prepare_models(model, download, &hub, Some(cancel), &emit_progress) {
                    Ok(root) => Ok(json!({ "root": root.to_string_lossy() })),
                    Err(err) => Ok(prepare_err_json(err)),
                };
            }
            if component == "detector" {
                return match files.prepare_speech_detector(download, &hub, Some(cancel), &emit_progress) {
                    Ok(det_root) => Ok(json!({ "detector": det_root.to_string_lossy() })),
                    Err(err) => Ok(prepare_err_json(err)),
                };
            }
            let storage_override = params.get("availableStorageOverride").and_then(Value::as_i64);
            let prepared = if component == "update" {
                files.stage_update(model, storage_override, &hub, Some(cancel), &emit_progress)
            } else {
                files.prepare_installed(
                    model,
                    download,
                    storage_override,
                    &hub,
                    Some(cancel),
                    &emit_progress,
                )
            };
            match prepared {
                Ok(paths) => Ok(json!({
                    "root": paths.root.to_string_lossy(),
                    "folder": paths.folder.to_string_lossy(),
                    "tokenizer": paths.tokenizer.map(|t| t.to_string_lossy().into_owned()),
                    "detector": paths.detector.to_string_lossy(),
                })),
                Err(err) => Ok(prepare_err_json(err)),
            }
        }
        "mic.requestPermission" => Ok(json!({ "granted": request_mic_permission() })),
        "paste.deliverDictationLive" => {
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            let paste_key = params.get("pasteKey").and_then(Value::as_u64).unwrap_or(9) as u16;
            let vocab_raw = params.get("vocabulary").and_then(Value::as_str).unwrap_or("");
            let vocab = DictationVocabulary::cached(vocab_raw);
            let langs: Vec<String> = params
                .get("languageIdentifiers")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let access = LiveDictationAccess { paste_key };
            match PasteDelivery::new(&access).insert_dictation(text, &vocab, &langs, Some(cancel)) {
                Ok(delivered) => Ok(json!({ "delivered": delivered })),
                Err(_) => Ok(json!({ "cancelled": true })),
            }
        }
        _ => Err(format!("Unknown async method: {method}")),
    }
}

fn prepare_err_json(err: DictationPrepareError) -> Value {
    match err {
        DictationPrepareError::Error(code) => json!({ "dictationError": code }),
        DictationPrepareError::DownloadFailed(detail) => json!({
            "dictationError": "downloadFailed",
            "dictationErrorDetail": detail,
        }),
    }
}
