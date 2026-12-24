# Mac App Store screenshots and en-US copy

Use [en-US.json](en-US.json) for the proposed subtitle and description.
Test the screenshots with the existing subtitle first. Evaluate the new
subtitle separately.

## Capture the four screenshots

Use the signed direct release in a clean English macOS guest for the source
windows. Check the version in General. Keep account sign-in on the host.
Use sample settings and keep personal documents and notifications out of view.
Capture the whole window, including its edges. If a scroll bar or a control
gets cut off, resize the window and recapture it.

Use the shared evening layout at 2880 × 1800. Keep the app icon and name
above the headline on the left, the window on the right and the supporting
line at the bottom. Preserve the window's proportions and the actual UI.
Review each PNG at full size and at storefront size.

1. **Translate text where you type.** Show Translation with a downloaded
   local model marked Ready. Explain how Bridge lets a language pair's
   shortcut act on selected text.
2. **One draft, two voices.** Show Rewrite with Work and Friends presets,
   their styles and shortcuts. Explain how Bridge lets a preset replace
   the selection directly.
3. **Speak instead of typing.** Show Dictation enabled with a downloaded
   speech model and Right Option selected. Say that dictation at the cursor
   requires Bridge in the store version. Explain how to copy and paste
   without it.
4. **Your words, your tone.** Show the same language pair twice in setup,
   once with a personal writing style and once with plain translation.
   Check the release's privacy manifest, dependencies and first run before
   using “No ads. No tracking. No account required.”

## Check what the store version can do

Compare each screen with the candidate before submission. If the controls
or help text differ, capture the matching store window. Keep the Bridge
requirement visible wherever a screenshot shows direct shortcut insertion.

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
