#!/usr/bin/env zsh
# Rebuilds todos.wasm, the component extension.toml names, from this crate. Needs the
# wasm32-wasip2 target: `rustup target add wasm32-wasip2`. Arguments go to cargo, as `--offline`.
set -euo pipefail

here=${0:A:h}
target=${CARGO_TARGET_DIR:-$here/target}
# Panic messages name source files: not under the builder's home directory.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~"

cargo build --manifest-path "$here/Cargo.toml" --target wasm32-wasip2 --release --locked --target-dir "$target" "$@"
cp "$target/wasm32-wasip2/release/todos.wasm" "$here/todos.wasm"
