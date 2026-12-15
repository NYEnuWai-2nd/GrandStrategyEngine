#!/usr/bin/env python3
"""Generate GrandStrategyEngine app icon candidates and a comparison sheet.

Draws three original grand-strategy heraldic/cartographic app icon candidates
at 4x supersampling (2048x2048) using Python stdlib + Pillow only, then
downsamples to 512x512 with LANCZOS.

Usage:
    python tools/gen_app_icon.py --out-dir path/to/output   # candidates A/B/C + sheet
    python tools/gen_app_icon.py --production               # adopted "Polaris" -> repo assets
"""

from __future__ import annotations

import argparse
import math
from pathlib import Path
from typing import Callable

from PIL import Image, ImageDraw, ImageFont

OUT_DIM = 512
SCALE = 4
HI_DIM = OUT_DIM * SCALE  # 2048
HALF = OUT_DIM / 2.0  # 256.0
SAFE_RADIUS = OUT_DIM * 0.40  # 204.8 (central 80% maskable safe zone)

# ---------------------------------------------------------------------------
# Palettes (restrained, weighty grand-strategy tones; one dict per candidate)
# ---------------------------------------------------------------------------
PALETTE_A: dict[str, tuple[int, int, int]] = {
    "bg_center": (23, 36, 56),        # Deep obsidian navy (center)
    "bg_edge": (10, 16, 26),          # Deep obsidian navy (corner vignette)
    "bg_engraving": (34, 52, 76),     # Subtle cartographic graticule
    "ink": (7, 10, 16),               # Outer & recess ink
    "frame_hi": (218, 182, 106),      # Burnished brass bevel highlight
    "frame_lo": (120, 90, 40),        # Burnished brass bevel shadow
    "ring_hi": (148, 162, 180),       # Forged steel compass ring light
    "ring_mid": (108, 120, 138),      # Forged steel compass ring mid
    "ring_lo": (72, 82, 98),          # Forged steel compass ring shadow
    "gold_hi": (244, 214, 134),       # Star lit facet
    "gold_lo": (166, 124, 50),        # Star shadow facet
    "minor_hi": (146, 124, 82),       # Minor diagonal points light
    "minor_lo": (92, 74, 42),         # Minor diagonal points shadow
    "north_hi": (222, 66, 54),        # North needle crimson lit facet
    "north_lo": (146, 30, 26),        # North needle crimson shadow facet
    "hub_ring": (246, 220, 148),      # Central pivot bezel
    "hub_core": (11, 18, 30),         # Central pivot void
}

PALETTE_B: dict[str, tuple[int, int, int]] = {
    "bg_center": (32, 36, 44),        # Forged iron charcoal (center)
    "bg_edge": (14, 16, 21),          # Forged iron charcoal (edge)
    "bg_engraving": (44, 50, 60),     # Subtle geometric grid
    "ink": (8, 9, 13),                # Outer & separator ink
    "frame_hi": (190, 200, 214),      # Brushed pewter bevel highlight
    "frame_lo": (86, 95, 110),        # Brushed pewter bevel shadow
    "rim_hi": (236, 242, 250),        # Shield rim bright facet (left/top)
    "rim_mid": (176, 186, 202),       # Shield rim inner lit bevel
    "rim_lo": (102, 112, 128),        # Shield rim shaded facet (right)
    "rim_deep": (72, 80, 94),         # Shield rim deep outer shadow
    "blue_hi": (50, 112, 182),        # Quarter cobalt (upper)
    "blue_lo": (34, 84, 144),         # Quarter cobalt (lower)
    "red_hi": (196, 54, 50),          # Quarter crimson (upper)
    "red_lo": (150, 34, 34),          # Quarter crimson (lower)
    "grid_blue": (64, 130, 198),      # Subtle map graticule on blue
    "grid_red": (212, 72, 68),        # Subtle map graticule on red
    "cross_hi": (242, 208, 120),      # Quartering brass cross light
    "cross_lo": (168, 128, 50),       # Quartering brass cross shadow
    "core_dark": (18, 22, 30),        # Center bastion jewel dark
}

PALETTE_C: dict[str, tuple[int, int, int]] = {
    "bg_center": (48, 20, 28),        # Deep imperial burgundy (center)
    "bg_edge": (19, 8, 12),           # Deep burgundy-obsidian (edge)
    "bg_engraving": (66, 30, 41),     # Subtle seal engraving
    "ink": (10, 4, 6),                # Outer & separator ink
    "frame_hi": (214, 174, 96),       # Antique gold bevel highlight
    "frame_lo": (118, 86, 36),        # Antique gold bevel shadow
    "gold_hi": (248, 220, 140),       # Crown & armillary lit facet
    "gold_lo": (152, 112, 44),        # Crown & armillary shadow facet
    "globe_hi": (48, 128, 142),       # Slate-teal ocean lit (clear at 16px)
    "globe_lo": (28, 86, 98),         # Slate-teal ocean shadow
    "meridian_sub": (112, 152, 138),  # Subtle engraved meridian arcs (512/64px)
}


# ---------------------------------------------------------------------------
# Coordinate & drawing primitives (logical 512x512 -> 2048x2048 supersampled)
# ---------------------------------------------------------------------------
def _s(v: float) -> float:
    return v * SCALE


def _pts(coords: list[tuple[float, float]]) -> list[tuple[float, float]]:
    return [(x * SCALE, y * SCALE) for x, y in coords]


def _lerp_rgb(
    c0: tuple[int, int, int], c1: tuple[int, int, int], t: float
) -> tuple[int, int, int]:
    t = max(0.0, min(1.0, t))
    return (
        int(round(c0[0] + (c1[0] - c0[0]) * t)),
        int(round(c0[1] + (c1[1] - c0[1]) * t)),
        int(round(c0[2] + (c1[2] - c0[2]) * t)),
    )


def _radial_field(
    center_rgb: tuple[int, int, int], edge_rgb: tuple[int, int, int]
) -> Image.Image:
    """Create a dark radial-vignette background field at HI_DIM."""
    small = 256
    bg = Image.new("RGB", (small, small))
    px = bg.load()
    assert px is not None
    cx = (small - 1) / 2.0
    cy = (small - 1) / 2.0
    max_r = math.hypot(cx, cy)
    for y in range(small):
        dy = y - cy
        for x in range(small):
            dx = x - cx
            t = (math.hypot(dx, dy) / max_r) ** 1.35
            px[x, y] = _lerp_rgb(center_rgb, edge_rgb, t)
    return bg.resize((HI_DIM, HI_DIM), Image.Resampling.BILINEAR)


def _draw_bevel_frame(
    draw: ImageDraw.ImageDraw,
    ink: tuple[int, int, int],
    hi: tuple[int, int, int],
    lo: tuple[int, int, int],
    outer_ink: float = 5.0,
    bevel_w: float = 15.0,
    inner_ink: float = 5.0,
    inner_rule_color: tuple[int, int, int] | None = None,
) -> None:
    """Draw a sharp 45-degree mitered metallic square frame around the tile."""
    d = float(OUT_DIM)
    draw.rectangle([_s(0), _s(0), _s(d), _s(outer_ink)], fill=ink)
    draw.rectangle([_s(0), _s(d - outer_ink), _s(d), _s(d)], fill=ink)
    draw.rectangle([_s(0), _s(0), _s(outer_ink), _s(d)], fill=ink)
    draw.rectangle([_s(d - outer_ink), _s(0), _s(d), _s(d)], fill=ink)

    a = outer_ink
    b = outer_ink + bevel_w
    mid_hi = _lerp_rgb(hi, lo, 0.22)
    mid_lo = _lerp_rgb(hi, lo, 0.78)

    # Top / Left / Right / Bottom mitered trapezoids
    draw.polygon(_pts([(a, a), (d - a, a), (d - b, b), (b, b)]), fill=hi)
    draw.polygon(_pts([(a, a), (b, b), (b, d - b), (a, d - a)]), fill=mid_hi)
    draw.polygon(_pts([(d - a, a), (d - a, d - a), (d - b, d - b), (d - b, b)]), fill=mid_lo)
    draw.polygon(_pts([(a, d - a), (b, d - b), (d - b, d - b), (d - a, d - a)]), fill=lo)

    # Inner dark recess groove
    c = b + inner_ink
    draw.rectangle([_s(b), _s(b), _s(d - b), _s(c)], fill=ink)
    draw.rectangle([_s(b), _s(d - c), _s(d - b), _s(d - b)], fill=ink)
    draw.rectangle([_s(b), _s(b), _s(c), _s(d - b)], fill=ink)
    draw.rectangle([_s(d - c), _s(b), _s(d - b), _s(d - b)], fill=ink)

    # Subtle engraved inner frame line tucked close to frame (outside 80% safe circle)
    if inner_rule_color is not None:
        r0 = c + 5.0
        r1 = r0 + 3.0
        draw.rectangle([_s(r0), _s(r0), _s(d - r0), _s(r1)], fill=inner_rule_color)
        draw.rectangle([_s(r0), _s(d - r1), _s(d - r0), _s(d - r0)], fill=inner_rule_color)
        draw.rectangle([_s(r0), _s(r0), _s(r1), _s(d - r0)], fill=inner_rule_color)
        draw.rectangle([_s(d - r1), _s(r0), _s(d - r0), _s(d - r0)], fill=inner_rule_color)
        sq = 13.0
        for cx0, cy0 in [
            (r0, r0),
            (d - r0 - sq, r0),
            (r0, d - r0 - sq),
            (d - r0 - sq, d - r0 - sq),
        ]:
            draw.rectangle([_s(cx0), _s(cy0), _s(cx0 + sq), _s(cy0 + sq)], fill=inner_rule_color)
            draw.rectangle(
                [_s(cx0 + 3.0), _s(cy0 + 3.0), _s(cx0 + sq - 3.0), _s(cy0 + sq - 3.0)],
                fill=ink,
            )


def _circle(
    draw: ImageDraw.ImageDraw, cx: float, cy: float, r: float, fill: tuple[int, int, int]
) -> None:
    draw.ellipse([_s(cx - r), _s(cy - r), _s(cx + r), _s(cy + r)], fill=fill)


def _thick_segment(
    draw: ImageDraw.ImageDraw,
    x0: float,
    y0: float,
    x1: float,
    y1: float,
    width: float,
    fill: tuple[int, int, int],
    extend: float = 0.0,
) -> None:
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


def _polar(cx: float, cy: float, r: float, deg: float) -> tuple[float, float]:
    rad = math.radians(deg)
    return (cx + r * math.cos(rad), cy + r * math.sin(rad))


def _paste_annulus(
    dst: Image.Image,
    cx: float,
    cy: float,
    r_out: float,
    r_in: float,
    layer: Image.Image,
) -> None:
    mask = Image.new("L", (HI_DIM, HI_DIM), 0)
    md = ImageDraw.Draw(mask)
    md.ellipse([_s(cx - r_out), _s(cy - r_out), _s(cx + r_out), _s(cy + r_out)], fill=255)
    md.ellipse([_s(cx - r_in), _s(cy - r_in), _s(cx + r_in), _s(cy + r_in)], fill=0)
    dst.paste(layer, (0, 0), mask)


# ---------------------------------------------------------------------------
# Candidate A: "Polaris" — Faceted Compass Star & Forged Ring on Obsidian Navy
# ---------------------------------------------------------------------------
def render_candidate_a(frame: bool = True, simple: bool = False) -> Image.Image:
    """Render Polaris.

    frame=False drops the brass frame (full-bleed navy; used for the maskable icon).
    simple=True is the hand-tuned small-size variant (16/24/32 px): no graticule or
    bronze minor points, a fatter star waist and a heavier frame so it survives downscaling.
    """
    p = PALETTE_A
    img = _radial_field(p["bg_center"], p["bg_edge"])
    draw = ImageDraw.Draw(img)
    cx, cy = HALF, HALF

    # Subtle background cartographic hairlines (512px depth, blends cleanly at 16px)
    if not simple:
        margin = 40 if frame else 0  # frameless (maskable): run to the bleed edge
        _thick_segment(draw, margin, cy, OUT_DIM - margin, cy, 2.5, p["bg_engraving"])
        _thick_segment(draw, cx, margin, cx, OUT_DIM - margin, 2.5, p["bg_engraving"])
        for ang in (45.0, 135.0):
            a0 = _polar(cx, cy, 192.0, ang)
            a1 = _polar(cx, cy, 192.0, ang + 180.0)
            _thick_segment(draw, a0[0], a0[1], a1[0], a1[1], 2.5, p["bg_engraving"])

    # Forged steel compass ring with crisp outer/inner bevel chamfer
    r_ring_out = 138.0
    r_ring_mid = 123.0
    r_ring_in = 108.0

    # Outer dark ink rim
    _paste_annulus(img, cx, cy, r_ring_out + 8.0, r_ring_in - 7.0, Image.new("RGB", (HI_DIM, HI_DIM), p["ink"]))

    # Outer half of ring (top-left lit, bottom-right deep shadow)
    ring_outer_layer = Image.new("RGB", (HI_DIM, HI_DIM), p["ring_lo"])
    ImageDraw.Draw(ring_outer_layer).polygon(_pts([(0, 0), (OUT_DIM, 0), (0, OUT_DIM)]), fill=p["ring_hi"])
    _paste_annulus(img, cx, cy, r_ring_out, r_ring_mid, ring_outer_layer)

    # Inner half of ring (reversed bevel chamfer for forged metallic ridge feel)
    ring_inner_layer = Image.new("RGB", (HI_DIM, HI_DIM), p["ring_mid"])
    ImageDraw.Draw(ring_inner_layer).polygon(_pts([(0, 0), (OUT_DIM, 0), (0, OUT_DIM)]), fill=p["ring_lo"])
    _paste_annulus(img, cx, cy, r_ring_mid, r_ring_in, ring_inner_layer)

    # Minor diagonal points (NE, SE, SW, NW) — muted bronze facets protruding past ring
    r_minor_tip = 158.0
    r_minor_waist = 72.0
    for deg in () if simple else (-45.0, 45.0, 135.0, -135.0):
        tip = _polar(cx, cy, r_minor_tip, deg)
        left = _polar(cx, cy, r_minor_waist, deg - 22.0)
        right = _polar(cx, cy, r_minor_waist, deg + 22.0)
        tip_o = _polar(cx, cy, r_minor_tip + 10.0, deg)
        left_o = _polar(cx, cy, r_minor_waist + 4.0, deg - 27.0)
        right_o = _polar(cx, cy, r_minor_waist + 4.0, deg + 27.0)
        draw.polygon(_pts([(cx, cy), left_o, tip_o, right_o]), fill=p["ink"])
        draw.polygon(_pts([(cx, cy), left, tip]), fill=p["minor_hi"])
        draw.polygon(_pts([(cx, cy), tip, right]), fill=p["minor_lo"])

    # Main 4-point Cardinal Compass Star (r_tip = 184 <= 204.8 for balanced Android breathing room)
    r_tip_ns = 184.0
    r_tip_ew = 182.0
    r_waist = 84.0 if simple else 62.0

    # Wide dark ink separation halo so 4-point star stays razor-sharp against ring at 16px
    halo_r_ns = r_tip_ns + 12.0
    halo_r_ew = r_tip_ew + 12.0
    halo_waist = r_waist + (20.0 if simple else 16.0)
    halo_pts = [
        (cx, cy - halo_r_ns),
        _polar(cx, cy, halo_waist, -45.0),
        (cx + halo_r_ew, cy),
        _polar(cx, cy, halo_waist, 45.0),
        (cx, cy + halo_r_ns),
        _polar(cx, cy, halo_waist, 135.0),
        (cx - halo_r_ew, cy),
        _polar(cx, cy, halo_waist, -135.0),
    ]
    draw.polygon(_pts(halo_pts), fill=p["ink"])

    n_tip = (cx, cy - r_tip_ns)
    e_tip = (cx + r_tip_ew, cy)
    s_tip = (cx, cy + r_tip_ns)
    w_tip = (cx - r_tip_ew, cy)
    ne_w = _polar(cx, cy, r_waist, -45.0)
    se_w = _polar(cx, cy, r_waist, 45.0)
    sw_w = _polar(cx, cy, r_waist, 135.0)
    nw_w = _polar(cx, cy, r_waist, -135.0)

    # North needle: bold crimson enamel facets (heritage link to existing app_icon.png)
    draw.polygon(_pts([(cx, cy), nw_w, n_tip]), fill=p["north_hi"])
    draw.polygon(_pts([(cx, cy), n_tip, ne_w]), fill=p["north_lo"])

    # East / South / West needles: faceted burnished gold
    draw.polygon(_pts([(cx, cy), ne_w, e_tip]), fill=p["gold_hi"])
    draw.polygon(_pts([(cx, cy), e_tip, se_w]), fill=p["gold_lo"])

    draw.polygon(_pts([(cx, cy), sw_w, s_tip]), fill=p["gold_hi"])
    draw.polygon(_pts([(cx, cy), s_tip, se_w]), fill=p["gold_lo"])

    draw.polygon(_pts([(cx, cy), nw_w, w_tip]), fill=p["gold_hi"])
    draw.polygon(_pts([(cx, cy), w_tip, sw_w]), fill=p["gold_lo"])

    # Central pivot jewel / bezel
    _circle(draw, cx, cy, 34.0, p["ink"])
    _circle(draw, cx, cy, 26.0, p["hub_ring"])
    hub_shade_mask = Image.new("L", (HI_DIM, HI_DIM), 0)
    ImageDraw.Draw(hub_shade_mask).pieslice(
        [_s(cx - 26.0), _s(cy - 26.0), _s(cx + 26.0), _s(cy + 26.0)],
        start=-45,
        end=135,
        fill=255,
    )
    img.paste(Image.new("RGB", (HI_DIM, HI_DIM), p["gold_lo"]), (0, 0), hub_shade_mask)
    _circle(draw, cx, cy, 14.0, p["hub_core"])

    # Square mitered metallic frame
    if simple:
        _draw_bevel_frame(
            draw, ink=p["ink"], hi=p["frame_hi"], lo=p["frame_lo"],
            outer_ink=6.0, bevel_w=34.0, inner_ink=8.0, inner_rule_color=None,
        )
    elif frame:
        _draw_bevel_frame(
            draw,
            ink=p["ink"],
            hi=p["frame_hi"],
            lo=p["frame_lo"],
            inner_rule_color=p["bg_engraving"],
        )
    return img.resize((OUT_DIM, OUT_DIM), Image.Resampling.LANCZOS)


# ---------------------------------------------------------------------------
# Candidate B: "Aegis" — Quartered Escutcheon Shield on Forged Charcoal
# ---------------------------------------------------------------------------
def _shield_polygon(
    cx: float,
    y_top: float,
    half_w: float,
    y_shoulder: float,
    y_bottom: float,
    steps: int = 36,
) -> list[tuple[float, float]]:
    """Mathematically clean heater shield contour (symmetric, sharp top corners)."""
    pts: list[tuple[float, float]] = [
        (cx - half_w, y_top),
        (cx + half_w, y_top),
        (cx + half_w, y_shoulder),
    ]
    ctrl_x = cx + half_w * 0.96
    ctrl_y = y_shoulder + (y_bottom - y_shoulder) * 0.62
    for i in range(1, steps + 1):
        t = i / steps
        mt = 1.0 - t
        x = mt * mt * (cx + half_w) + 2.0 * mt * t * ctrl_x + t * t * cx
        y = mt * mt * y_shoulder + 2.0 * mt * t * ctrl_y + t * t * y_bottom
        pts.append((x, y))
    ctrl_xl = cx - half_w * 0.96
    for i in range(1, steps + 1):
        t = i / steps
        mt = 1.0 - t
        x = mt * mt * cx + 2.0 * mt * t * ctrl_xl + t * t * (cx - half_w)
        y = mt * mt * y_bottom + 2.0 * mt * t * ctrl_y + t * t * y_shoulder
        pts.append((x, y))
    return pts


def render_candidate_b() -> Image.Image:
    p = PALETTE_B
    img = _radial_field(p["bg_center"], p["bg_edge"])
    draw = ImageDraw.Draw(img)
    cx, cy = HALF, HALF

    # Subtle background architectural grid (512px texture, blends cleanly at 16px)
    for offset in (-120.0, 0.0, 120.0):
        _thick_segment(draw, 40, cy + offset, OUT_DIM - 40, cy + offset, 2.0, p["bg_engraving"])
        _thick_segment(draw, cx + offset, 40, cx + offset, OUT_DIM - 40, 2.0, p["bg_engraving"])

    # Shield verified inside central 80% safe circle (r <= 198 < 204.8):
    # Top corners: hypot(126, 256-104) = hypot(126, 152) = 197.4 <= 204.8
    # Bottom tip: 440 - 256 = 184 <= 204.8
    y_top = 104.0
    half_w = 126.0
    y_shoulder = 252.0
    y_bottom = 440.0

    # Outer dark ink halo
    outer_ink_poly = _shield_polygon(cx, y_top - 10.0, half_w + 10.0, y_shoulder + 3.0, y_bottom + 12.0)
    draw.polygon(_pts(outer_ink_poly), fill=p["ink"])

    # Architectural 2-tier chamfered steel shield rim (symmetric vertical ridge + top bevel)
    outer_rim_poly = _shield_polygon(cx, y_top, half_w, y_shoulder, y_bottom)
    rim_outer_mask = Image.new("L", (HI_DIM, HI_DIM), 0)
    ImageDraw.Draw(rim_outer_mask).polygon(_pts(outer_rim_poly), fill=255)

    rim_outer_layer = Image.new("RGB", (HI_DIM, HI_DIM), p["rim_lo"])
    rol_draw = ImageDraw.Draw(rim_outer_layer)
    # Left half bright forged steel, right half shaded forged steel, top bar brightest
    rol_draw.rectangle([_s(0), _s(0), _s(cx), _s(OUT_DIM)], fill=p["rim_hi"])
    rol_draw.rectangle([_s(cx), _s(0), _s(OUT_DIM), _s(OUT_DIM)], fill=p["rim_lo"])
    # Crisp 45-degree mitered top bar highlight across the crown of the shield
    rol_draw.polygon(
        _pts([
            (cx - half_w, y_top),
            (cx + half_w, y_top),
            (cx + half_w - 22.0, y_top + 22.0),
            (cx - half_w + 22.0, y_top + 22.0),
        ]),
        fill=p["rim_hi"],
    )
    img.paste(rim_outer_layer, (0, 0), rim_outer_mask)

    # Inner bevel step (subtle metallic ridge midway through rim thickness)
    mid_t = 11.0
    rim_mid_poly = _shield_polygon(
        cx, y_top + mid_t, half_w - mid_t, y_shoulder - 2.0, y_bottom - mid_t * 1.32
    )
    rim_mid_mask = Image.new("L", (HI_DIM, HI_DIM), 0)
    ImageDraw.Draw(rim_mid_mask).polygon(_pts(rim_mid_poly), fill=255)
    rim_mid_layer = Image.new("RGB", (HI_DIM, HI_DIM), p["rim_deep"])
    rml_draw = ImageDraw.Draw(rim_mid_layer)
    rml_draw.rectangle([_s(0), _s(0), _s(cx), _s(OUT_DIM)], fill=p["rim_mid"])
    rml_draw.rectangle([_s(cx), _s(0), _s(OUT_DIM), _s(OUT_DIM)], fill=p["rim_deep"])
    img.paste(rim_mid_layer, (0, 0), rim_mid_mask)

    # Inner ink step between steel rim and quartered field
    rim_t = 22.0
    step_poly = _shield_polygon(
        cx, y_top + rim_t, half_w - rim_t, y_shoulder - 4.0, y_bottom - rim_t * 1.35
    )
    draw.polygon(_pts(step_poly), fill=p["ink"])

    # Quartered shield interior field
    inset = rim_t + 5.0
    field_poly = _shield_polygon(
        cx, y_top + inset, half_w - inset, y_shoulder - 6.0, y_bottom - inset * 1.35
    )
    field_mask = Image.new("L", (HI_DIM, HI_DIM), 0)
    ImageDraw.Draw(field_mask).polygon(_pts(field_poly), fill=255)

    cross_cy = 244.0
    field_layer = Image.new("RGB", (HI_DIM, HI_DIM), p["blue_lo"])
    fl_draw = ImageDraw.Draw(field_layer)
    fl_draw.rectangle([_s(0), _s(0), _s(cx), _s(cross_cy)], fill=p["blue_hi"])
    fl_draw.rectangle([_s(cx), _s(0), _s(OUT_DIM), _s(cross_cy)], fill=p["red_hi"])
    fl_draw.rectangle([_s(0), _s(cross_cy), _s(cx), _s(OUT_DIM)], fill=p["red_lo"])
    fl_draw.rectangle([_s(cx), _s(cross_cy), _s(OUT_DIM), _s(OUT_DIM)], fill=p["blue_lo"])

    # Subtle cartographic graticule etched into the quarters (512px richness)
    for gx in (cx - 58.0, cx + 58.0):
        c_top = p["grid_blue"] if gx < cx else p["grid_red"]
        c_bot = p["grid_red"] if gx < cx else p["grid_blue"]
        _thick_segment(fl_draw, gx, y_top, gx, cross_cy, 2.5, c_top)
        _thick_segment(fl_draw, gx, cross_cy, gx, y_bottom, 2.5, c_bot)
    for gy in (cross_cy - 56.0, cross_cy + 56.0):
        c_l = p["grid_blue"] if gy < cross_cy else p["grid_red"]
        c_r = p["grid_red"] if gy < cross_cy else p["grid_blue"]
        _thick_segment(fl_draw, 0, gy, cx, gy, 2.5, c_l)
        _thick_segment(fl_draw, cx, gy, OUT_DIM, gy, 2.5, c_r)

    # Bold quartering brass cross (leaner ink pad so quarters stay vibrant at 16px)
    bar_half = 16.0
    ink_pad = 3.5
    fl_draw.rectangle(
        [_s(cx - bar_half - ink_pad), _s(0), _s(cx + bar_half + ink_pad), _s(OUT_DIM)],
        fill=p["ink"],
    )
    fl_draw.rectangle(
        [_s(0), _s(cross_cy - bar_half - ink_pad), _s(OUT_DIM), _s(cross_cy + bar_half + ink_pad)],
        fill=p["ink"],
    )
    fl_draw.rectangle([_s(cx - bar_half), _s(0), _s(cx), _s(OUT_DIM)], fill=p["cross_hi"])
    fl_draw.rectangle([_s(cx), _s(0), _s(cx + bar_half), _s(OUT_DIM)], fill=p["cross_lo"])
    fl_draw.rectangle([_s(0), _s(cross_cy - bar_half), _s(OUT_DIM), _s(cross_cy)], fill=p["cross_hi"])
    fl_draw.rectangle([_s(0), _s(cross_cy), _s(OUT_DIM), _s(cross_cy + bar_half)], fill=p["cross_lo"])

    img.paste(field_layer, (0, 0), field_mask)

    # Central geometric bastion diamond (clean brass keystone)
    dr_ink = 44.0
    dr_gold = 36.0
    dr_core = 14.0
    draw.polygon(
        _pts([
            (cx, cross_cy - dr_ink),
            (cx + dr_ink, cross_cy),
            (cx, cross_cy + dr_ink),
            (cx - dr_ink, cross_cy),
        ]),
        fill=p["ink"],
    )
    top_d = (cx, cross_cy - dr_gold)
    right_d = (cx + dr_gold, cross_cy)
    bot_d = (cx, cross_cy + dr_gold)
    left_d = (cx - dr_gold, cross_cy)
    mid_gold = _lerp_rgb(p["cross_hi"], p["cross_lo"], 0.45)
    draw.polygon(_pts([(cx, cross_cy), left_d, top_d]), fill=p["cross_hi"])
    draw.polygon(_pts([(cx, cross_cy), top_d, right_d]), fill=mid_gold)
    draw.polygon(_pts([(cx, cross_cy), left_d, bot_d]), fill=mid_gold)
    draw.polygon(_pts([(cx, cross_cy), right_d, bot_d]), fill=p["cross_lo"])

    draw.polygon(
        _pts([
            (cx, cross_cy - dr_core),
            (cx + dr_core, cross_cy),
            (cx, cross_cy + dr_core),
            (cx - dr_core, cross_cy),
        ]),
        fill=p["core_dark"],
    )

    # Square mitered pewter frame
    _draw_bevel_frame(
        draw,
        ink=p["ink"],
        hi=p["frame_hi"],
        lo=p["frame_lo"],
        inner_rule_color=p["bg_engraving"],
    )
    return img.resize((OUT_DIM, OUT_DIM), Image.Resampling.LANCZOS)


# ---------------------------------------------------------------------------
# Candidate C: "Sovereign" — Geometric Crown over Armillary Globe on Burgundy
# ---------------------------------------------------------------------------
def render_candidate_c() -> Image.Image:
    p = PALETTE_C
    img = _radial_field(p["bg_center"], p["bg_edge"])
    draw = ImageDraw.Draw(img)
    cx, cy = HALF, HALF

    # Subtle background corner diagonals (512px depth, blends cleanly at 16px)
    for ang in (45.0, 135.0):
        a0 = _polar(cx, cy, 240.0, ang)
        a1 = _polar(cx, cy, 240.0, ang + 180.0)
        _thick_segment(draw, a0[0], a0[1], a1[0], a1[1], 2.5, p["bg_engraving"])

    # --- Globe (lower/central mass) ---
    # Center (256, 314), outer r = 128 -> bottom y=442 (dy=186 <= 204.8)
    gcx, gcy = cx, 314.0
    r_globe = 128.0
    ring_w = 20.0
    r_inner = r_globe - ring_w  # 108.0

    # Ink halo behind globe
    _circle(draw, gcx, gcy, r_globe + 9.0, p["ink"])

    # Outer gold armillary ring (faceted diagonal bevel)
    ring_layer = Image.new("RGB", (HI_DIM, HI_DIM), p["gold_lo"])
    ImageDraw.Draw(ring_layer).polygon(_pts([(0, 0), (OUT_DIM, 0), (0, OUT_DIM)]), fill=p["gold_hi"])
    ring_mask = Image.new("L", (HI_DIM, HI_DIM), 0)
    ImageDraw.Draw(ring_mask).ellipse(
        [_s(gcx - r_globe), _s(gcy - r_globe), _s(gcx + r_globe), _s(gcy + r_globe)],
        fill=255,
    )
    img.paste(ring_layer, (0, 0), ring_mask)

    # Inner ink rim around ocean disc
    _circle(draw, gcx, gcy, r_inner + 4.0, p["ink"])

    # Crisp slate-teal ocean disc with clean 2-plane geometric shade
    ocean_layer = Image.new("RGB", (HI_DIM, HI_DIM), p["globe_lo"])
    ol_draw = ImageDraw.Draw(ocean_layer)
    ol_draw.polygon(_pts([(0, 0), (OUT_DIM, 0), (0, OUT_DIM)]), fill=p["globe_hi"])

    # Subtle engraved elliptical meridian pair (512/64px 3D globe cue; stays clean teal at 16px!)
    mer_mask = Image.new("L", (HI_DIM, HI_DIM), 0)
    mm_draw = ImageDraw.Draw(mer_mask)
    mm_draw.ellipse(
        [_s(gcx - 66.0), _s(gcy - r_inner - 4), _s(gcx + 66.0), _s(gcy + r_inner + 4)],
        fill=255,
    )
    mm_draw.ellipse(
        [_s(gcx - 56.0), _s(gcy - r_inner - 4), _s(gcx + 56.0), _s(gcy + r_inner + 4)],
        fill=0,
    )
    ocean_layer.paste(Image.new("RGB", (HI_DIM, HI_DIM), p["meridian_sub"]), (0, 0), mer_mask)

    # Bold primary gold equator & central meridian (crisp open quadrants at 16px!)
    band_half = 11.0
    ink_pad = 2.0
    ol_draw.rectangle(
        [_s(gcx - band_half - ink_pad), _s(gcy - r_inner), _s(gcx + band_half + ink_pad), _s(gcy + r_inner)],
        fill=p["ink"],
    )
    ol_draw.rectangle(
        [_s(gcx - r_inner), _s(gcy - band_half - ink_pad), _s(gcx + r_inner), _s(gcy + band_half + ink_pad)],
        fill=p["ink"],
    )
    ol_draw.rectangle(
        [_s(gcx - band_half), _s(gcy - r_inner), _s(gcx), _s(gcy + r_inner)],
        fill=p["gold_hi"],
    )
    ol_draw.rectangle(
        [_s(gcx), _s(gcy - r_inner), _s(gcx + band_half), _s(gcy + r_inner)],
        fill=p["gold_lo"],
    )
    ol_draw.rectangle(
        [_s(gcx - r_inner), _s(gcy - band_half), _s(gcx + r_inner), _s(gcy)],
        fill=p["gold_hi"],
    )
    ol_draw.rectangle(
        [_s(gcx - r_inner), _s(gcy), _s(gcx + r_inner), _s(gcy + band_half)],
        fill=p["gold_lo"],
    )

    ocean_mask = Image.new("L", (HI_DIM, HI_DIM), 0)
    ImageDraw.Draw(ocean_mask).ellipse(
        [_s(gcx - r_inner), _s(gcy - r_inner), _s(gcx + r_inner), _s(gcy + r_inner)],
        fill=255,
    )
    img.paste(ocean_layer, (0, 0), ocean_mask)

    # --- Bold Geometric 3-Peak Sovereign Crown (sized for crisp 16px readability) ---
    # Safe-zone check:
    # Center peak (256, 66) -> dy = 190 <= 204.8
    # Side peaks (256 +/- 94, 80) -> hypot(94, 176) = 199.5 <= 204.8
    # Gap between crown base (160) and globe top (186) = 26px (crisp dark band even at 16px!)
    y_base = 160.0
    y_band_top = 132.0
    y_valley = 128.0
    y_side_tip = 80.0
    y_mid_tip = 66.0

    crown_ink = [
        (cx - 90.0, y_base + 8.0),
        (cx - 105.0, y_side_tip - 10.0),
        (cx - 46.0, y_valley - 12.0),
        (cx, y_mid_tip - 11.0),
        (cx + 46.0, y_valley - 12.0),
        (cx + 105.0, y_side_tip - 10.0),
        (cx + 90.0, y_base + 8.0),
    ]
    draw.polygon(_pts(crown_ink), fill=p["ink"])

    # Left peak
    l_base_out = (cx - 82.0, y_band_top)
    l_tip = (cx - 94.0, y_side_tip)
    l_valley = (cx - 46.0, y_valley)
    l_mid_b = (cx - 66.0, y_band_top)
    draw.polygon(_pts([l_base_out, l_tip, l_mid_b]), fill=p["gold_hi"])
    draw.polygon(_pts([l_mid_b, l_tip, l_valley]), fill=p["gold_lo"])

    # Center peak (broad & dominant)
    c_tip = (cx, y_mid_tip)
    r_valley = (cx + 46.0, y_valley)
    c_mid_b = (cx, y_band_top)
    draw.polygon(_pts([l_valley, c_tip, c_mid_b]), fill=p["gold_hi"])
    draw.polygon(_pts([c_mid_b, c_tip, r_valley]), fill=p["gold_lo"])

    # Right peak
    r_base_out = (cx + 82.0, y_band_top)
    r_tip = (cx + 94.0, y_side_tip)
    r_mid_b = (cx + 66.0, y_band_top)
    draw.polygon(_pts([r_valley, r_tip, r_mid_b]), fill=p["gold_hi"])
    draw.polygon(_pts([r_mid_b, r_tip, r_base_out]), fill=p["gold_lo"])

    # Sturdy horizontal crown band (height 28px -> almost 1 full pixel at 16px)
    band_mid_y = (y_band_top + y_base) / 2.0
    draw.polygon(
        _pts([(cx - 82.0, y_band_top), (cx + 82.0, y_band_top), (cx + 82.0, band_mid_y), (cx - 82.0, band_mid_y)]),
        fill=p["gold_hi"],
    )
    draw.polygon(
        _pts([(cx - 82.0, band_mid_y), (cx + 82.0, band_mid_y), (cx + 82.0, y_base), (cx - 82.0, y_base)]),
        fill=p["gold_lo"],
    )

    # Square mitered antique-gold frame
    _draw_bevel_frame(
        draw,
        ink=p["ink"],
        hi=p["frame_hi"],
        lo=p["frame_lo"],
        inner_rule_color=p["bg_engraving"],
    )
    return img.resize((OUT_DIM, OUT_DIM), Image.Resampling.LANCZOS)


CANDIDATES: list[tuple[str, str, Callable[[], Image.Image]]] = [
    ("candidate_a", "A: Polaris (Compass Star)", render_candidate_a),
    ("candidate_b", "B: Aegis (Quartered Shield)", render_candidate_b),
    ("candidate_c", "C: Sovereign (Crown & Globe)", render_candidate_c),
]


# ---------------------------------------------------------------------------
# Comparison sheet rendering
# ---------------------------------------------------------------------------
def _load_font(size: int, bold: bool = False) -> ImageFont.ImageFont | ImageFont.FreeTypeFont:
    candidates = (
        ["C:/Windows/Fonts/segoeuib.ttf", "C:/Windows/Fonts/arialbd.ttf"]
        if bold
        else ["C:/Windows/Fonts/segoeui.ttf", "C:/Windows/Fonts/arial.ttf"]
    )
    for path in candidates:
        if Path(path).exists():
            try:
                return ImageFont.truetype(path, size=size)
            except OSError:
                pass
    return ImageFont.load_default()


def _crop_maskable_circle(icon: Image.Image, target_px: int, safe_ratio: float = 0.80) -> Image.Image:
    """Crop the central safe-zone circle (80% diameter) and resize to target_px."""
    w, h = icon.size
    crop_d = int(round(w * safe_ratio))
    x0 = (w - crop_d) // 2
    y0 = (h - crop_d) // 2
    cropped = icon.crop((x0, y0, x0 + crop_d, y0 + crop_d)).resize(
        (target_px, target_px), Image.Resampling.LANCZOS
    )
    m_hi = Image.new("L", (target_px * 4, target_px * 4), 0)
    ImageDraw.Draw(m_hi).ellipse([0, 0, target_px * 4 - 1, target_px * 4 - 1], fill=255)
    mask = m_hi.resize((target_px, target_px), Image.Resampling.LANCZOS)
    rgba = cropped.convert("RGBA")
    rgba.putalpha(mask)
    return rgba


def _draw_safe_zone_guide(icon: Image.Image, size: int) -> Image.Image:
    """Thumbnail with an 80% maskable safe-zone circle overlay."""
    thumb = icon.resize((size, size), Image.Resampling.LANCZOS).convert("RGBA")
    overlay = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    od = ImageDraw.Draw(overlay)
    margin = size * 0.10
    cx = cy = size / 2.0
    r = size * 0.40
    segments = 48
    for i in range(0, segments, 2):
        a0 = math.radians(i * (360.0 / segments))
        a1 = math.radians((i + 1.1) * (360.0 / segments))
        od.line(
            [
                (cx + r * math.cos(a0), cy + r * math.sin(a0)),
                (cx + r * math.cos(a1), cy + r * math.sin(a1)),
            ],
            fill=(80, 230, 255, 220),
            width=2,
        )
    od.rectangle([margin, margin, size - margin, size - margin], outline=(255, 255, 255, 50), width=1)
    return Image.alpha_composite(thumb, overlay).convert("RGB")


def _draw_dummy_app_icon(size: int, light_bar: bool, glyph: str) -> Image.Image:
    """Minimal neutral placeholder icon with transparent background for taskbar mocks."""
    im = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    if glyph == "win":
        pad = max(2, size // 7)
        mid = size // 2
        gap = max(1, size // 16)
        c = (32, 134, 220, 255) if light_bar else (96, 178, 255, 255)
        d.rectangle([pad, pad, mid - gap, mid - gap], fill=c)
        d.rectangle([mid + gap, pad, size - pad, mid - gap], fill=c)
        d.rectangle([pad, mid + gap, mid - gap, size - pad], fill=c)
        d.rectangle([mid + gap, mid + gap, size - pad, size - pad], fill=c)
    elif glyph == "folder":
        c = (218, 168, 52, 255)
        d.rectangle([size * 0.10, size * 0.20, size * 0.46, size * 0.34], fill=c)
        d.rectangle([size * 0.10, size * 0.28, size * 0.90, size * 0.82], fill=c)
    elif glyph == "term":
        bg = (40, 44, 52, 255)
        d.rectangle([size * 0.08, size * 0.14, size * 0.92, size * 0.86], fill=bg)
        c = (224, 230, 238, 255)
        d.line([(size * 0.22, size * 0.34), (size * 0.44, size * 0.50), (size * 0.22, size * 0.66)], fill=c, width=max(2, size // 12))
        d.line([(size * 0.50, size * 0.66), (size * 0.76, size * 0.66)], fill=c, width=max(2, size // 12))
    elif glyph == "browser":
        c = (36, 128, 198, 255) if light_bar else (94, 172, 224, 255)
        d.ellipse([size * 0.12, size * 0.12, size * 0.88, size * 0.88], outline=c, width=max(2, size // 11))
        d.line([(size * 0.14, size * 0.50), (size * 0.86, size * 0.50)], fill=c, width=max(1, size // 14))
        d.ellipse([size * 0.32, size * 0.14, size * 0.68, size * 0.86], outline=c, width=max(1, size // 14))
    return im


def render_comparison_sheet(icons: dict[str, Image.Image], out_path: Path) -> None:
    """Build a comprehensive side-by-side comparison sheet."""
    font_title = _load_font(26, bold=True)
    font_head = _load_font(20, bold=True)
    font_sub = _load_font(15, bold=False)
    font_small = _load_font(13, bold=False)

    col_w = 560
    pad_x = 40
    w = pad_x * 2 + col_w * 3  # 1760
    h = 1520

    sheet = Image.new("RGB", (w, h), (24, 27, 33))
    draw = ImageDraw.Draw(sheet)

    # Header bar
    draw.rectangle([0, 0, w, 66], fill=(15, 17, 22))
    draw.text((pad_x, 18), "GrandStrategyEngine — App Icon Candidates Comparison", fill=(238, 240, 244), font=font_title)
    draw.text((w - 430, 25), "512 / 64 / 32 / 16 px  |  Light & Dark  |  Taskbar & Android", fill=(155, 164, 178), font=font_sub)

    # 1. Hero 512x512 row
    y_hero = 84
    for idx, (key, title, _) in enumerate(CANDIDATES):
        cx0 = pad_x + idx * col_w
        draw.text((cx0 + 24, y_hero), title, fill=(235, 238, 244), font=font_head)
        sheet.paste(icons[key], (cx0 + 24, y_hero + 32))

    # 2. Multi-size rows (64, 48, 32, 16, and 16px 4x zoom) on DARK and LIGHT panels
    y_sizes = y_hero + 32 + 512 + 28
    panel_h = 220

    def draw_size_strip(panel_y: int, bg_rgb: tuple[int, int, int], fg_rgb: tuple[int, int, int], label: str) -> None:
        draw.rectangle([pad_x, panel_y, w - pad_x, panel_y + panel_h], fill=bg_rgb)
        draw.text((pad_x + 16, panel_y + 12), label, fill=fg_rgb, font=font_sub)
        for idx, (key, _, _) in enumerate(CANDIDATES):
            cx0 = pad_x + idx * col_w + 24
            icon = icons[key]

            # 64px
            i64 = icon.resize((64, 64), Image.Resampling.LANCZOS)
            sheet.paste(i64, (cx0, panel_y + 58))
            draw.text((cx0 + 16, panel_y + 134), "64 px", fill=fg_rgb, font=font_small)

            # 48px
            i48 = icon.resize((48, 48), Image.Resampling.LANCZOS)
            sheet.paste(i48, (cx0 + 114, panel_y + 66))
            draw.text((cx0 + 120, panel_y + 134), "48 px", fill=fg_rgb, font=font_small)

            # 32px
            i32 = icon.resize((32, 32), Image.Resampling.LANCZOS)
            sheet.paste(i32, (cx0 + 210, panel_y + 74))
            draw.text((cx0 + 210, panel_y + 134), "32 px", fill=fg_rgb, font=font_small)

            # 16px actual
            i16 = icon.resize((16, 16), Image.Resampling.LANCZOS)
            sheet.paste(i16, (cx0 + 292, panel_y + 82))
            draw.text((cx0 + 284, panel_y + 134), "16 px", fill=fg_rgb, font=font_small)

            # 16px zoomed 4x (nearest) for pixel-level legibility check
            i16_z = i16.resize((64, 64), Image.Resampling.NEAREST)
            sheet.paste(i16_z, (cx0 + 366, panel_y + 58))
            draw.text((cx0 + 358, panel_y + 134), "16 px (4x)", fill=fg_rgb, font=font_small)

            if idx < 2:
                div_c = (46, 52, 62) if bg_rgb[0] < 128 else (210, 214, 222)
                draw.line(
                    [(pad_x + (idx + 1) * col_w, panel_y + 38), (pad_x + (idx + 1) * col_w, panel_y + panel_h - 18)],
                    fill=div_c,
                    width=1,
                )

    draw_size_strip(y_sizes, (18, 20, 25), (210, 216, 226), "DARK BACKGROUND (#121419) — 64 / 48 / 32 / 16 / 16 (4x zoom)")
    draw_size_strip(y_sizes + panel_h + 14, (242, 244, 247), (32, 36, 44), "LIGHT BACKGROUND (#F2F4F7) — 64 / 48 / 32 / 16 / 16 (4x zoom)")

    # 3. Context Mocks Row: Windows Taskbar Strips (left) & Android Home Screen Circle Mask (right)
    y_mock = y_sizes + (panel_h + 14) * 2 + 12
    mock_h = 350

    tb_x0, tb_x1 = pad_x, pad_x + 810
    draw.rectangle([tb_x0, y_mock, tb_x1, y_mock + mock_h], fill=(30, 34, 42))
    draw.text((tb_x0 + 18, y_mock + 14), "WINDOWS TASKBAR MOCK (32 px & 24 px icons)", fill=(224, 228, 236), font=font_sub)

    for strip_idx, (strip_bg, strip_border, txt_c, label, icon_sz, is_light) in enumerate([
        ((24, 26, 32), (50, 54, 64), (210, 214, 222), "Dark Taskbar (32 px)", 32, False),
        ((232, 236, 242), (198, 204, 214), (42, 46, 54), "Light Taskbar (32 px)", 32, True),
        ((24, 26, 32), (50, 54, 64), (210, 214, 222), "Compact Taskbar (24 px)", 24, False),
    ]):
        sy = y_mock + 56 + strip_idx * 96
        bar_h = 56 if icon_sz == 32 else 46
        draw.text((tb_x0 + 20, sy - 20), label, fill=(165, 174, 188), font=font_small)
        draw.rectangle([tb_x0 + 20, sy, tb_x1 - 20, sy + bar_h], fill=strip_bg, outline=strip_border, width=1)

        x_cur = tb_x0 + 44
        iy = sy + (bar_h - icon_sz) // 2
        for glyph in ("win", "folder", "term"):
            dummy = _draw_dummy_app_icon(icon_sz, is_light, glyph)
            sheet.paste(dummy, (x_cur, iy), dummy)
            x_cur += icon_sz + 24

        draw.line([(x_cur - 6, sy + 10), (x_cur - 6, sy + bar_h - 10)], fill=strip_border, width=1)
        x_cur += 14

        for key, _, _ in CANDIDATES:
            pill_bg = (212, 218, 228) if is_light else (52, 58, 70)
            draw.rectangle([x_cur - 8, sy + 5, x_cur + icon_sz + 8, sy + bar_h - 5], fill=pill_bg)
            resized = icons[key].resize((icon_sz, icon_sz), Image.Resampling.LANCZOS)
            sheet.paste(resized, (x_cur, iy))
            accent = (28, 114, 210) if is_light else (102, 184, 255)
            draw.rectangle(
                [x_cur + icon_sz // 4, sy + bar_h - 4, x_cur + icon_sz * 3 // 4, sy + bar_h - 1],
                fill=accent,
            )
            draw.text((x_cur + icon_sz // 2 - 4, sy + bar_h + 2), key[-1].upper(), fill=(155, 164, 178), font=font_small)
            x_cur += icon_sz + 36

        dummy_b = _draw_dummy_app_icon(icon_sz, is_light, "browser")
        sheet.paste(dummy_b, (x_cur, iy), dummy_b)
        draw.text((tb_x1 - 92, sy + (bar_h - 16) // 2), "13:30", fill=txt_c, font=font_sub)

    # Right box: Android Home-Screen Circle Mask (80% maskable safe zone) + Safe-zone guide
    an_x0, an_x1 = tb_x1 + 24, w - pad_x
    draw.rectangle([an_x0, y_mock, an_x1, y_mock + mock_h], fill=(30, 34, 42))
    draw.text((an_x0 + 18, y_mock + 14), "ANDROID HOME-SCREEN CIRCLE MASK (80% Maskable Safe Zone)", fill=(224, 228, 236), font=font_sub)

    wp_x0, wp_y0, wp_x1, wp_y1 = an_x0 + 18, y_mock + 48, an_x1 - 18, y_mock + 196
    wp_w, wp_h = wp_x1 - wp_x0, wp_y1 - wp_y0
    wp = Image.new("RGB", (wp_w, wp_h))
    wp_px = wp.load()
    assert wp_px is not None
    for y in range(wp_h):
        for x in range(wp_w):
            t = (x / wp_w) * 0.55 + (y / wp_h) * 0.45
            wp_px[x, y] = _lerp_rgb((46, 62, 78), (24, 30, 40), t)
    sheet.paste(wp, (wp_x0, wp_y0))

    circle_sz = 92
    spacing = (wp_w - circle_sz * 3) // 4
    for idx, (key, _, _) in enumerate(CANDIDATES):
        cx_i = wp_x0 + spacing + idx * (circle_sz + spacing)
        cy_i = wp_y0 + 18
        circ = _crop_maskable_circle(icons[key], circle_sz, safe_ratio=0.80)
        sheet.paste(circ, (cx_i, cy_i), circ)
        draw.text((cx_i + 18, cy_i + circle_sz + 8), f"GSG ({key[-1].upper()})", fill=(235, 240, 246), font=font_small)

    guide_sz = 112
    g_spacing = (wp_w - guide_sz * 3) // 4
    draw.text((an_x0 + 18, y_mock + 206), "Safe-zone verification (cyan dashed circle = central 80%):", fill=(155, 164, 178), font=font_small)
    for idx, (key, _, _) in enumerate(CANDIDATES):
        gx = wp_x0 + g_spacing + idx * (guide_sz + g_spacing)
        gy = y_mock + 228
        guided = _draw_safe_zone_guide(icons[key], guide_sz)
        sheet.paste(guided, (gx, gy))

    out_path.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(out_path)
    print(f"wrote {out_path}")


# ---------------------------------------------------------------------------
# Production mode: adopted icon "Polaris" -> committed app/web/ico assets
# ---------------------------------------------------------------------------
SMALL_MAX_PX = 32  # <= this uses the hand-tuned simplified variant
ICO_SIZES = (16, 24, 32, 48, 64, 256)


def _resize(img: Image.Image, px: int) -> Image.Image:
    return img.resize((px, px), Image.Resampling.LANCZOS)


def _maskable(full_bleed: Image.Image, px: int) -> Image.Image:
    """Maskable icon: frameless full-bleed navy; all artwork sits inside the central 80%.

    The star halo reaches ~196/512 px from the centre, inside the 204.8 px safe radius,
    so any platform mask (circle, squircle, ...) keeps the whole compass.
    """
    return _resize(full_bleed, px)


def _save_png(img: Image.Image, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    img.save(path, format="PNG", optimize=True)
    print(f"wrote {path} ({img.width}x{img.height})")


def build_production(repo_root: Path) -> None:
    """Write every committed icon asset deterministically (Pillow only)."""
    assets = repo_root / "crates" / "gsg-app" / "assets"
    web = repo_root / "crates" / "gsg-app" / "web"

    full = render_candidate_a().convert("RGBA")
    small_src = render_candidate_a(simple=True).convert("RGBA")
    bleed = render_candidate_a(frame=False).convert("RGBA")

    def pick(px: int) -> Image.Image:
        return _resize(small_src if px <= SMALL_MAX_PX else full, px)

    _save_png(_resize(full, 256), assets / "app_icon.png")
    _save_png(pick(32), web / "favicon.png")
    _save_png(_resize(full, 180), web / "apple-touch-icon.png")
    _save_png(_resize(full, 192), web / "icon-192.png")
    _save_png(_resize(full, 512), web / "icon-512.png")
    _save_png(_maskable(bleed, 512), web / "icon-maskable-512.png")

    ico_imgs = [pick(px) for px in ICO_SIZES]
    ico_path = assets / "app_icon.ico"
    # Pillow's ICO writer picks sizes from the base image, so hand-tuned frames are
    # supplied via append_images; the largest (256) is the base.
    ico_imgs[-1].save(
        ico_path,
        format="ICO",
        sizes=[(i.width, i.height) for i in ico_imgs],
        append_images=ico_imgs[:-1],
    )
    print(f"wrote {ico_path} (sizes {ICO_SIZES})")


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate GrandStrategyEngine app icon candidates.")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--out-dir",
        type=Path,
        help="Directory to write 512px candidate PNGs and comparison_sheet.png.",
    )
    mode.add_argument(
        "--production",
        action="store_true",
        help="Render only Polaris and (over)write the committed app/web/ico icon assets.",
    )
    args = parser.parse_args()

    if args.production:
        build_production(Path(__file__).resolve().parent.parent)
        return

    out_dir: Path = args.out_dir
    out_dir.mkdir(parents=True, exist_ok=True)

    icons: dict[str, Image.Image] = {}
    for key, title, fn in CANDIDATES:
        img = fn()
        icons[key] = img
        path = out_dir / f"{key}.png"
        img.save(path)
        print(f"wrote {path} ({title})")

    render_comparison_sheet(icons, out_dir / "comparison_sheet.png")


if __name__ == "__main__":
    main()
