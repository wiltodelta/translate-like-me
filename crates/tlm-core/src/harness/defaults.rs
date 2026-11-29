use std::collections::HashMap;

use serde_json::Value;

use crate::harness::models::cli_home_file;
use crate::settings::{HarnessChoice, Provider};

pub struct HarnessDefaults;

impl HarnessDefaults {
    const CLAUDE_PROVIDER_KEYS: [&'static str; 3] = [
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
    ];

    pub fn configured(provider: Provider) -> HarnessChoice {
        match provider {
            Provider::Anthropic => Self::claude(),
            Provider::Openai => Self::codex(),
            Provider::Grok | Provider::Antigravity | Provider::Local => HarnessChoice::default(),
        }
    }

    pub fn claude() -> HarnessChoice {
        let Ok(data) = std::fs::read(cli_home_file("settings.json", "CLAUDE_CONFIG_DIR", ".claude")) else {
            return HarnessChoice::default();
        };
        Self::parse_claude_settings(&data)
    }

    pub fn parse_claude_settings(data: &[u8]) -> HarnessChoice {
        let Ok(json) = serde_json::from_slice::<Value>(data) else {
            return HarnessChoice::default();
        };
        let Some(obj) = json.as_object() else {
            return HarnessChoice::default();
        };
        let rerouted = obj
            .get("env")
            .and_then(Value::as_object)
            .is_some_and(|env| Self::CLAUDE_PROVIDER_KEYS.iter().any(|k| env.contains_key(*k)));
        let model = if rerouted {
            None
        } else {
            non_empty(obj.get("model").and_then(Value::as_str))
        };
        let effort = non_empty(obj.get("effortLevel").and_then(Value::as_str));
        HarnessChoice { model, effort }
    }

    pub fn codex() -> HarnessChoice {
        let Ok(text) = std::fs::read_to_string(cli_home_file("config.toml", "CODEX_HOME", ".codex")) else {
            return HarnessChoice::default();
        };
        Self::parse_codex_config(&text)
    }

    pub fn parse_codex_config(text: &str) -> HarnessChoice {
        let values = Self::top_level_toml_strings(text);
        let other_provider = values.get("model_provider").is_some_and(|p| p != "openai");
        let model = if other_provider {
            None
        } else {
            non_empty(values.get("model").map(String::as_str))
        };
        let effort = non_empty(values.get("model_reasoning_effort").map(String::as_str));
        HarnessChoice { model, effort }
    }

    pub fn top_level_toml_strings(text: &str) -> HashMap<String, String> {
        let mut values = HashMap::new();
        for line in text.split('\n') {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                break;
            }
            if trimmed.starts_with('#') {
                continue;
            }
            let Some(eq_idx) = trimmed.find('=') else {
                continue;
            };
            let key = trimmed[..eq_idx].trim();
            let raw = trimmed[eq_idx + 1..].trim();
            if raw.len() < 2 {
                continue;
            }
            let quote = raw.as_bytes()[0];
            if quote != b'"' && quote != b'\'' {
                continue;
            }
            if let Some(close_rel) = raw[1..].find(quote as char) {
                values.insert(key.to_string(), raw[1..1 + close_rel].to_string());
            }
        }
        values
    }
}

fn non_empty(s: Option<&str>) -> Option<String> {
    let s = s?;
    if s.is_empty() { None } else { Some(s.to_string()) }
}
