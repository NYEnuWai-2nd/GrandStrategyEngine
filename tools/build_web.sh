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
if [ "${GSG_SKIP_WASM_OPT:-0}" != "1" ] && command -v wasm-opt >/dev/null 2>&1; then
  if wasm-opt -Os \
    --enable-bulk-memory \
    --enable-nontrapping-float-to-int \
    --enable-sign-ext \
    --enable-multivalue \
    --enable-reference-types \
    "$out/gsg-app_bg.wasm" -o "$out/gsg-app_bg.wasm.opt"; then
    mv -f "$out/gsg-app_bg.wasm.opt" "$out/gsg-app_bg.wasm"
  else
    echo "wasm-opt による圧縮をスキップしました" >&2
    rm -f "$out/gsg-app_bg.wasm.opt"
  fi
fi
cp "$root/crates/gsg-app/web/index.html" "$out/"
if [ -f "$root/crates/gsg-app/web/manifest.webmanifest" ]; then
  cp "$root/crates/gsg-app/web/manifest.webmanifest" "$out/manifest.webmanifest"
fi
# アイコン類と OGP 画像は tools/gen_brand.py (新ロゴのマークから) が crates/gsg-app/web/ と assets/brand/ に生成・コミット済み
for icon in favicon.png apple-touch-icon.png icon-192.png icon-512.png icon-maskable-512.png; do
  cp "$root/crates/gsg-app/web/$icon" "$out/$icon"
done
if [ -f "$root/crates/gsg-app/assets/brand/ogp.png" ]; then
  cp "$root/crates/gsg-app/assets/brand/ogp.png" "$out/ogp.png"
fi
: > "$out/.nojekyll"
mkdir -p "$out/fonts"
cp "$font" "$out/fonts/ja.otf"
if [ -f "$root/fonts/LICENSE-NotoSansCJK.txt" ]; then
  cp "$root/fonts/LICENSE-NotoSansCJK.txt" "$out/fonts/LICENSE-NotoSansCJK.txt"
fi
for scen in assets/japan_regions assets/prototype assets/examples/fictional_continent; do
  mkdir -p "$out/$scen"
  cp -r "$root/$scen/." "$out/$scen/"
done
(cd "$out" && { echo "# このページが起動時に読むファイル (tools/build_web.sh が作る)"; echo fonts/ja.otf; \
  find assets -type f | LC_ALL=C sort; } > manifest.txt)
echo "書き出しました: $out"
