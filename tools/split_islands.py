#!/usr/bin/env python3
"""Split outlying islands of the Japan prototype map into their own provinces.

Recolours the main body of each island listed in ``ISLANDS`` from its parent
province colour to a new unique RGB in ``assets/prototype/map/japan_provinces.png``.

For every island the script finds the 4-connected components of the parent
colour, keeps those that lie entirely inside the given bounding box and have at
least ``min_px`` pixels (tiny islets stay with the parent), and paints them with
the new colour. No other pixel is touched.

The script is idempotent: once an island has been recoloured, the parent colour
no longer has a qualifying component inside its box, so a rerun changes nothing.
It refuses to write if a target colour already exists outside its box.

Usage:
    python tools/split_islands.py            # apply (writes the PNG if needed)
    python tools/split_islands.py --check    # report only, exit 1 if changes are pending
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
MAP = ROOT / "assets" / "prototype" / "map" / "japan_provinces.png"

# (name, parent rgb, new rgb, bbox (x0, y0, x1, y1) inclusive, min_px)
ISLANDS = [
    # 佐渡島 (parent 新潟県 #15)
    ("佐渡島", (27, 194, 41), (40, 150, 96), (1140, 776, 1192, 848), 200),
    # 対馬 (parent 長崎県 #42): two components (上島・下島) at this resolution
    ("対馬", (27, 33, 194), (78, 86, 214), (425, 1130, 470, 1210), 150),
    # 淡路島 (parent 兵庫県 #28)
    ("淡路島", (84, 230, 64), (132, 206, 92), (860, 1145, 905, 1198), 200),
    # 奄美大島 (pixels drawn with 沖縄県 #47 colour on the source map)
    ("奄美大島", (103, 176, 230), (150, 206, 244), (425, 1744, 482, 1793), 200),
]


def components(px, w, h, colour, bbox):
    """4-connected components of `colour` that touch `bbox` (each a list of (x, y))."""
    x0, y0, x1, y1 = bbox
    seen = set()
    out = []
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            if (x, y) in seen or px[x, y] != colour:
                continue
            stack = [(x, y)]
            seen.add((x, y))
            comp = []
            while stack:
                a, b = stack.pop()
                comp.append((a, b))
                for u, v in ((a + 1, b), (a - 1, b), (a, b + 1), (a, b - 1)):
                    if 0 <= u < w and 0 <= v < h and (u, v) not in seen and px[u, v] == colour:
                        seen.add((u, v))
                        stack.append((u, v))
            out.append(comp)
    return out


def inside(comp, bbox):
    x0, y0, x1, y1 = bbox
    return all(x0 <= x <= x1 and y0 <= y <= y1 for x, y in comp)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--check", action="store_true", help="report only; exit 1 if changes are pending")
    args = ap.parse_args()

    im = Image.open(MAP).convert("RGB")
    w, h = im.size
    px = im.load()
    present = {c for _, c in im.getcolors(maxcolors=1 << 16)}
    pending = 0
    for name, parent, new, bbox, min_px in ISLANDS:
        if new in present:
            # Already split (or a clash): the new colour must live only inside the box.
            outside = [
                (x, y)
                for y in range(h)
                for x in range(w)
                if px[x, y] == new and not (bbox[0] <= x <= bbox[2] and bbox[1] <= y <= bbox[3])
            ]
            if outside:
                print(f"error: {name}: colour {new} already used outside its box", file=sys.stderr)
                return 2
        comps = [c for c in components(px, w, h, parent, bbox) if len(c) >= min_px and inside(c, bbox)]
        n = sum(len(c) for c in comps)
        if not comps:
            print(f"{name}: up to date")
            continue
        pending += 1
        print(f"{name}: {len(comps)} component(s), {n} px {parent} -> {new}")
        if not args.check:
            for comp in comps:
                for xy in comp:
                    px[xy] = new
    if pending and not args.check:
        im.save(MAP, optimize=True)
        print(f"wrote {MAP.relative_to(ROOT)}")
    return 1 if (pending and args.check) else 0


if __name__ == "__main__":
    sys.exit(main())
