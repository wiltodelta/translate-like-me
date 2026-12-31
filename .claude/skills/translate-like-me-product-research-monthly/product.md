# What Translate Like Me must be best at

A finished message that sounds like its author, dictated, improved or translated
wherever they are already writing (`docs/product-direction.md`). On the user's own
Mac that rests on two kinds of open model. They are the driver below, and today the
only one.

## Driver: local models

| Job | Better means |
|---|---|
| Dictation | fewer wrong words in Russian and English, names and terms kept, faster text, less memory |
| Translation and Rewrite | right direction and meaning, the author's style, nothing added, faster, less memory |

Result polishing uses Victor's own model. For it, only compare the pinned revision
with the current one. CLI engines list their models themselves, so they are not
searched.

### Look

```bash
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
cargo run -q -p tlm-core --example model_benchmark_inputs >"$WORK/inputs.json"
uv run --no-project -p 3.13 scripts/product-research/model-sweep.py --since <date> \
  --inputs "$WORK/inputs.json" \
  --ledger .claude/skills/translate-like-me-product-research-monthly/state/progress.json \
  --output "$WORK/sweep.json"
```

`cargo run` prints the pins and prompts the app really uses. The sweep lists
new speech and text models, folds repackaged copies into their original, and gives:

- `shipping`: pinned and current upstream revision of everything the app downloads.
  When they differ, read the upstream commits and model card; a changed model is a
  candidate, a card edit is not;
- `models`: what is left to judge, most used first;
- `screened` and `decidedEarlier`: read the first for a wrong tag, and recheck every
  `watch` in the second.

Read the whole `models` list by name; popularity only orders it. The search cannot
see a publisher that is not in `TEXT_PUBLISHERS`, so also search the web for local
translation, writing and dictation models released since the last review, and check
Apple's speech, translation and foundation models after a macOS release. A publisher
that keeps mattering is a proposal to extend the list.

### Screen

A candidate must have:

- weights the app may download for commercial use, without an account or a gate, and
  a license that does not exclude the app's users or bind the app's own code;
- Russian and English on its own model card;
- a peak that leaves the Mac usable: up to 8.5 GB for a 16 GB Mac, 3.5 GB for 8 GB;
- a way into the app: an architecture that the pinned `mlx-swift-lm`, `mlx-audio-swift`
  or WhisperKit loads (`Package.resolved`), or Core ML weights. If only a newer
  package loads it, the verdict is `watch` or an inclusion that prices the upgrade.

Skip coding, vision, reasoning-only, medical and other specialized models, and bases
without instruction tuning.

Never run code from a model repository. Download only data files, at a fixed revision:

```bash
uvx --from huggingface_hub hf download <repo> --revision <sha> --local-dir "$WORK/models/<name>" \
  --include "*.json" --include "*.safetensors" --include "*.txt" --include "*.model" --include "*.jinja"
```

List the repository first: when it holds several weight files, name the one to measure
instead of `"*.safetensors"`. Prefer a copy from the original publisher or `mlx-community`. Keep 30 GB of disk free
and delete each model once measured.

### Measure

Copy a shipping model from the installed app when it has it (`cp -cR` from
`~/Library/Application Support/com.wiltodelta.translatelikeme/`, never run it in
place); otherwise download the `files` its entry in `pins` of `inputs.json` names, at
that revision.

```bash
cd scripts/product-research
uv run benchmark-speech.py --work "$WORK/speech" prepare
uv run benchmark-speech.py --work "$WORK/speech" run --model "$WORK/models/<name>" --output "$WORK/speech/<name>.json"
uv run benchmark-speech.py --work "$WORK/speech" score --baseline "$WORK/speech/fluid-speech-pro.json" \
  --output "$WORK/speech/summary.json" "$WORK/speech/<name>.json"
uv run benchmark-text.py --inputs "$WORK/inputs.json" --model "$WORK/models/gemma-4-12b" \
  --shipping gemma-4-12b --output "$WORK/gemma-4-12b.json"
uv run benchmark-text.py --inputs "$WORK/inputs.json" --model "$WORK/models/<name>" --output "$WORK/<name>.json"
```

- Run models one at a time. Use timings only from a quiet machine: read the load
  average and GPU use before and after (`CLAUDE.md`, "Measure latency"). Otherwise
  report quality and say that speed was not measured.
- Check the baseline first. Fluid Speech Pro scores 4.22 Russian, 5.26 English and
  7.12 podcast. A different score means the tools changed, so find out why before
  judging anybody.
- A new architecture may need newer Python packages: pass `--with <package>==<version>`
  and rerun the baseline under the same versions. A Core ML candidate needs a small
  runner in `$WORK` that writes the same rows.
- Hy-MT, Index-Translate and similar models have their own prompt format. If the app's
  prompt fails, try the card's format once and count the app work it would need.

Grade text by reading every output. A case passes when all three runs keep the
direction and the meaning, neither answer nor echo the input, add nothing, return one
version, and in Rewrite keep only the author's correction. Compare with the baseline
case by case. Record failures that change meaning in the review word for word.

### Decide

Include a speech model when, against the shipping model it would replace:

- it is significantly better (`p` below 0.05) in at least one clip group, and not
  significantly worse in any; or
- its accuracy is not significantly different and it needs at least a third less
  time or memory;
- and it returns no empty or looping transcript.

Include a text model when, against the shipping model of the same memory tier:

- it passes at least two more of the 23 cases, and no fewer in Translation or in
  Rewrite; or
- it passes as many and needs at least a third less time or memory;
- and it adds no failure that changes meaning.

A model that beats several shipping ones replaces them: the catalog stays small. Add a
model beside the others only when it serves languages or Macs that none of them does.

The `numbers` group holds dictated phone numbers, order numbers and amounts in macOS
voices, scored on digits alone: a clip is wrong when its digits differ. Read every
transcript in `wrongDigits` first: a number spelled out correctly in words is not a lost
digit, so when such clips decide the `p` value, judge without them.

The other groups are read speech and one podcast. Before proposing a speech model,
check what they cannot show: names, punctuation and mixed Russian and English.

### Integrate, after Victor agrees

Pins, files, prompts and memory limits live in `crates/tlm-core/src/models/`
(`local_model.rs`, `dictation_model.rs`), loading in `LocalEngine.swift` and
`DictationEngine.swift`. Read `docs/model-management.md`, `docs/local-translation.md`
and `docs/dictation.md` first. Measure again through the app's own path, keep saved
choices working, and update `docs/`, the user guide and the App Store text that name
the models.
