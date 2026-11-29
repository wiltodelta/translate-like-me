use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tlm_platform::{PreferencesStore, home_dir};

use crate::settings::{Provider, Settings};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessEffort {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessModel {
    pub id: String,
    pub name: String,
    pub efforts: Option<Vec<HarnessEffort>>,
    pub alias: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessCatalog {
    pub models: Vec<HarnessModel>,
    #[serde(rename = "defaultModel")]
    pub default_model: Option<String>,
}

impl HarnessCatalog {
    pub fn find_model(&self, id: Option<&str>) -> Option<&HarnessModel> {
        let id = id?;
        let alias = id.to_lowercase();
        self.models.iter().find(|m| m.id == id).or_else(|| {
            self.models
                .iter()
                .find(|m| m.alias.as_deref() == Some(alias.as_str()))
        })
    }

    pub fn efforts_for(&self, model: Option<&str>) -> Option<Vec<HarnessEffort>> {
        self.find_model(model)?.efforts.clone()
    }
}

pub fn cli_home_file(name: &str, env_key: &str, dot_dir: &str) -> PathBuf {
    let base = std::env::var(env_key)
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(dot_dir));
    base.join(name)
}

pub struct HarnessModels;

impl HarnessModels {
    pub fn claude_aliases() -> HarnessCatalog {
        let models = [
            ("fable", "Fable"),
            ("opus", "Opus"),
            ("sonnet", "Sonnet"),
            ("haiku", "Haiku"),
        ]
        .into_iter()
        .map(|(id, name)| HarnessModel {
            id: id.into(),
            name: name.into(),
            efforts: None,
            alias: None,
        })
        .collect();
        HarnessCatalog {
            models,
            default_model: None,
        }
    }

    pub fn catalog(provider: Provider, store: &dyn PreferencesStore) -> HarnessCatalog {
        match provider {
            Provider::Anthropic => Self::newest_claude_catalog(&cli_home_file(
                "cache/model-catalog",
                "CLAUDE_CONFIG_DIR",
                ".claude",
            ))
            .and_then(|d| Self::parse_claude(&d))
            .unwrap_or_else(Self::claude_aliases),
            Provider::Openai => std::fs::read(cli_home_file("models_cache.json", "CODEX_HOME", ".codex"))
                .ok()
                .map(|d| Self::parse_codex(&d))
                .unwrap_or_default(),
            Provider::Grok => {
                let mut cat = std::fs::read(cli_home_file("models_cache.json", "GROK_HOME", ".grok"))
                    .ok()
                    .map(|d| Self::parse_grok(&d))
                    .unwrap_or_default();
                cat.default_model = Settings::grok_default_model(store);
                cat
            }
            Provider::Antigravity => Settings::antigravity_models(store)
                .map(|s| Self::parse_antigravity(&s))
                .unwrap_or_default(),
            Provider::Local => HarnessCatalog::default(),
        }
    }

    pub fn parse_claude(data: &[u8]) -> Option<HarnessCatalog> {
        let root: Value = serde_json::from_slice(data).ok()?;
        let catalog = root.get("catalog")?.as_object()?;
        let models_arr = catalog.get("config")?.get("models")?.as_array()?;
        if models_arr.is_empty() {
            return None;
        }
        let mut parsed = Vec::new();
        for item in models_arr {
            let Some(obj) = item.as_object() else { continue };
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            let name = obj.get("name").and_then(Value::as_str).unwrap_or(id).to_string();
            let options = obj
                .get("thinking")
                .and_then(|t| t.get("effort_options"))
                .and_then(Value::as_array);
            let efforts = Self::parse_efforts(options, "id", Some("name"));
            let alias = obj
                .get("short_name")
                .and_then(Value::as_str)
                .map(str::to_lowercase);
            parsed.push(HarnessModel {
                id: id.to_string(),
                name,
                efforts,
                alias,
            });
        }
        let default_model = catalog
            .get("state")
            .and_then(|s| s.get("model"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        Some(HarnessCatalog {
            models: parsed,
            default_model,
        })
    }

    pub fn parse_codex(data: &[u8]) -> HarnessCatalog {
        let Ok(root) = serde_json::from_slice::<Value>(data) else {
            return HarnessCatalog::default();
        };
        let Some(models_arr) = root.get("models").and_then(Value::as_array) else {
            return HarnessCatalog::default();
        };
        let mut visible: Vec<&serde_json::Map<String, Value>> = models_arr
            .iter()
            .filter_map(Value::as_object)
            .filter(|m| m.get("visibility").and_then(Value::as_str) != Some("hide"))
            .collect();
        visible.sort_by_key(|m| m.get("priority").and_then(Value::as_i64).unwrap_or(i64::MAX));

        let models = visible
            .into_iter()
            .filter_map(|m| {
                let slug = m.get("slug").and_then(Value::as_str)?;
                let name = m
                    .get("display_name")
                    .and_then(Value::as_str)
                    .unwrap_or(slug)
                    .to_string();
                let levels = m.get("supported_reasoning_levels").and_then(Value::as_array);
                Some(HarnessModel {
                    id: slug.to_string(),
                    name,
                    efforts: Self::parse_efforts(levels, "effort", None),
                    alias: None,
                })
            })
            .collect();
        HarnessCatalog {
            models,
            default_model: None,
        }
    }

    pub fn parse_grok(data: &[u8]) -> HarnessCatalog {
        let Ok(root) = serde_json::from_slice::<Value>(data) else {
            return HarnessCatalog::default();
        };
        let Some(models_map) = root.get("models").and_then(Value::as_object) else {
            return HarnessCatalog::default();
        };
        let mut models: Vec<HarnessModel> = models_map
            .values()
            .filter_map(|entry| {
                let info = entry.get("info")?.as_object()?;
                let id = info.get("id")?.as_str()?;
                if info.get("hidden").and_then(Value::as_bool) == Some(true) {
                    return None;
                }
                let name = info.get("name").and_then(Value::as_str).unwrap_or(id).to_string();
                let levels = info.get("reasoning_efforts").and_then(Value::as_array);
                Some(HarnessModel {
                    id: id.to_string(),
                    name,
                    efforts: Self::parse_efforts(levels, "value", Some("label")),
                    alias: None,
                })
            })
            .collect();
        models.sort_by(|a, b| numeric_cmp(&b.id, &a.id));
        HarnessCatalog {
            models,
            default_model: None,
        }
    }

    pub fn grok_default_model(output: &str) -> Option<String> {
        for line in output.split('\n') {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("Default model:") {
                let model = rest.trim();
                if !model.is_empty() {
                    return Some(model.to_string());
                }
            }
        }
        None
    }

    pub fn parse_antigravity(output: &str) -> HarnessCatalog {
        let mut models: Vec<HarnessModel> = Vec::new();
        for line in output.split('\n') {
            let mut parts = line.splitn(2, '\t');
            let Some(raw_id) = parts.next().map(str::trim) else {
                continue;
            };
            let Some(raw_name) = parts.next().map(str::trim) else {
                continue;
            };
            if raw_id.is_empty() || raw_id.contains(' ') {
                continue;
            }
            let mut id = raw_id.to_string();
            let mut name = if raw_name.is_empty() {
                raw_id.to_string()
            } else {
                raw_name.to_string()
            };
            let mut level: Option<HarnessEffort> = None;
            if name.ends_with(')')
                && let Some(open_pos) = name.rfind(" (")
            {
                let label = &name[open_pos + 2..name.len() - 1];
                let suffix = format!("-{}", label.to_lowercase());
                if id.ends_with(&suffix) && id.len() > suffix.len() {
                    level = Self::make_effort(&label.to_lowercase(), Some(label));
                    id.truncate(id.len() - suffix.len());
                    name.truncate(open_pos);
                }
            }
            if let Some(existing) = models.iter_mut().find(|m| m.id == id) {
                if let (Some(eff), Some(list)) = (level, existing.efforts.as_mut()) {
                    list.push(eff);
                }
            } else {
                models.push(HarnessModel {
                    id,
                    name,
                    efforts: Some(level.into_iter().collect()),
                    alias: None,
                });
            }
        }
        let order = ["low", "medium", "high", "xhigh", "max"];
        let rank = |id: &str| order.iter().position(|&o| o == id).unwrap_or(order.len());
        for m in &mut models {
            if let Some(ref mut list) = m.efforts {
                list.sort_by_key(|e| rank(&e.id));
            }
        }
        HarnessCatalog {
            models,
            default_model: None,
        }
    }

    fn make_effort(id: &str, name: Option<&str>) -> Option<HarnessEffort> {
        if id.is_empty() {
            return None;
        }
        let label = name
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| capitalize_ascii(id));
        Some(HarnessEffort {
            id: id.to_string(),
            name: label,
        })
    }

    fn parse_efforts(
        entries: Option<&Vec<Value>>,
        id_key: &str,
        name_key: Option<&str>,
    ) -> Option<Vec<HarnessEffort>> {
        let entries = entries?;
        let mut parsed = Vec::with_capacity(entries.len());
        for entry in entries {
            let obj = entry.as_object()?;
            let id = obj.get(id_key)?.as_str()?;
            let name = name_key.and_then(|k| obj.get(k)).and_then(Value::as_str);
            parsed.push(Self::make_effort(id, name)?);
        }
        Some(parsed)
    }

    pub fn newest_claude_catalog(dir: &Path) -> Option<Vec<u8>> {
        let entries = std::fs::read_dir(dir).ok()?;
        let newest = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with("-cc.json"))
            .max_by_key(|e| {
                e.metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
            })?;
        std::fs::read(newest.path()).ok()
    }
}

fn capitalize_ascii(s: &str) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = first.to_uppercase().to_string();
    out.push_str(&chars.as_str().to_lowercase());
    out
}

fn numeric_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();
    while ia.peek().is_some() && ib.peek().is_some() {
        if ia.peek().is_some_and(char::is_ascii_digit) && ib.peek().is_some_and(char::is_ascii_digit) {
            let mut na = 0u64;
            while let Some(&c) = ia.peek() {
                if !c.is_ascii_digit() {
                    break;
                }
                na = na.saturating_mul(10).saturating_add((c as u8 - b'0') as u64);
                ia.next();
            }
            let mut nb = 0u64;
            while let Some(&c) = ib.peek() {
                if !c.is_ascii_digit() {
                    break;
                }
                nb = nb.saturating_mul(10).saturating_add((c as u8 - b'0') as u64);
                ib.next();
            }
            let ord = na.cmp(&nb);
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            let ca = ia.next().unwrap();
            let cb = ib.next().unwrap();
            let ord = ca.cmp(&cb);
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
    }
    ia.count().cmp(&ib.count())
}
