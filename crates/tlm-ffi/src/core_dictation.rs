use std::collections::HashSet;

use serde_json::{Value, json};
use tlm_core::dictation::{
    DictationContext, DictationDestinationSnapshot, DictationInsertion, DictationInsertionContext,
    DictationLanguagePreference, DictationLanguagePrefix, DictationPipeline, DictationQwenDecoding,
    DictationTextSpacing, DictationVocabulary, QwenShortCandidate, TextCaretSlices,
};
use tlm_core::languages::{LanguagePair, Languages};
use tlm_core::selection::{BridgeConfig, SelectionTarget};
use tlm_core::settings::Settings;
use tlm_platform::{app_bundle_identifier, standard_preferences};

pub(crate) fn dispatch(method: &str, params: &Value) -> Option<Result<Value, String>> {
    dispatch_inner(method, params).transpose()
}

fn dispatch_inner(method: &str, params: &Value) -> Result<Option<Value>, String> {
    let val = match method {
        "dictation.configuredLanguages" => {
            let store = standard_preferences();
            let pairs = Settings::language_pairs(&*store);
            let ids = DictationLanguagePreference::identifiers(&pairs, Languages::system_suggestions);
            Ok(json!({ "identifiers": ids }))
        }
        "dictation.languagePref" => {
            let idents: Vec<String> = params
                .get("identifiers")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let pref = DictationLanguagePreference::new(&idents);
            let mut codes: Vec<String> = pref.codes.iter().cloned().collect();
            codes.sort();
            let resolved_codes = params
                .get("supportedCodes")
                .and_then(|v| serde_json::from_value::<HashSet<String>>(v.clone()).ok())
                .map(|sup| {
                    let mut out: Vec<String> = pref.resolved_codes(&sup).into_iter().collect();
                    out.sort();
                    out
                });
            let resolved_names = params
                .get("supportedNames")
                .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                .map(|sup| {
                    let mut out: Vec<String> = pref.resolved_names(&sup).into_iter().collect();
                    out.sort();
                    out
                });
            Ok(json!({
                "codes": codes,
                "resolvedCodes": resolved_codes,
                "resolvedNames": resolved_names,
            }))
        }
        "dictation.languagePrefixStep" => {
            let prefix: DictationLanguagePrefix =
                serde_json::from_value(params.get("prefix").cloned().ok_or("Missing prefix")?)
                    .map_err(|e| e.to_string())?;
            let generated: Vec<i32> = params
                .get("generated")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let mut next: Vec<i32> = prefix.next_tokens(&generated).into_iter().collect();
            next.sort_unstable();
            Ok(json!({
                "noSpeechBoost": prefix.no_speech_boost(),
                "reach": prefix.reach(),
                "nextTokens": next,
                "noSpeechToken": prefix.no_speech_token(&generated),
            }))
        }
        "dictation.vocabulary" => {
            let raw = params.get("raw").and_then(Value::as_str).unwrap_or("");
            let vocab = DictationVocabulary::cached(raw);
            let mut out = json!({
                "terms": vocab.terms,
                "replacements": vocab.replacements,
                "summary": vocab.summary,
                "glossaryPrompt": vocab.glossary_prompt(),
                "isEmpty": vocab.is_empty(),
            });
            if let Some(text) = params.get("applyTo").and_then(Value::as_str) {
                out["replaced"] = json!(vocab.apply_replacements(text));
            }
            if let Some(encoded) = params
                .get("encodedWhisperTokens")
                .and_then(|v| serde_json::from_value::<Vec<i32>>(v.clone()).ok())
            {
                let limit = params
                    .get("specialTokenBegin")
                    .and_then(Value::as_i64)
                    .unwrap_or(50257) as i32;
                out["whisperPromptTokens"] =
                    json!(DictationVocabulary::filter_whisper_prompt_tokens(&encoded, limit));
            }
            Ok(out)
        }
        "dictation.qwen" => handle_qwen_helpers(params),
        "dictation.context" => handle_context_helpers(params),
        "dictation.insertion" => handle_insertion_helpers(params),
        "dictation.pipeline" => handle_pipeline_helpers(params),
        "selection.liveSnapshot" => {
            let pid = params
                .get("pid")
                .and_then(Value::as_i64)
                .map(|p| p as i32)
                .or_else(SelectionTarget::live_focused_pid);
            let snap = SelectionTarget::dictation_snapshot(pid, SelectionTarget::SNAPSHOT_BUDGET);
            serde_json::to_value(snap).map_err(|e| e.to_string())
        }
        "selection.liveTarget" => {
            let explicit_pid = params.get("pid").and_then(Value::as_i64).map(|p| p as i32);
            let target_pid = explicit_pid.or_else(SelectionTarget::live_focused_pid);
            let target = SelectionTarget::dictation_target(target_pid, SelectionTarget::SNAPSHOT_BUDGET);
            Ok(json!({
                "focusedPid": target_pid,
                "target": target,
            }))
        }
        "bridge.defaultSocketPath" => {
            let bid = params
                .get("bundleId")
                .and_then(Value::as_str)
                .map(String::from)
                .or_else(app_bundle_identifier);
            let p = BridgeConfig::default_socket_path(bid.as_deref());
            Ok(json!({ "path": p.to_string_lossy() }))
        }
        "bridge.openApp" => Ok(json!({ "opened": BridgeConfig::open_bridge_app() })),
        "dictation.identifiersForPairs" => {
            let pairs: Vec<LanguagePair> = params
                .get("pairs")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let fallback: Vec<String> = params
                .get("fallback")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let ids = DictationLanguagePreference::identifiers(&pairs, || fallback);
            Ok(json!({ "identifiers": ids }))
        }
        _ => return Ok(None),
    };
    val.map(Some)
}

fn handle_qwen_helpers(params: &Value) -> Result<Value, String> {
    let op = params.get("op").and_then(Value::as_str).unwrap_or("");
    match op {
        "headerAndTranscript" => {
            let source = params.get("source").and_then(Value::as_str).unwrap_or("");
            let supported: Vec<String> = params
                .get("supported")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            Ok(json!({
                "transcript": DictationQwenDecoding::transcript(source),
                "outcome": DictationQwenDecoding::header_outcome(source, &supported),
            }))
        }
        "shortCandidate" => {
            let primary: QwenShortCandidate =
                serde_json::from_value(params.get("primary").cloned().ok_or("Missing primary")?)
                    .map_err(|e| e.to_string())?;
            if let Some(chal_val) = params.get("challenger") {
                let challenger: QwenShortCandidate =
                    serde_json::from_value(chal_val.clone()).map_err(|e| e.to_string())?;
                let context = params.get("context").and_then(Value::as_str).unwrap_or("");
                Ok(json!({
                    "selected": DictationQwenDecoding::select_short_candidate(&primary, &challenger, context),
                }))
            } else {
                Ok(json!({
                    "needsRescore": DictationQwenDecoding::needs_challenger_rescore(&primary),
                }))
            }
        }
        "caseVariants" => {
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            let lang = params.get("language").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "variants": DictationQwenDecoding::case_variant_surfaces(text, lang) }))
        }
        "cognates" => {
            let lhs = params.get("lhs").and_then(Value::as_str).unwrap_or("");
            let rhs = params.get("rhs").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "areCognates": DictationQwenDecoding::are_phonetic_cognates(lhs, rhs) }))
        }
        "hasAlphanumeric" => {
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "hasAlphanumeric": DictationQwenDecoding::has_alphanumeric(text) }))
        }
        _ => Err(format!("Unknown dictation.qwen op: {op}")),
    }
}

fn handle_context_helpers(params: &Value) -> Result<Value, String> {
    let op = params.get("op").and_then(Value::as_str).unwrap_or("");
    match op {
        "sanitized" => {
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "text": TextCaretSlices::sanitized(text) }))
        }
        "summary" => {
            let dest: DictationDestinationSnapshot =
                serde_json::from_value(params.get("destination").cloned().unwrap_or(Value::Null))
                    .unwrap_or_default();
            Ok(json!({ "summary": DictationContext::summary(&dest) }))
        }
        "combined" => {
            let vocab_raw = params.get("vocabulary").and_then(Value::as_str).unwrap_or("");
            let vocab = DictationVocabulary::cached(vocab_raw);
            let dest = params.get("destination").and_then(Value::as_str).unwrap_or("");
            let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(360) as usize;
            Ok(json!({ "context": DictationContext::combined(&vocab, dest, limit) }))
        }
        "chunk" => {
            let base = params.get("base").and_then(Value::as_str).unwrap_or("");
            let vocab_raw = params.get("vocabulary").and_then(Value::as_str).unwrap_or("");
            let vocab = DictationVocabulary::cached(vocab_raw);
            let prev: Vec<String> = params
                .get("previousChunks")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            Ok(json!({ "context": DictationContext::chunk_context(base, &vocab, &prev) }))
        }
        "editorBody" => {
            let ctx = params.get("context").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "body": DictationContext::editor_body(ctx) }))
        }
        "caretSlices" => {
            let val = params.get("value").and_then(Value::as_str).unwrap_or("");
            let loc = params.get("location").and_then(Value::as_u64).unwrap_or(0) as usize;
            let len = params.get("length").and_then(Value::as_u64).unwrap_or(0) as usize;
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(DictationInsertionContext::SLICE_LIMIT as u64) as usize;
            Ok(json!({
                "insertionContext": TextCaretSlices::insertion_context(val, loc, len, limit),
                "surroundingText": TextCaretSlices::surrounding_text(val, loc, len),
            }))
        }
        "joinChunks" => {
            let chunks: Vec<String> = params
                .get("chunks")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            Ok(json!({ "text": DictationTextSpacing::join_chunks(&chunks) }))
        }
        _ => Err(format!("Unknown dictation.context op: {op}")),
    }
}

fn handle_insertion_helpers(params: &Value) -> Result<Value, String> {
    let op = params.get("op").and_then(Value::as_str).unwrap_or("format");
    match op {
        "format" => {
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            let context: DictationInsertionContext =
                serde_json::from_value(params.get("context").cloned().unwrap_or(Value::Null))
                    .unwrap_or_default();
            let vocab_raw = params.get("vocabulary").and_then(Value::as_str).unwrap_or("");
            let vocab = DictationVocabulary::cached(vocab_raw);
            let langs: Vec<String> = params
                .get("languageIdentifiers")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let formatted = if let Some(forced_tag) = params.get("forcedLexicalTag") {
                let tag_opt = forced_tag.as_str().map(String::from);
                DictationInsertion::format_with_tagger(text, &context, &vocab, &langs, |_, _| tag_opt.clone())
            } else {
                DictationInsertion::format(text, &context, &vocab, &langs)
            };
            Ok(json!({ "text": formatted }))
        }
        _ => Err(format!("Unknown dictation.insertion op: {op}")),
    }
}

fn handle_pipeline_helpers(params: &Value) -> Result<Value, String> {
    let op = params.get("op").and_then(Value::as_str).unwrap_or("");
    match op {
        "finalize" => {
            let clean_only = params.get("cleanOnly").and_then(Value::as_bool) == Some(true);
            let raw = if let Some(chunks) = params
                .get("chunks")
                .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
            {
                DictationPipeline::clean_whisper_chunks(&chunks)
            } else {
                params
                    .get("raw")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            if clean_only {
                let cleaned = DictationPipeline::clean_transcript(&raw);
                Ok(json!({ "cleaned": cleaned, "text": "" }))
            } else {
                let vocab_raw = params.get("vocabulary").and_then(Value::as_str).unwrap_or("");
                let vocab = DictationVocabulary::cached(vocab_raw);
                let text = DictationPipeline::finalize_transcript(&raw, &vocab);
                Ok(json!({ "cleaned": "", "text": text }))
            }
        }
        _ => Err(format!("Unknown dictation.pipeline op: {op}")),
    }
}
