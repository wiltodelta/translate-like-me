use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use tlm_platform::{ProcessOutput, application_support_dir};

use crate::translator::{LimitDetector, TranslatorError};

pub struct CliStream;

impl CliStream {
    pub fn error_message(event: &Map<String, Value>) -> Option<String> {
        event
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| {
                event
                    .get("error")
                    .and_then(Value::as_object)
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
            })
            .or_else(|| event.get("data").and_then(Value::as_str))
            .map(ToOwned::to_owned)
    }

    fn complete_prefix(stdout: &str) -> &str {
        if stdout.ends_with('\n') {
            stdout
        } else if let Some(last_nl) = stdout.rfind('\n') {
            &stdout[..last_nl]
        } else {
            ""
        }
    }

    pub fn events(stdout: &str) -> Vec<Map<String, Value>> {
        Self::complete_prefix(stdout)
            .lines()
            .filter_map(|line| match serde_json::from_str::<Value>(line).ok()? {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .collect()
    }

    pub fn is_answered_at(data: &[u8], final_type: &str, answer_fn: fn(&str) -> Option<String>) -> bool {
        if data.last() != Some(&b'\n') {
            return false;
        }
        let without_last = &data[..data.len() - 1];
        let line_start = without_last
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |idx| idx + 1);
        let last_line = &without_last[line_start..];
        let Ok(Value::Object(event)) = serde_json::from_slice::<Value>(last_line) else {
            return false;
        };
        if event.get("type").and_then(Value::as_str) != Some(final_type) {
            return false;
        }
        std::str::from_utf8(data).ok().and_then(answer_fn).is_some()
    }
}

pub struct ClaudeStream;

impl ClaudeStream {
    pub fn result_in(stdout: &str) -> Option<(String, bool)> {
        CliStream::complete_prefix(stdout).lines().rev().find_map(|line| {
            let Value::Object(ev) = serde_json::from_str::<Value>(line).ok()? else {
                return None;
            };
            if ev.get("type").and_then(Value::as_str) != Some("result") {
                return None;
            }
            let text = ev.get("result").and_then(Value::as_str).unwrap_or("").to_string();
            let is_err = ev.get("is_error").and_then(Value::as_bool).unwrap_or(true);
            Some((text, is_err))
        })
    }

    pub fn answer(stdout: &str) -> Option<String> {
        let (text, is_err) = Self::result_in(stdout)?;
        if is_err { None } else { Some(text) }
    }

    pub fn is_answered(data: &[u8]) -> bool {
        CliStream::is_answered_at(data, "result", Self::answer)
    }

    pub fn failed(stdout: &str) -> bool {
        Self::result_in(stdout).is_some_and(|(_, is_err)| is_err)
    }

    pub fn plain(output: &ProcessOutput) -> ProcessOutput {
        let stdout = Self::result_in(&output.stdout)
            .map(|(t, _)| t)
            .unwrap_or_else(|| output.stdout.clone());
        ProcessOutput {
            stdout,
            stderr: output.stderr.clone(),
            status: output.status,
        }
    }
}

pub struct CodexStream;

impl CodexStream {
    pub fn failed(stdout: &str) -> bool {
        // Codex reports a dropped connection as an error too, then retries: a completed turn
        // supersedes the errors before it.
        CliStream::events(stdout).iter().fold(false, |failed, e| {
            match e.get("type").and_then(Value::as_str) {
                Some("error" | "turn.failed") => true,
                Some("turn.completed") => false,
                _ => failed,
            }
        })
    }

    pub fn answer(stdout: &str) -> Option<String> {
        let events = CliStream::events(stdout);
        if !events
            .iter()
            .any(|e| e.get("type").and_then(Value::as_str) == Some("turn.completed"))
        {
            return None;
        }
        events
            .into_iter()
            .filter_map(|e| {
                if e.get("type").and_then(Value::as_str) != Some("item.completed") {
                    return None;
                }
                let item = e.get("item")?.as_object()?;
                if item.get("type").and_then(Value::as_str) != Some("agent_message") {
                    return None;
                }
                item.get("text").and_then(Value::as_str).map(ToOwned::to_owned)
            })
            .next_back()
    }

    pub fn error_lines(stdout: &str) -> String {
        let mut messages = Vec::new();
        for ev in CliStream::events(stdout) {
            if matches!(
                ev.get("type").and_then(Value::as_str),
                Some("error" | "turn.failed")
            ) && let Some(msg) = CliStream::error_message(&ev)
                && !messages.contains(&msg)
            {
                messages.push(msg);
            }
        }
        messages.into_iter().map(|m| format!("ERROR: {m}\n")).collect()
    }

    pub fn is_answered(data: &[u8]) -> bool {
        CliStream::is_answered_at(data, "turn.completed", Self::answer)
    }

    pub fn plain(output: &ProcessOutput) -> ProcessOutput {
        ProcessOutput {
            stdout: String::new(),
            stderr: format!("{}{}", Self::error_lines(&output.stdout), output.stderr),
            status: output.status,
        }
    }
}

pub struct GrokStream;

impl GrokStream {
    pub fn failed(stdout: &str) -> bool {
        CliStream::events(stdout)
            .into_iter()
            .any(|e| e.get("type").and_then(Value::as_str) == Some("error"))
    }

    pub fn answer(stdout: &str) -> Option<String> {
        let events = CliStream::events(stdout);
        if !events
            .iter()
            .any(|e| e.get("type").and_then(Value::as_str) == Some("end"))
        {
            return None;
        }
        Some(
            events
                .into_iter()
                .filter_map(|e| {
                    if e.get("type").and_then(Value::as_str) == Some("text") {
                        e.get("data").and_then(Value::as_str).map(ToOwned::to_owned)
                    } else {
                        None
                    }
                })
                .collect::<String>(),
        )
    }

    pub fn is_answered(data: &[u8]) -> bool {
        CliStream::is_answered_at(data, "end", Self::answer)
    }

    pub fn plain(output: &ProcessOutput) -> ProcessOutput {
        let errors: Vec<String> = CliStream::events(&output.stdout)
            .into_iter()
            .filter(|e| e.get("type").and_then(Value::as_str) == Some("error"))
            .filter_map(|e| CliStream::error_message(&e))
            .collect();
        ProcessOutput {
            stdout: Self::answer(&output.stdout).unwrap_or_default(),
            stderr: format!("{}\n{}", errors.join("\n"), output.stderr),
            status: output.status,
        }
    }
}

pub struct Antigravity;

impl Antigravity {
    pub const AGENT_NAME: &'static str = "translatelikeme";

    pub fn agent_definition() -> &'static str {
        "---\n\
name: translatelikeme\n\
description: Transforms the text in each message as the message's instructions say.\n\
mainAgent: true\n\
subagent: false\n\
excludeDefaultComponents: true\n\
inheritCustomizations: false\n\
inheritMcp: false\n\
tools: []\n\
---\n\
# translatelikeme\n\
\n\
You are a text transformation engine, not an assistant. Each message holds instructions followed by the input text. Follow those instructions and output only the result.\n"
    }

    pub fn default_base() -> PathBuf {
        application_support_dir("com.wiltodelta.translatelikeme").join("Antigravity")
    }

    pub fn workspace_in(base: &Path) -> Result<PathBuf, String> {
        let dir = base.join(".agents/agents").join(Self::AGENT_NAME);
        let file = dir.join("agent.md");
        let contents = Self::agent_definition().as_bytes();
        if std::fs::read(&file).ok().as_deref() != Some(contents) {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let tmp = dir.join(format!("agent.{}.tmp", uuid::Uuid::new_v4()));
            std::fs::write(&tmp, contents).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
        }
        Ok(base.to_path_buf())
    }

    pub fn stream_message(prompt: &str) -> String {
        let msg = json!({
            "event": "user",
            "message": {
                "role": "user",
                "content": prompt,
            }
        });
        format!("{msg}\n")
    }

    pub fn response_in_stream(output: &str) -> Result<String, TranslatorError> {
        let result = output
            .split('\n')
            .rev()
            .filter_map(|line| {
                let obj = serde_json::from_str::<Value>(line).ok()?;
                if obj.get("event").and_then(Value::as_str) != Some("result") {
                    return None;
                }
                obj.get("result")?.as_object().cloned()
            })
            .next();

        let Some(result) = result else {
            return Err(TranslatorError::AntigravityNoResult);
        };
        if result.get("status").and_then(Value::as_str) != Some("SUCCESS") {
            let error = result.get("error").and_then(Value::as_str).unwrap_or("");
            if let Some(limit) = LimitDetector::message(error) {
                return Err(TranslatorError::LimitReached { message: limit });
            }
            if error.is_empty() {
                return Err(TranslatorError::AntigravityEmptyError);
            }
            return Err(TranslatorError::Failed {
                message: error.to_string(),
            });
        }
        let response = result.get("response").and_then(Value::as_str).unwrap_or("");
        if response.starts_with("This request was blocked by") {
            let first_sentence = response
                .find('.')
                .map(|idx| &response[..=idx])
                .unwrap_or(response);
            return Err(TranslatorError::Failed {
                message: first_sentence.to_string(),
            });
        }
        Ok(response.to_string())
    }
}
