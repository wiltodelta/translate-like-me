use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tlm_platform::{Logger, PreferencesStore, ProcessRunSpec, run_process};

use crate::harness::resolution::HarnessResolution;
use crate::harness::streams::{Antigravity, ClaudeStream, CodexStream, GrokStream};
use crate::settings::{HarnessChoice, Provider};
use crate::translator::{FailureDetail, SignInDetector, Translator, TranslatorError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliInvocation {
    pub arguments: Vec<String>,
    pub input: String,
    pub format: Provider,
}

impl CliInvocation {
    pub fn envelope(system: &str, text: &str) -> String {
        format!("{system}\n\nInput: {text}\nOutput:")
    }

    pub fn build(provider: Provider, system: &str, text: &str, choice: &HarnessChoice) -> Option<Self> {
        match provider {
            Provider::Anthropic => Some(Self::claude(system, text, choice)),
            Provider::Openai => Some(Self::codex(system, text, choice)),
            Provider::Grok => Some(Self::grok(system, text, choice)),
            Provider::Antigravity => Some(Self::antigravity(system, text, choice)),
            Provider::Local => None,
        }
    }

    pub fn claude(system: &str, text: &str, choice: &HarnessChoice) -> Self {
        let mut args: Vec<String> = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--system-prompt",
            system,
            "--tools",
            "",
            "--strict-mcp-config",
            "--setting-sources",
            "",
            "--no-session-persistence",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        if let Some(ref model) = choice.model {
            args.push("--model".into());
            args.push(model.clone());
        }
        if let Some(ref effort) = choice.effort {
            args.push("--effort".into());
            args.push(effort.clone());
        }
        Self {
            arguments: args,
            input: text.to_string(),
            format: Provider::Anthropic,
        }
    }

    pub fn codex(system: &str, text: &str, choice: &HarnessChoice) -> Self {
        let mut args: Vec<String> = [
            "exec",
            "--json",
            "--skip-git-repo-check",
            "--ignore-user-config",
            "--ignore-rules",
            "--ephemeral",
            "-s",
            "read-only",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        for feature in [
            "shell_tool",
            "unified_exec",
            "browser_use",
            "browser_use_external",
            "computer_use",
            "image_generation",
            "apps",
            "view_image",
            "multi_agent",
            "plugins",
            "in_app_browser",
        ] {
            args.push("-c".into());
            args.push(format!("features.{feature}=false"));
        }
        if let Some(ref model) = choice.model {
            args.push("-m".into());
            args.push(model.clone());
        }
        if let Some(ref effort) = choice.effort {
            args.push("-c".into());
            args.push(format!("model_reasoning_effort={effort}"));
        }
        args.push("-".into());
        Self {
            arguments: args,
            input: Self::envelope(system, text),
            format: Provider::Openai,
        }
    }

    pub fn grok(system: &str, text: &str, choice: &HarnessChoice) -> Self {
        let mut args: Vec<String> = [
            "--prompt-file",
            "/dev/stdin",
            "--verbatim",
            "--output-format",
            "streaming-json",
            "--system-prompt-override",
            system,
            "--tools",
            "todo_write",
            "--disallowed-tools",
            "todo_write",
            "--no-subagents",
            "--max-turns",
            "1",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        if let Some(ref model) = choice.model {
            args.push("-m".into());
            args.push(model.clone());
        }
        if let Some(ref effort) = choice.effort {
            args.push("--reasoning-effort".into());
            args.push(effort.clone());
        }
        Self {
            arguments: args,
            input: Self::envelope(system, text),
            format: Provider::Grok,
        }
    }

    pub fn antigravity(system: &str, text: &str, choice: &HarnessChoice) -> Self {
        let mut args: Vec<String> = [
            "--agent",
            Antigravity::AGENT_NAME,
            "--disable-slash-commands",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "-p=",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        if let Some(ref model) = choice.model {
            args.push("--model".into());
            args.push(model.clone());
            if let Some(ref effort) = choice.effort {
                args.push("--effort".into());
                args.push(effort.clone());
            }
        }
        Self {
            arguments: args,
            input: Antigravity::stream_message(&Self::envelope(system, text)),
            format: Provider::Antigravity,
        }
    }

    pub fn run(
        &self,
        binary: &str,
        directory: Option<&Path>,
        cancel: Option<&AtomicBool>,
    ) -> Result<String, TranslatorError> {
        let agy_dir = if directory.is_none() && self.format == Provider::Antigravity {
            Some(
                Antigravity::workspace_in(&Antigravity::default_base())
                    .map_err(|message| TranslatorError::Failed { message })?,
            )
        } else {
            None
        };
        let working_dir = directory.or(agy_dir.as_deref());
        let env = Translator::tool_environment(&self.format.cli_environment());
        let is_ans: Option<tlm_platform::OutputAnsweredPredicate<'_>> = match self.format {
            Provider::Anthropic => Some(&ClaudeStream::is_answered),
            Provider::Openai => Some(&CodexStream::is_answered),
            Provider::Grok => Some(&GrokStream::is_answered),
            Provider::Antigravity | Provider::Local => None,
        };

        let output = run_process(ProcessRunSpec {
            binary,
            arguments: &self.arguments,
            input: Some(&self.input),
            environment: &env,
            directory: working_dir,
            timeout: Duration::from_secs(120),
            output_limit: 8 * 1024 * 1024,
            cancel,
            is_answered: is_ans,
        })
        .map_err(TranslatorError::from)?;

        let stream_failed = match self.format {
            Provider::Anthropic => ClaudeStream::failed(&output.stdout),
            Provider::Openai => CodexStream::failed(&output.stdout),
            Provider::Grok => GrokStream::failed(&output.stdout),
            Provider::Antigravity | Provider::Local => false,
        };

        if output.status != 0 || stream_failed {
            let plain = match self.format {
                Provider::Anthropic => ClaudeStream::plain(&output),
                Provider::Openai => CodexStream::plain(&output),
                Provider::Grok => GrokStream::plain(&output),
                Provider::Antigravity | Provider::Local => output,
            };
            return Err(FailureDetail::classify(&plain, Some(&self.input)));
        }

        let answer = if self.format == Provider::Antigravity {
            Antigravity::response_in_stream(&output.stdout)?
        } else {
            let extracted = match self.format {
                Provider::Anthropic => ClaudeStream::answer(&output.stdout),
                Provider::Openai => CodexStream::answer(&output.stdout),
                Provider::Grok => GrokStream::answer(&output.stdout),
                Provider::Antigravity | Provider::Local => None,
            };
            extracted.ok_or(TranslatorError::UnrecognizedFormat)?
        };

        Translator::cleaned(&answer)
    }
}

pub struct CliEngines;

impl CliEngines {
    pub fn run(
        system: &str,
        text: &str,
        provider: Provider,
        store: &dyn PreferencesStore,
        resolution_override: Option<HarnessResolution>,
        cancel: Option<&AtomicBool>,
    ) -> Result<String, TranslatorError> {
        let binary = Translator::resolve_binary_cancellable(provider.cli_binary_name(), cancel)?;
        let resolution = resolution_override.unwrap_or_else(|| HarnessResolution::current(provider, store));
        Logger::new("cli").info(&format!(
            "CLI {}, model source {}, effort source {}",
            provider.as_str(),
            resolution.model_source.as_str(),
            resolution.effort_source.as_str()
        ));
        let invocation =
            CliInvocation::build(provider, system, text, &resolution.choice).ok_or_else(|| {
                TranslatorError::Failed {
                    message: "Local provider has no CLI adapter".into(),
                }
            })?;
        match invocation.run(&binary, None, cancel) {
            Err(TranslatorError::Failed { ref message }) if SignInDetector::matches(message) => {
                Err(TranslatorError::NotSignedIn { provider })
            }
            other => other,
        }
    }
}
