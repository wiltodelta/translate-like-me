use std::os::unix::fs::PermissionsExt;

use serde_json::Value;
use tlm_core::harness::{Antigravity, ClaudeStream, CliInvocation, CodexStream, GrokStream, HarnessModels};
use tlm_core::settings::{HarnessChoice, Provider};
use tlm_core::translator::{FailureDetail, JsonErrorMessage, LimitDetector, SignInDetector, TranslatorError};
use tlm_platform::ProcessOutput;

fn lines(events: &[&str]) -> String {
    events.iter().map(|e| format!("{e}\n")).collect()
}

#[test]
fn cli_streams_parse_answers_partial_lines_and_errors() {
    let claude_init = r#"{"type":"system","subtype":"init","model":"claude-opus-5-5"}"#;
    let claude_ok = r#"{"type":"result","subtype":"success","is_error":false,"result":"Hi, let's talk."}"#;
    let claude_err = r#"{"type":"result","subtype":"success","is_error":true,"result":"There's an issue with the selected model."}"#;

    assert_eq!(
        ClaudeStream::answer(&lines(&[claude_init, claude_ok])).as_deref(),
        Some("Hi, let's talk.")
    );
    assert_eq!(
        ClaudeStream::result_in(&lines(&[claude_init, claude_err])),
        Some(("There's an issue with the selected model.".into(), true))
    );
    assert_eq!(ClaudeStream::answer(&lines(&[claude_init, claude_err])), None);
    assert_eq!(ClaudeStream::answer(&lines(&[claude_init])), None);
    assert_eq!(ClaudeStream::answer(&format!("{claude_init}\n{claude_ok}")), None);
    assert!(!ClaudeStream::is_answered(lines(&[claude_init]).as_bytes()));
    assert!(ClaudeStream::is_answered(
        lines(&[claude_init, claude_ok]).as_bytes()
    ));
    assert!(!ClaudeStream::is_answered(
        format!("{claude_init}\n{claude_ok}").as_bytes()
    ));
    assert!(!ClaudeStream::is_answered(
        lines(&[claude_init, claude_err]).as_bytes()
    ));

    let codex_started = r#"{"type":"turn.started"}"#;
    let codex_msg = r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"Hi."}}"#;
    let codex_done = r#"{"type":"turn.completed","usage":{"input_tokens":28997,"output_tokens":6}}"#;
    assert_eq!(CodexStream::answer(&lines(&[codex_started, codex_msg])), None);
    assert_eq!(
        CodexStream::answer(&lines(&[codex_started, codex_msg, codex_done])).as_deref(),
        Some("Hi.")
    );
    let codex_warn =
        r#"{"type":"item.completed","item":{"id":"item_0","type":"error","message":"Model metadata"}}"#;
    let codex_err = r#"{"type":"error","message":"{\"type\":\"error\",\"status\":400}"}"#;
    let codex_failed = r#"{"type":"turn.failed","error":{"message":"{\"type\":\"error\",\"status\":400}"}}"#;
    let codex_err_out = lines(&[codex_warn, codex_err, codex_failed]);
    assert_eq!(CodexStream::answer(&codex_err_out), None);
    assert_eq!(
        CodexStream::error_lines(&codex_err_out),
        "ERROR: {\"type\":\"error\",\"status\":400}\n"
    );

    assert!(CodexStream::failed(&codex_err_out));
    let codex_retry = r#"{"type":"error","message":"Reconnecting... 1/5"}"#;
    assert!(
        !CodexStream::failed(&lines(&[codex_started, codex_retry, codex_msg, codex_done])),
        "A retried connection that completed is not a failure"
    );
    assert!(CodexStream::failed(&lines(&[codex_started, codex_retry])));

    let grok_thought = r#"{"type":"thought","data":"Translating."}"#;
    let grok_first = r#"{"type":"text","data":"Hi"}"#;
    let grok_second = r#"{"type":"text","data":"."}"#;
    let grok_end = r#"{"type":"end","stopReason":"end_turn"}"#;
    assert_eq!(
        GrokStream::answer(&lines(&[grok_thought, grok_first, grok_second])),
        None
    );
    assert_eq!(
        GrokStream::answer(&lines(&[grok_thought, grok_first, grok_second, grok_end])).as_deref(),
        Some("Hi.")
    );
    assert!(GrokStream::is_answered(lines(&[grok_first, grok_end]).as_bytes()));
}

#[test]
fn sign_in_limit_json_error_and_echo_stripping_invariants() {
    let grok_out = "Error: Not signed in. To authenticate without a browser, run:\ngrok login --device-code";
    assert!(SignInDetector::matches(grok_out));
    assert!(SignInDetector::matches("You are not authenticated."));
    assert!(SignInDetector::matches("Error: Not logged in"));
    assert!(!SignInDetector::matches("API Error: 529 Overloaded."));

    let claude_weekly = "You've hit your weekly limit · resets Aug 19 at 10pm (America/Los_Angeles)";
    assert_eq!(
        LimitDetector::message(claude_weekly).as_deref(),
        Some(claude_weekly)
    );

    let codex_usage = "You've hit your usage limit. Visit https://chatgpt.com/codex/settings/usage \
to purchase more credits or try again at Aug 19th, 2026 8:29 PM.";
    let codex_stderr = format!(
        "OpenAI Codex v0.147.0\n--------\nuser\nTranslate to Russian: hi\nERROR: {codex_usage}\nERROR: {codex_usage}"
    );
    assert_eq!(
        FailureDetail::summary(&codex_stderr, "", 300).as_deref(),
        Some(codex_usage)
    );
    assert_eq!(
        LimitDetector::message(&codex_stderr).as_deref(),
        Some(codex_usage)
    );
    assert_eq!(
        LimitDetector::message("The plan includes unlimited translations"),
        None
    );

    let repeated_json = "codex\nERROR: {\"type\":\"error\",\"status\":400,\"error\":{\"type\":\"invalid_request_error\",\"message\":\"Model not supported.\"}}\n";
    assert_eq!(
        JsonErrorMessage::extract(repeated_json).as_deref(),
        Some("Model not supported.")
    );
    assert_eq!(
        JsonErrorMessage::extract("Error: {\n \"error\": {\"message\": \"bad {brace} inside\"}\n}")
            .as_deref(),
        Some("bad {brace} inside")
    );
    assert_eq!(
        JsonErrorMessage::extract("note {not json} then {\"message\":\"real\"}").as_deref(),
        Some("real")
    );
    assert_eq!(JsonErrorMessage::extract("{not json"), None);

    for selection in [
        r#"{"message":"selected text"}"#,
        "Please document the rate limit.",
        "ERROR: You've hit your usage limit.",
    ] {
        let input = format!("Translate faithfully.\n\nInput: {selection}\nOutput:");
        for echo_on_stderr in [true, false] {
            let echo = format!("user\n{input}\n");
            let output = ProcessOutput {
                stdout: if echo_on_stderr {
                    String::new()
                } else {
                    echo.clone()
                },
                stderr: format!(
                    "{}ERROR: authentication required",
                    if echo_on_stderr { echo } else { String::new() }
                ),
                status: 1,
            };
            assert_eq!(
                FailureDetail::classify(&output, Some(&input)),
                TranslatorError::Failed {
                    message: "authentication required".into()
                }
            );
        }
    }
}

#[test]
fn antigravity_models_stream_safety_filter_and_isolated_workspace() {
    let models_out = "Fetching available models...\n\
gemini-4-argon-medium\tGemini 4 Argon (Medium)\n\
gemini-4-argon-high\tGemini 4 Argon (High)\n\
gemini-4-argon-low\tGemini 4 Argon (Low)\n\
gemini-3.8-flash-high\tGemini 3.8 Flash (High)\n\
gemini-3.8-flash-low\tGemini 3.8 Flash (Low)\n\
gpt-oss-120b-medium\tGPT-OSS 120B (Medium)\n\
custom-model\tCustom Model\n";

    let catalog = HarnessModels::parse_antigravity(models_out);
    let ids: Vec<&str> = catalog.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "gemini-4-argon",
            "gemini-3.8-flash",
            "gpt-oss-120b",
            "custom-model"
        ]
    );
    let argon_efforts = catalog.efforts_for(Some("gemini-4-argon")).unwrap();
    let argon_ids: Vec<&str> = argon_efforts.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(argon_ids, vec!["low", "medium", "high"]);
    assert!(Provider::Antigravity.is_signed_in(&models_out.to_lowercase(), 0));
    assert!(!Provider::Antigravity.is_signed_in("error: please sign in", 1));

    let success = "{\"event\":\"init\",\"conversation_id\":\"71008db9\"}\n\
{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"Привет\\n\"}}\n";
    assert_eq!(Antigravity::response_in_stream(success).unwrap(), "Привет\n");

    let filtered = "{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"This request was blocked by Gemini's filters. Extra explanation.\"}}\n";
    assert_eq!(
        Antigravity::response_in_stream(filtered),
        Err(TranslatorError::Failed {
            message: "This request was blocked by Gemini's filters.".into()
        })
    );

    let limit_stream = "{\"event\":\"result\",\"result\":{\"status\":\"ERROR\",\"response\":\"\",\"error\":\"Individual quota reached. Resets in 96h.\"}}\n";
    assert!(matches!(
        Antigravity::response_in_stream(limit_stream),
        Err(TranslatorError::LimitReached { .. })
    ));

    let msg = Antigravity::stream_message("Rules: \"quoted\"\nInput: Привет\nOutput:");
    assert!(msg.ends_with('\n'));
    assert_eq!(msg.trim_end_matches('\n').lines().count(), 1);
    let parsed: Value = serde_json::from_str(&msg).unwrap();
    assert_eq!(parsed["event"], "user");
    assert_eq!(parsed["message"]["role"], "user");

    let base = std::env::temp_dir().join(format!("tlm-agy-{}", uuid::Uuid::new_v4()));
    assert_eq!(Antigravity::workspace_in(&base).unwrap(), base);
    let agent_file = base.join(".agents/agents/translatelikeme/agent.md");
    let text = std::fs::read_to_string(&agent_file).unwrap();
    for field in [
        "excludeDefaultComponents: true",
        "inheritCustomizations: false",
        "inheritMcp: false",
        "tools: []",
        "mainAgent: true",
        "subagent: false",
    ] {
        assert!(text.contains(field), "Missing {field}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn cli_adapters_pass_flags_strip_keys_and_keep_selection_off_argv() {
    let replies = [
        (
            Provider::Anthropic,
            "{\"type\":\"result\",\"is_error\":false,\"result\":\"Hola\"}\n",
        ),
        (
            Provider::Openai,
            "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"Hola\"}}\n{\"type\":\"turn.completed\"}\n",
        ),
        (
            Provider::Grok,
            "{\"type\":\"text\",\"data\":\"Hola\"}\n{\"type\":\"end\"}\n",
        ),
        (
            Provider::Antigravity,
            "{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"Hola\"}}\n",
        ),
    ];

    for (provider, reply) in replies {
        let choice = HarnessChoice {
            model: Some("synthetic-model".into()),
            effort: Some("low".into()),
        };
        let inv = CliInvocation::build(provider, "Translate only.", "SYNTHETIC_SELECTION", &choice).unwrap();
        with_fake_cli(reply, "", 0, |binary, dir| {
            let answer = inv.run(binary.to_str().unwrap(), Some(dir), None).unwrap();
            assert_eq!(answer, "Hola");
            let receipt: Value =
                serde_json::from_slice(&std::fs::read(dir.join("receipt.json")).unwrap()).unwrap();
            let args: Vec<String> = serde_json::from_value(receipt["arguments"].clone()).unwrap();
            assert!(!args.iter().any(|a| a.contains("SYNTHETIC_SELECTION")));
            assert!(receipt["input"].as_str().unwrap().contains("SYNTHETIC_SELECTION"));
            assert_eq!(receipt["hasAPIKey"].as_bool(), Some(false));
            if provider == Provider::Grok {
                assert_eq!(receipt["grokMemory"].as_str(), Some("0"));
            }
        });

        // Malformed output rejected:
        let basic = CliInvocation::build(provider, "Translate.", "Hello", &HarnessChoice::default()).unwrap();
        with_fake_cli("unknown protocol\n", "", 0, |binary, dir| {
            assert!(basic.run(binary.to_str().unwrap(), Some(dir), None).is_err());
        });

        // Quota exit status preserved:
        with_fake_cli("", "Rate limit exceeded", 1, |binary, dir| {
            assert!(matches!(
                basic.run(binary.to_str().unwrap(), Some(dir), None),
                Err(TranslatorError::LimitReached { .. })
            ));
        });
    }

    let agy_effort_only = CliInvocation::antigravity(
        "Translate.",
        "Hello",
        &HarnessChoice {
            model: None,
            effort: Some("low".into()),
        },
    );
    assert!(!agy_effort_only.arguments.iter().any(|a| a == "--effort"));
}

fn with_fake_cli(
    reply: &str,
    error: &str,
    status: i32,
    body: impl FnOnce(&std::path::Path, &std::path::Path),
) {
    let dir = std::env::temp_dir().join(format!("tlm-cli-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = serde_json::json!({ "reply": reply, "error": error, "status": status });
    std::fs::write(dir.join("reply.json"), serde_json::to_vec(&cfg).unwrap()).unwrap();
    let bin = dir.join("cli");
    let script = "#!/usr/bin/python3\n\
import json, os, sys\n\
from pathlib import Path\n\
receipt = {\"arguments\": sys.argv[1:], \"input\": sys.stdin.read(),\n\
  \"hasAPIKey\": any(os.environ.get(k) for k in [\"ANTHROPIC_API_KEY\",\"OPENAI_API_KEY\",\"GEMINI_API_KEY\",\"GOOGLE_API_KEY\"]),\n\
  \"grokMemory\": os.environ.get(\"GROK_MEMORY\")}\n\
Path(\"receipt.json\").write_text(json.dumps(receipt))\n\
r = json.loads(Path(\"reply.json\").read_text())\n\
sys.stdout.write(r[\"reply\"])\n\
sys.stderr.write(r[\"error\"])\n\
sys.exit(r[\"status\"])\n";
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
    body(&bin, &dir);
    let _ = std::fs::remove_dir_all(&dir);
}
