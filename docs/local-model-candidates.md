# Local model candidates (October-December 2026)

> Research and benchmark record. The shipping catalog is in [dictation](dictation.md) and
> [local translation](local-translation.md).

A follow-up to the [dictation survey](dictation-research.md) and the
[local translation benchmark](local-translation.md): what changed upstream
since October 18, and live measurements of the candidates that could replace or
improve the shipping models. No app source, setting, model download or
installed app was changed. Nothing here is a product decision.

## Dictation

### Upstream, October 1-22

A pass over every Hugging Face model tagged speech recognition created since
October 1 found no new checkpoint that recognizes both Russian and English.
New releases were English-only or other languages (Granite Speech 5.0 2B:
en/fr/de/es/pt/ja; Ming-3.0-asr-tiny: zh/en). Relevant changes to known models:

- llama.cpp gained Voxtral Mini 4B Realtime ([PR 30629](https://github.com/ggml-org/llama.cpp/pull/30629),
  merged October 15; [GGUF](https://huggingface.co/ggml-org/Voxtral-Mini-4B-Realtime-2602-GGUF)
  Q4_K_M 2.55 GB plus a 1.06 GB audio projector). A streaming route, if partial
  text during recording ever becomes a requirement.
- [Voz](https://huggingface.co/desert-ant-labs/voz) repackages Parakeet v3 for
  Core ML under a source-available license that needs a commercial license at
  scale.
- mlx-audio 0.6.x added a uniform `hotwords` parameter; mlx-audio-swift 0.1.6
  has no Qwen3-ASR changes.

Apple's engines remain out ([locale check](dictation-research.md#apple-speech-runtime-check)):
the one published FLEURS comparison
([WhisperNotes](https://whispernotes.app/blog/apple-speech-vs-whisper), macOS
27.0) puts `DictationTranscriber` at 13.83% en / 13.13% ru WER against Whisper
Turbo's 5.49% / 5.13%.

### Qwen3-ASR size, precision and context

Same 100 scored clips as the [October 20 comparison](parakeet-ultra-experiment.md#natural-speech-follow-up-october-20-2026)
(the selection is a fixed hash order over pinned dataset revisions), same
normalization and WER definition, Python mlx-audio 0.6.1, greedy, automatic
language, one round per arm. Padding approximates the production speech gate
(one-second minimum, half-second tail). The 8-bit 1.7B anchor reproduced its
October 20 scores exactly, so the rows are comparable with each other.

| Arm | Download | Peak | Russian reading | English reading | Russian podcast |
|---|---:|---:|---:|---:|---:|
| 1.7B 8-bit (shipping) | 2.47 GB | 3.89 GB | 2.64 | 3.83 | 7.98 |
| 1.7B 4-bit | 1.61 GB | 3.03 GB | 3.43 | 4.27 | 9.18 |
| 0.6B 8-bit | 1.01 GB | 2.39 GB | 6.86 | 5.37 | 11.93 |
| 0.6B 4-bit | 0.71 GB | 2.09 GB | 12.14 | 5.91 | 71.50 |
| Turbo, app Core ML (Oct 20, not paired) | 0.63 GB | - | 5.41 | 7.01 | 7.98 |
| 1.7B 8-bit, fixed glossary | same | same | 2.37 | 3.83 | 8.24 |
| 1.7B 8-bit, clip's own Latin terms | same | same | 2.64 | 3.83 | 7.21 |

WER in percent; peak is MLX's peak allocation in the Python process, not the
app's footprint.

- **0.6B 4-bit is broken**, not merely weaker: two podcast clips returned only a
  misspelled language prefix ("language Рускый"), and one looped to
  464 words on a 140-word reference. In the app the repetition backstop would
  turn the loop into an error.
- **0.6B 8-bit does not replace Turbo**; against the 1.7B it was worse on 22 of
  40 Russian reading clips and better on 2.
- **1.7B 4-bit**: against the 8-bit it was worse on 8 Russian clips and
  better on 4. The paired app-path run below weighs it against Turbo.
- **Context biasing works for the words it names.** Qwen3-ASR reads the system
  turn as background text ([technical report](https://arxiv.org/abs/2601.21337);
  official template: `<|im_start|>system\n{context}<|im_end|>`). Passing each
  podcast clip's own Latin-script terms (the oracle upper bound) raised their
  recall from 6 to 11 of 16; two clips improved, none got worse, and no arm
  returned an empty transcript. A fixed 14-term glossary of
  this project's names, none of them spoken, changed one Russian reading clip
  for the better and two podcast clips for the worse. An
  [English study](https://arxiv.org/abs/2608.05759) found 10 unrelated words
  harmless and 250 harmful. An earlier
  [instruction-style context](dictation-language-detection.md#synthetic-investigation)
  ("preserve the original language") was rejected for adding empty results;
  named terms are a different input. The Swift package already takes it:
  `Qwen3ASRModel.buildPrompt(numAudioTokens:context:language:)`; on October 22
  the app passed no context.
- Timing is not reported: a 12 GB download ran during these arms, and the
  context arms looked slower in a way 14 words of prompt cannot explain.

### Paired app-path run: Turbo and Qwen 8-bit and 4-bit

The same 100 clips through the app's own `DictationEngine` (speech gate,
padding, tail, Qwen decoder, Whisper language adapter and transcript cleanup),
with the language preference a Russian-English pair sets. A temporary
release-mode XCTest loaded the 4-bit export
(`78a389c776a5483b2d0d4ea5494e11012e0d6159`) through the same `ModelSnapshot`
hash checks. Each arm ran in a fresh process, two rounds in reversed order. Qwen
transcripts were identical in both rounds; Turbo changed 4 of 102.

| Arm | Russian reading | English reading | Russian podcast | Footprint after load / peak |
|---|---:|---:|---:|---|
| Turbo | 5.54 | 6.79 | 7.98 | 0.05 / 0.69 GB, see below |
| Qwen 1.7B 8-bit | 2.37 | 3.83 | 8.24 | 3.1-3.2 / 5.71 GB |
| Qwen 1.7B 4-bit | 3.83 | 4.60 | 9.61 | 2.5 / 4.99 GB |

WER in percent, first round. Footprint is the test process's
`phys_footprint`, which leaves out Turbo's model in the system's Neural Engine
service ([model efficiency](dictation-model-efficiency.md)).

Per clip, sign test:

| Comparison | Russian reading | English reading | Russian podcast |
|---|---|---|---|
| 4-bit vs Turbo | 15 better, 11 worse (p 0.56) | 17 / 5 (p 0.017) | 7 / 11 (p 0.48) |
| 8-bit vs Turbo | 16 / 4 (p 0.012) | 17 / 3 (p 0.003) | 7 / 10 (p 0.63) |
| 4-bit vs 8-bit | 2 / 11 (p 0.023) | 2 / 4 (p 0.69) | 7 / 10 (p 0.63) |

- 4-bit beats Turbo only in English reading; Russian reading and the podcast
  are not distinguishable at this size. 8-bit beats Turbo in both reading sets,
  and 4-bit is worse than 8-bit in Russian.
- 4-bit saves 0.86 GB of download and 0.7 GB of peak, not half: the peak during
  long clips (podcast clips run to 59 s) is activations, not weights. Between
  clips both stayed under 2.8 GB.
- Latency, rerun with the same probe on October 23 on a quiet machine: the
  median clip took Turbo 1.16 s, 4-bit 1.20 s and 8-bit 1.37 s. Per clip,
  4-bit and Turbo were level (4-bit faster in 54 of 100), 8-bit was slower
  than Turbo in 65 of 100 (p 0.004, median 1.20× Turbo's time), and 4-bit was
  faster than 8-bit in 68 of 100 (p 0.0004, 0.82× 8-bit's time). A second
  round, under other processes holding the load average near 30, slowed every
  arm and reversed these orderings, so it is not used. The first measurement,
  while another session's training job held the GPU, had 4-bit faster than
  8-bit in 173 of 200 pairs.

## Translation and Rewrite

### Candidates checked

| Model | License | Russian | Fit for this app |
|---|---|---|---|
| [Hy-MT2 7B / 1.8B](https://huggingface.co/tencent/Hy-MT2-7B) (May 2026) | Apache-2.0, no territorial clause | listed | MT-specialized; measured below |
| [Gemma 4 12B](https://huggingface.co/google/gemma-4-12B-it) (May 2026) | Apache-2.0 | 35+ languages, Russian not named | `gemma4_unified`, which mlx-swift-lm 3.32.3 loads only through MLXVLM; ships a 0.27 GB MTP draft model; measured below |
| [Index-Translate 9B / 2B](https://huggingface.co/IndexTeam/Index-Translate-9B) (Sep 28) | Apache-2.0 | card says 150 languages; Russian not confirmed | Card claims FLORES COMET-22 0.8789 against TranslateGemma 12B's 0.8732; Qwen3.5 hybrid attention, no mlx-community conversion; not measured |
| [Nemotron 3.5 Bolt E4B](https://huggingface.co/nvidia/NVIDIA-Nemotron-3.5-Bolt-E4B-BF16) (Oct 5) | OpenMDW-1.1 | tagged `ru`; the card names en, es, fr, de, it, ja | Gemma 4 E4B post-trained by NVIDIA, `gemma4`, so `LLMModelFactory` loads it; thinking on by default, which looped Gemma 4 12B, and its E4B base returned styled duplicates in October; lmstudio-community MLX 4-bit 4.23 GB; not measured |
| [LFM2.5 24B-A2B](https://huggingface.co/LiquidAI/LFM2.5-24B-A2B) (Oct 12) | LFM Open License 1.0, free below $10M revenue | named among 16 languages | MoE with about 2B active, `lfm2_moe` registered in `LLMModelFactory`; `LiquidAI/LFM2.5-24B-A2B-MLX-4bit` 13.6 GB, twice TranslateGemma 12B's 6.65 GB; not measured |
| Apple Translation | system | installed en→ru, en→de here | No style or instructions, so translation only; a UI-less `TranslationSession` needs macOS 26 |
| Apple Foundation Models | system | **no**: 24 languages on macOS 27, none Russian | Out |
| Tower+, tiny-aya, North-Small-Translate | noncommercial | | Out |

The table first came from a search by named model families, which missed Nemotron 3.5 Bolt E4B: it is a general reasoning model, not a translation one. On October 23 a sweep of 30 model publishers' Hugging Face listings since August 1 (text and image-text models) added it and LFM2.5. The rest were too large for a 32 GB Mac, noncommercial or task-specific (vision, parsing, long-document zh/en/ja translation). Two fit but went unmeasured: MiniCPM5 2B, not tagged for Russian, and the vision-first LiquidAI d1 3B. The query, the publisher list and the listings are kept with the receipts below.

### Benchmark

Fifteen new synthetic cases (the October 20 set was not kept): eleven
translations (en↔ru with a Russian-first pair, en↔de, a German input to a
Russian/English pair, a question, a request, a greeting, a paragraph, two
styled) and four Rewrites (Russian and English self-corrections, a question
for the recipient, a formal style). Three runs each, the app's
`Translator.systemPrompt` and `Rewrite.systemPrompt` ported verbatim, Python mlx-lm 0.32.2 and
mlx-vlm 0.7.10, the app's sampling (0.3 / 0.95; Hy-MT2 its card's 0.7 / 0.6 /
top-k 20), M5 32 GB. Graded by hand: a case passes when all three runs keep the
direction and meaning, neither answer nor echo, add nothing, and keep only the
correction. Style strength is not graded. The `native` Hy-MT2 rows translate
with the model card's own instruction and the correct target supplied, as an
app-side language detector would; their Rewrites use the app prompt.

| Arm | Translation, of 11 | Rewrite, of 4 | Median / p90 | Peak |
|---|---:|---:|---|---:|
| TranslateGemma 12B (shipping) | 10 | 2 | 3.67 / 5.35 s | 7.5 GB |
| Gemma 4 E2B (shipping) | 7, plus 2 echoes the app retries | 2 | 0.49 / 0.83 s | 3.3 GB |
| Gemma 4 12B | 8 | 4 | 5.01 / 9.04 s | 7.6 GB |
| Hy-MT2 7B, app prompt | 3, plus 1 echo | 2 | 2.46 / 3.82 s | 4.8 GB |
| Hy-MT2 7B, native | 9 | 2 | 1.76 / 4.40 s | 4.8 GB |
| Hy-MT2 1.8B, native | 5 | 0 | 0.48 / 1.02 s | 1.7 GB |

Python timings without the app's [prompt-head reuse](local-translation.md#reused-instructions-2026-10-22), so TranslateGemma's
first token (median 2.25 s) is mostly prefill the app no longer repeats.

- **TranslateGemma 12B** reordered the English CI sentence into a different
  claim ("Завтра утром я очищу ... сборка перестанет выдавать ошибки") in 3 of 3
  runs, turned "смержу" into "проверю", and opened the formal Rewrite with
  "Pete,", a recipient the notes never name, taken from the prompt's own
  example, in 3 of 3.
- **Gemma 4 E2B** repeated the [October findings](local-translation.md#benchmark-2026-10-20): English sentences echoed under
  a Russian-first pair, German came out in English, the self-correction kept
  both times ("в три часа нет, в четыре"), "Пети," in the wrong case.
- **Gemma 4 12B** wrote the best Rewrites (all four, including "Возьми с собой
  отчёт" where others kept "Пусть возьмёт"), but looped in empty thought
  channels on the German input in 3 of 3 runs and, given a style, returned the
  styled translation followed by a copy in the other language in 5 of 6. The
  app's hand-written Gemma 4 turn format gave the same result. Both failures
  are the shape Gemma 4 E4B showed in October.
- **Hy-MT2 7B** does not follow the app's direction rule: under the app prompt
  English stayed English, paraphrased, so the echo retry cannot catch it.
  Its Rewrite translated the English notes into Russian and invented "Марк"
  from the prompt's example. With the target supplied it translates well and
  twice as fast as TranslateGemma, but with grammar errors ("на следующую
  четверг" 3 of 3) and "Abrechnungskodex" for billing code.
- **Hy-MT2 1.8B** produced broken Russian ("Я очистим", "Четвернойкальные") and
  nonsense Rewrites.

### Speculative decoding

TranslateGemma 12B, Gemma 3 270M and TranslateGemma 4B share one
`tokenizer.json`. Greedy, two interleaved rounds of the fifteen prompts: a 270M
4-bit draft was faster in 19 of 30 pairs with 2 draft tokens (median speedup
1.03×) and 9 of 30 with 3 (0.95×); 36% of tokens came from the draft. The
paragraph came out reworded in all four of its draft runs; every other draft
run matched the plain output. Not worth adding.

mlx-swift-lm 3.32.3, pinned on October 22, also has `MTPSpeculativeTokenIterator`
and a `gemma4_unified_assistant` drafter for Gemma 4 12B; its
[PR 415](https://github.com/ml-explore/mlx-swift-lm/pull/415) reports about 62%
acceptance and 1.59× on the 31B. Measured for the 12B in the next section.

### Gemma 4 12B, second round

Twenty-three cases: the fifteen above plus German, French and Spanish inputs to
a Russian/English pair, two more styled translations (en↔de), a formal one
(ru→en), a Rewrite beside a received message and a Rewrite of mixed
Russian-English notes. Three runs each, the same grading, Python mlx-vlm
0.7.10 and mlx-lm 0.32.2. Two changes were tried, alone and together:

- **Channel mask**: a logit bias of -1e9 on `<|channel>` and `<channel|>`
  after the chat template's empty thought channel. In the app this is a
  `LogitProcessor` passed through `GenerationComponents`.
- **Style fix**: rule (5) of `Translator.systemPrompt` gains "Output only that
  restyled translation, once: never the literal translation and never a second
  version." Adding "as one version" to the closing line changed nothing.

| Arm | Thought-channel loop | Two versions, of 15 styled runs | Third language into Russian, of 12 |
|---|---:|---:|---:|
| Gemma 4 12B | 2 of 69 runs | 15 | 10 |
| + mask | 0 | 15 | 12 |
| + style fix | 2 | 3 | 10 |
| + mask and style fix | 0 | 3 | 12 |
| TranslateGemma 12B (shipping) | 0 | 5 | 12 |
| TranslateGemma 12B + style fix | 0 | 0 | 12 |
| Gemma 4 E2B (shipping), either prompt | 0 | 0 | 0 |

The mask ends the loop and the style fix ends the duplicate in every styled
case but one: English to German with a casual style still came back as a
literal German sentence and a restyled copy in 3 of 3 runs, under both
wordings.

Cases passing in all three runs:

| Arm | Translation, of 17 | Rewrite, of 6 |
|---|---:|---:|
| Gemma 4 12B, mask and style fix | 16 | 6 |
| TranslateGemma 12B, shipping prompt | 14 | 3 |
| TranslateGemma 12B, style fix | 15 | 3 |
| Gemma 4 E2B, shipping prompt | 11, plus 2 echoes the app retries | 3 |

- Gemma 4 12B's one failure is the German duplicate. Its Rewrites were the only
  ones to answer the received message as the author ("Марк, пятница подходит,
  но только после обеда. Пришли повестку заранее.") where TranslateGemma kept
  "Пусть пришлёт" and Gemma 4 E2B wrote "Mark" in Latin script.
- TranslateGemma 12B also returns two versions with a style today (English to
  German 3 of 3, Russian to formal English 2 of 3), which the style fix removed
  in 15 of 15 styled runs. With it the German case came back literal rather
  than restyled, and misspelled "Budget" as "Budet" in every run, so it still
  fails. The CI-sentence reordering, "смержу" turned into "проверю" and the
  invented "Pete," recur.
- Gemma 4 E2B translated every German, French and Spanish input into English
  under a Russian/English pair, 12 of 12, against the prompt's rule; the echo
  retry cannot catch it because the output is not the input.

Draft-model speed, through the app's Swift stack: a temporary release-mode
XCTest loaded the target with `VLMModelFactory` and
`mlx-community/gemma-4-12B-it-assistant-4bit` (0.27 GB, the drafter for the
non-QAT 4-bit target) with `MTPDrafterModelFactory`, then decoded the 23
prompts greedily with the mask, without a draft and with blocks of 3 and 4,
interleaved, two rounds. Another session's training job held the GPU at 98%
throughout, so only ratios inside the process count:

| Block | Accepted drafts | Faster than plain | Decode speedup | Total speedup | Same text |
|---|---:|---|---:|---:|---|
| 3 | 64% | 35 of 46 (p 0.0005) | 1.23× | 1.07× | 44 of 46 |
| 4 | 54% | 33 of 46 (p 0.005) | 1.27× | 1.07× | 44 of 46 |

The total gained little because these runs prefilled the whole prompt; with
the app's prompt-head reuse the drafter's total speedup is 1.29× (below).

Clean latency, October 23: the same 23 prompts through the app's own path for
each model (`LLMModelFactory` for TranslateGemma, MLXVLM with the mask for
Gemma 4 12B), with `MLXLoader.PromptHeads` reusing the instructions as the app
does, the app's sampling (0.3 / 0.95), one warm-up pass building the heads,
then one measured pass; each arm in a fresh process, two rounds in reversed
order, no other compute job running. Peak is MLX's in the Swift process, so it
reads higher than the Python peaks above.

| Arm | Median / p90 | First text | Decode | Peak |
|---|---|---|---:|---:|
| TranslateGemma 12B (shipping) | 3.63 / 6.85 s | 1.06 s | 10.3 tok/s | 8.06 GB |
| Gemma 4 12B | 3.90 / 7.21 s | 1.18 s | 8.8 tok/s | 7.96 GB |
| Gemma 4 12B + drafter (block 3) | 2.83 / 5.84 s | 0.95 s | 12.8 tok/s | 8.20 GB |

Per prompt, the drafter made Gemma 4 12B faster in 42 of 46 runs (p 5e-9,
median 1.29×) and faster than TranslateGemma in 32 of 46 (p 0.011, 1.18×);
without it Gemma 4 12B and TranslateGemma were level (20 of 46). Every run
reused its prompt head, drafts were again accepted at 64%, and outputs matched
the quality round, including the German duplicate. GPU utilization had a
median of 91%, all of it these runs.

Adopting it would take: loading `gemma4_unified` through MLXVLM, since
`LLMModelFactory` does not register it; the channel mask; registering the
drafter; the style fix; and its license is Apache-2.0 rather than the Gemma Terms.

## What this suggests

- Dictation, above 16 GiB: keep Qwen3-ASR 1.7B 8-bit; 0.6B 4-bit is unusable.
- Dictation, 16 GiB and below: 4-bit is not worth a catalog entry (paired
  app-path run above). If Qwen is to be offered at 16 GiB, the case is for the
  shipping 8-bit: clearly more accurate than Turbo in reading, about 20% slower
  per clip, and 5.7 GB at peak beside the translation model.
- An optional user vocabulary passed as Qwen context is the cheapest measured
  quality gain: a one-argument change, with an effect limited to the words it
  names. Keep it short; whether a long list costs latency is unmeasured.
- Translation: Hy-MT2 7B would need app-side direction detection and a second
  model for Rewrite. Gemma 4 12B with the channel mask and the style fix passed
  more cases than TranslateGemma 12B, especially in Rewrite, at the same memory
  tier, and with its drafter answered a median 1.18× faster per prompt;
  replacing the default needs the integration listed above.
- The style fix, applied to `Translator.systemPrompt`, was checked live: a
  temporary XCTest ran the five styled cases three times each through
  `Translator.translate` (claude, codex, grok) and the local engine
  (TranslateGemma 12B, Gemma 4 E2B): no run
  of the 75 returned two versions, and every CLI applied the style. Codex
  answered "слушай скинь мне доки по апи до вечера плиз" with a formal Russian
  sentence instead of English in 4 of 9 runs, and in 4 of 6 with the prompt
  before the fix, so that failure predates it. agy was not run.
- The shipping prompts have failures of their own: TranslateGemma's formal
  Rewrite takes the example's name, and both shipping models alter meaning in
  single cases. Prompt changes need the live XCTest check described in
  `CLAUDE.md`.

Caveats: one style per direction in translation. The ASR corpus is read speech plus 20 podcast clips; code-switched Russian-English
speech has no public benchmark for these models
([CS-FLEURS](https://arxiv.org/abs/2509.14161) evaluates Whisper only).
Transcripts, outputs and summaries are kept outside the repository under
`~/.local/state/agent-artifacts/translate-like-me/local-model-candidates-2026-10-22/`.

---

## November 15, 2026 follow-up

A second sweep over Hugging Face speech-recognition and text/multimodal releases
created or ported to MLX between October 22 and November 15 evaluated every open
checkpoint supporting both Russian and English that fits a 16-32 GB Mac under a
commercial-compatible license. After these runs, `Fluid Speech Pro (8-bit)` was
added to `DictationModel` (verbatim mode, alongside `Whisper large-v3-turbo` and
`Qwen3-ASR 1.7B`), and `TranslateGemma 12B` was retired from `LocalModel`,
leaving `Gemma 4 12B` and `Gemma 4 E2B`.

### Screened out before live runs

- **No Russian speech or text:** `LiquidAI/LFM3-Audio-2B` and `LFM3-Omni-2B`
  (Russian is listed among the 16 text languages, not in the speech locales),
  `salesforce-sovereign-intelligence/SOV-Transcribe-1` (7 Western European
  languages, 15.6 GB in 4-bit), `IndexTeam/Index-Translate-omni` (zh/en speech),
  `AlmawaveLabs/Velvet2-3B-Speech`, `FluidInference/nemotron-3.5-transcribe-lite-coreml`,
  `Musci-research/Musci-ASR-2.4B` (`en` only).
- **License or size:** `pfnet/plamo-3-translate` (`PLaMo Community License`
  registration, revenue cap and mandatory UI badge; MT-only),
  `translated/Lara-4-Mini-Base` and `ConwayResearch/Underdog-*` (`CC-BY-NC*`),
  `nvidia/NVIDIA-Nemotron-3.5-Transcribe-30B-A4B` (~18 GB 4-bit),
  `FermionResearch/Phonon-2.5` (8.67% Russian FLEURS WER on its own card).

### Dictation benchmark

Same 100 scored clips (`audioSha256` verified identical to October 22), same
normalization and production padding (`>= 1 s` plus `500 ms` quiet tail), plus
an 8-clip synthetic mixed-term set (`4` Russian Milena, `4` English Samantha,
`16` total occurrences of `Veedma`, `Veryfi`, `Wiltodelta`, `Rota`, `Qwen3-ASR`,
`WhisperKit`, `Claude Code`, `Antigravity`), Python `mlx-audio` 0.6.5 on M-series
Apple silicon (`vm.loadavg` `{3.83, 12.45, 22.17}`, GPU utilization `80%` at
start). The APFS-cloned shipping `Qwen3-ASR 1.7B 8-bit` reproduced its October
WER to two decimals in the same batch.

| Arm | Download | Peak | Russian reading | English reading | Russian podcast | Podcast Latin terms | Empty of 100 | Median ru / podcast |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| `Qwen3-ASR 1.7B` 8-bit (shipping, plain) | 2.47 GB | 3.89 GB | 2.64 | 3.83 | 7.98 | 6 / 16 | 0 | 3.36 / 6.33 s |
| `Qwen3-ASR 1.7B` 8-bit, 8-term glossary | 2.47 GB | 3.89 GB | 2.37 | 3.94 | 8.24 | 6 / 16 | 0 | 2.99 / 6.26 s |
| [`Fluid Speech Pro` 8-bit](https://huggingface.co/FluidVoice-Labs/fluid-speech-pro-mlx) (`aeb1d4e43487`), verbatim | 0.75 GB | 1.55 GB | 4.22 | 5.26 | 7.12 | 11 / 16 | 0 | 0.53 / 1.06 s |
| `Fluid Speech Pro` 8-bit, Clean mode | 0.81 GB | 1.49 GB | 3.30 | 5.70 | 7.81 | 11 / 16 | 0 | 0.67 / 1.00 s |
| [`Nemotron Unified 0.6B` 8-bit](https://huggingface.co/mlx-community/nemotron-labs-unified-asr-0.6b-8bit) (`b7108f135cd7`), `auto` | 0.74 GB | 1.55 GB | 5.80 | 5.48 | 9.79 | 10 / 16 | 2 | 0.47 / 1.13 s |
| `Nemotron Unified 0.6B` 8-bit, oracle language | 0.74 GB | 1.51 GB | 3.56 | 5.48 | 9.01 | 9 / 16 | 0 | 0.38 / 0.63 s |
| [`Musci-ASR-qwen-1019`](https://huggingface.co/Musci-research/Musci-ASR-qwen-1019) 8-bit, plain | 2.48 GB | 3.89 GB | 13.59 | 5.81 | 8.76 | 8 / 16 | 3 | 1.97 / 4.57 s |
| `Musci-ASR-qwen-1019` 8-bit, 8-term glossary | 2.48 GB | 3.89 GB | 4.22 | 7.78 | 8.33 | 7 / 16 | 0 | 2.26 / 4.08 s |

- **`Fluid Speech Pro` 8-bit** (`CC-BY-4.0`, 25 European languages) beat
  `Whisper large-v3-turbo` (`5.41 / 7.01 / 7.98`) and `Whisper large-v3`
  (`4.88 / 5.91 / 10.30`) across all three groups at `RTF = 0.047` (about 6x
  faster than Qwen in the same run), and matched Qwen's oracle Latin-term recall
  (`11/16`) on Podlodka without a glossary. Clean mode lowered Russian reading
  WER to `3.30%` while deleting conversational fillers (`"ну"`, `"там"`) that
  verbatim Podlodka references count as omissions (`7.81%`). Like Parakeet, TDT
  takes no text glossary (`2/8` on custom English names against Qwen+glossary's
  `8/8` at `0.00%` WER), so custom spellings rely on post-ASR `spoken -> written`
  replacements, and `Whisper large-v3-turbo` remains necessary for the 74
  non-European languages.
- **`Musci-ASR-qwen-1019`** (GRPO fine-tune of `Qwen3-ASR 1.7B`, `Apache-2.0`)
  regressed severely: it returned `""` on 3 of 40 Russian FLEURS sentences,
  conjugated `"течут"`, spelled numbers out in words (`"fifty three"`, `"six
  thirty"`), leaked a capitalized `Language English<asr_text>` header on
  glossary input, and on `en_us-1853` regurgitated the entire system glossary in
  place of the spoken sentence.
- **`Nemotron Unified 0.6B` 8-bit** (`OpenMDW-1.1`) corrupted sentence-initial
  Russian tokens (`"Timotно"`, `"Na vidimo"`) and returned `""` on 2 of 100
  clips (`ru_ru-1821`, `podlodka-0`) when `language="auto"` was used.

### Translation and Rewrite benchmark

Same 23 cases as the October 23 second round (`17` translations, `6` Rewrites),
3 runs each (`69` decodes per arm), shipping `Translator.systemPrompt` (with the
rule (5) single-version clause and echo retry) and `Rewrite.systemPrompt`,
`temperature = 0.3`, `top_p = 0.95`, Python `mlx-lm` 0.32.3.dev18 and `mlx-vlm`
0.7.12 without prompt-head KV reuse.

| Arm | Download / Peak | License | Translation, of 17 | Rewrite, of 6 | 3rd lang -> `ru`, of 12 | Median / p90 |
|---|---|---|---:|---:|---:|---|
| `Gemma 4 12B` + mask + drafter (Oct 23 Swift ref.) | 7.01 / 7.58 GB | Apache-2.0 | 16 | 6 | 12 | 2.83 / 5.84 s (Swift) |
| `TranslateGemma 12B` + style fix (retired) | 6.65 / 7.49 GB | Gemma Terms | 15 | 3 | 12 | 3.63 / 6.85 s (Swift) |
| `Gemma 4 E2B` (shipping light tier) | 3.58 / 3.27 GB | Apache-2.0 | 13 (with retry) | 3 | 0 | 0.49 / 0.83 s |
| [`Qwen3.5-9B` 4-bit](https://huggingface.co/mlx-community/Qwen3.5-9B-4bit) (`<think>` closed + masked) | 5.98 / 5.90 GB | Apache-2.0 | 13-14 | 6 | 9 | 1.86 / 2.78 s |
| [`Nemotron 3.5 Bolt E4B` 4-bit](https://huggingface.co/lmstudio-community/NVIDIA-Nemotron-3.5-Bolt-E4B-MLX-4bit) (`thinking=False` + mask) | 4.23 / 4.80 GB | OpenMDW-1.1 | 9 | 5 | 9 | 0.93 / 1.49 s |
| [`Qwen3.5-4B` 4-bit](https://huggingface.co/mlx-community/Qwen3.5-4B-4bit) (`<think>` closed + masked) | 3.06 / 3.29 GB | Apache-2.0 | 7 | 4 | 5 | 1.14 / 1.95 s |
| [`LiquidAI LFM3-1.7B` 8-bit](https://huggingface.co/LiquidAI/LFM3-1.7B-MLX-8bit) (`<think>` closed + masked) | 1.86 / 2.31 GB | LFM 1.0 | 1 | 1 | 0 | 1.00 / 6.62 s |
| [`Index-Translate-2B` 4-bit](https://huggingface.co/zerodegress/Index-Translate-2B-MLX-4bit), app prompt | 1.08 / 1.87 GB | Apache-2.0 | 7 (13 retries) | 0 | 0 | 0.40 / 0.61 s |
| `Index-Translate-2B` 4-bit, native Chinese MT prompt (oracle target) | 1.08 / 1.87 GB | Apache-2.0 | 13 | 0 | 12 (oracle) | 0.26 / 0.55 s |

- **`Qwen3.5-9B` 4-bit** matched `Gemma 4 12B`'s `6/6` in Rewrite with zero
  reasoning loops and zero styled duplicates (`t-en-de-style` included) at
  `5.90 GB` peak, but trailed in Russian translation morphology (`"я очистю"`,
  `"Построение завершается с ошибкой"`, `"на следующую четверг"`, and `3/3`
  French echoes on `t-fr-third`).
- **`Nemotron 3.5 Bolt E4B` 4-bit** improved substantially over `Gemma 4 E2B` on
  Rewrite (`5/6` vs `3/6`) and third-language routing (`9/12` vs `0/12`), but
  under `enable_thinking=False` still emitted two-line `<literal>\n<restyled>`
  duplicates on `15/15` styled runs and mistranslated `"Could you send me the
  signed contract"` as `"Подтвердите мне подписанный контракт"`. Appending
  Gemma 4 12B's `<|channel>thought\n<channel|>` leaked English reasoning into
  the visible answer; enabling `<|think|>` fixed the styled duplicates and the
  request phrasing at the cost of `6.8-14.0 s` (`210-392` reasoning tokens) per
  sentence, 2.4-5x slower than `Gemma 4 12B + drafter`.
- **`LiquidAI LFM3-1.7B` 8-bit** leaked plain-text chain-of-thought into its
  answers up to the token cap, answered input questions as a chatbot, inverted
  the Russian spoken self-correction (`"в три часа, а не в четыре"` in `3/3`),
  and translated Russian Rewrite notes into English.
- **`Index-Translate-2B` 4-bit** scored `0/6` on Rewrite (translating English
  notes into Russian and copying the prompt's one-shot `"Петя, отчёт..."`
  example verbatim), and even under its native Chinese MT template leaked hanzi
  into Russian (`"Три季度льные показатели"` in `3/3`).

Receipts, scripts and raw outputs for the November 15 runs are kept under
`~/.local/state/agent-artifacts/translate-like-me/local-model-candidates-2026-11-15/`.

---

## December 30, 2026 follow-up: TelegramMessenger/TinyASR

Evaluated [`TelegramMessenger/TinyASR`](https://huggingface.co/TelegramMessenger/TinyASR)
(revision `0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239`) with its pure-Rust,
zero-dependency runtime [`dkaraush/tinyasr`](https://github.com/dkaraush/tinyasr)
(v10, `edition = "2024"`, `#![deny(unsafe_code)]`; relicensed from GPL-3.0 to
`Apache-2.0` on December 29, 2026; Silero VAD `MIT`; trained primarily on
YODAS v3 `CC-BY-3.0`). No app source, catalog entry or setting was changed.

### Architecture and packaging fit

- **38 per-language/family INT4 Zipformer/Zapformer packs** (`*.tzf.gz`,
  `28.7-37.9 MiB` each, covering 74 ISO languages / 75 with script variants),
  paired with `tinylid.bin.gz` (`3.70 MiB`, 78 languages), `silero_vad.onnx.gz`
  (`1.85 MiB`) and optional `tinypar.tpar.gz` (`0.68 MiB`).
- **One language per recognition (v10):** `tinyasr_file_new` and
  `tinyasr_session_new` require exactly one language code and never guess;
  automatic detection requires running `tinylid_detect` first and routing to
  the matching pack. Common pairs such as `en+de`, `en+fr`, `en+ja` or `ru+de`
  span 2-3 separate packs (`fr-de` omits the English token block; `ja`, `zh`,
  `ko`, `he`, `ar` are standalone packs).
- **CPU-only SIMD execution** (ARM NEON/`dotprod`/`i8mm`, no MLX/Core ML or
  GPU contention with local Gemma 4), live streaming (`Session`) plus
  full-context second pass (`beam = 4`), punctuation, word timestamps and
  Aho-Corasick BPE shallow-fusion context biasing (`set_context_phrases`).
- **Language coverage:** covers 74 of Whisper's 100 codes (omits 29, including
  `ca`, `eu`, `gl`, `tl`, `sw`, `mt`, `ne`) and adds `ku`, `ky`, `nb`, `or`.

### Dictation benchmark

Compiled `dkaraush/tinyasr` in `--release` and ran `en-ru-uk.tzf` (`31.85 MiB`
gz) + `tinylid.bin` (`3.70 MiB` gz) + `silero_vad.onnx` (`1.85 MiB` gz) on the
exact same pinned 100-clip FLEURS/Podlodka corpus (`audioSha256` verified 100%
identical to October 22 and November 15) plus the 8-clip synthetic Victor
glossary set, full-context file mode (`beam = 4`), automatic language selection
via `tinylid_detect` restricted to `en,ru`. Wall-clock latency is omitted
because the host carried heavy background CPU load (`vm.loadavg` `660-1014`)
during the run; upstream reports ~120-155x realtime on Apple Silicon (M5 Pro,
4 threads).

| Arm | Download | Peak footprint | Russian reading | English reading | Russian podcast | Podcast Latin terms | Victor glossary (16) | Empty of 100 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `Qwen3-ASR 1.7B` 8-bit (Nov 15 ref., plain / glossary) | 2.47 GB | 3.89 GB | 2.64 / 2.37 | 3.83 / 3.94 | 7.98 / 8.24 | 6 / 16 (oracle 11 / 16) | 1 / 16 (glossary 10 / 16) | 0 |
| `Fluid Speech Pro` 8-bit (Nov 15 ref., verbatim) | 0.75 GB | 1.55 GB | 4.22 | 5.26 | 7.12 | 11 / 16 | 2 / 16 | 0 |
| `Whisper large-v3-turbo` Core ML (Oct 20 ref.) | 0.63 GB | - | 5.41 | 7.01 | 7.98 | - | - | 0 |
| `TinyASR en-ru-uk` (`auto` via `tinylid`) | 37.4 MiB | 0.23 GB | 2.90 | 9.64 | 9.79 | 9 / 16 | 1 / 16 | 0 |
| `TinyASR en-ru-uk` + 8-term Victor glossary (28 clips) | 37.4 MiB | 0.22 GB | - | - | 9.96 | 9 / 16 | 6 / 16 | 0 |
| `TinyASR en-ru-uk` + clip oracle terms (28 clips) | 37.4 MiB | 0.22 GB | - | - | 9.53 | 12 / 16 | 6 / 16 | 0 |

Peak footprint for TinyASR is macOS `/usr/bin/time -l` `peak memory footprint`
(`maxRSS` `186 MB`); Qwen and Fluid peaks are MLX process allocations from
November 15.

- **`tinylid` accuracy:** `108/108` (`100%`) across all scored FLEURS, Podlodka
  and Victor glossary clips when restricted to `en,ru`.
- **Russian reading (`2.90%` WER):** nearly matched `Qwen3-ASR 1.7B` (`2.64%`)
  and beat `Fluid Speech Pro` (`4.22%`) and `Whisper large-v3-turbo` (`5.41%`).
  Punctuation occasionally split single sentences mid-clause, and two clips
  dropped an opening word (`ru_ru-1794` `"Цивилизация"`, `ru_ru-1900` `"В"`,
  consistent with upstream beam-search drops reported in `dkaraush/tinyasr#135`).
- **English reading (`9.64%` WER):** trailed all three shipping models
  (`Qwen 3.83%`, `Fluid 5.26%`, `Turbo 7.01%`), corrupting both proper nouns
  and ordinary phrases (`"right"` -> `"ripe"`, `"Solar System"` -> `"soul is
  just"`, `"deep holes"` -> `"depoles"`, `"Casablanca"` -> `"Kasabanka"`).
  Upstream `benchmark.html` shows the same gap on English (`LibriSpeech other`
  `8.30%` vs Parakeet v3 `3.47%` / Turbo `3.63%`) and Western European
  languages (`de`, `fr`, `es`, `it`, `pt`, `nl` trailing by `1.5-4.5` pp WER).
- **Conversational Russian (`9.79%` WER on Podlodka):** trailed all three
  shipping models (`Fluid 7.12%`, `Qwen 7.98%`, `Turbo 7.98%`), matching
  upstream `GOLOS crowd` (`16.69%` vs Parakeet v3 `3.08%` / Turbo `13.97%`).
  Because `en-ru-uk` keeps the English token block open for Russian, Latin
  technical terms still came through (`9/16` plain, `12/16` with oracle terms).
- **Context biasing (`set_context_phrases`):** raised Victor glossary exact
  matches from `1/16` to `6/16` (rescuing `Claude Code`, `Antigravity` in both
  Russian and English, `rota` and `Whisperkit`) vs `Fluid Speech Pro`'s `2/16`,
  but trailed `Qwen3-ASR + glossary` (`10/16`) on unfamiliar or transliterated
  names (`Veedma`, `Wiltodelta`, `Veryfi`, `Qwen3-ASR`). Upstream
  `dkaraush/tinyasr#134` also tracks context biasing failing on some
  non-English languages in multi-language packs (observed on `it` in
  `en-es-it-pt`), and `#127` tracks unbounded open-region memory growth in live
  sessions when VAD triggers without emitted words.
- **Where TinyASR beats `Whisper large-v3-turbo`:** upstream `benchmark.html`
  shows large gains on several non-European and lower-resource languages absent
  from Fluid Speech Pro (`ar` `5.0%` vs `10.1%`, `hi` `10.4%` vs `30.3%`,
  `he` `20.3%` vs `28.5%`, `vi` `6.8%` vs `9.5%`, `cs` `7.5%` vs `11.6%`,
  `uk` CV17 `8.6%` vs `13.4%`, plus Turkic and Caucasian languages).

### Fit for Translate Like Me

Not adopted as a replacement for `Fluid Speech Pro`, `Whisper large-v3-turbo`
or `Qwen3-ASR 1.7B`: on Apple Silicon Macs the ~37 MiB / 230 MB footprint does
not justify the quality regression on English and conversational Russian, nor
the UX and caching complexity of dynamically downloading and routing across 38
separate language packs. Worth revisiting only as an optional engine if live
streaming during hold, an ultra-lightweight 8 GB / instant-onboarding preset,
or stronger non-European accuracy beyond Whisper Turbo becomes a product
priority.
