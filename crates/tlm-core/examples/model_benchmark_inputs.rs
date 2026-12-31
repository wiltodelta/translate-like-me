//! Prints the shipping model pins and the app's own prompts for the synthetic
//! text cases, so `scripts/product-research/` measures what the app runs.

use std::path::Path;

use serde_json::{Value, json};
use tlm_core::languages::LanguagePair;
use tlm_core::models::dictation_model::DictationModel;
use tlm_core::models::local_model::LocalModel;
use tlm_core::rewrite::{Rewrite, RewritePreset};
use tlm_core::translator::Translator;

const CASES: &str = include_str!("../../../scripts/product-research/text-cases.json");

fn field<'a>(case: &'a Value, name: &str) -> &'a str {
    case[name].as_str().unwrap_or_default()
}

fn case_inputs(case: &Value) -> Value {
    let (system, reversed) = if field(case, "kind") == "translation" {
        let prompt = |first, second| {
            let mut pair = LanguagePair::new(field(case, first), field(case, second), None);
            pair.style = field(case, "style").into();
            Translator::system_prompt(&pair)
        };
        (prompt("first", "second"), Some(prompt("second", "first")))
    } else {
        let mut preset = RewritePreset::new("", None);
        preset.style = field(case, "style").into();
        (Rewrite::system_prompt(&preset), None)
    };
    let text = field(case, "text");
    let shipping: serde_json::Map<String, Value> = LocalModel::ALL
        .into_iter()
        .filter(|model| model.is_primary())
        .map(|model| {
            let prompts = json!({
                "prompt": model.prompt(&system, text),
                "retryPrompt": reversed.as_ref().map(|system| model.prompt(system, text)),
            });
            (model.as_str().into(), prompts)
        })
        .collect();
    json!({
        "case": case,
        "system": system,
        "reversedSystem": reversed,
        "maxTokens": LocalModel::max_tokens(text.chars().count()),
        "shipping": shipping,
    })
}

fn pin(repository: &str, revision: &str, files: &[String]) -> Value {
    json!({ "repository": repository, "revision": revision, "files": files })
}

fn main() {
    let cases: Vec<Value> = serde_json::from_str(CASES).expect("text-cases.json is valid");
    let text_models: Vec<Value> = LocalModel::ALL
        .into_iter()
        .map(|model| {
            json!({
                "id": model.as_str(),
                "vlm": model.loads_through_vlm(),
                "mask": model.masked_tokens(),
                "stops": model.stop_tokens(),
                "minimumMemory": model.minimum_memory(),
            })
        })
        .collect();
    let mut pins: Vec<Value> = LocalModel::ALL
        .into_iter()
        .flat_map(LocalModel::repositories)
        .map(|part| {
            let files: Vec<_> = part.files.into_iter().map(|(name, _)| name).collect();
            pin(&part.repository, &part.revision, &files)
        })
        .collect();
    for model in DictationModel::ALL {
        let files: Vec<_> = model
            .required_files()
            .into_iter()
            .map(|file| {
                Path::new(model.variant())
                    .join(file)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        pins.push(pin(model.repository(), model.revision(), &files));
        if let Some(tokenizer) = model.tokenizer() {
            let files: Vec<_> = tokenizer.files.iter().map(|(name, _)| (*name).into()).collect();
            pins.push(pin(tokenizer.repository, tokenizer.revision, &files));
        }
    }
    pins.push(pin(
        DictationModel::DETECTOR_REPO,
        DictationModel::DETECTOR_REVISION,
        &[format!("{}/*", DictationModel::DETECTOR_MODEL)],
    ));
    let output = json!({
        "textModels": text_models,
        "pins": pins,
        "cases": cases.iter().map(case_inputs).collect::<Vec<_>>(),
    });
    println!("{output}");
}
