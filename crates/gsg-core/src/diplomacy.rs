//! M6: 外交 (防衛同盟と包囲網)。
//!
//! 画面の 1 行:
//! - 防衛同盟: 「同盟国が宣戦されたら、自動で参戦する（停戦中でも守りに入る）」。
//! - 包囲網: 「陸地の 30% 以上を持つ大国には包囲網を作れる。仲間が戦えば一斉に参戦する」。
//!
//! `scenario.json` の `rules.diplomacy` ([`crate::scenario::DiplomacyRules`]) があるシナリオだけで動く。
//! 無いシナリオでは外交コマンドはすべて [`CommandError::DiplomacyDisabled`] になり、状態も空のまま
//! (`data_hash` / `state_hash` / セーブも M5b のまま)。
//!
//! # 動的状態 ([`World`]。すべて最上位陣営の ID)
//! - `alliances`: 同盟の組 `(小さい ID, 大きい ID)`。戦争中の組とは重ならない。
//! - `alliance_proposals`: プレイヤーへの保留中の提案 `(from, to)` (組ごとに 1 件まで)。
//! - `alliance_cooldowns`: 拒否・期限切れの後に提案できない組 `(小さい ID, 大きい ID)` → この日から提案できる。
//! - `coalitions`: 包囲網 `標的 → 加盟国` (空にならない。1 陣営が加われる包囲網は 1 つまで)。
//!
//! # 友軍 ([`World::is_friendly`])
//! 同じ陣営・同盟国・同じ標的と戦っている包囲網の仲間 (互いに戦争中でない)。友軍の土地には入れ、
//! 退却でき、補充できる (費用は部隊の所有者の資源)。友軍の土地を敵から取り返したら、その所有者へ戻す。
//! 平時の包囲網の仲間は友軍ではない (通行できない)。
//!
//! # 同盟
//! - [`SimCommand::ProposeAlliance`](crate::SimCommand::ProposeAlliance): 締結の条件 (互いに戦争中でない・
//!   同盟していない・停戦中でない・待ち期間でない・双方の同盟が上限未満・相手の包囲網に加わっていない・
//!   保留が無い) を満たせば、相手が AI ならその場で [`alliance_acceptance`] で判定し、プレイヤーなら保留にする。
//! - [`SimCommand::RespondAlliance`](crate::SimCommand::RespondAlliance): 受諾のときは条件を確かめ直し、
//!   満たさなくなっていれば (エラーにせず) `AllianceAnswered { reason: Invalidated }` で取り下げる。
//! - 拒否・期限切れは `reject_cooldown_days` の待ち期間を作る。
//! - [`SimCommand::BreakAlliance`](crate::SimCommand::BreakAlliance): 同盟を外し、`break_truce_days` の停戦を
//!   作る。入れなくなった部隊は追放する。
//! - [`SimCommand::FormAlliance`](crate::SimCommand::FormAlliance) (開発者用): 上限・停戦・待ち期間・受諾判定を
//!   飛ばして結ぶ。
//!
//! # 包囲網
//! - 加入 ([`SimCommand::JoinCoalition`](crate::SimCommand::JoinCoalition)): 標的の支配率が
//!   `coalition_threshold` 以上、自分は未満かつ標的より小さく、標的と戦争中・同盟・停戦中でなく、
//!   ほかの包囲網に加わっていないこと。
//! - 脱退 ([`SimCommand::LeaveCoalition`](crate::SimCommand::LeaveCoalition))・講和 (`MakePeace` の当事者が
//!   標的と加盟国なら抜ける)・資格の喪失 (日次処理) で抜ける。標的の支配率が `coalition_dissolve_ratio` を
//!   下回るか、加盟国がいなくなると解散する。
//!
//! # 自動参戦 (`DeclareWar`。1 段だけで連鎖しない)
//! 攻撃側 `ta` が防衛側 `tb` に宣戦すると、宣戦前の状態から次の参戦を集め (それぞれ ID 昇順。同じ組は
//! 主戦争 > 1 > 2 > 3 の順で先のものだけ)、主戦争の後に 1 → 2 → 3 の順で適用する:
//! 1. 防衛同盟: `tb` の同盟国 `c` が `ta` と戦争に入る (停戦を破る)。
//! 2. 防衛包囲網: `tb` が `ta` への包囲網の加盟国なら、ほかの加盟国が `ta` と戦争に入る (停戦を破る)。
//! 3. 攻勢包囲網: `ta` が `tb` への包囲網の加盟国なら、ほかの加盟国 (標的・攻撃側と戦争中でない、標的と
//!    同盟・停戦していない) が `tb` と戦争に入る。
//!
//! 参戦する組が同盟していたら (三角同盟) 停戦なしで同盟を外す (`AllianceBroken`)。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::adjacency::EdgeKind;
use crate::fixed::Fixed;
use crate::scenario::DiplomacyRules;
use crate::types::{CommandError, ProvinceKind, RealmId, WorldEvent};
use crate::world::World;

/// 同盟の受諾・拒否の理由 (GUI で 1 行に訳す)。JSON は snake_case。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllianceReason {
    /// 不適格: 外交が無効なシナリオ。
    DiplomacyDisabled,
    /// 不適格: 相手が無効 (無所属・同じ陣営・脱落した陣営など)。
    InvalidTarget,
    /// 不適格: 互いに戦争中。
    AtWar,
    /// 不適格: 既に同盟している。
    AlreadyAllied,
    /// 不適格: 停戦中。
    Truce,
    /// 不適格: 拒否・期限切れの後の待ち期間。
    Cooldown,
    /// 不適格: どちらかの同盟が上限に達している。
    MaxAllies,
    /// 不適格: どちらかが相手への包囲網に加わっている。
    HostileCoalition,
    /// 受諾: 共通の敵と戦っている。
    SharedEnemy,
    /// 受諾: 共通の脅威 (隣の大国) がいる。
    CommonThreat,
    /// 受諾: 隣国どうし。
    Neighbor,
    /// 受諾: 特に理由はないが受ける。
    Willing,
    /// 拒否: どちらかが強国。
    StrongPower,
    /// 拒否: 国境の対立。
    BorderRivalry,
    /// 拒否: 既に同盟国がいる。
    HasAllies,
    /// 拒否: 関心がない。
    NotInterested,
    /// プレイヤーが受諾・拒否した。
    PlayerChoice,
    /// プレイヤーへの提案が期限までに答えられなかった。
    Expired,
    /// 受諾したが、条件を満たさなくなっていた。
    Invalidated,
}

impl AllianceReason {
    /// すべての理由 (宣言順)。
    pub const ALL: [AllianceReason; 19] = [
        AllianceReason::DiplomacyDisabled,
        AllianceReason::InvalidTarget,
        AllianceReason::AtWar,
        AllianceReason::AlreadyAllied,
        AllianceReason::Truce,
        AllianceReason::Cooldown,
        AllianceReason::MaxAllies,
        AllianceReason::HostileCoalition,
        AllianceReason::SharedEnemy,
        AllianceReason::CommonThreat,
        AllianceReason::Neighbor,
        AllianceReason::Willing,
        AllianceReason::StrongPower,
        AllianceReason::BorderRivalry,
        AllianceReason::HasAllies,
        AllianceReason::NotInterested,
        AllianceReason::PlayerChoice,
        AllianceReason::Expired,
        AllianceReason::Invalidated,
    ];

    /// コード (snake_case。JSON・文言の表のキー `alliance.reason.<code>`)。
    pub const fn code(self) -> &'static str {
        match self {
            AllianceReason::DiplomacyDisabled => "diplomacy_disabled",
            AllianceReason::InvalidTarget => "invalid_target",
            AllianceReason::AtWar => "at_war",
            AllianceReason::AlreadyAllied => "already_allied",
            AllianceReason::Truce => "truce",
            AllianceReason::Cooldown => "cooldown",
            AllianceReason::MaxAllies => "max_allies",
            AllianceReason::HostileCoalition => "hostile_coalition",
            AllianceReason::SharedEnemy => "shared_enemy",
            AllianceReason::CommonThreat => "common_threat",
            AllianceReason::Neighbor => "neighbor",
            AllianceReason::Willing => "willing",
            AllianceReason::StrongPower => "strong_power",
            AllianceReason::BorderRivalry => "border_rivalry",
            AllianceReason::HasAllies => "has_allies",
            AllianceReason::NotInterested => "not_interested",
            AllianceReason::PlayerChoice => "player_choice",
            AllianceReason::Expired => "expired",
            AllianceReason::Invalidated => "invalidated",
        }
    }

    /// 既定の日本語 1 行 (文言の表が無いときの表示)。
    pub const fn text_ja(self) -> &'static str {
        match self {
            AllianceReason::DiplomacyDisabled => "外交が無効",
            AllianceReason::InvalidTarget => "相手が無効",
            AllianceReason::AtWar => "戦争中",
            AllianceReason::AlreadyAllied => "既に同盟している",
            AllianceReason::Truce => "停戦中",
            AllianceReason::Cooldown => "提案を待つ期間",
            AllianceReason::MaxAllies => "同盟の上限",
            AllianceReason::HostileCoalition => "包囲網で対立している",
            AllianceReason::SharedEnemy => "共通の敵がいる",
            AllianceReason::CommonThreat => "共通の脅威がいる",
            AllianceReason::Neighbor => "隣国どうし",
            AllianceReason::Willing => "前向き",
            AllianceReason::StrongPower => "強国との同盟は警戒される",
            AllianceReason::BorderRivalry => "国境で対立している",
            AllianceReason::HasAllies => "既に同盟国がいる",
            AllianceReason::NotInterested => "関心がない",
            AllianceReason::PlayerChoice => "プレイヤーの判断",
            AllianceReason::Expired => "期限切れ",
            AllianceReason::Invalidated => "条件を満たさなくなった",
        }
    }
}

impl std::fmt::Display for AllianceReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text_ja())
    }
}

/// 包囲網から抜けた理由 ([`WorldEvent::CoalitionLeft`])。JSON は snake_case。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoalitionLeaveReason {
    /// `LeaveCoalition`。
    Voluntary,
    /// 標的と講和した。
    Peace,
    /// 資格を失った (大きくなった・標的と同盟した)。
    Disqualified,
}

impl CoalitionLeaveReason {
    pub const fn code(self) -> &'static str {
        match self {
            CoalitionLeaveReason::Voluntary => "voluntary",
            CoalitionLeaveReason::Peace => "peace",
            CoalitionLeaveReason::Disqualified => "disqualified",
        }
    }
}

/// 同盟の受諾判定の内訳 (正 = 受けたい)。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AllianceFactors {
    pub shared_enemy: Fixed,
    pub common_threat: Fixed,
    pub strong_power: Fixed,
    pub neighbor: Fixed,
    pub existing_allies: Fixed,
    /// 合計。
    pub score: Fixed,
    /// 受諾の閾値 (`score >= threshold` で受諾)。
    pub threshold: Fixed,
}

/// [`alliance_acceptance`] の結果。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllianceVerdict {
    pub accept: bool,
    pub reason: AllianceReason,
    pub factors: AllianceFactors,
}

/// プレイヤーへの保留中の同盟の提案。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct AllianceProposal {
    /// 提案した陣営 (最上位)。
    pub from: RealmId,
    /// 答える陣営 (最上位。AI 担当でない)。
    pub to: RealmId,
    /// この日の日次処理で答えが無ければ拒否とみなす。
    pub expires_day: u64,
}

/// 外交計算用の読み取り専用スナップショット。
/// 陸地支配数・支配率・ユニット有無・陣営間の隣接関係を 1 回だけ集計して共有する。
pub struct DiplomacySnapshot {
    tops: Vec<RealmId>,
    side_land_counts: Vec<u32>,
    side_land_ratios: Vec<Fixed>,
    side_has_units: Vec<bool>,
    /// `AdjacencyGraph` が無向グラフであることを前提に、各最上位陣営に隣接する最上位陣営を持つ。
    side_neighbors: Vec<BTreeSet<RealmId>>,
}

impl DiplomacySnapshot {
    /// 現在の `world` からスナップショットを構築する。
    /// ロード検証を迂回した範囲外 ID 等があっても panic しないよう、すべて `.get` / `.get_mut` 経由で扱う。
    pub fn new(world: &World) -> Self {
        let tops = world.top_realm_table();
        let n_realms = world.realms.len();
        let mut side_of = vec![RealmId(0); world.provinces.len()];
        let mut side_land_counts = vec![0u32; n_realms];
        let mut total_land_usize = 0usize;
        for (idx, prov) in world.provinces.iter().enumerate() {
            if prov.id.0 == 0 || prov.kind != ProvinceKind::Land {
                continue;
            }
            total_land_usize += 1;
            if let Some(c) = prov.controller {
                let s = World::top_of(&tops, c);
                if s.0 != 0 {
                    if let Some(slot) = side_of.get_mut(idx) {
                        *slot = s;
                    }
                    if let Some(slot) = side_land_counts.get_mut(usize::from(s.0)) {
                        *slot += 1;
                    }
                }
            }
        }
        let total_land = u32::try_from(total_land_usize).unwrap_or(u32::MAX);
        // `AdjacencyGraph` が無向グラフであることを前提に、各陸プロヴィンスの隣接先から陣営間の隣接を構築する。
        let mut side_neighbors = vec![BTreeSet::new(); n_realms];
        for (idx, prov) in world.provinces.iter().enumerate().skip(1) {
            let s = side_of.get(idx).copied().unwrap_or(RealmId(0));
            if s.0 == 0 {
                continue;
            }
            for e in world.adjacency.neighbors(prov.id) {
                if e.kind == EdgeKind::Blocked {
                    continue;
                }
                let t = side_of.get(usize::from(e.to.0)).copied().unwrap_or(RealmId(0));
                if t.0 != 0 && t != s {
                    if let Some(set) = side_neighbors.get_mut(usize::from(s.0)) {
                        set.insert(t);
                    }
                }
            }
        }
        let mut side_has_units = vec![false; n_realms];
        for u in world.units() {
            let s = World::top_of(&tops, u.owner);
            if let Some(slot) = side_has_units.get_mut(usize::from(s.0)) {
                *slot = true;
            }
        }
        let side_land_ratios: Vec<Fixed> = side_land_counts
            .iter()
            .map(|&c| Fixed::checked_ratio(i64::from(c), i64::from(total_land)).unwrap_or(Fixed::ZERO))
            .collect();
        Self {
            tops,
            side_land_counts,
            side_land_ratios,
            side_has_units,
            side_neighbors,
        }
    }

    /// 陣営 (`realm` を最上位へ射影) が脱落しているか (`World::is_realm_eliminated` と同値)。
    pub fn is_realm_eliminated(&self, realm: RealmId) -> bool {
        let side = World::top_of(&self.tops, realm);
        let i = usize::from(side.0);
        if i == 0 {
            return false;
        }
        match (self.side_land_counts.get(i), self.side_has_units.get(i)) {
            (Some(&land), Some(&has_u)) => land == 0 && !has_u,
            _ => false,
        }
    }

    /// 陣営 (`side` を最上位へ射影) の陸地の支配率 (`World::side_land_ratio` と同値)。
    pub fn side_land_ratio(&self, side: RealmId) -> Fixed {
        let top = World::top_of(&self.tops, side);
        self.side_land_ratios
            .get(usize::from(top.0))
            .copied()
            .unwrap_or(Fixed::ZERO)
    }

    /// 両引数を最上位陣営へ射影して隣接判定する (`Blocked` を除く陸路・海峡・運河)。
    pub fn are_neighbors(&self, a: RealmId, b: RealmId) -> bool {
        let (ta, tb) = (World::top_of(&self.tops, a), World::top_of(&self.tops, b));
        self.side_neighbors
            .get(usize::from(ta.0))
            .is_some_and(|n| n.contains(&tb))
    }

    /// `side` (最上位陣営) に隣接する最上位陣営のイテレータ。
    /// `AdjacencyGraph` が無向グラフであることを前提とする。
    pub(crate) fn neighbors_of(&self, side: RealmId) -> impl Iterator<Item = RealmId> + '_ {
        self.side_neighbors
            .get(usize::from(side.0))
            .into_iter()
            .flat_map(|s| s.iter().copied())
    }
}

fn default_threshold(world: &World, target: RealmId) -> Fixed {
    let t = world.top_realm(target);
    if t.0 != 0 && world.realm(t).is_some() {
        world.ai_profile(t).alliance.threshold
    } else {
        crate::ai_profile::AiAlliance::default().threshold
    }
}

/// 同盟の受諾スコアの内訳を `snap` を使って計算する (`p`, `t` は `top_realm` 射影済み前提)。
/// 適格性ガードを通さないため、AI の同盟破棄判定でもそのまま使う。
pub(crate) fn alliance_factors_with(
    world: &World,
    snap: &DiplomacySnapshot,
    p: RealmId,
    t: RealmId,
    w: &crate::ai_profile::AiAlliance,
) -> AllianceFactors {
    let mut f = AllianceFactors {
        threshold: w.threshold,
        ..AllianceFactors::default()
    };
    // 共通の戦争相手。
    let shared = world.wars.iter().any(|&(a, b)| {
        let e = if a == p {
            b
        } else if b == p {
            a
        } else {
            return false;
        };
        e != t && world.at_war(t, e)
    });
    if shared {
        f.shared_enemy = w.shared_enemy;
    }
    // 共通の脅威: p / t 以外の、どちらとも同盟していない未脱落の最上位陣営で、支配率が threat_ratio 以上かつ
    // p か t に隣接するもの。無向グラフの対称性により `snap.neighbors_of(p).chain(snap.neighbors_of(t))` と
    // `adjacent(x, p) || adjacent(x, t)` は同値。
    let threat = snap
        .neighbors_of(p)
        .chain(snap.neighbors_of(t))
        .filter(|&x| x != p && x != t && World::top_of(&snap.tops, x) == x)
        .filter(|&x| !world.is_allied(x, p) && !world.is_allied(x, t))
        .filter(|&x| snap.side_land_ratio(x) >= w.threat_ratio)
        .any(|x| !snap.is_realm_eliminated(x));
    if threat {
        f.common_threat = w.common_threat;
    }
    if snap.side_land_ratio(t) >= w.strong_ratio || snap.side_land_ratio(p) >= w.strong_ratio {
        f.strong_power = -w.strong_power;
    }
    if snap.are_neighbors(p, t) {
        f.neighbor = w.neighbor;
    }
    f.existing_allies = -w.per_ally.mul_int(world.ally_count(t) as i64);
    f.score = f.shared_enemy + f.common_threat + f.strong_power + f.neighbor + f.existing_allies;
    f
}

/// 同盟の受諾スコアの内訳を計算する (`p`, `t` は `top_realm` 射影済み前提)。
#[cfg(test)]
pub(crate) fn alliance_factors(
    world: &World,
    p: RealmId,
    t: RealmId,
    w: &crate::ai_profile::AiAlliance,
) -> AllianceFactors {
    alliance_factors_with(world, &DiplomacySnapshot::new(world), p, t, w)
}

/// `target` の陣営が `proposer` の陣営からの同盟の提案を受けるか (`snap` 再利用版)。
/// 純粋関数 (`Fixed` と整数だけ。状態は変えない)。重みは `target` の陣営の AI プロファイルの `alliance`。
pub fn alliance_acceptance_with(
    world: &World,
    snap: &DiplomacySnapshot,
    proposer: RealmId,
    target: RealmId,
) -> AllianceVerdict {
    let reject = |reason| AllianceVerdict {
        accept: false,
        reason,
        factors: AllianceFactors {
            threshold: default_threshold(world, target),
            ..AllianceFactors::default()
        },
    };
    let Some(rules) = world.diplomacy_rules() else {
        return reject(AllianceReason::DiplomacyDisabled);
    };
    let (p, t) = (world.top_realm(proposer), world.top_realm(target));
    if p.0 == 0
        || t.0 == 0
        || p == t
        || world.realm(p).is_none()
        || world.realm(t).is_none()
        || snap.is_realm_eliminated(p)
        || snap.is_realm_eliminated(t)
    {
        return reject(AllianceReason::InvalidTarget);
    }
    if world.at_war(p, t) {
        return reject(AllianceReason::AtWar);
    }
    if world.is_allied(p, t) {
        return reject(AllianceReason::AlreadyAllied);
    }
    if world.truce_until(p, t).is_some() {
        return reject(AllianceReason::Truce);
    }
    if world.alliance_cooldown_until(p, t).is_some() {
        return reject(AllianceReason::Cooldown);
    }
    let max = usize::from(rules.max_allies);
    if world.ally_count(p) >= max || world.ally_count(t) >= max {
        return reject(AllianceReason::MaxAllies);
    }
    if world.in_coalition(p, t) || world.in_coalition(t, p) {
        return reject(AllianceReason::HostileCoalition);
    }

    let w = world.ai_profile(t).alliance;
    let f = alliance_factors_with(world, snap, p, t, &w);
    let accept = f.score >= f.threshold;
    let reason = if accept {
        let candidates = [
            (f.shared_enemy, AllianceReason::SharedEnemy),
            (f.common_threat, AllianceReason::CommonThreat),
            (f.neighbor, AllianceReason::Neighbor),
        ];
        let mut best: Option<(Fixed, AllianceReason)> = None;
        for (v, r) in candidates {
            if v > Fixed::ZERO && best.is_none_or(|(b, _)| v > b) {
                best = Some((v, r));
            }
        }
        best.map_or(AllianceReason::Willing, |(_, r)| r)
    } else {
        let candidates = [
            (f.strong_power, AllianceReason::StrongPower),
            (f.neighbor, AllianceReason::BorderRivalry),
            (f.existing_allies, AllianceReason::HasAllies),
        ];
        let mut best: Option<(Fixed, AllianceReason)> = None;
        for (v, r) in candidates {
            if v < Fixed::ZERO && best.is_none_or(|(b, _)| v < b) {
                best = Some((v, r));
            }
        }
        best.map_or(AllianceReason::NotInterested, |(_, r)| r)
    };
    AllianceVerdict {
        accept,
        reason,
        factors: f,
    }
}

/// `target` の陣営が `proposer` の陣営からの同盟の提案を受けるか (モジュール説明・指示書の表)。
/// 純粋関数 (`Fixed` と整数だけ。状態は変えない)。重みは `target` の陣営の AI プロファイルの `alliance`。
pub fn alliance_acceptance(world: &World, proposer: RealmId, target: RealmId) -> AllianceVerdict {
    if world.diplomacy_rules().is_none() {
        return AllianceVerdict {
            accept: false,
            reason: AllianceReason::DiplomacyDisabled,
            factors: AllianceFactors {
                threshold: default_threshold(world, target),
                ..AllianceFactors::default()
            },
        };
    }
    alliance_acceptance_with(world, &DiplomacySnapshot::new(world), proposer, target)
}

/// [`World::preview_war_callers`] における自動参戦の種別 (M6 Step 2)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WarCallKind {
    /// 防衛側の同盟国として参戦。
    AllianceDefense,
    /// 攻撃側への包囲網の加盟国として防衛側で参戦。
    CoalitionDefense,
    /// 防衛側への包囲網の加盟国として攻撃側で参戦。
    CoalitionOffense,
}

/// 宣戦時に自動参戦する陣営の予告 1 件 ([`World::preview_war_callers`])。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WarCallerPreview {
    /// 参戦する陣営 (最上位)。
    pub realm: RealmId,
    /// 防衛側に回るなら `true`、攻撃側に回るなら `false`。
    pub joins_defender: bool,
    /// 参戦の理由。
    pub kind: WarCallKind,
}

/// `DeclareWar` の自動参戦 1 件 (宣戦前の状態から集める)。
struct CallToArms {
    /// 新しい戦争の組 (`war_key`)。
    key: (RealmId, RealmId),
    /// 参戦する陣営 (三角同盟の `AllianceBroken { by }`)。
    joiner: RealmId,
    /// `AllianceCallToArms` / `CoalitionWarTriggered`。
    cause: WorldEvent,
    /// 停戦を破って参戦する (防衛の参戦だけ)。
    breaks_truce: bool,
}

fn norm(a: RealmId, b: RealmId) -> (RealmId, RealmId) {
    if a <= b { (a, b) } else { (b, a) }
}

impl World {
    // ---- 読み取り ----

    /// `rules.diplomacy` (無ければ外交の仕組みを使わない)。
    pub fn diplomacy_rules(&self) -> Option<&DiplomacyRules> {
        self.scenario.rules.diplomacy.as_ref()
    }

    /// すべての同盟 (`(小さい ID, 大きい ID)` 昇順)。
    pub fn alliances(&self) -> &BTreeSet<(RealmId, RealmId)> {
        &self.alliances
    }

    /// `a` と `b` の陣営 (最上位) が同盟しているか。
    pub fn is_allied(&self, a: RealmId, b: RealmId) -> bool {
        if self.alliances.is_empty() {
            return false;
        }
        let key = self.war_key(a, b);
        key.0 != key.1 && self.alliances.contains(&key)
    }

    /// `realm` の陣営 (最上位) の同盟国 (ID 昇順)。最上位でない Realm・無所属は空。
    pub fn allies_of(&self, realm: RealmId) -> Vec<RealmId> {
        if self.alliances.is_empty() || realm.0 == 0 || self.top_realm(realm) != realm {
            return Vec::new();
        }
        let mut out: Vec<RealmId> = self
            .alliances
            .iter()
            .filter_map(|&(a, b)| {
                if a == realm {
                    Some(b)
                } else if b == realm {
                    Some(a)
                } else {
                    None
                }
            })
            .collect();
        out.sort_unstable();
        out
    }

    /// `realm` の陣営 (最上位) の同盟の数 (最上位に射影する。無所属は 0)。
    pub fn ally_count(&self, realm: RealmId) -> usize {
        if self.alliances.is_empty() {
            return 0;
        }
        let top = self.top_realm(realm);
        if top.0 == 0 {
            return 0;
        }
        self.alliances.iter().filter(|&&(a, b)| a == top || b == top).count()
    }

    /// 保留中の同盟の提案 (`(from, to)` 昇順)。
    pub fn alliance_proposals(&self) -> Vec<AllianceProposal> {
        self.alliance_proposals.values().copied().collect()
    }

    /// `realm` の陣営が答えるべき同盟の提案 (`from` 昇順)。
    pub fn alliance_proposals_to(&self, realm: RealmId) -> Vec<AllianceProposal> {
        let top = self.top_realm(realm);
        self.alliance_proposals.values().filter(|p| p.to == top).copied().collect()
    }

    /// `a` と `b` の陣営の間の保留中の同盟の提案 (どちら向きでも)。
    pub fn alliance_proposal_between(&self, a: RealmId, b: RealmId) -> Option<AllianceProposal> {
        if self.alliance_proposals.is_empty() {
            return None;
        }
        let (ta, tb) = (self.top_realm(a), self.top_realm(b));
        [(ta, tb), (tb, ta)]
            .into_iter()
            .find_map(|k| self.alliance_proposals.get(&k).copied())
    }

    /// すべての同盟の提案の待ち期間 (`(小さい ID, 大きい ID)` → この日から提案できる)。
    pub fn alliance_cooldowns(&self) -> &BTreeMap<(RealmId, RealmId), u64> {
        &self.alliance_cooldowns
    }

    /// `a` と `b` の陣営が同盟を提案できるようになる日 (待ち期間でなければ `None`)。
    pub fn alliance_cooldown_until(&self, a: RealmId, b: RealmId) -> Option<u64> {
        if self.alliance_cooldowns.is_empty() {
            return None;
        }
        let today = self.clock.day_index();
        self.alliance_cooldowns
            .get(&self.war_key(a, b))
            .copied()
            .filter(|&d| d > today)
    }

    /// すべての包囲網 (標的 → 加盟国。標的の ID 昇順)。
    pub fn coalitions(&self) -> &BTreeMap<RealmId, BTreeSet<RealmId>> {
        &self.coalitions
    }

    /// `realm` の陣営 (最上位) が加わっている包囲網の標的。
    pub fn coalition_of(&self, realm: RealmId) -> Option<RealmId> {
        if self.coalitions.is_empty() {
            return None;
        }
        let top = self.top_realm(realm);
        if top.0 == 0 {
            return None;
        }
        self.coalitions
            .iter()
            .find(|(_, members)| members.contains(&top))
            .map(|(&t, _)| t)
    }

    /// `realm` の陣営が `target` の陣営への包囲網に加わっているか (最上位に射影。無所属は `false`)。
    pub fn in_coalition(&self, realm: RealmId, target: RealmId) -> bool {
        if self.coalitions.is_empty() || realm.0 == 0 || target.0 == 0 {
            return false;
        }
        let (r, t) = (self.top_realm(realm), self.top_realm(target));
        self.coalitions.get(&t).is_some_and(|m| m.contains(&r))
    }

    /// `a` と `b` の陣営が、同じ包囲網の加盟国として、ともにその標的と戦争中か (互いに戦争中でないこと)。
    pub fn shares_coalition_war(&self, a: RealmId, b: RealmId) -> bool {
        if self.coalitions.is_empty() {
            return false;
        }
        let (ta, tb) = (self.top_realm(a), self.top_realm(b));
        if ta == tb || self.at_war(ta, tb) {
            return false;
        }
        self.coalitions.iter().any(|(&t, members)| {
            members.contains(&ta) && members.contains(&tb) && self.at_war(ta, t) && self.at_war(tb, t)
        })
    }

    /// 友軍か: 互いに戦争中でなく、同じ陣営・同盟国・同じ標的と戦っている包囲網の仲間のどれか
    /// (無所属は友軍にならない)。通行・退却・補充・解放の判定に使う。
    pub fn is_friendly(&self, a: RealmId, b: RealmId) -> bool {
        a.0 != 0
            && b.0 != 0
            && !self.at_war(a, b)
            && (self.same_top_realm(a, b) || self.is_allied(a, b) || self.shares_coalition_war(a, b))
    }

    /// `attacker` が `defender` に宣戦したときに自動参戦する陣営を、宣戦前の状態から予測する。
    /// 内部で `DeclareWar` と同じ [`Self::collect_calls_to_arms_with`] を呼び、条件を完全に一致させる。
    pub fn preview_war_callers(&self, attacker: RealmId, defender: RealmId) -> Vec<WarCallerPreview> {
        self.preview_war_callers_inner(None, attacker, defender)
    }

    /// [`Self::preview_war_callers`] のスナップショット再利用版。
    pub fn preview_war_callers_with(
        &self,
        snap: &DiplomacySnapshot,
        attacker: RealmId,
        defender: RealmId,
    ) -> Vec<WarCallerPreview> {
        self.preview_war_callers_inner(Some(snap), attacker, defender)
    }

    fn preview_war_callers_inner(
        &self,
        snap: Option<&DiplomacySnapshot>,
        attacker: RealmId,
        defender: RealmId,
    ) -> Vec<WarCallerPreview> {
        if self.diplomacy_rules().is_none() || attacker.0 == 0 || defender.0 == 0 {
            return Vec::new();
        }
        let (ta, tb) = (self.top_realm(attacker), self.top_realm(defender));
        if ta.0 == 0 || tb.0 == 0 || ta == tb {
            return Vec::new();
        }
        self.collect_calls_to_arms_with(snap, ta, tb)
            .into_iter()
            .map(|call| {
                let (joins_defender, kind) = match call.cause {
                    WorldEvent::AllianceCallToArms { .. } => (true, WarCallKind::AllianceDefense),
                    WorldEvent::CoalitionWarTriggered {
                        defensive: true, ..
                    } => (true, WarCallKind::CoalitionDefense),
                    WorldEvent::CoalitionWarTriggered {
                        defensive: false, ..
                    } => (false, WarCallKind::CoalitionOffense),
                    _ => unreachable!("collect_calls_to_arms_with only emits call-to-arms events"),
                };
                WarCallerPreview {
                    realm: call.joiner,
                    joins_defender,
                    kind,
                }
            })
            .collect()
    }

    // ---- 検査 (crate 内) ----

    fn require_diplomacy(&self) -> Result<&DiplomacyRules, CommandError> {
        self.diplomacy_rules().ok_or(CommandError::DiplomacyDisabled)
    }

    /// 外交コマンドの共通の検査: 外交が有効・実在の Realm・別の陣営・どちらも脱落していない。
    /// 最上位陣営の組 `(ta, tb)` を返す。
    fn check_diplomacy_pair(&self, a: RealmId, b: RealmId) -> Result<(RealmId, RealmId), CommandError> {
        self.require_diplomacy()?;
        self.check_realm(a)?;
        self.check_realm(b)?;
        let (ta, tb) = (self.top_realm(a), self.top_realm(b));
        if ta == tb {
            return Err(CommandError::SameSide { a, b });
        }
        for r in [ta, tb] {
            if self.is_realm_eliminated(r) {
                return Err(CommandError::RealmEliminated(r));
            }
        }
        Ok((ta, tb))
    }

    /// 同盟の締結の条件 (提案・受諾の確かめ直し)。`check_pending` = 保留中の提案も拒否の理由にする。
    fn check_alliance_terms(
        &self,
        from: RealmId,
        to: RealmId,
        check_pending: bool,
    ) -> Result<(RealmId, RealmId), CommandError> {
        let (tf, tt) = self.check_diplomacy_pair(from, to)?;
        let max = self.require_diplomacy()?.max_allies;
        let key = norm(tf, tt);
        if self.at_war(tf, tt) {
            return Err(CommandError::AlreadyAtWar { a: key.0, b: key.1 });
        }
        if self.is_allied(tf, tt) {
            return Err(CommandError::AlreadyAllied { a: key.0, b: key.1 });
        }
        self.check_truce(tf, tt)?;
        if let Some(until_day) = self.alliance_cooldown_until(tf, tt) {
            return Err(CommandError::AllianceCooldown { a: key.0, b: key.1, until_day });
        }
        for r in [tf, tt] {
            if self.ally_count(r) >= usize::from(max) {
                return Err(CommandError::AllianceLimitReached { realm: r, max });
            }
        }
        for (r, t) in [(tf, tt), (tt, tf)] {
            if self.in_coalition(r, t) {
                return Err(CommandError::AlreadyInCoalition { realm: r, target: t });
            }
        }
        if check_pending {
            if let Some(p) = self.alliance_proposal_between(tf, tt) {
                return Err(CommandError::AllianceProposalPending { a: p.from, b: p.to });
            }
        }
        Ok((tf, tt))
    }

    // ---- 変更 (crate 内) ----

    /// 組の保留中の同盟の提案を (どちら向きでも) 黙って消す。
    fn drop_alliance_proposals(&mut self, a: RealmId, b: RealmId) {
        if self.alliance_proposals.is_empty() {
            return;
        }
        self.alliance_proposals.remove(&(a, b));
        self.alliance_proposals.remove(&(b, a));
    }

    /// 拒否・期限切れの待ち期間を作る (`reject_cooldown_days` が 0 なら作らない。既にあれば遠い方)。
    fn start_alliance_cooldown(&mut self, a: RealmId, b: RealmId) {
        let Some(days) = self.diplomacy_rules().map(|d| d.reject_cooldown_days) else {
            return;
        };
        if days == 0 {
            return;
        }
        let until = self.clock.day_index() + u64::from(days);
        let slot = self.alliance_cooldowns.entry(norm(a, b)).or_insert(0);
        *slot = (*slot).max(until);
    }

    /// 同盟を結ぶ (提案・待ち期間を消し、`AllianceFormed` を積む)。
    fn form_alliance(&mut self, ta: RealmId, tb: RealmId, events: &mut Vec<WorldEvent>) {
        let key = norm(ta, tb);
        self.drop_alliance_proposals(ta, tb);
        self.alliance_cooldowns.remove(&key);
        self.alliances.insert(key);
        events.push(WorldEvent::AllianceFormed { a: key.0, b: key.1 });
    }

    /// 包囲網から `realm` を外す (空になった包囲網は消す)。戻り値は `(外したか, 解散したか)`。
    fn remove_coalition_member(&mut self, target: RealmId, realm: RealmId) -> (bool, bool) {
        let Some(members) = self.coalitions.get_mut(&target) else {
            return (false, false);
        };
        let removed = members.remove(&realm);
        let dissolved = removed && members.is_empty();
        if dissolved {
            self.coalitions.remove(&target);
        }
        (removed, dissolved)
    }

    /// `FormAlliance` (開発者用): 上限・停戦・待ち期間・受諾判定を飛ばして結ぶ。
    pub(crate) fn cmd_form_alliance(
        &mut self,
        a: RealmId,
        b: RealmId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let (ta, tb) = self.check_diplomacy_pair(a, b)?;
        let key = norm(ta, tb);
        if self.at_war(ta, tb) {
            return Err(CommandError::AlreadyAtWar { a: key.0, b: key.1 });
        }
        if self.is_allied(ta, tb) {
            return Err(CommandError::AlreadyAllied { a: key.0, b: key.1 });
        }
        // 互いの包囲網を黙って外す (同盟国は包囲網の加盟国になれない)。
        let (left_a, _) = self.remove_coalition_member(tb, ta);
        let (left_b, _) = self.remove_coalition_member(ta, tb);
        let mut events = Vec::new();
        self.form_alliance(ta, tb, &mut events);
        if left_a || left_b {
            // 包囲網の仲間でなくなった部隊が取り残されることがある。
            self.expel_stranded_units(&mut events);
        }
        Ok((
            format!("{} と {} が同盟を結びました", self.realm_label(key.0), self.realm_label(key.1)),
            events,
        ))
    }

    /// `ProposeAlliance` (モジュール説明の「同盟」)。
    pub(crate) fn cmd_propose_alliance(
        &mut self,
        from: RealmId,
        to: RealmId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let (tf, tt) = self.check_alliance_terms(from, to, true)?;
        if self.is_ai(tt) {
            let verdict = alliance_acceptance(self, tf, tt);
            let mut events = vec![WorldEvent::AllianceAnswered {
                from: tf,
                to: tt,
                accepted: verdict.accept,
                reason: verdict.reason,
            }];
            if verdict.accept {
                self.form_alliance(tf, tt, &mut events);
                return Ok((
                    format!(
                        "{} が同盟を受諾しました ({})",
                        self.realm_label(tt),
                        verdict.reason.text_ja()
                    ),
                    events,
                ));
            }
            self.start_alliance_cooldown(tf, tt);
            return Ok((
                format!(
                    "{} は同盟を拒否しました ({})",
                    self.realm_label(tt),
                    verdict.reason.text_ja()
                ),
                events,
            ));
        }
        let days = self.require_diplomacy()?.alliance_proposal_days;
        let expires_day = self.clock.day_index() + u64::from(days);
        self.alliance_proposals.insert(
            (tf, tt),
            AllianceProposal {
                from: tf,
                to: tt,
                expires_day,
            },
        );
        Ok((
            format!(
                "{} が {} に同盟を提案しました (日 {expires_day} まで)",
                self.realm_label(tf),
                self.realm_label(tt)
            ),
            vec![WorldEvent::AllianceProposed {
                from: tf,
                to: tt,
                expires_day,
            }],
        ))
    }

    /// `RespondAlliance`: `to` が `from` の提案に答える。受諾のとき条件を満たさなくなっていれば、エラーにせず
    /// 提案を取り下げる (`Invalidated`。待ち期間は作らない)。
    pub(crate) fn cmd_respond_alliance(
        &mut self,
        from: RealmId,
        to: RealmId,
        accept: bool,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.require_diplomacy()?;
        self.check_realm(from)?;
        self.check_realm(to)?;
        let (tf, tt) = (self.top_realm(from), self.top_realm(to));
        if !self.alliance_proposals.contains_key(&(tf, tt)) {
            return Err(CommandError::NoAllianceProposal { from: tf, to: tt });
        }
        let answered = |accepted, reason| WorldEvent::AllianceAnswered {
            from: tf,
            to: tt,
            accepted,
            reason,
        };
        if !accept {
            self.alliance_proposals.remove(&(tf, tt));
            self.start_alliance_cooldown(tf, tt);
            return Ok((
                format!(
                    "{} は {} の同盟の提案を拒否しました",
                    self.realm_label(tt),
                    self.realm_label(tf)
                ),
                vec![answered(false, AllianceReason::PlayerChoice)],
            ));
        }
        if let Err(e) = self.check_alliance_terms(tf, tt, false) {
            self.alliance_proposals.remove(&(tf, tt));
            return Ok((
                format!("同盟の提案は条件を満たさなくなったため取り下げられました ({e})"),
                vec![answered(false, AllianceReason::Invalidated)],
            ));
        }
        let mut events = vec![answered(true, AllianceReason::PlayerChoice)];
        self.form_alliance(tf, tt, &mut events);
        Ok((
            format!("{} と {} が同盟を結びました", self.realm_label(tf), self.realm_label(tt)),
            events,
        ))
    }

    /// `BreakAlliance`: 同盟を外し、`break_truce_days` の停戦を作って取り残された部隊を追放する。
    pub(crate) fn cmd_break_alliance(
        &mut self,
        a: RealmId,
        b: RealmId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let days = self.require_diplomacy()?.break_truce_days;
        self.check_realm(a)?;
        self.check_realm(b)?;
        let key = self.war_key(a, b);
        if !self.is_allied(a, b) {
            return Err(CommandError::NotAllied { a: key.0, b: key.1 });
        }
        self.alliances.remove(&key);
        let until = self.clock.day_index() + u64::from(days);
        let slot = self.truces.entry(key).or_insert(0);
        *slot = (*slot).max(until);
        let by = self.top_realm(a);
        let mut events = vec![WorldEvent::AllianceBroken {
            a: key.0,
            b: key.1,
            by,
        }];
        let (expelled, disbanded) = self.expel_stranded_units(&mut events);
        Ok((
            format!(
                "{} が {} との同盟を破棄しました (停戦は日 {until} まで / 追放 {expelled} / 解散 {disbanded})",
                self.realm_label(by),
                self.realm_label(if by == key.0 { key.1 } else { key.0 })
            ),
            events,
        ))
    }

    /// `JoinCoalition` (モジュール説明の「包囲網」)。
    pub(crate) fn cmd_join_coalition(
        &mut self,
        realm: RealmId,
        target: RealmId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let (tr, tt) = self.check_diplomacy_pair(realm, target)?;
        let threshold = self.require_diplomacy()?.coalition_threshold;
        let ineligible = |reason: String| CommandError::CoalitionIneligible {
            realm: tr,
            target: tt,
            reason,
        };
        let (rr, rt) = (self.side_land_ratio(tr), self.side_land_ratio(tt));
        if rt < threshold {
            return Err(ineligible(format!(
                "標的の支配率 {rt} が {threshold} 未満 / target is below the threshold"
            )));
        }
        if rr >= threshold {
            return Err(ineligible(format!(
                "自国の支配率 {rr} が {threshold} 以上 / realm is at or above the threshold"
            )));
        }
        if rr >= rt {
            return Err(ineligible(format!(
                "自国の支配率 {rr} が標的の {rt} 以上 / realm is not smaller than the target"
            )));
        }
        let key = norm(tr, tt);
        if self.at_war(tr, tt) {
            return Err(CommandError::AlreadyAtWar { a: key.0, b: key.1 });
        }
        if self.is_allied(tr, tt) {
            return Err(CommandError::Allied { a: key.0, b: key.1 });
        }
        self.check_truce(tr, tt)?;
        if let Some(current) = self.coalition_of(tr) {
            return Err(CommandError::AlreadyInCoalition {
                realm: tr,
                target: current,
            });
        }
        self.coalitions.entry(tt).or_default().insert(tr);
        Ok((
            format!(
                "{} が {} への包囲網に加わりました",
                self.realm_label(tr),
                self.realm_label(tt)
            ),
            vec![WorldEvent::CoalitionJoined { realm: tr, target: tt }],
        ))
    }

    /// `LeaveCoalition`: 包囲網から抜け、取り残された部隊を追放する。
    pub(crate) fn cmd_leave_coalition(
        &mut self,
        realm: RealmId,
        target: RealmId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.require_diplomacy()?;
        self.check_realm(realm)?;
        self.check_realm(target)?;
        let (tr, tt) = (self.top_realm(realm), self.top_realm(target));
        if !self.in_coalition(tr, tt) {
            return Err(CommandError::NotInCoalition { realm: tr, target: tt });
        }
        let (_, dissolved) = self.remove_coalition_member(tt, tr);
        let mut events = vec![WorldEvent::CoalitionLeft {
            realm: tr,
            target: tt,
            reason: CoalitionLeaveReason::Voluntary,
        }];
        if dissolved {
            events.push(WorldEvent::CoalitionDissolved { target: tt });
        }
        self.expel_stranded_units(&mut events);
        Ok((
            format!(
                "{} が {} への包囲網から抜けました",
                self.realm_label(tr),
                self.realm_label(tt)
            ),
            events,
        ))
    }

    /// `DeclareWar` の自動参戦を、宣戦前の状態から集める (モジュール説明の「自動参戦」。1 段だけ)。
    fn collect_calls_to_arms_with(
        &self,
        snap: Option<&DiplomacySnapshot>,
        ta: RealmId,
        tb: RealmId,
    ) -> Vec<CallToArms> {
        let mut out = Vec::new();
        if self.alliances.is_empty() && self.coalitions.is_empty() {
            return out;
        }
        let eliminated = |c: RealmId| {
            snap.map_or_else(|| self.is_realm_eliminated(c), |s| s.is_realm_eliminated(c))
        };
        let mut seen: BTreeSet<(RealmId, RealmId)> = BTreeSet::new();
        seen.insert(norm(ta, tb));
        // 1. 防衛同盟。
        for c in self.allies_of(tb) {
            if c == ta || eliminated(c) || self.at_war(ta, c) {
                continue;
            }
            let key = norm(ta, c);
            if seen.insert(key) {
                out.push(CallToArms {
                    key,
                    joiner: c,
                    cause: WorldEvent::AllianceCallToArms {
                        ally: c,
                        defender: tb,
                        attacker: ta,
                    },
                    breaks_truce: true,
                });
            }
        }
        // 2. 防衛包囲網 (`tb` が `ta` への包囲網の加盟国)。
        if let Some(members) = self.coalitions.get(&ta).filter(|m| m.contains(&tb)) {
            for &c in members {
                if c == tb || c == ta || eliminated(c) || self.at_war(ta, c) {
                    continue;
                }
                let key = norm(ta, c);
                if seen.insert(key) {
                    out.push(CallToArms {
                        key,
                        joiner: c,
                        cause: WorldEvent::CoalitionWarTriggered {
                            member: c,
                            target: ta,
                            initiator: ta,
                            defensive: true,
                        },
                        breaks_truce: true,
                    });
                }
            }
        }
        // 3. 攻勢包囲網 (`ta` が `tb` への包囲網の加盟国)。
        if let Some(members) = self.coalitions.get(&tb).filter(|m| m.contains(&ta)) {
            for &c in members {
                if c == ta
                    || c == tb
                    || eliminated(c)
                    || self.at_war(c, tb)
                    || self.at_war(c, ta)
                    || self.is_allied(c, tb)
                    || self.truce_until(c, tb).is_some()
                {
                    continue;
                }
                let key = norm(c, tb);
                if seen.insert(key) {
                    out.push(CallToArms {
                        key,
                        joiner: c,
                        cause: WorldEvent::CoalitionWarTriggered {
                            member: c,
                            target: tb,
                            initiator: ta,
                            defensive: false,
                        },
                        breaks_truce: false,
                    });
                }
            }
        }
        out
    }

    /// 宣戦 (検査済み) を適用する: 主戦争 → 自動参戦 (モジュール説明の「自動参戦」)。戻り値は自動参戦の数。
    pub(crate) fn apply_war_declaration(
        &mut self,
        ta: RealmId,
        tb: RealmId,
        events: &mut Vec<WorldEvent>,
    ) -> usize {
        let calls = self.collect_calls_to_arms_with(None, ta, tb);
        let primary = norm(ta, tb);
        self.drop_alliance_proposals(ta, tb);
        self.wars.insert(primary);
        self.record_war_start(primary);
        events.push(WorldEvent::WarDeclared {
            a: primary.0,
            b: primary.1,
        });
        let joined = calls.len();
        for call in calls {
            let key = call.key;
            // 三角同盟: 参戦する組が同盟していたら停戦なしで外す。
            if self.alliances.remove(&key) {
                events.push(WorldEvent::AllianceBroken {
                    a: key.0,
                    b: key.1,
                    by: call.joiner,
                });
            }
            if call.breaks_truce {
                self.truces.remove(&key);
            }
            self.drop_alliance_proposals(key.0, key.1);
            self.wars.insert(key);
            self.record_war_start(key);
            events.push(call.cause);
            events.push(WorldEvent::WarDeclared { a: key.0, b: key.1 });
        }
        joined
    }

    /// `MakePeace` の後 (`end_war` の直後): 講和した 2 陣営の一方が他方への包囲網の加盟国なら抜ける
    /// (`CoalitionLeft { Peace }`)。自動終了 (併合・宗主の変更・降伏) では呼ばない。
    pub(crate) fn leave_coalitions_after_peace(
        &mut self,
        key: (RealmId, RealmId),
        events: &mut Vec<WorldEvent>,
    ) {
        if self.coalitions.is_empty() {
            return;
        }
        let (a, b) = key;
        for (realm, target) in [(a, b), (b, a)] {
            let (removed, dissolved) = self.remove_coalition_member(target, realm);
            if removed {
                events.push(WorldEvent::CoalitionLeft {
                    realm,
                    target,
                    reason: CoalitionLeaveReason::Peace,
                });
                if dissolved {
                    events.push(WorldEvent::CoalitionDissolved { target });
                }
            }
        }
    }

    /// 無音の掃除: 最上位でない・脱落した陣営の同盟・提案・包囲網 (加盟国・標的) と、最上位でない陣営の
    /// 待ち期間、空になった包囲網を消す (イベントなし。同盟は引き継がない)。何か消したら `true`。
    /// `SetParent` / `Annex` / 降伏の後と、日次処理の脱落の判定の後に呼ぶ。
    pub(crate) fn prune_diplomacy_state(&mut self) -> bool {
        if self.alliances.is_empty()
            && self.alliance_proposals.is_empty()
            && self.alliance_cooldowns.is_empty()
            && self.coalitions.is_empty()
        {
            return false;
        }
        let is_top = |w: &World, r: RealmId| r.0 != 0 && w.realm(r).is_some() && w.top_realm(r) == r;
        let live = |w: &World, r: RealmId| is_top(w, r) && !w.is_realm_eliminated(r);
        let mut changed = false;

        let stale: Vec<(RealmId, RealmId)> = self
            .alliances
            .iter()
            .copied()
            .filter(|&(a, b)| !live(self, a) || !live(self, b))
            .collect();
        for key in stale {
            self.alliances.remove(&key);
            changed = true;
        }
        let stale: Vec<(RealmId, RealmId)> = self
            .alliance_proposals
            .keys()
            .copied()
            .filter(|&(a, b)| !live(self, a) || !live(self, b))
            .collect();
        for key in stale {
            self.alliance_proposals.remove(&key);
            changed = true;
        }
        let stale: Vec<(RealmId, RealmId)> = self
            .alliance_cooldowns
            .keys()
            .copied()
            .filter(|&(a, b)| !is_top(self, a) || !is_top(self, b))
            .collect();
        for key in stale {
            self.alliance_cooldowns.remove(&key);
            changed = true;
        }
        let targets: Vec<RealmId> = self.coalitions.keys().copied().collect();
        for t in targets {
            if !live(self, t) {
                self.coalitions.remove(&t);
                changed = true;
                continue;
            }
            let members: Vec<RealmId> = self.coalitions[&t].iter().copied().collect();
            for m in members {
                if !live(self, m) || m == t {
                    self.remove_coalition_member(t, m);
                    changed = true;
                }
            }
        }
        changed
    }

    /// `to` (またはその配下) 宛ての保留中の同盟の提案を期限切れとして外す (AI 担当への切り替え時。待ち期間は作らない)。
    pub(crate) fn withdraw_alliance_proposals_to(&mut self, to: RealmId, events: &mut Vec<WorldEvent>) {
        if self.alliance_proposals.is_empty() {
            return;
        }
        let target = self.top_realm(to);
        let keys: Vec<(RealmId, RealmId)> = self
            .alliance_proposals
            .keys()
            .copied()
            .filter(|&(_, t)| t == target || t == to)
            .collect();
        for (from, t) in keys {
            self.alliance_proposals.remove(&(from, t));
            events.push(WorldEvent::AllianceAnswered {
                from,
                to: t,
                accepted: false,
                reason: AllianceReason::Expired,
            });
        }
    }

    /// 日次処理: 期限の来た同盟の提案を拒否として外す (`(from, to)` 昇順に `AllianceAnswered { Expired }`。
    /// 待ち期間も作る)。
    pub(crate) fn expire_alliance_proposals(&mut self, events: &mut Vec<WorldEvent>) {
        if self.alliance_proposals.is_empty() {
            return;
        }
        let today = self.clock.day_index();
        let expired: Vec<(RealmId, RealmId)> = self
            .alliance_proposals
            .iter()
            .filter(|(_, p)| p.expires_day <= today)
            .map(|(&k, _)| k)
            .collect();
        for (from, to) in expired {
            self.alliance_proposals.remove(&(from, to));
            self.start_alliance_cooldown(from, to);
            events.push(WorldEvent::AllianceAnswered {
                from,
                to,
                accepted: false,
                reason: AllianceReason::Expired,
            });
        }
    }

    /// 日次処理: 明けた待ち期間を外す (イベントなし)。
    pub(crate) fn expire_alliance_cooldowns(&mut self) {
        if self.alliance_cooldowns.is_empty() {
            return;
        }
        let today = self.clock.day_index();
        self.alliance_cooldowns.retain(|_, &mut until| until > today);
    }

    /// 日次処理: 包囲網の解散と資格の喪失 (標的の ID 昇順、加盟国の ID 昇順)。何か変わったら取り残された
    /// 部隊を追放する。
    pub(crate) fn maintain_coalitions(&mut self, events: &mut Vec<WorldEvent>) {
        if self.coalitions.is_empty() {
            return;
        }
        let Some((threshold, dissolve)) = self
            .diplomacy_rules()
            .map(|d| (d.coalition_threshold, d.coalition_dissolve_ratio))
        else {
            return;
        };
        let counts = self.side_land_counts();
        let total = i64::from(self.land_province_count());
        let ratio = |w: &World, r: RealmId| {
            let top = w.top_realm(r);
            let n = counts.get(usize::from(top.0)).copied().unwrap_or(0);
            Fixed::checked_ratio(i64::from(n), total).unwrap_or(Fixed::ZERO)
        };
        let mut changed = false;
        let targets: Vec<RealmId> = self.coalitions.keys().copied().collect();
        for t in targets {
            let rt = ratio(self, t);
            if rt < dissolve {
                self.coalitions.remove(&t);
                events.push(WorldEvent::CoalitionDissolved { target: t });
                changed = true;
                continue;
            }
            let members: Vec<RealmId> = self.coalitions[&t].iter().copied().collect();
            for m in members {
                let rm = ratio(self, m);
                if rm >= threshold || rm >= rt || self.is_allied(m, t) {
                    self.remove_coalition_member(t, m);
                    events.push(WorldEvent::CoalitionLeft {
                        realm: m,
                        target: t,
                        reason: CoalitionLeaveReason::Disqualified,
                    });
                    changed = true;
                }
            }
            if !self.coalitions.contains_key(&t) {
                events.push(WorldEvent::CoalitionDissolved { target: t });
            }
        }
        if changed {
            self.expel_stranded_units(events);
        }
    }
}

#[cfg(test)]
#[path = "diplomacy_tests.rs"]
mod tests;
