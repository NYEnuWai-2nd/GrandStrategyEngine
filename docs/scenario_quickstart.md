# 30 分で自分のシナリオを作る（クイックスタート）

> **English Quick Summary & Required Files Checklist**
>
> This tutorial walks through creating a minimal playable scenario (`my_scenario/`: 2 realms `ALP`/`BET`, 2 states, 4 land provinces) in about 30 minutes using plain JSON and an 8-bit RGB PNG map. Validate it with `gsg-cli validate`, launch it with `gsg-app --assets`, and run a short AI observer check with `gsg-cli observe --seeds 1..3 --days 180`.
>
> - **Required files**: `data/realms.json` (legacy fallback: `data/countries.json` with warning), `data/states.json`, `data/provinces.json`, `map/provinces.png` (**must be RGB8 PNG**; RGBA or palette fails with `UnsupportedImageFormat`).
> - **Optional files**: `data/scenario.json`, `data/units.json`, `data/adjacencies.json`, `data/unit_types.json`, `data/terrains.json`, `data/resources.json`, `data/modifiers.json`, `data/variables.json`, `data/events.json`, `data/sfx.json`, `loc/ja.json`, `loc/en.json`.
> - **Display name**: optional `display` in `data/scenario.json` (only `name` is required; optional `version` as `X.Y` or `X.Y.Z`, optional `category` = `light` | `full`, optional `sea_color` = `[r, g, b]` for the map sea). Put the English name in `loc/en.json` as `scenario.name`. It is not part of `data_hash`.
> - **Key rules**: Every `data/*.json` file except `data/sfx.json` rejects misspelled or unknown keys (`deny_unknown_fields`), including the required files, so annotation keys such as `_comment` are not allowed. Exceptions: extra keys inside `start` of `scenario.json` are ignored, `loc/*.json` may contain any key, and `data/sfx.json` skips unknown entries and logs them to the console; `Fixed` values accept JSON numbers or strings down to `1/1000` (4th decimal digit errors); state and province IDs are independently sequential `1..=N` (`0` is reserved for sea/`NONE`).

まず押さえておく注意点:

- `data/` の JSON は、必須ファイル（`realms.json`・`states.json`・`provinces.json`）も含めて **`#[serde(deny_unknown_fields)]`** です。キー名のタイプミスは、ファイル名とキー名の付いたロードエラーになります。
  - `_comment` のような**注釈用のキーは書けません**。メモは README など別のファイルに書いてください。
  - 例外は 3 つです。`scenario.json` の `start` の中の余分なキーは無視します（4 項目はすべて必須なので、綴り間違いはエラーになります）。`loc/*.json` は未知のキーを許します。`data/sfx.json` は未知の項目を無視してコンソールに出します。
- 固定小数点（`Fixed`）は JSON の**数値**または**文字列**で指定でき、精度は**ミリ単位（1/1000）**です（`0.0001` など小数第 4 位以下はエラー）。

---

## 1. 必須／任意ファイル一覧

`crates/gsg-core/src/loader.rs` が読み込むファイル構成は次のとおりです。

| 種別 | パス | 役割・注意点 |
| :--- | :--- | :--- |
| 必須 | `data/realms.json` | 陣営一覧（旧名 `data/countries.json` は警告付きフォールバック） |
| 必須 | `data/states.json` | ステート（地方）一覧 |
| 必須 | `data/provinces.json` | プロヴィンス（県・海）一覧と `sea_rgb` |
| 必須 | `map/provinces.png` | 州 ID マップ画像（旧名 `map/japan_provinces.png`）。**RGB8 PNG 必須**（RGBA やパレット形式は `UnsupportedImageFormat`） |
| 任意 | `data/scenario.json` | 表示名・バージョン・区分・海の色（`display`）・開始日時・暦・ラベル・`rules`・`ai_profiles` |
| 任意 | `data/units.json` | 初期ユニット配置 |
| 任意 | `data/adjacencies.json` | 陸 4 近傍以外の隣接（海峡・運河・通行止め） |
| 任意 | `data/unit_types.json` | 兵科定義（[m4d_reference.md](m4d_reference.md)） |
| 任意 | `data/terrains.json` | 地形定義（[m4d_reference.md](m4d_reference.md)） |
| 任意 | `data/resources.json` | 複数資源定義（[m4d_reference.md](m4d_reference.md)） |
| 任意 | `data/modifiers.json` | 修正値定義 |
| 任意 | `data/variables.json` | カスタム変数・式（[m4b1_reference.md](m4b1_reference.md)） |
| 任意 | `data/events.json` | 決定・イベント・`on_actions`（[m4b2_reference.md](m4b2_reference.md)） |
| 任意 | `data/sfx.json` | 効果音の項目単位上書き |
| 任意 | `loc/ja.json` / `loc/en.json` | 表示文言の翻訳表 |
| 任意 | `shaders/map.wgsl` | 独自の地図シェーダー。ふつうは不要（無ければ組み込みの [`assets/shaders/map.wgsl`](../assets/shaders/map.wgsl) を使う）。海の色を変えるだけなら `display.sea_color` を使う |

---

## 2. 主要ファイルの必須フィールドと制約

- **ID 採番**: `state` と `province` はそれぞれ独立に **`1..=N` の連番**です（`0` は海 / `NONE` 予約。重複・欠番・`0` はエラー。ファイル内の並び順は不問）。
- **`data/realms.json`**（配列）:
  - 必須: `tag`（前後空白 trim＋大文字化。大文字小文字を区別しない重複不可、`NONE` 予約）、`name`、`color`（`[r, g, b]`）。
  - 任意: `parent`（宗主タグまたは `null`）、`stockpile`（数値＝既定資源／オブジェクト＝資源 id ごと）、`ai`（既定 `false`）、`ai_profile`（`scenario.json` の `ai_profiles` に実在必須）。
- **`data/states.json`**（配列）:
  - 必須: `id`、`name`、`owner`（`realms.json` のタグ）、`color`（`[r, g, b]`）。
- **`data/provinces.json`**（オブジェクト）:
  - ルート必須: `sea_rgb`（`[r, g, b]`）。任意: `wrap_x` / `wrap_y`（既定 `false`）。
  - `provinces` 各要素の必須: `id`、`name`、`rgb`（`[r, g, b]`）。
  - 各要素の任意: `kind`（`land` 既定 / `sea` / `lake` / `impassable`）、`state_id`（`land` 必須、`sea` / `lake` 不可、`impassable` 任意）、`controller`（`land` のみ、省略時は state の `owner`）、`terrain`、`production`、`tags`（最大 16 個、各 `[a-z][a-z0-9_]{0,31}`）、`victory_points`（`0..=10000`）。
  - **画像制約**: `map/provinces.png` の全画素色は `sea_rgb` か登録済みプロヴィンスの `rgb` のみ。`sea_rgb` との衝突や重複 RGB はエラー。
- **`data/scenario.json`** の `display`（任意。書くなら `name` だけが必須）:
  - `{ "name": "日本 8 地方", "version": "1.0", "category": "light" }`。陣営選択・メニュー・結果共有カードに出ます。`display` ごと省略するとフォルダ名だけを表示します。
  - `version` と `category` は任意で、書いたものだけを表示します。両方なら「手軽 v1.0」、`version` だけなら「v1.0」、`category` だけなら「手軽」、どちらも無ければ名前だけです。
  - `name`: 前後の空白を除いて 1〜40 文字（制御文字は不可）。`version`: 0 以上の整数 2〜3 個のドット区切り（`1.0`、`0.9`、`1.12`、`1.0.0`。`v1.0`・`1`・`01.0`・`1.0.0.0` と、空白を含むものは不可）。`category`: `light`（手軽）か `full`（本格）。
  - `sea_color`（任意）: 地図の海と地図の外の色 `[r, g, b]`（各 0〜255）。省略すると既定の水色です。`provinces.json` の `sea_rgb` は `provinces.png` の海を見分けるための色で、画面の色には使いません。
  - 英語名は `loc/en.json` に `scenario.name` として書きます。幅の狭いボタン用の短い名前は `scenario.short_name`（任意）です。
  - **バージョンの上げ方**: エンジンの版とは別に、シナリオごとに付けます。ルールやバランスを変えたら小数点以下を上げ（`1.0` → `1.1`）、遊び方が大きく変わったら整数を上げます（`1.4` → `2.0`）。調整中のシナリオは `0.x` にします。
  - `display` は `data_hash` に含めません。名前・バージョン・海の色だけを変えても、既存のセーブとリプレイは読めます。
- **`data/units.json`**（任意・配列）:
  - `{ "owner": "ALP", "province": 1, "strength": 80, "type": "infantry" }`（`strength` と `type` は任意）。
  - `owner` は `NONE` 不可、`province` は `land` のみ、`0 < strength <= max_strength`、`type` は `unit_types.json` の id に実在必須。
- **`data/adjacencies.json`**（任意・配列。省略時は陸の 4 近傍のみ）:
  - `{ "from": 1, "to": 4, "kind": "land" | "strait" | "canal" | "blocked", "cost_multiplier": 1.5 }`（`cost_multiplier` は任意）。
  - 無向グラフとして展開され、重複辺・自己辺はエラー。

---

## 3. コピペで動く最小シナリオ（`my_scenario/`）

2 国（`ALP` / `BET`）・2 ステート・陸 4 県の最小シナリオを生成する Python スクリプトです（要 Pillow: `pip install pillow`）。

```python
import json
from pathlib import Path
from PIL import Image, ImageDraw

root = Path("my_scenario")
(root / "data").mkdir(parents=True, exist_ok=True)
(root / "map").mkdir(parents=True, exist_ok=True)

sea = (18, 38, 64)
c1, c2, c3, c4 = (200, 60, 60), (200, 120, 60), (60, 160, 200), (120, 200, 80)

# RGB8 PNG (RGBA やパレット形式にしないこと)
img = Image.new("RGB", (64, 48), sea)
draw = ImageDraw.Draw(img)
draw.rectangle([12, 8, 31, 23], fill=c1)
draw.rectangle([32, 8, 51, 23], fill=c2)
draw.rectangle([12, 24, 31, 39], fill=c3)
draw.rectangle([32, 24, 51, 39], fill=c4)
img.save(root / "map" / "provinces.png", format="PNG")

(root / "data" / "realms.json").write_text(json.dumps([
    {"tag": "ALP", "name": "アルパニア", "color": [60, 120, 200], "ai": True},
    {"tag": "BET", "name": "ベータニア", "color": [200, 80, 70], "ai": True},
], ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

(root / "data" / "states.json").write_text(json.dumps([
    {"id": 1, "name": "北部", "owner": "ALP", "color": [70, 130, 210]},
    {"id": 2, "name": "南部", "owner": "BET", "color": [210, 90, 80]},
], ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

(root / "data" / "provinces.json").write_text(json.dumps({
    "sea_rgb": list(sea),
    "wrap_x": False,
    "wrap_y": False,
    "provinces": [
        {"id": 1, "name": "北西", "rgb": list(c1), "kind": "land", "state_id": 1, "tags": ["capital"], "victory_points": 5},
        {"id": 2, "name": "北東", "rgb": list(c2), "kind": "land", "state_id": 1},
        {"id": 3, "name": "南西", "rgb": list(c3), "kind": "land", "state_id": 2},
        {"id": 4, "name": "南東", "rgb": list(c4), "kind": "land", "state_id": 2, "tags": ["capital"], "victory_points": 5},
    ],
}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

(root / "data" / "units.json").write_text(json.dumps([
    {"owner": "ALP", "province": 1, "strength": 80},
    {"owner": "BET", "province": 4, "strength": 80},
], ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

(root / "data" / "scenario.json").write_text(json.dumps({
    "display": {"name": "はじめてのシナリオ", "version": "0.1", "category": "light"},
    "start": {"year": 1936, "month": 1, "day": 1, "hour": 0},
    "tick_unit": "hour",
    "rules": {
        "unit_speed": 4,
        "unit_max_strength": 100,
        "initial_stockpile": 80,
        "max_stockpile": 200,
        "base_daily_income": 2,
        "province_daily_income": 0.5,
        "reinforce_cost_per_strength": 0.5,
        "recruit_cost": 50,
        "recruit_initial_strength": 60,
        "victory_land_ratio": 0.75,
        "max_days": 180,
        "ai_declare_war": True,
        "capital_tag": "capital",
    },
}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
```

---

## 4. 検証 → 起動 → AI 観測

```sh
# 1. 整合性検証（エラー 0・警告 0 を確認）
cargo run --release -p gsg-cli -- validate --assets my_scenario

# 2. GUI で起動して遊ぶ
cargo run --release -p gsg-app -- --assets my_scenario

# 3. AI 同士で 3 局観測する（既定上限 3,650 日にならないよう --days 180 を明記）
cargo run --release -p gsg-cli -- observe --assets my_scenario --seeds 1..3 --days 180
```

上記スクリプトをそのまま実行した場合の実測出力例:

```text
OK: provinces=4 (land=4, sea=0, lake=0, impassable=0), states=2, realms=2, land_components=1
warnings: 0
```

`observe` は `data_hash: 0x476d579f405d8505`、`決着: 3 / 3 局`、`AiCommandFailed: 0` で完走します。

---

## 5. 次のステップ（発展リンク）

- 生成スクリプトの実例: [tools/make_example_scenario.py](../tools/make_example_scenario.py)（架空の大陸）、[tools/make_japan_regions.py](../tools/make_japan_regions.py)（日本 8 地方）
- 変数・式・AI 方針: [docs/m4b1_reference.md](m4b1_reference.md)
- 兵科・地形・複数資源・翻訳表: [docs/m4d_reference.md](m4d_reference.md)
- 決定・イベント・`on_actions`: [docs/m4b2_reference.md](m4b2_reference.md)
- 講和・防衛同盟・包囲網: [docs/m6_reference.md](m6_reference.md)
