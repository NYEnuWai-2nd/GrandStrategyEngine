//! セーブデータ [`WorldSave`] (serde JSON) と [`World::to_save`] / [`World::apply_save`]。
//!
//! # 保存する範囲
//! **動的状態だけ** を保存する: `tick`・PRNG の内部状態・`states[].owner`・`provinces[].controller`・
//! `realms[].parent`・ユニット (兵力・移動を含む)・`next_unit_id`・戦争・戦闘・`next_battle_id`・
//! 各 Realm の資源 (`realms[].stockpile`)・決着 (`match_outcome`。v2 で追加)・AI 担当 (`ai_realms`)・
//! AI の目標の記憶 (`ai_orders`。v3 で追加)・脱落の印 (`eliminated_realms`。v4 で追加)。
//! マップ・画素・名前・色・ルールなどの静的データは含めず、ロード先の `World` (同じアセットから
//! 読み込んだもの) のものを使う。アセットが同じであることは `data_hash` で照合する
//! (`World::data_hash` は所有・占領・宗主も含みプレイ中に変わるので、ロード時に控えた
//! [`World::asset_data_hash`] を使う)。
//!
//! 対象は `World::state_hash` ([`STATE_HASH_VERSION`]) と同じ。**動的状態を足したら
//! `state_hash` と `WorldSave` の両方に入れる** (`test_support::assert_save_load_trajectory_eq`
//! の継続軌跡テストで入れ忘れを検出する)。
//!
//! # JSON
//! `u64` のハッシュと PRNG の状態語はリプレイと同じく `"0x"` + 16 桁の 16 進文字列で書く
//! (JSON の数値精度で壊れないように)。tick は数値のまま。兵力・移動の進捗は `Fixed` の文字列表現。
//!
//! ```json
//! {
//!   "save_format_version": 4,
//!   "state_hash_version": 6,
//!   "data_hash": "0x1234abcd5678ef90",
//!   "expected_state_hash": "0x0fedcba987654321",
//!   "tick": 60,
//!   "rng": ["0x...", "0x...", "0x...", "0x..."],
//!   "states": [{ "id": 0, "owner": 0 }, { "id": 1, "owner": 1 }],
//!   "provinces": [{ "id": 0, "controller": null }, { "id": 1, "controller": 1 }],
//!   "realms": [{ "id": 0, "parent": null, "stockpile": "0" }, { "id": 1, "parent": null, "stockpile": "12.5" }],
//!   "units": [{ "id": 1, "owner": 1, "location": 29, "strength": "87.5",
//!               "movement": { "path": [27], "progress": "1250" } }],
//!   "next_unit_id": 7,
//!   "wars": [[1, 2]],
//!   "battles": [{ "id": 1, "province": 27, "attackers": [1], "defenders": [4], "start_tick": 47 }],
//!   "next_battle_id": 2,
//!   "match_outcome": null,
//!   "ai_realms": [2, 3],
//!   "ai_orders": [{ "unit": 4, "target": 27, "attack": true, "battle": null }],
//!   "eliminated_realms": [4],
//!   "variables": [{ "variable": "realm.morale", "target": 1, "value": { "fixed": "1.2" } }]
//! }
//! ```
//!
//! `match_outcome` は決着後 `{ "winner": 1, "reason": "land_control", "tick": 480 }`
//! (`reason` は `land_control` / `elimination` / `time_limit`)。
//!
//! ```text
//! v1 → v2 (M4a Step 3): realms[].stockpile と match_outcome を追加
//! v2 → v3 (M4a Step 4): ai_realms と ai_orders を追加
//! v3 → v4 (M4a Step 7): eliminated_realms を追加
//! v4 → v5 (M4b-1): variables (カスタム変数のうち既定値と違う値) を追加
//! v5 → v6 (M5a): modifiers (陣営に動的に付いた修正値。無ければ書かない) を追加
//! v6 → v7 (M5a Step 4): temporary_capitals (臨時首都) と ai_war_jitter (AI の宣戦の閾値の揺らぎ) を追加
//!   (どちらも無ければ書かない)
//! v7 → v8 (M5b Step 1): owner_overrides (県ごとの所有の上書き) と truces (停戦) を追加
//!   (どちらも無ければ書かない。v7 は「上書き・停戦なし」として読む)
//! v8 → v9 (M5b Step 2): war_started (戦争の開始日) と peace_proposals (プレイヤーへの講和の提案) を追加
//!   (どちらも無ければ書かない。v8 は「どちらも無し」として読む)
//! v9 → v10 (M6): alliances (同盟)・alliance_proposals (同盟の提案)・alliance_cooldowns (提案の待ち期間)・
//!   coalitions (包囲網) を追加 (どれも無ければ書かない。v9 は「どれも無し」として読む。`rules.diplomacy` の
//!   無いシナリオのセーブにあれば拒否する)
//! v10 → v11 (M7c-2): place_modifiers (ステートと県に付いた修正値)・held_modifiers (日次に評価した条件と強さ)・
//!   stat_bases (日次に評価した数値の基礎値) を追加 (どれも無ければ書かない。v10 は「どれも無し」として読む)
//! v11 → v12 (M7d-1): active_projects (進行中のプロジェクト)・project_done (完了した回数) を追加
//!   (どちらも無ければ書かない。v11 は「どちらも無し」として読む)
//! v12 → v13 (M7d-2): buildings (施設のレベル) を追加 (無ければ書かない。v12 は「無し」として読む)
//! ```
//!
//! `place_modifiers` の 1 件は `{ "place": { "state": 3 }, "id": "devastated", "until_day": 120, "source": "..." }`、
//! `held_modifiers` の 1 件は `{ "id": "war_exhausted", "targets": [{ "target": 1, "strengths": ["-0.2"] }] }`
//! (`target` は修正値のスコープの ID)、`stat_bases` の 1 件は `{ "id": "morale", "values": ["0", "1.5"] }`
//! (ID 0 からの全件) ([`crate::stats`])。
//!
//! `active_projects` の 1 件は `{ "realm": 1, "project": "build_factory", "target": { "state": 3 }, "progress": "12.5",
//! "start_day": 40 }` (対象の無いものは `target` を書かない)、`project_done` の 1 件は
//! `{ "realm": 1, "project": "build_factory", "count": 2 }` ([`crate::projects`])。
//!
//! `buildings` の 1 件は `{ "place": { "state": 3 }, "building": "mill", "level": 2 }`。施設の効果の強さが式なら、
//! `held_modifiers` に id `building.<施設の id>` で入る (値はレベルを掛けた後。[`crate::buildings`])。
//!
//! `alliances` の 1 件は `{ "a": 1, "b": 2 }`、`alliance_proposals` の 1 件は `{ "from": 2, "to": 1, "expires_day": 150 }`、
//! `alliance_cooldowns` の 1 件は `{ "a": 1, "b": 3, "until_day": 300 }`、`coalitions` の 1 件は
//! `{ "target": 1, "members": [3, 4] }` ([`crate::diplomacy`])。
//!
//! `war_started` の 1 件は `{ "a": 1, "b": 2, "day": 120, "front_moved": 180 }` (戦争中の組だけ。
//! `front_moved` は戦線が最後に動いた日)、`peace_proposals` の 1 件は
//! `{ "from": 2, "to": 1, "terms": "cede_occupied", "expires_day": 150 }` ([`crate::peace`])。
//! v8 までのコードは `ai_profiles` の `peace` を読めない (そのシナリオのセーブは作れない) ので、
//! 同じ `data_hash` の v8 セーブには開始日も提案も無い。
//!
//! `owner_overrides` の 1 件は `{ "province": 12, "owner": 2 }`、`truces` の 1 件は
//! `{ "a": 1, "b": 2, "until_day": 400 }` ([`crate::cession`])。
//!
//! v6 のセーブは「臨時首都なし」として読む (v6 の時点のアセットには `rules.capital_tag` が無いので、
//! 同じ `data_hash` なら臨時首都は常に無い)。`temporary_capitals` の 1 件は `{ "realm": 1, "province": 14 }`。
//!
//! v5 のセーブも読める (同じ `data_hash` なら「動的な修正値なし」として。v5 の時点のアセットには
//! `modifiers.json` が無いので、`state_hash` も同じになる)。
//!
//! `modifiers` の 1 件は `{ "realm": 1, "id": "capital_lost", "until_day": 120, "source": "on_province_controller_changed" }`
//! (`until_day` は `null` で無期限)。
//!
//! `variables` の値は型の名前をキーにした 1 要素のオブジェクト (`{"fixed": "1.5"}`・`{"bool": true}`・
//! `{"token": "war"}`・`{"realm": 2}` など)。Token は名前で持つので、`tokens` の宣言順を変えても読める。

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ai::AiOrder;
use crate::data_hash::STATE_HASH_VERSION;
use crate::fixed::Fixed;
use crate::projects::{ProjectProgress, ProjectTarget};
use crate::replay::{format_hash, hex_u64};
use crate::rng::SimRng;
use crate::types::{
    Battle, BattleId, MatchOutcome, ModifierPlace, Movement, ProvinceId, ProvinceKind, RealmId, StateId, Unit,
    UnitId,
};
use crate::script::Value;
use crate::world::World;

/// 現行のセーブ形式。
/// v1: M4a Step 1。v2: M4a Step 3 (`realms[].stockpile` と `match_outcome`)。
/// v3: M4a Step 4 (`ai_realms` と `ai_orders`)。v4: M4a Step 7 (`eliminated_realms`)。
/// v5: M4b-1 (`variables`)。v6: M5a (`modifiers`。動的な修正値)。
/// v7: M5a Step 4 (`temporary_capitals` と `ai_war_jitter`)。v8: M5b Step 1 (`owner_overrides` と `truces`)。
/// v9: M5b Step 2 (`war_started` と `peace_proposals`)。
/// v10: M6 (`alliances`・`alliance_proposals`・`alliance_cooldowns`・`coalitions`)。
/// v11: M7c-2 (`place_modifiers`・`held_modifiers`・`stat_bases`)。
/// v12: M7d-1 (`active_projects`・`project_done`)。
/// v13: M7d-2 (`buildings`)。
pub const SAVE_FORMAT_VERSION: u32 = 13;
/// 読める最も古いセーブ形式 (v5 は「動的な修正値なし」として読む)。
pub const OLDEST_SUPPORTED_SAVE_FORMAT_VERSION: u32 = 5;

/// `[u64; 4]` (PRNG の状態語) を `"0x..."` 文字列 4 個の配列で (de)serialize する serde 補助。
mod hex_u64_array4 {
    use serde::{de, ser::SerializeSeq, Deserialize, Deserializer, Serializer};

    use crate::replay::{format_hash, parse_hash};

    pub fn serialize<S: Serializer>(value: &[u64; 4], s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(value.len()))?;
        for word in value {
            seq.serialize_element(&format_hash(*word))?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u64; 4], D::Error> {
        let texts = Vec::<String>::deserialize(d)?;
        if texts.len() != 4 {
            return Err(de::Error::custom(format!(
                "rng は 16 進文字列 4 個の配列で書いてください / expected 4 hex strings, got {}",
                texts.len()
            )));
        }
        let mut out = [0u64; 4];
        for (slot, text) in out.iter_mut().zip(&texts) {
            *slot = parse_hash(text).ok_or_else(|| {
                de::Error::custom(format!(
                    "rng の要素は \"0x\" + 1〜16 桁の 16 進文字列で書いてください / expected a hex string, got {text:?}"
                ))
            })?;
        }
        Ok(out)
    }
}

/// ステートの動的状態 (`owner`)。`id` は `World::states` の添字と一致する。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedState {
    pub id: StateId,
    pub owner: RealmId,
}

/// プロヴィンスの動的状態 (`controller`。`null` を区別する)。`id` は `World::provinces` の添字と一致する。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedProvince {
    pub id: ProvinceId,
    pub controller: Option<RealmId>,
}

/// Realm の動的状態 (`parent` と資源)。`id` は `World::realms` の添字と一致する。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedRealm {
    pub id: RealmId,
    pub parent: Option<RealmId>,
    /// 資源 (`Fixed` の文字列表現。資源の仕組みが無効なら常に 0)。
    pub stockpile: Fixed,
    /// M4d: 既定の資源以外の資源の量 (`resources.json` の 2 つ目からの順)。資源が 1 種類なら書かない。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<Fixed>,
}

/// ユニットの移動状態 ([`Movement`] と同じ)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedMovement {
    pub path: Vec<ProvinceId>,
    pub progress: Fixed,
}

/// ユニット ([`Unit`] と同じ)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedUnit {
    pub id: UnitId,
    pub owner: RealmId,
    pub location: ProvinceId,
    pub strength: Fixed,
    pub movement: Option<SavedMovement>,
    /// M4d: 部隊の種類の添字 (先頭の種類 0 なら書かない)。
    #[serde(default, skip_serializing_if = "is_first_unit_type")]
    pub unit_type: crate::catalog::UnitTypeId,
}

fn is_first_unit_type(t: &crate::catalog::UnitTypeId) -> bool {
    t.0 == 0
}

/// 戦闘 ([`Battle`] と同じ)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedBattle {
    pub id: BattleId,
    pub province: ProvinceId,
    pub attackers: Vec<UnitId>,
    pub defenders: Vec<UnitId>,
    pub start_tick: u64,
}

/// AI の目標の記憶 1 件 ([`AiOrder`] と `UnitId`)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedAiOrder {
    pub unit: UnitId,
    pub target: ProvinceId,
    pub attack: bool,
    pub battle: Option<BattleId>,
}

/// セーブデータ。`World` の動的状態だけを持つ (モジュール説明を参照)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldSave {
    /// 形式バージョン ([`SAVE_FORMAT_VERSION`])。
    pub save_format_version: u32,
    /// 保存時の [`STATE_HASH_VERSION`]。`expected_state_hash` の計算方法が同じことを保証する。
    pub state_hash_version: u32,
    /// 保存した World のアセットの `data_hash` ([`World::asset_data_hash`]。JSON では `"0x..."`)。
    #[serde(with = "hex_u64")]
    pub data_hash: u64,
    /// 保存時の `World::state_hash` (JSON では `"0x..."`)。ロード後の状態と一致しなければ拒否する。
    #[serde(with = "hex_u64")]
    pub expected_state_hash: u64,
    pub tick: u64,
    /// PRNG の内部状態 ([`SimRng::state`]。JSON では `"0x..."` 4 個)。
    #[serde(with = "hex_u64_array4")]
    pub rng: [u64; 4],
    /// 全ステート (ID 0 の海域ダミーを含む、ID 順)。
    pub states: Vec<SavedState>,
    /// 全プロヴィンス (ID 0 を含む、ID 順)。
    pub provinces: Vec<SavedProvince>,
    /// 全 Realm (ID 0 の無所属を含む、ID 順)。
    pub realms: Vec<SavedRealm>,
    /// ユニット (`UnitId` 昇順)。
    pub units: Vec<SavedUnit>,
    pub next_unit_id: u32,
    /// 戦争中の最上位 Realm のペア (`[小さい ID, 大きい ID]`、昇順)。
    pub wars: Vec<(RealmId, RealmId)>,
    /// 進行中の戦闘 (`BattleId` 昇順)。
    pub battles: Vec<SavedBattle>,
    pub next_battle_id: u32,
    /// 決着 (未決着は `null`)。
    pub match_outcome: Option<MatchOutcome>,
    /// AI が担当する Realm (ID 昇順)。
    pub ai_realms: Vec<RealmId>,
    /// AI の目標の記憶 (`unit` 昇順)。
    pub ai_orders: Vec<SavedAiOrder>,
    /// `RealmEliminated` を出し済みの陣営 (ID 昇順)。
    pub eliminated_realms: Vec<RealmId>,
    /// カスタム変数のうち既定値と違う値 (`(変数の宣言順, 持ち主)` 昇順)。
    pub variables: Vec<SavedVariable>,
    /// M4b-2: 決定の最後の実行日 (`(陣営, 決定の宣言順)` 昇順。`events.json` が無ければ空で、書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decision_uses: Vec<SavedScriptedDay>,
    /// M4b-2: イベントの最後の発火日 (`(陣営, イベントの宣言順)` 昇順)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub event_fires: Vec<SavedScriptedDay>,
    /// M4b-2: 保留中のイベント (ID 昇順)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_events: Vec<SavedPendingEvent>,
    /// M4b-2: 次に採番する保留の ID。
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub next_pending_event: u32,
    /// M5a (v6): 動的な修正値 (`(陣営, 修正値の番号)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<SavedModifier>,
    /// M5a Step 4 (v7): 臨時首都 (陣営 ID 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub temporary_capitals: Vec<SavedTemporaryCapital>,
    /// M5a Step 4 (v7): AI の宣戦の閾値の揺らぎ (`index == RealmId.0`。まだ引いていない・揺らぎを使わない
    /// シナリオでは空で、書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_war_jitter: Vec<Fixed>,
    /// M5b (v8): 県ごとの所有の上書き (州 ID 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owner_overrides: Vec<SavedOwnerOverride>,
    /// M5b (v8): 停戦 (`(a, b)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub truces: Vec<SavedTruce>,
    /// M5b Step 2 (v9): 戦争の開始日 (`(a, b)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub war_started: Vec<SavedWarStart>,
    /// M5b Step 2 (v9): プレイヤーへの講和の提案 (`(from, to)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peace_proposals: Vec<SavedPeaceProposal>,
    /// M6 (v10): 同盟 (`(a, b)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alliances: Vec<SavedAlliance>,
    /// M6 (v10): プレイヤーへの同盟の提案 (`(from, to)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alliance_proposals: Vec<SavedAllianceProposal>,
    /// M6 (v10): 同盟の提案の待ち期間 (`(a, b)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alliance_cooldowns: Vec<SavedAllianceCooldown>,
    /// M6 (v10): 包囲網 (標的の昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coalitions: Vec<SavedCoalition>,
    /// M7c-2 (v11): ステートと県に付いた修正値 (`(修正値の番号, 実体)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub place_modifiers: Vec<SavedPlaceModifier>,
    /// M7c-2 (v11): 日次に評価した修正値の条件と強さ (修正値の番号の昇順。効いている実体が無いものは書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held_modifiers: Vec<SavedHeldModifier>,
    /// M7c-2 (v11): 日次に評価した数値の基礎値 (数値の番号の昇順。式で決まるものだけ)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stat_bases: Vec<SavedStatBases>,
    /// M7d-1 (v12): 進行中のプロジェクト (`(陣営, プロジェクトの番号, 対象)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_projects: Vec<SavedActiveProject>,
    /// M7d-1 (v12): プロジェクトを完了した回数 (`(陣営, プロジェクトの番号)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_done: Vec<SavedProjectDone>,
    /// M7d-2 (v13): 施設のレベル (`(施設の番号, 実体)` 昇順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buildings: Vec<SavedBuilding>,
}

/// セーブの施設 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedBuilding {
    pub place: ModifierPlace,
    pub building: String,
    /// レベル (1 以上)。
    pub level: u32,
}

/// セーブの進行中のプロジェクト 1 件 (止まっているかどうかは持たない)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedActiveProject {
    pub realm: RealmId,
    pub project: String,
    #[serde(default, skip_serializing_if = "ProjectTarget::is_none")]
    pub target: ProjectTarget,
    pub progress: Fixed,
    pub start_day: u64,
}

/// セーブのプロジェクトを完了した回数 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedProjectDone {
    pub realm: RealmId,
    pub project: String,
    pub count: u32,
}

/// セーブの、ステートと県の修正値 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPlaceModifier {
    pub place: ModifierPlace,
    pub id: String,
    pub until_day: Option<u64>,
    pub source: String,
}

/// セーブの、日次に評価した修正値 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedHeldModifier {
    pub id: String,
    /// 効いている実体 (ID 昇順)。
    pub targets: Vec<SavedHeldTarget>,
}

/// [`SavedHeldModifier`] の実体 1 つ。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedHeldTarget {
    /// 修正値のスコープの ID。
    pub target: u16,
    /// 式で決まる強さ (修正値の `effects` に書いた順。無ければ書かない)。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strengths: Vec<Fixed>,
}

/// セーブの、日次に評価した数値の基礎値 1 件 (`values` は ID 0 からの全件)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedStatBases {
    pub id: String,
    pub values: Vec<Fixed>,
}

/// セーブの同盟 1 件 (`a < b` の最上位陣営の組)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedAlliance {
    pub a: RealmId,
    pub b: RealmId,
}

/// セーブの同盟の提案 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedAllianceProposal {
    pub from: RealmId,
    pub to: RealmId,
    pub expires_day: u64,
}

/// セーブの同盟の提案の待ち期間 1 件 (`a < b`。`until_day` から提案できる)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedAllianceCooldown {
    pub a: RealmId,
    pub b: RealmId,
    pub until_day: u64,
}

/// セーブの包囲網 1 件 (加盟国は ID 昇順で空でない)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedCoalition {
    pub target: RealmId,
    pub members: Vec<RealmId>,
}

/// セーブの戦争の開始日 1 件 (`a < b` の最上位陣営の組)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedWarStart {
    pub a: RealmId,
    pub b: RealmId,
    pub day: u64,
    pub front_moved: u64,
}

/// セーブの講和の提案 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPeaceProposal {
    pub from: RealmId,
    pub to: RealmId,
    #[serde(default, skip_serializing_if = "crate::cession::PeaceTerms::is_white")]
    pub terms: crate::cession::PeaceTerms,
    pub expires_day: u64,
}

/// セーブの県ごとの所有の上書き 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedOwnerOverride {
    pub province: ProvinceId,
    pub owner: RealmId,
}

/// セーブの停戦 1 件 (`a < b` の最上位陣営の組と、明ける日 `GameClock::day_index`)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTruce {
    pub a: RealmId,
    pub b: RealmId,
    pub until_day: u64,
}

/// セーブの臨時首都 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTemporaryCapital {
    pub realm: RealmId,
    pub province: ProvinceId,
}

/// セーブの動的な修正値 1 件 (id は修正値の id)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedModifier {
    pub realm: RealmId,
    pub id: String,
    pub until_day: Option<u64>,
    pub source: String,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// セーブの決定の実行日・イベントの発火日 1 件 (id は決定・イベントの id)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedScriptedDay {
    pub realm: RealmId,
    pub id: String,
    pub day: u64,
}

/// セーブの保留中のイベント 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPendingEvent {
    pub id: u32,
    pub realm: RealmId,
    pub event: String,
    pub day: u64,
}

/// セーブのカスタム変数 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedVariable {
    /// 完全な名前 (`realm.morale`)。
    pub variable: String,
    /// 持ち主の ID (global は `null`)。
    pub target: Option<u32>,
    pub value: SavedValue,
}

/// セーブの値 (Token は名前で持つ)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedValue {
    Fixed(Fixed),
    Bool(bool),
    Token(String),
    Realm(RealmId),
    Province(ProvinceId),
    State(StateId),
    Unit(UnitId),
}

/// [`World::apply_save`] の失敗。どの失敗でも `World` は変更されない。
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SaveError {
    #[error("未対応のセーブ形式 {found} です (対応: {supported}) / unsupported save format version")]
    UnsupportedVersion { found: u32, supported: u32 },
    #[error(
        "セーブの state_hash 版 {found} が現在の版 {supported} と一致しません / state hash version mismatch"
    )]
    StateHashVersionMismatch { found: u32, supported: u32 },
    #[error(
        "data_hash が一致しません: セーブ {} / 現在 {} (アセットが保存時と異なります) / data hash mismatch",
        format_hash(*expected),
        format_hash(*actual)
    )]
    DataHashMismatch { expected: u64, actual: u64 },
    #[error("セーブデータが不正です: {reason} / invalid save data")]
    Invalid { reason: String },
    #[error(
        "state_hash が一致しません: 期待 {} / ロード結果 {} (セーブデータが改変されています) / state hash mismatch",
        format_hash(*expected),
        format_hash(*actual)
    )]
    StateHashMismatch { expected: u64, actual: u64 },
}

impl WorldSave {
    /// 整形済み JSON 文字列。
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("WorldSave は常に JSON 化できる")
    }

    /// JSON 文字列から読む (BOM は無視)。内容の検査は [`World::apply_save`] で行う。
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text.trim_start_matches('\u{feff}'))
    }
}

/// 検査失敗の理由 (文字列) を返す補助。
fn invalid<T>(reason: impl Into<String>) -> Result<T, String> {
    Err(reason.into())
}

impl World {
    /// 現在の動的状態をセーブデータにする (アセットの `data_hash` と現在の `state_hash` を添える)。
    pub fn to_save(&self) -> WorldSave {
        WorldSave {
            save_format_version: SAVE_FORMAT_VERSION,
            state_hash_version: STATE_HASH_VERSION,
            data_hash: self.asset_data_hash(),
            expected_state_hash: self.state_hash(),
            tick: self.clock.tick,
            rng: self.rng().state(),
            states: self
                .states
                .iter()
                .map(|s| SavedState {
                    id: s.id,
                    owner: s.owner,
                })
                .collect(),
            provinces: self
                .provinces
                .iter()
                .map(|p| SavedProvince {
                    id: p.id,
                    controller: p.controller,
                })
                .collect(),
            realms: self
                .realms
                .iter()
                .map(|r| SavedRealm {
                    id: r.id,
                    parent: r.parent,
                    stockpile: self.stockpile(r.id),
                    resources: if self.catalog.resources.len() > 1 {
                        (1..self.catalog.resources.len())
                            .map(|k| self.stockpile_of(r.id, crate::catalog::ResourceId(k as u16)))
                            .collect()
                    } else {
                        Vec::new()
                    },
                })
                .collect(),
            units: self
                .units
                .iter()
                .map(|u| SavedUnit {
                    id: u.id,
                    owner: u.owner,
                    location: u.location,
                    strength: u.strength,
                    unit_type: u.unit_type,
                    movement: u.movement.as_ref().map(|mv| SavedMovement {
                        path: mv.path.clone(),
                        progress: mv.progress,
                    }),
                })
                .collect(),
            next_unit_id: self.next_unit_id,
            wars: self.wars.iter().copied().collect(),
            battles: self
                .battles
                .iter()
                .map(|b| SavedBattle {
                    id: b.id,
                    province: b.province,
                    attackers: b.attackers.clone(),
                    defenders: b.defenders.clone(),
                    start_tick: b.start_tick,
                })
                .collect(),
            next_battle_id: self.next_battle_id,
            match_outcome: self.match_outcome,
            ai_realms: self.ai_realms.iter().copied().collect(),
            ai_orders: self
                .ai_orders
                .iter()
                .map(|(&unit, o)| SavedAiOrder {
                    unit,
                    target: o.target,
                    attack: o.attack,
                    battle: o.battle,
                })
                .collect(),
            eliminated_realms: self.eliminated_realms.iter().copied().collect(),
            variables: self
                .variables
                .iter()
                .map(|(&(var, key), &value)| SavedVariable {
                    variable: self.script.vars[var as usize].name.clone(),
                    target: key.id(),
                    value: match value {
                        Value::Fixed(v) => SavedValue::Fixed(v),
                        Value::Bool(b) => SavedValue::Bool(b),
                        Value::Token(t) => SavedValue::Token(
                            self.script.token_name(t).unwrap_or_default().to_string(),
                        ),
                        Value::Realm(r) => SavedValue::Realm(r),
                        Value::Province(p) => SavedValue::Province(p),
                        Value::State(s) => SavedValue::State(s),
                        Value::Unit(u) => SavedValue::Unit(u),
                    },
                })
                .collect(),
            decision_uses: self
                .decision_uses
                .iter()
                .map(|(&(realm, d), &day)| SavedScriptedDay {
                    realm,
                    id: self.scripted.decisions[usize::from(d)].id.clone(),
                    day,
                })
                .collect(),
            event_fires: self
                .event_fires
                .iter()
                .map(|(&(realm, e), &day)| SavedScriptedDay {
                    realm,
                    id: self.scripted.events[usize::from(e)].id.clone(),
                    day,
                })
                .collect(),
            pending_events: self
                .pending_events
                .iter()
                .map(|p| SavedPendingEvent {
                    id: p.id,
                    realm: p.realm,
                    event: self.scripted.events[usize::from(p.event)].id.clone(),
                    day: p.day,
                })
                .collect(),
            next_pending_event: self.next_pending_event,
            modifiers: self
                .active_modifiers
                .iter()
                .map(|(&(realm, m), a)| SavedModifier {
                    realm,
                    id: self.modifiers.modifiers[usize::from(m)].id.clone(),
                    until_day: a.until_day,
                    source: a.source.clone(),
                })
                .collect(),
            temporary_capitals: self
                .temporary_capitals
                .iter()
                .map(|(&realm, &province)| SavedTemporaryCapital { realm, province })
                .collect(),
            ai_war_jitter: self.ai_war_jitter.clone(),
            owner_overrides: self
                .owner_overrides
                .iter()
                .map(|(&province, &owner)| SavedOwnerOverride { province, owner })
                .collect(),
            truces: self
                .truces
                .iter()
                .map(|(&(a, b), &until_day)| SavedTruce { a, b, until_day })
                .collect(),
            war_started: self
                .war_started
                .iter()
                .map(|(&(a, b), d)| SavedWarStart {
                    a,
                    b,
                    day: d.started,
                    front_moved: d.front_moved,
                })
                .collect(),
            peace_proposals: self
                .peace_proposals
                .iter()
                .map(|(&(from, to), p)| SavedPeaceProposal {
                    from,
                    to,
                    terms: p.terms,
                    expires_day: p.expires_day,
                })
                .collect(),
            alliances: self
                .alliances
                .iter()
                .map(|&(a, b)| SavedAlliance { a, b })
                .collect(),
            alliance_proposals: self
                .alliance_proposals
                .values()
                .map(|p| SavedAllianceProposal {
                    from: p.from,
                    to: p.to,
                    expires_day: p.expires_day,
                })
                .collect(),
            alliance_cooldowns: self
                .alliance_cooldowns
                .iter()
                .map(|(&(a, b), &until_day)| SavedAllianceCooldown { a, b, until_day })
                .collect(),
            coalitions: self
                .coalitions
                .iter()
                .map(|(&target, members)| SavedCoalition {
                    target,
                    members: members.iter().copied().collect(),
                })
                .collect(),
            place_modifiers: self
                .place_modifiers
                .iter()
                .filter_map(|(&(m, key), a)| {
                    Some(SavedPlaceModifier {
                        place: ModifierPlace::from_key(key)?,
                        id: self.modifiers.modifiers[usize::from(m)].id.clone(),
                        until_day: a.until_day,
                        source: a.source.clone(),
                    })
                })
                .collect(),
            held_modifiers: self
                .held
                .modifiers
                .iter()
                .zip(&self.modifiers.modifiers)
                .filter(|(held, _)| !held.is_empty())
                .map(|(held, md)| SavedHeldModifier {
                    id: md.id.clone(),
                    targets: held
                        .iter()
                        .map(|(key, strengths)| SavedHeldTarget {
                            target: key.id().unwrap_or(0) as u16,
                            strengths: strengths.to_vec(),
                        })
                        .collect(),
                })
                .collect(),
            stat_bases: self
                .held
                .bases
                .iter()
                .zip(&self.modifiers.stats)
                .filter(|(values, _)| !values.is_empty())
                .map(|(values, s)| SavedStatBases {
                    id: s.id.clone(),
                    values: values.clone(),
                })
                .collect(),
            active_projects: self
                .active_projects
                .iter()
                .map(|(&(realm, k, target), a)| SavedActiveProject {
                    realm,
                    project: self.projects.projects()[usize::from(k)].id.clone(),
                    target,
                    progress: a.progress,
                    start_day: a.start_day,
                })
                .collect(),
            project_done: self
                .project_done
                .iter()
                .map(|(&(realm, k), &count)| SavedProjectDone {
                    realm,
                    project: self.projects.projects()[usize::from(k)].id.clone(),
                    count,
                })
                .collect(),
            buildings: self
                .building_levels
                .iter()
                .filter_map(|(&(b, key), &level)| {
                    Some(SavedBuilding {
                        place: ModifierPlace::from_key(key)?,
                        building: self.buildings.buildings()[usize::from(b)].id.clone(),
                        level,
                    })
                })
                .collect(),
        }
    }

    /// セーブデータの動的状態を反映する。
    ///
    /// 手順: 形式バージョン → `state_hash` 版 → `data_hash` 照合 ([`World::asset_data_hash`] どうし。
    /// 所有・占領が変わった後の World にもロードできる) → **一時コピー上で** 状態を反映して
    /// 不変条件 (ID 範囲・昇順・戦闘参加ユニットの存在など) を検査 → `state_hash` が
    /// `expected_state_hash` と一致することを確認 → 成功したら `self` と入れ替えて LUT の dirty を立てる。
    /// **どこで失敗しても `self` は変更しない**。
    ///
    /// 静的データ (暦・ルールなど) と `id_grid` は `self` のものを使う (`data_hash` で同一性を保証)。
    pub fn apply_save(&mut self, save: &WorldSave) -> Result<(), SaveError> {
        if !(OLDEST_SUPPORTED_SAVE_FORMAT_VERSION..=SAVE_FORMAT_VERSION)
            .contains(&save.save_format_version)
        {
            return Err(SaveError::UnsupportedVersion {
                found: save.save_format_version,
                supported: SAVE_FORMAT_VERSION,
            });
        }
        if save.state_hash_version != STATE_HASH_VERSION {
            return Err(SaveError::StateHashVersionMismatch {
                found: save.state_hash_version,
                supported: STATE_HASH_VERSION,
            });
        }
        let actual = self.asset_data_hash();
        if actual != save.data_hash {
            return Err(SaveError::DataHashMismatch {
                expected: save.data_hash,
                actual,
            });
        }

        let mut staged = self.clone();
        staged
            .restore_dynamic(save)
            .and_then(|()| staged.check_save_invariants())
            .map_err(|reason| SaveError::Invalid { reason })?;
        let actual = staged.state_hash();
        if actual != save.expected_state_hash {
            return Err(SaveError::StateHashMismatch {
                expected: save.expected_state_hash,
                actual,
            });
        }
        staged.diagnostics.forget_reported();
        staged.lookup_dirty = true;
        *self = staged;
        Ok(())
    }

    /// M7d-1 (v12): 進行中のプロジェクトと完了した回数。v11 以前のセーブには無い (無しとして読む)。
    ///
    /// 対象は、種類が合い、実在することだけを検査する。所有を失っていても、次の日次処理で消えるまでは正当な状態。
    fn restore_projects(&mut self, save: &WorldSave) -> Result<(), String> {
        if save.save_format_version < 12 && !(save.active_projects.is_empty() && save.project_done.is_empty()) {
            return invalid("v11 以前のセーブに active_projects / project_done があります");
        }
        let data = std::sync::Arc::clone(&self.projects);
        let today = self.clock.day_index();
        let mut active = std::collections::BTreeMap::new();
        for (i, a) in save.active_projects.iter().enumerate() {
            let at = format!("active_projects[{i}]");
            let k = data
                .index(&a.project)
                .ok_or_else(|| format!("{at}: プロジェクト `{}` はありません", a.project))?;
            self.check_realm(a.realm).map_err(|e| format!("{at}: {e}"))?;
            let p = &data.projects()[k];
            if p.target_type != a.target.target_type() {
                return invalid(format!("{at}: 対象の種類が `{}` と合いません", a.project));
            }
            match a.target {
                ProjectTarget::None => Ok(()),
                ProjectTarget::State(s) => self.check_state(s),
                ProjectTarget::Province(p) => self.check_province(p),
                ProjectTarget::Realm(r) => self.check_realm(r),
            }
            .map_err(|e| format!("{at}: {e}"))?;
            if a.target == ProjectTarget::Realm(a.realm) {
                return invalid(format!("{at}: 自分の国が対象になっています"));
            }
            if a.progress < Fixed::ZERO || a.progress >= p.work || a.start_day > today {
                return invalid(format!("{at} の進み {} か始めた日 {} が不正です", a.progress, a.start_day));
            }
            let key = (a.realm, k as u16, a.target);
            if active.keys().next_back().is_some_and(|&prev| prev >= key) {
                return invalid(format!("{at} が昇順でない (または重複している) です"));
            }
            active.insert(
                key,
                ProjectProgress {
                    progress: a.progress,
                    start_day: a.start_day,
                },
            );
        }
        let mut done = std::collections::BTreeMap::new();
        for (i, d) in save.project_done.iter().enumerate() {
            let at = format!("project_done[{i}]");
            let k = data
                .index(&d.project)
                .ok_or_else(|| format!("{at}: プロジェクト `{}` はありません", d.project))?;
            self.check_realm(d.realm).map_err(|e| format!("{at}: {e}"))?;
            if d.count == 0 {
                return invalid(format!("{at} の回数が 0 です"));
            }
            let key = (d.realm, k as u16);
            if done.keys().next_back().is_some_and(|&prev| prev >= key) {
                return invalid(format!("{at} が昇順でない (または重複している) です"));
            }
            done.insert(key, d.count);
        }
        self.active_projects = active;
        self.project_done = done;
        Ok(())
    }

    /// M7d-2 (v13): 施設のレベル。v12 以前のセーブには無い (無しとして読む)。
    ///
    /// 最大レベルと枠は確かめない (後から枠が減ることがあるので、超えていても正当な状態)。
    fn restore_buildings(&mut self, save: &WorldSave) -> Result<(), String> {
        if save.save_format_version < 13 && !save.buildings.is_empty() {
            return invalid("v12 以前のセーブに buildings があります");
        }
        let data = std::sync::Arc::clone(&self.buildings);
        let mut levels = std::collections::BTreeMap::new();
        for (i, s) in save.buildings.iter().enumerate() {
            let at = format!("buildings[{i}]");
            let b = data
                .index(&s.building)
                .ok_or_else(|| format!("{at}: 施設 `{}` はありません", s.building))?;
            let key = s.place.key();
            if data.buildings()[b].scope != key.kind() || !self.is_evaluated_entity(key) || s.level == 0 {
                return invalid(format!("{at}: 施設 `{}` の場所かレベル {} が不正です", s.building, s.level));
            }
            let key = (b as u16, key);
            if levels.keys().next_back().is_some_and(|&prev| prev >= key) {
                return invalid(format!("{at} が昇順でない (または重複している) です"));
            }
            levels.insert(key, s.level);
        }
        self.building_levels = levels;
        Ok(())
    }

    /// M7c-2 (v11): ステートと県の修正値と、日次に評価した値。v10 以前のセーブには無い (無しとして読む)。
    fn restore_stats(&mut self, save: &WorldSave) -> Result<(), String> {
        if save.save_format_version < 11
            && !(save.place_modifiers.is_empty()
                && save.held_modifiers.is_empty()
                && save.stat_bases.is_empty())
        {
            return invalid("v10 以前のセーブに place_modifiers / held_modifiers / stat_bases があります");
        }
        let mods = std::sync::Arc::clone(&self.modifiers);
        let mut places = std::collections::BTreeMap::new();
        for (i, p) in save.place_modifiers.iter().enumerate() {
            let at = format!("place_modifiers[{i}]");
            let m = mods
                .index(&p.id)
                .ok_or_else(|| format!("{at}: 修正値 `{}` はありません", p.id))?;
            let md = &mods.modifiers[usize::from(m)];
            let key = p.place.key();
            if md.scope != key.kind() || md.when.is_some() || !self.is_evaluated_entity(key) {
                return invalid(format!("{at}: 修正値 `{}` はこの場所に付けられません", p.id));
            }
            if places.keys().next_back().is_some_and(|&k| k >= (m, key)) {
                return invalid(format!("{at} が昇順でない (または重複している) です"));
            }
            places.insert(
                (m, key),
                crate::modifiers::ActiveModifier {
                    until_day: p.until_day,
                    source: p.source.clone(),
                },
            );
        }
        self.place_modifiers = places;

        self.held.modifiers.iter_mut().for_each(|h| h.clear());
        let mut prev = None;
        for (i, h) in save.held_modifiers.iter().enumerate() {
            let at = format!("held_modifiers[{i}]");
            let m = mods
                .find(&h.id)
                .filter(|&m| mods.modifiers[usize::from(m)].is_evaluated())
                .ok_or_else(|| format!("{at}: `{}` は日次に評価する修正値ではありません", h.id))?;
            if prev.is_some_and(|p| p >= m) || h.targets.is_empty() {
                return invalid(format!("{at} が昇順でないか、重複しているか、空です"));
            }
            prev = Some(m);
            let md = &mods.modifiers[usize::from(m)];
            for t in &h.targets {
                let key = crate::script::ScopeKey::of(md.scope, t.target)
                    .filter(|_| t.target != 0 && usize::from(t.target) < self.entity_count(md.scope))
                    .ok_or_else(|| format!("{at}: 実体 {} は不正です", t.target))?;
                if t.strengths.len() != md.strengths.len() {
                    return invalid(format!(
                        "{at}: 強さの数 {} が修正値の {} と合いません",
                        t.strengths.len(),
                        md.strengths.len()
                    ));
                }
                let held = &mut self.held.modifiers[usize::from(m)];
                if held.keys().next_back().is_some_and(|&k| k >= key) {
                    return invalid(format!("{at}.targets が昇順でない (または重複している) です"));
                }
                held.insert(key, t.strengths.clone().into_boxed_slice());
            }
        }

        self.held.bases.iter_mut().for_each(|b| b.clear());
        let mut prev = None;
        for (i, b) in save.stat_bases.iter().enumerate() {
            let at = format!("stat_bases[{i}]");
            let s = mods
                .stat_index(&b.id)
                .filter(|&s| mods.stats[usize::from(s.0)].base_source.is_some())
                .ok_or_else(|| format!("{at}: `{}` は基礎値を評価する数値ではありません", b.id))?;
            if prev.is_some_and(|p| p >= s) {
                return invalid(format!("{at} が昇順でない (または重複している) です"));
            }
            prev = Some(s);
            if b.values.len() != self.entity_count(mods.stats[usize::from(s.0)].scope) {
                return invalid(format!("{at}: 値の数 {} が実体の数と合いません", b.values.len()));
            }
            self.held.bases[usize::from(s.0)] = b.values.clone();
        }
        Ok(())
    }

    /// 一時コピー (`self`) にセーブの動的状態を書き込む。件数・ID の対応と、ロード後に変わりえない
    /// 要素 (海域ダミーステートの所有者・無所属 Realm の宗主・陸地以外の `controller`) を検査する。
    fn restore_dynamic(&mut self, save: &WorldSave) -> Result<(), String> {
        let realm_count = self.realms.len();
        let realm_ok = |id: RealmId| usize::from(id.0) < realm_count;

        if save.states.len() != self.states.len() {
            return invalid(format!(
                "states の件数 {} がアセットの {} と一致しません",
                save.states.len(),
                self.states.len()
            ));
        }
        for (i, (st, saved)) in self.states.iter_mut().zip(&save.states).enumerate() {
            if usize::from(saved.id.0) != i {
                return invalid(format!("states[{i}].id が {} です (期待 {i})", saved.id));
            }
            if !realm_ok(saved.owner) {
                return invalid(format!("states[{i}].owner {} は存在しない Realm です", saved.owner));
            }
            if i == 0 && saved.owner != st.owner {
                return invalid("海域ダミーステート (ID 0) の owner は変更できません");
            }
            st.owner = saved.owner;
        }

        if save.provinces.len() != self.provinces.len() {
            return invalid(format!(
                "provinces の件数 {} がアセットの {} と一致しません",
                save.provinces.len(),
                self.provinces.len()
            ));
        }
        for (i, (prov, saved)) in self.provinces.iter_mut().zip(&save.provinces).enumerate() {
            if usize::from(saved.id.0) != i {
                return invalid(format!("provinces[{i}].id が {} です (期待 {i})", saved.id));
            }
            if let Some(c) = saved.controller {
                if !realm_ok(c) {
                    return invalid(format!(
                        "provinces[{i}].controller {c} は存在しない Realm です"
                    ));
                }
            }
            // controller の有無はアセットで決まり、陸地以外の controller はコマンド・tick 処理で変わらない。
            let fixed = prov.kind != ProvinceKind::Land || i == 0;
            if saved.controller.is_some() != prov.controller.is_some()
                || (fixed && saved.controller != prov.controller)
            {
                return invalid(format!(
                    "provinces[{i}].controller {:?} はこのプロヴィンスに設定できません (アセット上 {:?})",
                    saved.controller.map(|c| c.0),
                    prov.controller.map(|c| c.0)
                ));
            }
            prov.controller = saved.controller;
        }

        // M5b (v8): 県ごとの所有の上書き。v7 以前のセーブには無い (無しとして読む)。陸地・実在の陣営
        // (無所属以外)・州 ID 昇順で、正規化済み (`World::ownership_is_normalized`) でなければ拒否する。
        if save.save_format_version < 8 && !save.owner_overrides.is_empty() {
            return invalid("v7 以前のセーブに owner_overrides があります");
        }
        let mut overrides = std::collections::BTreeMap::new();
        for (i, o) in save.owner_overrides.iter().enumerate() {
            if overrides.keys().next_back().is_some_and(|&k| k >= o.province) {
                return invalid(format!(
                    "owner_overrides[{i}] が州の昇順でない (または重複している) です"
                ));
            }
            if o.owner.0 == 0 || !realm_ok(o.owner) {
                return invalid(format!("owner_overrides[{i}].owner {} は不正な Realm です", o.owner));
            }
            if self.province(o.province).is_none_or(|p| p.kind != ProvinceKind::Land) {
                return invalid(format!(
                    "owner_overrides[{i}].province {} は存在しないか陸地ではありません",
                    o.province
                ));
            }
            overrides.insert(o.province, o.owner);
        }
        self.owner_overrides = overrides;

        // M5b (v8): 停戦。`a < b`・実在の陣営 (無所属以外)・昇順・明ける日が今日より後。
        if save.save_format_version < 8 && !save.truces.is_empty() {
            return invalid("v7 以前のセーブに truces があります");
        }
        let today = crate::clock::GameClock {
            tick: save.tick,
            ..self.clock
        }
        .day_index();
        let mut truces = std::collections::BTreeMap::new();
        for (i, t) in save.truces.iter().enumerate() {
            if t.a.0 == 0 || !realm_ok(t.a) || !realm_ok(t.b) || t.a >= t.b {
                return invalid(format!("truces[{i}] の陣営の組 ({}, {}) が不正です", t.a, t.b));
            }
            if truces.keys().next_back().is_some_and(|&k| k >= (t.a, t.b)) {
                return invalid(format!("truces[{i}] が昇順でない (または重複している) です"));
            }
            if t.until_day <= today {
                return invalid(format!("truces[{i}] の明ける日 {} が過ぎています", t.until_day));
            }
            truces.insert((t.a, t.b), t.until_day);
        }
        self.truces = truces;

        if save.realms.len() != self.realms.len() {
            return invalid(format!(
                "realms の件数 {} がアセットの {} と一致しません",
                save.realms.len(),
                self.realms.len()
            ));
        }
        for (i, (realm, saved)) in self.realms.iter_mut().zip(&save.realms).enumerate() {
            if usize::from(saved.id.0) != i {
                return invalid(format!("realms[{i}].id が {} です (期待 {i})", saved.id));
            }
            if let Some(parent) = saved.parent {
                if !realm_ok(parent) {
                    return invalid(format!("realms[{i}].parent {parent} は存在しない Realm です"));
                }
                if usize::from(parent.0) == i {
                    return invalid(format!("realms[{i}].parent が自分自身です"));
                }
            }
            if i == 0 && saved.parent.is_some() {
                return invalid("無所属 (Realm 0) に宗主は設定できません");
            }
            realm.parent = saved.parent;
        }
        self.stockpiles = save.realms.iter().map(|r| r.stockpile).collect();
        let n_extra = self.catalog.resources.len() - 1;
        for (i, r) in save.realms.iter().enumerate() {
            if r.resources.len() != n_extra && !(r.resources.is_empty() && n_extra == 0) {
                return invalid(format!(
                    "realms[{i}].resources の件数 {} が資源の数 {n_extra} と合いません",
                    r.resources.len()
                ));
            }
        }
        self.extra_stockpiles = save
            .realms
            .iter()
            .map(|r| if n_extra == 0 { Vec::new() } else { r.resources.clone() })
            .collect();
        self.match_outcome = save.match_outcome;

        let rng = SimRng::from_state(save.rng)
            .ok_or_else(|| "rng の内部状態が全 0 です (xoshiro256** の禁止状態)".to_string())?;
        *self.rng_mut() = rng;
        self.clock.tick = save.tick;

        self.units = save
            .units
            .iter()
            .map(|u| Unit {
                id: u.id,
                owner: u.owner,
                location: u.location,
                movement: u.movement.as_ref().map(|mv| Movement {
                    path: mv.path.clone(),
                    progress: mv.progress,
                }),
                strength: u.strength,
                unit_type: u.unit_type,
            })
            .collect();
        self.next_unit_id = save.next_unit_id;

        let mut wars = BTreeSet::new();
        let mut prev: Option<(RealmId, RealmId)> = None;
        for (i, &(a, b)) in save.wars.iter().enumerate() {
            if !realm_ok(a) || !realm_ok(b) {
                return invalid(format!("wars[{i}] ({a}, {b}) に存在しない Realm があります"));
            }
            if a >= b {
                return invalid(format!("wars[{i}] ({a}, {b}) は [小さい ID, 大きい ID] の順で書いてください"));
            }
            if prev.is_some_and(|p| p >= (a, b)) {
                return invalid(format!("wars[{i}] ({a}, {b}) が昇順でない (または重複している) です"));
            }
            prev = Some((a, b));
            wars.insert((a, b));
        }
        self.wars = wars;

        // M5b Step 2 (v9): 戦争の開始日 (戦争中の組だけ・今日以前) と講和の提案 (戦争中の組・組ごとに 1 件・
        // 期限が今日より後)。v8 以前のセーブには無い (無しとして読む)。
        if save.save_format_version < 9
            && (!save.war_started.is_empty() || !save.peace_proposals.is_empty())
        {
            return invalid("v8 以前のセーブに war_started / peace_proposals があります");
        }
        let today = crate::clock::GameClock {
            tick: save.tick,
            ..self.clock
        }
        .day_index();
        let mut war_started = std::collections::BTreeMap::new();
        for (i, w) in save.war_started.iter().enumerate() {
            if !self.wars.contains(&(w.a, w.b)) {
                return invalid(format!("war_started[{i}] ({}, {}) は戦争中の組ではありません", w.a, w.b));
            }
            if war_started.keys().next_back().is_some_and(|&k| k >= (w.a, w.b)) {
                return invalid(format!("war_started[{i}] が昇順でない (または重複している) です"));
            }
            if w.day > w.front_moved || w.front_moved > today {
                return invalid(format!(
                    "war_started[{i}] の日 ({}, {}) は 開始日 <= 戦線が動いた日 <= 今日 が必要です",
                    w.day, w.front_moved
                ));
            }
            war_started.insert(
                (w.a, w.b),
                crate::peace::WarDates {
                    started: w.day,
                    front_moved: w.front_moved,
                },
            );
        }
        self.war_started = war_started;
        let mut proposals = std::collections::BTreeMap::new();
        for (i, p) in save.peace_proposals.iter().enumerate() {
            let pair = if p.from < p.to { (p.from, p.to) } else { (p.to, p.from) };
            if p.from.0 == 0 || p.to.0 == 0 || !self.wars.contains(&pair) {
                return invalid(format!(
                    "peace_proposals[{i}] ({}, {}) は戦争中の組ではありません",
                    p.from, p.to
                ));
            }
            if proposals.keys().next_back().is_some_and(|&k| k >= (p.from, p.to)) {
                return invalid(format!("peace_proposals[{i}] が昇順でない (または重複している) です"));
            }
            if proposals.contains_key(&(p.to, p.from)) {
                return invalid(format!("peace_proposals[{i}] と同じ組の提案が既にあります"));
            }
            if p.expires_day <= today {
                return invalid(format!("peace_proposals[{i}] の期限 {} が過ぎています", p.expires_day));
            }
            proposals.insert(
                (p.from, p.to),
                crate::peace::PendingPeace {
                    terms: p.terms,
                    expires_day: p.expires_day,
                },
            );
        }
        self.peace_proposals = proposals;

        self.battles = save
            .battles
            .iter()
            .map(|b| Battle {
                id: b.id,
                province: b.province,
                attackers: b.attackers.clone(),
                defenders: b.defenders.clone(),
                start_tick: b.start_tick,
            })
            .collect();
        self.next_battle_id = save.next_battle_id;

        let mut ai_realms = BTreeSet::new();
        for (i, &r) in save.ai_realms.iter().enumerate() {
            if r.0 == 0 || !realm_ok(r) {
                return invalid(format!("ai_realms[{i}] {r} は不正な Realm です"));
            }
            if ai_realms.last().is_some_and(|&prev| prev >= r) {
                return invalid(format!("ai_realms[{i}] {r} が昇順でない (または重複している) です"));
            }
            ai_realms.insert(r);
        }
        self.ai_realms = ai_realms;
        self.ai_orders.clear();
        let mut prev_order: Option<UnitId> = None;
        for (i, o) in save.ai_orders.iter().enumerate() {
            if prev_order.is_some_and(|p| p >= o.unit) {
                return invalid(format!(
                    "ai_orders[{i}].unit {} が昇順でない (または重複している) です",
                    o.unit
                ));
            }
            prev_order = Some(o.unit);
            self.ai_orders.insert(
                o.unit,
                AiOrder {
                    target: o.target,
                    attack: o.attack,
                    battle: o.battle,
                },
            );
        }
        // 脱落の印。開発者コマンドで陸地を戻した直後 (次の日次処理で外れる前) にも保存できるので、
        // 印の陣営が今も脱落しているかは問わない (ID の妥当性と昇順だけ検査する)。
        let mut eliminated = BTreeSet::new();
        for (i, &r) in save.eliminated_realms.iter().enumerate() {
            if r.0 == 0 || !realm_ok(r) {
                return invalid(format!("eliminated_realms[{i}] {r} は不正な Realm です"));
            }
            if eliminated.last().is_some_and(|&prev| prev >= r) {
                return invalid(format!(
                    "eliminated_realms[{i}] {r} が昇順でない (または重複している) です"
                ));
            }
            eliminated.insert(r);
        }
        self.eliminated_realms = eliminated;

        // カスタム変数。名前・持ち主・型・範囲を検査する (既定値と同じ値は持たない)。
        let mut variables = std::collections::BTreeMap::new();
        for (i, sv) in save.variables.iter().enumerate() {
            let (var, key) = self
                .resolve_variable_target(&sv.variable, sv.target)
                .map_err(|e| format!("variables[{i}]: {e}"))?;
            let decl = &self.script.vars[var as usize];
            let value = match &sv.value {
                SavedValue::Fixed(v) => Value::Fixed(*v),
                SavedValue::Bool(b) => Value::Bool(*b),
                SavedValue::Token(name) => Value::Token(self.script.token_id(name).ok_or_else(|| {
                    format!("variables[{i}]: Token `{name}` は宣言されていません")
                })?),
                SavedValue::Realm(r) => {
                    if r.0 != 0 && !realm_ok(*r) {
                        return invalid(format!("variables[{i}]: Realm {r} は不正です"));
                    }
                    Value::Realm(*r)
                }
                SavedValue::Province(p) => Value::Province(*p),
                SavedValue::State(s) => Value::State(*s),
                SavedValue::Unit(u) => Value::Unit(*u),
            };
            if value.ty() != decl.ty {
                return invalid(format!(
                    "variables[{i}]: `{}` は {} 型ですが、値は {} 型です",
                    sv.variable,
                    decl.ty,
                    value.ty()
                ));
            }
            crate::script::check_range(decl, value).map_err(|e| format!("variables[{i}]: {e}"))?;
            if variables.insert((var, key), value).is_some() {
                return invalid(format!("variables[{i}]: `{}` が重複しています", sv.variable));
            }
            if value == decl.default {
                variables.remove(&(var, key));
            }
        }
        self.variables = variables;

        // M4b-2: イベント・ディシジョン。id を添字に引き直し、昇順・重複・陣営を検査する。
        let today = self.clock.day_index();
        let realm_top_ok = |r: RealmId| r.0 != 0 && realm_ok(r);
        let mut uses = std::collections::BTreeMap::new();
        for (i, u) in save.decision_uses.iter().enumerate() {
            let d = self
                .scripted
                .decision_index(&u.id)
                .ok_or_else(|| format!("decision_uses[{i}]: 決定 `{}` はありません", u.id))?;
            if !realm_top_ok(u.realm) || u.day > today {
                return invalid(format!("decision_uses[{i}] の陣営か日が不正です"));
            }
            if uses.insert((u.realm, d as u16), u.day).is_some() {
                return invalid(format!("decision_uses[{i}] が重複しています"));
            }
        }
        let mut fires = std::collections::BTreeMap::new();
        for (i, u) in save.event_fires.iter().enumerate() {
            let e = self
                .scripted
                .event_index(&u.id)
                .ok_or_else(|| format!("event_fires[{i}]: イベント `{}` はありません", u.id))?;
            if !realm_top_ok(u.realm) || u.day > today {
                return invalid(format!("event_fires[{i}] の陣営か日が不正です"));
            }
            if fires.insert((u.realm, e as u16), u.day).is_some() {
                return invalid(format!("event_fires[{i}] が重複しています"));
            }
        }
        let mut pending: Vec<crate::scripted::PendingEvent> = Vec::new();
        for (i, p) in save.pending_events.iter().enumerate() {
            let e = self.scripted.event_index(&p.event).ok_or_else(|| {
                format!("pending_events[{i}]: イベント `{}` はありません", p.event)
            })?;
            if !realm_top_ok(p.realm) || p.day > today || p.id >= save.next_pending_event {
                return invalid(format!("pending_events[{i}] の陣営・日・ID が不正です"));
            }
            if pending.last().is_some_and(|q| q.id >= p.id) {
                return invalid(format!(
                    "pending_events[{i}] の ID が昇順でない (または重複している) です"
                ));
            }
            pending.push(crate::scripted::PendingEvent {
                id: p.id,
                realm: p.realm,
                event: e as u16,
                day: p.day,
            });
        }
        self.decision_uses = uses;
        self.event_fires = fires;
        self.pending_events = pending;
        self.next_pending_event = save.next_pending_event;

        // M5a (v6): 動的な修正値。v5 のセーブには無い (空として読む)。
        if save.save_format_version < 6 && !save.modifiers.is_empty() {
            return invalid("v5 のセーブに modifiers があります");
        }
        let mut active = std::collections::BTreeMap::new();
        for (i, sm) in save.modifiers.iter().enumerate() {
            let m = self
                .modifiers
                .index(&sm.id)
                .ok_or_else(|| format!("modifiers[{i}]: 修正値 `{}` はありません", sm.id))?;
            if !realm_top_ok(sm.realm) {
                return invalid(format!("modifiers[{i}] の陣営 {} が不正です", sm.realm));
            }
            if active.keys().next_back().is_some_and(|&k| k >= (sm.realm, m)) {
                return invalid(format!(
                    "modifiers[{i}] が (陣営, 修正値) の昇順でない (または重複している) です"
                ));
            }
            active.insert(
                (sm.realm, m),
                crate::modifiers::ActiveModifier {
                    until_day: sm.until_day,
                    source: sm.source.clone(),
                },
            );
        }
        self.active_modifiers = active;

        self.restore_stats(save)?;
        self.restore_projects(save)?;
        self.restore_buildings(save)?;

        // M5a Step 4 (v7): 臨時首都。v6 のセーブには無い (無しとして読む)。支配・所有から計算し直した
        // 値と一致しなければ拒否する。
        if save.save_format_version < 7 && !save.temporary_capitals.is_empty() {
            return invalid("v6 以前のセーブに temporary_capitals があります");
        }
        let mut capitals = std::collections::BTreeMap::new();
        for (i, tc) in save.temporary_capitals.iter().enumerate() {
            if capitals.keys().next_back().is_some_and(|&k| k >= tc.realm) {
                return invalid(format!(
                    "temporary_capitals[{i}] が陣営の昇順でない (または重複している) です"
                ));
            }
            capitals.insert(tc.realm, tc.province);
        }
        if capitals != self.compute_temporary_capitals() {
            return invalid("temporary_capitals が支配・所有から決まる臨時首都と一致しません");
        }
        self.temporary_capitals = capitals;

        // M5a Step 4 (v7): AI の宣戦の閾値の揺らぎ (空 = まだ引いていない)。
        if save.save_format_version < 7 && !save.ai_war_jitter.is_empty() {
            return invalid("v6 以前のセーブに ai_war_jitter があります");
        }
        if !save.ai_war_jitter.is_empty() {
            if save.ai_war_jitter.len() != self.realms.len() {
                return invalid(format!(
                    "ai_war_jitter の件数 {} が Realm の数 {} と違います",
                    save.ai_war_jitter.len(),
                    self.realms.len()
                ));
            }
            if let Some(v) = save.ai_war_jitter.iter().find(|v| v.abs() > Fixed::ONE) {
                return invalid(format!("ai_war_jitter の {v} が -1..=1 の外です"));
            }
        }
        self.ai_war_jitter = save.ai_war_jitter.clone();
        self.restore_diplomacy(save, realm_ok)
    }

    /// M6 (v10): 外交の状態を読む (形・昇順・重複・ID の範囲だけ。陣営の意味の検査は
    /// [`World::check_diplomacy_invariants`])。
    fn restore_diplomacy(&mut self, save: &WorldSave, realm_ok: impl Fn(RealmId) -> bool) -> Result<(), String> {
        let any = !save.alliances.is_empty()
            || !save.alliance_proposals.is_empty()
            || !save.alliance_cooldowns.is_empty()
            || !save.coalitions.is_empty();
        if any && save.save_format_version < 10 {
            return invalid("v9 以前のセーブに alliances / alliance_proposals / alliance_cooldowns / coalitions があります");
        }
        if any && self.scenario.rules.diplomacy.is_none() {
            return invalid("外交 (rules.diplomacy) が無いシナリオのセーブに同盟・包囲網があります");
        }
        let pair_ok = |a: RealmId, b: RealmId| a.0 != 0 && b.0 != 0 && realm_ok(a) && realm_ok(b) && a < b;
        let mut alliances = BTreeSet::new();
        for (i, al) in save.alliances.iter().enumerate() {
            if !pair_ok(al.a, al.b) {
                return invalid(format!("alliances[{i}] の陣営の組 ({}, {}) が不正です", al.a, al.b));
            }
            if alliances.last().is_some_and(|&k| k >= (al.a, al.b)) {
                return invalid(format!("alliances[{i}] が昇順でない (または重複している) です"));
            }
            alliances.insert((al.a, al.b));
        }
        let mut proposals = std::collections::BTreeMap::new();
        for (i, p) in save.alliance_proposals.iter().enumerate() {
            if p.from.0 == 0 || p.to.0 == 0 || !realm_ok(p.from) || !realm_ok(p.to) || p.from == p.to {
                return invalid(format!("alliance_proposals[{i}] の陣営の組 ({}, {}) が不正です", p.from, p.to));
            }
            if proposals.keys().next_back().is_some_and(|&k| k >= (p.from, p.to)) {
                return invalid(format!("alliance_proposals[{i}] が昇順でない (または重複している) です"));
            }
            if proposals.contains_key(&(p.to, p.from)) {
                return invalid(format!("alliance_proposals[{i}] と同じ組の提案が既にあります"));
            }
            proposals.insert(
                (p.from, p.to),
                crate::diplomacy::AllianceProposal {
                    from: p.from,
                    to: p.to,
                    expires_day: p.expires_day,
                },
            );
        }
        let mut cooldowns = std::collections::BTreeMap::new();
        for (i, c) in save.alliance_cooldowns.iter().enumerate() {
            if !pair_ok(c.a, c.b) {
                return invalid(format!("alliance_cooldowns[{i}] の陣営の組 ({}, {}) が不正です", c.a, c.b));
            }
            if cooldowns.keys().next_back().is_some_and(|&k| k >= (c.a, c.b)) {
                return invalid(format!("alliance_cooldowns[{i}] が昇順でない (または重複している) です"));
            }
            cooldowns.insert((c.a, c.b), c.until_day);
        }
        let mut coalitions = std::collections::BTreeMap::new();
        for (i, c) in save.coalitions.iter().enumerate() {
            if c.target.0 == 0 || !realm_ok(c.target) {
                return invalid(format!("coalitions[{i}].target {} は不正な Realm です", c.target));
            }
            if coalitions.keys().next_back().is_some_and(|&k| k >= c.target) {
                return invalid(format!("coalitions[{i}] が標的の昇順でない (または重複している) です"));
            }
            if c.members.is_empty() {
                return invalid(format!("coalitions[{i}] の加盟国が空です"));
            }
            if c.members.windows(2).any(|w| w[0] >= w[1]) {
                return invalid(format!("coalitions[{i}] の加盟国が昇順でない (または重複している) です"));
            }
            if let Some(m) = c.members.iter().find(|&&m| m.0 == 0 || !realm_ok(m)) {
                return invalid(format!("coalitions[{i}] の加盟国 {m} は不正な Realm です"));
            }
            coalitions.insert(c.target, c.members.iter().copied().collect::<BTreeSet<RealmId>>());
        }
        self.alliances = alliances;
        self.alliance_proposals = proposals;
        self.alliance_cooldowns = cooldowns;
        self.coalitions = coalitions;
        Ok(())
    }

    /// M6: 外交の状態の不変条件 (`check_save_invariants` から。宗主・戦争・停戦を反映した後)。
    ///
    /// 強制: 有効な最上位陣営・同盟と提案と包囲網は脱落の印 (`eliminated_realms`) が無い陣営だけ・
    /// 同盟は戦争中の組と重ならない・提案は戦争中でも同盟済みでもない組で期限が今日より後・待ち期間は
    /// 今日より後に明ける・包囲網の加盟国は標的と別で同盟していない・1 陣営が加わる包囲網は 1 つまで。
    /// 拒否しない (正当に共存しうる): 日次処理前の陸地・部隊ゼロ (印が付く前)・待ち期間と戦争・停戦・
    /// 脱落した陣営、加盟国と標的の戦争、その日の支配率。
    fn check_diplomacy_invariants(&self) -> Result<(), String> {
        let today = self.clock.day_index();
        let top = |r: RealmId| r.0 != 0 && self.realm(r).is_some_and(|realm| realm.parent.is_none());
        let live = |r: RealmId| top(r) && !self.eliminated_realms.contains(&r);
        for &(a, b) in &self.alliances {
            if !live(a) || !live(b) {
                return invalid(format!("同盟 ({a}, {b}) に最上位でない・脱落した陣営があります"));
            }
            if self.wars.contains(&(a, b)) {
                return invalid(format!("同盟 ({a}, {b}) の 2 陣営が戦争中です"));
            }
        }
        for p in self.alliance_proposals.values() {
            if !live(p.from) || !live(p.to) {
                return invalid(format!(
                    "同盟の提案 ({}, {}) に最上位でない・脱落した陣営があります",
                    p.from, p.to
                ));
            }
            if self.at_war(p.from, p.to) || self.is_allied(p.from, p.to) {
                return invalid(format!(
                    "同盟の提案 ({}, {}) の 2 陣営が戦争中か同盟済みです",
                    p.from, p.to
                ));
            }
            if p.expires_day <= today {
                return invalid(format!("同盟の提案 ({}, {}) の期限 {} が過ぎています", p.from, p.to, p.expires_day));
            }
        }
        for (&(a, b), &until) in &self.alliance_cooldowns {
            if !top(a) || !top(b) {
                return invalid(format!("同盟の待ち期間 ({a}, {b}) に最上位でない陣営があります"));
            }
            if until <= today {
                return invalid(format!("同盟の待ち期間 ({a}, {b}) の明ける日 {until} が過ぎています"));
            }
        }
        let mut seen: BTreeSet<RealmId> = BTreeSet::new();
        for (&target, members) in &self.coalitions {
            if !live(target) {
                return invalid(format!("包囲網の標的 {target} は最上位でないか脱落しています"));
            }
            for &m in members {
                if !live(m) {
                    return invalid(format!("包囲網 {target} の加盟国 {m} は最上位でないか脱落しています"));
                }
                if m == target {
                    return invalid(format!("包囲網 {target} の加盟国に標的自身がいます"));
                }
                if self.is_allied(m, target) {
                    return invalid(format!("包囲網 {target} の加盟国 {m} が標的と同盟しています"));
                }
                if !seen.insert(m) {
                    return invalid(format!("陣営 {m} が複数の包囲網に加わっています"));
                }
            }
        }
        Ok(())
    }

    /// 反映後の状態の不変条件 (`restore_dynamic` の後に呼ぶ)。
    ///
    /// - Realm の宗主関係に循環がない
    /// - ユニット: ID 昇順・`0 < id < next_unit_id`・所有者は実在 (無所属以外)・現在地と経路は陸地・
    ///   `0 < strength <= rules.unit_max_strength`・経路は空でなく進捗は 0 以上
    /// - 戦争: 両者とも最上位 Realm
    /// - 戦闘: ID 昇順・`0 < id < next_battle_id`・戦場は陸地で 1 プロヴィンス 1 戦闘・両陣営とも空でなく
    ///   ID 昇順・参加ユニットが実在し、防御側は戦場にいて、攻撃側の次の行き先が戦場・`start_tick <= tick`
    ///
    /// 「占領は戦争中の陣営間のみ」は検査しない: デバッグ用 `SetController` による平時の占領は
    /// M3c の仕様上ありうる状態で (`manual_occupation_survives_...` テスト)、保存したものが読めなくなるため。
    fn check_save_invariants(&self) -> Result<(), String> {
        // M5b: 県ごとの所有の上書きは正規化済み (ステートの所有者と同じ上書き・全県が同じ上書きの
        // ステートが無い) でなければならない。
        if !self.ownership_is_normalized() {
            return invalid("owner_overrides が正規化されていません (ステートの所有者と同じ、またはステート全体の上書き)");
        }
        // M6: 外交の状態。
        self.check_diplomacy_invariants()?;
        let realm_count = self.realms.len();
        for (i, _) in self.realms.iter().enumerate() {
            let mut cur = RealmId(i as u16);
            let mut steps = 0;
            while let Some(parent) = self.realm(cur).and_then(|r| r.parent) {
                steps += 1;
                if steps > realm_count {
                    return invalid(format!("realms[{i}] の宗主関係が循環しています"));
                }
                cur = parent;
            }
        }

        let land = |p: ProvinceId| {
            p.0 != 0 && self.province(p).is_some_and(|prov| prov.kind.is_land_passable())
        };

        if self.next_unit_id == 0 {
            return invalid("next_unit_id は 1 以上です");
        }
        let mut prev_unit: Option<UnitId> = None;
        for (i, u) in self.units.iter().enumerate() {
            if u.id.0 == 0 || u.id.0 >= self.next_unit_id {
                return invalid(format!(
                    "units[{i}].id {} が範囲 1..{} の外です",
                    u.id, self.next_unit_id
                ));
            }
            if prev_unit.is_some_and(|p| p >= u.id) {
                return invalid(format!("units[{i}].id {} が昇順でない (または重複している) です", u.id));
            }
            prev_unit = Some(u.id);
            if u.owner.0 == 0 || usize::from(u.owner.0) >= realm_count {
                return invalid(format!("ユニット {} の owner {} は不正な Realm です", u.id, u.owner));
            }
            if !land(u.location) {
                return invalid(format!(
                    "ユニット {} の現在地 {} は存在しないか陸地ではありません",
                    u.id, u.location
                ));
            }
            if usize::from(u.unit_type.0) >= self.catalog.unit_types.len() {
                return invalid(format!("ユニット {} の種類 {} はありません", u.id, u.unit_type.0));
            }
            let max_strength = self.catalog.unit_type(u.unit_type).max_strength;
            if u.strength <= Fixed::ZERO || u.strength > max_strength {
                return invalid(format!(
                    "ユニット {} の兵力 {} が範囲 (0, {max_strength}] の外です",
                    u.id, u.strength
                ));
            }
            if let Some(mv) = &u.movement {
                if mv.path.is_empty() {
                    return invalid(format!("ユニット {} の移動経路が空です", u.id));
                }
                if let Some(&bad) = mv.path.iter().find(|&&p| !land(p)) {
                    return invalid(format!(
                        "ユニット {} の移動経路の {bad} は存在しないか陸地ではありません",
                        u.id
                    ));
                }
                if mv.progress < Fixed::ZERO {
                    return invalid(format!("ユニット {} の移動の進捗が負です", u.id));
                }
            }
        }

        let resources = self.resources_enabled();
        let max_stockpile = self.catalog.resources[0].max;
        for (i, row) in self.extra_stockpiles.iter().enumerate() {
            for (k, &s) in row.iter().enumerate() {
                let res = &self.catalog.resources[k + 1];
                if s < Fixed::ZERO || res.max.is_some_and(|m| s > m) || (i == 0 && s != Fixed::ZERO) {
                    return invalid(format!("realms[{i}].resources[{k}] ({}) {s} が範囲の外です", res.id));
                }
            }
        }
        for (i, &s) in self.stockpiles.iter().enumerate() {
            if s < Fixed::ZERO {
                return invalid(format!("realms[{i}].stockpile {s} が負です"));
            }
            if (i == 0 || !resources) && s != Fixed::ZERO {
                return invalid(format!(
                    "realms[{i}].stockpile {s} は 0 である必要があります (無所属、または資源の仕組みが無効)"
                ));
            }
            if let Some(max) = max_stockpile {
                if s > max {
                    return invalid(format!("realms[{i}].stockpile {s} が上限 {max} を超えています"));
                }
            }
        }
        if let Some(outcome) = &self.match_outcome {
            if !self.scenario.rules.victory_enabled() {
                return invalid("勝敗判定が無効なシナリオに match_outcome があります");
            }
            if let Some(w) = outcome.winner {
                if w.0 == 0 || usize::from(w.0) >= realm_count {
                    return invalid(format!("match_outcome.winner {w} は不正な Realm です"));
                }
            }
            if outcome.tick > self.clock.tick {
                return invalid(format!(
                    "match_outcome.tick {} が現在の tick {} より後です",
                    outcome.tick, self.clock.tick
                ));
            }
        }

        for &(a, b) in &self.wars {
            for r in [a, b] {
                if self.realm(r).is_some_and(|realm| realm.parent.is_some()) {
                    return invalid(format!(
                        "戦争 ({a}, {b}) の {r} は最上位 Realm ではありません (宗主がいます)"
                    ));
                }
            }
        }

        // AI の目標の記憶は、解散・壊滅したユニットの分が次の日次処理まで残りうるので、ユニットの
        // 存在は問わない (ID 範囲と行き先・戦闘 ID の範囲だけ検査する)。
        for (unit, o) in &self.ai_orders {
            if unit.0 == 0 || unit.0 >= self.next_unit_id {
                return invalid(format!("ai_orders のユニット {unit} が範囲 1..{} の外です", self.next_unit_id));
            }
            if !land(o.target) {
                return invalid(format!(
                    "ai_orders のユニット {unit} の行き先 {} は存在しないか陸地ではありません",
                    o.target
                ));
            }
            if o.battle.is_some_and(|b| b.0 == 0 || b.0 >= self.next_battle_id) {
                return invalid(format!("ai_orders のユニット {unit} の戦闘 ID が範囲外です"));
            }
        }

        if self.next_battle_id == 0 {
            return invalid("next_battle_id は 1 以上です");
        }
        let mut prev_battle: Option<BattleId> = None;
        let mut fields: BTreeSet<ProvinceId> = BTreeSet::new();
        for (i, b) in self.battles.iter().enumerate() {
            if b.id.0 == 0 || b.id.0 >= self.next_battle_id {
                return invalid(format!(
                    "battles[{i}].id {} が範囲 1..{} の外です",
                    b.id, self.next_battle_id
                ));
            }
            if prev_battle.is_some_and(|p| p >= b.id) {
                return invalid(format!("battles[{i}].id {} が昇順でない (または重複している) です", b.id));
            }
            prev_battle = Some(b.id);
            if !land(b.province) {
                return invalid(format!(
                    "戦闘 {} の戦場 {} は存在しないか陸地ではありません",
                    b.id, b.province
                ));
            }
            if !fields.insert(b.province) {
                return invalid(format!("プロヴィンス {} に戦闘が複数あります", b.province));
            }
            if b.start_tick > self.clock.tick {
                return invalid(format!(
                    "戦闘 {} の start_tick {} が現在の tick {} より後です",
                    b.id, b.start_tick, self.clock.tick
                ));
            }
            for (side, list) in [("attackers", &b.attackers), ("defenders", &b.defenders)] {
                if list.is_empty() {
                    return invalid(format!("戦闘 {} の {side} が空です", b.id));
                }
                if list.windows(2).any(|w| w[0] >= w[1]) {
                    return invalid(format!("戦闘 {} の {side} が ID 昇順でない (または重複している) です", b.id));
                }
                for &unit in list.iter() {
                    let Some(u) = self.unit(unit) else {
                        return invalid(format!("戦闘 {} の {side} のユニット {unit} が存在しません", b.id));
                    };
                    let ok = if side == "attackers" {
                        u.movement.as_ref().and_then(|mv| mv.path.first()) == Some(&b.province)
                    } else {
                        u.location == b.province
                    };
                    if !ok {
                        return invalid(format!(
                            "戦闘 {} の {side} のユニット {unit} が戦場 {} と矛盾する位置・移動です",
                            b.id, b.province
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "save_tests.rs"]
mod tests;
