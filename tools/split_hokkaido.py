#!/usr/bin/env python3
"""Split 北海道 of the Japan prototype map into 道南・道央・道東.

Follows the 三県時代 (1882-1886: 函館県・札幌県・根室県) loosely, with clean
borders on recognisable geography instead of the exact historical lines:

* 道南 (id 52): the 渡島半島, cut at its neck from 寿都湾 to the top of 内浦湾
  (長万部).
* 道央 (id 1, keeps the old 北海道 colour and id so existing references stay
  valid): everything between the two lines (石狩平野, 上川, 宗谷, 胆振, 日高 ...).
* 道東 (id 53): east of a line along the 日高山脈 ridge from just north of
  襟裳岬 to 狩勝峠, then over 石北峠 / 北見山地 to the Okhotsk coast west of 紋別.

How it works: every pixel that currently has one of the three colours counts as
北海道. The cut lines are rasterised (8-connected) as barriers, each region is
4-connected flood-filled from a seed city, barrier pixels go to 道央, and
pixels no fill reached (offshore islets such as 利尻・礼文・奥尻) go to the region
of the nearest filled pixel. Pixels of any other colour are never touched.

The target is computed from the union of the three colours, so the script is
idempotent: a rerun on an already split map changes nothing.

Usage:
    python tools/split_hokkaido.py            # apply (writes the PNG if needed)
    python tools/split_hokkaido.py --check    # report only, exit 1 if changes are pending
"""

from __future__ import annotations

import argparse
import sys
from collections import deque
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
MAP = ROOT / "assets" / "prototype" / "map" / "japan_provinces.png"

DOO = (230, 64, 64)  # 道央 (id 1) — the original 北海道 colour
DONAN = (200, 72, 110)  # 道南 (id 52)
DOTO = (236, 128, 72)  # 道東 (id 53)
REGIONS = [DOO, DONAN, DOTO]
BBOX = (1230, 60, 1780, 500)  # x0, y0, x1, y1 (exclusive) around 北海道

# Seeds (map pixels): 札幌, 函館, 北見と釧路の間.
SEEDS = {DOO: (1399, 321), DONAN: (1350, 448), DOTO: (1620, 290)}

# Cut lines in map pixels; each starts and ends in the sea.
CUTS = [
    # 渡島半島の付け根: 寿都湾 -> 内浦湾の奥 (長万部)
    [(1316, 349), (1333, 372)],
    # 襟裳岬の北 -> 日高山脈 -> 狩勝峠 -> 石北峠 -> 北見山地 -> 紋別の西
    [(1570, 395), (1560, 392), (1514, 329), (1510, 312), (1538, 268), (1548, 220), (1553, 188), (1556, 175)],
]


def line(p, q):
    """8-connected Bresenham line from p to q (inclusive)."""
    (x0, y0), (x1, y1) = p, q
    dx, dy = abs(x1 - x0), -abs(y1 - y0)
    sx, sy = (1 if x0 < x1 else -1), (1 if y0 < y1 else -1)
    err = dx + dy
    out = []
    while True:
        out.append((x0, y0))
        if (x0, y0) == (x1, y1):
            return out
        e2 = 2 * err
        if e2 >= dy:
            err += dy
            x0 += sx
        if e2 <= dx:
            err += dx
            y0 += sy


def target(px):
    """Desired colour of every 北海道 pixel: {(x, y): rgb}."""
    x0, y0, x1, y1 = BBOX
    land = {(x, y) for y in range(y0, y1) for x in range(x0, x1) if px[x, y] in REGIONS}
    barrier = {xy for cut in CUTS for a, b in zip(cut, cut[1:]) for xy in line(a, b)} & land

    out = {}
    for colour, seed in SEEDS.items():
        if seed not in land or seed in barrier:
            raise SystemExit(f"error: seed {seed} is not a 北海道 pixel")
        if seed in out:
            raise SystemExit(f"error: seed {seed} reached by another region; cut lines leak")
        q = deque([seed])
        out[seed] = colour
        while q:
            x, y = q.popleft()
            for n in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)):
                if n in land and n not in barrier and n not in out:
                    out[n] = colour
                    q.append(n)
    for xy in barrier:
        out[xy] = DOO

    # Islets: nearest filled pixel (multi-source BFS over the bbox, ties broken by order).
    rest = land - out.keys()
    if rest:
        dist = dict(out)
        q = deque(sorted(out))
        while q and rest:
            x, y = q.popleft()
            for n in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)):
                if x0 <= n[0] < x1 and y0 <= n[1] < y1 and n not in dist:
                    dist[n] = dist[(x, y)]
                    rest.discard(n)
                    q.append(n)
        out.update({xy: dist[xy] for xy in land - out.keys()})
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--check", action="store_true", help="report only; exit 1 if changes are pending")
    args = ap.parse_args()

    im = Image.open(MAP).convert("RGB")
    w, h = im.size
    px = im.load()
    x0, y0, x1, y1 = BBOX
    for colour in (DONAN, DOTO):
        stray = [(x, y) for y in range(h) for x in range(w) if px[x, y] == colour and not (x0 <= x < x1 and y0 <= y < y1)]
        if stray:
            print(f"error: colour {colour} already used outside 北海道", file=sys.stderr)
            return 2

    want = target(px)
    diff = {xy: c for xy, c in want.items() if px[xy] != c}
    counts = {c: sum(1 for v in want.values() if v == c) for c in REGIONS}
    print("道央 {} px, 道南 {} px, 道東 {} px".format(counts[DOO], counts[DONAN], counts[DOTO]))
    if not diff:
        print("北海道: up to date")
        return 0
    print(f"北海道: {len(diff)} px to recolour")
    if args.check:
        return 1
    for xy, c in diff.items():
        px[xy] = c
    im.save(MAP, optimize=True)
    print(f"wrote {MAP.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
