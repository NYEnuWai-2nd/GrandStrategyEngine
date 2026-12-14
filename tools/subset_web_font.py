#!/usr/bin/env python3
"""Web 版 (wasm32) 向けに Noto Sans CJK JP フォントをサブセット化する。

ASCII・JIS X 0208 第一/第二水準・半角/全角カナ・一般記号に加え、
ソースコード・UI HTML・シナリオ JSON に現れる文字をすべて残す。
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from fontTools.subset import Options, Subsetter, load_font, save_font
from fontTools.ttLib import TTCollection

DEFAULT_FONT_CANDIDATES = (
    Path("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
    Path("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
    Path("/usr/share/fonts/opentype/noto/NotoSansCJKjp-Regular.otf"),
)

EXTRA_SYMBOLS = (
    "—…「」『』【】・〜ー※→←↑↓×÷±‰°℃"
    "①②③④⑤⑥⑦⑧⑨⑩"
    "■□▲△▼▽●○◆◇★☆"
)


def find_default_font() -> Path:
    for path in DEFAULT_FONT_CANDIDATES:
        if path.is_file():
            return path
    tried = ", ".join(str(p) for p in DEFAULT_FONT_CANDIDATES)
    raise FileNotFoundError(f"Noto Sans CJK フォントが見つかりません ({tried})")


def detect_ttc_jp_index(ttc_path: Path) -> int:
    ttc = TTCollection(str(ttc_path))
    try:
        for idx, font in enumerate(ttc.fonts):
            name_table = font.get("name")
            if name_table is None:
                continue
            for name_id in (1, 4, 6):
                val = name_table.getDebugName(name_id) or ""
                if "JP" in val:
                    return idx
    finally:
        ttc.close()
    return 0


def collect_codepoints(root: Path) -> set[int]:
    cps: set[int] = set(range(0x20, 0x7F))

    # JIS X 0208 (EUC-JP 0xA1..0xFE x 0xA1..0xFE)
    for lead in range(0xA1, 0xFF):
        for trail in range(0xA1, 0xFF):
            try:
                ch = bytes([lead, trail]).decode("euc_jp")
            except UnicodeDecodeError:
                continue
            for c in ch:
                cps.add(ord(c))

    # CJK 記号・ひらがな・カタカナ・全角/半角フォーム
    for block in (
        range(0x3000, 0x3040),
        range(0x3041, 0x30A0),
        range(0x30A0, 0x3100),
        range(0xFF01, 0xFFF0),
    ):
        cps.update(block)

    for ch in EXTRA_SYMBOLS:
        cps.add(ord(ch))

    scan_paths: list[Path] = []
    crates_dir = root / "crates"
    if crates_dir.is_dir():
        scan_paths.extend(crates_dir.rglob("*.rs"))
    index_html = root / "crates" / "gsg-app" / "web" / "index.html"
    if index_html.is_file():
        scan_paths.append(index_html)
    assets_dir = root / "assets"
    if assets_dir.is_dir():
        scan_paths.extend(assets_dir.rglob("*.json"))

    for path in scan_paths:
        text = path.read_text(encoding="utf-8", errors="ignore")
        for ch in text:
            if ord(ch) >= 0x20:
                cps.add(ord(ch))

    return cps


def main() -> int:
    repo_default = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description="Subset Noto Sans CJK JP for gsg-app wasm32.")
    parser.add_argument("--out", required=True, help="Output .otf file path")
    parser.add_argument("--font", help="Input .ttc/.otf/.ttf font path (auto-detected if omitted)")
    parser.add_argument("--root", default=str(repo_default), help="Repository root path")
    args = parser.parse_args()

    src = Path(args.font) if args.font else find_default_font()
    if not src.is_file():
        print(f"Font file not found: {src}", file=sys.stderr)
        return 1

    root = Path(args.root).resolve()
    out_path = Path(args.out)

    codepoints = collect_codepoints(root)
    options = Options()
    if src.suffix.lower() == ".ttc":
        options.font_number = detect_ttc_jp_index(src)
    options.flavor = None

    font = load_font(str(src), options)
    try:
        subsetter = Subsetter(options)
        subsetter.populate(unicodes=sorted(codepoints))
        subsetter.subset(font)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        save_font(font, str(out_path), options)
        glyphs = len(font.getGlyphOrder())
    finally:
        font.close()

    size = out_path.stat().st_size
    print(f"Subset written: {out_path} ({glyphs} glyphs, {size} bytes, {len(codepoints)} codepoints requested)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
