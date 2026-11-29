use std::collections::HashMap;

use serde_json::{Value, json};
use tlm_core::harness::defaults::HarnessDefaults;
use tlm_core::harness::models::{HarnessCatalog, HarnessModels};
use tlm_core::harness::resolution::HarnessResolution;
use tlm_core::harness::status::{EngineProbe, EngineStatus};
use tlm_core::models::LocalModel;
use tlm_core::settings::{HarnessChoice, Provider};
use tlm_core::translator::{JsonErrorMessage, LimitDetector, SignInDetector, Translator};
use tlm_platform::standard_preferences;

pub(crate) fn dispatch(method: &str, params: &Value) -> Option<Result<Value, String>> {
    dispatch_inner(method, params).transpose()
}

fn dispatch_inner(method: &str, params: &Value) -> Result<Option<Value>, String> {
    let val = match method {
        "provider.info" => {
            let raw = params
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("anthropic");
            let p = Provider::parse(raw).ok_or("Invalid provider")?;
            Ok(json!({
                "productName": p.product_name(),
                "usesCli": p.uses_cli(),
                "cliBinaryName": p.cli_binary_name(),
                "loginCommand": p.login_command(),
                "probeReportsModels": p.probe_reports_models(),
                "statusArguments": p.status_arguments(),
                "cliEnvironment": p.cli_environment(),
            }))
        }
        "provider.isSignedIn" => {
            let raw = params
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("anthropic");
            let p = Provider::parse(raw).ok_or("Invalid provider")?;
            let output = params.get("output").and_then(Value::as_str).unwrap_or("");
            let code = params.get("exitCode").and_then(Value::as_i64).unwrap_or(1) as i32;
            Ok(json!({ "signedIn": p.is_signed_in(output, code) }))
        }
        "translator.toolEnvironment" => {
            let extra: HashMap<String, String> = params
                .get("adding")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            Ok(json!({ "env": Translator::tool_environment(&extra) }))
        }
        "translator.resolveBinary" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            match Translator::resolve_binary(name) {
                Ok(path) => Ok(json!({ "path": path })),
                Err(err) => Ok(json!({ "error": err })),
            }
        }
        "harness.catalog" => {
            if params.get("claudeAliasesOnly").and_then(Value::as_bool) == Some(true) {
                return serde_json::to_value(HarnessModels::claude_aliases())
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
            let raw = params
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("anthropic");
            let p = Provider::parse(raw).ok_or("Invalid provider")?;
            let store = standard_preferences();
            serde_json::to_value(HarnessModels::catalog(p, &*store)).map_err(|e| e.to_string())
        }
        "harness.parseCatalog" => {
            let format = params.get("format").and_then(Value::as_str).unwrap_or("");
            let payload = params.get("payload").and_then(Value::as_str).unwrap_or("");
            let cat = match format {
                "claude" => HarnessModels::parse_claude(payload.as_bytes()),
                "codex" => Some(HarnessModels::parse_codex(payload.as_bytes())),
                "grok" => Some(HarnessModels::parse_grok(payload.as_bytes())),
                "antigravity" => Some(HarnessModels::parse_antigravity(payload)),
                _ => return Err(format!("Unknown catalog format: {format}")),
            };
            Ok(json!({ "catalog": cat }))
        }
        "harness.grokDefaultModel" => {
            let output = params.get("output").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "model": HarnessModels::grok_default_model(output) }))
        }
        "harness.defaults" => {
            if let Some(raw) = params.get("provider").and_then(Value::as_str) {
                let p = Provider::parse(raw).ok_or("Invalid provider")?;
                serde_json::to_value(HarnessDefaults::configured(p)).map_err(|e| e.to_string())
            } else if let Some(claude_json) = params.get("claudeSettings").and_then(Value::as_str) {
                serde_json::to_value(HarnessDefaults::parse_claude_settings(claude_json.as_bytes()))
                    .map_err(|e| e.to_string())
            } else if let Some(codex_toml) = params.get("codexToml").and_then(Value::as_str) {
                serde_json::to_value(HarnessDefaults::parse_codex_config(codex_toml))
                    .map_err(|e| e.to_string())
            } else {
                Err("Missing provider, claudeSettings, or codexToml".into())
            }
        }
        "harness.resolve" => {
            if let Some(raw) = params.get("currentForProvider").and_then(Value::as_str) {
                let p = Provider::parse(raw).ok_or("Invalid provider")?;
                let store = standard_preferences();
                return serde_json::to_value(HarnessResolution::current(p, &*store))
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
            let picked: HarnessChoice = params
                .get("picked")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let configured: HarnessChoice = params
                .get("configured")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let catalog: HarnessCatalog = params
                .get("catalog")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let req_model = params
                .get("requiresModelForEffort")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            serde_json::to_value(HarnessResolution::resolve(
                &picked,
                &configured,
                &catalog,
                req_model,
            ))
            .map_err(|e| e.to_string())
        }
        "harness.detectors" => {
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            Ok(json!({
                "limitMessage": LimitDetector::message(text),
                "jsonError": JsonErrorMessage::extract(text),
                "isSignInError": SignInDetector::matches(text),
            }))
        }
        "engine.localReadiness" => {
            let m_raw = params
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("gemma-4-12b");
            let m = LocalModel::parse(m_raw).ok_or("Invalid local model")?;
            let installed = params.get("installed").and_then(Value::as_bool).unwrap_or(false);
            let mem = params.get("physicalMemory").and_then(Value::as_u64).unwrap_or(0);
            Ok(json!({ "readiness": EngineStatus::local_readiness(m, installed, mem) }))
        }
        "engine.translationHealth" => {
            let resp = params.get("response").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "health": EngineProbe::translation_health(resp) }))
        }
        _ => return Ok(None),
    };
    val.map(Some)
}
