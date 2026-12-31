---
paths:
  - "crates/tlm-core/src/dictation/**"
  - "crates/tlm-core/src/audio/**"
  - "crates/tlm-core/src/models/**"
  - "crates/tlm-core/src/selection/**"
  - "crates/tlm-platform/src/audio*"
  - "crates/tlm-platform/src/option_gesture.rs"
  - "crates/tlm-core/tests/**"
  - "crates/tlm-platform/tests/**"
  - "Sources/TranslateLikeMe/Dictation*.swift"
  - "Sources/TranslateLikeMe/HotKeyManager.swift"
  - "Sources/TranslateLikeMe/Shortcut*.swift"
  - "Sources/TranslateLikeMe/LastResults.swift"
  - "Sources/TranslateLikeMeBridgeKit/BridgeModels.swift"
  - "Tests/TranslateLikeMeTests/Dictation*.swift"
  - "Tests/TranslateLikeMeTests/OptionKeyGestureTests.swift"
  - "scripts/*ictation*"
  - "scripts/check-qwen.py"
  - "docs/dictation*.md"
description: "Minimal local dictation: model, recording lifecycle, cancellation, and caret delivery"
---

# Local dictation

Product scope: `docs/dictation-feature-plan.md`. Implementation and verification:
`docs/dictation.md`. A small curated local ASR catalog, automatic detection within each model's languages,
one Option hold key, automatic microphone selection (following non-Bluetooth system inputs and bypassing Bluetooth to built-in or wired local hardware when available) unless one is chosen in Settings, no cleanup LLM. Settings has a dedicated
Dictation pane. Model selection is a user decision; keep it.
Compute-policy findings and the reproducible synthetic benchmark:
`docs/dictation-model-efficiency.md`.

- `DictationModel` lists Fluid Speech Pro 8-bit (`fluid-speech-pro`, 25 European
  languages, verbatim mode), Whisper large-v3-turbo (99 languages, the upstream
  model name including its version) and Qwen3-ASR 1.7B 8-bit (30 languages), in
  coverage tie-break order. Fresh profiles select Fluid Speech Pro across all
  memory sizes, unless `DictationModel.covering` finds another model recognizes
  more of the suggested pair (such as Turbo for `ja/en` or `am/en`); existing
  valid choices remain authoritative. The Speech model section names pair
  languages the selected model cannot recognize and offers the better-covering
  model; Fluid Speech Pro's `fluidSpeechCodes` and Qwen's `qwenLanguages` are
  checked by `DictationLanguageAuditTests`.
  `DictationLanguagePreference.identifiers` includes partial single-language
  rows for model recommendations, Settings warnings and recognition, falling back to
  `Languages.systemSuggestions` when no pair language is configured. Canonicalize
  configured and native language codes through Foundation before resolving the active
  model inventory; return the supported subset in its native spelling while keeping
  malformed or all-unsupported identifiers unrestricted. Both runtimes apply finite logit
  preferences during language selection (`log(4)` normally; on short utterances with
  `activeSamples <= DictationLanguagePreference.shortSpeechSamples` = `18_432` / `1.152 s`,
  `shortWhisperLogWeight = log(20)` on Whisper and `shortQwenLogWeight = log(64)` with
  `noSpeechBoost = log(16)` on Qwen `language None` so the `log(4)` non-speech margin holds),
  never a language or script ban.
  `DictationWhisper.detectLanguage` adds it to the language tokens of the first
  window. Qwen matches prefixes with its active tokenizer and
  stops applying the preference before text. Native MLX sampling tests need Metal
  kernels even in a CPU device scope. CI builds them before tests and supplies
  `TLM_QWEN_METALLIB`; a configured but missing library must fail. Details and evidence:
  `docs/dictation-language-detection.md`.
  Qwen uses native MLX on the GPU, with no Python requirement. Parakeet Ultra
  was removed; its saved raw value falls back to Turbo, as do removed Small and Large v3 choices.
  Preserve Turbo and its existing cache for absent or unknown preferences.
  Turbo runs on MLX (`DictationWhisper`, 4-bit). Silero stays CPU-only.
  An installation of its former Core ML build keeps running through WhisperKit
  (`Runtime.whisperCoreML`, `DictationWhisperLanguage`) until the MLX update is
  active; keep that path while such installations can exist. Core ML measurements:
  `docs/dictation-model-efficiency.md`.
- Evaluate a deep MLX encoder every few layers (`WhisperAudioEncoder`): as one graph
  its intermediates pile up and peak memory rises (1.48 GB against 0.88 for Whisper).
- `scripts/check-dictation-e2e.py` failed at its first window-title assertion in a locked
  session, also on unchanged code: run it with the screen unlocked.
  The selected model persists while disabled without preparing assets or requesting
  permissions. An enabled change prepares it automatically; a change during
  preparation cancels and unwinds before preparing the latest selection. Block
  changes during capture, recognition and cancellation. Keep old downloads, but
  unload the old runtime before loading another model.
- `DictationEngine` delegates Whisper (`DictationWhisper`), Fluid Speech Pro
  (`DictationFluidSpeech`) and Qwen (`DictationQwen`) to their own actors.
  Whisper keeps the most probable of its temperature retries, never the last, and
  decodes a short utterance with and without the glossary (`docs/dictation.md`).
  Fluid Speech Pro stages its patched Parakeet runtime config and split 8-bit
  base weights in disposable temporary storage, installs its `FrameCleaner`
  (`fv_insert`) and pointwise subsampling frame masks on `ParakeetModel`, warms
  up on one second of silence, and decodes low-energy 30-second chunks. Qwen
  weights and tokenizer inputs share the pinned snapshot checks. The SDK's
  derived tokenizer.json stays in disposable staging outside that snapshot.
  Qwen's greedy loop runs in the calling task, checks cancellation per token,
  and synchronizes GPU work before returning. Past the language prefix
  (`DictationLanguagePrefix.reach`) it queues the next step before reading the
  current token; loading ends with a one-second silent warm-up. Use the SDK's low-energy 30-second
  chunks and fresh decoder caches, joined through `DictationTextSpacing.joinChunks`
  so unspaced scripts (CJK, Thai, Lao, Tibetan, Myanmar and Khmer) do not gain ASCII spaces; reaching the token/repetition backstop reports
  an error, never a partial transcript. When destination, vocabulary or preceding-chunk context is
  present, Qwen runs a two-step decode on `PreprocessedAudio` sharing one `audioTower`
  (`getAudioFeatures`) pass per chunk: detect `DictationQwenDecoding.HeaderOutcome`
  without context first (`.noSpeech` returns `""`, `.language` locks the spoken language with
  `DictationContext.sanitized` `<`/`>`-stripped context in `system`, and `.fallback` decodes
  without context so chunks are never dropped); on single-chunk short utterances with `>= 2`
  preferred languages and a runner-up within `8.0` logits, `ShortChunkRescorer` reuses those
  `audioFeatures` and rewinds `KVCacheSimple` when the primary candidate is non-alphanumeric or
  uncertain (`< -0.12` case-folded word-start log-prob, Turkic `İ`/`ı`-aware), keeping acoustic winners on phonetic
  cognates/loanwords (`arePhoneticCognates`). `DictationContext.combined` pins any user
  `Vocabulary:` header ahead of destination and chunk tails so `capped` never truncates user
  terms. `DictationVocabulary` splits terms on `,`/`，`/`、`/`،`/`;`/`；`/`؛`, feeds user terms into Qwen's `Vocabulary:` header and Whisper's
  previous-text prompt (`< specialTokenBegin`, capped at 64 tokens; never feed window/app
  metadata into it), applies explicit `spoken -> written` / `spoken → written` rules in one
  longest-match word-boundary, Turkic-casefolding and unspaced-script-aware pass, and then runs
  `DictationVocabularyFuzzy` across unlocked segments to normalize split/hyphenated compounds,
  same-script phonetic near-misses, and cross-script transliterations/inflections (preserving Korean
  particles and common lowercase words) on all three models. `DictationContext.live()` reads only the current destination snapshot
  concurrently with speech detection and retains no user text across utterances; only
  `DictationContext.chunkContext` carries preceding
  chunks within one `>30 s` recording. Installation and offline checks:
  `docs/qwen-integration.md`.
  Model and tokenizer revisions
  are pinned. `ModelSnapshot` checks every required Core ML component and
  hashes existing files (except Finder's `.DS_Store`) against the pinned revision's Hub metadata, using SHA-256
  for LFS and Git blob SHA-1 for ordinary files. Remove corrupt files before
  resuming a partial download, preserve good files, and validate the result again;
  a transient `URLError` refetches after the network returns, resuming the SDK's
  `.incomplete` files, until five attempts in a row add no bytes;
  the SDK admits partial caches and trusts matching metadata without rehashing.
  Load only verified local files and suppress SDK transcript logging.
  Validate Whisper tokenizer hashes explicitly; the SDK's literal
  file-pattern cache check only understands directories. Ordinary reload disables
  downloading. `DictationAudioGain.normalize` applies bounded gain (`<= 16x`, target
  `0.30` peak) to quiet captures (`0.003..<0.15` peak) before VAD and recognition while
  leaving near-zero noise floors and normal inputs untouched. Silero (`detectSpeech`)
  checks speech presence and measures active speech windows alongside `400 ms` (`bounds`)
  collars, keeping internal pauses intact; Qwen always trims outer silence around `bounds`
  without Whisper's `8_000`-sample tail, whereas Whisper trims outer silence when excess
  dead air reaches `>= 1 s` outside `400 ms` collars and keeps the `8_000`-sample quiet tail;
  Silero's recurrent state resets per recording. SDK 1.1.1 hardcodes `noSpeechProb`
  to zero, so it cannot substitute for this gate. Keep Whisper's quiet tail for short
  words and timestamp decoding for complete long-clip boundaries. Check free
  storage before preparation, since Core ML ENOSPC can terminate outside Swift.
- `DictationSession` checks identity and phase. A queued meter callback must not
  return recognition to recording. Cancellation suppresses late completions;
  another recording must wait for the previous operation to finish unwinding.
- Capture holds `TranslationActivity` through delivery. The recorder owns only
  its current temporary WAV and deletes it on completion/cancel. Never log audio
  or transcripts. The one exception that keeps them on disk is the hidden `dictationDebug` default
  (off; `DictationTrace`, saved to `Application Support/<bundle id>/DictationDebug`): the
  untouched WAV beside a JSON with the speech bounds, the raw model text and the text after each step.
  Keep the model resident until memory pressure or disabling;
  release after active work. Clear the actor's model reference before an await so
  a new request cannot take a model being unloaded. Await any queued release
  before preparing the next session. Enqueue capture on press; the press reads
  no AX target;
  `DictationCaptureWorker` serializes all engine access and teardown off the UI,
  capturing real-time AUHAL input slices through a pre-allocated
  lock-free SPSC ring buffer (`DictationSinkStream`) and accumulating 100 ms energy
  windows in `DictationAudioFile` so stop-consonant closures cannot set a false room
  floor; stopping flushes pending sink cycles synchronously before closing the WAV.
  The request lock guards state only, never hardware startup. The worker checks
  activity before startup and stops the engine after startup if release arrived
  meanwhile, so release and cancellation never wait on the hardware-start lock.
  The stop task must finalize the WAV before model reload or recognition. Enqueue
  discard on the same queue before another start; never open an idle microphone.
  Flush capture cleanup synchronously at application termination, before exiting.
  Startup findings, the raw prepared input and the rejected idle-ducking cache:
  `docs/dictation-startup.md`.
  Once `recorder.isListening` transitions a hold to `.recording`, `DictationController`
  starts reloading an evicted model asynchronously (`download: false`) in parallel
  with speech, cancelling and awaiting its unwind if the hold is cancelled or fails,
  and still draining the WAV before awaiting model readiness on release.
  Interrupted initial preparation retries after the old task unwinds, never
  reports ready with missing assets, and does not restart during termination.
  Do not reintroduce timed
  eviction without measuring reload latency.
- Capture uses an input-only AUHAL (`AuhalInputGraph`, `kAudioUnitSubType_HALOutput`),
  without voice processing (user decision) and with output bus 0 disabled before binding
  `kAudioOutputUnitProperty_CurrentDevice` to the resolved `AudioDeviceID` (Apple TN2091), so
  Core Audio never constructs a default-device aggregate with the system output or switches a
  Bluetooth headset into HFP while a local microphone is used. Between holds the worker keeps
  the unit initialized (`AudioUnitInitialize`) but stopped (`AudioOutputUnitStop`), with a
  pre-allocated non-interleaved Float32 render context feeding `DictationTapRelay`; it opens no
  microphone (process input-running reads zero). Warm up only with an existing grant, after
  preparation's permission check; rebuild after wake, on an idle configuration
  change, on a microphone choice, or when the resolved input hardware or its format
  differs from the one the unit was built on. `resolve_input_route_with`
  validates the chosen UID, liveness and input channels, else follows a usable
  non-Bluetooth system input, bypassing a Bluetooth system input to a live
  built-in or wired (`usb`/`thunderbolt`/`pci`/`firewire`) local microphone
  before falling back to Bluetooth, without overwriting the saved preference
  (never auto-select Continuity or virtual/aggregate inputs during that bypass). Every
  prepared graph binds its resolved `AudioDeviceID` directly; `follows_system` records only
  selection provenance, and `AudioInputRoute::hardware_identity` normalizes it so synthesized
  `Equatable` compares numeric ID, UID, native rate, channels, data source and transport,
  leaving a bound local microphone uninterrupted when Bluetooth headphones connect or disconnect.
  Snapshot the route after building the graph, never before.
  `TlmAudioObserver` (`audio_macos.m`) forwards topology and selected-device property events
  to the capture queue, unregisters on shutdown and ignores unchanged snapshots.
  Re-prepare an absent idle input when hardware returns. Drain rechecks the route
  and rejects an unexpected stop rather than trusting notification delivery.
  Release during startup records its intentional stop so the queued drain can
  still finalize captured audio. Details and
  hardware coverage: `docs/dictation-device-compatibility.md`.
  Compare the input route resolved at build and the unit's live hardware stream format on bus 1. Re-prepare after
  every stop or discard and drop a graph that failed to start; disabling
  dictation releases the unit, after a hold in progress ends.
  The press mutes the default output (`DictationOutputMute`) only if it was
  unmuted, persisting the device UID until release; release unmutes only if it is
  still muted, resolving its stable UID rather than a potentially reused device id.
  Keep the recovery record if the device is disconnected or unmuting fails;
  retry on launch, idle preparation and before another hold. Never lower volume or
  change it otherwise. Read the hardware stream format from bus 1 input scope and match its
  native sample rate and channel count in Float32 non-interleaved client PCM (TN2091). Write native PCM.
  `DictationAudioLoader` selects one stable channel by non-DC energy and drains finite AVAudioConverter input fully to 16 kHz mono; never
  sum arbitrary input channels or relabel their rate. Tap
  callbacks are explicitly `@Sendable` and never enter the main actor for audio
  writes; the relay forwards only while a hold's sink is attached. The locked sink
  closes before recognition and rejects late writes. Bound capture by frame
  count. While the hold has delivered only digital silence, it may rebuild the graph and
  WAV at most twice after a configuration interruption or a failed `start()`. A
  running graph that delivers no buffer within 1 s is rebuilt from the same
  budget. An exhausted budget fails the hold through one shared path. The
  controller only caps the whole startup at 10 s from the press. Keep output mute ownership through this recovery;
  release/cancel forbids another start. After any nonzero audio, an interruption fails
  instead of recognizing partial audio. Tear down a failed graph, and ignore
  notifications from older graph generations. Buffer arrival and nonzero signal
  are distinct: a zero PCM buffer proves capture activity but must not close
  the recovery window. Do not infer a broken route from silence alone, since a
  hardware-muted headset can deliver a stable zero stream.
- In configuration callbacks, read the current graph from worker state
  inside the capture queue, guarded by the graph generation. `AuhalInputGraph`
  stays confined to the capture queue and frees its `TlmAuhalState`
  only after removing property listeners, stopping I/O and disposing the `AudioUnit`.
  Offline tests drive a fake `InputAudioGraph` rather than
  calling `AudioUnitInitialize` on a `HALOutput` input unit, which triggers a preflight
  `kTCCServiceMicrophone` check in `coreaudiod`.
- Delivery goes wherever keyboard focus is when recognition finishes, in any
  app (user decision 2026-10-20): typing, clicks and app switches during
  recognition no longer retain the result. Translation and Rewrite deliver the
  same way (`architecture.md`); do not reintroduce field-level AX or window
  targets. `SelectionTarget.destination`
  is AX's focused process, else the frontmost app; only a secure text field or
  no process at all retains the result. `SelectionTarget.dictationSnapshot` (250 ms total
  budget) and `dictationTarget` set `AXUIElementSetMessagingTimeout` (up to 200 ms) on every
  returned child `AXUIElement`, require a verified non-secure element for text reads, query ranged text
  before `kAXValueAttribute` fallback (only when `kAXNumberOfCharactersAttribute` is `0...32,768`),
  preserve the verified prefix for insertion if reading after the caret times out,
  and format mid-sentence casing, trailing auto-periods, and spaces around the caret in
  `PasteDelivery.insert` via `DictationInsertion.format` without logging any UI text or titles
  (non-English `NLTagger` `LinguisticData` assets are on-demand and absent on fresh Macs and CI
  runners, where `NLTagger`'s orthographic fallback tags every capitalized German word as `.noun`,
  so German lowercasing checks `GERMAN_COMMON_LOWERCASE` before `NLTagger` and keeps unrecognized
  German words capitalized).
- `PasteDelivery` follows the shared contract in `architecture.md`
  (`SelectionWorkflow`); `insert` snapshots the clipboard just before writing. TransientType keeps clipboard managers from
  reading it. Cancellation still restores. Diagnostics log the destination
  bundle id, pid and read latency, never text. Keep the last transcript in
  `LastResults` for explicit Copy Last Result > Dictation, shared with
  Translation and Rewrite.
- Hold-to-talk is the only recording mode. Default to right Option; the binding
  field accepts left or right Option only. Press begins capture, release finishes
  after a tail of up to one second that catches a last word spoken while letting go
  (`DictationController.liveReleaseTail`; the output stays muted through it); it
  ends early after 300 ms of quiet, never before 200 ms, and runs in full when the
  hold has no room floor at or below -39 dBFS (tracked in unclamped dBFS down to
  -84 dBFS while ignoring pre-signal cold-start zeros) sitting at least
  15 dB under its loudest (`docs/dictation-latency.md`),
  other input during the hold cancels. No toggle, menu-start path or dedicated cancellation key.
  Escape is not registered for recording; every popup registers
  it while visible. Keep the hold monitor alive on press
  or its release will be lost. `OptionKeyGesture` observes local/global NSEvent events.
  Keys, other modifiers, clicks and direct scrolling cancel. Momentum scroll
  events from a previous flick do not cancel the hold. Carbon actions cancel too.
  Repeated flags for the same held Option are ignored, not treated as new input;
  they never rearm a hold already blocked by cancellation.
  Release during microphone startup drains active capture or cancels its pending start;
  asynchronous model preparation never precedes capture.
  The shortcut binding recorder and runtime share the state machine. Shortcut recording pauses all registrations
  and monitors, including reloads triggered by completion; generations discard
  callbacks from removed monitors.
- `DictationModelDownloads` manages speech files without microphone permission or runtime loading.
  It shares the model-management sheet with Translation; file ownership and
  removal protection are documented in `docs/model-management.md`.
- During onboarding, `OnboardingFlow` prepares speech assets without permission
  or capture and unloads the runtime before the translation check. Microphone
  consent comes on the second screen; enabling dictation follows both grants.
  Outside onboarding, permission prompts belong to enabling dictation. A release build needs both
  the audio-input entitlement and microphone purpose string.
- The indicator appears only when the microphone delivers its first nonzero
  sample, or once a second of zero frames is recorded (a hardware-muted input;
  `DictationAudioFile.isListening`), already reading Listening; show no
  Preparing state and no Listening before audio.
  Keep a shared 20-point icon slot in the listening and recognizing indicator
  states so the text does not shift when the symbol changes. Native previews
  render those states without opening the microphone; they do not verify recording.
- Bluetooth microphones dictate much less accurately than the Mac's built-in
  microphone. Automatic mode (`dictationMicrophone == nil`, shown as
  `Automatic (<name>)`) follows non-Bluetooth system inputs and bypasses
  Bluetooth to built-in or wired local hardware when available (user decision
  2026-11-18); explicit selections in Settings still honor any chosen device,
  including Bluetooth, and the Dictation pane keeps the permanent warning under
  the microphone picker with no indicator tip during dictation (user decision
  2026-10-25).

Native capture restores the complete backed-up development preference domain
with `setPersistentDomain`, after stopping its owned app. `defaults import`
merges and leaves newly added keys behind; the regression and verified cleanup
are recorded in `docs/parakeet-ultra-integration.md`.
