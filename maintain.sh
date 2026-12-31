#!/bin/bash
# Two-tier quality gate for Translate Like Me (Rust engine + SwiftUI/AppKit UI):
#   ./maintain.sh            fast deterministic commit gate (skips release Rust FFI rebuild when crates/ untouched)
#   ./maintain.sh --release  full release gate (or GATE_RELEASE=1): rebuilds FFI, runs fix-aware Cargo.lock audit, builds .app

set -euo pipefail
cd "$(dirname "$0")"
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

MODE="commit"
for arg in "$@"; do
  case "$arg" in
    --release) MODE="release" ;;
    *) echo "usage: $0 [--release]" >&2; exit 2 ;;
  esac
done
if [ "${GATE_RELEASE:-0}" = "1" ] || [ "$MODE" = "release" ]; then
  MODE="release"
  export GATE_RELEASE=1
fi

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
SWIFT_JOBS="${SWIFT_JOBS:-4}"

command -v cargo >/dev/null 2>&1 ||
    { echo "error: cargo is not installed (brew install rustup && rustup default stable)" >&2; exit 1; }
command -v swiftlint >/dev/null 2>&1 ||
    { echo "error: swiftlint is not installed (brew install swiftlint)" >&2; exit 1; }

run_fix_aware_cargo_audit() {
  command -v osv-scanner >/dev/null 2>&1 ||
      { echo "error: osv-scanner is not installed (brew install osv-scanner)" >&2; exit 1; }
  if [ -x "$HOME/.claude/bin/audit-lockfile.py" ]; then
    "$HOME/.claude/bin/audit-lockfile.py" osv Cargo.lock
    return
  fi
  python3 - <<'PY'
import json, subprocess, sys
proc = subprocess.run(["osv-scanner", "scan", "source", "--format", "json", "--lockfile=Cargo.lock"], capture_output=True, text=True)
if proc.returncode not in (0, 1):
    sys.stderr.write(proc.stderr or proc.stdout)
    sys.exit(2)
data = json.loads(proc.stdout) if proc.stdout.strip() else {"results": []}
fixable = 0
for res in data.get("results") or []:
    for pkg in res.get("packages") or []:
        name = (pkg.get("package") or {}).get("name", "")
        ver = (pkg.get("package") or {}).get("version", "")
        by_id = {v["id"]: v for v in pkg.get("vulnerabilities") or [] if "id" in v}
        for grp in pkg.get("groups") or []:
            fixes = sorted({
                ev["fixed"]
                for vid in grp.get("ids") or []
                for aff in (by_id.get(vid, {}).get("affected") or [])
                if not (aff.get("package") or {}).get("name") or (aff["package"]["name"].lower() == name.lower())
                for rng in (aff.get("ranges") or [])
                for ev in (rng.get("events") or [])
                if ev.get("fixed")
            })
            tag = "BLOCK" if fixes else "REPORT"
            if fixes:
                fixable += 1
            print(f"[{tag}] {name} {ver} - {(grp.get('ids') or ['?'])[0]} ({'fixed in ' + ', '.join(fixes) if fixes else 'no fix available'})")
if fixable:
    sys.exit(1)
PY
}

run_in_gate_slot() {
  if [ -x "$HOME/.claude/bin/gate-slot.py" ]; then
    "$HOME/.claude/bin/gate-slot.py" gate -- "$@"
  else
    "$@"
  fi
}

rust_changed=0
if ! git diff --quiet HEAD -- crates Cargo.toml Cargo.lock 2>/dev/null \
    || [[ -n "$(git ls-files --others --exclude-standard -- crates Cargo.toml Cargo.lock 2>/dev/null || true)" ]]; then
    rust_changed=1
elif [[ -f target/swift-ffi/libtlm_ffi.a ]] \
    && [[ -n "$(find crates Cargo.toml Cargo.lock -newer target/swift-ffi/libtlm_ffi.a -print -quit 2>/dev/null || true)" ]]; then
    rust_changed=1
fi

if [[ "$MODE" = "release" || "$rust_changed" -eq 1 || ! -f target/swift-ffi/libtlm_ffi.a ]]; then
    cargo fmt --all
    cargo fmt --all -- --check

    OVER_LIMIT="$(find crates -name '*.rs' -print0 | xargs -0 wc -l | awk '$2 != "total" && $1 > 500 {print}')"
    if [[ -n "$OVER_LIMIT" ]]; then
        echo "error: Rust source files exceed 500-line limit:" >&2
        echo "$OVER_LIMIT" >&2
        exit 1
    fi

    run_in_gate_slot bash -c '
        set -euo pipefail
        cargo clippy --workspace --all-targets -- -D warnings
        cargo test --workspace
        cargo build --release --target aarch64-apple-darwin -p tlm-ffi
    '
    mkdir -p target/swift-ffi
    if ! cmp -s target/aarch64-apple-darwin/release/libtlm_ffi.a target/swift-ffi/libtlm_ffi.a; then
        cp target/aarch64-apple-darwin/release/libtlm_ffi.a target/swift-ffi/libtlm_ffi.a
    fi
else
    echo "Skipping Rust checks and FFI rebuild (crates/ and Cargo.* unchanged and libtlm_ffi.a exists; use --release for full run)"
fi

swiftlint lint --fix
# `--fix` prints only what it corrected; fail on what it could not fix, as CI does.
swiftlint lint --strict --quiet

if [[ -z "${TLM_QWEN_METALLIB:-}" && ! -f "Translate Like Me Dev.app/Contents/Resources/mlx.metallib" ]]; then
    swift package resolve
    mkdir -p .build/test-metal
    run_in_gate_slot bash -c '
        set -euo pipefail
        bash scripts/build-mlx-metallib.sh .build/test-metal
        TLM_QWEN_METALLIB="$PWD/.build/test-metal/mlx.metallib" swift test -j "$1"
    ' _ "$SWIFT_JOBS"
else
    run_in_gate_slot swift test -j "$SWIFT_JOBS"
fi

if [[ "$MODE" = "release" ]] || ! git diff --quiet HEAD -- Cargo.lock 2>/dev/null; then
    run_fix_aware_cargo_audit
fi

# The release bundle runs on --release (assembly, actool, Sparkle embedding,
# signing, and SDK stamp check); ordinary commit gates stop after swift test.
if [[ "$MODE" = "release" ]]; then
    run_in_gate_slot ./build.sh
else
    echo "Skipping release .app bundle build (use --release or GATE_RELEASE=1 for ./build.sh)"
fi
