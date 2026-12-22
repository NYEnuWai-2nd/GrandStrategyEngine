#!/usr/bin/env python3
"""架空の大陸の第二シナリオ (M4d の検証用) を生成する。

エンジンのコードを変えずに、データだけで別の地図・兵科・地形・資源を持つシナリオを
作れることを確かめるためのもの。乱数の種を固定しているので、何度実行しても同じ
ファイルができる (出力はリポジトリにコミット済み。地図を作り直すときだけ実行する)。

    python3 tools/make_example_scenario.py assets/examples/fictional_continent

必要なもの: Python 3 と Pillow。
"""

import json
import math
import random
import sys
from pathlib import Path

from PIL import Image

SIZE = 512
SEA = (18, 38, 64)
SEED = 20261214

REALMS = [
    # tag, 名前, 色, 中心の角度 (度)
    ("ALD", "アルド王国", (70, 110, 180), 90.0),
    ("BEL", "ベルム共和国", (196, 140, 60), 210.0),
    ("KAR", "カルナ公国", (120, 160, 90), 330.0),
]

TERRAINS = [
    {"id": "plains", "name": "平原", "defender_bonus": 1.3, "move_cost": 1, "color": [196, 206, 150]},
    {"id": "forest", "name": "森林", "defender_bonus": 1.6, "move_cost": 1.3, "color": [92, 140, 84]},
    {"id": "hills", "name": "丘陵", "defender_bonus": 1.9, "move_cost": 1.5, "color": [170, 150, 110]},
    {"id": "mountains", "name": "山岳", "defender_bonus": 2.4, "move_cost": 2.2, "color": [140, 130, 125]},
    {"id": "marsh", "name": "湿地", "defender_bonus": 1.7, "move_cost": 1.8, "color": [110, 150, 140]},
]

RESOURCES = [
    {"id": "main", "name": "資金", "initial": 80, "max": 240,
     "base_daily_income": 2.2, "province_daily_income": 0.08},
    {"id": "iron", "name": "鉄", "initial": 10, "max": 120,
     "base_daily_income": 0, "province_daily_income": 0},
]

UNIT_TYPES = [
    {"id": "infantry", "name": "歩兵", "max_strength": 100, "speed": 15, "attack": 1, "defense": 1,
     "recruit_cost": 60, "recruit_initial_strength": 55, "reinforce_cost_per_strength": 0.75,
     "ai_recruit_weight": 3},
    {"id": "cavalry", "name": "騎兵", "max_strength": 70, "speed": 26, "attack": 1.1, "defense": 0.7,
     "recruit_cost": 50, "recruit_initial_strength": 45, "reinforce_cost_per_strength": 0.6,
     "ai_recruit_weight": 1},
    {"id": "artillery", "name": "砲兵", "max_strength": 80, "speed": 10, "attack": 1.6, "defense": 0.9,
     "recruit_cost": {"main": 55, "iron": 20}, "recruit_initial_strength": 50,
     "reinforce_cost_per_strength": {"main": 0.7, "iron": 0.1}, "ai_recruit_weight": 2},
]

# 文言の表 (表示専用)。部隊の呼び名をこのシナリオ向けにする例。
LOC = {
    "unit.name": "第{n}連隊",
    "unit.name_typed": "第{n}{type}連隊",
    "hud.units.line": "現在展開している自国の連隊数です",
    "recruit.line_typed": "この{province}で{type}連隊を 1 つ募集します",
}

SCENARIO = {
    "display": {"name": "架空の大陸", "version": "0.9", "category": "light"},
    "start": {"year": 1650, "month": 1, "day": 1, "hour": 0},
    "tick_unit": "hour",
    "calendar": {"month_days": [30] * 12, "month_names": None},
    "labels": {"realm": "国", "state": "地域", "province": "州", "resource": "資金"},
    "rules": {
        "unit_speed": 15,
        "unit_max_strength": 100,
        "combat_damage_rate": 0.022,
        "defender_bonus": 1.3,
        "combat_spread_permille": 950,
        "retreat_threshold": 0.45,
        "recovery_per_day": 6,
        "initial_stockpile": 80,
        "max_stockpile": 240,
        "base_daily_income": 2.2,
        "province_daily_income": 0.08,
        "reinforce_cost_per_strength": 0.75,
        "recruit_cost": 60,
        "recruit_initial_strength": 55,
        "victory_land_ratio": 0.7,
        "max_days": 720,
        "ai_declare_war": True,
        "ai_war_strength_ratio": 1.0,
        "ai_attack_ratio": 1.27,
        "ai_reserve_stockpile": 15,
    },
}


def land_mask(rng):
    """ゆがんだ楕円の大陸 (中心から角度ごとに半径を揺らす)。"""
    cx, cy = SIZE / 2, SIZE / 2
    waves = [(rng.uniform(0.04, 0.08), rng.randint(2, 5), rng.uniform(0, math.tau)) for _ in range(3)]

    def radius(angle):
        r = 0.40
        for amp, k, ph in waves:
            r += amp * math.sin(k * angle + ph)
        return r * SIZE

    mask = [[False] * SIZE for _ in range(SIZE)]
    for y in range(SIZE):
        for x in range(SIZE):
            dx, dy = x - cx, (y - cy) * 1.1
            a = math.atan2(dy, dx)
            mask[y][x] = math.hypot(dx, dy) < radius(a)
    return mask


def main(out_dir: Path):
    rng = random.Random(SEED)
    mask = land_mask(rng)

    # 州の中心: ゆらした格子の点のうち陸地にあるもの。
    seeds = []
    step = SIZE / 8
    for gy in range(8):
        for gx in range(8):
            x = (gx + 0.5) * step + rng.uniform(-step * 0.3, step * 0.3)
            y = (gy + 0.5) * step + rng.uniform(-step * 0.3, step * 0.3)
            xi, yi = int(x), int(y)
            if 0 <= xi < SIZE and 0 <= yi < SIZE and mask[yi][xi]:
                seeds.append((x, y))

    # 陸の画素を最も近い中心に割り当てる (ボロノイ)。
    owner = [[-1] * SIZE for _ in range(SIZE)]
    for y in range(SIZE):
        for x in range(SIZE):
            if mask[y][x]:
                best, bd = -1, 1e18
                for i, (sx, sy) in enumerate(seeds):
                    d = (x - sx) ** 2 + (y - sy) ** 2
                    if d < bd:
                        best, bd = i, d
                owner[y][x] = best

    # 飛び地を除く: 各州で中心を含む連結成分以外の画素を海にする。
    for i, (sx, sy) in enumerate(seeds):
        start = (int(sx), int(sy))
        if owner[start[1]][start[0]] != i:
            continue
        seen = {start}
        stack = [start]
        while stack:
            x, y = stack.pop()
            for nx, ny in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)):
                if 0 <= nx < SIZE and 0 <= ny < SIZE and (nx, ny) not in seen and owner[ny][nx] == i:
                    seen.add((nx, ny))
                    stack.append((nx, ny))
        for y in range(SIZE):
            for x in range(SIZE):
                if owner[y][x] == i and (x, y) not in seen:
                    owner[y][x] = -1

    # 色 (重複しない)。
    colors = []
    used = {SEA}
    for _ in seeds:
        while True:
            c = (rng.randint(30, 250), rng.randint(30, 250), rng.randint(30, 250))
            if c not in used:
                used.add(c)
                colors.append(c)
                break

    img = Image.new("RGB", (SIZE, SIZE), SEA)
    px = img.load()
    for y in range(SIZE):
        for x in range(SIZE):
            if owner[y][x] >= 0:
                px[x, y] = colors[owner[y][x]]

    # 国の割り当て: 大陸の中心から見た角度で 3 つに分ける。
    cx, cy = SIZE / 2, SIZE / 2
    def realm_of(sx, sy):
        a = math.degrees(math.atan2(sy - cy, sx - cx)) % 360
        best, bd = 0, 1e9
        for k, (_, _, _, center) in enumerate(REALMS):
            d = min(abs(a - center), 360 - abs(a - center))
            if d < bd:
                best, bd = k, d
        return best

    provinces = []
    states = []
    state_of_realm = {}
    for k, (tag, name, color, _) in enumerate(REALMS):
        # 国ごとに「内陸」と「沿岸」の 2 地域。
        for j, suffix in enumerate(("内陸", "沿岸")):
            sid = len(states) + 1
            shade = 25 if j == 0 else -25
            states.append({
                "id": sid,
                "name": f"{name.replace('王国', '').replace('共和国', '').replace('公国', '')}{suffix}",
                "owner": tag,
                "color": [max(0, min(255, c + shade)) for c in color],
            })
            state_of_realm[(k, j)] = sid

    syllables = ["ア", "ベ", "カ", "ド", "エ", "フ", "ガ", "ハ", "イ", "ル", "マ", "ノ", "オ", "ラ", "セ", "テ", "ウ", "ヴ", "ミ", "ロ"]
    names_used = set()
    for i, (sx, sy) in enumerate(seeds):
        if not any(owner[y][x] == i for y in range(0, SIZE, 2) for x in range(0, SIZE, 2)):
            continue
        k = realm_of(sx, sy)
        dist = math.hypot(sx - cx, sy - cy) / (SIZE / 2)
        inland = 0 if dist < 0.45 else 1
        while True:
            n = "".join(rng.choice(syllables) for _ in range(rng.randint(2, 3))) + "州"
            if n not in names_used:
                names_used.add(n)
                break
        # 地形: 中央ほど山がち、沿岸は平原と湿地。
        r = rng.random()
        if dist < 0.25:
            terrain = "mountains" if r < 0.6 else "hills"
        elif dist < 0.5:
            terrain = "hills" if r < 0.35 else ("forest" if r < 0.7 else "plains")
        else:
            terrain = "plains" if r < 0.55 else ("marsh" if r < 0.75 else "forest")
        prov = {
            "id": len(provinces) + 1,
            "name": n,
            "rgb": list(colors[i]),
            "state_id": state_of_realm[(k, inland)],
            "terrain": terrain,
        }
        # 鉄の産地: 山岳と丘陵の一部。
        if terrain in ("mountains", "hills") and rng.random() < 0.6:
            prov["production"] = {"iron": 0.6}
        provinces.append(prov)

    # 初期部隊: 各国の州のうち中心から遠い順に 3 つへ歩兵、1 つへ騎兵。
    units = []
    for k, (tag, *_rest) in enumerate(REALMS):
        own = [p for p in provinces if states[p["state_id"] - 1]["owner"] == tag]
        own.sort(key=lambda p: p["id"])
        for j, p in enumerate(own[:4]):
            u = {"owner": tag, "province": p["id"]}
            if j == 3:
                u["type"] = "cavalry"
            units.append(u)

    realms = [{"tag": t, "name": n, "color": list(c), "stockpile": 80} for t, n, c, _ in REALMS]

    (out_dir / "data").mkdir(parents=True, exist_ok=True)
    (out_dir / "map").mkdir(parents=True, exist_ok=True)
    img.save(out_dir / "map" / "provinces.png")

    def dump(name, obj):
        with open(out_dir / "data" / name, "w", encoding="utf-8") as f:
            json.dump(obj, f, ensure_ascii=False, indent=2)
            f.write("\n")

    dump("provinces.json", {"sea_rgb": list(SEA), "provinces": provinces})
    dump("states.json", states)
    dump("realms.json", realms)
    dump("units.json", units)
    dump("scenario.json", SCENARIO)
    dump("terrains.json", TERRAINS)
    dump("resources.json", RESOURCES)
    dump("unit_types.json", UNIT_TYPES)
    (out_dir / "loc").mkdir(parents=True, exist_ok=True)
    with open(out_dir / "loc" / "ja.json", "w", encoding="utf-8") as f:
        json.dump(LOC, f, ensure_ascii=False, indent=2)
        f.write("\n")
    print(f"{len(provinces)} 州 / {len(states)} 地域 / {len(realms)} 国 を {out_dir} に書き出しました")


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "assets/examples/fictional_continent"))
