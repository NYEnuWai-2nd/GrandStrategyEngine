#!/usr/bin/env python3
"""日本・8 地方モード (`assets/japan_regions/`) を生成する。

プロトタイプ (`assets/prototype/`) の地図とデータを元に、8 つの地方がそれぞれ 1 陣営になる
シナリオを作る。プロトタイプのファイルは読むだけで、決して書き換えない。

* 地図: `assets/prototype/map/japan_provinces.png` の北海道 (道央・道南・道東の 3 色) だけを、
  振興局を 2〜3 つずつまとめた 7 つの県に塗り分ける。ほかの 50 県と海は 1 画素も変えない。
  分け方は `tools/split_hokkaido.py` と同じ: 境界線 (8 連結) を壁にして、各県の種 (都市) から
  4 連結で塗り広げ、壁の画素は陸の上でいちばん近い塗られた県へ、どこからも届かない島
  (利尻・礼文・奥尻など) は海を越えていちばん近い塗られた画素の県へ入れる。
* データ: 8 陣営 (1 地方 1 陣営)、8 地方、57 県、海峡 10 本と外洋航路 6 本、初期部隊、勝利条件。
* 旗: 192×128 の幾何学的な旗 8 枚をこのスクリプトの中で描く (外部の画像は使わない)。
* そのほか (出来事・修正値・地形・変数・アイコン・シェーダ) はプロトタイプからそのまま写す。

何度実行しても同じファイルができる (冪等)。

    python tools/make_japan_regions.py            # 生成 (変わったファイルだけ書く)
    python tools/make_japan_regions.py --check    # 検証だけ。生成物が最新でなければ exit 1
    python tools/make_japan_regions.py --preview <dir>   # 北海道の拡大図と航路の図も書く

必要なもの: Python 3 と Pillow。
"""

from __future__ import annotations

import argparse
import io
import json
import sys
from collections import deque
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "assets" / "prototype"
OUT = ROOT / "assets" / "japan_regions"
SRC_MAP = SRC / "map" / "japan_provinces.png"

SEA = (18, 38, 64)

# ---------------------------------------------------------------------------
# 北海道の 7 分割
# ---------------------------------------------------------------------------

BBOX = (1230, 60, 1780, 500)  # x0, y0, x1, y1 (含まない) — 北海道を囲む枠
SRC_HOKKAIDO = {(230, 64, 64), (200, 72, 110), (236, 128, 72)}  # プロトタイプの道央・道南・道東

# id: (日本語名, 英語名, 色, 地形, 勝利点, タグ, 種の画素)
HOKKAIDO = {
    1: ("石狩・後志", "Ishikari-Shiribeshi", (230, 64, 64), "plains", 3, ["capital"], (1399, 321)),
    52: ("渡島・檜山", "Oshima-Hiyama", (200, 72, 110), "mountains", 2, [], (1350, 448)),
    53: ("十勝・釧路・根室", "Tokachi-Kushiro-Nemuro", (236, 128, 72), "plains", 2, [], (1620, 310)),
    54: ("胆振・日高", "Iburi-Hidaka", (60, 200, 220), "plains", 2, [], (1470, 380)),
    55: ("空知・上川", "Sorachi-Kamikawa", (150, 90, 40), "mountains", 2, [], (1480, 270)),
    56: ("宗谷・留萌", "Soya-Rumoi", (250, 156, 150), "plains", 1, [], (1450, 150)),
    57: ("オホーツク", "Okhotsk", (120, 60, 210), "plains", 1, [], (1610, 240)),
}

# 境界の交点 (地図の画素)。
J1 = (1440, 338)  # 石狩 / 胆振 / 空知
J2 = (1428, 262)  # 石狩 / 空知 / 留萌
J3 = (1492, 178)  # 宗谷 / 上川 / オホーツク
J4 = (1536, 270)  # 上川 / オホーツク / 十勝
J5 = (1514, 329)  # 上川 / 十勝 / 日高

# 境界線。両端は海か交点。どれも 8 連結の線として壁になる。
CUTS = [
    # 渡島半島の付け根: 寿都湾 -> 内浦湾の奥 (長万部)。split_hokkaido.py と同じ線
    [(1316, 349), (1333, 372)],
    # 石狩・後志 | 胆振: 内浦湾 (伊達の沖) -> 支笏湖の北 -> 千歳の東
    [(1350, 378), (1385, 352), J1],
    # 石狩 | 空知: 千歳の東 -> 岩見沢の西 -> 浜益の東
    [J1, (1446, 300), J2],
    # 石狩 | 留萌: 浜益と増毛の間で海へ
    [J2, (1405, 258), (1392, 256)],
    # 留萌・宗谷 | 上川: 増毛山地 -> 天塩山地 -> 名寄の北
    [J2, (1452, 225), (1470, 195), J3],
    # 宗谷 | オホーツク: 枝幸と雄武の間で海へ
    [J3, (1515, 160), (1524, 154)],
    # 上川 | オホーツク: 北見山地 -> 石北峠
    [J3, (1522, 200), (1534, 240), J4],
    # 上川 | 十勝: 石北峠 -> 狩勝峠 -> 日高山脈の北端
    [J4, (1510, 312), J5],
    # 上川・空知 | 胆振・日高: 夕張山地の南
    [J5, (1480, 334), J1],
    # 日高 | 十勝: 日高山脈の稜線 -> 襟裳岬の北
    [J5, (1560, 392), (1570, 395)],
    # オホーツク | 十勝・釧路・根室: 石北峠 -> 阿寒 -> 知床半島の付け根 (標津の北)
    [J4, (1590, 272), (1640, 265), (1675, 255), (1708, 252)],
]

# ---------------------------------------------------------------------------
# 陣営・地方・部隊・航路
# ---------------------------------------------------------------------------

# tag: (日本語名, 英語名, 色, 地方の色, 地方 id, 地方名, 英語の地方名, 初期の物資)
REALMS = [
    ("HOK", "北海道連合", "Hokkaido", (64, 132, 204), (104, 160, 222), 1, "北海道", "Hokkaido", 80),
    ("TOH", "東北同盟", "Tohoku", (104, 88, 168), (136, 122, 192), 2, "東北", "Tohoku", 110),
    ("KAN", "関東連邦", "Kanto", (204, 64, 64), (224, 104, 100), 3, "関東", "Kanto", 80),
    ("CHU", "中部連合", "Chubu", (226, 160, 44), (236, 184, 92), 4, "中部", "Chubu", 25),
    ("KIN", "近畿同盟", "Kinki", (164, 72, 150), (188, 112, 176), 5, "近畿", "Kinki", 80),
    ("CHG", "中国連合", "Chugoku", (36, 150, 168), (84, 176, 190), 6, "中国", "Chugoku", 150),
    ("SHK", "四国連合", "Shikoku", (236, 114, 64), (244, 148, 108), 7, "四国", "Shikoku", 65),
    ("KYU", "九州連合", "Kyushu", (104, 158, 74), (138, 182, 110), 8, "九州・沖縄", "Kyushu-Okinawa", 75),
]

# 県 id -> 地方 id (北海道以外はプロトタイプのまま)。首都・大都市のタグはここで付け直す。
CAPITALS = {"HOK": 1, "TOH": 4, "KAN": 13, "CHU": 23, "KIN": 27, "CHG": 34, "SHK": 37, "KYU": 40}
METROPOLES = {14, 26, 28}

# 初期部隊 (陣営, 県)。兵力はすべて 100。部隊数と初期の物資は 256 シードの観測で決めた
# (docs/balance_japan_regions.md)。海に守られた北海道と九州は 1 個、ほかは 2 個。
UNITS = [
    ("HOK", 1),
    ("TOH", 4), ("TOH", 7),
    ("KAN", 13), ("KAN", 10),
    ("CHU", 23), ("CHU", 20),
    ("KIN", 27), ("KIN", 26),
    ("CHG", 34), ("CHG", 35),
    ("SHK", 37), ("SHK", 38),
    ("KYU", 40),
]

# 外洋航路 (プロトタイプの海峡 10 本に足す)。
SEA_ROUTES = [
    (38, 44, 1.5),  # 豊予海峡: 愛媛 <-> 大分
    (30, 36, 1.5),  # 紀伊水道: 和歌山 <-> 徳島
    (39, 45, 1.5),  # 日向灘: 高知 <-> 宮崎
    (12, 54, 1.0),  # 太平洋航路: 千葉 <-> 胆振・日高
    (17, 52, 1.0),  # 日本海航路・北: 石川 <-> 渡島・檜山
    (17, 32, 1.2),  # 日本海航路・西: 石川 <-> 島根
]

# シナリオの規則のうち、プロトタイプから変えるもの。
# 表示名・バージョン・区分・海の色 (`scenario.json` の `display`)。ルールやバランスを変えたら version を上げる
# (上げ方は docs/scenario_quickstart.md)。英語名は loc/en.json に書く。
DISPLAY = {"name": "日本 8 地方", "version": "1.1", "category": "light", "sea_color": [154, 178, 198]}
EN_SCENARIO = {"scenario.name": "Japan 8 Regions", "scenario.short_name": "8 Regions"}

RULE_OVERRIDES = {
    "victory_land_ratio": 0.75,
    "max_days": 1200,
    "diplomacy": {
        "max_allies": 1,
        "break_truce_days": 90,
        "alliance_proposal_days": 30,
        "reject_cooldown_days": 180,
        "coalition_threshold": 0.30,
        "coalition_dissolve_ratio": 0.20,
    },
}

# AI 同盟プロファイル (ai_profiles.default.alliance)。
# 共通の敵と戦い、支配率 40% 以上 (23 県〜) の大国に直面する小国同士 (20% 未満 = 11 県以下) が同盟する
# (隣国同士も可: 40 + 25 - 10 = 55 >= 50)。共通の敵も脅威もなくなれば AI が月初に破棄する (90 日停戦)。
ALLIANCE_PROFILE = {
    "propose": True,
    "shared_enemy": 40,
    "common_threat": 25,
    "threat_ratio": 0.40,
    "strong_power": 30,
    "strong_ratio": 0.20,
    "neighbor": -10,
    "per_ally": 15,
    "threshold": 50,
}

# 英語の文言 (表示専用)。陣営・地方・北海道はこの上の表から足す。
EN_PROVINCES = {
    2: "Aomori", 3: "Iwate", 4: "Miyagi", 5: "Akita", 6: "Yamagata", 7: "Fukushima",
    8: "Ibaraki", 9: "Tochigi", 10: "Gunma", 11: "Saitama", 12: "Chiba", 13: "Tokyo", 14: "Kanagawa",
    15: "Niigata", 16: "Toyama", 17: "Ishikawa", 18: "Fukui", 19: "Yamanashi", 20: "Nagano",
    21: "Gifu", 22: "Shizuoka", 23: "Aichi", 24: "Mie", 25: "Shiga", 26: "Kyoto", 27: "Osaka",
    28: "Hyogo", 29: "Nara", 30: "Wakayama", 31: "Tottori", 32: "Shimane", 33: "Okayama",
    34: "Hiroshima", 35: "Yamaguchi", 36: "Tokushima", 37: "Kagawa", 38: "Ehime", 39: "Kochi",
    40: "Fukuoka", 41: "Saga", 42: "Nagasaki", 43: "Kumamoto", 44: "Oita", 45: "Miyazaki",
    46: "Kagoshima", 47: "Okinawa", 48: "Sado Island", 49: "Tsushima", 50: "Awaji Island",
    51: "Amami Oshima",
}

# プロトタイプからそのまま写すファイル (バイト単位)。
COPIES = [
    "data/terrains.json",
    "data/modifiers.json",
    "data/events.json",
    "data/variables.json",
    "gfx/events/homeland_defense.png",
    "gfx/events/war_weariness.png",
    "gfx/icons/decision_policy.png",
    "gfx/icons/res_main.png",
    "gfx/icons/unit_infantry.png",
]

# プロトタイプの en.json から写すキー (地形・決定・出来事・修正値・ラベル)。
EN_COPY_PREFIXES = ("label.", "terrain.", "decision.", "event.", "modifier.")


# ---------------------------------------------------------------------------
# 地図
# ---------------------------------------------------------------------------


def line(p, q):
    """p から q までの 8 連結の Bresenham 線 (両端を含む)。"""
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


N4 = ((1, 0), (-1, 0), (0, 1), (0, -1))


def split_hokkaido(px) -> dict:
    """北海道の画素ごとの新しい色 {(x, y): rgb}。"""
    x0, y0, x1, y1 = BBOX
    land = {(x, y) for y in range(y0, y1) for x in range(x0, x1) if px[x, y] in SRC_HOKKAIDO}
    barrier = {xy for cut in CUTS for a, b in zip(cut, cut[1:]) for xy in line(a, b)} & land

    out = {}
    for pid, (*_, seed) in HOKKAIDO.items():
        colour = HOKKAIDO[pid][2]
        if seed not in land or seed in barrier:
            raise SystemExit(f"error: seed {seed} of province {pid} is not a free 北海道 pixel")
        if seed in out:
            raise SystemExit(f"error: seed {seed} of province {pid} reached by another region; cut lines leak")
        q = deque([seed])
        out[seed] = colour
        while q:
            x, y = q.popleft()
            for dx, dy in N4:
                n = (x + dx, y + dy)
                if n in land and n not in barrier and n not in out:
                    out[n] = colour
                    q.append(n)

    # 壁の画素: 陸の上で塗られた画素から広げる (となりの県のどれかになるので県は 4 連結のまま)。
    q = deque(sorted(out))
    while q:
        x, y = q.popleft()
        for dx, dy in N4:
            n = (x + dx, y + dy)
            if n in barrier and n not in out:
                out[n] = out[(x, y)]
                q.append(n)

    # 島: 海を越えていちばん近い塗られた画素 (枠の中の多始点 BFS。同点は並び順)。
    rest = land - out.keys()
    if rest:
        dist = dict(out)
        q = deque(sorted(out))
        while q and rest:
            x, y = q.popleft()
            for dx, dy in N4:
                n = (x + dx, y + dy)
                if x0 <= n[0] < x1 and y0 <= n[1] < y1 and n not in dist:
                    dist[n] = dist[(x, y)]
                    rest.discard(n)
                    q.append(n)
        out.update({xy: dist[xy] for xy in land - out.keys()})
    return out


def build_map() -> Image.Image:
    im = Image.open(SRC_MAP).convert("RGB")
    px = im.load()
    for xy, c in split_hokkaido(px).items():
        px[xy] = c
    return im


# ---------------------------------------------------------------------------
# 地図の検証
# ---------------------------------------------------------------------------


def components(pixels: set) -> list[set]:
    seen, comps = set(), []
    for p in sorted(pixels):
        if p in seen:
            continue
        comp, q = {p}, deque([p])
        seen.add(p)
        while q:
            x, y = q.popleft()
            for dx, dy in N4:
                n = (x + dx, y + dy)
                if n in pixels and n not in seen:
                    seen.add(n)
                    comp.add(n)
                    q.append(n)
        comps.append(comp)
    return comps


def verify_map(im: Image.Image, provinces: list[dict]) -> list[str]:
    """地図の検証。問題を文の並びで返す (空なら合格)。経過は標準出力に書く。"""
    problems = []
    px = im.load()
    w, h = im.size
    src = Image.open(SRC_MAP).convert("RGB")
    spx = src.load()
    rgb2id = {tuple(p["rgb"]): p["id"] for p in provinces}
    if len(rgb2id) != len(provinces) or SEA in rgb2id:
        problems.append("province colours are not unique (or collide with the sea)")

    # 北海道以外は 1 画素も変わっていない / 北海道は 7 色だけ。
    hok_colours = {v[2] for v in HOKKAIDO.values()}
    changed_outside = 0
    pixels: dict[int, set] = {}
    for y in range(h):
        for x in range(w):
            c, s = px[x, y], spx[x, y]
            if s in SRC_HOKKAIDO:
                if c not in hok_colours:
                    problems.append(f"北海道 pixel {(x, y)} has a non-北海道 colour {c}")
            elif c != s:
                changed_outside += 1
            if c != SEA:
                if c not in rgb2id:
                    problems.append(f"pixel {(x, y)} has unknown colour {c}")
                    continue
                pixels.setdefault(rgb2id[c], set()).add((x, y))
    if changed_outside:
        problems.append(f"{changed_outside} pixels outside 北海道 changed")
    print(f"outside 北海道: {changed_outside} px changed")

    # 北海道の各県: 画素数・連結成分 (島は北海道のほかの陸に接しない成分だけ)・隣接。
    hok_land = set().union(*(pixels[pid] for pid in HOKKAIDO))
    hok_islands = [c for c in components(hok_land)]
    main_land = max(hok_islands, key=len)
    for pid, (ja, en, *_rest) in sorted(HOKKAIDO.items()):
        comps = sorted(components(pixels[pid]), key=len, reverse=True)
        main = comps[0]
        extra = comps[1:]
        for comp in extra:
            # 飛び地は、北海道の陸のうちほかの県に 4 近傍で接していない島でなければならない。
            touches = any(
                (x + dx, y + dy) in hok_land and (x + dx, y + dy) not in pixels[pid]
                for x, y in comp
                for dx, dy in N4
            )
            if touches or comp & main_land:
                problems.append(f"province {pid} has an exclave of {len(comp)} px at {min(comp)}")
        n = len(pixels[pid])
        print(f"  {pid:>2} {ja:<10} {en:<20} {n:>6} px  islands {len(extra)} ({sum(len(c) for c in extra)} px)")
        if not 4000 <= n <= 17000:
            problems.append(f"province {pid} has an unhealthy area {n} px")

    land_adj = land_adjacency(im, rgb2id)
    hok_pairs = sorted((a, b) for a, b in land_adj if a in HOKKAIDO and b in HOKKAIDO)
    print("  北海道 land adjacency:", ", ".join(f"{a}-{b}" for a, b in hok_pairs))
    want = {(1, 52), (1, 54), (1, 55), (1, 56), (55, 56), (55, 57), (53, 55), (54, 55), (53, 54), (56, 57), (53, 57)}
    missing = want - set(hok_pairs)
    if missing:
        problems.append(f"missing 北海道 adjacencies {sorted(missing)}")
    foreign = sorted((a, b) for a, b in land_adj if (a in HOKKAIDO) != (b in HOKKAIDO))
    if foreign:
        problems.append(f"北海道 touches other provinces by land: {foreign}")
    return problems


def land_adjacency(im: Image.Image, rgb2id: dict) -> set:
    px = im.load()
    w, h = im.size
    pairs = set()
    for y in range(h - 1):
        for x in range(w - 1):
            c = px[x, y]
            if c == SEA:
                continue
            for n in (px[x + 1, y], px[x, y + 1]):
                if n != SEA and n != c:
                    a, b = rgb2id[c], rgb2id[n]
                    pairs.add((min(a, b), max(a, b)))
    return pairs


def coast_points(im: Image.Image, rgb2id: dict, ids: set, sea_only: bool) -> dict:
    """県 id -> 縁の画素。sea_only なら海に 4 近傍で接する画素 (海岸)、そうでなければ
    `hud::strait_coast_points` と同じく 4 近傍のどれかが別の id (海・隣県・地図の端) の画素。"""
    px = im.load()
    w, h = im.size
    out: dict[int, list] = {}
    for y in range(h):
        for x in range(w):
            c = px[x, y]
            if c == SEA or rgb2id[c] not in ids:
                continue
            ns = [px[x + dx, y + dy] if 0 <= x + dx < w and 0 <= y + dy < h else None for dx, dy in N4]
            if sea_only:
                edge = SEA in ns or None in ns
            else:
                edge = any(n != c for n in ns)
            if edge:
                out.setdefault(rgb2id[c], []).append((x, y))
    return out


def route_crossings(im: Image.Image, rgb2id: dict, a: int, b: int, sea_only: bool, coasts: dict):
    """両岸のいちばん近い縁の画素を結ぶ直線と、それが横切る第三者の陸 {id: 画素数}。"""
    px = im.load()
    best = min(
        ((p[0] - q[0]) ** 2 + (p[1] - q[1]) ** 2, p, q) for p in coasts[a] for q in coasts[b]
    )
    _, p, q = best
    cross: dict[int, int] = {}
    for xy in line(p, q):
        c = px[xy]
        if c != SEA and rgb2id[c] not in (a, b):
            cross[rgb2id[c]] = cross.get(rgb2id[c], 0) + 1
    return p, q, cross


def verify_routes(im: Image.Image, provinces: list[dict]) -> list[str]:
    """外洋航路 6 本: 両岸の最近傍の海岸画素を結ぶ直線が、第三者の陸を横切らないこと。"""
    problems = []
    rgb2id = {tuple(p["rgb"]): p["id"] for p in provinces}
    ids = {x for a, b, _ in SEA_ROUTES for x in (a, b)}
    for sea_only in (True, False):
        coasts = coast_points(im, rgb2id, ids, sea_only)
        label = "coast (sea-adjacent)" if sea_only else "edge (hud criterion)"
        for a, b, _ in SEA_ROUTES:
            p, q, cross = route_crossings(im, rgb2id, a, b, sea_only, coasts)
            status = "sea only" if not cross else f"crosses {cross}"
            print(f"  {label:<21} {a:>2} <-> {b:<2} {p} -> {q}: {status}")
            if sea_only and cross:
                problems.append(f"route {a}<->{b} crosses third-party land {cross}")
    return problems


# ---------------------------------------------------------------------------
# データ
# ---------------------------------------------------------------------------


def read_json(path: Path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def dump_json(value) -> bytes:
    return (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def build_provinces() -> list[dict]:
    src = read_json(SRC / "data" / "provinces.json")
    out = []
    capitals = set(CAPITALS.values())
    for p in src["provinces"]:
        if p["id"] in HOKKAIDO:
            continue
        q = {k: v for k, v in p.items() if k != "tags"}
        tags = (["capital"] if p["id"] in capitals else []) + (["metropolis"] if p["id"] in METROPOLES else [])
        if tags:
            q["tags"] = tags
        out.append(q)
    for pid, (ja, _en, rgb, terrain, vp, tags, _seed) in HOKKAIDO.items():
        q = {"id": pid, "name": ja, "rgb": list(rgb), "state_id": 1, "terrain": terrain}
        if tags:
            q["tags"] = tags
        q["victory_points"] = vp
        out.append(q)
    out.sort(key=lambda p: p["id"])
    # 首都の勝利点はプロトタイプのまま (東京 10・大阪 8・愛知 5・福岡 5)。地方の首都は 3 以上にそろえる。
    for p in out:
        if p["id"] in capitals:
            p["victory_points"] = max(p["victory_points"], 3)
    return out


def build_data(provinces: list[dict]) -> dict[str, bytes]:
    files: dict[str, bytes] = {}
    sea = read_json(SRC / "data" / "provinces.json")["sea_rgb"]
    files["data/provinces.json"] = dump_json({"sea_rgb": sea, "provinces": provinces})
    files["data/realms.json"] = dump_json(
        [{"tag": t, "name": ja, "color": list(c), "stockpile": st} for t, ja, _en, c, _sc, _sid, *_r, st in REALMS]
    )
    files["data/states.json"] = dump_json(
        [{"id": sid, "name": sja, "owner": t, "color": list(sc)} for t, _ja, _en, _c, sc, sid, sja, _sen, _st in REALMS]
    )
    files["data/units.json"] = dump_json([{"owner": t, "province": p, "strength": 100} for t, p in UNITS])
    adj = read_json(SRC / "data" / "adjacencies.json")
    adj += [{"from": a, "to": b, "kind": "strait", "cost_multiplier": m} for a, b, m in SEA_ROUTES]
    files["data/adjacencies.json"] = dump_json(adj)
    scen = read_json(SRC / "data" / "scenario.json")
    # プロトタイプの表示名 (「シンプルモード」) が残らないよう、必ず上書きする。
    scen["display"] = DISPLAY
    scen["rules"].update(RULE_OVERRIDES)
    scen["ai_profiles"]["default"]["alliance"] = ALLIANCE_PROFILE
    files["data/scenario.json"] = dump_json(scen)

    en_src = read_json(SRC / "loc" / "en.json")
    en = {k: v for k, v in en_src.items() if k.startswith(EN_COPY_PREFIXES)}
    en.update(EN_SCENARIO)
    for t, _ja, name, *_r in REALMS:
        en[f"realm.{t.lower()}"] = name
    for _t, _ja, _en, _c, _sc, sid, _sja, sen, _st in REALMS:
        en[f"state.{sid}"] = sen
    names = dict(EN_PROVINCES)
    names.update({pid: v[1] for pid, v in HOKKAIDO.items()})
    for pid in sorted(names):
        en[f"province.{pid}"] = names[pid]
    files["loc/en.json"] = dump_json(dict(sorted(en.items(), key=lambda kv: loc_order(kv[0]))))
    # 日本語の文言はプロトタイプと同じ。シナリオ自身の名前 (`scenario.*`) だけは写さない。
    ja = read_json(SRC / "loc" / "ja.json")
    files["loc/ja.json"] = dump_json({k: v for k, v in ja.items() if not k.startswith("scenario.")})
    return files


def loc_order(key: str):
    groups = ["scenario.", "label.", "realm.", "state.", "province.", "terrain.", "decision.", "event.", "modifier."]
    g = next(i for i, p in enumerate(groups) if key.startswith(p))
    tail = key[len(groups[g]):]
    return (g, int(tail) if tail.isdigit() else -1, tail)


def verify_loc(files: dict[str, bytes]) -> list[str]:
    import re

    problems = []
    en = json.loads(files["loc/en.json"])
    for k, v in en.items():
        if not re.fullmatch(r"[a-z0-9._]+", k):
            problems.append(f"en.json key {k!r} is not [a-z0-9._]+")
        if not v or len(v.encode("utf-8")) > 1024:
            problems.append(f"en.json value of {k} is empty or too long")
        if any(ord(ch) >= 0x2E80 for ch in v):
            problems.append(f"en.json value of {k} has CJK text")
    need = ["scenario.name"] + [f"realm.{r[0].lower()}" for r in REALMS] + [f"state.{i}" for i in range(1, 9)]
    need += [f"province.{i}" for i in range(1, 58)]
    need += [f"label.{x}" for x in ("realm", "state", "province", "resource")]
    need += [f"terrain.{t}" for t in ("plains", "mountains", "island")]
    for d in ("mobilization", "war_bonds", "demobilization"):
        need += [f"decision.{d}.name", f"decision.{d}.desc"]
    for e in ("homeland_defense", "war_weariness"):
        need += [f"event.{e}.{x}" for x in ("title", "desc", "option.0", "option.1")]
    need += [f"modifier.{m}" for m in ("capital", "metropolis", "capital_lost", "temporary_capital")]
    missing = [k for k in need if k not in en]
    if missing:
        problems.append(f"en.json is missing {missing}")
    print(f"loc/en.json: {len(en)} keys")
    return problems


# ---------------------------------------------------------------------------
# 旗 (192×128、幾何学模様だけ。既存シナリオの旗と同じ解像度)
# ---------------------------------------------------------------------------

SCALE = 4
FW, FH = 48 * SCALE, 32 * SCALE
WHITE = (255, 255, 255)
INK = (17, 17, 17)


def flag(tag: str, colour) -> Image.Image:
    """陣営の色の地に、白と墨の帯・図形を置く。プロトタイプの旗 (色地に白と黒の帯) に揃える。"""
    im = Image.new("RGB", (FW, FH), colour)
    d = ImageDraw.Draw(im)

    def band(y0, y1, c=WHITE):
        d.rectangle([0, y0 * SCALE, FW - 1, y1 * SCALE - 1], fill=c)

    def rect(x0, y0, x1, y1, c):
        d.rectangle([x0 * SCALE, y0 * SCALE, x1 * SCALE - 1, y1 * SCALE - 1], fill=c)

    def poly(pts, c):
        d.polygon([(x * SCALE, y * SCALE) for x, y in pts], fill=c)

    def oval(box, c):
        x0, y0, x1, y1 = box
        d.ellipse([x0 * SCALE, y0 * SCALE, x1 * SCALE, y1 * SCALE], fill=c)

    if tag == "HOK":  # 北の星: 白い帯 2 本と、中央の白い四方の星 (方位記号)
        band(8, 11)
        band(21, 24)
        poly([(24, 4), (27, 13), (36, 16), (27, 19), (24, 28), (21, 19), (12, 16), (21, 13)], WHITE)
        rect(23, 15, 26, 18, INK)
    elif tag == "TOH":  # 奥羽の山並み: 白い山形 3 つと墨の地平線
        band(24, 28, INK)
        for cx in (12, 24, 36):
            poly([(cx - 9, 24), (cx, 11), (cx + 9, 24)], WHITE)
        poly([(21, 15), (24, 11), (27, 15)], INK)
    elif tag == "KAN":  # 関東平野: 中央の白い正方形に墨の正方形、上下に白帯
        band(4, 6)
        band(26, 28)
        rect(16, 8, 32, 24, WHITE)
        rect(20, 12, 28, 20, INK)
    elif tag == "CHU":  # 中部の峠: 白い十字に墨の縁
        rect(0, 13, 48, 19, INK)
        rect(18, 0, 24, 32, INK)
        rect(0, 14, 48, 18, WHITE)
        rect(19, 0, 23, 32, WHITE)
    elif tag == "KIN":  # 畿内の門: 白い門 (鳥居を思わせる横木 2 本と柱 2 本)
        rect(10, 8, 38, 11, WHITE)
        rect(13, 14, 35, 16, WHITE)
        rect(16, 8, 19, 26, WHITE)
        rect(29, 8, 32, 26, WHITE)
        band(28, 30, INK)
    elif tag == "CHG":  # 山陽と山陰: 斜めに分ける白帯と墨帯
        poly([(0, 32), (0, 26), (40, 0), (48, 0)], WHITE)
        poly([(8, 32), (48, 6), (48, 12), (17, 32)], INK)
    elif tag == "SHK":  # 四つの国: 白い 4 つの正方形
        for x, y in ((14, 6), (26, 6), (14, 18), (26, 18)):
            rect(x, y, x + 8, y + 8, WHITE)
        rect(23, 15, 25, 17, INK)
    elif tag == "KYU":  # 南の太陽: 白い円と墨の帯
        band(25, 27)
        band(28, 30, INK)
        oval([16, 4, 32, 20], WHITE)
        oval([21, 9, 27, 15], colour)
    else:
        raise SystemExit(f"error: no flag design for {tag}")
    return im


def png_bytes(im: Image.Image) -> bytes:
    buf = io.BytesIO()
    im.save(buf, format="PNG", optimize=True)
    return buf.getvalue()


# ---------------------------------------------------------------------------
# プレビュー (リポジトリの外へ)
# ---------------------------------------------------------------------------


def write_previews(im: Image.Image, provinces: list[dict], out_dir: Path) -> None:
    out_dir.mkdir(parents=True, exist_ok=True)
    px = im.load()
    x0, y0, x1, y1 = BBOX
    crop = im.crop(BBOX)
    k = 2
    big = crop.resize((crop.width * k, crop.height * k), Image.NEAREST)
    # 県境を白く描く
    bp = big.load()
    for y in range(y0, y1 - 1):
        for x in range(x0, x1 - 1):
            c = px[x, y]
            if c != SEA and (px[x + 1, y] != c and px[x + 1, y] != SEA or px[x, y + 1] != c and px[x, y + 1] != SEA):
                for dy in range(k):
                    for dx in range(k):
                        bp[(x - x0) * k + dx, (y - y0) * k + dy] = WHITE
    d = ImageDraw.Draw(big)
    for pid, v in HOKKAIDO.items():
        sx, sy = v[6]
        d.text(((sx - x0) * k - 8, (sy - y0) * k - 6), str(pid), fill=WHITE)
    big.save(out_dir / "hokkaido_split.png")

    full = im.copy()
    d = ImageDraw.Draw(full)
    rgb2id = {tuple(p["rgb"]): p["id"] for p in provinces}
    ids = {x for a, b, _ in SEA_ROUTES for x in (a, b)}
    coasts = coast_points(im, rgb2id, ids, True)
    for a, b, _ in SEA_ROUTES:
        p, q, _cross = route_crossings(im, rgb2id, a, b, True, coasts)
        d.line([p, q], fill=WHITE, width=3)
    full.resize((1024, 1024), Image.NEAREST).save(out_dir / "routes.png")
    flags = Image.new("RGB", (8 * (FW + 8), FH), WHITE)
    for i, (t, _ja, _en, c, *_r) in enumerate(REALMS):
        flags.paste(flag(t, c), (i * (FW + 8), 0))
    flags.save(out_dir / "flags.png")
    print(f"previews in {out_dir}")


# ---------------------------------------------------------------------------


def generate() -> tuple[dict[str, bytes], Image.Image, list[dict], list[str]]:
    provinces = build_provinces()
    im = build_map()
    files = build_data(provinces)
    files["map/provinces.png"] = png_bytes(im)
    for t, _ja, _en, c, *_r in REALMS:
        files[f"gfx/flags/{t}.png"] = png_bytes(flag(t, c))
    for rel in COPIES:
        files[rel] = (SRC / rel).read_bytes()

    problems = []
    print("北海道:")
    problems += verify_map(im, provinces)
    print("sea routes:")
    problems += verify_routes(im, provinces)
    problems += verify_loc(files)
    capitals = {}
    for p in provinces:
        if "capital" in p.get("tags", []):
            owner = REALMS[p["state_id"] - 1][0]
            capitals.setdefault(owner, []).append(p["id"])
    for t, *_r in REALMS:
        if len(capitals.get(t, [])) != 1:
            problems.append(f"{t} must have exactly one capital, has {capitals.get(t)}")
    return files, im, provinces, problems


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--check", action="store_true", help="検証だけ。生成物が最新でなければ exit 1")
    ap.add_argument("--preview", type=Path, metavar="DIR", help="北海道の拡大図・航路・旗の確認用 PNG を書く先 (リポジトリの外)")
    args = ap.parse_args()

    files, im, provinces, problems = generate()
    if problems:
        for p in problems:
            print(f"error: {p}", file=sys.stderr)
        return 2
    if args.preview:
        write_previews(im, provinces, args.preview)

    stale = []
    for rel, data in sorted(files.items()):
        path = OUT / rel
        if rel.endswith(".png") and path.exists() and not rel.startswith("gfx/events") and not rel.startswith("gfx/icons"):
            # PNG は画素で比べる (Pillow の版で圧縮が変わってもよい)。
            same = Image.open(path).convert("RGB").tobytes() == Image.open(io.BytesIO(data)).convert("RGB").tobytes()
            same = same and Image.open(path).size == Image.open(io.BytesIO(data)).size
        else:
            same = path.exists() and path.read_bytes() == data
        if not same:
            stale.append(rel)
    extra = sorted(
        str(p.relative_to(OUT)).replace("\\", "/") for p in OUT.rglob("*") if p.is_file()
    ) if OUT.exists() else []
    extra = [p for p in extra if p not in files]
    if extra:
        print(f"note: files not generated by this script: {extra}")
    if not stale:
        print(f"{OUT.relative_to(ROOT)}: up to date ({len(files)} files)")
        return 0
    print(f"{OUT.relative_to(ROOT)}: {len(stale)} file(s) to write: {stale}")
    if args.check:
        return 1
    for rel in stale:
        path = OUT / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(files[rel])
    print("written")
    return 0


if __name__ == "__main__":
    sys.exit(main())
