#!/bin/bash
# Canonical quality gate for Translate Like Me (Rust engine + SwiftUI/AppKit UI):
# rustfmt, 500-line Rust cap, strict clippy, fatal osv-scanner, Rust tests,
# SwiftLint with fixes, Swift tests, and signed .app bundle.

set -euo pipefail
cd "$(dirname "$0")"
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

command -v cargo >/dev/null 2>&1 ||
    { echo "error: cargo is not installed (brew install rustup && rustup default stable)" >&2; exit 1; }
command -v osv-scanner >/dev/null 2>&1 ||
    { echo "error: osv-scanner is not installed (brew install osv-scanner)" >&2; exit 1; }
command -v swiftlint >/dev/null 2>&1 ||
    { echo "error: swiftlint is not installed (brew install swiftlint)" >&2; exit 1; }

cargo fmt --all
cargo fmt --all -- --check

OVER_LIMIT="$(find crates -name '*.rs' -print0 | xargs -0 wc -l | awk '$2 != "total" && $1 > 500 {print}')"
if [[ -n "$OVER_LIMIT" ]]; then
    echo "error: Rust source files exceed 500-line limit:" >&2
    echo "$OVER_LIMIT" >&2
    exit 1
fi

cargo clippy --workspace --all-targets -- -D warnings
osv-scanner --lockfile=Cargo.lock
cargo test --workspace

cargo build --release --target aarch64-apple-darwin -p tlm-ffi
mkdir -p target/swift-ffi
if ! cmp -s target/aarch64-apple-darwin/release/libtlm_ffi.a target/swift-ffi/libtlm_ffi.a; then
    cp target/aarch64-apple-darwin/release/libtlm_ffi.a target/swift-ffi/libtlm_ffi.a
fi

swiftlint lint --fix
# `--fix` prints only what it corrected; fail on what it could not fix, as CI does.
swiftlint lint --strict --quiet

if [[ -z "${TLM_QWEN_METALLIB:-}" && ! -f "Translate Like Me Dev.app/Contents/Resources/mlx.metallib" ]]; then
    swift package resolve
    mkdir -p .build/test-metal
    bash scripts/build-mlx-metallib.sh .build/test-metal
    export TLM_QWEN_METALLIB="$PWD/.build/test-metal/mlx.metallib"
fi

swift test
# The bundle, not a bare `swift build -c release`: assembly, actool, Sparkle
# embedding, signing and the SDK stamp check would otherwise run only in CI.
./build.sh
