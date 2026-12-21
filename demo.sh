#!/usr/bin/env bash
# Replays the February 2026 YieldBlox hack against three Blend v2 pools on your own computer.
# Needs only Rust (https://rustup.rs). No account, key, network node or environment variable.
set -euo pipefail
cd "$(dirname "$0")"

if ! command -v cargo >/dev/null; then
  echo "This demo needs Rust. Install it from https://rustup.rs and run ./demo.sh again." >&2
  exit 1
fi
echo "Building (a minute or two the first time)..."
cargo test --quiet -p guard-oracle --test blend -- --exact demo --nocapture --test-threads=1 2>&1 |
  grep -vE '^(running|test result|\.|Writing test snapshot)' | cat -s
