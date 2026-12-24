#!/bin/sh
# Construit le module WebAssembly du client web dans crates/server/web/wasm,
# d'où il est intégré au binaire du serveur. À relancer après toute
# modification de crates/web, crates/e2e ou crates/proto.
#
# Prérequis : rustup target add wasm32-unknown-unknown
#             cargo install wasm-bindgen-cli --version <celle de Cargo.lock>
set -eu
cd "$(dirname "$0")/../.."
# Le module est versionné : il ne doit pas contenir les chemins de la machine qui
# le construit. RUSTFLAGS remplace les options de .cargo/config.toml, reprises ici.
export RUSTFLAGS="--cfg getrandom_backend=\"wasm_js\" \
  --remap-path-prefix=$HOME=/build \
  --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo \
  --remap-path-prefix=$PWD=/synkeus"
cargo build --release -p synkeus-web --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript \
  --out-dir crates/server/web/wasm \
  target/wasm32-unknown-unknown/release/synkeus_web.wasm
ls -l crates/server/web/wasm
