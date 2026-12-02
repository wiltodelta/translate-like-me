use tlm_core::edition::AppEdition;
use tlm_core::first_run::FirstRunRecommendations;
use tlm_core::harness::{
    EngineHealth, EngineProbe, EngineReadiness, EngineStatus, HarnessCatalog, HarnessDefaults, HarnessEffort,
    HarnessModel, HarnessModels, HarnessResolution, ResolutionSource,
};
use tlm_core::languages::{LanguagePair, Languages};
use tlm_core::models::{DictationModel, LocalModel, LocalModelFiles};
use tlm_core::rewrite::{Rewrite, RewritePreset};
use tlm_core::settings::{HarnessChoice, Provider, Settings};
use tlm_core::shortcut::{
    CMD_KEY, CONTROL_KEY, KeyCombo, OPTION_KEY, SHIFT_KEY, fixed_key_label, is_option_only,
    menu_key_equivalent, modifier_glyph_prefix,
};
use tlm_core::translator::Translator;
use tlm_platform::{MemoryPreferences, PreferencesStore, localized_language_display_name};

#[test]
fn harness_defaults_parse_toml_and_claude_json_with_reroute_guards() {
    let codex_toml = "model = \"gpt-5.6-sol\"\nmodel_reasoning_effort = \"medium\"\n# comment\n[profiles.fast]\nmodel = \"gpt-6-luna\"\n";
    assert_eq!(
        HarnessDefaults::parse_codex_config(codex_toml),
        HarnessChoice {
            model: Some("gpt-5.6-sol".into()),
            effort: Some("medium".into()),
        }
    );

    let custom_provider =
        "model = \"llama3\"\nmodel_provider = \"ollama\"\nmodel_reasoning_effort = \"high\"\n";
    assert_eq!(
        HarnessDefaults::parse_codex_config(custom_provider),
        HarnessChoice {
            model: None,
            effort: Some("high".into()),
        }
    );

    let quotes = HarnessDefaults::top_level_toml_strings(
        "approval_policy = \"never\" # inline\nmodel = 'gpt-6-sol'\nmax_tokens = 100\n",
    );
    assert_eq!(quotes.get("approval_policy").map(String::as_str), Some("never"));
    assert_eq!(quotes.get("model").map(String::as_str), Some("gpt-6-sol"));
    assert!(!quotes.contains_key("max_tokens"));

    let claude_ok = br#"{"model":"opus","effortLevel":"medium","hooks":{}}"#;
    assert_eq!(
        HarnessDefaults::parse_claude_settings(claude_ok),
        HarnessChoice {
            model: Some("opus".into()),
            effort: Some("medium".into()),
        }
    );

    let bedrock =
        br#"{"model":"us.anthropic.claude-x","effortLevel":"low","env":{"CLAUDE_CODE_USE_BEDROCK":"1"}}"#;
    assert_eq!(
        HarnessDefaults::parse_claude_settings(bedrock),
        HarnessChoice {
            model: None,
            effort: Some("low".into()),
        }
    );
}

#[test]
fn harness_models_and_resolution_cover_aliases_priorities_and_effort_validation() {
    let claude_json = br#"{"version":2,"catalog":{"surface":"cc","config":{"models":[
        {"id":"claude-opus-5-5","name":"Opus 5.5","short_name":"Opus","thinking":{"effort_options":[{"id":"low","name":"Low"},{"id":"xhigh","name":"Extra"}]}},
        {"id":"claude-haiku-4-5","name":"Haiku 4.5","thinking":{"effort_options":[]}}
    ]},"state":{"model":"claude-opus-5-5"}}}"#;
    let claude = HarnessModels::parse_claude(claude_json).unwrap();
    assert_eq!(claude.default_model.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(claude.find_model(Some("opus")).unwrap().name, "Opus 5.5");
    assert_eq!(claude.efforts_for(Some("claude-haiku-4-5")).unwrap(), vec![]);
    assert!(HarnessModels::parse_claude(b"{}").is_none());

    let codex_json = br#"{"models":[
        {"slug":"gpt-6-luna","display_name":"GPT-6-Luna","visibility":"list","priority":3,"supported_reasoning_levels":[{"effort":"low"}]},
        {"slug":"gpt-reserve","visibility":"hide","priority":1},
        {"slug":"gpt-6-astra","display_name":"GPT-6-Astra","visibility":"list","priority":1,"supported_reasoning_levels":[{"effort":"ultra"}]}
    ]}"#;
    let codex = HarnessModels::parse_codex(codex_json);
    let codex_ids: Vec<&str> = codex.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(codex_ids, vec!["gpt-6-astra", "gpt-6-luna"]);

    let grok_json = br#"{"models":{
        "grok-4.5":{"info":{"id":"grok-4.5","name":"Grok 4.5","hidden":false,"reasoning_efforts":[{"value":"low","label":"Low"}]}},
        "grok-internal":{"info":{"id":"grok-internal","hidden":true}},
        "grok-4.7":{"info":{"id":"grok-4.7","name":"Grok 4.7","hidden":false,"reasoning_efforts":[{"value":"xhigh","label":"Extra High"}]}}
    }}"#;
    let grok = HarnessModels::parse_grok(grok_json);
    let grok_ids: Vec<&str> = grok.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(grok_ids, vec!["grok-4.7", "grok-4.5"]);
    assert_eq!(
        HarnessModels::grok_default_model("Logged in.\n\nDefault model: grok-4.7\n").as_deref(),
        Some("grok-4.7")
    );

    let cat = HarnessCatalog {
        models: vec![HarnessModel {
            id: "current".into(),
            name: "Current".into(),
            alias: None,
            efforts: Some(vec![HarnessEffort {
                id: "low".into(),
                name: "Low".into(),
            }]),
        }],
        default_model: Some("current".into()),
    };
    let res = HarnessResolution::resolve(
        &HarnessChoice {
            model: None,
            effort: Some("low".into()),
        },
        &HarnessChoice::default(),
        &cat,
        false,
    );
    assert_eq!(res.model.as_deref(), Some("current"));
    assert_eq!(res.model_source, ResolutionSource::Catalog);
    assert_eq!(res.choice.model, None);
    assert_eq!(res.choice.effort.as_deref(), Some("low"));

    let rejected = HarnessResolution::resolve(
        &HarnessChoice {
            model: None,
            effort: Some("xhigh".into()),
        },
        &HarnessChoice::default(),
        &cat,
        false,
    );
    assert_eq!(rejected.choice, HarnessChoice::default());
    assert_eq!(rejected.rejected_effort.as_deref(), Some("xhigh"));
}

#[test]
fn edition_languages_translator_echo_rewrite_and_shortcut_invariants() {
    assert_eq!(
        AppEdition::resolve(Some("com.wiltodelta.translatelikeme.mas"), None, false),
        AppEdition::AppStore
    );
    assert_eq!(
        AppEdition::resolve(Some("com.wiltodelta.translatelikeme.mas"), Some("direct"), true),
        AppEdition::Direct
    );
    let right_opt = KeyCombo {
        key_code: 61,
        modifiers: OPTION_KEY as i32,
    };
    assert_eq!(
        AppEdition::AppStore.active_dictation_shortcut(Some(right_opt), false),
        Some(AppEdition::AppStore.default_dictation_shortcut())
    );
    assert_eq!(
        AppEdition::AppStore.active_dictation_shortcut(Some(right_opt), true),
        Some(right_opt)
    );

    let codes: std::collections::HashSet<String> = Languages::all().iter().map(|l| l.code.clone()).collect();
    assert!(codes.len() > 250);
    for c in [
        "en", "ru", "uk", "zh-Hans", "zh-Hant", "sr-Cyrl", "sr-Latn", "pt-BR", "pt-PT",
    ] {
        assert!(codes.contains(c), "Missing {c}");
    }
    assert!(!codes.contains("pt"));
    assert!(!codes.contains("zh"));
    assert!(!codes.contains("ur-Aran"));
    assert_eq!(localized_language_display_name("en", "ru"), "Английский");
    assert_eq!(Languages::code_for_preferred("zh-TW").as_deref(), Some("zh-Hant"));
    assert_eq!(Languages::code_for_preferred("zh-HK").as_deref(), Some("zh-Hant"));
    assert_eq!(Languages::code_for_preferred("zh-MO").as_deref(), Some("zh-Hant"));
    assert_eq!(Languages::code_for_preferred("zh-CN").as_deref(), Some("zh-Hans"));
    assert_eq!(Languages::code_for_preferred("zh-SG").as_deref(), Some("zh-Hans"));
    assert_eq!(Languages::code_for_preferred("sr-RS").as_deref(), Some("sr-Cyrl"));
    assert_eq!(Languages::code_for_preferred("uz-AF").as_deref(), Some("uz-Arab"));
    assert_eq!(Languages::code_for_preferred("pa-PK").as_deref(), Some("pa-Arab"));
    assert_eq!(Languages::code_for_preferred("sd-IN").as_deref(), Some("sd-Deva"));
    assert_eq!(
        Languages::code_for_preferred("yue-CN").as_deref(),
        Some("yue-Hans")
    );
    assert_eq!(
        Languages::code_for_preferred("yue-HK").as_deref(),
        Some("yue-Hant")
    );
    assert_eq!(Languages::code_for_preferred("kk-CN").as_deref(), Some("kk-Arab"));
    assert_eq!(Languages::code_for_preferred("pt-AO").as_deref(), Some("pt-BR"));
    assert_eq!(
        Languages::code_for_preferred("sr_Latn").as_deref(),
        Some("sr-Latn")
    );
    assert_eq!(Languages::code_for_preferred("tl-PH").as_deref(), Some("fil"));
    assert_eq!(Languages::code_for_preferred("xx-YY"), None);

    assert!(Translator::is_echo("İstanbul", "istanbul"));
    assert!(Translator::is_echo("ışık", "Işık"));
    assert!(!Translator::is_echo("Merhaba", "Hello"));

    let mut pair = LanguagePair::new("ru", "en", None);
    pair.style = "Short.".into();
    let mut prompts = Vec::new();
    let ans: Result<String, ()> = Translator::translate_locally("Build fails ", &pair, |sys| {
        prompts.push(sys);
        Ok(if prompts.len() == 1 {
            " build fails".into()
        } else {
            "Сборка падает".into()
        })
    });
    assert_eq!(ans.unwrap(), "Сборка падает");
    assert_eq!(prompts.len(), 2);

    assert_eq!(Rewrite::next_preset_number(&[], &|n| format!("Preset {n}")), 1);
    assert_eq!(
        Rewrite::next_preset_number(&["Preset 1".into()], &|n| format!("Preset {n}")),
        2
    );
    let mut plain_preset = RewritePreset::new("Zebra", None);
    plain_preset.style = "  ".into();
    assert!(!Rewrite::system_prompt(&plain_preset).contains("Zebra"));
    let mut styled_preset = RewritePreset::new("Zebra", None);
    styled_preset.style = "Warm.".into();
    assert!(Rewrite::system_prompt(&styled_preset).contains("(8) Write in this voice"));

    let all_mods = (CMD_KEY | CONTROL_KEY | SHIFT_KEY | OPTION_KEY) as i32;
    assert_eq!(modifier_glyph_prefix(all_mods), "⌃⌥⇧⌘");
    assert_eq!(fixed_key_label(3), Some("F"));
    assert_eq!(fixed_key_label(123), Some("←"));
    assert_eq!(fixed_key_label(49), None);
    assert!(is_option_only(right_opt));
    assert!(menu_key_equivalent(right_opt).is_none());
    assert_eq!(EngineProbe::translation_health("¡Hola!"), EngineHealth::Working);
    assert_eq!(
        EngineProbe::translation_health("Hello"),
        EngineHealth::IncorrectTranslation
    );
    assert_eq!(
        EngineStatus::local_readiness(LocalModel::Gemma4E2B, true, 8 << 30),
        EngineReadiness::Ready
    );
}

#[test]
fn settings_migrations_and_first_run_recommendations() {
    let store = MemoryPreferences::new();
    FirstRunRecommendations::apply(
        &*store,
        Some(&["ru".into(), "en".into()]),
        16 << 30,
        "Improve Text",
    );
    let pairs = Settings::stored_pairs(&*store).unwrap();
    assert_eq!(pairs.len(), 1);
    assert_eq!((pairs[0].first.as_str(), pairs[0].second.as_str()), ("ru", "en"));
    let presets = Settings::rewrite_presets(&*store);
    assert_eq!(presets.len(), 1);
    assert_ne!(presets[0].shortcut, pairs[0].shortcut);
    assert_eq!(Settings::provider(&*store, AppEdition::Direct), Provider::Local);
    assert_eq!(Settings::local_model(&*store, 16 << 30), LocalModel::Gemma4E2B);
    assert_eq!(Settings::dictation_model(&*store), DictationModel::FluidSpeechPro);
    assert!(Settings::can_recommend_provider(&*store));

    let legacy_store = MemoryPreferences::new();
    legacy_store.set_string("languageA", Some("zh"));
    legacy_store.set_string("languageB", Some("pt"));
    let legacy = Settings::legacy_pair(&*legacy_store).unwrap();
    assert_eq!(
        (legacy.first.as_str(), legacy.second.as_str()),
        ("zh-Hans", "pt-BR")
    );

    let mut p_formal = LanguagePair::new("ru", "en", None);
    p_formal.style = "Formal.".into();
    let p_plain = LanguagePair::new("ru", "es", None);
    Settings::store_pairs(&*legacy_store, &[p_formal, p_plain]);
    legacy_store.set_string("style", Some("Casual."));
    Settings::move_style_into_pairs(&*legacy_store);
    let migrated = Settings::stored_pairs(&*legacy_store).unwrap();
    assert_eq!(migrated[0].style, "Formal.");
    assert_eq!(migrated[1].style, "");
    assert!(legacy_store.get_string("style").is_none());

    let e2b_need = LocalModel::Gemma4E2B.download_bytes() + LocalModelFiles::STORAGE_MARGIN;
    assert_eq!(
        FirstRunRecommendations::local_fallback(&["ru".into(), "en".into()], 16 << 30, Some(e2b_need), false),
        Some(LocalModel::Gemma4E2B)
    );
    let m12_need = LocalModel::Gemma4Model12B.download_bytes() + LocalModelFiles::STORAGE_MARGIN;
    assert_eq!(
        FirstRunRecommendations::local_fallback(&["ru".into(), "en".into()], 24 << 30, Some(m12_need), false),
        Some(LocalModel::Gemma4Model12B)
    );
    assert_eq!(
        FirstRunRecommendations::local_fallback(&["ja".into()], 24 << 30, Some(m12_need), false),
        None
    );
}
