# Build and release

Relocated from the repo root `CLAUDE.md`. Installation and the product overview
live in the [README](../README.md), with setup, usage, and troubleshooting in
the [user guide](user-guide.md). This file carries the engineering procedures.

## Local build

Core domain logic, CLI execution and stream parsing, Hugging Face snapshot verification,
audio capture/resampling, Accessibility/pasteboard delivery, global shortcuts, and the
App Group UNIX bridge live in a Rust workspace (`Cargo.toml`: `tlm-platform`, `tlm-core`,
and `tlm-ffi`, compiled as `aarch64-apple-darwin` static library `target/swift-ffi/libtlm_ffi.a`
and linked into Swift via the `CTlmFFI` C module), paired with the native SwiftUI/AppKit UI
and thin Apple Silicon MLX / WhisperKit / Core ML execution adapters.
The app manifest uses SwiftPM tools 6.2 and Swift 6 language mode, with macOS 15
support. MLX Swift 0.32.3 requires a Swift 6.3 compiler (Xcode 26.6 or later).
Collections 1.7 supports Swift 6.2.4+ through its versioned
`Package@swift-6.2.swift`; MLX sets the app's higher compiler floor.
CI selects the newest installed Xcode in [the build workflow](../.github/workflows/build.yml).
`build.sh` includes the WhisperKit, Whisper, Silero, Qwen, and Fluid Speech Pro
license notices. FluidAudio is no longer included in the app.
Fluid Speech Pro and Qwen run through MLX Audio Swift and MLX Swift, Whisper through
MLX Swift. CMake builds the pinned MLX
Metal kernels (`scripts/build-mlx-metallib.sh`), using the app's macOS minimum;
`build.sh` embeds them before signing. Kernel build output is keyed by source
revision, SDK and deployment target. The build also copies materialized resource
bundles from the current SwiftPM graph and packages resolved upstream notices.
The build also uses `swift-stdlib-tool` to embed required Swift backdeployment
libraries in `Contents/Frameworks`, signs them before the app, and runs
`scripts/check-swift-runtime.sh` to reject a missing or invalidly signed runtime.
This includes the Span compatibility library needed on macOS 15 by Collections 1.7.
Unused graph targets need not produce bundles; stale bundles outside the graph
must stay out of the app. CMake is required locally and installed in CI.

Cloning `.build` into another worktree preserves absolute paths in Swift's
release `ModuleCache` and the `.build/mlx-metal/` CMake cache. Recreate those
generated caches in the destination before building; keep the source
checkout's caches intact.

- **Build and assemble the app bundle:** `./build.sh` (`EDITION=direct`, the
  default). It builds an arm64-only release binary, copies it and `Resources/`
  into `Translate Like Me Dev.app` (`Translate Like Me.app` with `RELEASE=1`),
  compiles the Icon Composer icon, registers the Remember Correction service,
  and code-signs the bundle.
- **Mac App Store and Bridge editions:** `EDITION=mas ./build.sh` compiles the
  app target with `TLM_EDITION=mas` (`-DAPP_STORE`, excluding `Updater.swift`
  and omitting `Sparkle.framework` linkage), strips `SU*` keys from `Info.plist`,
  embeds `Resources/PrivacyInfo.xcprivacy` (declaring `UserDefaults`,
  `FileTimestamp`, `DiskSpace`, and `SystemBootTime`),
  registers Translate and Rewrite services alongside Remember Correction,
  stamps `com.wiltodelta.translatelikeme.mas` (`.mas.dev` when `RELEASE` is unset),
  normalizes bundle file permissions (`chmod -R a+rX`, avoiding `ITMS-90255` on
  `0600` provisioning profiles),
  signs with `Resources/Entitlements-MAS.plist` (`com.apple.security.app-sandbox`,
  `audio-input`, `network.client`, and App Group `K2GT9Q4S6U.tlm`, plus
  `com.apple.application-identifier` and `com.apple.developer.team-identifier`
  when `RELEASE=1`), embeds `MAS_PROVISIONING_PROFILE` when supplied
  (`~/.appstoreconnect/profiles/Translate_Like_Me_MAS.provisionprofile`), and
  builds an installer `.pkg` via `productbuild` when `PACKAGE_MAS=1` is set
  (`Apple Distribution` and `3rd Party Mac Developer Installer` in the login
  keychain, backed up under `~/.appstoreconnect/signing/`). Validate or upload
  to App Store Connect (app ID `6836458723`) with
  `xcrun altool --validate-app -f Translate-Like-Me-MAS.pkg --type macos` and
  `xcrun altool --upload-package Translate-Like-Me-MAS.pkg --type macos`.
  `EDITION=bridge ./build.sh` builds the lightweight `Translate Like Me Bridge.app`
  companion (`com.wiltodelta.translatelikeme.bridge`, Developer ID, `LSUIElement`,
  `Resources/Entitlements-Bridge.plist`), which listens on the App Group UNIX
  socket (`~/Library/Group Containers/K2GT9Q4S6U.tlm/s`), verifies connecting
  peers' `audit_token_t` against Team `K2GT9Q4S6U`, and upgrades an installed
  Mac App Store copy in place with `AXUIElement`/`CGEvent` text replacement,
  cursor-aware dictation, `Option` hold, and speaker muting without reinstalling
  the main app.
- **Localization:** the app target compiles with `-emit-localized-strings`
  (`Package.swift`), so the compiler lists every localizable string;
  `build.sh` runs `scripts/sync-strings.py`, which syncs them into
  `Resources/Localizable.xcstrings` and stops the build on any string not
  translated into every language, and `xcstringstool compile` writes one
  `<language>.lproj` per localization, English included (CLAUDE.md,
  Localization).
- **Native build system, on purpose:** SwiftPM's default swiftbuild (Xcode 27,
  measured 2026-09-23) stamps the binary's `LC_BUILD_VERSION` sdk with the
  deployment target (15.0) instead of the SDK it compiled against, and AppKit
  reads that stamp to pick the linked-on behavior. `build.sh` passes
  `--build-system native` and fails if the stamp differs from
  `xcrun --show-sdk-version`.
- **App icon:** `Resources/AppIcon.icon` is the Icon Composer source (square
  layers; macOS 26+ masks the icon and would otherwise put the old round art in
  a gray plate). `build.sh` compiles it with `xcrun actool` into `Assets.car`
  plus a flat `AppIcon.icns` for macOS 15; this needs Xcode 26 or later on a
  macOS 26 host (on macOS 15 actool's asset agent crashes, so CI runs on
  `macos-26`). Its
  layers (brows, eyes, pupils, open mouth) are flat SVGs, so macOS 27 gives
  each its own Liquid Glass, and `icon.json` holds their colors and dark and
  tinted variants; both are written by `uv run scripts/make-icon-layers.py`.
  It then renders `Resources/appicon_1024.png` from the icon with `ictool`
  (inside Icon Composer.app, which also renders every appearance for review).
  The face smiles because the earlier one, frowning and swearing "@!%$", read
  as angry to users (replaced 2026-10-23).
- **Menu bar icon:** `Resources/MenuBarIcon.png` (idle, the smiling face as an outline)
  and `MenuBarBusy.png` (a solid tile with the features cut out) are template
  images drawn by `uv run scripts/make-menubar-icons.py`, in the outline / fill
  pairing Rota and Watch Me While I Fall Asleep use.
- **Screenshots:** `./capture-screenshots.sh` rebuilds the app and regenerates
  `screenshots/` (the menu, General, Translation, Rewrite, and the listening and
  recognizing dictation indicators, translation and Rewrite progress, and the
  Dictation settings pane), each in the light appearance
  and in Dark Mode (`*-dark.png`, which Victor's personal website shows to dark-mode visitors).
  It switches the system appearance for the dark pass and restores the
  user's on exit. ScreenCaptureKit composites only the app and an opaque
  backdrop, excluding alerts, the Dock and unrelated windows. The script waits
  for Settings activation to settle and verifies the target's exact frame before
  and after capture; a closed or resized target fails. Its header comment explains
  the settings overrides and restoration. The terminal and the build need
  Accessibility, so a build under a new signature prompts until granted.
  `CAPTURE_ONBOARDING_ONLY=1 CAPTURE_OUT=<dir> ./capture-screenshots.sh`
  traverses translation setup and the dictation-only route, including Back and
  Done, with synthetic engine health and no microphone access. Add
  `CAPTURE_APPEARANCE=current` to leave the system theme and pointer untouched;
  the capture fails if the theme changes while a frame is being recorded.
  `CAPTURE_ACTIVITY_ONLY=1 CAPTURE_OUT=<dir> ./capture-screenshots.sh` captures
  all four activity states, waits for each panel frame to settle, and presses
  each Cancel button to verify dismissal.
  Add `CAPTURE_LANGUAGE=de` to check the German labels.
  Release 3.7.12 captures use `CAPTURE_LOCAL_MODEL=gemma-4-12b` to show the
  newly available model in Translation and Manage Models.
  `CAPTURE_RESULTS_ONLY=1 CAPTURE_OUT=<dir> ./capture-screenshots.sh` checks
  the recovery submenu's empty, partial and full states.
  `CAPTURE_POPUP_ONLY=1 CAPTURE_OUT=<dir> ./capture-screenshots.sh` renders short
  and long results in the copy panel.
  `CAPTURE_VOCABULARY_ONLY=1 CAPTURE_OUT=<dir> ./capture-screenshots.sh` checks
  Dictation's empty and populated Vocabulary section, the Edit Vocabulary sheet
  and its Done and Escape dismissals; `CAPTURE_SKIP_BUILD=1` reuses an already
  built bundle.
- **CRITICAL:** `swift build` alone updates only the SwiftPM build directory; it
  does NOT refresh the binary inside the assembled `.app`. Always run `./build.sh`
  before installing or testing the bundle, otherwise you run a stale binary.
- **Install for local use:** copy `Translate Like Me Dev.app` to `/Applications`
  and launch it alongside the release. It has its own settings and permission
  grants. Quit only a development copy you intend to replace; keep the installed
  release available. Both are menu-bar accessories (no Dock icon).
- **Signing:** `build.sh` signs with the "Developer ID Application: Victor
  Kuznetsov (K2GT9Q4S6U)" identity when the keychain has it, with the hardened
  runtime and a secure timestamp; its designated requirement keeps the
  Accessibility grant across rebuilds and releases. Without it the bundle is
  signed ad hoc and Accessibility re-prompts after every rebuild. The identity (with
  its private key) and the App Store Connect API key (team key "Notarization",
  role Developer, used only for notarization) are in the login keychain and
  backed up in 1Password, Private vault, item "Apple Developer ID: Victor
  Kuznetsov (K2GT9Q4S6U)": the `.p12` with its password, the `.p8`, the key
  and issuer IDs, and the commands that restore both on a new Mac.
- **Notarization:** `RELEASE=1 ./build.sh && ./notarize.sh` signs with a secure
  timestamp (everyday builds skip it, so they work offline), submits the bundle,
  staples the ticket, checks it with `spctl` and writes
  `Translate-Like-Me-vX.Y.Z-macOS.zip` (`EDITION=bridge` does the same for
  `Translate Like Me Bridge.app` -> `Translate-Like-Me-Bridge-vX.Y.Z-macOS.zip`).
  It reads the team-wide notarytool profile
  `notary-K2GT9Q4S6U` from the login keychain (`xcrun notarytool
  store-credentials`, command in the script header); other apps of the same
  team reuse it. `build.sh` passes `Resources/Entitlements.plist` to the final
  signature so dictation can use microphone input under the hardened runtime.

## Release process

Automated via GitHub Actions ([`.github/workflows/build.yml`](../.github/workflows/build.yml)):

1. Complete the local pre-commit gate, push the candidate commit to main and
   wait for the entire main CI run to succeed on that exact commit. Fix a failed
   candidate and repeat this step under the same planned version. Follow the
   global sequential-release rule; preparation failures never consume versions.
2. Only then run `git tag -a vX.Y.Z -F notes.md` and `git push origin vX.Y.Z`.
   Never push the candidate commit and its final release tag together. The annotation's
   first line is the title ("Translate Like Me X.Y.Z"); its body, after a blank
   line, is the release notes in Markdown. The workflow refuses a tag that is
   not `vX.Y.Z` or not above every earlier tag: Sparkle offers only a higher
   version, so a lower number never reaches anybody on the newer release.
3. The workflow checks `cargo fmt`, the 500-line `.rs` cap across `crates/`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `osv-scanner --lockfile=Cargo.lock`, and `cargo test --workspace`, builds
   `target/swift-ffi/libtlm_ffi.a`, runs SwiftLint and `swift test`, verifies
   `EDITION=mas ./build.sh` compiles cleanly without Sparkle linkage, imports the Developer ID
   identity and the notarytool profile into a temporary keychain, builds and
   signs both `RELEASE=1 ./build.sh` and `RELEASE=1 EDITION=bridge ./build.sh`
   (which stamp `X.Y.Z` from the tag), notarizes and staples both via
   `./notarize.sh` and `EDITION=bridge ./notarize.sh`, and publishes a GitHub
   Release with `Translate-Like-Me-vX.Y.Z-macOS.zip` and
   `Translate-Like-Me-Bridge-vX.Y.Z-macOS.zip` attached. The keychain is deleted
   at the end.
4. It also generates `appcast.xml` (for Direct) and `bridge-appcast.xml` (for
   Bridge) with Sparkle's `generate_appcast`: this release only, its EdDSA
   signature, and the tag body embedded as Markdown release notes (also the
   GitHub release body). Direct's `SUFeedURL` is
   `releases/latest/download/appcast.xml` and Bridge's is
   `releases/latest/download/bridge-appcast.xml`, so publishing the release is
   what offers updates to installed copies of both.
5. A second job, `homebrew`, points the cask in
   [wiltodelta/homebrew-tap](https://github.com/wiltodelta/homebrew-tap)
   (`Casks/translate-like-me.rb`) at the new release, committing the new
   `version` and the zip's `sha256` (the build job's `zip-sha256` output). It
   pushes with the `HOMEBREW_TAP_DEPLOY_KEY` secret, the private half of the
   write deploy key "translate-like-me release" on the tap (created 2026-09-26;
   no expiry, no other copy: to rotate, make a new pair, replace the deploy key
   and the secret), and fails loudly without it. The cask has `auto_updates
   true`, so brew leaves installed copies to Sparkle; the bump only keeps new
   installs current.

Sparkle (`Updater.swift`, `SPUStandardUpdaterController`) is the one updater.
`build.sh` copies `Sparkle.framework` from the SwiftPM build into
`Contents/Frameworks`, adds the `@executable_path/../Frameworks` rpath, removes
its XPC services (they exist for sandboxed apps; this one is not), ships its
MIT license as `Sparkle LICENSE.txt`, and signs `Autoupdate`, `Updater.app`,
the framework and the app in that order, per Sparkle's manual-signing docs.
The final app signature uses `Resources/Entitlements.plist` to allow microphone
input under the hardened runtime; `Info.plist` contains the microphone purpose.
WhisperKit is statically linked through SwiftPM. Its MIT notice and Whisper's
MIT notice and Silero's MIT notice are copied into Resources. Dictation model,
speech detector and tokenizer assets download
during setup, on first enable or from Manage Models into the bundle-id-specific
Application Support directory; they
are not bundled with the app or shared with the installed release's dev cache. The
EdDSA private key is in the login keychain (Sparkle's `generate_keys`), in the
1Password item as "Sparkle EdDSA private key" and in the `SPARKLE_PRIVATE_KEY`
secret; one key serves every app of the team, and `SUPublicEDKey` in
`Info.plist` is its public half. Losing it means shipping a new public key in a
release signed with the old one. The end-to-end path (old build, local appcast,
Install Update, relaunch into the new version) was run on 2026-09-24.

The repository secrets it reads are `DEVELOPER_ID_P12_BASE64` and
`DEVELOPER_ID_P12_PASSWORD` (the identity as a `.p12`),
`NOTARY_KEY_P8_BASE64`, `NOTARY_KEY_ID`, `NOTARY_ISSUER_ID`,
`SPARKLE_PRIVATE_KEY`, and `HOMEBREW_TAP_DEPLOY_KEY` for the cask bump. Only tag
builds read them, and GitHub never passes them to pull requests from forks; branch
builds stay ad hoc. The Developer ID certificate expires on 2031-09-17: renew it
on the Apple Developer portal and reset the two identity secrets.

`build.sh` stamps the bundle with the latest tag (`git describe --tags
--abbrev=0`); without a tag a local build keeps the `0.0.0` placeholder from the
committed `Info.plist` and CI refuses to build. A local build never reports
an older version than the release, which Sparkle would then offer over it.
Local bundles are for local use, not distribution.

Verify a release before moving on (re-download, then check the signature and the
stapled ticket):

```bash
gh release download vX.Y.Z -p "*.zip" -D /tmp/asset-check && \
  ditto -x -k /tmp/asset-check/*.zip /tmp/asset-check/app && \
  spctl -a -vv "/tmp/asset-check/app/Translate Like Me.app" && \
  xcrun stapler validate "/tmp/asset-check/app/Translate Like Me.app"
```

## Mac App Store submission

Submit every release to Apple for review. The tag workflow checks that the
store edition compiles. The signed upload and review submission are separate
steps of the same release, including when only Direct or Bridge changed.

1. Check app `6836458723` in App Store Connect for the live version, existing
   builds and active submissions. Resume a draft for the same tag. If the
   tagged version is already submitted, verify its status and leave it in
   the queue. Never replace a newer version with an older one.
2. If the matching build is processing, wait for it. If it is valid, skip
   to step 3. If it is missing, use a clean checkout of the published
   tag and run
   `RELEASE=1 EDITION=mas PACKAGE_MAS=1 ./build.sh` with the matching
   `MAS_PROVISIONING_PROFILE` described above. Verify the bundle ID, version,
   sandbox entitlements, absence of Sparkle and both app and installer
   signatures. Validate the package with `altool`, upload it once and wait for
   the matching build to finish processing.
3. Once the new build is valid, recheck the previous version. Replacing an
   older unapproved version is part of every release and needs no separate
   approval. If it is waiting for review, in review or waiting for export
   compliance, [withdraw the submission](https://developer.apple.com/help/app-store-connect/manage-submissions-to-app-review/remove-a-submission-from-review/)
   and wait for the version to become editable. Apple removes all items in
   that submission and restarts review on resubmission. Record any companion
   items first and include them again. Leave approved versions alone.
4. Update the older editable `MAC_OS` version to the new tag's version number,
   or create a version if none is pending. Write What's New in every
   `docs/app-store/<locale>.json` from the changes since the last **store**
   version, then copy those files to App Store Connect. Exclude Sparkle and
   Bridge-only changes. Check the inherited screenshots,
   [listing copy and capture scenarios](app-store/capture.md),
   review instructions, privacy and export compliance, attach the processed
   build and preserve automatic release after approval.
5. Add that version to the review submission and submit it. Read back the
   submission, version and build in App Store Connect. Report the review
   status alongside GitHub and Homebrew. An uploaded build or a draft still
   needs submission. Distinguish waiting for Apple from live availability.

## Website

The product page is <https://wiltodelta.com/projects/translate-like-me/> on
Victor's personal website, alongside `/projects/translate-like-me/support/` and
`/projects/translate-like-me/privacy/` (`AppEdition.supportURL`,
`AppEdition.privacyURL`, and App Store Connect's Support and Privacy Policy URLs). `website-content.json` supplies its introduction and
feature sections from the published release tag, alongside the General settings
screenshots. The site's icon is generated separately from
`assets/brand-sources/translate-like-me.png` by `pnpm run assets:build`;
refreshing release content alone does not replace it. For every release, follow
`wiltodelta-app/docs/product-updates.md`, "What product repositories owe the site",
for website impact assessment, asset and copy preparation, preview, the required
publication decision and live verification.

Since 2026-10-23 `translatelikeme.com` only
redirects there: a Cloudflare Redirect Rule ("Redirect to wiltodelta.com
product page") answers every request on the root and `www` with a 301, over
a proxied placeholder A record `192.0.2.1` and a proxied `www` CNAME to the
root. The domain is registered at Namecheap (2026-10-01) with Cloudflare DNS
on the free plan. Keep two TXT records, since deleting either unverifies the
domain:

- `_github-pages-challenge-wiltodelta`: stops any other account publishing
  GitHub Pages on the domain.
- `google-site-verification=...` on the root: keeps the Google Search Console
  property (added 2026-10-01) for the change of address.

Mail to any address at the domain goes to kuznetsov.va@gmail.com through
Cloudflare Email Routing (catch-all rule; the MX, SPF and DKIM records are
Cloudflare's). Cloudflare is there for that: Email Routing is free only with
Cloudflare DNS, and the free tiers elsewhere refuse a newly registered domain
(Forward Email) or hold one domain (ImprovMX, already used).
