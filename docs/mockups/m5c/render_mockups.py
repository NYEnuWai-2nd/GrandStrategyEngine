#!/usr/bin/env python3
"""M5c Design Mockup Generator (Country Name Labels + First-Run Guide + Share Card).

Generates visual mockups directly from the real Japan prototype map (`assets/prototype/`)
using exact UI Rev3 / theme.rs tokens, Noto Sans JP, and the deterministic
country-label placement algorithm specified in `m5c_design_spec.md`.
"""

from __future__ import annotations

import json
import math
from collections import deque
from dataclasses import dataclass
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parents[3]
PROTO = ROOT / "assets" / "prototype"
OUT_DIR = Path(__file__).resolve().parent

FONT_PATH = Path(r"C:\Windows\Fonts\NotoSansJP-VF.ttf")
FALLBACK_FONT = Path(r"C:\Windows\Fonts\YuGothM.ttc")

# --- UI Rev3 theme.rs exact tokens ---
C_BORDER = (0x11, 0x11, 0x11)
C_SURFACE = (0xFF, 0xFF, 0xFF)
C_HEADER_BG = (0x11, 0x11, 0x11)
C_HEADER_FG = (0xFF, 0xFF, 0xFF)
C_HEADER_MUTED = (0xCC, 0xCC, 0xCC)
C_TEXT_PRI = (0x11, 0x11, 0x11)
C_TEXT_SEC = (0x44, 0x44, 0x44)
C_POSITIVE = (0x18, 0x7A, 0x3E)
C_ACCENT = (0x1C, 0x56, 0x9E)
C_DANGER = (0xC4, 0x28, 0x20)
C_SPEED_BG = (0x46, 0x78, 0x18)
C_MAP_BG = (0x9A, 0xB2, 0xC6)
C_SHADOW = (0x11, 0x11, 0x11, 0x3D)
C_CTR_SHADOW = (0x11, 0x11, 0x11, 0x52)
C_COAST = (0x22, 0x28, 0x30)


def load_font(size: int, weight: str = "Regular") -> ImageFont.FreeTypeFont:
    path = FONT_PATH if FONT_PATH.is_file() else FALLBACK_FONT
    font = ImageFont.truetype(str(path), size)
    if path == FONT_PATH and hasattr(font, "set_variation_by_name"):
        try:
            font.set_variation_by_name(weight)
        except Exception:
            pass
    return font


@dataclass
class CountryLabel:
    tag: str
    name: str
    center_uv: tuple[float, float]
    angle_rad: float
    uv_height: float
    area_cells: int


def load_prototype_data():
    provs_json = json.loads((PROTO / "data" / "provinces.json").read_text(encoding="utf-8"))
    states_json = json.loads((PROTO / "data" / "states.json").read_text(encoding="utf-8"))
    realms_json = json.loads((PROTO / "data" / "realms.json").read_text(encoding="utf-8"))
    units_json = json.loads((PROTO / "data" / "units.json").read_text(encoding="utf-8"))

    states = {s["id"]: s for s in states_json}
    realms = {r["tag"]: r for r in realms_json}
    provs = {p["id"]: p for p in provs_json["provinces"]}
    rgb_to_pid = {tuple(p["rgb"]): p["id"] for p in provs_json["provinces"]}
    return provs, states, realms, units_json, rgb_to_pid


def build_grid(img: Image.Image, rgb_to_pid: dict[tuple[int, int, int], int], stride: int = 8):
    w, h = img.size
    gw = (w + stride - 1) // stride
    gh = (h + stride - 1) // stride
    px = img.load()
    pid_grid = [[0] * gw for _ in range(gh)]
    for gy in range(gh):
        sy = min(gy * stride + stride // 2, h - 1)
        row = pid_grid[gy]
        for gx in range(gw):
            sx = min(gx * stride + stride // 2, w - 1)
            row[gx] = rgb_to_pid.get(px[sx, sy], 0)
    return pid_grid, gw, gh


def chamfer_pole(pts: list[tuple[int, int]]) -> tuple[tuple[int, int], int, dict[tuple[int, int], int]]:
    min_x = min(p[0] for p in pts)
    max_x = max(p[0] for p in pts)
    min_y = min(p[1] for p in pts)
    max_y = max(p[1] for p in pts)
    bw = max_x - min_x + 3
    bh = max_y - min_y + 3
    FAR = 10**9
    dist = [0] * (bw * bh)
    for x, y in pts:
        dist[(y - min_y + 1) * bw + (x - min_x + 1)] = FAR
    for y in range(1, bh - 1):
        row = y * bw
        for x in range(1, bw - 1):
            i = row + x
            if dist[i] == 0:
                continue
            d = min(
                dist[i - 1] + 3,
                dist[i - bw] + 3,
                dist[i - bw - 1] + 4,
                dist[i - bw + 1] + 4,
            )
            if d < dist[i]:
                dist[i] = d
    for y in range(bh - 2, 0, -1):
        row = y * bw
        for x in range(bw - 2, 0, -1):
            i = row + x
            if dist[i] == 0:
                continue
            d = min(
                dist[i + 1] + 3,
                dist[i + bw] + 3,
                dist[i + bw + 1] + 4,
                dist[i + bw - 1] + 4,
            )
            if d < dist[i]:
                dist[i] = d
    dist_map = {(x, y): dist[(y - min_y + 1) * bw + (x - min_x + 1)] for x, y in pts}
    d_max = max(dist_map.values())
    cx = sum(p[0] for p in pts) / len(pts)
    cy = sum(p[1] for p in pts) / len(pts)
    best_p = pts[0]
    best_d2 = float("inf")
    for x, y in pts:
        if dist_map[(x, y)] * 20 < d_max * 17:  # >= 0.85 * d_max
            continue
        d2 = (x - cx) ** 2 + (y - cy) ** 2
        if d2 < best_d2 or (d2 == best_d2 and (y, x) < (best_p[1], best_p[0])):
            best_d2 = d2
            best_p = (x, y)
    return best_p, d_max, dist_map


def text_em_width(name: str, tracking_em: float = 0.12) -> float:
    if not name:
        return 1.0
    w = sum(0.62 if ord(ch) < 128 else 1.0 for ch in name)
    return w + tracking_em * max(0, len(name) - 1)


def compute_country_labels(
    pid_grid: list[list[int]],
    gw: int,
    gh: int,
    pid_to_realm: dict[int, str],
    realms: dict[str, dict],
) -> list[CountryLabel]:
    """Deterministic 1-label-per-top-realm placement on the largest 4-connected landmass."""
    seen = [[False] * gw for _ in range(gh)]
    comps: dict[str, list[list[tuple[int, int]]]] = {}
    for y in range(gh):
        for x in range(gw):
            r = pid_to_realm.get(pid_grid[y][x])
            if not r or seen[y][x]:
                continue
            q = deque([(x, y)])
            seen[y][x] = True
            pts = []
            while q:
                cx, cy = q.popleft()
                pts.append((cx, cy))
                for nx, ny in ((cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)):
                    if 0 <= nx < gw and 0 <= ny < gh and not seen[ny][nx]:
                        if pid_to_realm.get(pid_grid[ny][nx]) == r:
                            seen[ny][nx] = True
                            q.append((nx, ny))
            comps.setdefault(r, []).append(pts)

    labels: list[CountryLabel] = []
    MAX_TILT = math.radians(32.0)
    DEADZONE = math.radians(8.0)

    for tag in sorted(comps.keys()):
        clist = comps[tag]
        clist.sort(key=lambda c: (-len(c), c[0][1], c[0][0]))
        pts = clist[0]
        n = len(pts)
        if n < 4:
            continue

        name = realms[tag]["name"]
        em_w = text_em_width(name, 0.12)

        mx = sum(p[0] for p in pts) / n
        my = sum(p[1] for p in pts) / n
        cxx = sum((p[0] - mx) ** 2 for p in pts) / n
        cyy = sum((p[1] - my) ** 2 for p in pts) / n
        cxy = sum((p[0] - mx) * (p[1] - my) for p in pts) / n

        theta = 0.5 * math.atan2(2.0 * cxy, cxx - cyy)
        tr = cxx + cyy
        disc = math.sqrt(max(0.0, (cxx - cyy) ** 2 + 4.0 * cxy * cxy))
        l1 = (tr + disc) * 0.5
        l2 = max((tr - disc) * 0.5, 1e-6)
        elong = max(0.0, min(1.0, (l1 / l2 - 1.35) / 1.5))
        raw_tilt = MAX_TILT * math.sin(2.0 * theta) * elong
        angle = 0.0 if abs(raw_tilt) < DEADZONE else raw_tilt

        pole_pt, d_max, dist_map = chamfer_pole(pts)
        pt_set = set(pts)
        ux, uy = math.cos(angle), math.sin(angle)

        def ray_len(sign: float) -> float:
            t = 0.0
            misses = 0
            last_hit = 0.0
            while t < max(gw, gh):
                t += 0.5
                rx = int(round(pole_pt[0] + sign * ux * t))
                ry = int(round(pole_pt[1] + sign * uy * t))
                if (rx, ry) in pt_set:
                    misses = 0
                    last_hit = t
                else:
                    misses += 1
                    if misses >= 3:
                        break
            return last_hit

        t_pos = ray_len(1.0)
        t_neg = ray_len(-1.0)
        chord = t_pos + t_neg
        shift = (t_pos - t_neg) * 0.25
        cand_x = pole_pt[0] + ux * shift
        cand_y = pole_pt[1] + uy * shift
        if dist_map.get((int(round(cand_x)), int(round(cand_y))), 0) * 10 >= d_max * 6:
            cx_final, cy_final = cand_x, cand_y
        else:
            cx_final, cy_final = float(pole_pt[0]), float(pole_pt[1])

        # Area-driven proportional sizing + soft chord cap (allows mild ~15% coastal overhang on narrow islands)
        proj_vals = [(p[0] - cx_final) * ux + (p[1] - cy_final) * uy for p in pts]
        proj_vals.sort()
        span_p = proj_vals[int(0.92 * (n - 1))] - proj_vals[int(0.08 * (n - 1))]
        span_along = max(chord, span_p * 0.88)

        size_area = 0.36 * math.sqrt(n) / math.sqrt(em_w)
        size_cap = (span_along * 1.15) / em_w
        size_cells = min(size_area, max(size_cap, size_area * 0.72))
        uv_h = size_cells / gh

        labels.append(
            CountryLabel(
                tag=tag,
                name=name,
                center_uv=((cx_final + 0.5) / gw, (cy_final + 0.5) / gh),
                angle_rad=angle,
                uv_height=uv_h,
                area_cells=n,
            )
        )
    return labels


def compute_province_anchors(pid_grid, gw, gh) -> dict[int, tuple[float, float]]:
    pts_by_pid: dict[int, list[tuple[int, int]]] = {}
    for y in range(gh):
        for x in range(gw):
            pid = pid_grid[y][x]
            if pid != 0:
                pts_by_pid.setdefault(pid, []).append((x, y))
    anchors = {}
    for pid, pts in pts_by_pid.items():
        pt_set = set(pts)
        seen = set()
        best_c = []
        for s in pts:
            if s in seen:
                continue
            q = deque([s])
            seen.add(s)
            c = []
            while q:
                cx, cy = q.popleft()
                c.append((cx, cy))
                for nb in ((cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)):
                    if nb in pt_set and nb not in seen:
                        seen.add(nb)
                        q.append(nb)
            if len(c) > len(best_c):
                best_c = c
        pole_pt, _, _ = chamfer_pole(best_c)
        anchors[pid] = ((pole_pt[0] + 0.5) / gw, (pole_pt[1] + 0.5) / gh)
    return anchors


def render_political_base(
    src_img: Image.Image,
    rgb_to_pid: dict[tuple[int, int, int], int],
    pid_to_realm: dict[int, str],
    realms: dict[str, dict],
    occupied_pids: dict[int, str] | None = None,
    out_size: tuple[int, int] = (1024, 1024),
) -> Image.Image:
    small = src_img.resize(out_size, Image.NEAREST)
    w, h = small.size
    px = small.load()
    pids = [[rgb_to_pid.get(px[x, y], 0) for x in range(w)] for y in range(h)]
    occupied_pids = occupied_pids or {}

    out = Image.new("RGB", (w, h), C_MAP_BG)
    opx = out.load()
    realm_rgb = {t: tuple(r["color"]) for t, r in realms.items()}

    for y in range(h):
        for x in range(w):
            pid = pids[y][x]
            if pid == 0:
                continue
            owner = pid_to_realm.get(pid)
            if not owner:
                continue
            col = realm_rgb[owner]
            occ = occupied_pids.get(pid)
            if occ and (x + y) % 8 < 3:
                col = realm_rgb[occ]
            opx[x, y] = col

    for y in range(1, h - 1):
        for x in range(1, w - 1):
            pid = pids[y][x]
            if pid == 0:
                continue
            r0 = pid_to_realm.get(pid)
            c0 = occupied_pids.get(pid, r0)
            coast = False
            cborder = False
            pborder = False
            for nx, ny in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)):
                npid = pids[ny][nx]
                if npid == 0:
                    coast = True
                    break
                if npid != pid:
                    nr = pid_to_realm.get(npid)
                    nc = occupied_pids.get(npid, nr)
                    if nr != r0 or nc != c0:
                        cborder = True
                    else:
                        pborder = True
            if coast:
                opx[x, y] = C_COAST
            elif cborder:
                opx[x, y] = C_BORDER
            elif pborder:
                base = opx[x, y]
                opx[x, y] = (int(base[0] * 0.78), int(base[1] * 0.78), int(base[2] * 0.78))
    return out


def project_map_to_viewport(
    map_img: Image.Image,
    vp_size: tuple[int, int],
    center_uv: tuple[float, float] = (0.5, 0.5),
    zoom: float = 1.0,
):
    vw, vh = vp_size
    mw, mh = map_img.size
    vp_aspect = vw / vh
    map_aspect = mw / mh
    if vp_aspect >= map_aspect:
        span_u = vp_aspect / map_aspect / zoom
        span_v = 1.0 / zoom
    else:
        span_u = 1.0 / zoom
        span_v = map_aspect / vp_aspect / zoom
    u_min = center_uv[0] - span_u * 0.5
    v_min = center_uv[1] - span_v * 0.5

    def uv_to_screen(uv: tuple[float, float]) -> tuple[float, float]:
        return ((uv[0] - u_min) / span_u * vw, (uv[1] - v_min) / span_v * vh)

    canvas = Image.new("RGBA", (vw, vh), C_MAP_BG + (255,))
    x0, y0 = uv_to_screen((0.0, 0.0))
    x1, y1 = uv_to_screen((1.0, 1.0))
    rw = max(1, int(round(x1 - x0)))
    rh = max(1, int(round(y1 - y0)))
    resized = map_img.resize((rw, rh), Image.BILINEAR).convert("RGBA")
    canvas.alpha_composite(resized, (int(round(x0)), int(round(y0))))
    return canvas, uv_to_screen, span_v


def draw_rotated_country_label(
    canvas: Image.Image,
    text: str,
    center: tuple[float, float],
    angle_rad: float,
    font_px: float,
    fade: float = 1.0,
    style: str = "ink_dark",
    tracking_em: float = 0.12,
):
    if fade <= 0.01 or font_px < 11.5:
        return
    px_i = max(12, int(round(font_px)))
    # Bundled font is Noto Sans CJK Regular (simulate Regular/Medium)
    font = load_font(px_i, "Medium" if style == "ink_dark" else "Bold")
    step_extra = px_i * tracking_em

    dummy = ImageDraw.Draw(Image.new("RGBA", (4, 4)))
    char_boxes = []
    total_w = 0.0
    for i, ch in enumerate(text):
        bb = dummy.textbbox((0, 0), ch, font=font)
        cw = bb[2] - bb[0]
        char_boxes.append((ch, bb, cw))
        total_w += cw + (step_extra if i + 1 < len(text) else 0.0)

    pad = max(14, int(px_i * 0.5))
    tw = int(math.ceil(total_w)) + pad * 2
    th = int(math.ceil(px_i * 1.45)) + pad * 2
    layer = Image.new("RGBA", (tw, th), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)

    if style == "ink_dark":
        # Cartographic dark ink (#111111 @ 82%) + crisp light halo (#FFFFFF @ 68%)
        fill_rgba = (0x11, 0x11, 0x11, int(round(212 * fade)))
        halo_rgba = (0xFF, 0xFF, 0xFF, int(round(176 * fade)))
        stroke_w = max(1, min(3, int(round(px_i * 0.075))))
    else:
        fill_rgba = (0xFF, 0xFF, 0xFF, int(round(235 * fade)))
        halo_rgba = (0x11, 0x11, 0x11, int(round(196 * fade)))
        stroke_w = max(2, min(3, int(round(px_i * 0.09))))

    halo_layer = Image.new("RGBA", (tw, th), (0, 0, 0, 0))
    hd = ImageDraw.Draw(halo_layer)
    x_cursor = pad
    base_y = th // 2
    for ch, bb, cw in char_boxes:
        for ox in range(-stroke_w, stroke_w + 1):
            for oy in range(-stroke_w, stroke_w + 1):
                if ox * ox + oy * oy <= stroke_w * stroke_w + 1:
                    hd.text((x_cursor - bb[0] + ox, base_y - (bb[1] + bb[3]) / 2 + oy), ch, font=font, fill=halo_rgba)
        x_cursor += cw + step_extra
    if stroke_w >= 2:
        halo_layer = halo_layer.filter(ImageFilter.GaussianBlur(radius=0.5))
    layer.alpha_composite(halo_layer)

    x_cursor = pad
    for ch, bb, cw in char_boxes:
        d.text((x_cursor - bb[0], base_y - (bb[1] + bb[3]) / 2), ch, font=font, fill=fill_rgba)
        x_cursor += cw + step_extra

    deg_ccw = -math.degrees(angle_rad)
    rotated = layer.rotate(deg_ccw, resample=Image.BICUBIC, expand=True)
    px0 = int(round(center[0] - rotated.width / 2))
    py0 = int(round(center[1] - rotated.height / 2))
    canvas.alpha_composite(rotated, (px0, py0))


def draw_star(d: ImageDraw.ImageDraw, cx: float, cy: float, r: float, fill):
    pts = []
    for i in range(10):
        ang = -math.pi / 2 + i * math.pi / 5
        rad = r if i % 2 == 0 else r * 0.42
        pts.append((cx + rad * math.cos(ang), cy + rad * math.sin(ang)))
    d.polygon(pts, fill=fill)


def draw_city(d: ImageDraw.ImageDraw, cx: float, cy: float, r: float, fill):
    s = r * 1.6
    x0, y0 = cx - s * 0.5, cy - s * 0.45
    bw = s * 0.28
    d.rectangle([x0, y0 + s * 0.3, x0 + bw, y0 + s * 0.9], fill=fill)
    d.rectangle([x0 + bw + 1, y0, x0 + 2 * bw + 1, y0 + s * 0.9], fill=fill)
    d.rectangle([x0 + 2 * bw + 2, y0 + s * 0.45, x0 + s, y0 + s * 0.9], fill=fill)


def draw_landmarks_and_units(
    canvas: Image.Image,
    uv_to_screen: callable,
    provs: dict[int, dict],
    states: dict[int, dict],
    realms: dict[str, dict],
    units: list[dict],
    anchors: dict[int, tuple[float, float]],
    compact: bool = False,
) -> dict[str, tuple[int, int, int, int]]:
    d = ImageDraw.Draw(canvas, "RGBA")
    unit_by_prov: dict[int, list[dict]] = {}
    for u in units:
        unit_by_prov.setdefault(u["province"], []).append(u)

    scale = 0.85 if compact else 1.0
    side = max(20, int(round(20 * scale / 4.0) * 4))
    rects_out: dict[str, tuple[int, int, int, int]] = {}

    for pid, p in provs.items():
        tags = p.get("tags", [])
        icons = [t for t in ("capital", "metropolis") if t in tags]
        if not icons or pid not in anchors:
            continue
        sx, sy = uv_to_screen(anchors[pid])
        has_u = pid in unit_by_prov
        ch = int(round(24 * scale))
        drop = (ch * 0.5 + 4 + side * 0.5) if has_u else 0.0
        owner_tag = states[p["state_id"]]["owner"]
        col = tuple(realms[owner_tag]["color"])
        for idx, tag_name in enumerate(icons):
            cx = sx + (idx - (len(icons) - 1) * 0.5) * (side + 4)
            cy = sy + drop
            x0, y0 = int(round(cx - side / 2)), int(round(cy - side / 2))
            x1, y1 = x0 + side, y0 + side
            d.rectangle([x0 + 2, y0 + 2, x1 + 2, y1 + 2], fill=C_CTR_SHADOW)
            d.rectangle([x0, y0, x1, y1], fill=C_SURFACE, outline=C_BORDER, width=2)
            d.rectangle([x0 + 2, y1 - 6, x1 - 2, y1 - 2], fill=col)
            if tag_name == "capital":
                draw_star(d, (x0 + x1) / 2, (y0 + y1 - 4) / 2, side * 0.28, C_TEXT_PRI)
                if owner_tag == "EJP":
                    rects_out["ejp_capital"] = (x0, y0, x1, y1)
            else:
                draw_city(d, (x0 + x1) / 2, (y0 + y1 - 4) / 2, side * 0.28, C_TEXT_PRI)

    font_cnt = load_font(12, "Bold")
    for pid, ulist in sorted(unit_by_prov.items()):
        if pid not in anchors:
            continue
        sx, sy = uv_to_screen(anchors[pid])
        multi = len(ulist) > 1
        cw = int(round((48 if multi else 36) * scale))
        ch = int(round(24 * scale))
        x0, y0 = int(round(sx - cw / 2)), int(round(sy - ch / 2))
        x1, y1 = x0 + cw, y0 + ch
        owner_tag = ulist[0]["owner"]
        col = tuple(realms[owner_tag]["color"])

        d.rectangle([x0 + 2, y0 + 2, x1 + 2, y1 + 2], fill=C_CTR_SHADOW)
        d.rectangle([x0, y0, x1, y1], fill=C_SURFACE, outline=C_BORDER, width=2)
        d.rectangle([x0 + 2, y0 + 2, x0 + 5, y1 - 2], fill=(0x1E, 0x8E, 0x4A))
        nx0 = x0 + 7
        nx1 = (x1 - 14) if multi else (x1 - 3)
        ny0, ny1 = y0 + 4, y1 - 4
        d.rectangle([nx0, ny0, nx1, ny1], fill=col, outline=C_BORDER, width=1)
        d.line([nx0, ny0, nx1, ny1], fill=C_SURFACE, width=1)
        d.line([nx0, ny1, nx1, ny0], fill=C_SURFACE, width=1)
        if multi:
            d.text((nx1 + 3, y0 + (ch - 14) // 2), str(len(ulist)), font=font_cnt, fill=C_TEXT_PRI)
        if owner_tag == "EJP" and pid == 13:
            rects_out["ejp_unit"] = (x0, y0, x1, y1)

    return rects_out


def draw_panel_box(d: ImageDraw.ImageDraw, rect: tuple[int, int, int, int], fill=C_SURFACE, border=C_BORDER, bw=2):
    x0, y0, x1, y1 = rect
    d.rectangle([x0 + 3, y0 + 3, x1 + 3, y1 + 3], fill=C_SHADOW)
    d.rectangle([x0, y0, x1, y1], fill=fill, outline=border, width=bw)


def draw_hud(canvas: Image.Image, compact: bool = False) -> dict[str, tuple[int, int, int, int]]:
    d = ImageDraw.Draw(canvas, "RGBA")
    vw, vh = canvas.size
    f_body = load_font(14, "Medium")
    f_small = load_font(12, "Regular")
    f_mono = load_font(14, "Medium")
    hud_rects: dict[str, tuple[int, int, int, int]] = {}

    if not compact:
        draw_panel_box(d, (0, 0, 72, 72))
        flag_path = PROTO / "gfx" / "flags" / "EJP.png"
        if flag_path.is_file():
            fl = Image.open(flag_path).convert("RGBA").resize((64, 44), Image.BILINEAR)
            canvas.alpha_composite(fl, (4, 14))
        tl_x = 76
    else:
        tl_x = 0

    row1 = [
        ("supply", "物資 80.0 +4.1", 120 if not compact else 108, C_POSITIVE),
        ("victory", "30.2%/90% 残900日" if not compact else "30.2%/90%", 156 if not compact else 92, C_TEXT_PRI),
        ("units", "部隊 4", 72 if not compact else 64, C_TEXT_PRI),
        ("battles", "戦闘 0", 72 if not compact else 64, C_TEXT_SEC),
    ]
    cx = tl_x
    total_r1 = sum(c[2] for c in row1)
    draw_panel_box(d, (tl_x, 0, tl_x + total_r1, 36))
    for key, txt, cw, col in row1:
        r = (cx, 0, cx + cw, 36)
        hud_rects[key] = r
        if cx > tl_x:
            d.line([cx, 2, cx, 34], fill=C_BORDER, width=1)
        d.text((cx + 8, 9), txt, font=f_body if not compact else f_small, fill=col)
        cx += cw

    row2 = [
        ("nation", "東日本連邦", 112 if not compact else 96),
        ("diplomacy", "外交", 64 if not compact else 56),
        ("decisions", "政策", 64 if not compact else 56),
        ("log", "履歴", 64 if not compact else 56),
    ]
    cx = tl_x
    total_r2 = sum(c[2] for c in row2)
    draw_panel_box(d, (tl_x, 36, tl_x + total_r2, 72))
    for key, txt, cw in row2:
        r = (cx, 36, cx + cw, 72)
        hud_rects[key] = r
        if cx > tl_x:
            d.line([cx, 38, cx, 70], fill=C_BORDER, width=1)
        if key == "nation" and compact:
            d.rectangle([cx + 6, 46, cx + 18, 58], fill=(68, 122, 188), outline=C_BORDER, width=1)
            d.text((cx + 22, 46), txt, font=f_small, fill=C_TEXT_PRI)
        else:
            d.text((cx + 12, 45), txt, font=f_body if not compact else f_small, fill=C_TEXT_PRI)
        cx += cw

    # Top-Right Cluster (216x72)
    trx = vw - 216
    draw_panel_box(d, (trx, 0, vw, 72))
    d.rectangle([trx + 2, 2, vw - 36, 35], fill=C_HEADER_BG)
    # Geometric Pause bars (no Unicode tofu!)
    d.rectangle([trx + 14, 13, trx + 17, 23], fill=C_HEADER_FG)
    d.rectangle([trx + 20, 13, trx + 23, 23], fill=C_HEADER_FG)
    d.text((trx + 30, 9), "1936-01-01 00:00", font=f_mono, fill=C_HEADER_FG)
    d.line([vw - 36, 2, vw - 36, 36], fill=C_BORDER, width=1)
    hx = vw - 26
    for hy in (12, 18, 24):
        d.line([hx, hy, hx + 16, hy], fill=C_TEXT_PRI, width=2)
    hud_rects["menu"] = (vw - 36, 0, vw, 36)

    d.line([trx + 2, 36, vw - 2, 36], fill=C_BORDER, width=1)
    d.polygon([(trx + 20, 47), (trx + 20, 61), (trx + 32, 54)], fill=C_TEXT_PRI)
    hud_rects["play"] = (trx, 36, trx + 56, 72)
    sx = trx + 56
    for sp in range(1, 6):
        d.line([sx, 36, sx, 70], fill=C_BORDER, width=1)
        if sp <= 3:
            d.rectangle([sx + 1, 37, sx + 31, 70], fill=C_SPEED_BG)
            fg = C_HEADER_FG
        else:
            fg = C_TEXT_PRI
        d.text((sx + 12, 45), str(sp), font=f_mono, fill=fg)
        sx += 32

    # Bottom-Right Map Mode 4 Tiles
    mm_w = 200
    mm_h = 48
    mmx = vw - mm_w
    mmy = vh - mm_h
    draw_panel_box(d, (mmx, mmy, vw, vh))
    tiles = ["国家", "地方", "県", "全体"]
    for i, lbl in enumerate(tiles):
        tx0 = mmx + 4 + i * 48
        ty0 = mmy + 2
        tx1, ty1 = tx0 + 48, vh - 2
        active = i == 0
        if active:
            d.rectangle([tx0, ty0, tx1, ty1], fill=C_HEADER_BG)
        if i > 0:
            d.line([tx0, ty0, tx0, ty1], fill=C_BORDER, width=1)
        fg = C_HEADER_FG if active else C_TEXT_PRI
        icx, icy = (tx0 + tx1) // 2, ty0 + 14
        if i == 0:
            d.rectangle([icx - 7, icy - 5, icx + 7, icy + 5], outline=fg, width=2)
            d.line([icx, icy - 5, icx, icy + 5], fill=fg, width=1)
        elif i == 1:
            d.rectangle([icx - 6, icy - 6, icx - 1, icy - 1], fill=fg)
            d.rectangle([icx + 1, icy - 6, icx + 6, icy - 1], fill=fg)
            d.rectangle([icx - 6, icy + 1, icx - 1, icy + 6], fill=fg)
            d.rectangle([icx + 1, icy + 1, icx + 6, icy + 6], fill=fg)
        elif i == 2:
            d.polygon([(icx, icy - 6), (icx - 7, icy + 6), (icx + 7, icy + 6)], outline=fg, width=2)
        else:
            d.rectangle([icx - 6, icy - 6, icx + 6, icy + 6], outline=fg, width=1)
            d.line([icx - 8, icy, icx + 8, icy], fill=fg, width=1)
            d.line([icx, icy - 8, icx, icy + 8], fill=fg, width=1)
        bb = d.textbbox((0, 0), lbl, font=f_small)
        d.text((icx - (bb[2] - bb[0]) // 2, ty0 + 26), lbl, font=f_small, fill=fg)

    return hud_rects


def draw_focus_ring(canvas: Image.Image, rect: tuple[int, int, int, int]):
    d = ImageDraw.Draw(canvas, "RGBA")
    x0, y0, x1, y1 = rect
    d.rectangle([x0 - 5, y0 - 5, x1 + 5, y1 + 5], outline=C_SURFACE + (235,), width=2)
    d.rectangle([x0 - 3, y0 - 3, x1 + 3, y1 + 3], outline=C_ACCENT + (255,), width=3)


GUIDE_CARDS = [
    {
        "step": 1,
        "title": "部隊を動かす",
        "rule": "自軍の部隊を選び、隣の県へ進軍します。",
        "pc_op": "左クリックで選択 → 右クリックで移動\nShift+ドラッグで範囲選択",
        "touch_op": "タップで選択 →「移動先を選ぶ」で進軍\n長押しドラッグで範囲選択",
        "note_pc": "右上の ▶ で時間を進めます。",
        "note_touch": "右上の ▶ で時間を進めます。",
    },
    {
        "step": 2,
        "title": "首都・大都市と編成",
        "rule": "★首都・大都市は収入増。\n首都を奪われると全軍が弱体化します。",
        "pc_op": "自国の県をクリック →「部隊編成」\n（物資を消費して新部隊を配置）",
        "touch_op": "自国の県をタップ →「部隊編成」\n（物資を消費して新部隊を配置）",
        "note_pc": "物資・要所の内訳はクリックで確認可。",
        "note_touch": "物資・要所の内訳はタップで確認可。",
    },
    {
        "step": 3,
        "title": "講和と領土の確定",
        "rule": "占領地で講和すると、占領中の県が\n自国領になります（首都は割譲不可）。",
        "pc_op": "左上の「外交」をクリック → 講和を提案",
        "touch_op": "左上の「外交」をタップ → 講和を提案",
        "note_pc": "受諾見込み〇/×を事前確認可。講和後は停戦。",
        "note_touch": "受諾見込み〇/×を事前確認可。講和後は停戦。",
    },
]


def wrap_jp(draw: ImageDraw.ImageDraw, text: str, font: ImageFont.FreeTypeFont, max_w: int) -> list[str]:
    out = []
    for para in text.split("\n"):
        cur = ""
        for ch in para:
            bb = draw.textbbox((0, 0), cur + ch, font=font)
            if bb[2] - bb[0] > max_w and cur:
                out.append(cur)
                cur = ch
            else:
                cur += ch
        if cur:
            out.append(cur)
    return out


def draw_guide_card(
    canvas: Image.Image,
    step_idx: int,
    touch: bool,
    compact: bool,
    origin: tuple[int, int] | None = None,
) -> tuple[int, int, int, int]:
    d = ImageDraw.Draw(canvas, "RGBA")
    vw, vh = canvas.size
    card = GUIDE_CARDS[step_idx]
    w = 304 if compact else 360
    f_head = load_font(16, "Bold")
    f_body = load_font(14, "Medium")
    f_small = load_font(12, "Regular")
    f_btn = load_font(14, "Medium")

    pad_x = 16
    inner_w = w - pad_x * 2
    rule_lines = wrap_jp(d, card["rule"], f_body, inner_w)
    op_text = card["touch_op"] if touch else card["pc_op"]
    op_lines = wrap_jp(d, op_text, f_small, inner_w - 16)
    note_text = card["note_touch"] if touch else card["note_pc"]
    note_lines = wrap_jp(d, note_text, f_small, inner_w)

    head_h = 32
    rule_h = len(rule_lines) * 20
    op_box_h = len(op_lines) * 16 + 16
    note_h = len(note_lines) * 16
    foot_h = 48
    body_h = 12 + rule_h + 8 + op_box_h + 8 + note_h + 12
    total_h = int(math.ceil((head_h + body_h + foot_h) / 4.0) * 4)

    if origin is None:
        x0 = vw - 16 - w
        y0 = 80 if compact else 88
    else:
        x0, y0 = origin
    x1, y1 = x0 + w, y0 + total_h

    draw_panel_box(d, (x0, y0, x1, y1))

    # Header bar (32px)
    d.rectangle([x0 + 2, y0 + 2, x1 - 2, y0 + head_h], fill=C_HEADER_BG)
    d.text((x0 + 12, y0 + 6), f"{card['title']}", font=f_head, fill=C_HEADER_FG)
    step_str = f"{card['step']}/3"
    bb = d.textbbox((0, 0), step_str, font=f_small)
    d.text((x1 - 32 - 8 - (bb[2] - bb[0]), y0 + 10), step_str, font=f_small, fill=C_HEADER_MUTED)
    d.line([x1 - 32, y0 + 2, x1 - 32, y0 + head_h], fill=C_HEADER_MUTED, width=1)
    cx, cy = x1 - 16, y0 + 16
    d.line([cx - 5, cy - 5, cx + 5, cy + 5], fill=C_HEADER_FG, width=2)
    d.line([cx + 5, cy - 5, cx - 5, cy + 5], fill=C_HEADER_FG, width=2)

    # Progress 3-bar strip (4px, strict theme.rs tokens — no gray fill)
    seg_w = (w - 4) / 3.0
    for i in range(3):
        sx0 = int(round(x0 + 2 + i * seg_w))
        sx1 = int(round(x0 + 2 + (i + 1) * seg_w)) - (2 if i < 2 else 0)
        if i <= step_idx:
            d.rectangle([sx0, y0 + head_h, sx1, y0 + head_h + 4], fill=C_ACCENT)
        else:
            d.rectangle([sx0, y0 + head_h, sx1, y0 + head_h + 4], fill=C_SURFACE)
            d.line([sx0, y0 + head_h + 3, sx1, y0 + head_h + 3], fill=C_BORDER, width=1)

    cy = y0 + head_h + 12
    for ln in rule_lines:
        d.text((x0 + pad_x, cy), ln, font=f_body, fill=C_TEXT_PRI)
        cy += 20
    cy += 8

    bx0, by0, bx1, by1 = x0 + pad_x, cy, x1 - pad_x, cy + op_box_h
    d.rectangle([bx0, by0, bx1, by1], fill=C_SURFACE, outline=C_BORDER, width=1)
    d.rectangle([bx0, by0, bx0 + 4, by1], fill=C_ACCENT)
    oy = by0 + 8
    for ln in op_lines:
        d.text((bx0 + 12, oy), ln, font=f_small, fill=C_TEXT_PRI)
        oy += 16
    cy = by1 + 8

    for ln in note_lines:
        d.text((x0 + pad_x, cy), ln, font=f_small, fill=C_TEXT_SEC)
        cy += 16

    fy0 = y1 - foot_h
    d.line([x0 + 2, fy0, x1 - 2, fy0], fill=C_BORDER, width=1)
    btn_y0, btn_y1 = fy0 + 6, y1 - 6

    sx0, sx1 = x0 + 12, x0 + 12 + 84
    d.rectangle([sx0, btn_y0, sx1, btn_y1], fill=C_SURFACE, outline=C_BORDER, width=2)
    bb = d.textbbox((0, 0), "スキップ", font=f_btn)
    d.text(((sx0 + sx1 - (bb[2] - bb[0])) // 2, btn_y0 + 8), "スキップ", font=f_btn, fill=C_TEXT_PRI)

    next_lbl = "始める" if step_idx == 2 else "次へ"
    nx1 = x1 - 12
    nx0 = nx1 - 92
    d.rectangle([nx0, btn_y0, nx1, btn_y1], fill=C_HEADER_BG, outline=C_BORDER, width=2)
    bb = d.textbbox((0, 0), next_lbl, font=f_btn)
    d.text(((nx0 + nx1 - (bb[2] - bb[0])) // 2, btn_y0 + 8), next_lbl, font=f_btn, fill=C_HEADER_FG)

    if step_idx > 0:
        bx1 = nx0 - 8
        bx0 = bx1 - 64
        d.rectangle([bx0, btn_y0, bx1, btn_y1], fill=C_SURFACE, outline=C_BORDER, width=2)
        bb = d.textbbox((0, 0), "戻る", font=f_btn)
        d.text(((bx0 + bx1 - (bb[2] - bb[0])) // 2, btn_y0 + 8), "戻る", font=f_btn, fill=C_TEXT_PRI)

    return (x0, y0, x1, y1)


def render_labels_on_viewport(
    canvas: Image.Image,
    labels: list[CountryLabel],
    uv_to_screen: callable,
    span_v: float,
    vh: int,
    zoom: float,
    compact: bool,
    style: str = "ink_dark",
):
    if zoom >= 4.2:
        return
    fade = 1.0 if zoom <= 2.2 else max(0.0, 1.0 - (zoom - 2.2) / 2.0)
    max_px = 28.0 if compact else 48.0
    for lbl in labels:
        raw_px = lbl.uv_height / span_v * vh
        if raw_px < 12.0:
            continue
        font_px = min(raw_px, max_px)
        pos = uv_to_screen(lbl.center_uv)
        draw_rotated_country_label(canvas, lbl.name, pos, lbl.angle_rad, font_px, fade=fade, style=style)


def render_share_card(
    src_img: Image.Image,
    rgb_to_pid: dict,
    provs: dict,
    states: dict,
    realms: dict,
    pid_grid: list,
    gw: int,
    gh: int,
) -> Image.Image:
    pid_to_realm = {pid: states[p["state_id"]]["owner"] for pid, p in provs.items()}
    ejp_gains = [15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 29, 30, 48, 50]
    for pid in ejp_gains:
        pid_to_realm[pid] = "EJP"
    for pid in [35, 38, 39]:
        pid_to_realm[pid] = "KYU"

    labels = compute_country_labels(pid_grid, gw, gh, pid_to_realm, realms)
    pol_map = render_political_base(src_img, rgb_to_pid, pid_to_realm, realms, out_size=(1024, 1024))

    mw, mh = pol_map.size
    mpx = pol_map.load()
    min_x, max_x, min_y, max_y = mw, 0, mh, 0
    for y in range(mh):
        for x in range(mw):
            if mpx[x, y] != C_MAP_BG:
                if x < min_x: min_x = x
                if x > max_x: max_x = x
                if y < min_y: min_y = y
                if y > max_y: max_y = y
    pad_x = max(4, (max_x - min_x + 1) * 7 // 100)
    pad_y = max(4, (max_y - min_y + 1) * 7 // 100)
    x0 = max(0, min_x - pad_x)
    x1 = min(mw - 1, max_x + pad_x)
    y0 = max(0, min_y - pad_y)
    y1 = min(mh - 1, max_y + pad_y)
    cropped = pol_map.crop((x0, y0, x1 + 1, y1 + 1))

    card = Image.new("RGBA", (1200, 630), C_SURFACE + (255,))
    d = ImageDraw.Draw(card, "RGBA")

    d.rectangle([0, 0, 1200, 112], fill=C_POSITIVE)
    flag_path = PROTO / "gfx" / "flags" / "EJP.png"
    tx = 36
    if flag_path.is_file():
        fl = Image.open(flag_path).convert("RGBA").resize((54, 36), Image.BILINEAR)
        card.alpha_composite(fl, (tx, 24))
        d.rectangle([tx, 24, tx + 54, 60], outline=C_BORDER, width=2)
        tx += 70
    d.text((tx, 20), "勝利", font=load_font(36, "Bold"), fill=C_HEADER_FG)
    sc_txt = "試作シナリオ"
    f20 = load_font(20, "Medium")
    bb = d.textbbox((0, 0), sc_txt, font=f20)
    d.text((1164 - (bb[2] - bb[0]), 30), sc_txt, font=f20, fill=C_HEADER_FG)
    d.text((36, 74), "東日本連邦が支配率 71.7% を達成し勝利しました", font=f20, fill=C_HEADER_FG)

    map_x, map_y, map_w, map_h = 36, 136, 640, 400
    d.rectangle([map_x, map_y, map_x + map_w, map_y + map_h], fill=(142, 164, 184))
    scale = min((map_w - 8) / cropped.width, (map_h - 8) / cropped.height)
    dw = int(round(cropped.width * scale))
    dh = int(round(cropped.height * scale))
    dx = map_x + (map_w - dw) // 2
    dy = map_y + (map_h - dh) // 2
    card.alpha_composite(cropped.resize((dw, dh), Image.BILINEAR).convert("RGBA"), (dx, dy))

    crop_u0, crop_v0 = x0 / mw, y0 / mh
    crop_su, crop_sv = (x1 - x0 + 1) / mw, (y1 - y0 + 1) / mh
    for lbl in labels:
        lx = dx + (lbl.center_uv[0] - crop_u0) / crop_su * dw
        ly = dy + (lbl.center_uv[1] - crop_v0) / crop_sv * dh
        # Share card map has no units, so scale 1.50x (show surviving realms >= 10% land at min 12px, max 34px)
        raw_px = (lbl.uv_height / crop_sv) * dh * 1.50
        if raw_px < 7.5:
            continue
        font_px = min(max(raw_px, 12.0), 34.0)
        draw_rotated_country_label(card, lbl.name, (lx, ly), lbl.angle_rad, font_px, fade=1.0, style="ink_dark")

    d.rectangle([map_x, map_y, map_x + map_w, map_y + map_h], outline=C_BORDER, width=2)
    d.text((map_x, map_y + map_h + 12), "最終勢力図 · 1937-04-18（勝利・473 日）", font=load_font(18, "Medium"), fill=(0x4A, 0x52, 0x63))

    lx, ly, lw = 708, 136, 456
    d.text((lx, ly), "勢力順位", font=load_font(18, "Bold"), fill=(0x4A, 0x52, 0x63))
    d.rectangle([lx, ly + 28, lx + lw, ly + 30], fill=C_BORDER)
    standings = [
        ("東日本連邦 ★", (68, 122, 188), "71.7%", 0.717, True),
        ("九州連合", (110, 155, 92), "18.9%", 0.189, False),
        ("西日本連合", (198, 88, 76), "9.4%", 0.094, False),
        ("中日本同盟", (214, 152, 56), "0.0%", 0.0, False),
    ]
    ry = ly + 48
    f22b = load_font(22, "Bold")
    f22 = load_font(22, "Medium")
    f20m = load_font(20, "Medium")
    for name, col, pct, frac, is_p in standings:
        d.rectangle([lx, ry + 4, lx + 18, ry + 22], fill=col, outline=C_BORDER, width=2)
        d.text((lx + 28, ry - 2), name, font=f22b if is_p else f22, fill=C_TEXT_PRI)
        bb = d.textbbox((0, 0), pct, font=f20m)
        d.text((lx + lw - (bb[2] - bb[0]), ry), pct, font=f20m, fill=C_TEXT_PRI)
        by = ry + 34
        d.rectangle([lx, by, lx + lw, by + 10], fill=(0xE6, 0xE6, 0xE6))
        if frac > 0:
            d.rectangle([lx, by, lx + max(4, int(lw * frac)), by + 10], fill=col)
        ry += 72

    d.rectangle([0, 576, 1200, 577], fill=(0xD0, 0xD0, 0xD0))
    d.text((36, 592), "https://nyenuwai-2nd.github.io/GrandStrategyEngine/", font=load_font(18, "Regular"), fill=(0x4A, 0x52, 0x63))
    ht = "#GrandStrategyEngine"
    f18b = load_font(18, "Bold")
    bb = d.textbbox((0, 0), ht, font=f18b)
    d.text((1164 - (bb[2] - bb[0]), 592), ht, font=f18b, fill=C_TEXT_PRI)
    d.rectangle([2, 2, 1197, 627], outline=C_BORDER, width=4)
    return card


def main():
    provs, states, realms, units, rgb_to_pid = load_prototype_data()
    src_img = Image.open(PROTO / "map" / "japan_provinces.png").convert("RGB")
    pid_grid, gw, gh = build_grid(src_img, rgb_to_pid, stride=8)
    anchors = compute_province_anchors(pid_grid, gw, gh)

    pid_to_realm = {pid: states[p["state_id"]]["owner"] for pid, p in provs.items()}
    labels = compute_country_labels(pid_grid, gw, gh, pid_to_realm, realms)

    print("Computed labels (1 per realm, area-driven):")
    for l in labels:
        print(f"  {l.tag} ({l.name}): uv=({l.center_uv[0]:.3f},{l.center_uv[1]:.3f}), angle={math.degrees(l.angle_rad):.1f}deg, uv_h={l.uv_height:.4f}")

    pol_map = render_political_base(src_img, rgb_to_pid, pid_to_realm, realms, out_size=(1024, 1024))

    # 1. 1920x1200 PC Overview (zoom=1.35 centered on Japan) + Guide Card 1/3 (PC)
    c1920, uv_s, span_v = project_map_to_viewport(pol_map, (1920, 1200), center_uv=(0.51, 0.44), zoom=1.35)
    render_labels_on_viewport(c1920, labels, uv_s, span_v, 1200, zoom=1.35, compact=False, style="ink_dark")
    map_rects = draw_landmarks_and_units(c1920, uv_s, provs, states, realms, units, anchors, compact=False)
    draw_hud(c1920, compact=False)
    if "ejp_unit" in map_rects:
        draw_focus_ring(c1920, map_rects["ejp_unit"])
    draw_guide_card(c1920, step_idx=0, touch=False, compact=False)
    c1920.convert("RGB").save(OUT_DIR / "m5c_1920x1200_overview.png")

    # 2. 844x390 Mobile landscape (Cards 1, 2, 3 — Touch wording)
    # Card 1 & 3 at overview zoom=1.12; Card 2 at playable mid-zoom=1.80 focused on Kanto/Chubu (shows labels + ★ + city clearly!)
    configs_844 = [
        (0, "ejp_unit", (0.50, 0.45), 1.12),
        (1, "supply", (0.63, 0.47), 1.65),
        (2, "diplomacy", (0.50, 0.45), 1.12),
    ]
    for idx, focus_key, ctr, zm in configs_844:
        c844, uv_s, span_v = project_map_to_viewport(pol_map, (844, 390), center_uv=ctr, zoom=zm)
        render_labels_on_viewport(c844, labels, uv_s, span_v, 390, zoom=zm, compact=True, style="ink_dark")
        m_rects = draw_landmarks_and_units(c844, uv_s, provs, states, realms, units, anchors, compact=True)
        h_rects = draw_hud(c844, compact=True)
        if focus_key in m_rects:
            draw_focus_ring(c844, m_rects[focus_key])
        elif focus_key in h_rects:
            draw_focus_ring(c844, h_rects[focus_key])
        if idx == 1 and "ejp_capital" in m_rects:
            draw_focus_ring(c844, m_rects["ejp_capital"])
        draw_guide_card(c844, step_idx=idx, touch=True, compact=True)
        c844.convert("RGB").save(OUT_DIR / f"m5c_844x390_card{idx + 1}.png")

    # 3. 1200x630 Share Card
    share_img = render_share_card(src_img, rgb_to_pid, provs, states, realms, pid_grid, gw, gh)
    share_img.convert("RGB").save(OUT_DIR / "m5c_share_card_1200x630.png")

    # 4. Label Style & Zoom-Fade Comparison Sheet (3 crisp panels at playable zooms)
    comp = Image.new("RGBA", (1200, 620), C_SURFACE + (255,))
    cd = ImageDraw.Draw(comp, "RGBA")
    variants = [
        ("採用: 暗インク+白ハロー (zoom 2.0 / 透過100%)", "ink_dark", (0.50, 0.48), 2.0),
        ("採用: ズームイン時自動フェード (zoom 3.3 / 45%)", "ink_dark", (0.56, 0.48), 3.3),
        ("不採用: 白文字+黒ハロー（部隊カードと競合）", "white_fill", (0.50, 0.48), 2.0),
    ]
    for i, (title, st, ctr, zm) in enumerate(variants):
        panel, uv_s, sp_v = project_map_to_viewport(pol_map, (384, 540), center_uv=ctr, zoom=zm)
        render_labels_on_viewport(panel, labels, uv_s, sp_v, 540, zoom=zm, compact=False, style=st)
        draw_landmarks_and_units(panel, uv_s, provs, states, realms, units, anchors, compact=False)
        px0 = 12 + i * 396
        comp.alpha_composite(panel, (px0, 48))
        cd.rectangle([px0, 48, px0 + 384, 588], outline=C_BORDER, width=2)
        cd.rectangle([px0, 12, px0 + 384, 48], fill=C_HEADER_BG if i < 2 else C_SURFACE, outline=C_BORDER, width=2)
        cd.text((px0 + 10, 22), title, font=load_font(14, "Bold"), fill=C_HEADER_FG if i < 2 else C_TEXT_PRI)
    comp.convert("RGB").save(OUT_DIR / "m5c_label_style_comparison.png")

    print("Rendered refined mockups to", OUT_DIR)


if __name__ == "__main__":
    main()
