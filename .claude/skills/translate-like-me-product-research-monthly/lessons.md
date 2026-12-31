# Lessons

## 2026-12-31T01:19Z — fire #1

id: speech-number-clips
cue: a speech candidate beats or ties the baseline on the 100 scored clips
lesson: before any verdict, run it and the baseline on dictated phone numbers, order numbers, exact amounts and Russian names inside English, in at least six voices, and compare the digits; a changed digit counts as a failure that word error rate hides.
evidence: GigaAM Multilingual-v2 met the word-error rule, then changed digits in 11 of 30 such clips ("$4,599.50" became "45999 dollars") and returned nothing in 2, while Fluid Speech Pro changed none; 50 real earnings-call clips showed no difference.
confidence: medium, one model in one fire; the voices were synthetic, but the baseline read the same audio correctly.
needs: code scripts/product-research/benchmark-speech.py - a dictated-number clip group scored on digits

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
needs: code .claude/skills/translate-like-me-product-research-monthly/product.md - one --include per pattern in the download command

## 2026-12-31T01:19Z — fire #1

id: cargo-path
cue: "command not found: cargo" when printing the app's pins and prompts
lesson: prepend /opt/homebrew/opt/rustup/bin to PATH before the cargo command.
evidence: the first sweep command failed with exit 127 and ran after the prefix.
confidence: high, reproduced and fixed in this fire.
