# Mac App Store screenshots and copy

Each `<locale>.json` here is the source of the App Store Connect subtitle,
keywords, promotional text, description and What's New for that locale. Limits:
30 characters for the subtitle, 100 bytes for keywords, 170 characters for the
promotional text. Never repeat a word of the name or subtitle in the keywords.
Locales without their own screenshots show the English ones.

## Render the screenshots

`kit/design.html` holds the captions, examples and crops. `kit/render.py` writes
the 2880 x 1800 PNGs to `screenshots/`:

```sh
uv run docs/app-store/kit/render.py
```

Each frame leads with a result, in the words people search for. The cards are
examples; every window or panel is a crop of a real capture from the
repository's `screenshots/`, or `kit/translation-pane.png` from the store
version. Crop out controls and help text the store version does not have.
Show nothing that needs Bridge. Check the release's privacy manifest,
dependencies and first run before using "No account. No ads. No tracking."

## Check what the store version can do

Compare each screen with the candidate before submission. If the controls
or help text differ, capture the matching store window.

- **Without Bridge**, select text in TextEdit and translate or rewrite it
  through Services. Also try copying text and pressing a pair or preset
  shortcut. For dictation, hold ⌥⌘K with the default settings, speak and
  release. Click Copy and paste the result into TextEdit.
- **With Bridge connected and allowed to insert text**, use the same
  shortcuts on a selection without copying it first. Choose Right Option
  in Dictation and verify that speech appears at the cursor.
- **Offline**, download the local models first, disconnect the network
  and verify translation, rewriting and dictation.

For a reference capture of the store version alone, run only that release
without Bridge in a guest with Screen Recording access. Leave the Copy panel
open and run the helper over SSH so the window keeps focus.

```sh
frames=$(mktemp -d)
python3 scripts/capture-store.py 03-result "$frames"
```

The helper checks the running edition and requires `macaudit.py` and `uv`.
