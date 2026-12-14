#!/usr/bin/env bash
# gsg-app を Web (wasm32) 向けに書き出す。
#   必要なもの: rustup target add wasm32-unknown-unknown
#               cargo install wasm-bindgen-cli --version 0.2.130 (Cargo.lock の wasm-bindgen と同じ版)
#   使い方: tools/build_web.sh <出力先> <日本語フォント (.otf/.ttf)>
# 出力先を静的ファイルとして配信すればブラウザで遊べる (例: python3 -m http.server -d <出力先>)。
set -euo pipefail
out="${1:?出力先を指定してください}"
font="${2:?日本語フォントを指定してください}"
root="$(cd "$(dirname "$0")/.." && pwd)"
# 配信サイズを小さくするため、Web 版だけ最適化の設定を環境変数で上書きする (ネイティブの release 設定は変えない)。
export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
  CARGO_PROFILE_RELEASE_STRIP=true CARGO_PROFILE_RELEASE_PANIC=abort
target="${CARGO_TARGET_DIR:-$root/target/web}"
cargo build --manifest-path "$root/Cargo.toml" -p gsg-app --release --target wasm32-unknown-unknown --target-dir "$target"
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-dir "$out" \
  "$target/wasm32-unknown-unknown/release/gsg-app.wasm"
cp "$root/crates/gsg-app/web/index.html" "$out/"
mkdir -p "$out/fonts"
cp "$font" "$out/fonts/ja.otf"
for scen in assets/prototype assets/examples/fictional_continent; do
  mkdir -p "$out/$scen"
  cp -r "$root/$scen/." "$out/$scen/"
done
(cd "$out" && { echo "# このページが起動時に読むファイル (tools/build_web.sh が作る)"; echo fonts/ja.otf; \
  find assets -type f | LC_ALL=C sort; } > manifest.txt)
echo "書き出しました: $out"
