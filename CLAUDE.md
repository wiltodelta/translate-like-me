# Translate Like Me

You are a **principal Rust/Swift macOS systems engineer** maintaining a menu-bar
app that translates the current selection via global hotkeys, one per language
pair (up to three), auto-detecting the direction and applying the user's writing
style, and rewrites selected rough notes into a finished message in the same
language with named Rewrite presets (up to three), plus local multilingual
dictation. Core domain logic, CLI execution and stream parsing, Hugging Face
snapshot verification, AUHAL/CoreAudio capture and 16 kHz resampling,
Accessibility/pasteboard delivery, global shortcuts, and the App Group UNIX
bridge live in Rust (`Cargo.toml` workspace: `tlm-platform` macOS/OS
integration, `tlm-core` translation/CLI/models/dictation/selection/bridge, and
`tlm-ffi` static C ABI archive `target/swift-ffi/libtlm_ffi.a`), paired with the
native SwiftUI + AppKit interface and thin Apple Silicon MLX / WhisperKit /
Core ML inference adapters (`Package.swift`: `CTlmFFI`, `TranslateLikeMeBridgeKit`,
`TranslateLikeMe`, `TranslateLikeMeBridge`); Sparkle handles updates in Direct
and Bridge editions.

Shared rules for our macOS apps: `~/Documents/GitHub/claude-config/docs/macos-apps.md`; this file states only what differs.

## Build and release

Every release includes submitting the same tagged version to Mac App Store
review. If an older version is still awaiting approval, replace it with the
new release without asking again (Victor, 2026-12-18). Follow
[Mac App Store submission](docs/build-and-release.md#mac-app-store-submission)
and verify the submission in App Store Connect.

Assemble the bundle with `./build.sh` (needs Xcode 26+ and Rust `aarch64-apple-darwin`:
`cargo build --release` builds `target/swift-ffi/libtlm_ffi.a` first, and `actool` compiles the
Icon Composer icon); `swift build` alone leaves a stale binary inside
`Translate Like Me Dev.app`. `EDITION=mas ./build.sh` (`PACKAGE_MAS=1` for the
installer `.pkg`) builds the sandboxed Mac App Store edition without Sparkle,
and `EDITION=bridge ./build.sh` builds the Developer ID `Translate Like Me
Bridge.app` companion. The app has a cask, which release CI bumps in
`wiltodelta/homebrew-tap`. The
product page is on Victor's personal website; `translatelikeme.com` only
redirects there and forwards mail, both in Cloudflare. Full
detail, including the secrets and where the keys are kept (1Password):
`docs/build-and-release.md`.

## Personal website

Victor's personal website (`wiltodelta/wiltodelta-app`, page
`/projects/translate-like-me/`) imports `screenshots/general.png`,
`screenshots/general-dark.png`, `website-content.json` and the README section
"Features" or "Speak first, polish afterwards" from the stable release tag.
Keep those paths and section alternatives in step with `releaseSource` in the
site's `src/data/project-catalog.json`.

Website copy highlights only the main use cases and benefits; follow the site's
`docs/product-updates.md`, "Visitor copy selection". Routine interface conveniences
belong in documentation or release notes, and refreshing screenshots does not
require expanding the description.

The site deploys a published release's screenshots, `website-content.json`
and README section by itself on its next scheduled refresh. At every release, compare the
candidate with the previous published release for icon and catalog copy
changes, which live in the website's own sources: prepare those that apply,
then propose their live publication before closing the release task, reusing
existing deployment approval when it covers them; otherwise ask once with the
concrete changes. If none apply, no website deployment proposal is needed. The
icon has a separate retained source in the website: `build:products` does not
update it. Follow the site's
`docs/product-updates.md`, "What product repositories owe the site", for asset
preparation, preview, approval and live verification.

## Code quality

- `bash maintain.sh` is the two-tier gate: when `crates/` or `Cargo.*` changed,
  `target/swift-ffi/libtlm_ffi.a` is absent, or `--release` (`GATE_RELEASE=1`)
  is passed, it runs `cargo fmt --all -- --check`, the 500-line file cap across
  `crates/*.rs` (split growing concerns into sibling modules instead of
  compressing code), `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, and rebuilds `target/swift-ffi/libtlm_ffi.a`; it
  always runs `swiftlint lint --fix && swiftlint lint --strict --quiet` and
  `swift test`; it runs fix-aware `osv-scanner --lockfile=Cargo.lock` on
  `Cargo.lock` diffs or `--release`; and it builds the release `.app` bundle
  (`./build.sh`) only on `--release` (`GATE_RELEASE=1`). Standalone `swift build`
  / `swift test` links `target/swift-ffi/libtlm_ffi.a`, so refresh that archive
  (`cargo build --release --target aarch64-apple-darwin -p tlm-ffi && cp
  target/aarch64-apple-darwin/release/libtlm_ffi.a target/swift-ffi/libtlm_ffi.a`,
  or `./build.sh`) after Rust edits.
- Pass PCM buffers across `CTlmFFI` via binary `float *` slices (`audio_ffi.rs`),
  not JSON arrays, and tear down cancelled selection sessions via synchronous
  abort entry points (`tlm_selection_abort`, `tlm_bridge_client_abort_selection`)
  rather than `FFIBridge` async helpers that re-check task cancellation.
- Reach the main thread synchronously in `tlm-platform` C shims only through
  `tlm_run_on_main_if_app_running` (HIToolbox TIS aborts off-main in GUI apps,
  while unconditional `dispatch_sync` deadlocks headless `cargo test`); tear
  monitors down with `dispatch_async`, since quitting joins worker threads on
  the main thread. Pass `ffiReleaseObjectTrampoline` (`TlmReleaseCtxFn`)
  for Swift callback boxes retained by Rust handles so they drop only after every
  worker thread exits.
- Spawn Rust background threads through `tlm_platform::spawn_thread` and child
  processes through `tlm_platform::run_process` (`spawn_with_clean_sigmask`):
  Swift Concurrency and `libdispatch` worker threads mask POSIX signals
  (`SIGCHLD`, `SIGTERM`), and inheriting that mask across `std::thread::spawn`
  or `posix_spawn` hangs child CLIs such as `grok` at exit.
- In Objective-C `NSJSONSerialization` dictionaries (`crates/tlm-platform/cshim/*.m`),
  box booleans with `@YES` / `@NO`, never `@(expr)`: `_Bool` / `int` comparison
  expressions box as integer `0`/`1`, which `serde_json` rejects for Rust `bool`
  fields.
- In Objective-C / Foundation locale enumeration (`tlm-platform`), inspect BCP 47
  scripts via `[NSLocale componentsFromLocaleIdentifier:]` rather than
  `[NSLocale scriptCode]` (which omits default scripts such as `sr_Cyrl`),
  include `<unicode/uchar.h>` for ICU `UProperty` / `UCharCategory` constants
  rather than hardcoding enum integers, and never link non-public `libicucore`
  symbols such as `uloc_addLikelySubtags` (App Store Guideline 2.5.1 rejects
  them; use public Foundation/CoreFoundation APIs and check `nm -u`).
- `build.sh` uses `--build-system native`, which does not track `unsafeFlags`
  static libraries (`target/swift-ffi/libtlm_ffi.a`) as link inputs; keep its
  `cmp -s` + stale-binary removal guard so Rust-only edits always relink.
- Hugging Face LFS/Xet downloads send the authoritative file SHA-256 in
  `x-linked-etag` on the 302 redirect while the cross-origin Xet CDN returns a
  different 64-char `ETag`; capture `x-linked-etag` in
  `willPerformHTTPRedirection` (`platform_macos.m`) and ignore cross-origin CDN
  `ETag` values in `HubClient`.
- The app manifest uses SwiftPM tools 6.2; MLX Swift requires Swift 6.3.
  Collections 1.7 supports Swift 6.2.4+ through `Package@swift-6.2.swift`.
  CI selects the newest installed Xcode in `.github/workflows/build.yml`.
  Swift 6 language mode and macOS 15 remain unchanged.
  `build.sh` embeds and signs required Swift backdeployment libraries, then
  `scripts/check-swift-runtime.sh` verifies the bundle is complete.
- `build.sh` builds MLX's Metal kernels with CMake, embeds the current graph's
  materialized SDK resource bundles and packages upstream license notices.
  Do not glob old build bundles: stale FluidAudio output can remain after removal.
  MLX looks for `mlx.metallib` only beside the executable, not in
  `Contents/Resources`: call `MLXKernels.use()` before any MLX model loads.
  After an Xcode update, `build.sh` and `swift test` fail with "missing Metal
  Toolchain" until `xcodebuild -downloadComponent MetalToolchain` runs. When
  `swift test` instead cannot spawn `metal` under an old `MetalToolchain-*` mount,
  delete `.build/out`: it caches the toolchain's mount path.
- In subprocess tests, use explicit `@Sendable` task closures, a precomputed deadline and the concrete test type: the dynamic `Self`
  form failed Swift 6.3.3's region-based isolation checker.
- Give a closure property of a `@MainActor` type a `@MainActor` function type:
  a plain `async` function type runs off the main thread even in a `static let`.
- Hold an injected `sleep` with `TestGate`, and assert the pre-sleep state
  before awaiting it: a mutant that never sleeps otherwise hangs `swift test`
  until killed.
- UI, Accessibility, CGEvent and Sparkle require native verification. Render UI
  changes with `./capture-screenshots.sh`; it also regenerates `screenshots/`,
  light and dark, flipping the system to Dark Mode and back, and needs
  Accessibility and Screen Recording inside the separate macOS VM. The script
  refuses the host unless `--host` is explicitly selected for agreed diagnostics.
  The script builds in place unless `CAPTURE_SKIP_BUILD=1` is set. In a stock
  Cua guest (Command Line Tools only), set `lume set <vm> --memory 16GB
  --display 2880x1800` (16 GB keeps Gemma 4 12B `Ready`), persist `1440x900`
  HiDPI (`2.0x`) via `CGConfigureDisplayWithDisplayMode(..., .permanently)`, set
  `-g AppleKeyboardUIMode 0` so sheets open without Full Keyboard Access rings,
  compile any host-built VM helper Mach-O (`helper`, `Backdrop.app`) with
  `-target arm64-apple-macos15.0` and `LSMinimumSystemVersion = 15.0` so an older
  guest macOS build does not reject `open` with `-10825`,
  transfer the host-built bundle and host-compiled helper, wrap the backdrop
  window in an `LSUIElement` `.app` launched via `open -n` (`SCRunningApplication`
  omits raw Mach-O children of `cua-spacesd`), reopen the app via `open` to show
  Settings, and flip system appearance via SkyLight `SLSSetAppearanceThemeLegacy`
  when `cua-spacesd` lacks System Events Automation permission.
- Check a change with the `CAPTURE_*_ONLY` mode it reaches (listed at the top
  of the script); the full run is only for a screen without a mode or the
  script's shared steps. A failed capture saves the screen, the app's
  windows and AX geometry under `$TMPDIR/translate-like-me-capture-failures/`:
  diagnose from that, not a rerun.
- The capture uses ScreenCaptureKit, which composites only the app and an
  opaque backdrop, excluding unrelated windows, alerts and the Dock. A closed
  or resized target fails the capture; Settings activation settles before the
  frame and backdrop are measured.
- `-AppleInterfaceStyle Dark` in the argument domain does not darken the app;
  render Dark Mode by flipping the system appearance, as
  `capture-screenshots.sh` does.
- System Events `entire contents` does not reach the SwiftUI controls in
  Settings: press them by walking `AXUIElement` children and matching the
  title or accessibility label.
- A picker is an `AXPopUpButton` (its value is the selection): press it, then
  press the `AXMenuItem` by title, and read the result back from the defaults
  (`plutil -extract languagePairs raw`, base64 JSON) rather than sending keys,
  which land in whatever app is in front.
- System Events `keystroke` maps characters through the active layout: send
  `key code` values, and never drive another person's conversation.
- Verify dictation delivery by the user's own dictation and the
  `Dictation destination` and `read ... after N ms` log lines.
- A standalone AX probe must touch `NSApplication.shared` first, or the
  system-wide element answers `kAXErrorCannotComplete`.
- The dev bundle id is `com.wiltodelta.translatelikeme.dev`, with its own
  Accessibility grant (granted once); if it and the installed app have the
  same shortcuts set, quit one before testing them.
- Inside App Sandbox, `SecCodeCopyGuestWithAttributes` on an external
  `AF_UNIX` peer fails when that peer's binary lives in a TCC-protected folder
  (`~/Documents`, `~/Downloads`); enforce full `LOCAL_PEERTOKEN` + `TeamID`
  verification on the unsandboxed `BridgeServer` side, and let the sandboxed
  client accept same-UID peers bound inside the Team-scoped App Group container
  (`K2GT9Q4S6U.tlm`) when Seatbelt blocks reading the server path.
- Override a setting for one launch with the argument domain
  (`open -n "Translate Like Me Dev.app" --args -provider grok`). Onboarding
  opens with `-didCompleteFirstRun NO -languagePairs '<5b5d>'` (no pairs).
- The bundle is hardened, so lldb cannot attach: read a crash's stack from
  `~/Library/Logs/DiagnosticReports/TranslateLikeMe-*.ips` (JSON after the
  first line).
- Probe engine CLIs with `env -u ANTHROPIC_API_KEY -u ANTHROPIC_AUTH_TOKEN
  -u ANTHROPIC_BASE_URL`, or the harness's own variables redirect `claude`.
- Time a CLI by its answer event, not its exit: read its JSON stream in raw
  chunks (`docs/cli-translation-latency.md`). `claude --bare` refuses
  subscription auth, so it cannot replace the translation flags.
- Check a prompt change live with a temporary XCTest that calls
  `Translator.translate` or `Translator.rewrite` behind an env-var guard
  (`swift test --filter`, three runs per case, delete it after), rather than
  by pressing hotkeys: keystrokes land in whatever window is in front.
- Check the local engine live the same way: set `GPU.metallib` to the built
  app's `Contents/Resources/mlx.metallib` and pass `LocalModelFiles(base:)` the
  dev domain's `Application Support/.../Translation`; xctest's bundle has
  neither.
- Check paste delivery the same way: drive `SelectionWorkflow` with
  `LiveSelectionAccess` against a disposable AppKit window, snapshotting and
  restoring the user's clipboard around any marker it seeds. Post Copy only to
  that window, never to another app's pid, whose key window can be the user's
  own.
- Every `agy` probe or live test lands in Antigravity's history
  (`~/.gemini/antigravity-cli`); deleting its summary rows does not stick (agy
  restores them at startup), so keep live agy runs few.
- A standalone microphone probe gets the dev bundle's grant only as an `.app`
  with the dev bundle id, Developer ID signature, hardened runtime and the
  audio-input entitlement, launched with `open -W -n --stdout`; a bare binary
  reads not-determined.
- Make a Bluetooth probe refuse unless the default input is Bluetooth, and
  prove which input a probe recorded by its frames, not
  `kAudioDevicePropertyDeviceIsRunningSomewhere`.
- A microphone probe built from the worker's sources stays off the speakers
  when launched with `-dictationMutedOutputDevice probe-none` (argument
  domain): the mute sees a pending record and never engages.
- Measure latency in a release build: `swift test -c release --arch arm64
  --build-system native -Xswiftc -enable-testing --filter <probe>`; debug MLX
  hides CPU-side costs. Load probe models from an APFS clone (`cp -cR`) of the
  installed cache, never from the installed domain; a Python mlx-audio probe
  also needs the pinned revision's remaining small files in the clone
  (`snapshot_download(..., ignore_patterns=["*.safetensors"])`). Before timing,
  read GPU load (`ioreg -r -d 1 -c IOAccelerator`, `Device Utilization %`) and
  the load average (`sysctl -n vm.loadavg`).
- The `translate-like-me-product-research-monthly` routine finds and measures new
  local models by the rules in its `product.md`, with the tools in
  `scripts/product-research/`; earlier benchmarks: `docs/local-model-candidates.md`.
- A fresh worktree's first `swift build` or `./build.sh` compiles MLX past the
  10-minute tool timeout; run it detached (`nohup caffeinate -dimu ... > log &`).
  Run `./build.sh` once before `./maintain.sh` in a fresh worktree: `maintain.sh`
  runs `swift test` before `./build.sh`, and `DictationQwenTests` requires
  `Translate Like Me Dev.app/Contents/Resources/mlx.metallib` (or `TLM_QWEN_METALLIB`).
- A `.build` cloned into another worktree fails release builds until
  `.build/arm64-apple-macosx/release/ModuleCache` is deleted, and `build.sh`
  until `.build/mlx-metal` is, because both embed the old path.

## Interface

Secondary text uses `Color.secondaryText`, and the result popup keeps an opaque
semantic backing instead of glass, both to hold 4.5:1 contrast.

## Localization

The interface ships in English (the development language), ru, de, fr, es,
ja, zh-Hans, pt-BR, it and ko. Strings live in `Resources/Localizable.xcstrings`
(`InfoPlist.xcstrings` for the microphone prompt); the app target compiles
with `-emit-localized-strings` (`Package.swift`, so dependencies write none),
and `build.sh` runs `scripts/sync-strings.py`, which syncs the catalog in
place and fails on a stale string, a missing or unreviewed translation, a
format specifier that differs from the English, or InfoPlist English that
differs from `Info.plist`. A new string therefore needs all nine translations
before the bundle builds (`--prune-stale` removes strings the code dropped).
Write AppKit text as `String(localized:)` and pass SwiftUI literals straight
to `Text`/`Button`: `+` between literals, or a ternary mixing a literal with a
`String`, yields a plain `String` that is never localized. Compose no
sentence from fragments whose grammar depends on each other (gender, case);
give each variant its own string (`PopupController.ResultKind`, `ShortcutOwner`). Prompts sent
to the engines, log lines, product names and CLI commands stay English.
System Settings paths use Apple's own name per language: the `.loctable`
files of the matching pane in `/System/Library/ExtensionKit/Extensions/` and
AppKit's `MenuCommands.loctable` give them (`plutil -convert json`).
Render a localization with `CAPTURE_LANGUAGE=de CAPTURE_OUT=<dir>
./capture-screenshots.sh`; German runs longest. Add translations by script
with `json.dumps(data, indent=2, ensure_ascii=False, sort_keys=True,
separators=(",", " : "))` and no trailing newline, byte-identical to what
`xcstringstool sync` writes.
