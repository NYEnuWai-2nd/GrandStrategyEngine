#!/usr/bin/env python3
"""プロトタイプのバランス集計 (M4a Step 6)。

`gsg-cli observe --json` で N シードの AI 対 AI を走らせ、勝ちの割合・決着日数・時間切れの割合・
戦争の数・支配者が変わった回数・島の攻略を 1 枚の表にまとめる。`--set` でデータの一部を一時的に
書き換えたコピーで走らせられるので、値を試してからファイルに反映できる (元のアセットは変えない)。

    python tools/balance_sweep.py                       # assets/prototype、シード 1..64
    python tools/balance_sweep.py --seeds 1..128 --set scenario.json:rules.max_days=900
    python tools/balance_sweep.py --set "realms.json:[tag=KYU].stockpile=150"
    python tools/balance_sweep.py --player KYU --seeds 1..8  # KYU を操作しない人間 (放置) にする

`--set` の書式は `<ファイル>:<パス>=<JSON 値>`。パスは `.` 区切りで、`[3]` は添字、
`[tag=KYU]` は配列の中でその項目が一致する要素。値は JSON として読めなければ文字列として扱う。

`--player` は `gsg-cli run --player <TAG>` で、その陣営に何も命令しないまま (放置) 対局させ、
決着日・勝者・放置した陣営が脱落した日を二分探索で求める (run は終了時の集計しか出さないため)。
"""

from __future__ import annotations

import argparse
import json
import shutil
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_ASSETS = ROOT / "assets" / "prototype"
TICKS_PER_DAY = 24


def find_cli() -> Path:
    for profile in ("release", "debug"):
        for name in ("gsg-cli.exe", "gsg-cli"):
            p = ROOT / "target" / profile / name
            if p.exists():
                return p
    sys.exit("gsg-cli が見つかりません。先に `cargo build --release -p gsg-cli` を実行してください")


def parse_path(path: str) -> list:
    segs = []
    for part in path.split("."):
        while part:
            if part.startswith("["):
                end = part.index("]")
                inner = part[1:end]
                segs.append(("match", *inner.split("=", 1)) if "=" in inner else ("index", int(inner)))
                part = part[end + 1 :]
            else:
                head, sep, rest = part.partition("[")
                segs.append(("key", head))
                part = sep + rest
    return segs


def split_assignment(spec: str) -> tuple[str, str]:
    """`パス=値` を、角括弧の外にある最初の `=` で分ける。"""
    depth = 0
    for i, c in enumerate(spec):
        depth += c == "["
        depth -= c == "]"
        if c == "=" and depth == 0:
            return spec[:i], spec[i + 1 :]
    sys.exit(f"`{spec}` に `=` がありません")


def apply_set(data, spec: str):
    path, raw = split_assignment(spec)
    try:
        value = json.loads(raw)
    except json.JSONDecodeError:
        value = raw
    segs = parse_path(path)
    node = data
    for i, seg in enumerate(segs):
        last = i == len(segs) - 1
        if seg[0] == "key":
            if last:
                node[seg[1]] = value
            else:
                node = node.setdefault(seg[1], {})
        elif seg[0] == "index":
            if last:
                node[seg[1]] = value
            else:
                node = node[seg[1]]
        else:
            _, k, v = seg
            hits = [x for x in node if str(x.get(k)) == v]
            if len(hits) != 1:
                sys.exit(f"`{spec}`: [{k}={v}] に一致する要素が {len(hits)} 個です")
            if last:
                node[node.index(hits[0])] = value
            else:
                node = hits[0]


def prepare_assets(src: Path, sets: list[str], tmp: Path) -> Path:
    if not sets:
        return src
    dst = tmp / "assets"
    shutil.copytree(src, dst)
    by_file: dict[str, list[str]] = {}
    for s in sets:
        fname, _, rest = s.partition(":")
        by_file.setdefault(fname, []).append(rest)
    for fname, specs in by_file.items():
        p = dst / "data" / fname
        data = json.loads(p.read_text(encoding="utf-8"))
        for spec in specs:
            apply_set(data, spec)
        p.write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")
    return dst


def load_meta(assets: Path):
    provs = json.loads((assets / "data" / "provinces.json").read_text(encoding="utf-8"))["provinces"]
    terrain = {p["id"]: p.get("terrain", "") for p in provs}
    names = {p["id"]: p["name"] for p in provs}
    scen = json.loads((assets / "data" / "scenario.json").read_text(encoding="utf-8"))
    return terrain, names, scen["rules"]


def pct(n: int, d: int) -> str:
    return f"{100 * n / d:5.1f}%" if d else "  -  "


def run_observe(cli: Path, assets: Path, seeds: str, jobs: int) -> dict:
    out = subprocess.run(
        [str(cli), "observe", "--assets", str(assets), "--seeds", seeds, "--jobs", str(jobs), "--json"],
        capture_output=True,
        check=False,
    )
    if out.returncode not in (0, 4):
        sys.exit(out.stderr.decode("utf-8", "replace"))
    return json.loads(out.stdout)


def summarize_observe(rep: dict, terrain: dict, names: dict) -> None:
    games = rep["games"]
    n = len(games)
    days = [g["end_day"] for g in games]
    tl = sum(1 for g in games if g["reason"] == "time_limit")
    tags = sorted(rep["summary"]["realms"].keys())
    wins = {t: sum(1 for g in games if g["winner"] == t) for t in tags}
    wars = [len(g["wars"]) for g in games]
    caps = [g.get("captures", 0) for g in games]
    first_war = [g["wars"][0]["day"] for g in games if g["wars"]]
    # 島 (terrain == "island") の攻略
    island_ids = {pid for pid, t in terrain.items() if t == "island"}
    island_caps = {pid: 0 for pid in sorted(island_ids)}
    games_with_island = 0
    for g in games:
        cbp = {int(k): v for k, v in g.get("captures_by_province", {}).items()}
        hit = False
        for pid in island_ids:
            if cbp.get(pid, 0):
                island_caps[pid] += cbp[pid]
                hit = True
        games_with_island += hit
    print(f"data_hash {rep['data_hash']}  局数 {n}  上限 {rep['max_days']} 日")
    print(
        f"決着日数: 最小 {min(days)} / 中央 {int(statistics.median(days))} / 平均 {statistics.mean(days):.0f}"
        f" / 最大 {max(days)}   時間切れ {tl} ({pct(tl, n).strip()})"
    )
    print(
        f"戦争の数 (平均) {statistics.mean(wars):.2f}   最初の宣戦 (中央) {statistics.median(first_war) if first_war else '-'} 日"
        f"   支配者の交代 (平均/局) {statistics.mean(caps):.1f}   島が動いた局 {games_with_island} ({pct(games_with_island, n).strip()})"
    )
    print("島の攻略回数: " + ", ".join(f"{names[p]} {c}" for p, c in island_caps.items()))
    print(f"{'陣営':<5}{'勝ち':>6}{'割合':>8}{'生存':>6}{'最大支配(平均)':>16}{'拡大した局':>10}")
    for t in tags:
        r = rep["summary"]["realms"][t]
        # 拡大した局 = 最大支配数が初期の支配数 (states.json の所有) を超えた局。
        grew = sum(
            1
            for g in games
            for x in g["realms"]
            if x["tag"] == t and x["max_provinces"] > start_counts.get(t, 10**9)
        )
        print(
            f"{t:<6}{wins[t]:>5}{pct(wins[t], n):>9}{r['survived']:>6}"
            f"{r['max_provinces_mean_x10'] / 10:>14.1f}{grew:>10}"
        )


start_counts: dict[str, int] = {}


def initial_counts(assets: Path) -> dict[str, int]:
    provs = json.loads((assets / "data" / "provinces.json").read_text(encoding="utf-8"))["provinces"]
    states = json.loads((assets / "data" / "states.json").read_text(encoding="utf-8"))
    owner = {s["id"]: s["owner"] for s in states}
    counts: dict[str, int] = {}
    for p in provs:
        if p.get("kind", "land") == "land" and p["state_id"] in owner:
            counts[owner[p["state_id"]]] = counts.get(owner[p["state_id"]], 0) + 1
    return counts


def run_player(cli: Path, assets: Path, seed: int, tag: str, ticks: int) -> dict:
    out = subprocess.run(
        [str(cli), "run", "--assets", str(assets), "--seed", str(seed), "--player", tag,
         "--ticks", str(ticks), "--json", "--dump-realms"],
        capture_output=True,
        check=True,
    )
    return json.loads(out.stdout)


def first_tick(cli, assets, seed, tag, hi, event) -> int | None:
    """`event` が初めて出る tick を二分探索で求める (出なければ None)。"""
    if run_player(cli, assets, seed, tag, hi)["events"].get(event, 0) == 0:
        return None
    lo = 0
    while hi - lo > TICKS_PER_DAY:
        mid = (lo + hi) // 2
        if run_player(cli, assets, seed, tag, mid)["events"].get(event, 0) > 0:
            hi = mid
        else:
            lo = mid
    return hi


def summarize_player(cli, assets, seeds, tag, max_days) -> None:
    ticks = (max_days + 1) * TICKS_PER_DAY
    print(f"放置プレイヤー {tag}: シード {seeds[0]}..{seeds[-1]}")
    print(f"{'シード':>6}{'決着日':>8}{'勝者(支配率)':>18}{'放置陣営の脱落日':>16}")
    for s in seeds:
        end = run_player(cli, assets, s, tag, ticks)
        realms = end["end"]["realms"]
        best = max((r for r in realms if r["parent"] is None), key=lambda r: float(r["side_land_ratio"]))
        t_end = first_tick(cli, assets, s, tag, ticks, "MatchEnded")
        t_elim = None
        # 放置陣営の脱落: RealmEliminated は他陣営の脱落でも出るので、陸地 0 になった日で代用する。
        lo, hi = 0, ticks
        if next(r for r in realms if r["tag"] == tag)["controlled_land"] == 0:
            while hi - lo > TICKS_PER_DAY:
                mid = (lo + hi) // 2
                rr = run_player(cli, assets, s, tag, mid)["end"]["realms"]
                if next(r for r in rr if r["tag"] == tag)["controlled_land"] == 0:
                    hi = mid
                else:
                    lo = mid
            t_elim = hi
        d_end = "-" if t_end is None else str(t_end // TICKS_PER_DAY)
        d_elim = "-" if t_elim is None else str(t_elim // TICKS_PER_DAY)
        print(f"{s:>6}{d_end:>8}{best['tag'] + ' ' + best['side_land_ratio']:>18}{d_elim:>16}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--assets", type=Path, default=DEFAULT_ASSETS)
    ap.add_argument("--seeds", default="1..64")
    ap.add_argument("--jobs", type=int, default=16)
    ap.add_argument("--set", action="append", default=[], metavar="FILE:PATH=VALUE")
    ap.add_argument("--player", metavar="TAG", help="この陣営を放置プレイヤーにして run で対局する")
    args = ap.parse_args()
    cli = find_cli()
    with tempfile.TemporaryDirectory() as tmp:
        assets = prepare_assets(args.assets.resolve(), args.set, Path(tmp))
        terrain, names, rules = load_meta(assets)
        start_counts.update(initial_counts(assets))
        if args.player:
            a, _, b = args.seeds.partition("..")
            seeds = list(range(int(a), int(b or a) + 1))
            summarize_player(cli, assets, seeds, args.player, int(rules.get("max_days", 3650)))
        else:
            summarize_observe(run_observe(cli, assets, args.seeds, args.jobs), terrain, names)


if __name__ == "__main__":
    main()
