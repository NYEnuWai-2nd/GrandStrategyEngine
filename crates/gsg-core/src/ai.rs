//! 決定論 NPC AI (M4a Step 4)。
//!
//! # 実行境界
//! - 判断は純粋関数 [`decide_daily`] (`&World` → `Vec<SimCommand>`)。浮動小数・`HashMap` の反復・
//!   時刻・スレッド・乱数を使わず、`Fixed` と整数だけで決める。同点は ID の小さい方。
//! - [`World::step`] の日次処理の最後 (勝敗判定の後) に、未決着なら [`World::ai_realms`] のうち
//!   **最上位** の Realm を `RealmId` 昇順に評価し、返したコマンドを通常の `apply_command` で検証・適用する。
//!   拒否されたコマンドは捨てて [`WorldEvent::AiCommandFailed`] を出す (AI の不具合の目印。テストで 0 件を確認)。
//!   適用したコマンドのイベントは `step` / `step_n` の戻り値に含める。
//! - AI のコマンドは `ReplayLog` に記録しない (同じ状態から同じ判断が再現される)。外部コマンドの
//!   `SetRealmAi` だけが記録される。
//! - 評価される最上位 Realm は、自分のユニットと、自陣営 (最上位が自分) のうち **AI 担当の傀儡** が所有する
//!   ユニットを動かす。編成と宣戦は最上位 Realm 自身の名義で行う。
//!
//! # 調整値 (M4b-1)
//! 以下の `declare_war` / `war_margin` / `attack_margin` / `reserve_stockpile` / `max_strength_per_front` /
//! `assign_rounds` / 優先度の段階は、判断する最上位 Realm の [`AiProfile`] の値
//! ([`World::ai_profile`]。`ai_profiles.default` と `realms.json` の `ai_profile` が無ければ `rules.ai_declare_war` /
//! `ai_war_strength_ratio` / `ai_attack_ratio` / `ai_reserve_stockpile` と既定値 3 / 4 / 0,1,1,1,2,4)。
//! [`World::set_ai_trace`] を有効にすると、判断ごとに比べた値を [`AiTraceEntry`] に記録する
//! (`gsg-cli run --dump-ai`。シミュレーションには影響しない)。
//!
//! # 1 日の判断 (1 つの最上位 Realm)
//! 0. **敵と戦線**: 敵 = 戦争中の最上位陣営のうち、脱落していないもの ([`World::is_realm_eliminated`]。
//!    陸地 0 かつ部隊 0 の陣営は敵として扱わない。滅んだ陣営の戦争は日次処理の脱落 ([`crate::economy`] の 3.) で
//!    終わるが、それより前の判断でも滅んだ相手を「戦争中」の敵として数えないように)。
//!    戦線 = 自陣営の土地が敵の土地と陸路で接していること。戦線が無いときは平時と同じく、他陣営と
//!    接する自陣営の土地を前線として集結・編成する。
//! 1. **宣戦** (`declare_war` が有効なときだけ): 戦線が無く、陸路で隣接する戦争中でも停戦中 (M5b) でもない
//!    他の最上位陣営のうち `自陣営の総兵力 >= required_attack_strength(相手の総兵力) × war_margin`
//!    (必要兵力は戦闘の式から求める [`crate::required_attack_strength`]。かつ自陣営の
//!    総兵力 > 0) のものがあれば、総兵力が最も小さい相手 (同じなら ID の小さい方) に `DeclareWar`。
//!    この日の部隊運用は、宣戦した相手を敵として判断する (コマンドは宣戦を先に適用する)。講和はしない。
//! 2. **編成** (`recruit` が有効なときだけ): 資源が `recruit_cost + reserve_stockpile` 以上で、自陣営の総兵力が目標
//!    ([`army_goal`]: `min(max(前線 × 兵力上限 × max_strength_per_front, 自領土数 × 兵力上限), max(前線 × 兵力上限,
//!    必要兵力(敵の総兵力) × attack_margin))`。戦線が無ければ敵の代わりに、宣戦できるとき隣接する最も弱い
//!    陣営の必要兵力 × `war_margin`) 未満なら 1 日 1 部隊まで、編成できて (所有かつ支配、
//!    `rules.recruit_in_occupied` なら占領地も) 安全 (その場と隣接地に敵ユニットがいない) な土地から、
//!    前線への距離が最小の所 (同じなら ID の小さい方) で `RecruitUnit`。前線の無い陣営は編成しない。
//! 3. **部隊運用**: 再判断が必要なユニット ([`unit_needs_orders`]) だけに行き先を割り当てる。
//!    行き先の候補 (目標) と優先度 (段階 × 平均辺コストを距離に足す。小さいほど優先。段階の数字は既定値で、
//!    プロファイルの `priorities` の `defend_battle` / `defend_threat` / `attack_battle` / `capture_empty` /
//!    `attack` / `garrison` で変えられる):
//!    - 段階 0: 自陣営の土地での戦闘の防衛 (必要兵力 = 攻撃側の総兵力)
//!    - 段階 1: 敵ユニットが隣接する手薄な前線の防衛 (必要兵力 = 隣接する敵の兵力 + そこへ向かう敵の兵力)、
//!      進行中の攻撃戦闘への増援 (必要兵力 = `required_attack_strength`(防御側の兵力) × `attack_margin`)、敵のいない隣接敵地の占領
//!    - 段階 2: 敵のいる隣接敵地への攻撃 (必要兵力 = `required_attack_strength`(防御側の兵力) ×
//!      `attack_margin`。`attack_margin` は必要兵力に掛ける余裕の倍率。自陣営の総兵力で
//!      まかなえるときだけ = 勝算のある攻撃)。勝算のある敵地にいる敵は段階 1 の脅威に数えない
//!      (攻撃で抑える。防御に兵力を取られて攻め切れない膠着を防ぐ)。割り当てで必要兵力が集まらな
//!      かった攻撃には突入せず、目標に隣接する自陣営の土地 (ID の最小。既に隣接していればその場) で待つ
//!    - 段階 4: 前線 (戦線が無ければ他陣営との国境) への集結 (必要兵力 = 戦線では兵力上限の半分、
//!      国境では兵力上限)
//!
//!    脅威には戦闘に参加している敵ユニットを数えない (戦闘で足止めされている)。
//!    各目標の残り必要兵力から、再判断しないユニット (移動中で目標が有効なもの・戦闘の防御側・
//!    AI 担当でない傀儡のもの) の兵力を先に引く。割り当ては、残り必要兵力のある目標を始点とする
//!    多始点 Dijkstra (自陣営が入れる土地だけを通る) で各ユニットに「距離 + 優先度」が最小の目標を
//!    引き当て、`UnitId` 昇順に必要兵力を埋める (埋まった目標を除いて最大 `assign_rounds` 回繰り返す)。目標の上に
//!    いるユニットは距離 0 なので、同じかより低い優先度の目標よりその場に留まる方を選ぶ。
//!    行き先が決まらないユニットはその場に留まる (無効になった経路で移動中なら `StopUnit`)。兵力が上限の半分未満のユニット (`recovery_per_day > 0` のとき)
//!    は、自陣営の土地にいれば行き先を割り当てずにその場で回復を待つ (移動中なら止める)。
//!
//! # 州タグの重み (M5a Step 3)
//! プロファイルの `province_tags` ([`crate::ai_profile`] の「州タグの重み」) に書いたタグを持つ州では、
//! 3. の目標の段階を上げる: 敵の支配する州への目標 (攻撃・攻撃戦闘への増援・空き地の占領) は `attack`、
//! 自陣営の支配する州の目標 (防衛戦闘・脅威への守り・駐屯) は `defend` だけ段階から引く (0 で止まる)。
//! 前線 (平時は国境) のその州の守り・駐屯の必要兵力は、少なくとも `兵力上限 × garrison` にする。
//! どのタグが首都かは Rust に書かない (タグと重みはシナリオのデータ)。重みを書かないシナリオの判断は
//! M5a Step 1 と同じ。`--dump-ai` では [`AiUnitsTrace::tagged`] に、重みで変えた目標を出す。
//!
//! M5a Step 4: プロファイルの `victory_points` (勝利点 1 あたりの段階) があれば、州の `victory_points` からも
//! 段階を上げる。タグの重みと二重に効かないよう、`attack` / `defend` ごとに大きい方を使う
//! (`--dump-ai` の `tagged` に `victory_points` が付く)。
//!
//! # 宣戦の閾値の揺らぎ (M5a Step 4)
//! プロファイルの `war_margin_jitter` (0..=1) があると、最初に AI が判断する日の初めに、陣営ごとの揺らぎ
//! `u ∈ [-1, 1]` (1/1000 刻み) を `RealmId` 順に乱数で 1 回だけ引き ([`World::ai_war_jitter`]。動的状態)、
//! 宣戦の判断と平時の編成の目標で `war_margin × (1 + war_margin_jitter × u)` を使う ([`World::ai_war_margin`])。
//! シードごとに序盤の宣戦の順が変わり、初期配置のわずかな差で全局が同じ展開に倒れるのを和らげる。
//! 判断そのもの ([`decide_daily`]) は乱数を使わない (揺らぎは引いた値を読むだけ)。書かないシナリオは
//! 乱数を消費せず、判断も `state_hash` も変わらない。
//!
//! # 講和 (M5b Step 2)
//! プロファイルの `peace.propose` が真なら、毎月 1 日に 1. の宣戦より先に講和を検討する ([`crate::peace`] の
//! 「AI からの提案」)。AI どうしの講和が成立した日は、その陣営の残りの判断 (宣戦・編成・部隊運用) をしない
//! (支配が変わるので翌日に判断し直す)。日次処理は講和が成立したら [`AiDay`] と [`BattleIndex`] を作り直す。
//! `--dump-ai` では [`AiTraceEntry::peace`] に、検討した相手と条件・双方の判定・結果を出す。
//! 平時の編成の目標 (2.) の「宣戦できるとき隣接する最も弱い陣営」は、停戦中でない相手を優先する
//! (全員と停戦中ならその中から。停戦が無いシナリオの判断は変わらない)。
//!
//! # 能動外交・共同戦線 (M6 Step 2)
//! 外交有効 (`rules.diplomacy` あり) のシナリオでは、毎月 1 日に講和の直後・宣戦の直前に能動外交を検討し、
//! [`decide_daily`] から `BreakAlliance` / `JoinCoalition` / `ProposeAlliance` を返す (`declare_war: false` の AI でも
//! 包囲網には加入し得る。同日に外交対象とした陣営および既存包囲網加盟国への宣戦は避ける)。
//! AI は、共に戦う敵も共通の脅威もなくなった同盟を、月初に破棄する（破棄後 90 日は停戦）。
//! 同盟を破棄した日は、その陣営の残りの判断 (包囲網加入・同盟提案・宣戦・編成・部隊運用) を打ち切る。
//! 宣戦の判定は防衛同盟・防衛包囲網を敵兵力に、標的へ到達可能な攻勢包囲網を味方兵力 (自陣営を除く) に合算する。
//! `has_front` と攻撃候補・防衛戦増援・攻撃待機先は、自陣営から友軍領経由で到達できる友軍
//! (`reachable_friends`) の支配県にも拡張する (`army_goal` と編成地点は自陣営基準を維持する)。
//! 日次処理は外交有効時に `UnitExpelled` でも集計を作り直す。
//! `--dump-ai` では [`AiTraceEntry::diplomacy`] に結果を出す (外交無効時・月初以外は出ない)。
//!
//! # 目標が無効になる条件 ([`unit_needs_orders`])
//! 止まっている (移動の取り消し・停止・`UnitMoveBlocked`・退却・到着を含む) / 行き先に入れない /
//! 攻撃の行き先が自陣営の支配になった / 向かっていた戦闘が終わり、行き先がもう敵地でない。
//! 戦闘の防御側は動かさない。それ以外の移動中のユニットは経路を維持する (振動を防ぐ)。
//! 攻撃かどうか・向かっていた戦闘は、AI が `MoveUnit` を適用したときに [`AiOrder`] として
//! [`World::ai_orders`] に記憶する (動的状態。`state_hash` と `WorldSave` の対象)。
//!
//! # 計算量
//! 前線・兵力の集計は 1 日に 1 回 ([`AiDay`]) と陣営の領土の大きさに比例する。経路探索 (Dijkstra) は
//! 再判断が必要なユニットがいる陣営だけ、その日のユニットの位置がすべて決まった時点で打ち切る。
//! `AiDay` の内容 (支配・陣営・隣接) は AI のコマンド (宣戦・編成・移動) で変わらないので、
//! 1 日の途中で使い回しても [`decide_daily`] を個別に呼んだ結果と一致する。戦闘の参加状況の索引
//! ([`BattleIndex`]) は、戦闘中のユニットへの移動・停止を適用したときだけ作り直す。
//! 編成の場所は前線から Dijkstra で広げ、最初に条件を満たした土地で打ち切る。

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::adjacency::AdjacencyGraph;
use crate::ai_profile::{AiProfile, AiTagWeight, AiVpWeight};
use crate::catalog::UnitTypeId;
use crate::combat::required_attack_strength_with;
use crate::command::SimCommand;
use crate::fixed::Fixed;
use crate::types::{BattleId, CommandError, ProvinceId, RealmId, Unit, UnitId, WorldEvent};
use crate::world::World;

/// AI が `MoveUnit` で出した目標の記憶 ([`World::ai_orders`])。目標が無効になったかの判定に使う。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiOrder {
    /// 行き先 (命令時の経路の終点)。
    pub target: ProvinceId,
    /// 命令時に行き先が戦争中の陣営の支配地だった (攻撃)。
    pub attack: bool,
    /// 命令時に行き先で進行中だった戦闘。
    pub battle: Option<BattleId>,
}

/// M4b-1: 1 陣営の 1 日の判断の記録 (`gsg-cli run --dump-ai`)。シミュレーションには影響しない。
///
/// 兵力・資源は判断の時点の値。`war` は宣戦を検討した日だけ (プロファイルで宣戦しない日・戦線が
/// ある日は `None`)。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AiTraceEntry {
    pub tick: u64,
    pub day: u64,
    pub realm: String,
    /// 使ったプロファイル名 (`None` = `rules.ai_*` と既定値)。
    pub profile: Option<String>,
    /// 自陣営の総兵力。
    pub strength: Fixed,
    /// 戦争中の陣営 (この日の宣戦を含む)。
    pub enemies: Vec<String>,
    /// 敵の土地と陸路で接しているか。
    pub has_front: bool,
    pub war: Option<AiWarTrace>,
    pub recruit: AiRecruitTrace,
    pub units: AiUnitsTrace,
    /// M4b-2: その日に検討した決定とイベントの選択肢 (`events.json` が無ければ空で、出力にも出ない)。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<crate::scripted::AiChoiceTrace>,
    /// M5b Step 2: その日に検討した講和 (月初で `peace.propose` が真の日だけ。無ければ出力に出ない)。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub peace: Vec<AiPeaceTrace>,
    /// M6 Step 2: その日に検討した能動外交 (外交有効かつ月初だけ。無ければ出力に出ない)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diplomacy: Option<AiDiplomacyTrace>,
}

/// M6 Step 2: 月初の能動外交の検討 (`--dump-ai`)。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AiDiplomacyTrace {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alliance_broken: Option<String>,
    pub coalition_joined: Option<String>,
    pub alliance_proposed: Option<String>,
    pub candidates: Vec<AiAllianceCandidateTrace>,
}

/// M6 Step 2: 同盟提案の候補 1 件 (`--dump-ai`)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiAllianceCandidateTrace {
    pub target: String,
    pub mine: crate::diplomacy::AllianceVerdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theirs: Option<crate::diplomacy::AllianceVerdict>,
    pub action: &'static str,
}

/// M5b Step 2: 講和の検討 1 件 (`--dump-ai`)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiPeaceTrace {
    /// 相手の陣営。
    pub enemy: String,
    /// 戦争の日数。
    pub days: u64,
    /// 検討した条件 (`white` / `cede`。`too_early` と `pending` では `None`)。
    pub terms: Option<&'static str>,
    /// 自分がその条件を受けるか (`peace_acceptance(相手, 自分, 条件)`)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mine: Option<crate::peace::PeaceVerdict>,
    /// 相手 (AI) がその条件を受けるか。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theirs: Option<crate::peace::PeaceVerdict>,
    /// 結果: `too_early` (`min_days` 未満) / `pending` (答えを待つ提案がある) / `self_rejects` /
    /// `enemy_rejects` / `peace` (講和した) / `proposed` (プレイヤーに提案した)。
    pub action: &'static str,
}

fn tag_of(world: &World, realm: RealmId) -> String {
    world.realm(realm).map_or_else(|| realm.0.to_string(), |r| r.tag.clone())
}

/// 宣戦の検討。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiWarTrace {
    /// 閾値 = 必要兵力に掛ける余裕の倍率 (`war_margin`)。
    pub margin: Fixed,
    /// 隣接する他の最上位陣営 (戦争中のものを除く)。
    pub candidates: Vec<AiWarCandidate>,
    pub declared: Option<String>,
    /// M4b-2: `events.json` の `ai_conditions.declare_war` の値 (書かれていなければ出さない)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<bool>,
}

/// 宣戦の候補 1 つ。`ok` は `自陣営の総兵力 + ally_strength >= needed`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiWarCandidate {
    pub target: String,
    pub strength: Fixed,
    /// M6 Step 2: 攻勢包囲網で自動参戦する味方の総兵力 (外交無効時は 0 で出力にも出ない)。
    #[serde(skip_serializing_if = "is_zero_fixed")]
    pub ally_strength: Fixed,
    /// `required_attack_strength(strength)`。
    pub required: Fixed,
    /// `required × margin`。
    pub needed: Fixed,
    pub ok: bool,
}

fn is_zero_fixed(v: &Fixed) -> bool {
    *v == Fixed::ZERO
}

/// 編成の検討。`reason` は編成しなかった理由 (`"recruited"` なら編成した)。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AiRecruitTrace {
    pub stockpile: Fixed,
    /// `recruit_cost + reserve_stockpile`。
    pub threshold: Fixed,
    /// 目標の総兵力 (資源が足りた日だけ)。
    pub goal: Option<Fixed>,
    pub site: Option<u16>,
    /// M4d: 編成する部隊の種類の id (払える種類が無ければ `None`)。
    pub unit_type: Option<String>,
    pub reason: &'static str,
}

/// 部隊運用の要約。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AiUnitsTrace {
    /// 再判断したユニット数。
    pub pending: usize,
    /// 目標の数。
    pub targets: usize,
    /// 目標を割り当てたユニット数。
    pub assigned: usize,
    pub moves: usize,
    pub stops: usize,
    /// M5a Step 3: 州タグの重みで段階か必要兵力を変えた目標 (重みが無ければ空で、出力にも出ない)。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tagged: Vec<AiTagTargetTrace>,
}

/// M5a Step 3: 州タグの重みを反映した目標 1 つ (`--dump-ai`)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiTagTargetTrace {
    pub province: u16,
    /// 重みを書いたタグのうち、この州が持つもの (名前昇順)。
    pub tags: Vec<String>,
    /// 目標の種類 (`defend_battle` / `defend_threat` / `garrison` / `attack_battle` / `capture_empty` / `attack`)。
    pub kind: &'static str,
    /// 重みを反映する前の段階。
    pub base_tier: u64,
    pub tier: u64,
    /// 重みを反映した必要兵力。
    pub demand: Fixed,
    /// M5a Step 4: 州の勝利点 (勝利点の重みがあるときだけ。0 は出さない)。
    #[serde(skip_serializing_if = "is_zero_vp")]
    pub victory_points: u32,
}

fn is_zero_vp(v: &u32) -> bool {
    *v == 0
}

/// 1 日の AI の評価で共有する集計。AI のコマンドでは変わらない内容 (支配・陣営・隣接) と、
/// 日の始めのユニットの陣営別の一覧だけを持つ (ユニットの状態はその都度 `World` から読む)。
pub(crate) struct AiDay {
    /// `index == RealmId.0` の最上位 Realm。
    tops: Vec<RealmId>,
    /// `index == ProvinceId.0`: 通行可能な陸地なら支配者の最上位 Realm (陣営)、それ以外は `RealmId(0)`。
    side_of: Vec<RealmId>,
    /// 陣営 → 支配する陸地 (ID 昇順)。
    side_provinces: BTreeMap<RealmId, Vec<ProvinceId>>,
    /// 陣営 → 陸路で隣接する他の陣営 (無所属を除く)。
    neighbor_sides: BTreeMap<RealmId, BTreeSet<RealmId>>,
    /// 陣営 → 日の始めのユニット (ID 昇順)。日の途中で編成されたユニットは `first_new_unit` 以降の ID。
    units_by_side: BTreeMap<RealmId, Vec<UnitId>>,
    first_new_unit: u32,
    /// 陸地どうしの辺コストの平均 (1 以上)。優先度の段階を距離に換算する単位。
    step_cost: u64,
    /// 外交計算用のスナップショット (外交有効時のみ遅延構築する)。
    diplomacy: std::cell::OnceCell<crate::diplomacy::DiplomacySnapshot>,
}

impl AiDay {
    pub(crate) fn new(world: &World) -> Self {
        let tops = world.top_realm_table();
        let top = |r: RealmId| World::top_of(&tops, r);
        let side_of: Vec<RealmId> = world
            .provinces
            .iter()
            .map(|p| {
                if p.id.0 != 0 && p.kind.is_land_passable() {
                    p.controller.map_or(RealmId(0), top)
                } else {
                    RealmId(0)
                }
            })
            .collect();
        let mut side_provinces: BTreeMap<RealmId, Vec<ProvinceId>> = BTreeMap::new();
        let mut neighbor_sides: BTreeMap<RealmId, BTreeSet<RealmId>> = BTreeMap::new();
        let graph = world.adjacency();
        let (mut cost_sum, mut cost_count) = (0u64, 0u64);
        for (i, &s) in side_of.iter().enumerate() {
            let p = ProvinceId(i as u16);
            if !is_land(world, p) {
                continue;
            }
            if s.0 != 0 {
                side_provinces.entry(s).or_default().push(p);
            }
            for e in graph.neighbors(p) {
                if !is_land(world, e.to) {
                    continue;
                }
                cost_sum += u64::from(e.cost);
                cost_count += 1;
                let t = side_of.get(usize::from(e.to.0)).copied().unwrap_or(RealmId(0));
                if s.0 != 0 && t.0 != 0 && s != t {
                    neighbor_sides.entry(s).or_default().insert(t);
                }
            }
        }
        let mut units_by_side: BTreeMap<RealmId, Vec<UnitId>> = BTreeMap::new();
        for u in world.units() {
            units_by_side.entry(top(u.owner)).or_default().push(u.id);
        }
        let step_cost = cost_sum.checked_div(cost_count).unwrap_or(1).max(1);
        AiDay {
            tops,
            side_of,
            side_provinces,
            neighbor_sides,
            units_by_side,
            first_new_unit: world.next_unit_id(),
            step_cost,
            diplomacy: std::cell::OnceCell::new(),
        }
    }

    fn diplomacy_snapshot(&self, world: &World) -> &crate::diplomacy::DiplomacySnapshot {
        self.diplomacy
            .get_or_init(|| crate::diplomacy::DiplomacySnapshot::new(world))
    }

    fn top(&self, r: RealmId) -> RealmId {
        World::top_of(&self.tops, r)
    }

    fn side_of(&self, p: ProvinceId) -> RealmId {
        self.side_of
            .get(usize::from(p.0))
            .copied()
            .unwrap_or(RealmId(0))
    }

    /// 陣営 `side` のユニット (現在の状態、ID 昇順)。日の始めの一覧と、その後に編成されたユニット。
    fn side_units<'a>(&'a self, world: &'a World, side: RealmId) -> impl Iterator<Item = &'a Unit> + 'a {
        let listed = self
            .units_by_side
            .get(&side)
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .filter_map(move |&id| world.unit(id));
        let start = world
            .units()
            .partition_point(|u| u.id.0 < self.first_new_unit);
        let fresh = world.units()[start..]
            .iter()
            .filter(move |u| self.top(u.owner) == side);
        listed.chain(fresh)
    }

    fn side_strength(&self, world: &World, side: RealmId) -> Fixed {
        self.side_units(world, side).map(|u| u.strength).sum()
    }

    /// 陣営が脱落していないか (脱落した陣営は戦争中でも敵として扱わない)。判定は
    /// [`World::is_realm_eliminated`] に一元化する (終局判定・GUI の敗北画面と同じ)。
    fn is_active(&self, world: &World, side: RealmId) -> bool {
        !world.is_realm_eliminated(side)
    }
}

/// M4d: 陣営 `attacker` が陣営 `defenders` を攻めるときの防御補正 (宣戦と編成の目標用)。地形は
/// `rules.defender_bonus` で代表し、部隊の種類は双方の陣営の兵力加重の平均倍率を使う
/// ([`crate::catalog::effective_bonus`])。種類が 1 つなら `rules.defender_bonus` そのもの。
fn side_bonus(day: &AiDay, world: &World, attacker: RealmId, defenders: &[RealmId]) -> Fixed {
    let base = world.scenario.rules.defender_bonus();
    if world.combat_uniform() {
        return base;
    }
    let mine: Vec<UnitId> = day.side_units(world, attacker).map(|u| u.id).collect();
    let theirs: Vec<UnitId> = defenders
        .iter()
        .flat_map(|&d| day.side_units(world, d).map(|u| u.id))
        .collect();
    crate::catalog::effective_bonus(
        base,
        world.mean_multiplier(&theirs, true),
        world.mean_multiplier(&mine, false),
    )
    .unwrap_or(Fixed::MAX)
}

/// M4d: 編成する部隊の種類を選ぶ。
///
/// 自国の部隊の種類ごとの数を `ai_recruit_weight` の比に近づける: 「数 ÷ 重み」が小さい種類から順に見て
/// (同じなら添字の小さい種類)、払えればその種類にする。既定の資源 (予備を含む) が足りなければ貯めるため
/// `None` (今日は編成しない)。既定以外の資源だけが足りなければ次の種類を見る。重み 0 の種類は編成しない。
/// 種類が 1 つなら M4c までと同じ (払えればその種類)。
fn choose_recruit_type(world: &World, realm: RealmId, profile: &AiProfile) -> Option<UnitTypeId> {
    let types = &world.catalog.unit_types;
    let mut counts = vec![0u64; types.len()];
    for u in world.units() {
        if u.owner == realm {
            if let Some(c) = counts.get_mut(usize::from(u.unit_type.0)) {
                *c += 1;
            }
        }
    }
    let mut order: Vec<usize> = (0..types.len()).filter(|&i| types[i].ai_recruit_weight > 0).collect();
    // counts[a] / w[a] < counts[b] / w[b] を掛け算で比べる (整数で決定論)。
    order.sort_by(|&a, &b| {
        let lhs = counts[a] * u64::from(types[b].ai_recruit_weight);
        let rhs = counts[b] * u64::from(types[a].ai_recruit_weight);
        lhs.cmp(&rhs).then(a.cmp(&b))
    });
    for i in order {
        let mut main_short = false;
        let mut extra_short = false;
        for (ri, &c) in world.recruit_costs(realm, UnitTypeId(i as u16)).iter().enumerate() {
            let need = if ri == 0 { c + profile.reserve_stockpile } else { c };
            if world.stockpile_of(realm, crate::catalog::ResourceId(ri as u16)) < need {
                if ri == 0 {
                    main_short = true;
                } else {
                    extra_short = true;
                }
            }
        }
        if main_short {
            return None;
        }
        if !extra_short {
            return Some(UnitTypeId(i as u16));
        }
    }
    None
}

fn is_land(world: &World, p: ProvinceId) -> bool {
    p.0 != 0 && world.province(p).is_some_and(|q| q.kind.is_land_passable())
}

/// 多始点 Dijkstra の作業領域 (世代カウンタ式。中身は結果に影響しない)。
/// 鍵は `(距離, 始点のタグ)` の辞書順なので、同じ距離なら小さいタグ (= 小さい ID の目標) が勝つ。
pub(crate) struct AiScratch {
    generation: u32,
    stamp: Vec<u32>,
    settled: Vec<u32>,
    dist: Vec<u64>,
    tag: Vec<u32>,
    heap: BinaryHeap<Reverse<(u64, u32, u16)>>,
}

impl AiScratch {
    pub(crate) fn new(num_provinces: usize) -> Self {
        AiScratch {
            generation: 0,
            stamp: vec![0; num_provinces],
            settled: vec![0; num_provinces],
            dist: vec![0; num_provinces],
            tag: vec![0; num_provinces],
            heap: BinaryHeap::new(),
        }
    }

    /// `sources` (`(始点, 初期距離, タグ)`) から探索する。`enter(q)` が偽の頂点には入らず、
    /// `expand(p)` が偽の頂点からは先へ広げない。`on_settle(p)` が `true` を返したら打ち切る。
    fn run(
        &mut self,
        graph: &AdjacencyGraph,
        sources: impl Iterator<Item = (ProvinceId, u64, u32)>,
        enter: impl Fn(ProvinceId) -> bool,
        expand: impl Fn(ProvinceId) -> bool,
        mut on_settle: impl FnMut(ProvinceId) -> bool,
    ) {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.settled.iter_mut().for_each(|s| *s = 0);
            self.generation = 1;
        }
        let g = self.generation;
        self.heap.clear();
        let n = self.stamp.len();
        for (p, d, t) in sources {
            let i = usize::from(p.0);
            if i >= n || !enter(p) {
                continue;
            }
            if self.stamp[i] != g || (d, t) < (self.dist[i], self.tag[i]) {
                self.stamp[i] = g;
                self.dist[i] = d;
                self.tag[i] = t;
                self.heap.push(Reverse((d, t, p.0)));
            }
        }
        while let Some(Reverse((d, t, raw))) = self.heap.pop() {
            let i = usize::from(raw);
            if self.settled[i] == g || (self.dist[i], self.tag[i]) != (d, t) {
                continue;
            }
            self.settled[i] = g;
            let p = ProvinceId(raw);
            if on_settle(p) {
                break;
            }
            if !expand(p) {
                continue;
            }
            for e in graph.neighbors(p) {
                let j = usize::from(e.to.0);
                if j >= n || self.settled[j] == g || !enter(e.to) {
                    continue;
                }
                let nd = d + u64::from(e.cost);
                if self.stamp[j] != g || (nd, t) < (self.dist[j], self.tag[j]) {
                    self.stamp[j] = g;
                    self.dist[j] = nd;
                    self.tag[j] = t;
                    self.heap.push(Reverse((nd, t, e.to.0)));
                }
            }
        }
    }

    /// 直前の探索で確定した `(距離, タグ)`。
    fn get(&self, p: ProvinceId) -> Option<(u64, u32)> {
        let i = usize::from(p.0);
        (i < self.settled.len() && self.settled[i] == self.generation && self.generation != 0)
            .then(|| (self.dist[i], self.tag[i]))
    }
}

/// `realm` (最上位 Realm) の 1 日の判断 (状態は変えない)。最上位でない・存在しない Realm は空。
///
/// 返す順は 宣戦 → 編成 → 移動 (`UnitId` 昇順)。[`World::step`] の日次処理はこの順に適用する。
pub fn decide_daily(world: &World, realm: RealmId) -> Vec<SimCommand> {
    let day = AiDay::new(world);
    let mut scratch = AiScratch::new(world.adjacency().num_provinces());
    decide_with(&day, &mut scratch, &BattleIndex::new(world), world, realm, None)
}

/// ユニットが AI の再判断を必要とするか (モジュール説明の「目標が無効になる条件」)。
/// 存在しないユニットは `false`。AI 担当かどうかは見ない。
pub fn unit_needs_orders(world: &World, unit: UnitId) -> bool {
    world
        .unit(unit)
        .is_some_and(|u| needs_orders(world, u, world.defending_battle(u.id).is_some()))
}

/// `defending`: `u` が戦闘の防御側か (呼び出し側が [`BattleIndex`] などで引く)。
fn needs_orders(world: &World, u: &Unit, defending: bool) -> bool {
    if defending {
        return false; // 戦闘の防御側はその場で戦う
    }
    let Some(dest) = u.movement.as_ref().and_then(|mv| mv.path.last().copied()) else {
        return true; // 止まっている
    };
    if !world.can_enter(u.owner, dest) {
        return true;
    }
    let Some(order) = world.ai_orders.get(&u.id).filter(|o| o.target == dest) else {
        return false; // AI 以外の命令 (または記憶なし) は経路を維持する
    };
    let controller = world.province(dest).and_then(|p| p.controller);
    if order.attack && controller.is_some_and(|c| world.is_friendly(c, u.owner)) {
        return true; // 占領済み (M6: 友軍が取り返した土地も)
    }
    if let Some(b) = order.battle {
        let enemy_land = controller.is_some_and(|c| world.at_war(c, u.owner));
        if world.battle(b).is_none() && !enemy_land {
            return true; // 戦闘が終わり、もう敵地でない
        }
    }
    false
}

/// 敵ユニットの兵力の集計 (プロヴィンスごと)。
#[derive(Default)]
struct EnemyStrengths {
    /// 現在地 (すべての敵ユニット)。
    at: BTreeMap<ProvinceId, Fixed>,
    /// 現在地 (戦闘に参加していない敵ユニットだけ。隣の土地への脅威)。
    free_at: BTreeMap<ProvinceId, Fixed>,
    /// 次の行き先 (戦闘に参加していない移動中の敵ユニット)。
    next: BTreeMap<ProvinceId, Fixed>,
}

/// 判断の文脈 (1 つの最上位 Realm)。
struct Ctx<'a> {
    day: &'a AiDay,
    world: &'a World,
    realm: RealmId,
    /// 戦争中 (この日に宣戦する相手を含む) で陸地かユニットを持つ陣営 (昇順)。
    enemies: Vec<RealmId>,
    /// 自陣営の土地 (外交有効時は `reachable_friends`) が `enemies` の土地と陸路で接している (戦線がある)。
    /// 無ければ平時と同じく他陣営との国境を前線として扱う。
    has_front: bool,
    /// M6 Step 2b: `realm` から友軍領だけを通って到達できる友軍陣営集合 (自分自身を含む)。
    reachable_friends: BTreeSet<RealmId>,
    battles: &'a BattleIndex,
    /// この陣営の AI の調整値 (M4b-1)。
    profile: &'a AiProfile,
    /// M4d: 自陣営のユニット (部隊の種類が複数あるときだけ。必要兵力の平均倍率に使う)。
    own_units: Vec<UnitId>,
    /// M5a Step 3: 州タグの添字 → 重み (添字昇順。プロファイルに重みが無ければ空)。
    tag_weights: Vec<(u16, AiTagWeight)>,
    /// `--dump-ai` の記録中か (記録しない日は重みの記録を作らない)。
    tracing: bool,
}

/// 判断の時点の戦闘の参加状況 (`World` の線形探索を避ける索引)。AI のコマンドで戦闘が変わるのは
/// 戦闘中のユニットに `MoveUnit` / `StopUnit` を適用したとき (離脱) だけなので、日次処理はその
/// ときだけ作り直す ([`BattleIndex::affected_by`])。
pub(crate) struct BattleIndex {
    /// 戦闘に参加しているユニット (攻撃側・防御側)。
    fighting: BTreeSet<UnitId>,
    /// 戦闘の防御側のユニット。
    defending: BTreeSet<UnitId>,
    /// 戦闘が起きているプロヴィンス。
    provinces: BTreeSet<ProvinceId>,
}

impl BattleIndex {
    fn new(world: &World) -> Self {
        let mut index = BattleIndex {
            fighting: BTreeSet::new(),
            defending: BTreeSet::new(),
            provinces: BTreeSet::new(),
        };
        for b in world.battles() {
            index.provinces.insert(b.province);
            index.fighting.extend(b.attackers.iter().chain(&b.defenders).copied());
            index.defending.extend(b.defenders.iter().copied());
        }
        index
    }

    /// `cmd` を適用すると戦闘の参加状況が変わりうるか。
    fn affected_by(&self, cmd: &SimCommand) -> bool {
        match cmd {
            SimCommand::MoveUnit { unit, .. } | SimCommand::StopUnit { unit } => {
                self.fighting.contains(unit)
            }
            _ => false,
        }
    }
}

/// `realm` から友軍領だけを通って到達できる友軍陣営集合 (自分自身を含む)。
/// 陣営単位の BFS とし、飛び地の可否は最終経路の県単位 Dijkstra と `passable` に委ねる。
fn reachable_friends(day: &AiDay, world: &World, realm: RealmId) -> BTreeSet<RealmId> {
    let mut visited = BTreeSet::from([realm]);
    if world.diplomacy_rules().is_none() {
        return visited;
    }
    let mut q = VecDeque::from([realm]);
    while let Some(cur) = q.pop_front() {
        let Some(nbs) = day.neighbor_sides.get(&cur) else {
            continue;
        };
        for &next in nbs {
            // `cur` ではなく起点 `realm` との直接判定（「同盟の同盟」を含めない）。
            if world.is_friendly(next, realm) && visited.insert(next) {
                q.push_back(next);
            }
        }
    }
    visited
}

/// `reachable` 内のいずれかの陣営の土地が `enemies` (昇順) のどれかの土地と陸路で接しているか。
fn has_front(day: &AiDay, reachable: &BTreeSet<RealmId>, enemies: &[RealmId]) -> bool {
    reachable.iter().any(|s| {
        day.neighbor_sides
            .get(s)
            .is_some_and(|n| n.iter().any(|e| enemies.binary_search(e).is_ok()))
    })
}

impl Ctx<'_> {
    /// M5a Step 3: 州 `p` のタグの重みの合計 (`attack` / `defend` は和、`garrison` は最大)。重みのある
    /// タグを持たなければ `None`。
    ///
    /// M5a Step 4: 勝利点の重みがあれば、`attack` / `defend` をそれぞれ「タグの重みの合計」と
    /// 「`floor(VP × 重み)`」の大きい方にする ([`crate::ai_profile`] の「勝利点の重み」)。
    fn tag_weight(&self, p: ProvinceId) -> Option<AiTagWeight> {
        let vp_weight = self.profile.vp_weight;
        if self.tag_weights.is_empty() && vp_weight.is_zero() {
            return None;
        }
        let mut acc = self.tag_weight_sum(p);
        if !vp_weight.is_zero() {
            let vp = self.world.province_victory_points(p);
            let (a, d) = (
                AiVpWeight::steps(vp_weight.attack, vp),
                AiVpWeight::steps(vp_weight.defend, vp),
            );
            if a > 0 || d > 0 {
                let w = acc.get_or_insert_with(AiTagWeight::default);
                w.attack = w.attack.max(a);
                w.defend = w.defend.max(d);
            }
        }
        acc
    }

    /// 州 `p` の州タグの重みの合計 ([`Ctx::tag_weight`] の M5a Step 3 の部分)。
    fn tag_weight_sum(&self, p: ProvinceId) -> Option<AiTagWeight> {
        if self.tag_weights.is_empty() {
            return None;
        }
        let mut acc: Option<AiTagWeight> = None;
        for t in self.world.province_tags.get(usize::from(p.0)).into_iter().flatten() {
            if let Ok(i) = self.tag_weights.binary_search_by_key(t, |x| x.0) {
                let w = self.tag_weights[i].1;
                let a = acc.get_or_insert_with(AiTagWeight::default);
                a.attack += w.attack;
                a.defend += w.defend;
                a.garrison = a.garrison.max(w.garrison);
            }
        }
        acc
    }

    /// M5a Step 3: 目標 `p` に州タグの重みを反映して `targets` に足す。`offensive` は敵の支配する州への
    /// 目標、`front` は前線 (平時は国境) の守り・駐屯 (必要兵力の下限 `garrison` が効く)。
    #[allow(clippy::too_many_arguments)]
    fn add_tagged_target(
        &self,
        targets: &mut BTreeMap<ProvinceId, (u64, Fixed)>,
        trace: &mut AiUnitsTrace,
        p: ProvinceId,
        kind: &'static str,
        base_tier: u64,
        demand: Fixed,
        offensive: bool,
        front: bool,
    ) {
        let Some(w) = self.tag_weight(p) else {
            add_target(targets, p, base_tier, demand);
            return;
        };
        let tier = base_tier.saturating_sub(if offensive { w.attack } else { w.defend });
        let weighted = if front && !offensive && w.garrison > Fixed::ZERO {
            let max_strength = self.world.catalog.unit_types[0].max_strength;
            demand.max(max_strength * w.garrison)
        } else {
            demand
        };
        add_target(targets, p, tier, weighted);
        if self.tracing && weighted > Fixed::ZERO && (tier != base_tier || weighted != demand) {
            let demand = weighted;
            let world = self.world;
            let tags = world
                .province_tags
                .get(usize::from(p.0))
                .into_iter()
                .flatten()
                .filter(|t| self.tag_weights.binary_search_by_key(*t, |x| x.0).is_ok())
                .map(|&t| world.tag_names[usize::from(t)].clone())
                .collect();
            let victory_points = if self.profile.vp_weight.is_zero() {
                0
            } else {
                world.province_victory_points(p)
            };
            trace.tagged.push(AiTagTargetTrace {
                province: p.0,
                tags,
                kind,
                base_tier,
                tier,
                demand,
                victory_points,
            });
        }
    }

    fn is_enemy(&self, side: RealmId) -> bool {
        self.enemies.binary_search(&side).is_ok()
    }

    /// 自陣営のユニットが入れる土地か (`World::can_enter` と同じ。宣戦予定の相手も敵とみなす。
    /// M6: 外交有効時は友軍 (同盟国など。[`World::is_friendly`]) の土地も入れる)。
    fn passable(&self, p: ProvinceId) -> bool {
        let s = self.day.side_of(p);
        s.0 != 0
            && (s == self.realm
                || self.is_enemy(s)
                || (self.world.diplomacy_rules().is_some()
                    && self.world.is_friendly(s, self.realm)))
    }

    fn own_provinces(&self) -> &[ProvinceId] {
        self.day
            .side_provinces
            .get(&self.realm)
            .map_or(&[], Vec::as_slice)
    }

    /// 敵陣営のユニットの兵力の集計。
    fn enemy_strengths(&self) -> EnemyStrengths {
        let mut s = EnemyStrengths::default();
        for &e in &self.enemies {
            for u in self.day.side_units(self.world, e) {
                *s.at.entry(u.location).or_insert(Fixed::ZERO) += u.strength;
                if self.battles.fighting.contains(&u.id) {
                    continue; // 戦闘中の敵は隣の土地への脅威に数えない
                }
                *s.free_at.entry(u.location).or_insert(Fixed::ZERO) += u.strength;
                if let Some(&p) = u.movement.as_ref().and_then(|mv| mv.path.first()) {
                    *s.next.entry(p).or_insert(Fixed::ZERO) += u.strength;
                }
            }
        }
        s
    }
}

pub(crate) fn decide_with(
    day: &AiDay,
    scratch: &mut AiScratch,
    battles: &BattleIndex,
    world: &World,
    realm: RealmId,
    trace: Option<&mut AiTraceEntry>,
) -> Vec<SimCommand> {
    let mut cmds = Vec::new();
    if realm.0 == 0 || world.realm(realm).is_none_or(|r| r.parent.is_some()) {
        return cmds;
    }
    let profile = world.ai_profile(realm);
    // 戦争中の最上位陣営 (`World::at_war` と同じ: 戦争の記録は最上位どうしの組) のうち、陸地も
    // ユニットも持たないもの (滅んだ陣営) は敵として扱わない。
    let mut enemies: Vec<RealmId> = world
        .wars()
        .iter()
        .filter_map(|&(a, b)| match (a == realm, b == realm) {
            (true, false) => Some(b),
            (false, true) => Some(a),
            _ => None,
        })
        .filter(|&r| r.0 != 0 && day.top(r) == r && day.is_active(world, r))
        .collect();
    enemies.sort_unstable();
    enemies.dedup();
    let reachable = reachable_friends(day, world, realm);

    // M5b Step 2: 月初の講和の検討 (宣戦より先)。AI どうしで講和したら、この日の残りの判断はしない。
    let mut peace_trace = Vec::new();
    if profile.peace.propose && !enemies.is_empty() && world.is_month_start() {
        let made_peace = plan_peace(
            world,
            realm,
            &enemies,
            &profile,
            &mut cmds,
            trace.is_some().then_some(&mut peace_trace),
        );
        if made_peace {
            if let Some(t) = trace {
                *t = AiTraceEntry {
                    tick: world.clock.tick,
                    day: world.clock.day_index(),
                    realm: tag_of(world, realm),
                    profile: profile.name.clone(),
                    strength: day.side_strength(world, realm),
                    enemies: enemies.iter().map(|&e| tag_of(world, e)).collect(),
                    has_front: has_front(day, &reachable, &enemies),
                    peace: peace_trace,
                    ..AiTraceEntry::default()
                };
            }
            return cmds;
        }
    }

    // M6 Step 2: 月初の能動外交 (講和成立日は上で return 済み)。同盟を破棄した日は残判断を打ち切る。
    // それ以外の同日外交対象は宣戦から除外する。
    let mut diplomacy_trace = None;
    let skip_war = if world.diplomacy_rules().is_some() && world.is_month_start() {
        let mut dt = trace.is_some().then(AiDiplomacyTrace::default);
        let (skip, broke_alliance) =
            plan_diplomacy(day, world, realm, &profile, &mut cmds, dt.as_mut());
        diplomacy_trace = dt;
        if broke_alliance {
            if let Some(t) = trace {
                *t = AiTraceEntry {
                    tick: world.clock.tick,
                    day: world.clock.day_index(),
                    realm: tag_of(world, realm),
                    profile: profile.name.clone(),
                    strength: day.side_strength(world, realm),
                    enemies: enemies.iter().map(|&e| tag_of(world, e)).collect(),
                    has_front: has_front(day, &reachable, &enemies),
                    peace: peace_trace,
                    diplomacy: diplomacy_trace,
                    ..AiTraceEntry::default()
                };
            }
            return cmds;
        }
        skip
    } else {
        BTreeSet::new()
    };

    let mut war_trace = None;
    if profile.declare_war && !has_front(day, &reachable, &enemies) {
        let condition = world.ai_condition(realm, crate::scripted::AiCondition::DeclareWar);
        war_trace = trace.is_some().then(|| AiWarTrace {
            margin: world.ai_war_margin(realm, &profile),
            candidates: Vec::new(),
            declared: None,
            condition,
        });
        let target = if condition == Some(false) {
            None
        } else {
            choose_war_target(day, world, realm, &profile, &skip_war, war_trace.as_mut())
        };
        if let Some(target) = target {
            cmds.push(SimCommand::DeclareWar { a: realm, b: target });
            enemies.push(target);
            enemies.sort_unstable();
            if let Some(wt) = war_trace.as_mut() {
                wt.declared = Some(tag_of(world, target));
            }
        }
    }
    let ctx = Ctx {
        day,
        world,
        realm,
        has_front: has_front(day, &reachable, &enemies),
        reachable_friends: reachable,
        enemies,
        battles,
        profile: &profile,
        own_units: if world.combat_uniform() {
            Vec::new()
        } else {
            day.side_units(world, realm).map(|u| u.id).collect()
        },
        tag_weights: profile
            .tag_weights
            .iter()
            .filter_map(|(tag, &w)| {
                world
                    .tag_names
                    .binary_search(tag)
                    .ok()
                    .map(|i| (i as u16, w))
            })
            .collect(),
        tracing: trace.is_some(),
    };
    let enemy = ctx.enemy_strengths();
    let recruit_type = choose_recruit_type(world, realm, &profile);
    let mut recruit_trace = trace.is_some().then(|| AiRecruitTrace {
        stockpile: world.stockpile(realm),
        threshold: world.recruit_costs(realm, recruit_type.unwrap_or_default())[0]
            + profile.reserve_stockpile,
        goal: None,
        site: None,
        unit_type: recruit_type.map(|t| world.catalog.unit_type(t).id.clone()),
        reason: "",
    });
    let recruit_allowed =
        world.ai_condition(realm, crate::scripted::AiCondition::Recruit) != Some(false);
    if !recruit_allowed {
        if let Some(t) = recruit_trace.as_mut() {
            t.reason = "condition";
        }
    }
    if let Some(province) = recruit_allowed
        .then(|| choose_recruit_site(&ctx, scratch, &enemy.at, recruit_type, recruit_trace.as_mut()))
        .flatten()
    {
        cmds.push(SimCommand::RecruitUnit {
            owner: realm,
            province,
            unit_type: (world.catalog.unit_types_declared)
                .then(|| recruit_type.map(|t| world.catalog.unit_type(t).id.clone()))
                .flatten(),
        });
    }
    let mut units_trace = AiUnitsTrace::default();
    plan_units(&ctx, scratch, &enemy, &mut cmds, &mut units_trace);
    if let Some(t) = trace {
        *t = AiTraceEntry {
            tick: world.clock.tick,
            day: world.clock.day_index(),
            realm: tag_of(world, realm),
            profile: profile.name.clone(),
            strength: day.side_strength(world, realm),
            enemies: ctx.enemies.iter().map(|&e| tag_of(world, e)).collect(),
            has_front: ctx.has_front,
            war: war_trace,
            recruit: recruit_trace.unwrap_or_default(),
            units: units_trace,
            choices: Vec::new(),
            peace: peace_trace,
            diplomacy: diplomacy_trace,
        };
    }
    cmds
}

/// M5b Step 2: 月初の講和の検討 ([`crate::peace`] の「AI からの提案」)。AI どうしで講和するコマンドを
/// 積んだら `true` (その日の残りの判断はしない)。プレイヤーへの提案は積んで続ける。
fn plan_peace(
    world: &World,
    realm: RealmId,
    enemies: &[RealmId],
    profile: &AiProfile,
    cmds: &mut Vec<SimCommand>,
    mut trace: Option<&mut Vec<AiPeaceTrace>>,
) -> bool {
    use crate::cession::PeaceTerms;
    use crate::peace::peace_acceptance;
    let w = &profile.peace;
    for &enemy in enemies {
        let days = world.war_days(realm, enemy);
        let mut note = |terms: Option<PeaceTerms>, mine, theirs, action: &'static str| {
            if let Some(t) = trace.as_deref_mut() {
                t.push(AiPeaceTrace {
                    enemy: tag_of(world, enemy),
                    days,
                    terms: terms.map(PeaceTerms::console_name),
                    mine,
                    theirs,
                    action,
                });
            }
        };
        if days < u64::from(w.min_days) {
            note(None, None, None, "too_early");
            continue;
        }
        if world.peace_proposal_between(realm, enemy).is_some() {
            note(None, None, None, "pending");
            continue;
        }
        // 占領地の割譲 (現状のまま) → 白紙の順。白紙を先にすると、膠着した戦争で負けている側が
        // 占領地をすべて取り戻し、ほぼ滅んだ陣営が立ち直って決着が遠のくため。
        let order = [PeaceTerms::CedeOccupied, PeaceTerms::White];
        let enemy_ai = world.is_ai(enemy);
        for terms in order {
            let mine = peace_acceptance(world, enemy, realm, terms);
            if !mine.accept {
                note(Some(terms), Some(mine), None, "self_rejects");
                continue;
            }
            if !enemy_ai {
                note(Some(terms), Some(mine), None, "proposed");
                cmds.push(SimCommand::ProposePeace {
                    from: realm,
                    to: enemy,
                    terms,
                });
                break;
            }
            let theirs = peace_acceptance(world, realm, enemy, terms);
            if theirs.accept {
                note(Some(terms), Some(mine), Some(theirs), "peace");
                cmds.push(SimCommand::ProposePeace {
                    from: realm,
                    to: enemy,
                    terms,
                });
                return true;
            }
            note(Some(terms), Some(mine), Some(theirs), "enemy_rejects");
        }
    }
    false
}

/// M6 Step 2: 月初の能動外交 (同盟破棄 → 包囲網参加 → 同盟提案)。
/// 戻り値は `(skip_war, broke_alliance)`。`broke_alliance` が真なら同盟を 1 件破棄して即戻り、
/// 呼び出し側はその日の残判断を打ち切る (旧同盟領への `MoveUnit` 失敗を構造的に防ぐ)。
fn plan_diplomacy(
    day: &AiDay,
    world: &World,
    realm: RealmId,
    profile: &AiProfile,
    cmds: &mut Vec<SimCommand>,
    mut trace: Option<&mut AiDiplomacyTrace>,
) -> (BTreeSet<RealmId>, bool) {
    use crate::diplomacy::{alliance_acceptance_with, alliance_factors_with};
    let mut skip_war = BTreeSet::new();
    let mut skip_alliance = BTreeSet::new();
    let Some(rules) = world.diplomacy_rules() else {
        return (skip_war, false);
    };
    let snap = day.diplomacy_snapshot(world);
    if snap.is_realm_eliminated(realm) {
        return (skip_war, false);
    }

    // (0) 同盟破棄: 共に戦う敵も共通の脅威もなくなった同盟を月初に 1 件だけ破棄する。
    if profile.alliance.propose {
        for ally in world.allies_of(realm) {
            let shared_war = world.wars().iter().any(|&(a, b)| {
                let e = if a == realm {
                    b
                } else if b == realm {
                    a
                } else {
                    return false;
                };
                e != ally && world.at_war(ally, e)
            });
            if shared_war {
                continue;
            }
            if alliance_factors_with(world, snap, ally, realm, &profile.alliance).common_threat > Fixed::ZERO {
                continue;
            }
            cmds.push(SimCommand::BreakAlliance { a: realm, b: ally });
            if let Some(dt) = trace.as_deref_mut() {
                dt.alliance_broken = Some(tag_of(world, ally));
            }
            return (skip_war, true);
        }
    }

    // (1) 包囲網参加: 外交有効なら常に検討 (新プロファイル項目なし)。
    if world.coalition_of(realm).is_none() {
        let rr = snap.side_land_ratio(realm);
        if rr < rules.coalition_threshold {
            let best = world
                .realms
                .iter()
                .skip(1)
                .map(|r| r.id)
                .filter(|&t| {
                    t != realm
                        && world.top_realm(t) == t
                        && !snap.is_realm_eliminated(t)
                        && !world.at_war(realm, t)
                        && !world.is_allied(realm, t)
                        && world.truce_until(realm, t).is_none()
                })
                .filter_map(|t| {
                    let rt = snap.side_land_ratio(t);
                    (rt >= rules.coalition_threshold && rr < rt).then_some((rt, Reverse(t)))
                })
                .max()
                .map(|(_, Reverse(t))| t);
            if let Some(t) = best {
                cmds.push(SimCommand::JoinCoalition { realm, target: t });
                skip_war.insert(t);
                if let Some(ms) = world.coalitions().get(&t) {
                    skip_war.extend(ms.iter().copied());
                }
                skip_alliance.insert(t);
                if let Some(dt) = trace.as_deref_mut() {
                    dt.coalition_joined = Some(tag_of(world, t));
                }
            }
        }
    }

    // (2) 同盟提案: propose が真かつ上限未満。AI 候補を優先し、無ければ人間候補へフォールバック。
    let max_allies = usize::from(rules.max_allies);
    if profile.alliance.propose && world.ally_count(realm) < max_allies {
        let mut best_ai: Option<(Fixed, Reverse<RealmId>, usize)> = None;
        let mut best_human: Option<(Fixed, Reverse<RealmId>, usize)> = None;
        let others: Vec<RealmId> = world
            .realms
            .iter()
            .skip(1)
            .map(|r| r.id)
            .filter(|&other| {
                other != realm
                    && !skip_alliance.contains(&other)
                    && world.top_realm(other) == other
                    && !snap.is_realm_eliminated(other)
                    && !world.at_war(realm, other)
                    && !world.is_allied(realm, other)
                    && world.truce_until(realm, other).is_none()
                    && world.alliance_cooldown_until(realm, other).is_none()
                    && world.ally_count(other) < max_allies
                    && !world.in_coalition(realm, other)
                    && !world.in_coalition(other, realm)
                    && world.alliance_proposal_between(realm, other).is_none()
            })
            .collect();
        for other in others {
            let mine = alliance_acceptance_with(world, snap, other, realm);
            if !mine.accept {
                if let Some(dt) = trace.as_deref_mut() {
                    dt.candidates.push(AiAllianceCandidateTrace {
                        target: tag_of(world, other),
                        mine,
                        theirs: None,
                        action: "self_rejects",
                    });
                }
                continue;
            }
            if world.is_ai(other) {
                let theirs = alliance_acceptance_with(world, snap, realm, other);
                let action = if theirs.accept {
                    let key = (mine.factors.score + theirs.factors.score, Reverse(other));
                    let idx = trace.as_ref().map_or(0, |dt| dt.candidates.len());
                    if best_ai.is_none_or(|(s, r, _)| key > (s, r)) {
                        best_ai = Some((key.0, key.1, idx));
                    }
                    "ai_candidate"
                } else {
                    "target_rejects"
                };
                if let Some(dt) = trace.as_deref_mut() {
                    dt.candidates.push(AiAllianceCandidateTrace {
                        target: tag_of(world, other),
                        mine,
                        theirs: Some(theirs),
                        action,
                    });
                }
            } else {
                let key = (mine.factors.score, Reverse(other));
                let idx = trace.as_ref().map_or(0, |dt| dt.candidates.len());
                if best_human.is_none_or(|(s, r, _)| key > (s, r)) {
                    best_human = Some((key.0, key.1, idx));
                }
                if let Some(dt) = trace.as_deref_mut() {
                    dt.candidates.push(AiAllianceCandidateTrace {
                        target: tag_of(world, other),
                        mine,
                        theirs: None,
                        action: "human_candidate",
                    });
                }
            }
        }
        if let Some((_, Reverse(best), idx)) = best_ai.or(best_human) {
            cmds.push(SimCommand::ProposeAlliance { from: realm, to: best });
            skip_war.insert(best);
            if let Some(dt) = trace {
                dt.alliance_proposed = Some(tag_of(world, best));
                if let Some(c) = dt.candidates.get_mut(idx) {
                    c.action = "proposed";
                }
            }
        }
    }

    (skip_war, false)
}

/// 宣戦の相手: 隣接する他の最上位陣営 (M5b: 停戦中の相手を除く。M6: 同盟国・同じ包囲網の仲間・保留提案相手・同日外交対象も除く) のうち、
/// 自陣営の総兵力 (外交有効時は標的に到達可能な攻勢包囲網の参戦兵力も合算) が敵側 (防衛同盟・防衛包囲網を合算) に対する必要兵力 × 閾値以上の
/// もので、敵側総兵力が最も小さいもの (同じなら ID の小さい方)。
fn choose_war_target(
    day: &AiDay,
    world: &World,
    realm: RealmId,
    profile: &AiProfile,
    skip_war: &BTreeSet<RealmId>,
    mut trace: Option<&mut AiWarTrace>,
) -> Option<RealmId> {
    let neighbors = day.neighbor_sides.get(&realm)?;
    let mine = day.side_strength(world, realm);
    if mine <= Fixed::ZERO {
        return None;
    }
    let ratio = world.ai_war_margin(realm, profile);
    let diplomacy = world.diplomacy_rules().is_some();
    neighbors
        .iter()
        .copied()
        .filter(|&n| {
            n != realm
                && n.0 != 0
                && !skip_war.contains(&n)
                && world.realm(n).is_some_and(|r| r.parent.is_none())
                && !world.at_war(realm, n)
                && world.truce_until(realm, n).is_none()
                // M6: 同盟国・同じ包囲網の仲間・保留中の同盟提案相手には宣戦しない。
                && !world.is_allied(realm, n)
                && !world.coalition_of(realm).is_some_and(|t| world.coalition_of(n) == Some(t))
                && world.alliance_proposal_between(realm, n).is_none()
        })
        .map(|n| {
            if diplomacy {
                let mut enemy_sides: BTreeSet<RealmId> = BTreeSet::new();
                enemy_sides.insert(n);
                let mut co_belligerents: BTreeSet<RealmId> = BTreeSet::from([realm]);
                for c in world.preview_war_callers_with(day.diplomacy_snapshot(world), realm, n) {
                    if c.realm == realm {
                        continue;
                    }
                    if c.joins_defender {
                        enemy_sides.insert(c.realm);
                    } else {
                        co_belligerents.insert(c.realm);
                    }
                }
                // 包囲網外の同盟国経由は数えない安全側の過小評価: 標的 `n` に直接隣接する
                // 攻撃側参戦国を起点に `co_belligerents` 内だけで BFS し、到達可能な味方だけ合算する。
                let mut reachable_attackers: BTreeSet<RealmId> = BTreeSet::new();
                let mut q: VecDeque<RealmId> = VecDeque::new();
                for &s in &co_belligerents {
                    if day.neighbor_sides.get(&s).is_some_and(|nb| nb.contains(&n)) {
                        reachable_attackers.insert(s);
                        q.push_back(s);
                    }
                }
                while let Some(cur) = q.pop_front() {
                    if let Some(nb) = day.neighbor_sides.get(&cur) {
                        for &next in nb {
                            if co_belligerents.contains(&next) && reachable_attackers.insert(next) {
                                q.push_back(next);
                            }
                        }
                    }
                }
                let ally_sides: BTreeSet<RealmId> = reachable_attackers
                    .into_iter()
                    .filter(|&a| a != realm && !enemy_sides.contains(&a))
                    .collect();
                let enemy_strength: Fixed = enemy_sides.iter().map(|&e| day.side_strength(world, e)).sum();
                let ally_strength: Fixed = ally_sides.iter().map(|&a| day.side_strength(world, a)).sum();
                let enemy_vec: Vec<RealmId> = enemy_sides.into_iter().collect();
                (enemy_strength, n, ally_strength, enemy_vec)
            } else {
                (day.side_strength(world, n), n, Fixed::ZERO, vec![n])
            }
        })
        .filter(|&(enemy_strength, n, ally_strength, ref enemy_vec)| {
            let required = required_attack_strength_with(enemy_strength, side_bonus(day, world, realm, enemy_vec));
            let needed = required * ratio;
            let ok = mine + ally_strength >= needed;
            if let Some(t) = trace.as_deref_mut() {
                t.candidates.push(AiWarCandidate {
                    target: tag_of(world, n),
                    strength: enemy_strength,
                    ally_strength,
                    required,
                    needed,
                    ok,
                });
            }
            ok
        })
        .map(|(enemy_strength, n, _, _)| (enemy_strength, n))
        .min()
        .map(|(_, n)| n)
}

/// 編成する場所 (モジュール説明の 2.)。
/// M6 Step 2: 友軍領には編成せず前線も自陣営基準を維持する (自国の防衛と兵力水準を崩さないため)。
fn choose_recruit_site(
    ctx: &Ctx<'_>,
    scratch: &mut AiScratch,
    enemy_at: &BTreeMap<ProvinceId, Fixed>,
    unit_type: Option<UnitTypeId>,
    mut trace: Option<&mut AiRecruitTrace>,
) -> Option<ProvinceId> {
    let mut note = |reason: &'static str| {
        if let Some(t) = trace.as_deref_mut() {
            t.reason = reason;
        }
    };
    let world = ctx.world;
    if !world.resources_enabled() {
        note("resources_disabled");
        return None;
    }
    if !ctx.profile.recruit {
        note("profile_no_recruit");
        return None;
    }
    let Some(unit_type) = unit_type else {
        note("stockpile_below_threshold");
        return None;
    };
    let graph = world.adjacency();
    let own = ctx.own_provinces();
    let side = ctx.realm;
    let foreign = |q: ProvinceId| {
        let s = ctx.day.side_of(q);
        s.0 != 0 && s != side && (!ctx.has_front || ctx.is_enemy(s))
    };
    let fronts: Vec<ProvinceId> = own
        .iter()
        .copied()
        .filter(|&p| graph.neighbors(p).iter().any(|e| foreign(e.to)))
        .collect();
    let goal = army_goal(ctx, fronts.len(), own.len());
    if let Some(t) = trace.as_deref_mut() {
        t.goal = Some(goal);
    }
    if ctx.day.side_strength(world, side) >= goal {
        if let Some(t) = trace.as_deref_mut() {
            t.reason = "goal_reached";
        }
        return None; // 必要な兵力は揃っている (際限なく編成しない)
    }
    let own_side = |p: ProvinceId| ctx.day.side_of(p) == side;
    let threatened = |p: ProvinceId| {
        enemy_at.contains_key(&p) || graph.neighbors(p).iter().any(|e| enemy_at.contains_key(&e.to))
    };
    let eligible = |p: ProvinceId| {
        world.province(p).and_then(|q| q.controller) == Some(ctx.realm)
            && !threatened(p)
            && world.check_recruit_of(ctx.realm, p, unit_type).is_ok()
    };
    // 前線からの距離の昇順 (同じなら ID の小さい方) に確定するので、最初に見つかった所が最小。
    let mut found = None;
    scratch.run(
        graph,
        fronts.iter().map(|&p| (p, 0, 0)),
        own_side,
        own_side,
        |p| {
            let hit = eligible(p);
            if hit {
                found = Some(p);
            }
            hit
        },
    );
    // 前線から届かない土地 (飛び地) しか無ければ ID の最小。
    let site = found.or_else(|| own.iter().copied().find(|&p| scratch.get(p).is_none() && eligible(p)));
    if let Some(t) = trace {
        t.site = site.map(|p| p.0);
        t.reason = if site.is_some() { "recruited" } else { "no_eligible_site" };
    }
    site
}

/// 編成をやめる自陣営の総兵力 (モジュール説明の 2.。倍率と上限はプロファイルの値)。`front_len` は前線の自陣営の土地の数、
/// `own_len` は自陣営が支配する陸プロヴィンス数。
///
/// - 戦線あり: `max(前線 × 兵力上限, 必要兵力(敵陣営の総兵力) × attack_margin)` (攻め切るのに要る兵力)。
/// - 戦線なし: `min(cap, max(前線 × 兵力上限, 相手 × 比))`。
///   `cap` は `max(前線 × 兵力上限 × max_strength_per_front, 自領土数 × 兵力上限)`。
///   狭い海峡や細長い前線でも大国が領土規模に見合う兵力を貯めて宣戦できるようにし、
///   同時に平時の AI どうしが際限なく増やし続けないよう領土・前線で頭打ちにする。
///   相手は宣戦できるとき隣接する最も弱い他陣営の総兵力に対する必要兵力 (倍率は `war_strength_ratio`)、
///   それ以外は 0。
///   M6 Step 2: 同盟国を含めず自陣営単体基準を維持する (過剰編成や同盟破棄後の空白を防ぐため)。
///   なお `ctx.has_front` 自体は到達可能な友軍前線 (`reachable_friends`) を反映する。
fn army_goal(ctx: &Ctx<'_>, front_len: usize, own_len: usize) -> Fixed {
    let (day, world) = (ctx.day, ctx.world);
    let max_str = world.catalog.unit_types[0].max_strength;
    let front = max_str.mul_int(front_len as i64);
    if ctx.has_front {
        let total: Fixed = ctx.enemies.iter().map(|&e| day.side_strength(world, e)).sum();
        let bonus = side_bonus(day, world, ctx.realm, &ctx.enemies);
        return front.max(required_attack_strength_with(total, bonus) * ctx.profile.attack_margin);
    }
    let opponent = if ctx.profile.declare_war {
        // M5b Step 2: 停戦中でない相手を優先する (全員と停戦中ならその中から)。停戦が無ければ従来どおり。
        let neighbors = day.neighbor_sides.get(&ctx.realm);
        let open = |n: &&RealmId| world.truce_until(ctx.realm, **n).is_none();
        let any_open = neighbors.into_iter().flatten().any(|n| open(&n));
        neighbors
            .into_iter()
            .flatten()
            .filter(|n| !any_open || open(n))
            .map(|&n| (day.side_strength(world, n), n))
            .min()
            .map_or(Fixed::ZERO, |(s, n)| {
                required_attack_strength_with(s, side_bonus(day, world, ctx.realm, &[n]))
                    * world.ai_war_margin(ctx.realm, ctx.profile)
            })
    } else {
        Fixed::ZERO
    };
    let cap = front
        .mul_int(ctx.profile.max_strength_per_front)
        .max(max_str.mul_int(own_len as i64));
    front.max(opponent).min(cap)
}

/// 部隊運用の目標。
struct Target {
    province: ProvinceId,
    tier: u64,
    demand: Fixed,
}

fn add_target(targets: &mut BTreeMap<ProvinceId, (u64, Fixed)>, p: ProvinceId, tier: u64, demand: Fixed) {
    if demand <= Fixed::ZERO {
        return;
    }
    let e = targets.entry(p).or_insert((tier, demand));
    e.0 = e.0.min(tier);
    e.1 = e.1.max(demand);
}

/// 部隊運用 (モジュール説明の 3.)。
fn plan_units(
    ctx: &Ctx<'_>,
    scratch: &mut AiScratch,
    enemy: &EnemyStrengths,
    cmds: &mut Vec<SimCommand>,
    trace: &mut AiUnitsTrace,
) {
    let (day, world, side) = (ctx.day, ctx.world, ctx.realm);
    // 再判断するユニットと、それ以外の自陣営のユニットが押さえている (向かっている) 兵力。
    // 休むかどうかは部隊の持ち主 (属国を含む) の補充速度で決める (実際の回復と同じ基準)。
    let rest_below = |u: &Unit| {
        if world.reinforce_rate(u.owner) > Fixed::ZERO {
            world.catalog.unit_type(u.unit_type).max_strength.div_int(2)
        } else {
            Fixed::ZERO
        }
    };
    let mut pending: Vec<&Unit> = Vec::new();
    let mut committed: BTreeMap<ProvinceId, Fixed> = BTreeMap::new();
    // 再判断したユニットの行き先 (現在地 = その場に留まる。移動中なら止める)。
    let mut orders: BTreeMap<UnitId, (ProvinceId, bool)> = BTreeMap::new();
    for u in day.side_units(world, side) {
        let controlled = u.owner == side || world.ai_realms.contains(&u.owner);
        if controlled && needs_orders(world, u, ctx.battles.defending.contains(&u.id)) {
            // 再判断したのに行き先が決まらないユニットは、無効になった経路を捨ててその場に留まる。
            orders.insert(u.id, (u.location, u.movement.is_some()));
            if u.strength < rest_below(u)
                && day.side_of(u.location) == side
                && !ctx.battles.fighting.contains(&u.id)
            {
                // 消耗したユニットは自陣営の土地で回復を待つ (小出しの攻撃と退却の繰り返しを防ぐ)。
                *committed.entry(u.location).or_insert(Fixed::ZERO) += u.strength;
                continue;
            }
            pending.push(u);
        } else {
            let at = u
                .movement
                .as_ref()
                .and_then(|mv| mv.path.last().copied())
                .unwrap_or(u.location);
            *committed.entry(at).or_insert(Fixed::ZERO) += u.strength;
        }
    }
    trace.pending = pending.len();
    assign_targets(ctx, scratch, enemy, pending, &committed, &mut orders, trace);
    // コマンド (UnitId 昇順)。
    for (unit, (to, moving)) in orders {
        let Some(u) = world.unit(unit) else {
            continue;
        };
        if to != u.location {
            cmds.push(SimCommand::MoveUnit { unit, to });
            trace.moves += 1;
        } else if moving {
            cmds.push(SimCommand::StopUnit { unit });
            trace.stops += 1;
        }
    }
}

/// 再判断するユニット `pending` に目標を割り当てて `orders` の行き先を書き換える (モジュール説明の 3.)。
fn assign_targets(
    ctx: &Ctx<'_>,
    scratch: &mut AiScratch,
    enemy: &EnemyStrengths,
    pending: Vec<&Unit>,
    committed: &BTreeMap<ProvinceId, Fixed>,
    orders: &mut BTreeMap<UnitId, (ProvinceId, bool)>,
    trace: &mut AiUnitsTrace,
) {
    if pending.is_empty() {
        return;
    }
    let (day, world, side) = (ctx.day, ctx.world, ctx.realm);
    let max_strength = world.catalog.unit_types[0].max_strength;
    let graph = world.adjacency();

    // 目標の収集。
    let attack_ratio = ctx.profile.attack_margin;
    let tiers = ctx.profile.priorities;
    // 攻撃 (戦闘の始まっていない敵地) の目標。優先度の段階は同じ値を取りうるので印を別に持つ。
    let mut attack_targets: BTreeSet<ProvinceId> = BTreeSet::new();
    let get = |m: &BTreeMap<ProvinceId, Fixed>, p: ProvinceId| m.get(&p).copied().unwrap_or(Fixed::ZERO);
    let strength_of = |ids: &[UnitId]| -> Fixed {
        ids.iter().filter_map(|&id| world.unit(id)).map(|u| u.strength).sum()
    };
    let diplomacy = world.diplomacy_rules().is_some();
    let mut raw: BTreeMap<ProvinceId, (u64, Fixed)> = BTreeMap::new();
    for b in world.battles() {
        let s = day.side_of(b.province);
        if s == side {
            let need = strength_of(&b.attackers);
            ctx.add_tagged_target(&mut raw, trace, b.province, "defend_battle", tiers.defend_battle, need, false, false);
        } else if diplomacy
            && ctx.reachable_friends.contains(&s)
            && b.attackers
                .iter()
                .any(|&a| world.unit(a).is_some_and(|u| ctx.is_enemy(day.top(u.owner))))
            && !b.defenders
                .iter()
                .any(|&d| world.unit(d).is_some_and(|u| ctx.is_enemy(day.top(u.owner))))
        {
            // M6 Step 2: combat.rs の防御側合流条件と一致させ、友軍防衛戦へ増援する。
            let need = strength_of(&b.attackers);
            ctx.add_tagged_target(&mut raw, trace, b.province, "defend_battle", tiers.defend_battle, need, false, false);
        } else if ctx.is_enemy(s)
            && b
                .attackers
                .iter()
                .any(|&a| world.unit(a).is_some_and(|u| day.top(u.owner) == side))
        {
            let bonus = world.attack_bonus(b.province, &ctx.own_units, &b.defenders);
            let need = required_attack_strength_with(strength_of(&b.defenders), bonus) * attack_ratio;
            ctx.add_tagged_target(&mut raw, trace, b.province, "attack_battle", tiers.attack_battle, need, true, false);
        }
    }
    let total: Fixed = day.side_strength(world, side);
    // 隣接する敵地のうち、勝算のある (必要兵力(防御側の兵力) × 攻撃比 <= 自陣営の総兵力) 所。そこにいる敵は
    // 攻撃で抑えるので、隣の自陣営の土地への脅威に数えない (防御に兵力を取られて攻め切れなくならないように)。
    let defense_at = |a: ProvinceId| get(&enemy.at, a) + get(&enemy.next, a);
    let mut attack_candidates: BTreeSet<ProvinceId> = BTreeSet::new();
    if diplomacy {
        // M6 Step 2b: 自陣営から友軍領経由で到達可能な友軍 (`reachable_friends`) に隣接する敵県のみ攻撃候補にする。
        for &s in &ctx.reachable_friends {
            if let Some(provs) = day.side_provinces.get(&s) {
                for &p in provs {
                    for e in graph.neighbors(p) {
                        if ctx.is_enemy(day.side_of(e.to)) {
                            attack_candidates.insert(e.to);
                        }
                    }
                }
            }
        }
    } else {
        for &p in ctx.own_provinces() {
            for e in graph.neighbors(p) {
                if ctx.is_enemy(day.side_of(e.to)) {
                    attack_candidates.insert(e.to);
                }
            }
        }
    }
    // M4d: 地形と部隊の種類を含めた実効の防御補正 (種類が 1 つで地形が無ければ `rules.defender_bonus`)。
    // 一般の形では候補の州にいる敵ユニットを ID 昇順に集める (全ユニットを 1 回だけ走査する)。
    let mut defenders_at: BTreeMap<ProvinceId, Vec<UnitId>> = BTreeMap::new();
    if !world.combat_uniform() {
        for u in world.units() {
            if attack_candidates.contains(&u.location) && ctx.is_enemy(day.top(u.owner)) {
                defenders_at.entry(u.location).or_default().push(u.id);
            }
        }
    }
    // 候補ごとの攻撃の必要兵力 (`必要兵力(防御側の兵力) × 攻撃比`)。何度も引くので先に 1 回ずつ求める。
    let need_at: BTreeMap<ProvinceId, Fixed> = attack_candidates
        .iter()
        .map(|&a| {
            let defenders = defenders_at.get(&a).map_or(&[][..], Vec::as_slice);
            let bonus = world.attack_bonus(a, &ctx.own_units, defenders);
            (a, required_attack_strength_with(defense_at(a), bonus) * attack_ratio)
        })
        .collect();
    let winnable = |a: ProvinceId| need_at.get(&a).is_some_and(|&n| n <= total);
    for &p in ctx.own_provinces() {
        let mut war_front = false;
        let mut foreign_border = false;
        let mut threat = get(&enemy.next, p);
        for e in graph.neighbors(p) {
            let s = day.side_of(e.to);
            if s.0 == 0 || s == side {
                continue;
            }
            if ctx.is_enemy(s) {
                war_front = true;
                if !winnable(e.to) {
                    threat += get(&enemy.free_at, e.to);
                }
            } else {
                foreign_border = true;
            }
        }
        if war_front {
            if threat > Fixed::ZERO {
                ctx.add_tagged_target(&mut raw, trace, p, "defend_threat", tiers.defend_threat, threat, false, true);
            } else {
                let need = max_strength.div_int(2);
                ctx.add_tagged_target(&mut raw, trace, p, "garrison", tiers.garrison, need, false, true);
            }
        } else if !ctx.has_front && foreign_border {
            ctx.add_tagged_target(&mut raw, trace, p, "garrison", tiers.garrison, max_strength, false, true);
        }
    }
    for &a in &attack_candidates {
        if ctx.battles.provinces.contains(&a) {
            continue; // 自陣営の攻撃戦闘は上で扱った (他陣営どうしの戦闘には加わらない)
        }
        let defense = defense_at(a);
        if defense <= Fixed::ZERO {
            ctx.add_tagged_target(&mut raw, trace, a, "capture_empty", tiers.capture_empty, Fixed::ONE, true, false);
        } else if winnable(a) {
            let need = need_at[&a];
            ctx.add_tagged_target(&mut raw, trace, a, "attack", tiers.attack, need, true, false);
            attack_targets.insert(a);
        }
    }
    trace.targets = raw.len();
    if raw.is_empty() {
        return;
    }
    let targets: Vec<Target> = raw
        .into_iter()
        .map(|(province, (tier, demand))| Target {
            province,
            tier,
            demand,
        })
        .collect();
    let mut remaining: Vec<Fixed> = targets
        .iter()
        .map(|t| t.demand - get(committed, t.province))
        .collect();

    // 多始点 Dijkstra で引き当てる。目標の上にいるユニットは距離 0 なので、同じかより低い優先度の
    // 目標よりもその場に留まる方を選ぶ (振動を防ぐ)。
    let mut assigned: BTreeMap<UnitId, usize> = BTreeMap::new();
    let mut open: Vec<&Unit> = pending;
    for _ in 0..ctx.profile.assign_rounds {
        if open.is_empty() || remaining.iter().all(|&r| r <= Fixed::ZERO) {
            break;
        }
        let locations: BTreeSet<ProvinceId> = open.iter().map(|u| u.location).collect();
        let mut left = locations.len();
        let sources = targets
            .iter()
            .enumerate()
            .filter(|&(i, _)| remaining[i] > Fixed::ZERO)
            .map(|(i, t)| (t.province, t.tier * day.step_cost, i as u32));
        scratch.run(
            graph,
            sources,
            |q| ctx.passable(q) || locations.contains(&q),
            |p| ctx.passable(p),
            |p| {
                if locations.contains(&p) {
                    left -= 1;
                }
                left == 0
            },
        );
        let mut progress = false;
        let mut deferred = Vec::new();
        for u in open {
            let Some((_, tag)) = scratch.get(u.location) else {
                continue; // 届く目標がない
            };
            let t = tag as usize;
            if remaining[t] > Fixed::ZERO {
                remaining[t] -= u.strength;
                assigned.insert(u.id, t);
                progress = true;
            } else {
                deferred.push(u);
            }
        }
        open = deferred;
        if !progress {
            break;
        }
    }

    // 行き先。必要兵力が集まらなかった攻撃 (戦闘の始まっていない敵地) には小出しに突入せず、
    // 隣接する到達可能な友軍 (`reachable_friends`。外交無効時は自陣営のみ) の土地 (ID の最小) で待つ (既に隣接していれば留まる)。
    let friendly = |q: ProvinceId| ctx.reachable_friends.contains(&day.side_of(q));
    let adjacent = |q: ProvinceId, a: ProvinceId| graph.neighbors(q).iter().any(|e| e.to == a);
    trace.assigned = assigned.len();
    for (unit, t) in assigned {
        let Some(u) = world.unit(unit) else {
            continue;
        };
        let mut to = targets[t].province;
        if attack_targets.contains(&targets[t].province) && remaining[t] > Fixed::ZERO {
            if friendly(u.location) && adjacent(u.location, to) {
                to = u.location;
            } else if let Some(stage) = graph.neighbors(to).iter().map(|e| e.to).filter(|&q| friendly(q)).min() {
                to = stage;
            }
        }
        if let Some(order) = orders.get_mut(&unit) {
            order.0 = to;
        }
    }
}

impl World {
    // ---- 読み取り ----

    /// AI が担当する Realm (昇順)。日次処理で評価されるのはこのうち最上位の Realm。
    pub fn ai_realms(&self) -> &BTreeSet<RealmId> {
        &self.ai_realms
    }

    /// Realm を AI が担当しているか。
    pub fn is_ai(&self, realm: RealmId) -> bool {
        self.ai_realms.contains(&realm)
    }

    /// Realm の AI の調整値 (M4b-1。`rules.ai_*` に `ai_profiles.default` と `realms.json` の `ai_profile` を重ねる)。
    pub fn ai_profile(&self, realm: RealmId) -> AiProfile {
        AiProfile::resolve(&self.scenario.rules, &self.scenario.ai_profiles, self.ai_profile_name(realm))
    }

    /// Realm に割り当てられた AI プロファイル名 (`realms.json` の `ai_profile`)。
    pub fn ai_profile_name(&self, realm: RealmId) -> Option<&str> {
        self.realm_ai_profiles
            .get(usize::from(realm.0))
            .and_then(Option::as_deref)
    }

    /// AI の判断の記録を始める / やめる (M4b-1。`gsg-cli run --dump-ai`)。シミュレーションには影響しない。
    pub fn set_ai_trace(&mut self, enabled: bool) {
        self.ai_trace = enabled.then(Vec::new);
    }

    /// これまでの AI の判断の記録を取り出す (記録は続く)。記録していなければ空。
    pub fn take_ai_trace(&mut self) -> Vec<AiTraceEntry> {
        self.ai_trace.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// AI がユニットに出した移動命令の目標の記憶 (`UnitId` 昇順)。
    pub fn ai_orders(&self) -> &BTreeMap<UnitId, AiOrder> {
        &self.ai_orders
    }

    // ---- ロード ----

    /// AI 担当を初期値 (`realms.json` の `"ai": true`) にし、目標の記憶を消す。
    pub(crate) fn init_ai(&mut self) {
        self.ai_realms = self
            .initial_ai
            .iter()
            .enumerate()
            .filter(|&(i, &ai)| i != 0 && ai)
            .map(|(i, _)| RealmId(i as u16))
            .collect();
        self.ai_orders.clear();
    }

    // ---- 日次処理 ----

    /// NPC AI の日次処理 (勝敗判定の後。モジュール説明を参照)。
    pub(crate) fn run_ai(&mut self, events: &mut Vec<WorldEvent>) {
        if self.ai_realms.is_empty() || self.match_outcome.is_some() {
            return;
        }
        let realms: Vec<RealmId> = self
            .ai_realms
            .iter()
            .copied()
            .filter(|&r| r.0 != 0 && self.realm(r).is_some_and(|x| x.parent.is_none()))
            .collect();
        if realms.is_empty() {
            return;
        }
        self.draw_ai_war_jitter();
        self.prune_ai_orders();
        let mut day = AiDay::new(self);
        let mut scratch = AiScratch::new(self.adjacency.num_provinces());
        let mut battles = BattleIndex::new(self);
        for realm in realms {
            let mut entry = self.ai_trace.is_some().then(AiTraceEntry::default);
            let cmds = decide_with(&day, &mut scratch, &battles, self, realm, entry.as_mut());
            if let (Some(entry), Some(log)) = (entry, self.ai_trace.as_mut()) {
                log.push(entry);
            }
            let stale = cmds.iter().any(|c| battles.affected_by(c));
            let first = events.len();
            for cmd in cmds {
                self.apply_ai_command(realm, cmd, events);
            }
            // M5b Step 2: 講和で支配・戦争が変わったら、残りの陣営のために集計を作り直す。
            // M6 Step 2: 外交有効時は追放 (`UnitExpelled`) でも部隊位置・戦闘が変わりうるため作り直す。
            // `UnitRecruited` は陸地支配 (>= 1) を前提とするため `is_realm_eliminated` が反転せず再構築不要。
            let diplomacy = self.diplomacy_rules().is_some();
            if events[first..].iter().any(|e| {
                matches!(
                    e,
                    WorldEvent::WarEnded { .. }
                        | WorldEvent::ProvinceControllerChanged { .. }
                        | WorldEvent::RealmParentChanged { .. }
                        | WorldEvent::RealmAnnexed { .. }
                        | WorldEvent::RealmEliminated { .. }
                        | WorldEvent::UnitDisbanded { .. }
                ) || (diplomacy && matches!(e, WorldEvent::UnitExpelled { .. }))
            }) {
                day = AiDay::new(self);
                battles = BattleIndex::new(self);
            } else if stale {
                battles = BattleIndex::new(self);
            }
        }
    }

    /// M5a Step 4: `ai_profiles` に `war_margin_jitter` があれば、最初の AI の判断の前に陣営ごとの揺らぎ
    /// `u ∈ [-1, 1]` (1/1000 刻み) を `RealmId` 順に 1 回だけ引く。揺らぎを書かないシナリオは乱数を消費しない。
    fn draw_ai_war_jitter(&mut self) {
        if !self.ai_war_jitter.is_empty() {
            return;
        }
        let jitter = self
            .scenario
            .ai_profiles
            .values()
            .any(|d| d.war_margin_jitter.is_some_and(|v| v > Fixed::ZERO));
        if !jitter {
            return;
        }
        let n = self.realms.len();
        self.ai_war_jitter = (0..n)
            .map(|_| Fixed::from_milli(self.rng_mut().range_inclusive(-1000, 1000)))
            .collect();
    }

    /// M5a Step 4: `realm` の宣戦の閾値 (`war_margin × (1 + war_margin_jitter × u)`。揺らぎが無ければ `war_margin`)。
    pub fn ai_war_margin(&self, realm: RealmId, profile: &AiProfile) -> Fixed {
        let u = self.ai_war_jitter.get(usize::from(realm.0)).copied().unwrap_or(Fixed::ZERO);
        if profile.war_margin_jitter == Fixed::ZERO || u == Fixed::ZERO {
            return profile.war_margin;
        }
        profile.war_margin * (Fixed::ONE + profile.war_margin_jitter * u)
    }

    /// M5a Step 4: AI の宣戦の閾値の揺らぎ (`index == RealmId.0`。空 = まだ引いていない・揺らぎ無し)。
    pub fn ai_war_jitter(&self) -> &[Fixed] {
        &self.ai_war_jitter
    }

    /// 目標の記憶から、存在しない・止まっている・行き先が変わったユニットの分を消す。
    fn prune_ai_orders(&mut self) {
        let units = &self.units;
        self.ai_orders.retain(|id, order| {
            units
                .binary_search_by_key(id, |u| u.id)
                .ok()
                .and_then(|i| units[i].movement.as_ref())
                .and_then(|mv| mv.path.last())
                == Some(&order.target)
        });
    }

    fn apply_ai_command(&mut self, realm: RealmId, cmd: SimCommand, events: &mut Vec<WorldEvent>) {
        let order = match cmd {
            SimCommand::MoveUnit { unit, to } => self.unit(unit).map(|u| {
                let attack = self
                    .province(to)
                    .and_then(|p| p.controller)
                    .is_some_and(|c| self.at_war(c, u.owner));
                (
                    unit,
                    AiOrder {
                        target: to,
                        attack,
                        battle: self.battle_at(to).map(|b| b.id),
                    },
                )
            }),
            _ => None,
        };
        match self.apply_command_without_on_actions(cmd) {
            Ok(result) => {
                events.extend(result.events);
                if let Some((unit, order)) = order {
                    self.ai_orders.insert(unit, order);
                }
            }
            Err(e) => events.push(WorldEvent::AiCommandFailed {
                realm,
                reason: e.to_string(),
            }),
        }
    }

    // ---- コマンド ----

    /// `SetRealmAi`: AI 担当を切り替える。無効にしたら、その Realm のユニットの目標の記憶を消す。
    pub(crate) fn cmd_set_realm_ai(
        &mut self,
        realm: RealmId,
        enabled: bool,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(realm)?;
        if self.ai_realms.contains(&realm) == enabled {
            let state = if enabled { "AI 担当です" } else { "AI 担当ではありません" };
            return Ok((
                format!("{} は既に {state} (変更なし)", self.realm_label(realm)),
                Vec::new(),
            ));
        }
        let mut events = Vec::new();
        if enabled {
            self.ai_realms.insert(realm);
            // AI は保留中の提案に答えないので、この陣営宛ての提案は期限切れとして外す
            // (残すと AI 自身の月初の講和の提案も止まる)。
            self.withdraw_peace_proposals_to(realm, &mut events);
            self.withdraw_alliance_proposals_to(realm, &mut events);
        } else {
            self.ai_realms.remove(&realm);
            let owned: Vec<UnitId> = self
                .units
                .iter()
                .filter(|u| u.owner == realm)
                .map(|u| u.id)
                .collect();
            for id in owned {
                self.ai_orders.remove(&id);
            }
        }
        let done = if enabled { "AI 担当にしました" } else { "AI 担当から外しました" };
        Ok((
            format!("{} を {done}", self.realm_label(realm)),
            {
                events.push(WorldEvent::RealmAiChanged { realm, enabled });
                events
            },
        ))
    }
}

#[cfg(test)]
#[path = "ai_tests.rs"]
mod tests;
