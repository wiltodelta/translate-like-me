# Lessons

## 2026-12-31T03:07Z — follow-up to fire #1

id: search-runtimes-of-shipping
cue: a candidate ties the shipping model and wins only on memory or time
lesson: before proposing it, look for another build of the shipping model itself in the candidate's runtime and measure that; the gain may belong to the runtime.
evidence: TranscribePsy2 in Core ML met the memory rule, and Fluid Speech Pro's own Core ML build matched it, with nothing to change but the runtime.
confidence: high, both ran in the same process on the same 525 clips.

## 2026-12-31T03:07Z — follow-up to fire #1

id: memory-as-the-app-uses-it
cue: comparing memory of a Core ML and an MLX speech model
lesson: add lifetime_max_neural_footprint (rusage_info_v6) to the Core ML process footprint, and run the MLX model on 30-second chunks, as the app does.
evidence: process footprint alone showed 0.16 GB where 0.63 GB more sat on the Neural Engine; whole one-minute clips raised the MLX peak from 1.27 to 1.66 GB.
confidence: high, measured both ways.

## 2026-12-31T03:07Z — follow-up to fire #1

id: qwen-asr-language-prefix
cue: a Qwen3-ASR derivative scores far worse in one language than its card says
lesson: read the transcripts; strip a leading "language Russian." before scoring.
evidence: the prefix was on 70 of 135 Rumble-2-Flash transcripts and raised Russian WER from 7.52 to 17.81.
confidence: high, rescored without it.

## 2026-12-31T01:19Z — fire #1

id: speech-number-clips
cue: a speech candidate beats or ties the baseline on the 100 scored clips
lesson: before any verdict, run it and the baseline on dictated phone numbers, order numbers, exact amounts and Russian names inside English, in at least six voices, and compare the digits; a changed digit counts as a failure that word error rate hides.
evidence: GigaAM Multilingual-v2 met the word-error rule, then changed digits in 11 of 30 such clips ("$4,599.50" became "45999 dollars") and returned nothing in 2, while Fluid Speech Pro changed none (1 when the audio was prepared differently); 50 real earnings-call clips showed no difference.
confidence: medium, one model in one fire; the voices were synthetic, but the baseline read the same audio correctly.
applied: the `numbers` group in benchmark-speech.py; names inside English still need a manual check.

## 2026-12-31T01:19Z — fire #1

id: coreml-python-runner
cue: a Core ML candidate is run from Python through coremltools
lesson: keep a reference to every input dictionary until the process ends and print each clip as it starts; without that the process can die with exit 139 and an empty log, which is not a fault of the model.
evidence: three GigaAM runs crashed in MLFeatureValue dealloc called from MLE5ExecutionStream resetAfterLingering; the run that kept all inputs finished 86 of 86 clips.
confidence: high, the crash report names the cause and the workaround removed it.

## 2026-12-31T01:19Z — fire #1

id: hf-include-per-pattern
cue: downloading a model with the hf command from product.md
lesson: repeat --include before every pattern; patterns after the first are read as file names and --include is then ignored, so config files go missing.
evidence: hf printed "Ignoring --include since filenames have been explicitly set", and the first GigaAM-v4 download failed.
confidence: high, repeated flags downloaded every file.
applied: product.md repeats the flag.

## 2026-12-31T01:19Z — fire #1

id: cargo-path
cue: "command not found: cargo" when printing the app's pins and prompts
lesson: prepend /opt/homebrew/opt/rustup/bin to PATH before the cargo command.
evidence: the first sweep command failed with exit 127 and ran after the prefix.
confidence: high, reproduced and fixed in this fire.

## 2026-12-31T05:24Z — follow-up

id: speech-long-clips
cue: a speech candidate decodes in windows shorter than the 30 seconds the app uses
lesson: measure recordings longer than the window as a separate group, and read the differing words; short clips hide fragments and repeats where windows meet.
evidence: the Core ML build of Fluid Speech Pro tied on 525 mostly short clips, then lost on 34 English clips over 15 seconds (8.76% against 6.75%, p 0.006) with output such as "the ph photographer".
confidence: high, both FluidAudio and the publisher's fork show it.

## 2026-12-31T05:24Z — follow-up

id: count-neural-footprint
cue: a Core ML model card reports very low memory
lesson: add ri_lifetime_max_neural_footprint to the process footprint; cards usually omit it.
evidence: a Qwen3-ASR build documented at 143-190 MB used 4.9 GB on the Neural Engine.
confidence: high, the same value on every run.

## 2026-12-31T07:41Z — follow-up

id: short-words-with-glossary
cue: a speech runtime is replaced or its decoder rewritten
lesson: test one-word phrases, single glossary terms and quiet speech with a glossary set; sentence sets never reach the retry and glossary paths.
evidence: Whisper on MLX passed 13 sentence groups while a glossary turned "Нет" into noise and once made the model recite the whole glossary.
confidence: high, both reproduced and fixed.

## 2026-12-31T07:41Z — follow-up

id: same-weights-other-license
cue: the best MLX conversion names no license
lesson: compare its tensors with other conversions of the same model; a bit-identical one with a license inherits the measurements.
evidence: all 1052 tensors of two 4-bit Whisper turbo conversions were equal.
confidence: high, compared directly.

## 2026-12-31T08:22Z — follow-up

id: mlx-peak-memory-is-tunable
cue: an MLX port uses clearly more memory than its weights
lesson: evaluate the encoder every few layers and measure again before reporting memory as a cost of the model.
evidence: Whisper's peak fell from 1.48 GB to 0.88 GB with identical texts and speed; the higher figure had already gone to Victor as a cost.
confidence: high, measured twice per build.
