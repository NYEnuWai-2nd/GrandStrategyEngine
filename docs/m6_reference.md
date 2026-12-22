# M5b 講和・M6 外交 データ形式の手引き

> **English Quick Summary**
>
> This reference documents the data schema, expressions, commands, console aliases, observer statistics, and save/hash compatibility for M5b peace (`rules.truce_days`, `rules.peace_proposal_days`, `ai_profiles.<name>.peace`) and M6 diplomacy (`rules.diplomacy`, `ai_profiles.<name>.alliance`). Both systems are opt-in and non-interfering: omitting `rules.diplomacy` disables every diplomacy command (`CommandError::DiplomacyDisabled`) and leaves `data_hash`, `state_hash`, saves, AI, and UI untouched, whereas writing even an empty `"diplomacy": {}` activates defaults and changes `data_hash`. Peace acceptance uses `score < threshold`; alliance acceptance uses `score >= threshold` against the **target** realm's profile. Scripts can call the diplomacy commands as effects: `declare_war`, `make_peace`, `propose_peace`, `form_alliance`, `propose_alliance`, `break_alliance`, `join_coalition`, and `leave_coalition` (section 4.2). The `on_peace` hook runs once for each side when a peace is concluded, with the opponent bound to `other`; there are no hooks for alliances or coalitions. Current save format is **v10** (reads v5–v10); `STATE_HASH_VERSION` remains **7** with conditional sections appended only when non-empty.

この文書は M5b（割譲講和・停戦・受諾判定・AI 提案）と M6（防衛同盟・包囲網・自動参戦）のデータ形式と操作・統計・セーブ互換性をまとめる。設計の正本は [docs/architecture.md](architecture.md)、他のデータ形式は [docs/m4b1_reference.md](m4b1_reference.md)・[docs/m4d_reference.md](m4d_reference.md)・[docs/m4b2_reference.md](m4b2_reference.md) を参照。

大半の構造体は `#[serde(deny_unknown_fields)]` で、項目名のタイプミスは即ロードエラーになる。`Fixed`（固定小数点）は JSON の数値または文字列でミリ単位（1/1000）まで指定できる（小数第 4 位以下はエラー）。

---

## 1. 非干渉条件と発動の落とし穴

- **`rules.diplomacy` の有無（M6）**:
  - 省略時（`None`）は全外交コマンドが `CommandError::DiplomacyDisabled` で拒否され、`data_hash`・`state_hash`・セーブ・AI・UI すべてが M5b のまま非干渉になる。
  - **注意**: 空オブジェクト `"diplomacy": {}` を書くだけでも全項目が既定値で有効化され、`data_hash` が変わる。
- **`ai_profiles.<name>.peace` の有無（M5b）**:
  - どれか 1 つでも `ai_profiles` に `peace` を書くと、戦争開始日・最終戦線移動日の記録（`war_started`）と `state_hash` の条件節が有効になる。
  - 全プロファイルで `peace` を省略した場合、`war_started` は記録されない（AI からの講和提案も行われない）。ただし手動の `peace_acceptance`（プレイヤーからの提案に対する AI 判定など）は既定重みで動作する。
- **`ai_profiles.<name>.alliance` の有無（M6）**:
  - 省略時は既定値（`propose: false`）で判定され、`data_hash` には書き込まれない。
  - `propose: false` の場合でも、`rules.diplomacy` が有効であれば他者からの提案に対する受諾判定は既定重みで動作する。

---

## 2. M5b 講和（`rules` / `ai_profiles.<name>.peace`）

### 2.1 `rules` の講和設定（`data/scenario.json`）

| キー | 型 | 範囲 | 既定値 | 内容 |
| :--- | :--- | :--- | :--- | :--- |
| `truce_days` | `u32` | `0..=36500` | `0` | 講和後に宣戦できない停戦日数（`0`＝停戦なし） |
| `peace_proposal_days` | `u32` | `1..=3650` | `30` | プレイヤーへの講和提案が期限切れになるまでの日数 |
| `capital_tag` | `string` | 州タグ名 | 省略（無効） | 本来の首都を示すタグ（設定時は臨時首都が有効で、本来の首都は割譲不可） |

### 2.2 `ai_profiles.<name>.peace`

| キー | 型 | 範囲 | 既定値 | 内容 |
| :--- | :--- | :--- | :--- | :--- |
| `propose` | `bool` | `true` / `false` | `false` | 毎月 1 日に AI から講和を提案するか |
| `strength` | `Fixed` | `0..=100` | `1` | 兵力差 `(自 − 相手) / (自 + 相手)` の重み |
| `occupation` | `Fixed` | `0..=100` | `2` | 占領率の差（相手領占領 − 自領被占領）の重み |
| `victory_points` | `Fixed` | `0..=100` | `1` | 県の価値 = `1 + VP × victory_points` |
| `capital` | `Fixed` | `0..=100` | `1` | 本来の首都の喪失／相手首都の占領の重み |
| `per_year` | `Fixed` | `0..=100` | `0.5` | 戦争 1 年（365 日）あたりに下がる継戦意欲 |
| `stalled_per_year` | `Fixed` | `0..=100` | `0` | 戦線が動かない 1 年あたりに下がる継戦意欲 |
| `cession` | `Fixed` | `0..=100` | `2` | 割譲の差（失う県割合 − 得る県割合）の重み |
| `threshold` | `Fixed` | `-100..=100` | `0` | 受諾閾値（**`score < threshold` で受諾**） |
| `min_days` | `u32` | `0..=36500` | `90` | AI が提案を開始する最小戦争継続日数 |
| `weariness` | `string` | 任意の式文字列 | なし | 陣営 `realm` を束縛した `fixed` 式。値は `[-100, 100]` に clamp |

- `weariness` はロード時に型検査される（空文字はエラー）。実行時の評価失敗は `0` として扱う。なお、**`realm.war_weariness` という組み込み変数は存在しない**（使う場合は `data/variables.json` 等で自前に定義する）。
- 講和条件（`terms`）は次の 2 値:
  - `"white"`（既定）: 白紙講和。双方間の占領を所有者へ戻す。
  - `"cede_occupied"`: 占領地の割譲。双方間の占領地を支配者の所有へ移す（`rules.capital_tag` 設定時は各陣営の本来の首都を割譲不可）。

---

## 3. M6 外交（`rules.diplomacy` / `ai_profiles.<name>.alliance`）

### 3.1 `rules.diplomacy`（`data/scenario.json`）

| キー | 型 | 範囲 | 既定値 | 内容 |
| :--- | :--- | :--- | :--- | :--- |
| `max_allies` | `u8` | `0..=16` | `1` | 1 陣営が結べる同盟の上限数 |
| `break_truce_days` | `u32` | `1..=36500` | `90` | 同盟破棄後に発生する停戦日数 |
| `alliance_proposal_days` | `u32` | `1..=3650` | `30` | プレイヤーへの同盟提案が期限切れになるまでの日数 |
| `reject_cooldown_days` | `u32` | `0..=36500` | `180` | 拒否・期限切れ後に再提案できない日数（`0`＝待ちなし） |
| `coalition_threshold` | `Fixed` | `0 < v <= 1` | `0.30` | 包囲網の標的になれる陸地支配率 |
| `coalition_dissolve_ratio` | `Fixed` | `0 <= v < coalition_threshold` | `0.20` | 標的の支配率がこれを下回ると包囲網が解散する比率 |

### 3.2 `ai_profiles.<name>.alliance`

| キー | 型 | 範囲 | 既定値 | 内容 |
| :--- | :--- | :--- | :--- | :--- |
| `propose` | `bool` | `true` / `false` | `false` | AI の月初「提案」と「破棄」の両方を有効化（`false` でも受諾判定は既定重みで動作） |
| `shared_enemy` | `Fixed` | `0..=100` | `40` | 共通の戦争相手がいる場合の加点 |
| `common_threat` | `Fixed` | `0..=100` | `25` | どちらかに隣接する脅威国（支配率 `threat_ratio` 以上・非同盟）がいる場合の加点 |
| `threat_ratio` | `Fixed` | `0 < v <= 1` | `0.25` | 共通の脅威とみなす支配率 |
| `strong_power` | `Fixed` | `0..=100` | `30` | 自分または相手が強国（支配率 `strong_ratio` 以上）の場合の減点（`-strong_power`） |
| `strong_ratio` | `Fixed` | `0 < v <= 1` | `0.35` | 強国とみなす支配率 |
| `neighbor` | `Fixed` | `-100..=100` | `-10` | 相手と隣接している場合の加減点（負値＝国境対立） |
| `per_ally` | `Fixed` | `0..=100` | `15` | 相手の既存同盟 1 つあたりの減点 |
| `threshold` | `Fixed` | `-100..=100` | `10` | 受諾閾値（**`score >= threshold` で受諾**） |

- **講和と符号が逆向き**: 講和は `score < threshold` で受諾だが、同盟は **`score >= threshold` で受諾**する。
- **参照プロファイル**: 受諾判定（`alliance_acceptance`）には、提案を受ける側（`target`）の陣営の AI プロファイルを使う。
- **内訳項目 `existing_allies`**: 判定結果の `factors.existing_allies` は「`target` の現在の同盟数 × (`-per_ally`)」の計算結果であり、JSON の設定キーではない。

### 3.3 AI の月初処理順（毎月 1 日）

`plan_diplomacy`（`crates/gsg-core/src/ai.rs`）は次の順に処理する。

1. **同盟破棄（`BreakAlliance`）**: `profile.alliance.propose == true` のとき、共通の敵も共通の脅威も無い同盟を 1 件だけ破棄し、**その日の残りの判断を即終了する**（旧同盟領への `MoveUnit` 失敗を防ぐため）。
2. **包囲網参加（`JoinCoalition`）**: 外交が有効なら**常時検討**する（プロファイルでのオン／オフ項目は無い）。未加盟で、自分の支配率が `coalition_threshold` 未満のとき、条件を満たす最大の脅威国への包囲網に入る。
3. **同盟提案（`ProposeAlliance`）**: `profile.alliance.propose == true` かつ同盟枠に空きがあるときのみ検討する（AI 候補を優先、無ければ人間候補へフォールバック）。

---

### 3.4 画面（国家ビュー）

外交の操作は、国ごとの画面（国家ビュー）にまとめてある。仕様は [`docs/nation_view_instructions.md`](nation_view_instructions.md)。

- 外交の窓は「一覧」と「国」の 2 ページ。一覧は国を選ぶ場所で、国旗・国名・支配率・関係のタグだけを出し、操作は置かない。`rules.diplomacy` があり包囲網の標的がいれば、一覧の上端に見出しと標的の行を出す。
- 国のページには、支配率・部隊の数・自国との関係、戦争・同盟・停戦・包囲網の相手、下端に自国ができる操作（宣戦布告、講和、同盟の提案・受諾・拒否・破棄、包囲網の参加・離脱）を出す。できない同盟と包囲網は理由を 1 行で出す。
- 入口は、上端の「外交」と「交戦」、一覧の行、外交マップの国、県パネルの国名の行、国のページの中の国名。
- `rules.diplomacy` のないシナリオでは、同盟と包囲網の行もボタンも出ない。

## 4. 式・効果・コマンド・コンソール・統計・セーブ

### 4.1 式（`crates/gsg-core/src/script/`）

| 記述 | 型 | 意味 |
| :--- | :--- | :--- |
| `allied_with(a, b)` | `bool` | `a` と `b` の最上位陣営が同盟しているか |
| `in_coalition(a, target)` | `bool` | `a` の最上位陣営が `target` への包囲網に加わっているか |
| `realm.ally_count` | `Fixed` | 陣営の同盟数（最上位でない Realm と無所属は `0`） |
| `realm.coalition_target` | `Realm` | 陣営（最上位）が加わっている包囲網の標的（無ければ `0`） |

### 4.2 スクリプト効果・`on_actions`（`crates/gsg-core/src/scripted.rs`）

外交系の効果は次の 8 種類。どれも束縛中の `realm` が行い、同じ名前の `SimCommand` と同じ検証を受ける。拒否されたら、その効果だけが失敗する（`ScriptEffectFailed`）。書き方と、対象を変える効果（`with`・`every`・`best`）は [docs/m4b2_reference.md](m4b2_reference.md) を参照。

| 効果 | 引数 | 内容 |
| :--- | :--- | :--- |
| `declare_war` | `target` | 宣戦する（停戦中・同盟中などは失敗） |
| `make_peace` | `target`, `terms?`（省略で `"white"`、`"cede_occupied"` で割譲） | 受諾判定なしで講和する |
| `propose_peace` | `target`, `terms?` | 講和を提案する。AI は即時に判定し、プレイヤーには提案として保留する（M7c-1） |
| `form_alliance` | `target` | 同盟を結ばせる。上限・停戦・待ち期間・受諾判定を飛ばす（M7c-1） |
| `propose_alliance` | `target` | 同盟を提案する。AI は即時に判定し、プレイヤーには提案として保留する（M7c-1） |
| `break_alliance` | `target` | 同盟を破棄し、`break_truce_days` の停戦を始める（M7c-1） |
| `join_coalition` | `target`（包囲網の標的） | `target` への包囲網に加わる（M7c-1） |
| `leave_coalition` | `target`（包囲網の標的） | `target` への包囲網から抜ける（M7c-1） |

```json
{ "effect": "make_peace", "target": "@KIN", "terms": "cede_occupied" }
{ "effect": "join_coalition", "target": "@KAN" }
```

- `target` は realm 型の式。`rules.diplomacy` の無いシナリオでは、同盟と包囲網の 5 種類は `DiplomacyDisabled` で失敗する。
- 提案への回答（`respond_peace`・`respond_alliance`）を行う効果は無い。

外交に関わる `on_actions` は次の 2 つ。

| フック | いつ | `realm` と `other` |
| :--- | :--- | :--- |
| `on_war_declared` | 宣戦のとき（自動参戦を含む） | 両者について 1 回ずつ。相手が `other` |
| `on_peace`（M7c-1） | 講和が成立したとき（`WorldEvent::PeaceConcluded`） | 両者について 1 回ずつ（ID の小さい方から）。相手が `other` |

- `on_peace` は、`make_peace` のコマンドと効果、受諾された講和の提案のどれで講和しても走る。併合・属国化・降伏による戦争の自動終了では走らない。
- **同盟と包囲網のフック（成立・破棄・加盟・解散）は無い。** フックの一覧は [docs/architecture.md](architecture.md) の `on_actions` を参照。

### 4.3 `SimCommand` JSON 形式（`crates/gsg-core/src/command.rs`）

すべて内部タグ形式（`kind` は snake_case、陣営 ID は数値）。

| `kind` | フィールド | 備考 |
| :--- | :--- | :--- |
| `make_peace` | `a`, `b`, `terms?` (`"white"` / `"cede_occupied"`) | 即座に講和 |
| `propose_peace` | `from`, `to`, `terms?` | AI は即時判定、プレイヤーには保留 |
| `respond_peace` | `from`, `to`, `accept` (`bool`) | `from` からの講和提案に `to` が回答 |
| `form_alliance` | `a`, `b` | 開発者用（上限・停戦・待ち期間・受諾判定を飛ばす） |
| `propose_alliance` | `from`, `to` | AI は即時判定、プレイヤーには保留 |
| `respond_alliance` | `from`, `to`, `accept` (`bool`) | `from` からの同盟提案に `to` が回答 |
| `break_alliance` | `a`, `b` | 同盟を破棄し `break_truce_days` の停戦開始 |
| `join_coalition` | `realm`, `target` | `target` への包囲網に参加 |
| `leave_coalition` | `realm`, `target` | `target` への包囲網から離脱 |

例: `{"kind":"propose_alliance","from":1,"to":2}`

### 4.4 コンソールコマンド（`crates/gsg-core/src/console_parser.rs`）

コマンド名と国タグは大文字・小文字を区別しない。講和の条件引数は省略または `white`（白紙）、`cede`（正規名）または `cede_occupied`（受理）。応答の `<yes|no>` は `yes` / `y` / `accept` と `no` / `n` / `reject` を受理。

| 正規コマンド | 別名 | 引数 | 内容 |
| :--- | :--- | :--- | :--- |
| `peace` | — | `<TAG> <TAG> [cede\|white]` | 講和する（`cede` / `cede_occupied` で割譲） |
| `propose` | `propose_peace` | `<FROM> <TO> [cede\|white]` | 講和を提案する |
| `respond` | `respond_peace` | `<FROM> <TO> <yes\|no>` | 講和提案に回答する |
| `ally` | `form_alliance` | `<TAG> <TAG>` | 同盟を結ばせる（開発者用・条件飛ばし） |
| `propose_ally` | `propose_alliance` | `<FROM> <TO>` | 同盟を提案する |
| `respond_ally` | `respond_alliance` | `<FROM> <TO> <yes\|no>` | 同盟提案に回答する |
| `unally` | `break_alliance` | `<TAG> <TAG>` | 同盟を破棄する（停戦開始） |
| `coalition` | `join_coalition` | `<TAG> <TARGET>` | `TARGET` への包囲網に参加 |
| `leave_coalition` | — | `<TAG> <TARGET>` | `TARGET` への包囲網から離脱 |

### 4.5 `observe` / `gsg-mcp` 統計キー（`crates/gsg-cli/src/observe.rs`）

外交統計（`diplomacy`）は次の 10 キーで出力される（講和統計 `peace_duration` / `peace_terms` / `peace_answers` とは別系統）。

| キー | 内容 |
| :--- | :--- |
| `games_with_alliance` | 同盟が 1 件以上成立した対局数 |
| `games_with_coalition` | 包囲網への参加が 1 件以上起きた対局数 |
| `alliances_formed` | 同盟成立の合計回数 |
| `alliances_formed_mean_x10` | 1 局あたり平均同盟成立数の 10 倍 |
| `alliances_broken` | 同盟破棄の合計回数 |
| `alliance_calls_to_arms` | 同盟による自動参戦の合計回数 |
| `coalitions_joined` | 包囲網参加の合計回数 |
| `coalitions_joined_mean_x10` | 1 局あたり平均包囲網参加数の 10 倍 |
| `coalitions_dissolved` | 包囲網解散の合計回数 |
| `coalition_wars_triggered` | 包囲網による自動参戦の合計回数 |

### 4.6 セーブ形式・ハッシュ互換性

- **現行セーブ形式**: `SAVE_FORMAT_VERSION = 10`（読込対応: **v5〜v10**、`crates/gsg-core/src/save.rs`）。
  - **v8**（M5b Step 1）: `owner_overrides`・`truces`（空なら書かない）
  - **v9**（M5b Step 2）: `war_started`・`peace_proposals`（空なら書かない）
  - **v10**（M6）: `alliances`・`alliance_proposals`・`alliance_cooldowns`・`coalitions`（空なら書かない）
  - 旧バージョンのセーブに上位版のフィールドが混入している場合や、`rules.diplomacy` が無いシナリオのセーブに同盟・包囲網が含まれている場合はロード時に拒否される。
- **状態ハッシュ**: `STATE_HASH_VERSION = 7` のまま（バージョン番号は上がっていない）。v8〜v10 の各フィールドは非空のときだけ条件節としてハッシュ末尾へ追記される。

---

## 5. 実例 JSON 抜粋

実際の運用例は [assets/japan_regions/data/scenario.json](../assets/japan_regions/data/scenario.json) を参照。

```json
{
  "rules": {
    "capital_tag": "capital",
    "truce_days": 90,
    "diplomacy": {
      "max_allies": 1,
      "break_truce_days": 90,
      "alliance_proposal_days": 30,
      "reject_cooldown_days": 180,
      "coalition_threshold": 0.3,
      "coalition_dissolve_ratio": 0.2
    }
  },
  "ai_profiles": {
    "default": {
      "peace": {
        "propose": true,
        "per_year": 0.5,
        "min_days": 120
      },
      "alliance": {
        "propose": true,
        "shared_enemy": 40,
        "common_threat": 25,
        "threat_ratio": 0.4,
        "strong_power": 30,
        "strong_ratio": 0.2,
        "neighbor": -10,
        "per_ally": 15,
        "threshold": 50
      }
    }
  }
}
```
