#!/usr/bin/env bash
# Build the wasm frontend and generate the JS bindings into ./pkg.
#
#   ./yagbae-frontend/web/build.sh
#   ./yagbae-frontend/web/serve.sh   # then open http://localhost:8000
#
# Needs the wasm target (`rustup target add wasm32-unknown-unknown`) and a `wasm-bindgen` CLI
# whose version matches the `wasm-bindgen` crate (`cargo install wasm-bindgen-cli --version 0.2.130`).
set -euo pipefail

web_dir="$(cd "$(dirname "$0")" && pwd)"
root="$(dirname "$(dirname "$web_dir")")"
cd "$root"

cargo build --profile wasm-release --target wasm32-unknown-unknown -p yagbae-frontend --lib

# Clean first: wasm-bindgen only adds to `pkg`, so a snippet from an earlier build (e.g. a moved
# `inline_js` block) would otherwise linger, unused.
rm -rf "$web_dir/pkg"
wasm-bindgen --target web --no-typescript \
  --out-dir "$web_dir/pkg" \
  "target/wasm32-unknown-unknown/wasm-release/yagbae_frontend.wasm"

# Shrink and speed up the wasm with binaryen's `wasm-opt`, if it's installed.
# Safe after wasm-bindgen: exports, including the `__wbindgen_*` ones the JS glue calls, are preserved.
if command -v wasm-opt >/dev/null 2>&1; then
  wasm_wasm="$web_dir/pkg/yagbae_frontend_bg.wasm"
  wasm-opt -O3 "$wasm_wasm" -o "$wasm_wasm.opt"
  mv "$wasm_wasm.opt" "$wasm_wasm"
  echo "wasm-opt: $(wc -c < "$wasm_wasm") bytes"
else
  echo "wasm-opt not found; install binaryen to shrink/speed the wasm"
fi

echo "built $web_dir/pkg; serve with $web_dir/serve.sh"
