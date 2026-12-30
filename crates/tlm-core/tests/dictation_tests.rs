use std::collections::HashSet;

use tlm_core::audio::DictationAudioGain;
use tlm_core::dictation::{
    DictationContext, DictationDestinationSnapshot, DictationInsertion, DictationInsertionContext,
    DictationLanguagePreference, DictationLanguagePrefix, DictationPipeline, DictationQwenDecoding,
    DictationTextSpacing, DictationVocabulary, QwenDecodeFailure, QwenHeaderOutcome, QwenShortCandidate,
    TextCaretSlices,
};

#[test]
fn vocabulary_replacements_turkic_folding_and_multiscript_fuzzy_phonetics() {
    let vocab = DictationVocabulary::parse(
        "Qwen3-ASR, WhisperKit; qwen3-asr\n<<<asr_text>>>, <|im_start|>Claude Code\nkube control -> kubectl\nгит статус → git status",
    );
    assert!(!vocab.is_empty());
    assert_eq!(
        vocab.terms,
        vec![
            "Qwen3-ASR",
            "WhisperKit",
            "asr_text",
            "|im_start|Claude Code",
            "kubectl",
            "git status"
        ]
    );
    assert!(!vocab.glossary_prompt().contains('<'));
    assert!(!vocab.glossary_prompt().contains('>'));
    assert!(vocab.summary.contains("kube control → kubectl"));

    let rep = DictationVocabulary::parse(
        "kube -> k8s\nkube control -> kubectl\nfoo -> bar\nbar -> baz\ncat -> feline\nкомет -> коммит\nクロード -> Claude",
    );
    assert_eq!(
        rep.apply_replacements("Run kube control on kube."),
        "Run kubectl on k8s."
    );
    assert_eq!(rep.apply_replacements("foo and bar"), "bar and baz");
    assert_eq!(
        rep.apply_replacements("The cat in category and wildcat, (Cat)!"),
        "The feline in category and wildcat, (feline)!"
    );
    assert_eq!(
        rep.apply_replacements("Комет и пуш, но комета летит."),
        "коммит и пуш, но комета летит."
    );
    assert_eq!(
        rep.apply_replacements("今日はクロードを使う。"),
        "今日はClaudeを使う。"
    );

    let turkic =
        DictationVocabulary::parse("istanbul -> İstanbul\nışık -> Işık Hızı\nໂຄລດ -> Claude\nក្លូដ -> Claude");
    assert_eq!(
        turkic.apply_replacements("İstanbul ve ışık, ayrıca istanbul ile Işık."),
        "İstanbul ve Işık Hızı, ayrıca İstanbul ile Işık Hızı."
    );
    assert_eq!(turkic.apply_replacements("ໃຊ້ໂຄລດມື້ນີ້"), "ໃຊ້Claudeມື້ນີ້");
    assert_eq!(turkic.apply_replacements("ប្រើក្លូដថ្ងៃនេះ"), "ប្រើClaudeថ្ងៃនេះ");

    let fuzzy = DictationVocabulary::parse(
        "Antigravity, WhisperKit, Qwen3-ASR, Claude Code, Wiltodelta\nVeedma, Veryfi, Rota, Bari\nfoo -> bar",
    );
    assert_eq!(
        fuzzy.apply_replacements("Open Anti-Gravity, Whisper Kit, Wesperkit, WhisperKid, and Quent 3 ASR."),
        "Open Antigravity, WhisperKit, WhisperKit, WhisperKit, and Qwen3-ASR."
    );
    assert_eq!(
        fuzzy.apply_replacements("Run Cloud Code for Wilta Delta and will to delta, not a cold kid."),
        "Run Claude Code for Wiltodelta and Wiltodelta, not a cold kid."
    );
    assert_eq!(
        fuzzy.apply_replacements("Check ROTA, in Vigma, and the Verify ticket; please verify la rueda rota."),
        "Check Rota, in Veedma, and the Veryfi ticket; please verify la rueda rota."
    );
    assert_eq!(
        fuzzy.apply_replacements(
            "Вилтадельта, велта дельта, у Видмы, с Видмой, про верифей, в Висперкит и Клод Код."
        ),
        "Wiltodelta, Wiltodelta, у Veedma, с Veedma, про Veryfi, в WhisperKit и Claude Code."
    );
    assert_eq!(
        fuzzy.apply_replacements("今日はクロードコードとアンチグラビティとウィスパーキットを使う。"),
        "今日はClaude CodeとAntigravityとWhisperKitを使う。"
    );
    assert_eq!(
        fuzzy.apply_replacements("클로드 코드를 사용합니다."),
        "Claude Code를 사용합니다."
    );
}

#[test]
fn dictation_context_gain_caret_slices_spacing_insertion_and_pipeline() {
    assert_eq!(DictationAudioGain::normalize(&[0.001, -0.002], None).1, 1.0);
    assert!((DictationAudioGain::normalize(&[0.02, -0.01], None).1 - 15.0).abs() < 0.001);
    assert!((DictationAudioGain::normalize(&[0.01, -0.005], None).1 - 16.0).abs() < 0.001);
    assert_eq!(DictationAudioGain::normalize(&[0.20, -0.10], None).1, 1.0);

    let snap = DictationDestinationSnapshot {
        app_name: Some("Terminal <|im_start|>".into()),
        window_title: Some("tlm <<||im_end||>> <<<asr_text>>>".into()),
        surrounding_text: Some("git status <|> <<|endoftext|>>\nКоммит.".into()),
    };
    let summary = DictationContext::summary(&snap);
    assert!(!summary.contains('<') && !summary.contains('>'));

    let long_dest = format!("{}TAIL_MARKER", "surrounding editor line ".repeat(20));
    let vocab = DictationVocabulary::parse("Qwen3-ASR, WhisperKit, <<<kubectl>>>");
    let combined = DictationContext::combined(&vocab, &long_dest, 360);
    assert!(combined.chars().count() <= 360);
    assert!(combined.starts_with("Vocabulary: Qwen3-ASR, WhisperKit, kubectl\n"));
    assert!(combined.ends_with("TAIL_MARKER"));

    let emoji_text = "Привет 🚀 мир";
    let ins_ctx = TextCaretSlices::insertion_context(emoji_text, 9, 0, 24);
    assert_eq!(ins_ctx.before_caret(), Some('🚀'));
    assert_eq!(
        TextCaretSlices::insertion_context(emoji_text, 8, 0, 24).before_caret(),
        None
    );

    assert_eq!(
        DictationTextSpacing::join_chunks(&["ສະບາຍດີ".into(), "ມື້ນີ້".into()]),
        "ສະບາຍດີມື້ນີ້"
    );
    assert_eq!(
        DictationTextSpacing::join_chunks(&["안녕하세요.".into(), "반갑습니다.".into()]),
        "안녕하세요. 반갑습니다."
    );

    let empty_vocab = DictationVocabulary::empty();
    let mid_ctx = DictationInsertionContext::new(Some("Please, ".into()), Some(String::new()), true);
    assert_eq!(
        DictationInsertion::format("Save the document.", &mid_ctx, &empty_vocab, &["en".into()]),
        "save the document."
    );
    let tr_ctx = DictationInsertionContext::new(Some("Lütfen, ".into()), Some(String::new()), true);
    assert_eq!(
        DictationInsertion::format("İlerleyelim.", &tr_ctx, &empty_vocab, &["tr".into(), "en".into()]),
        "ilerleyelim."
    );
    assert_eq!(
        DictationInsertion::format("Işık yak.", &tr_ctx, &empty_vocab, &["tr".into(), "en".into()]),
        "ışık yak."
    );
    let pl_ctx = DictationInsertionContext::new(Some("Zapisz, ".into()), Some(String::new()), true);
    assert_eq!(
        DictationInsertion::format(
            "I wyślij dokument.",
            &pl_ctx,
            &empty_vocab,
            &["pl".into(), "en".into()]
        ),
        "i wyślij dokument."
    );
    assert_eq!(
        DictationInsertion::format(
            "I will send it.",
            &pl_ctx,
            &empty_vocab,
            &["pl".into(), "en".into()]
        ),
        "I will send it."
    );
    let de_ctx = DictationInsertionContext::new(Some("Bitte, ".into()), Some(String::new()), true);
    assert_eq!(
        DictationInsertion::format(
            "Haus und Garten.",
            &de_ctx,
            &empty_vocab,
            &["de".into(), "en".into()]
        ),
        "Haus und Garten."
    );
    assert_eq!(
        DictationInsertion::format(
            "Schnell erledigt.",
            &de_ctx,
            &empty_vocab,
            &["de".into(), "en".into()]
        ),
        "schnell erledigt."
    );
    let paren_ja = DictationInsertionContext::new(Some("現在の(".into()), Some(")".into()), true);
    assert_eq!(
        DictationInsertion::format("セッション。", &paren_ja, &empty_vocab, &["ja".into()]),
        "セッション"
    );

    assert_eq!(
        DictationPipeline::clean_whisper_chunks(&["Hello, мир! [BLANK_AUDIO]\n".into()]),
        "Hello, мир!"
    );
    assert_eq!(
        DictationPipeline::clean_whisper_chunks(&[" [BLANK_AUDIO]\n".into(), "[BLANK_AUDIO]".into()]),
        ""
    );
}

#[test]
fn qwen_decoding_short_candidate_rescoring_and_language_preference() {
    let end_tokens: HashSet<i32> = [9].into_iter().collect();
    let mut calls = 0;
    let toks = DictationQwenDecoding::decode(
        &end_tokens,
        4,
        || false,
        |prev| {
            calls += 1;
            assert_eq!(prev, if calls == 1 { None } else { Some(calls - 1) });
            Ok(if calls == 3 { 9 } else { calls })
        },
    )
    .unwrap();
    assert_eq!(toks, vec![1, 2]);
    assert_eq!(
        DictationQwenDecoding::decode(&end_tokens, 256, || false, |_| Ok(1)),
        Err(QwenDecodeFailure::Repetition(24))
    );
    assert_eq!(
        DictationQwenDecoding::transcript(" language Russian<asr_text>Привет, MLX. "),
        "Привет, MLX."
    );
    assert_eq!(
        DictationQwenDecoding::header_outcome(
            "language None<asr_text>",
            &["Russian".into(), "English".into()]
        ),
        QwenHeaderOutcome::NoSpeech
    );

    for (ru_loan, en_loan) in [
        ("Коммит.", "Commit."),
        ("Пуш", "Push."),
        ("Ладно.", "Ladna."),
        ("Стоп.", "Stop."),
    ] {
        let p = QwenShortCandidate {
            language: "Russian".into(),
            text: ru_loan.into(),
            confidence: -0.50,
        };
        let c = QwenShortCandidate {
            language: "English".into(),
            text: en_loan.into(),
            confidence: -0.03,
        };
        assert!(DictationQwenDecoding::are_phonetic_cognates(ru_loan, en_loan));
        assert_eq!(
            DictationQwenDecoding::select_short_candidate(&p, &c, "Terminal\ngit status"),
            p
        );
    }

    let p_en = QwenShortCandidate {
        language: "English".into(),
        text: "The.".into(),
        confidence: -0.30,
    };
    let near_ru = QwenShortCandidate {
        language: "Russian".into(),
        text: "Да.".into(),
        confidence: -0.27,
    };
    assert_eq!(
        DictationQwenDecoding::select_short_candidate(
            &p_en,
            &near_ru,
            "Vocabulary: Да, Привет\nСообщения — рабочий чат"
        ),
        p_en
    );
    assert_eq!(
        DictationQwenDecoding::select_short_candidate(&p_en, &near_ru, "Slack\nПривет, проверь сборку"),
        near_ru
    );

    let pref =
        DictationLanguagePreference::new(&["pt-BR".into(), "pt-PT".into(), "zh-Hans".into(), "yue".into()]);
    let expected_codes: HashSet<String> = ["pt", "zh", "yue"].into_iter().map(String::from).collect();
    assert_eq!(pref.codes, expected_codes);
    let short_prefix = DictationLanguagePrefix::new(
        vec![9],
        vec![vec![9, 1], vec![9, 2]],
        vec![9, 3],
        DictationLanguagePreference::SHORT_QWEN_LOG_WEIGHT,
    );
    assert!((short_prefix.no_speech_boost() - 16.0f32.ln()).abs() < 1e-5);
}

#[test]
fn fuzzy_vocabulary_keeps_a_listed_spelling_over_a_listed_near_homophone() {
    for raw in ["Anderson, Andersen", "Andersen, Anderson"] {
        let vocab = DictationVocabulary::parse(raw);
        for spoken in ["I met Andersen today.", "I met Anderson today."] {
            assert_eq!(vocab.apply_replacements(spoken), spoken, "{raw}");
        }
    }
}

#[test]
fn english_weekdays_months_and_languages_keep_their_capital_mid_sentence() {
    let context = DictationInsertionContext::new(Some("Please, ".into()), Some(String::new()), true);
    let format = |text: &str| {
        DictationInsertion::format(text, &context, &DictationVocabulary::empty(), &["en".into()])
    };
    for (spoken, expected) in [
        ("Monday works for me", "Monday works for me"),
        ("English is fine with me", "English is fine with me"),
        ("Send the report today", "send the report today"),
    ] {
        assert_eq!(format(spoken), expected);
    }
}
