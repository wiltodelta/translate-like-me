# Mac App Store screenshots and en-US copy

Use [en-US.json](en-US.json) for the proposed App Information subtitle and
version description. Test the screenshots first, with the existing subtitle.
Evaluate the new subtitle separately. “In place” applies to Services. The
store app alone returns dictation in a Copy panel. Keep that step visible.

## Prepare the guest

Use an unlocked, English Lume guest with Screen Recording access, the signed
store release installed, and no Direct, development or Bridge process.
Use a fresh guest profile. Confirm the build under General. The README capture
script launches Direct and its output cannot stand in for this build.

Download both local models, enable dictation and allow microphone access.
Set Spanish and English as the first complete pair. In System Settings,
Keyboard, Keyboard Shortcuts, Services, assign an unused shortcut to
“Translate with Translate Like Me”. Verify the shortcut in TextEdit’s
Services menu. Use a new unsaved plain text document with large type.
Keep its size and position fixed. Run the helper from a guest shell over SSH
so the selection stays active. It captures one window, never drives input,
and needs the same macaudit.py and uv as the README script.

```sh
frames=$(mktemp -d)
python3 scripts/capture-store.py 01-selection "$frames"
```

Repeat with each shot name below. Check each PNG before moving on. Keep
window crops as source material. Assemble each pair or group on a 2880 × 1800
canvas, preserving the UI and text. Reject clipped results, gray glass,
unrelated windows or personal data. Recapture any affected window.

## Four frames in order

1. **Translate the selected sentence.** Type “¿Podemos vernos mañana a las tres?”
   and select it for `01-selection`. Invoke the verified Services shortcut.
   Capture `01-translation` after the English sentence replaces the selection
   in the same document. Show both states with the actual shortcut in large
   type. Include “No ads. No tracking. No account required.” below the pair.
2. **One draft, two replies.** Select “train delayed, 10 min late, start without me”
   for `02-draft`. Put Work first in Rewrite and use “Rewrite with Translate
   Like Me” in Services for `02-work`. Restore the identical draft, put Friends
   first and repeat for `02-friends`. Show the actual outputs side by side
   under the draft. Check that both preserve the delay and the request.
3. **Dictate offline after setup.** Disconnect the guest network after the
   models download. Hold ⌥⌘K, say “I’ll meet you by the station entrance”
   and release. Capture `03-result` with Copy visible. Click Copy and paste
   into the empty TextEdit document for `03-pasted`. Label the transition
   “Copy, then paste”. Verify the pasted words match the panel.
4. **Choose your languages.** Capture `04-general` in Settings with the
   matching pair and a second pair. Keep this last. Confirm the visible
   version matches the candidate before using the frame.

Before submission, check the release build’s privacy manifest, dependencies,
and first run without an account. Verify offline translation and Rewrite as
well as speech. Keep the privacy line only if all three claims still hold.
