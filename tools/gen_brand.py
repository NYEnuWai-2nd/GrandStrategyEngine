#!/usr/bin/env python3
"""Generate every GrandStrategyEngine brand asset from the logo geometry (Pillow only, deterministic).

The mark is a pointy-top hexagon cut by three border slits into four regions; the capital region is
brand orange with a star. Geometry lives in this file (the 600x600 mark space of the supplied SVGs), so
the SVGs and the rasters always agree. The slits are true transparent cut-outs (an SVG <mask>, and an
alpha cut in the rasters), never a background-coloured stroke.

Outputs (all paths are relative to the repository root):
  crates/gsg-app/assets/brand/   gse_mark_{light,dark,small}.svg, gse_lockup_{light,dark}.svg,
                                 gse_mark_light_192.png, gse_lockup_light_256.png, ogp.png
  crates/gsg-app/assets/         app_icon.png, app_icon.ico
  crates/gsg-app/web/            favicon.png, apple-touch-icon.png, icon-192.png, icon-512.png,
                                 icon-maskable-512.png, and the inlined lockup / mark inside index.html
                                 (between the `brand:...:start/end` markers)

Usage:
    python tools/gen_brand.py                         # regenerate everything
    python tools/gen_brand.py --import-lockup F.svg   # one-off: read the wordmark outlines from the
                                                      # designer's lockup SVG into tools/brand_wordmark.json
                                                      # (the <c2pa:manifest> / metadata blocks are ignored)
"""

from __future__ import annotations

import argparse
import json
import math
import re
import sys
from pathlib import Path
from urllib.parse import quote

from PIL import Image, ImageChops, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
BRAND = ROOT / "crates" / "gsg-app" / "assets" / "brand"
ASSETS = ROOT / "crates" / "gsg-app" / "assets"
WEB = ROOT / "crates" / "gsg-app" / "web"
WORDMARK_JSON = Path(__file__).resolve().parent / "brand_wordmark.json"

# ---------------------------------------------------------------------------
# Geometry (600x600 mark space; hexagon centre (300, 300), circumradius 250)
# ---------------------------------------------------------------------------
HEX = [(300, 50), (516.51, 175), (516.51, 425), (300, 550), (83.49, 425), (83.49, 175)]
CAPITAL = [(221.4, 245.78), (354.22, 221.4), (433.81, 127.25), (516.51, 175), (516.51, 329.51),
           (443.76, 356.63), (291.18, 395.08)]
SLITS = [
    [(46.58, 277.11), (221.4, 245.78), (354.22, 221.4), (458.02, 98.62)],
    [(221.4, 245.78), (291.18, 395.08), (196.02, 533.13)],
    [(291.18, 395.08), (443.76, 356.63), (551.64, 316.41)],
]
STAR = [(389.9, 208.79), (403.15, 249.57), (446.03, 249.57), (411.34, 274.78), (424.59, 315.56),
        (389.9, 290.35), (355.21, 315.56), (368.46, 274.78), (333.77, 249.57), (376.65, 249.57)]
STAR_CENTER = (389.9, 267.82)
SLIT_W = 14.0  # regular slit width; the optically adjusted small mark widens it to ~2x
SLIT_W_SMALL = 28.0  # 24..32 px
SLIT_W_TINY = 34.0  # <= 16 px (one device pixel at 16 px)
STAR_K_SMALL = 1.25  # the star is also enlarged a little in the small mark

ORANGE = "#FF5426"
PAPER = "#FFFFFF"  # brand ground (pure white)
INK_DARK = "#0A0C11"  # the logo's dark ground / icon tile
INK_LIGHT = "#0E1016"  # body of the light-ground mark
STONE = "#FFFFFF"  # body of the dark-ground mark (pure white)
VARIANTS = {
    # ground: body colour, star colour. Light = for light paper (dark body, WHITE star); dark = for dark grounds.
    "light": {"body": INK_LIGHT, "star": "#FFFFFF"},
    "dark": {"body": STONE, "star": STONE},
}

# Lockup layout (1764x989 space of the supplied lockup): the mark is placed at centre (494, 494), k = 1.16.
LOCKUP_K = 1.16
LOCKUP_C = (494.0, 494.0)
LOCKUP_VIEWBOX = (202, 164, 1406, 660)


def rgb(h: str) -> tuple[int, int, int]:
    return tuple(int(h[i : i + 2], 16) for i in (1, 3, 5))  # type: ignore[return-value]


def num(v: float) -> str:
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def pts_attr(pts) -> str:
    return " ".join(f"{num(x)},{num(y)}" for x, y in pts)


# ---------------------------------------------------------------------------
# SVG
# ---------------------------------------------------------------------------
def mark_group(variant: str, uid: str, slit_w: float = SLIT_W, star_k: float = 1.0, transform: str = "") -> str:
    """The mark in 600-space as SVG elements (defs + body). Slits are cut out of the body by a mask."""
    v = VARIANTS[variant]
    d = " ".join("M" + " L".join(f"{num(x)},{num(y)}" for x, y in line) for line in SLITS)
    star = STAR
    if star_k != 1.0:
        cx, cy = STAR_CENTER
        star = [(cx + (x - cx) * star_k, cy + (y - cy) * star_k) for x, y in STAR]
    mask = (
        f'<mask id="{uid}" maskUnits="userSpaceOnUse" x="0" y="0" width="600" height="600">'
        f'<polygon points="{pts_attr(HEX)}" fill="#fff"/>'
        f'<path d="{d}" fill="none" stroke="#000" stroke-width="{num(slit_w)}" stroke-linejoin="miter"/></mask>'
    )
    body = (
        f'<g mask="url(#{uid})"><polygon points="{pts_attr(HEX)}" fill="{v["body"]}"/>'
        f'<polygon points="{pts_attr(CAPITAL)}" fill="{ORANGE}"/></g>'
        f'<polygon points="{pts_attr(star)}" fill="{v["star"]}"/>'
    )
    if transform:
        body = f'<g transform="{transform}">{body}</g>'
    return f"<defs>{mask}</defs>{body}"


def mark_svg(variant: str, slit_w: float = SLIT_W, star_k: float = 1.0) -> str:
    uid = "gse-cut"
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" width="600" height="600" viewBox="0 0 600 600" role="img">'
        "<title>Grand Strategy Engine</title>"
        + mark_group(variant, uid, slit_w, star_k)
        + "</svg>\n"
    )


def load_wordmark() -> dict:
    if not WORDMARK_JSON.exists():
        sys.exit(f"{WORDMARK_JSON} is missing: run  python tools/gen_brand.py --import-lockup <lockup.svg>")
    return json.loads(WORDMARK_JSON.read_text(encoding="utf-8"))


def round_d(d: str) -> str:
    """Round path coordinates to 1 decimal (0.1 px of the 1764 space) and drop redundant zeros."""

    def one(m: re.Match) -> str:
        s = f"{float(m.group()):.1f}".rstrip("0").rstrip(".")
        return "0" if s in ("-0", "") else s

    return re.sub(r"-?\d+\.\d+", one, d)


def lockup_svg(variant: str, uid: str = "gse-cut") -> str:
    wm = load_wordmark()
    x, y, w, h = LOCKUP_VIEWBOX
    tr = f"translate({num(LOCKUP_C[0] - 300 * LOCKUP_K)} {num(LOCKUP_C[1] - 300 * LOCKUP_K)}) scale({LOCKUP_K})"
    text_fill = INK_LIGHT if variant == "light" else STONE
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{x} {y} {w} {h}" role="img">'
        "<title>Grand Strategy Engine</title>"
        + mark_group(variant, uid, transform=tr)
        + f'<path fill="{text_fill}" d="{round_d(wm["grand_strategy"])}"/>'
        + f'<path fill="{ORANGE}" d="{round_d(wm["engine"])}"/></svg>\n'
    )


# ---------------------------------------------------------------------------
# Rasteriser (supersampled coverage masks, real alpha)
# ---------------------------------------------------------------------------
class Xf:
    """Mark space -> output pixels: p' = (p - (300, 300)) * k + (cx, cy)."""

    def __init__(self, k: float, cx: float, cy: float, ss: int):
        self.k, self.cx, self.cy, self.ss = k, cx, cy, ss

    def pt(self, p):
        return ((p[0] - 300) * self.k + self.cx) * self.ss, ((p[1] - 300) * self.k + self.cy) * self.ss


def stroke_polys(pts, width):
    """Polygons covering a mitred polyline (butt caps)."""
    h = width / 2
    out = []
    dirs = []
    for a, b in zip(pts, pts[1:]):
        dx, dy = b[0] - a[0], b[1] - a[1]
        n = math.hypot(dx, dy)
        dirs.append((dx / n, dy / n))
    for (a, b), (ux, uy) in zip(zip(pts, pts[1:]), dirs):
        nx, ny = -uy * h, ux * h
        out.append([(a[0] + nx, a[1] + ny), (b[0] + nx, b[1] + ny), (b[0] - nx, b[1] - ny), (a[0] - nx, a[1] - ny)])
    for i in range(1, len(pts) - 1):
        v = pts[i]
        (u0x, u0y), (u1x, u1y) = dirs[i - 1], dirs[i]
        for s in (1, -1):
            n0 = (-u0y * s, u0x * s)
            n1 = (-u1y * s, u1x * s)
            dot = n0[0] * n1[0] + n0[1] * n1[1]
            m = (v[0] + h * (n0[0] + n1[0]) / (1 + dot), v[1] + h * (n0[1] + n1[1]) / (1 + dot))
            out.append([v, (v[0] + n0[0] * h, v[1] + n0[1] * h), m, (v[0] + n1[0] * h, v[1] + n1[1] * h)])
    return out


def poly_mask(size, polys, xf: Xf, raw=False):
    im = Image.new("L", (size[0] * xf.ss, size[1] * xf.ss), 0)
    d = ImageDraw.Draw(im)
    for poly in polys:
        d.polygon([p if raw else xf.pt(p) for p in poly], fill=255)
    return im


def down(mask: Image.Image, size) -> Image.Image:
    return mask.resize(size, Image.Resampling.BOX)


def layer(color: str, alpha: Image.Image) -> Image.Image:
    im = Image.new("RGBA", alpha.size, rgb(color) + (0,))
    im.putalpha(alpha)
    return im


def render_mark(size, k, cx, cy, variant, slit_w=SLIT_W, star_k=1.0, ss=8, base=None):
    """Mark on a transparent (or `base`) canvas of `size` = (w, h) px. Slits are alpha cut-outs."""
    xf = Xf(k, cx, cy, ss)
    hexm = poly_mask(size, [HEX], xf)
    cap = ImageChops.multiply(hexm, poly_mask(size, [CAPITAL], xf))
    slit_polys = [p for line in SLITS for p in stroke_polys(line, slit_w)]
    cut = poly_mask(size, slit_polys, xf)
    keep = ImageChops.invert(cut)
    body_a = ImageChops.multiply(hexm, keep)
    cap_a = ImageChops.multiply(cap, keep)
    star = STAR
    if star_k != 1.0:
        sx, sy = STAR_CENTER
        star = [(sx + (x - sx) * star_k, sy + (y - sy) * star_k) for x, y in STAR]
    star_a = poly_mask(size, [star], xf)
    out = base.copy() if base is not None else Image.new("RGBA", size, (0, 0, 0, 0))
    v = VARIANTS[variant]
    for color, a in ((v["body"], body_a), (ORANGE, cap_a), (v["star"], star_a)):
        out = Image.alpha_composite(out, layer(color, down(a, size)))
    return out


# --- wordmark outlines (SVG path subset: M C L H V Z, absolute) ---
def flatten(d: str):
    tok = re.findall(r"[MCLHVZ]|-?\d*\.?\d+(?:e-?\d+)?", d)
    i, subs, cur, pos = 0, [], [], (0.0, 0.0)
    cmd = ""
    f = lambda: float(tok.pop(0))  # noqa: E731
    while tok:
        if tok[0] in "MCLHVZ":
            cmd = tok.pop(0)
        if cmd == "M":
            if cur:
                subs.append(cur)
            pos = (f(), f())
            cur = [pos]
            cmd = "L"
        elif cmd == "L":
            pos = (f(), f())
            cur.append(pos)
        elif cmd == "H":
            pos = (f(), pos[1])
            cur.append(pos)
        elif cmd == "V":
            pos = (pos[0], f())
            cur.append(pos)
        elif cmd == "C":
            p1, p2, p3 = (f(), f()), (f(), f()), (f(), f())
            p0 = pos
            for s in range(1, 13):
                t = s / 12
                u = 1 - t
                cur.append(tuple(u**3 * p0[j] + 3 * u * u * t * p1[j] + 3 * u * t * t * p2[j] + t**3 * p3[j] for j in (0, 1)))
            pos = p3
        elif cmd == "Z":
            if cur:
                subs.append(cur)
            cur = []
            pos = pos
            cmd = ""
    if cur:
        subs.append(cur)
    return subs


def wordmark_mask(size, d, to_px, ss):
    """Even-odd fill of a glyph path (counters are holes), in output pixels * ss."""
    acc = Image.new("L", (size[0] * ss, size[1] * ss), 0)
    for sub in flatten(d):
        pts = [to_px(p) for p in sub]
        x0 = max(int(min(p[0] for p in pts)) - 1, 0)
        y0 = max(int(min(p[1] for p in pts)) - 1, 0)
        x1 = min(int(max(p[0] for p in pts)) + 2, acc.width)
        y1 = min(int(max(p[1] for p in pts)) + 2, acc.height)
        if x1 <= x0 or y1 <= y0:
            continue
        tmp = Image.new("L", (x1 - x0, y1 - y0), 0)
        ImageDraw.Draw(tmp).polygon([(x - x0, y - y0) for x, y in pts], fill=255)
        acc.paste(ImageChops.difference(acc.crop((x0, y0, x1, y1)), tmp), (x0, y0))
    return acc


def render_lockup(width_px, variant="light", ss=4, base=None, pad=0):
    """Mark + stacked wordmark. `width_px` is the viewBox width; returns RGBA (transparent unless base)."""
    vx, vy, vw, vh = LOCKUP_VIEWBOX
    scale = width_px / vw
    size = (width_px, round(vh * scale))
    wm = load_wordmark()
    to_hi = lambda p: ((p[0] - vx) * scale * ss, (p[1] - vy) * scale * ss)  # noqa: E731
    # Mark: lockup space -> px is  ((x-300)*LOCKUP_K + 494 - vx) * scale
    k = LOCKUP_K * scale
    cx = (LOCKUP_C[0] - vx) * scale
    cy = (LOCKUP_C[1] - vy) * scale
    out = render_mark(size, k, cx, cy, variant, ss=ss, base=base)
    text = INK_LIGHT if variant == "light" else STONE
    for color, key in ((text, "grand_strategy"), (ORANGE, "engine")):
        out = Image.alpha_composite(out, layer(color, down(wordmark_mask(size, wm[key], to_hi, ss), size)))
    return out


# ---------------------------------------------------------------------------
# Production
# ---------------------------------------------------------------------------
def save_png(img: Image.Image, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    img.save(path, format="PNG", optimize=True)
    print(f"wrote {path.relative_to(ROOT)} ({img.width}x{img.height}, {path.stat().st_size} B)")


def write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")
    print(f"wrote {path.relative_to(ROOT)} ({path.stat().st_size} B)")


def icon(px: int, radius_frac: float = 0.44) -> Image.Image:
    """Opaque tile (#0A0C11) with the dark-ground mark; small sizes use the optically adjusted mark."""
    if px <= 16:
        slit, star = SLIT_W_TINY, STAR_K_SMALL
    elif px <= 32:
        slit, star = SLIT_W_SMALL, STAR_K_SMALL
    else:
        slit, star = SLIT_W, 1.0
    if px <= 32:
        radius_frac = max(radius_frac, 0.47)
    ss = 16 if px <= 64 else 8
    tile = Image.new("RGBA", (px, px), rgb(INK_DARK) + (255,))
    k = radius_frac * px / 250
    return render_mark((px, px), k, px / 2, px / 2, "dark", slit, star, ss=ss, base=tile)


def og_image() -> Image.Image:
    w, h = 1200, 630
    img = Image.new("RGBA", (w, h), rgb(PAPER) + (255,))
    d = ImageDraw.Draw(img)
    d.rectangle([24, 24, w - 25, h - 25], outline=rgb("#111111"), width=2)
    lw = 880
    lock = render_lockup(lw, "light")
    img.alpha_composite(lock, ((w - lock.width) // 2, (h - lock.height) // 2))
    return img.convert("RGB")


MARKERS = {
    "lockup": ("<!-- brand:lockup:start -->", "<!-- brand:lockup:end -->"),
    "mark": ("/* brand:mark:start */", "/* brand:mark:end */"),
}


def inject(html: str, key: str, body: str) -> str:
    a, b = MARKERS[key]
    i, j = html.index(a) + len(a), html.index(b)
    return html[:i] + body + html[j:]


def build_all() -> None:
    # SVGs
    for v in VARIANTS:
        write_text(BRAND / f"gse_mark_{v}.svg", mark_svg(v))
        write_text(BRAND / f"gse_lockup_{v}.svg", lockup_svg(v))
    write_text(BRAND / "gse_mark_small.svg", mark_svg("dark", SLIT_W_SMALL, STAR_K_SMALL))

    # Rasters embedded by gsg-app (transparent, light ground)
    save_png(render_mark((192, 192), 192 / 600, 96, 96, "light", ss=8), BRAND / "gse_mark_light_192.png")
    og = og_image()
    og.save(BRAND / "ogp.png", format="PNG", optimize=True)
    print(f"wrote {(BRAND / 'ogp.png').relative_to(ROOT)} ({og.width}x{og.height}, {(BRAND / 'ogp.png').stat().st_size} B)")

    # App / web icons
    save_png(icon(256), ASSETS / "app_icon.png")
    save_png(icon(32), WEB / "favicon.png")
    save_png(icon(180), WEB / "apple-touch-icon.png")
    save_png(icon(192), WEB / "icon-192.png")
    save_png(icon(512), WEB / "icon-512.png")
    save_png(icon(512, 0.39), WEB / "icon-maskable-512.png")  # all artwork inside the central 80 % circle
    sizes = (16, 24, 32, 48, 64, 256)
    frames = [icon(px) for px in sizes]
    ico = ASSETS / "app_icon.ico"
    frames[-1].save(ico, format="ICO", sizes=[(f.width, f.height) for f in frames], append_images=frames[:-1])
    print(f"wrote {ico.relative_to(ROOT)} (sizes {sizes}, {ico.stat().st_size} B)")

    # index.html: inline lockup for the loading screen and the mark for the share-card canvas
    html_path = WEB / "index.html"
    html = html_path.read_text(encoding="utf-8")
    loading = lockup_svg("light", "gse-load").replace("<svg ", '<svg class="gse-lockup" aria-label="Grand Strategy Engine" ', 1)
    loading = loading.replace(' width="1406" height="660"', "").replace('role="img">', 'role="img" focusable="false">', 1)
    loading = loading.replace("<title>Grand Strategy Engine</title>", "")
    html = inject(html, "lockup", "\n" + loading.strip() + "\n")
    mark_uri = "data:image/svg+xml;utf8," + quote(mark_svg("light").replace('id="gse-cut"', 'id="m"').replace("#gse-cut", "#m").strip(), safe="/:=,;-.'")
    html = inject(html, "mark", f'\nconst GSE_MARK_SVG = "{mark_uri}";\n')
    html_path.write_text(html, encoding="utf-8", newline="\n")
    print(f"updated {html_path.relative_to(ROOT)}")


def import_lockup(src: Path) -> None:
    text = src.read_text(encoding="utf-8")
    text = re.sub(r"<metadata>.*?</metadata>", "", text, flags=re.S)  # drop the c2pa manifest
    paths = re.findall(r'<path fill="(#[0-9A-Fa-f]{6})" d="([^"]+)"', text)
    if len(paths) != 2:
        sys.exit(f"expected 2 wordmark paths, found {len(paths)}")
    orange = [d for c, d in paths if c.upper() == ORANGE]
    ink = [d for c, d in paths if c.upper() != ORANGE]
    if len(orange) != 1 or len(ink) != 1:
        sys.exit("could not tell the ENGINE (orange) path from the GRAND STRATEGY path")
    WORDMARK_JSON.write_text(
        json.dumps({"grand_strategy": ink[0], "engine": orange[0]}, indent=0) + "\n", encoding="utf-8", newline="\n"
    )
    print(f"wrote {WORDMARK_JSON.relative_to(ROOT)}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--import-lockup", type=Path, help="read the wordmark outlines from the designer's lockup SVG")
    args = ap.parse_args()
    if args.import_lockup:
        import_lockup(args.import_lockup)
        return
    build_all()


if __name__ == "__main__":
    main()
