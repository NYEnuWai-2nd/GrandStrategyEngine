#!/usr/bin/env python3
"""Generate unified 64x64 .a8 HUD pictograms for GrandStrategyEngine.

Draws icons at 4x supersampling (256x256) using geometric flat silhouettes
conforming to docs/mockups/pictogram_style.md, downsamples to 64x64 with
LANCZOS, and writes raw 4,096-byte single-channel alpha masks (.a8).

Usage:
    python tools/gen_pictograms.py
    python tools/gen_pictograms.py --preview path/to/unified.png
"""

from __future__ import annotations

import argparse
import math
from pathlib import Path
from typing import Callable

from PIL import Image, ImageDraw

OUT_DIM = 64
SCALE = 4
HI_DIM = OUT_DIM * SCALE  # 256

REPO_ROOT = Path(__file__).resolve().parent.parent
ICONS_DIR = REPO_ROOT / "crates" / "gsg-app" / "assets" / "icons"

ALL_ICONS = [
    "arms",
    "artillery",
    "cavalry",
    "city",
    "coalition",
    "compass",
    "crown",
    "dove",
    "factory",
    "flag",
    "fort",
    "globe",
    "helmet",
    "hourglass",
    "iron",
    "ledger",
    "map_pol",
    "map_reg",
    "map_ter",
    "pause",
    "policy",
    "port",
    "progress",
    "shield",
    "star",
    "star_hollow",
    "supply",
    "swords",
]


def _s(v: float) -> float:
    return v * SCALE


def _pt(x: float, y: float) -> tuple[float, float]:
    return (x * SCALE, y * SCALE)


def _pts(coords: list[tuple[float, float]]) -> list[tuple[float, float]]:
    return [(x * SCALE, y * SCALE) for x, y in coords]


def _circle(draw: ImageDraw.ImageDraw, cx: float, cy: float, r: float, fill: int) -> None:
    draw.ellipse(
        [_s(cx - r), _s(cy - r), _s(cx + r), _s(cy + r)],
        fill=fill,
    )


def _thick_segment(
    draw: ImageDraw.ImageDraw,
    x0: float,
    y0: float,
    x1: float,
    y1: float,
    width: float,
    fill: int,
    extend: float = 0.0,
) -> None:
    """Draw a sharp-cornered rectangle along the segment (x0,y0)-(x1,y1)."""
    dx = x1 - x0
    dy = y1 - y0
    length = math.hypot(dx, dy)
    if length == 0:
        return
    ux, uy = dx / length, dy / length
    nx, ny = -uy * (width / 2.0), ux * (width / 2.0)
    ax0, ay0 = x0 - ux * extend, y0 - uy * extend
    ax1, ay1 = x1 + ux * extend, y1 + uy * extend
    poly = [
        (ax0 + nx, ay0 + ny),
        (ax1 + nx, ay1 + ny),
        (ax1 - nx, ay1 - ny),
        (ax0 - nx, ay0 - ny),
    ]
    draw.polygon(_pts(poly), fill=fill)


def _new_canvas() -> tuple[Image.Image, ImageDraw.ImageDraw]:
    img = Image.new("L", (HI_DIM, HI_DIM), 0)
    return img, ImageDraw.Draw(img)


def draw_artillery() -> Image.Image:
    """Simple geometric field gun: tapered barrel + connected trail + bold wheel."""
    img, draw = _new_canvas()

    # Wheel geometry (shifted slightly right so trail connects cleanly to breech)
    wcx, wcy = 35.0, 42.0
    r_out = 15.0
    r_in = 8.5
    r_hub = 3.8
    gap = 4.0

    # Carriage trail: continuous sturdy beam from breech down-left to ground spade
    _thick_segment(draw, 22.0, 31.0, 8.0, 52.0, width=7.0, fill=255)
    # Ground spade foot (flat horizontal base aligned with wheel bottom y=57)
    draw.polygon(
        _pts([(2.0, 57.0), (16.0, 57.0), (16.0, 51.0), (6.0, 51.0), (2.0, 54.0)]),
        fill=255,
    )

    # Cannon barrel: bold tapered trapezoid pointing upper-right
    bx0, by0 = 12.0, 32.0  # breech center
    bx1, by1 = 56.5, 14.0  # muzzle center
    dx, dy = bx1 - bx0, by1 - by0
    length = math.hypot(dx, dy)
    ux, uy = dx / length, dy / length
    nx, ny = -uy, ux  # normal pointing upper-left

    hw_breech = 7.5
    hw_muzzle = 5.0
    barrel_poly = [
        (bx0 + nx * hw_breech, by0 + ny * hw_breech),
        (bx1 + nx * hw_muzzle, by1 + ny * hw_muzzle),
        (bx1 - nx * hw_muzzle, by1 - ny * hw_muzzle),
        (bx0 - nx * hw_breech, by0 - ny * hw_breech),
    ]
    draw.polygon(_pts(barrel_poly), fill=255)

    # Square muzzle collar at tip
    mc0x, mc0y = bx1 - ux * 1.5, by1 - uy * 1.5
    mc1x, mc1y = bx1 + ux * 4.5, by1 + uy * 4.5
    hw_collar = 6.5
    collar_poly = [
        (mc0x + nx * hw_collar, mc0y + ny * hw_collar),
        (mc1x + nx * hw_collar, mc1y + ny * hw_collar),
        (mc1x - nx * hw_collar, mc1y - ny * hw_collar),
        (mc0x - nx * hw_collar, mc0y - ny * hw_collar),
    ]
    draw.polygon(_pts(collar_poly), fill=255)

    # Wheel negative-space halo cutout so wheel separates crisply from barrel/trail
    _circle(draw, wcx, wcy, r_out + gap, fill=0)
    # Bold wheel rim + hub (no spokes, stays crisp at 16px)
    _circle(draw, wcx, wcy, r_out, fill=255)
    _circle(draw, wcx, wcy, r_in, fill=0)
    _circle(draw, wcx, wcy, r_hub, fill=255)

    return img


def draw_cavalry() -> Image.Image:
    """Minimal geometric horse-head (chess knight) silhouette with clean base."""
    img, draw = _new_canvas()

    # Main polygonal horse-head silhouette facing left (sharp geometric facets).
    # Wide open throat notch under jaw ensures instant readability at 16px.
    horse = [
        (26.0, 2.0),   # ear tip
        (36.0, 8.0),   # crown / top of mane
        (49.0, 16.0),  # upper mane angle
        (57.0, 30.0),  # mid mane
        (57.0, 50.0),  # lower neck back
        (11.0, 50.0),  # lower chest front
        (18.0, 39.0),  # chest slope
        (31.0, 33.0),  # deep throat notch
        (27.0, 26.0),  # jaw inner
        (11.0, 33.0),  # lower muzzle tip
        (4.0, 25.0),   # upper muzzle / nose tip
        (17.0, 11.0),  # forehead
        (21.0, 7.0),   # ear base front
    ]
    draw.polygon(_pts(horse), fill=255)

    # Clean separated pedestal bar at bottom (4.5px gap y=50..54.5, bar y=54.5..61.5)
    draw.rectangle([_s(8.0), _s(54.5), _s(58.0), _s(61.5)], fill=255)

    # Bold geometric mane separation cutout (4.5px gap, leaving a solid 7px outer mane crest)
    mane_cut = [
        (37.0, 15.0),
        (42.5, 18.5),
        (49.5, 31.0),
        (50.0, 50.0),
        (45.0, 50.0),
        (44.5, 32.5),
    ]
    draw.polygon(_pts(mane_cut), fill=0)

    return img


def draw_iron() -> Image.Image:
    """Three stacked geometric trapezoidal ingots (1 top, 2 bottom)."""
    img, draw = _new_canvas()

    def ingot(cx: float, y_top: float, w_top: float, w_bot: float, h: float) -> None:
        poly = [
            (cx - w_top / 2.0, y_top),
            (cx + w_top / 2.0, y_top),
            (cx + w_bot / 2.0, y_top + h),
            (cx - w_bot / 2.0, y_top + h),
        ]
        draw.polygon(_pts(poly), fill=255)

    # 3 identical trapezoids: w_bot=28, w_top=20, h=20
    # Bottom row gap = 4px (x=30..34), vertical gap = 5px (y=30..35)
    ingot(32.0, 10.0, w_top=20.0, w_bot=28.0, h=20.0)
    ingot(16.0, 35.0, w_top=20.0, w_bot=28.0, h=20.0)
    ingot(48.0, 35.0, w_top=20.0, w_bot=28.0, h=20.0)

    return img


def draw_policy() -> Image.Image:
    """Geometric framed document with 4px-grid text lines and circular check-seal."""
    img, draw = _new_canvas()

    # Document outer rectangle aligned to the 4px (16x16 display) grid
    doc_x0, doc_y0, doc_x1, doc_y1 = 4.0, 3.5, 51.0, 60.0
    stroke = 4.8
    draw.rectangle([_s(doc_x0), _s(doc_y0), _s(doc_x1), _s(doc_y1)], fill=255)
    draw.rectangle(
        [_s(doc_x0 + stroke), _s(doc_y0 + stroke), _s(doc_x1 - stroke), _s(doc_y1 - stroke)],
        fill=0,
    )

    # Horizontal text bars centered on 4px grid rows (y=18, 26, 34 -> 16px rows 4, 6, 8)
    draw.rectangle([_s(14.5), _s(15.75), _s(40.5), _s(20.25)], fill=255)
    draw.rectangle([_s(14.5), _s(23.75), _s(40.5), _s(28.25)], fill=255)
    draw.rectangle([_s(14.5), _s(31.75), _s(28.5), _s(36.25)], fill=255)

    # Single bold circular seal at bottom-right with 4.5px negative-space halo
    scx, scy = 46.0, 46.5
    r_seal = 14.0
    _circle(draw, scx, scy, r_seal + 4.5, fill=0)
    _circle(draw, scx, scy, r_seal, fill=255)

    # Bold geometric checkmark knocked out of the seal center
    _thick_segment(draw, scx - 7.0, scy + 0.5, scx - 1.5, scy + 6.0, width=4.8, fill=0, extend=1.4)
    _thick_segment(draw, scx - 1.5, scy + 6.0, scx + 7.5, scy - 4.5, width=4.8, fill=0, extend=1.4)

    return img


def draw_supply() -> Image.Image:
    """Clean geometric isometric crate/box with uniform 5px seams and lid split."""
    img, draw = _new_canvas()

    cx, cy = 32.0, 32.5
    r = 30.0
    dx = r * math.cos(math.radians(30.0))  # ~25.98
    dy = r * math.sin(math.radians(30.0))  # 15.0

    # Regular hexagon vertices (clockwise from top)
    top = (cx, cy - r)
    tr = (cx + dx, cy - dy)
    br = (cx + dx, cy + dy)
    bot = (cx, cy + r)
    bl = (cx - dx, cy + dy)
    tl = (cx - dx, cy - dy)

    draw.polygon(_pts([top, tr, br, bot, bl, tl]), fill=255)

    # Uniform bold 5px seams dividing the 3 isometric faces and top lid
    seam = 5.0
    _thick_segment(draw, cx, cy, bot[0], bot[1], width=seam, fill=0, extend=4.0)
    _thick_segment(draw, cx, cy, tl[0], tl[1], width=seam, fill=0, extend=4.0)
    _thick_segment(draw, cx, cy, tr[0], tr[1], width=seam, fill=0, extend=4.0)

    mid_tl = ((top[0] + tl[0]) / 2.0, (top[1] + tl[1]) / 2.0)
    mid_tr_c = ((cx + tr[0]) / 2.0, (cy + tr[1]) / 2.0)
    _thick_segment(draw, mid_tl[0], mid_tl[1], mid_tr_c[0], mid_tr_c[1], width=seam, fill=0, extend=3.0)

    return img


def draw_star() -> Image.Image:
    """Regular five-point star (capital marker): sharp points, chunky inner ratio for 16 px legibility."""
    img, draw = _new_canvas()
    cx, cy = 32.0, 35.0
    r_out = 31.0
    r_in = r_out * 0.5
    pts = []
    for i in range(10):
        ang = -math.pi / 2.0 + i * math.pi / 5.0
        r = r_out if i % 2 == 0 else r_in
        pts.append((cx + r * math.cos(ang), cy + r * math.sin(ang)))
    draw.polygon(_pts(pts), fill=255)
    return img


def draw_star_hollow() -> Image.Image:
    """Outline of the capital star (temporary-capital marker): the `star` shape with a concentric star knocked out.

    The inner star is the outer one scaled by 0.58 about its centre, so every edge keeps a uniform ~5.7 px stroke
    (style: 4-6 px lines, 4 px minimum gap).
    """
    img, draw = _new_canvas()
    cx, cy = 32.0, 35.0
    r_out = 31.0
    r_in = r_out * 0.5
    inner_scale = 0.58

    def star(scale: float) -> list[tuple[float, float]]:
        pts = []
        for i in range(10):
            ang = -math.pi / 2.0 + i * math.pi / 5.0
            r = (r_out if i % 2 == 0 else r_in) * scale
            pts.append((cx + r * math.cos(ang), cy + r * math.sin(ang)))
        return pts

    draw.polygon(_pts(star(1.0)), fill=255)
    draw.polygon(_pts(star(inner_scale)), fill=0)
    return img


def draw_city() -> Image.Image:
    """Three flat-roofed towers of different heights with 4px window slots (metropolis marker)."""
    img, draw = _new_canvas()
    base = 58.0
    for x0, x1, top in ((4.0, 20.0, 26.0), (24.0, 40.0, 6.0), (44.0, 60.0, 18.0)):
        draw.rectangle([_s(x0), _s(top), _s(x1), _s(base)], fill=255)
    # 8x4 px window slots knocked out of each tower (min feature / gap = 4 px)
    for x0, y0 in ((8.0, 34.0), (28.0, 14.0), (28.0, 26.0), (28.0, 38.0), (48.0, 26.0)):
        draw.rectangle([_s(x0), _s(y0), _s(x0 + 8.0), _s(y0 + 4.0)], fill=0)
    return img


def draw_progress() -> Image.Image:
    """Work in progress: three offset bars (a schedule), distinct from a hamburger menu."""
    img, draw = _new_canvas()
    for x0, x1, y in ((4, 44, 6), (16, 60, 26), (8, 36, 46)):
        draw.rectangle([_s(x0), _s(y), _s(x1) - 1, _s(y + 12) - 1], fill=255)
    return img


def draw_pause() -> Image.Image:
    """Paused: two heavy vertical bars."""
    img, draw = _new_canvas()
    for x in (10, 38):
        draw.rectangle([_s(x), _s(6), _s(x + 16) - 1, _s(58) - 1], fill=255)
    return img


def draw_hourglass() -> Image.Image:
    """Hourglass (truce: a peace that runs out): two caps and two triangles meeting at a narrow neck."""
    img, draw = _new_canvas()
    draw.rectangle([_s(10.0), _s(3.0), _s(54.0), _s(10.0)], fill=255)
    draw.rectangle([_s(10.0), _s(54.0), _s(54.0), _s(61.0)], fill=255)
    draw.polygon(_pts([(14.0, 14.5), (50.0, 14.5), (34.5, 32.0), (50.0, 49.5), (14.0, 49.5), (29.5, 32.0)]), fill=255)
    # Empty part of the upper bulb: the sand has started to fall.
    draw.polygon(_pts([(23.0, 14.5), (41.0, 14.5), (36.5, 20.0), (27.5, 20.0)]), fill=0)
    return img


def draw_coalition() -> Image.Image:
    """Coalition: four triangles closing in on one square from every side."""
    img, draw = _new_canvas()
    draw.rectangle([_s(24.0), _s(24.0), _s(40.0), _s(40.0)], fill=255)
    for turn in range(4):
        tri = [(19.0, 2.0), (45.0, 2.0), (32.0, 18.0)]
        for _ in range(turn):
            tri = [(64.0 - y, x) for x, y in tri]
        draw.polygon(_pts(tri), fill=255)
    return img


def _bezier(p0: tuple[float, float], p1: tuple[float, float], p2: tuple[float, float], p3: tuple[float, float], n: int) -> list[tuple[float, float]]:
    """Sample a cubic Bezier curve at n + 1 points."""
    out = []
    for i in range(n + 1):
        t = i / n
        k = ((1 - t) ** 3, 3 * (1 - t) ** 2 * t, 3 * (1 - t) * t * t, t**3)
        out.append((sum(w * p[0] for w, p in zip(k, (p0, p1, p2, p3))), sum(w * p[1] for w, p in zip(k, (p0, p1, p2, p3)))))
    return out


def draw_dove() -> Image.Image:
    """Dove (peace): a round body, one raised wing with scalloped feathers, and a short tail."""
    img, draw = _new_canvas()
    # Beak tip, then (control, control, end) of each curve, clockwise.
    curves = [
        ((6.0, 27.0), (7.0, 20.0), (14.0, 20.0)),  # head
        ((19.0, 20.0), (22.0, 23.0), (24.0, 27.0)),  # nape
        ((23.0, 14.0), (33.0, 3.0), (52.0, 3.0)),  # wing, leading edge
        ((54.0, 9.0), (52.0, 13.0), (49.0, 15.0)),  # three feathers
        ((51.0, 20.0), (48.0, 24.0), (45.0, 25.0)),
        ((46.0, 28.0), (44.0, 31.0), (43.0, 32.0)),
        ((50.0, 33.0), (56.0, 32.0), (62.0, 30.0)),  # tail
        ((62.0, 38.0), (57.0, 42.0), (51.0, 43.0)),
        ((46.0, 54.0), (36.0, 60.0), (26.0, 58.0)),  # belly
        ((14.0, 56.0), (8.0, 46.0), (8.0, 34.0)),
    ]
    outline = [(2.0, 30.0)]
    for c1, c2, end in curves:
        outline += _bezier(outline[-1], c1, c2, end, 40)
    draw.polygon(_pts(outline), fill=255)
    _circle(draw, 14.0, 28.0, 2.1, fill=0)  # eye
    for x, y in _bezier((26.0, 32.0), (29.0, 39.0), (36.0, 41.0), (43.0, 38.0), 80):
        _circle(draw, x, y, 2.1, fill=0)  # gap between the wing and the body
    return img


def draw_factory() -> Image.Image:
    """Factory: a saw-tooth roofed hall with a tall chimney and two window slots."""
    img, draw = _new_canvas()
    draw.rectangle([_s(4.0), _s(6.0), _s(16.0), _s(40.0)], fill=255)  # chimney
    draw.polygon(
        _pts([(4.0, 34.0), (22.0, 34.0), (41.0, 22.0), (41.0, 34.0), (60.0, 22.0), (60.0, 58.0), (4.0, 58.0)]),
        fill=255,
    )
    for x in (13.0, 37.0):
        draw.rectangle([_s(x), _s(42.0), _s(x + 14.0), _s(50.0)], fill=0)
    return img


def draw_arms() -> Image.Image:
    """Munitions: two upright shells (pointed tip, body and a separated base band)."""
    img, draw = _new_canvas()
    for cx in (18.0, 46.0):
        shell = [(cx, 2.0), (cx + 8.0, 12.0), (cx + 11.0, 22.0), (cx + 11.0, 46.0),
                 (cx - 11.0, 46.0), (cx - 11.0, 22.0), (cx - 8.0, 12.0)]
        draw.polygon(_pts(shell), fill=255)
        draw.rectangle([_s(cx - 11.0), _s(52.0), _s(cx + 11.0), _s(62.0)], fill=255)
    return img


def draw_fort() -> Image.Image:
    """Fort: one wide rampart with three merlons and a gate (unlike the three separate towers of `city`)."""
    img, draw = _new_canvas()
    draw.rectangle([_s(4.0), _s(24.0), _s(60.0), _s(58.0)], fill=255)
    for x0, x1 in ((4.0, 16.0), (26.0, 38.0), (48.0, 60.0)):
        draw.rectangle([_s(x0), _s(8.0), _s(x1), _s(24.0)], fill=255)
    draw.rectangle([_s(24.0), _s(38.0), _s(40.0), _s(58.0)], fill=0)
    return img


def draw_port() -> Image.Image:
    """Port: an anchor (ring, stock, shank and curved arms)."""
    img, draw = _new_canvas()
    # Curved arms: lower half of a thick ring, with a fluke at each end.
    draw.pieslice([_s(7.0), _s(14.0), _s(57.0), _s(62.0)], 0, 180, fill=255)
    draw.pieslice([_s(15.0), _s(22.0), _s(49.0), _s(54.0)], 0, 180, fill=0)
    draw.polygon(_pts([(2.0, 40.0), (11.0, 26.0), (20.0, 40.0)]), fill=255)
    draw.polygon(_pts([(44.0, 40.0), (53.0, 26.0), (62.0, 40.0)]), fill=255)
    draw.rectangle([_s(28.0), _s(16.0), _s(36.0), _s(58.0)], fill=255)  # shank
    draw.rectangle([_s(17.0), _s(23.0), _s(47.0), _s(30.0)], fill=255)  # stock
    _circle(draw, 32.0, 11.0, 9.5, fill=255)
    _circle(draw, 32.0, 11.0, 4.0, fill=0)
    return img


GENERATORS: dict[str, Callable[[], Image.Image]] = {
    "arms": draw_arms,
    "artillery": draw_artillery,
    "factory": draw_factory,
    "fort": draw_fort,
    "port": draw_port,
    "cavalry": draw_cavalry,
    "city": draw_city,
    "coalition": draw_coalition,
    "dove": draw_dove,
    "hourglass": draw_hourglass,
    "pause": draw_pause,
    "progress": draw_progress,
    "iron": draw_iron,
    "policy": draw_policy,
    "star": draw_star,
    "star_hollow": draw_star_hollow,
    "supply": draw_supply,
}


def downsample_to_64(hi_img: Image.Image) -> Image.Image:
    return hi_img.resize((OUT_DIM, OUT_DIM), Image.Resampling.LANCZOS)


def generate_icons(icons_dir: Path, names: list[str] | None = None) -> None:
    targets = names if names else list(GENERATORS.keys())
    for name in targets:
        hi = GENERATORS[name]()
        mask = downsample_to_64(hi)
        raw = mask.tobytes()
        assert len(raw) == OUT_DIM * OUT_DIM, f"{name}: unexpected byte count {len(raw)}"
        out_path = icons_dir / f"{name}.a8"
        out_path.write_bytes(raw)
        vals = list(raw)
        fill_pct = sum(1 for v in vals if v >= 128) / len(vals) * 100.0
        bw = mask.point(lambda p: 255 if p >= 128 else 0)
        bbox = bw.getbbox()
        print(f"wrote {out_path.name:14s} bytes={len(raw)} bbox={bbox} fill={fill_pct:5.1f}%")


def render_preview(icons_dir: Path, preview_path: Path) -> None:
    """Render all icons at 64px and 16px (plus 3x zoomed 16px) dark-on-white."""
    cell_w = 80
    pad_x = 16
    w = pad_x * 2 + cell_w * len(ALL_ICONS)
    h = 228

    sheet = Image.new("RGB", (w, h), (255, 255, 255))
    draw = ImageDraw.Draw(sheet)

    fg64 = Image.new("RGB", (64, 64), (17, 17, 17))
    fg16 = Image.new("RGB", (16, 16), (17, 17, 17))
    fg48 = Image.new("RGB", (48, 48), (17, 17, 17))

    # Row labels
    draw.text((4, 42), "64", fill=(130, 130, 130))
    draw.text((4, 106), "16", fill=(130, 130, 130))
    draw.text((2, 154), "16x3", fill=(130, 130, 130))

    for idx, name in enumerate(ALL_ICONS):
        raw = (icons_dir / f"{name}.a8").read_bytes()
        assert len(raw) == OUT_DIM * OUT_DIM
        mask = Image.frombytes("L", (OUT_DIM, OUT_DIM), raw)
        cx = pad_x + idx * cell_w + cell_w // 2

        # 64px row
        sheet.paste(fg64, (cx - 32, 16), mask)

        # 16px row (bilinear simulates GPU TextureOptions::LINEAR downsampling)
        m16 = mask.resize((16, 16), Image.Resampling.BILINEAR)
        sheet.paste(fg16, (cx - 8, 102), m16)

        # 3x nearest magnification of the 16px raster for inspection
        m16_zoom = m16.resize((48, 48), Image.Resampling.NEAREST)
        sheet.paste(fg48, (cx - 24, 136), m16_zoom)

        # Label (mark redrawn icons with *)
        label = f"*{name}" if name in GENERATORS else name
        draw.text((cx - 30, 198), label[:11], fill=(20, 20, 20) if name in GENERATORS else (100, 100, 100))

    preview_path.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(preview_path)
    print(f"wrote preview {preview_path}")


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate geometric .a8 HUD pictograms.")
    parser.add_argument(
        "--icons-dir",
        type=Path,
        default=ICONS_DIR,
        help="Directory containing .a8 icon masks.",
    )
    parser.add_argument(
        "--preview",
        type=Path,
        default=None,
        help="Optional output path for the 64px / 16px comparison PNG sheet.",
    )
    parser.add_argument(
        "--only",
        nargs="+",
        choices=sorted(GENERATORS.keys()),
        help="Generate only the specified icon(s).",
    )
    args = parser.parse_args()

    generate_icons(args.icons_dir, args.only)
    if args.preview is not None:
        render_preview(args.icons_dir, args.preview)


if __name__ == "__main__":
    main()
