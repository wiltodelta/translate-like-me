# User guide

[Back to the project overview](../README.md)

Setup, daily use, engine configuration, privacy, and troubleshooting for
Translate Like Me.

## Requirements

- macOS 15 (Sequoia) or later, on a Mac with Apple silicon.
- For dictation preparation, at least 8 GB of free disk space for the model and
  temporary Core ML compilation files.
- For translation and Rewrite, the provider's official CLI installed and signed in: `claude`
  (Claude Code), `codex` (Codex), `grok` (Grok Build) or `agy` (Antigravity);
  or, for the local model, 16 GB of memory for Gemma 4 12B (8 GB for Gemma 4
  E2B) and room for its download (7 GB or 3.6 GB) with 2 GB to spare.

## Mac App Store version

The [Mac App Store version](https://apps.apple.com/app/apple-store/id6836458723)
runs in the App Sandbox. It uses local models only, asks for no Accessibility
access and updates through the App Store. The rest of this guide describes the
direct download; these are the differences.

- **Translate and Rewrite:** select text and choose **Translate with Translate
  Like Me** or **Rewrite with Translate Like Me** from the Services menu. They
  use the first language pair and the first Rewrite preset, and replace the
  selection in place. A pair's or preset's shortcut works on copied text: copy
  it, press the shortcut, then copy the result from the popup.
- **Dictation:** hold **⌥⌘K**, speak, release and copy the result.
- **Translate Like Me Bridge** is an optional free companion app. Download
  `Translate-Like-Me-Bridge` from the
  [latest release](https://github.com/wiltodelta/translate-like-me/releases/latest),
  open it and grant it Accessibility. Shortcuts then replace selected text in
  place, dictation appears at the cursor, the hold key can be an Option key and
  sound is muted while you speak. Bridge runs in the background without an icon
  and offers its own updates; open it again to see its status.

## First run

A new profile receives a language-pair suggestion from macOS preferred languages
and enabled keyboard sources. No region or assumed English fallback is used.
With only one evidenced language, the second side stays unchosen. A neutral
**Improve Text** preset is available on **⌥⌘J**. Existing settings, including
deliberately empty collections, remain authoritative.

First run has three screens:

1. **Set up your models** shows the recommended languages and both local models.
   Turn off **Dictation** to go on without it: the speech model is not downloaded
   and the microphone is not requested. Download the models once, then wait for
   verification and preparation. Continue stays disabled until they pass. Pause preserves partial downloads;
   retry keeps successful preparation. Closing the window never completes setup.
2. **Access for dictation and text** requests microphone access through macOS,
   then opens the Accessibility pane. Enable the app there and return. Existing
   grants are detected; denied microphone access leads to System Settings. After
   both grants, dictation is enabled and prepared before continuing. **Continue
   Without Dictation** skips the microphone; set dictation up later in Settings.
3. **Dictate, rewrite and translate** explains the actual assigned shortcuts,
   the Rewrite preset included, and the Copy fallback. If a shortcut or preset is
   missing, its setup button opens the matching Settings pane. Start Using Translate Like Me finishes setup. Models, languages and
   other settings can be changed from the app's menu-bar icon.

The initial engine is local. Explicit engine and model choices from an existing
profile remain authoritative. No CLI sign-in is needed for the local path.
When macOS supplies only one language, the app leaves the second unchosen and
provides a route to choose languages in General settings.

## Usage

Hold the assigned dictation key in a text field, or select text and use your
translation shortcut. Recognition and translation run locally after setup,
unless you explicitly choose a CLI engine in Settings.

The **Copy Last Result** submenu keeps the latest Translation, Rewrite and
Dictation separately, even after successful insertion. Unavailable results are
dimmed. Results stay in memory until you quit; errors leave earlier results
available. When insertion is unavailable, the result panel keeps **Copy**
visible while long text scrolls and confirms the action with **Copied**.
Copying is explicit and does not run the engine again. Press Escape or click
the close button to dismiss any of these panels, errors included.

- For dictation, turn on **Enable dictation** under **Settings > Dictation**.
  First setup downloads the model; later recognition works locally. The default
  hold key is **Right Option**. If you see **Preparing dictation…**, keep holding
  the key and wait for **Listening…** before speaking. Release the key when you
  finish to recognize and insert the text. Recording continues briefly after you
  let go, up to a second and less once you have fallen quiet, so a last word is
  not cut off. In **Hold key**, you can record the left Option instead. Other
  input during the hold cancels dictation, so an Option combination does not
  insert speech. Inertial scrolling from an earlier trackpad
  gesture does not cancel recording. There is no tap-to-toggle mode or menu
  command to start recording. Recording is bounded to five minutes. The menu
  offers **Copy Last Result > Dictation** to recover the latest transcript.
  Languages in your configured translation pairs, including single-language rows,
  receive a preference during automatic speech recognition; when no pair languages
  are configured, your Mac's preferred languages and enabled keyboard layouts are
  used instead. Supported languages in mixed pairs keep their preference, and you
  can still dictate in any other language supported by the selected speech model.
  The microphone is ready between holds without recording, so capture
  and the Listening indicator start about 60 ms after the press on the built-in
  microphone; Bluetooth headsets can take longer. While you hold the key, the app
  mutes sound output and restores it after recording. Media keeps playing
  silently.

- Select text in any app, then press a pair's shortcut (the first pair you add
  starts on **⌥⌘F**) to replace it with the translation.
- Click the menu-bar icon for the menu. It lists the features in the order
  they chain: **Dictate at cursor** (the hold key, or the next setup step),
  **Rewrite selection** with one item per preset, and **Translate selection**
  with one item per language pair, each with its shortcut. Copy Last Result,
  Settings, updates and Quit follow. The menu shows no model, engine or
  permission status: a problem appears when you use the feature, and Settings
  shows each engine's and model's state.
- Select notes, then press a preset's shortcut to replace them with a finished
  message. New profiles start with an Improve Text preset; with no presets, the
  menu offers **Add a Rewrite Preset…**, which opens Settings > Rewrite.
- Open Settings with ⌘, when the app is active, or reopen the app to bring Settings back.
- During translation and Rewrite, a small panel at the bottom of the screen
  shows **Translating…** or **Rewriting…**. Its cross button cancels the operation.
  The panel stays visible until the operation finishes without taking focus from
  the editor.
- The icon shows a busy glyph while a translation is running. A run that stops responding
  times out after two minutes so another translation can start.
- Automatic insertion requires the original app to keep focus, with no typing,
  clicks or app switches while the engine works. If you do any of that, or copy
  something else, the result appears near the cursor with a **Copy** button. Your
  newer clipboard contents are preserved.
- Insertion counts as done when the app reads the pasted text. If it does not
  within 3 seconds (a read-only field, for example), the result appears in the
  same popup and your clipboard is restored. Dictation uses the same paste,
  matching spaces, capitalization, and trailing periods to the text around your
  cursor when Accessibility exposes it.
- If something goes wrong (no text selected, or the translation fails), that same
  popup shows the message instead.

## Settings

Four panes, **General**, **Dictation**, **Translation** and **Rewrite**. Changes apply
immediately.

- **Dictation**: enable local speech recognition, choose the Option hold key and
  the microphone (**Automatic** follows non-Bluetooth macOS inputs such as wired
  or built-in microphones and skips Bluetooth headsets when a built-in or wired
  microphone is available; a chosen microphone that is disconnected falls back
  to the automatic input until it returns), and select
  Fluid Speech Pro (8-bit, 25 European languages), Whisper Large v3 Turbo (4-bit), or
  Qwen3-ASR 1.7B (8-bit, 30 languages). Fresh profiles select Fluid Speech Pro
  by default, switching automatically when another model recognizes more of your
  pair languages. When the selected model
  cannot recognize one of your pair languages, the pane names it and offers the
  model that can. Removed Small and Large v3 preferences fall back to Turbo.
  Model preparation starts automatically while enabled. Downloaded models stay
  cached; switching is unavailable during recording or recognition. **Edit
  Vocabulary…** lets you list custom names or technical terms (passed as hints
  to Qwen3-ASR and Whisper, and matched phonetically after recognition across
  all speech models) and `spoken -> written` phrase replacements. After a short
  dictation error, fix the phrase in your editor. In the Direct edition, a
  supported text field can trigger a **Remember this correction?** panel.
  Review the two phrases and save, or choose **Skip**. The panel also goes away
  if you ignore it. Use **Correct Last Dictation…** in the menu bar to enter the
  fix yourself. You can also select the corrected text and use
  **Services → Remember Correction** or manage saved rules under
  **Edit Corrections…**. Corrections stay on this Mac and apply when a future
  short dictation produces the same phrase.

- **Languages** (General): up to three pairs, and none is fine too (the menu
  then offers to add one). Each row has the two languages,
  the pair's shortcut (click it and press a combo with ⌘, ⌥, or ⌃; Delete
  clears it, and a combo another pair uses is refused), and a remove button,
  with confirmation before deleting its shortcut and writing style. The writing
  style below (Edit Style… opens it) is free text applied
  to that pair's translations. Paste a full voice guide or a short distilled
  version, or leave it empty for a plain translation. The direction is detected
  per translation; the order matters only for text in neither language, which
  is translated into the first one, so put the language you read first.
- **Rewrite**: up to three presets; fresh profiles start with neutral Improve
  Text on ⌥⌘J. Each row has the preset's name, its shortcut, and a remove button, with its writing style below; an
  empty style gives a clear, neutral message. Removal asks for confirmation
  before deleting the shortcut and style. Rewrite runs on the translation engine.
- **Translation engine**: the CLI (Claude Code / Codex / Grok Build / Antigravity), and a **Model**
  and **Effort** picker listing what the CLI itself offers; **Default** keeps
  the CLI's configured default. For **Local model**, the model with its
  download status and **Manage Models…**.
- **Result polishing** (General): download RAIW Factual Text Rewriter 4B in this
  section. Then turn on **Polish translations
  and rewrites** to give both results a second pass for more natural wording.
  The switch starts off. The model runs on your Mac with any translation engine.
  The activity indicator shows **Polishing…** during the second pass.
  If the pass fails or changes detected numbers, links or language, the app uses
  the first result. App releases that include a new model revision update an
  existing download in the background. The previous revision remains available
  until the new one passes a check, then the app frees its disk space. Turn the
  switch off to remove the download in **Manage Models…**.
- **Manage Models…** (Translation and Dictation): the same model list shows every
  available model, its download size, the selected model, download progress and
  Download / Cancel / Remove Download actions. Closing the list keeps downloads
  running. Removal asks for confirmation. To remove the selected model, choose
  another model first. For speech models, you can also turn off dictation;
  other downloaded models remain available. Speech
  files can be downloaded without enabling dictation or granting microphone access.
  Installed models update in the background when an app release includes
  newer revisions. The previous files are removed after a successful switch.
- **Launch at login**: start the app automatically when you log in.
- **Updates**: current version, automatic daily checks on or off, and a "Check
  for Updates…" button.

## Providers

Four providers, each through its official CLI and your subscription, and a
local model:

| Provider           | CLI                                         |
|--------------------|---------------------------------------------|
| Anthropic (Claude) | `claude -p` (Pro/Max)                       |
| OpenAI (ChatGPT)   | `codex exec` (ChatGPT)                      |
| xAI (Grok)         | `grok --prompt-file` (grok.com)             |
| Google (Gemini)    | `agy -p`, Antigravity CLI (Google AI plan)  |

The app runs the provider's official CLI as a subprocess, using the plan you
are already signed in to. No API key and no per-token billing beyond your
plan. For `codex`, run `codex login` once (ChatGPT account) before using it;
for `grok`, run `grok login` once; for `agy`, run `agy` once and sign in.
Antigravity CLI installs from [antigravity.google](https://antigravity.google);
it runs as an agent the app defines, with no tools and none of your own
Antigravity rules, skills or MCP servers.

### Local model

**Local model** runs on your Mac with [MLX](https://github.com/ml-explore/mlx-swift),
in the app's own process: no CLI, account or network after the download.
Settings > Translation offers two models, downloaded once from Hugging Face
and checked against their published hashes:

| Model | Download | Memory | Notes |
|---|---|---|---|
| Gemma 4 12B | 7 GB | 16 GB Mac | The most accurate, writing styles and Rewrite included |
| Gemma 4 E2B | 3.6 GB | 8 GB Mac | About three times faster; less accurate (below) |

Fresh profiles select Gemma 4 E2B on 8-16 GB Macs and Gemma 4 12B above
16 GB. Existing selections are preserved; retired TranslateGemma 12B choices
resolve to Gemma 4 12B on 16 GB+ Macs and Gemma 4 E2B on 8 GB Macs.

In a 23-case test on an M5 ([local model candidates](local-model-candidates.md)), Gemma 4 12B
passed 16 of 17 translations and all 6 Rewrites, answering in a 2.8 s median
with its draft model; Gemma 4 E2B kept corrected-away details in Rewrite and
translated a third language into the pair's second language. Either can return a
sentence unchanged; the app then asks once more, which fixed every such case in
testing.
The selected installed model and its instruction cache are prepared in the
background when the app starts. The model stays in memory until memory pressure,
a model change or switching away from the local engine. Gemma 4 is provided
under the Apache 2.0 license.

The app invokes each official CLI as a subprocess. It never extracts subscription
OAuth tokens for use in a separate API client. Provider plan limits and terms apply.

### Model selection

For translation and Rewrite, the app runs the model and effort picked in Settings,
listed from each CLI's own model catalog (with the efforts each model accepts).
With **Default**, each CLI runs with your own default model and effort, the
ones set in Claude Code's `settings.json` (`model`, `effortLevel`), codex's
`config.toml` (`model`, `model_reasoning_effort`), grok's config, or the model
selected in Antigravity; where none is set, the CLI's built-in default
applies. Antigravity has no default the app can read, so its Effort picker
appears once you pick a model.

Default inherits only the settings described above. Codex profiles and custom
providers are not inherited; Claude settings that route to another provider are
not inherited either. When a catalog confirms that an effort is incompatible,
the app uses the CLI default for that run and explains this in Settings. Your
saved effort stays available if you return to a compatible model. A missing
catalog does not erase your preference.

Translation and Rewrite always share this selection. Settings also explains
whether the CLI retains text in its local history. Codex's global instructions
can still affect results even though its user configuration and tools are
disabled. See [provider support](provider-support.md) for the configuration
contract, isolation boundaries and compatibility checks.

## Privacy

- Dictation recognizes speech locally. Setup downloads one speech model, a small
  speech detector and the tokenizer; recognition uses the local cache. Temporary
  audio is deleted after recognition or cancellation, and only the last text
  result stays in memory.
- A hidden diagnostic switch, off by default, keeps each dictation's recording
  and recognized text on your Mac until you delete them:
  `defaults write com.wiltodelta.translatelikeme dictationDebug -bool YES`
  saves them in
  `~/Library/Application Support/com.wiltodelta.translatelikeme/DictationDebug`,
  and `-bool NO` stops it.
- The text you translate and the pair's writing style go to the engine you
  picked and nowhere else: Anthropic (Claude), OpenAI (ChatGPT), xAI (Grok), or
  Google (Gemini), through its official CLI. With the local model they never
  leave your Mac. The app has no server, analytics or telemetry.
- Result polishing runs locally. Hugging Face serves the model files, and the
  polishing step sends no text over the network.
- Each CLI receives the text on standard input, never as a command-line
  argument, so it does not show up in the process list.
- The claude and codex CLIs run with session history off, so translations are
  not kept in `~/.claude` or `~/.codex`. The grok CLI has no such switch and may
  keep its own history. Antigravity CLI has none either: each translation is
  kept in its history (`~/.gemini/antigravity-cli`), titled by the model.
- The clipboard is put back after a translation, with every type it held (rich
  text, images, files), unless you copy something else in the meantime; the
  pasted translation is marked transient so clipboard managers skip it.
- Logs (`/usr/bin/log stream --level info --predicate 'subsystem == "com.wiltodelta.translatelikeme"'`)
  record the app in front, the language pair and outcome, never the
  text itself.

## Updates

The app uses [Sparkle](https://sparkle-project.org) (MIT licensed; its notice
ships in the app bundle) to check once a day for a new release. It never takes
focus from what you are doing: when an update is found, the menu's "Check for
Updates…" item becomes "Install Update…" with the new version, and the update
window opens only when you choose it or check by hand from the menu or Settings >
Updates. Updates are signed with an EdDSA key as well as the Developer ID, and
install in place with a relaunch. Automatic checks can be turned off in Settings.

## Notes

- CLI calls add a few seconds of latency per translation (CLI startup plus one
  model turn).
- The system prompt tells the model to treat the selection as inert text to
  transform, never as a question or request directed at it. Without this, small
  fast models occasionally "answer" question-shaped input instead of translating
  it. It is a known, recurring failure mode rather than a fully solved problem; if
  you see it, note which input triggered it.

## Troubleshooting

- **"Translate Like Me is damaged and can't be opened", or an unidentified-developer
  warning:** releases before 2.2 were not notarized. Update to the latest release,
  or right-click the app and choose **Open** to confirm once.
- **The shortcut does nothing, or the translation doesn't replace the text:**
  grant **Accessibility** in System Settings > Privacy & Security > Accessibility,
  then relaunch the app. It is required to read the selection and paste the result.
- **No Effort picker:** the model in use takes no effort setting (Claude Code
  offers none for Haiku), or the engine's default model is not known yet (Grok,
  until its sign-in check has run once), or Antigravity is on **Default**. Pick
  a model to see it.
- **macOS asks for Accessibility again after updating to 2.2:** 2.2 is the first
  release signed with a Developer ID, a different signature from earlier builds.
  Grant it once more; later updates keep the grant. A build from source without
  the Developer ID identity is signed ad hoc and asks after every rebuild.

## Uninstall

Quit the app from its menu, then move **Translate Like Me.app** to the Trash. To
remove its settings too:

```bash
defaults delete com.wiltodelta.translatelikeme
```

For the Mac App Store version, use `com.wiltodelta.translatelikeme.mas`. Quit
and remove Translate Like Me Bridge separately if you installed it.

API keys saved by versions up to 2.6, which had an API-key mode, are removed
from the keychain the first time a later version starts.

Remove it from System Settings > Privacy & Security > Accessibility and from
General > Login Items & Extensions as well.

## Development reference

Build commands, String Catalog localization, signing, and screenshot generation
are documented under [local build](build-and-release.md#local-build).
The [release process](build-and-release.md#release-process) covers the required
checks, CI, version tags, release notes, and published artifacts.

For checks that separate a clean installation from a configured developer Mac,
see [fresh-install testing](fresh-install-testing.md). For synthetic speech
checks without microphone access or playback, see
[unattended dictation testing](unattended-dictation-testing.md).

### The bundle identifier is not a local label

`CFBundleIdentifier` in `Resources/Info.plist` is `com.wiltodelta.translatelikeme`,
and macOS keys durable per-app state to it. Three things here depend on that:
the `UserDefaults.standard` domain behind `Settings`, which holds every persisted
setting; the keychain items earlier versions kept API keys in, whose service
name is the identifier and which launch now removes; and the Accessibility grant that `ensureAccessibilityPermission`
relies on. Changing the identifier migrates none of them. An existing install would come up as a stranger, with its settings
gone and Accessibility needing to be granted again, so treat it as fixed rather
than as a string to tidy up. It is registered as an explicit App ID for team
K2GT9Q4S6U in the Apple Developer portal. The Mac App Store version and Bridge
have identifiers, settings and permissions of their own
(`com.wiltodelta.translatelikeme.mas` and `com.wiltodelta.translatelikeme.bridge`).
