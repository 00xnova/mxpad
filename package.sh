#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
cargo build --locked --release --target-dir target
stage=target/arch
mkdir -p "$stage/fonts" "$stage/notices"
install -m755 target/release/mxpad "$stage/mxpad"
install -m644 packaging/* README.md LICENSE "$stage"
install -m644 fonts/*.ttf "$stage/fonts"
cp -r notices/. "$stage/notices/"
(cd "$stage" && makepkg --force --clean)
