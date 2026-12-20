//! M5b Step 2: 講和の受諾判定・講和の提案と応答。
//!
//! # 受諾判定 ([`peace_acceptance`])
//! `peace_acceptance(world, proposer, target, terms)` は「`target` の陣営 (最上位) が、`proposer` の陣営からの
//! `terms` の講和を受けるか」を返す純粋関数 (`Fixed` と整数だけ。状態は変えない)。重みは `target` の陣営の
//! AI プロファイルの `peace` ([`crate::ai_profile`] の「講和の重み」。書かなければ既定値)。
//!
//! 継戦意欲 `score` を次の和で求め、`score < threshold` なら受諾する。
//!
//! | 項 | 値 (正 = 戦い続けたい) |
//! |---|---|
//! | 兵力 `strength` | `strength × (自 − 相手) / (自 + 相手)` (陣営の部隊の兵力の合計) |
//! | 占領 `occupation` | `occupation × (相手の領土のうち自陣営が占領した割合 − 自領土のうち相手が占領した割合)`。県の価値は `1 + 勝利点 × victory_points` |
//! | 首都 `capital` | 自陣営の本来の首都を相手の陣営が支配していれば `−capital`、相手の本来の首都を自陣営が支配していれば `+capital` (第三の陣営に取られた首都は、この講和で戻らないので数えない) |
//! | 期間 `duration` | `−per_year × 戦争の日数 / 365` (開始日は `peace` を書いたシナリオだけ記録。無ければ 0) |
//! | 膠着 `stalemate` | `−stalled_per_year × 戦線が動かない日数 / 365` (両陣営の間で最後に支配が変わってからの日数) |
//! | 厭戦 `weariness` | `−(厭戦の式の値)` (式は `[-100, 100]` に収める。評価の失敗は 0) |
//! | 割譲 `cession` | 割譲講和だけ: `cession × (失う県の割合 − 得る県の割合)` (割譲できない本来の首都を除く) |
//!
//! 理由 ([`PeaceReason`]) は GUI で 1 行に訳せるコード:
//! - 受諾: 受諾の向きに最も大きく効いた項 (兵力と占領の和 → [`PeaceReason::Losing`]、首都 →
//!   [`PeaceReason::CapitalLost`]、期間 → [`PeaceReason::LongWar`]、膠着 → [`PeaceReason::Stalemate`]、
//!   厭戦 → [`PeaceReason::WarWeariness`]、割譲 → [`PeaceReason::FavorableTerms`]。同じ大きさならこの順。
//!   どれも負でなければ (閾値が正のとき) [`PeaceReason::Stalemate`])。
//! - 拒否: 割譲が無ければ受けていたなら [`PeaceReason::CessionTooLarge`]、それ以外は [`PeaceReason::CanStillFight`]。
//! - 戦争中でなければ [`PeaceReason::NotAtWar`] で拒否。
//!
//! # 提案と応答
//! - [`SimCommand::ProposePeace`](crate::SimCommand::ProposePeace) `{ from, to, terms }`: 相手の陣営が AI 担当なら
//!   その場で受諾判定し、[`WorldEvent::PeaceAnswered`] を出す (受諾なら続けて `MakePeace` と同じ講和)。
//!   相手がプレイヤー (AI 担当でない) なら提案を保留にして [`WorldEvent::PeaceProposed`] `{ from, to, terms,
//!   expires_day }` を出す。保留は陣営の組ごとに 1 件まで ([`CommandError::PeaceProposalPending`])。
//! - [`SimCommand::RespondPeace`](crate::SimCommand::RespondPeace) `{ from, to, accept }`: `to` (相手) が `from` の
//!   提案に答える。`PeaceAnswered { reason: PlayerChoice }` を出し、受けたら講和する。
//! - 期限: 日次処理の最初 (停戦の明けの直後) に `expires_day <= 今日` の提案を外して
//!   `PeaceAnswered { accepted: false, reason: Expired }` を出す (`(from, to)` 昇順)。戦争が終わった組の提案は
//!   戦争の終了と同時に黙って消える。
//!
//! 期限は `rules.peace_proposal_days` (既定 30 日)。保留と戦争の日付は動的状態 (`state_hash`、セーブ v9)。
//!
//! # 戦争の日付 ([`WarDates`])
//! `ai_profiles` に `peace` があるシナリオだけ、宣戦した日と「戦線が最後に動いた日」を戦争ごとに記録する。
//! 戦線が動いた = 戦争中の 2 陣営の間で県の支配が変わった (`ProvinceControllerChanged` の旧・新の支配者の
//! 陣営がその組)。tick の処理・日次処理・コマンドのイベントを `on_actions` の前に見て更新する
//! (`on_actions` の効果による支配の変化は数えない)。
//!
//! # AI からの提案 ([`crate::ai`])
//! プロファイルの `peace.propose` が真の AI は、毎月 1 日に、`min_days` 以上続いている戦争の相手ごと (ID 昇順) に
//! 講和を検討する。占領地の割譲 (現状のまま) → 白紙の順に、**自分が受ける条件**
//! (`peace_acceptance(相手, 自分, 条件)`) を探す (白紙を先にすると、膠着した戦争で負けている側が占領地を
//! すべて取り戻し、ほぼ滅んだ陣営が立ち直って決着が遠のく)。相手が AI なら相手も受ける最初の条件で
//! 講和し (その日の残りの判断はしない)、相手がプレイヤーなら最初の条件を提案する (保留が無いときだけ)。

use serde::{Deserialize, Serialize};

use crate::cession::PeaceTerms;
use crate::fixed::Fixed;
use crate::types::{CommandError, ProvinceKind, RealmId, WorldEvent};
use crate::world::World;

/// 講和の受諾・拒否の理由 (GUI で 1 行に訳す)。JSON は snake_case。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeaceReason {
    /// 受諾: 兵力・占領で劣勢。
    Losing,
    /// 受諾: 本来の首都を失っている。
    CapitalLost,
    /// 受諾: 戦線が動かない (膠着)。
    Stalemate,
    /// 受諾: 厭戦 (シナリオの式) が高い。
    WarWeariness,
    /// 受諾: 戦争が長引いている。
    LongWar,
    /// 受諾: 割譲で得る方が大きい。
    FavorableTerms,
    /// 拒否: まだ戦える。
    CanStillFight,
    /// 拒否: 白紙なら受けたが、割譲が大きすぎる。
    CessionTooLarge,
    /// 拒否: 戦争中ではない。
    NotAtWar,
    /// 拒否: プレイヤーへの提案が期限までに答えられなかった。
    Expired,
    /// プレイヤーが受諾・拒否した。
    PlayerChoice,
}

impl PeaceReason {
    /// すべての理由 (宣言順)。
    pub const ALL: [PeaceReason; 11] = [
        PeaceReason::Losing,
        PeaceReason::CapitalLost,
        PeaceReason::Stalemate,
        PeaceReason::WarWeariness,
        PeaceReason::LongWar,
        PeaceReason::FavorableTerms,
        PeaceReason::CanStillFight,
        PeaceReason::CessionTooLarge,
        PeaceReason::NotAtWar,
        PeaceReason::Expired,
        PeaceReason::PlayerChoice,
    ];

    /// コード (snake_case。JSON・文言の表のキー `peace.reason.<code>`)。
    pub const fn code(self) -> &'static str {
        match self {
            PeaceReason::Losing => "losing",
            PeaceReason::CapitalLost => "capital_lost",
            PeaceReason::WarWeariness => "war_weariness",
            PeaceReason::LongWar => "long_war",
            PeaceReason::FavorableTerms => "favorable_terms",
            PeaceReason::Stalemate => "stalemate",
            PeaceReason::CanStillFight => "can_still_fight",
            PeaceReason::CessionTooLarge => "cession_too_large",
            PeaceReason::NotAtWar => "not_at_war",
            PeaceReason::Expired => "expired",
            PeaceReason::PlayerChoice => "player_choice",
        }
    }

    /// 既定の日本語 1 行 (文言の表が無いときの表示)。
    pub const fn text_ja(self) -> &'static str {
        match self {
            PeaceReason::Losing => "劣勢である",
            PeaceReason::CapitalLost => "首都を失っている",
            PeaceReason::WarWeariness => "厭戦が高い",
            PeaceReason::LongWar => "戦争が長引いている",
            PeaceReason::FavorableTerms => "条件が有利",
            PeaceReason::Stalemate => "戦線が膠着している",
            PeaceReason::CanStillFight => "まだ戦える",
            PeaceReason::CessionTooLarge => "割譲が大きすぎる",
            PeaceReason::NotAtWar => "戦争中ではない",
            PeaceReason::Expired => "期限切れ",
            PeaceReason::PlayerChoice => "プレイヤーの判断",
        }
    }
}

impl std::fmt::Display for PeaceReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text_ja())
    }
}

/// 受諾判定の内訳 (モジュール説明の表。正 = 戦い続けたい)。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PeaceFactors {
    pub strength: Fixed,
    pub occupation: Fixed,
    pub capital: Fixed,
    pub duration: Fixed,
    pub stalemate: Fixed,
    pub weariness: Fixed,
    pub cession: Fixed,
    /// 合計 (継戦意欲)。
    pub score: Fixed,
    /// 受諾の閾値 (`score < threshold` で受諾)。
    pub threshold: Fixed,
    /// 戦争の日数 (開始日が無ければ 0)。
    pub days: u64,
    /// 戦線が動かない日数 (記録が無ければ 0)。
    pub stalled_days: u64,
}

/// 戦争 1 つの日付 ([`World::war_dates`])。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WarDates {
    /// 宣戦した日 (`day_index`)。
    pub started: u64,
    /// 戦線が最後に動いた日 (動いていなければ `started`)。
    pub front_moved: u64,
}

/// [`peace_acceptance`] の結果。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PeaceVerdict {
    pub accept: bool,
    pub reason: PeaceReason,
    pub factors: PeaceFactors,
}

/// プレイヤーへの保留中の講和の提案 ([`World::peace_proposals`])。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PendingPeace {
    pub terms: PeaceTerms,
    /// この日 (`GameClock::day_index`) の日次処理で答えが無ければ拒否とみなす。
    pub expires_day: u64,
}

/// 保留中の講和の提案 1 件 (読み取り用)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PeaceProposal {
    /// 提案した陣営 (最上位)。
    pub from: RealmId,
    /// 答える陣営 (最上位。AI 担当でない)。
    pub to: RealmId,
    pub terms: PeaceTerms,
    pub expires_day: u64,
}

/// 2 陣営の間の兵力・領土・占領の集計 (`t` から見た値)。
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct PeaceLedger {
    pub strength_t: Fixed,
    pub strength_p: Fixed,
    /// 所有する陸地の価値の合計。
    pub own_t: Fixed,
    pub own_p: Fixed,
    /// `t` の陣営が占領している `p` の陣営の陸地の価値。
    pub occ_by_t: Fixed,
    /// `p` の陣営が占領している `t` の陣営の陸地の価値。
    pub occ_by_p: Fixed,
    /// 割譲講和で `t` が失う / 得る県の価値 (割譲できない本来の首都を除く)。
    pub cede_lost_t: Fixed,
    pub cede_gained_t: Fixed,
}

impl PeaceLedger {
    /// `t` と `p` (最上位陣営) の集計。県の価値は `1 + 勝利点 × vp`。
    pub(crate) fn new(world: &World, t: RealmId, p: RealmId, vp: Fixed) -> Self {
        let tops = world.top_realm_table();
        let top = |id: RealmId| World::top_of(&tops, id);
        let mut l = PeaceLedger::default();
        for u in world.units() {
            let s = top(u.owner);
            if s == t {
                l.strength_t += u.strength;
            } else if s == p {
                l.strength_p += u.strength;
            }
        }
        for prov in world.provinces.iter().skip(1) {
            if prov.kind != ProvinceKind::Land {
                continue;
            }
            let owner = top(world.province_owner(prov.id));
            if owner != t && owner != p {
                continue;
            }
            let value = Fixed::ONE + vp.mul_int(i64::from(world.province_victory_points(prov.id)));
            let controller = prov.controller.map(top);
            let cedable = !world.is_uncedable(prov.id);
            if owner == t {
                l.own_t += value;
                if controller == Some(p) {
                    l.occ_by_p += value;
                    if cedable {
                        l.cede_lost_t += value;
                    }
                }
            } else {
                l.own_p += value;
                if controller == Some(t) {
                    l.occ_by_t += value;
                    if cedable {
                        l.cede_gained_t += value;
                    }
                }
            }
        }
        l
    }
}

fn frac(num: Fixed, den: Fixed) -> Fixed {
    num.checked_div(den).unwrap_or(Fixed::ZERO)
}

/// 戦争の日数の上限 (期間の項を 10 年で頭打ちにする)。
const MAX_WAR_DAYS: u64 = 3650;
/// 厭戦の式の値の範囲。
const MAX_WEARINESS: Fixed = Fixed::from_int(100);

/// `target` の陣営が `proposer` の陣営からの `terms` の講和を受けるか (モジュール説明)。
pub fn peace_acceptance(
    world: &World,
    proposer: RealmId,
    target: RealmId,
    terms: PeaceTerms,
) -> PeaceVerdict {
    let (p, t) = (world.top_realm(proposer), world.top_realm(target));
    if p == t || !world.at_war(p, t) {
        return PeaceVerdict {
            accept: false,
            reason: PeaceReason::NotAtWar,
            factors: PeaceFactors::default(),
        };
    }
    let w = world.ai_profile(t).peace;
    let l = PeaceLedger::new(world, t, p, w.victory_points);
    let mut f = PeaceFactors {
        threshold: w.threshold,
        ..PeaceFactors::default()
    };
    let total = l.strength_t + l.strength_p;
    if total > Fixed::ZERO {
        f.strength = w.strength * frac(l.strength_t - l.strength_p, total);
    }
    f.occupation = w.occupation * (frac(l.occ_by_t, l.own_p) - frac(l.occ_by_p, l.own_t));
    let controlled_by = |realm: RealmId, side: RealmId| {
        world
            .original_capital(realm)
            .and_then(|c| world.province(c))
            .and_then(|c| c.controller)
            .map(|c| world.top_realm(c) == side)
    };
    if controlled_by(t, p) == Some(true) {
        f.capital -= w.capital;
    }
    if controlled_by(p, t) == Some(true) {
        f.capital += w.capital;
    }
    if let Some(d) = world.war_dates(p, t) {
        let today = world.clock.day_index();
        f.days = today.saturating_sub(d.started);
        f.stalled_days = today.saturating_sub(d.front_moved);
    }
    let years = |days: u64| Fixed::ratio(days.min(MAX_WAR_DAYS) as i64, 365);
    f.duration = -(w.per_year * years(f.days));
    f.stalemate = -(w.stalled_per_year * years(f.stalled_days));
    if let Some(expr) = w.weariness.as_ref().and_then(|n| world.peace_weariness.get(n)) {
        let v = match crate::script::evaluate(world, expr, crate::script::Bindings::realm(t)) {
            Ok(crate::script::Value::Fixed(v)) => v.clamp(-MAX_WEARINESS, MAX_WEARINESS),
            _ => Fixed::ZERO,
        };
        f.weariness = -v;
    }
    if terms == PeaceTerms::CedeOccupied {
        f.cession = w.cession * (frac(l.cede_lost_t, l.own_t) - frac(l.cede_gained_t, l.own_p));
    }
    f.score = f.strength + f.occupation + f.capital + f.duration + f.stalemate + f.weariness + f.cession;
    let accept = f.score < f.threshold;
    let reason = if accept {
        let candidates = [
            (f.strength + f.occupation, PeaceReason::Losing),
            (f.capital, PeaceReason::CapitalLost),
            (f.duration, PeaceReason::LongWar),
            (f.stalemate, PeaceReason::Stalemate),
            (f.weariness, PeaceReason::WarWeariness),
            (f.cession, PeaceReason::FavorableTerms),
        ];
        // 最も負の項 (同じなら先の方)。
        let mut best: Option<(Fixed, PeaceReason)> = None;
        for (v, r) in candidates {
            if v < Fixed::ZERO && best.is_none_or(|(b, _)| v < b) {
                best = Some((v, r));
            }
        }
        best.map_or(PeaceReason::Stalemate, |(_, r)| r)
    } else if f.cession > Fixed::ZERO && f.score - f.cession < f.threshold {
        PeaceReason::CessionTooLarge
    } else {
        PeaceReason::CanStillFight
    };
    PeaceVerdict {
        accept,
        reason,
        factors: f,
    }
}

/// ロード: `ai_profiles.<name>.peace.weariness` の式を型付けする (陣営を束縛した fixed。`variables.json` の後)。
pub(crate) fn compile_weariness(world: &mut World) -> Result<(), crate::types::LoadError> {
    let mut compiled = std::collections::BTreeMap::new();
    for (name, def) in &world.scenario.ai_profiles {
        let Some(src) = def.peace.as_ref().and_then(|p| p.weariness.as_deref()) else {
            continue;
        };
        let tag = |t: &str| world.realm_by_tag(t);
        let c = crate::script::Compiler {
            script: &world.script,
            tag: &tag,
        };
        let invalid = |reason: String| crate::types::LoadError::InvalidAiProfile {
            profile: name.clone(),
            reason,
        };
        let expr = c
            .compile_for_scope(src, crate::script::ScopeKind::Realm)
            .map_err(|e| invalid(format!("peace.weariness `{src}`: {e}")))?;
        if expr.ty() != crate::script::ValueType::Fixed {
            return Err(invalid(format!(
                "peace.weariness `{src}` は fixed 型の式が要ります ({} 型) / must be a fixed expression",
                expr.ty()
            )));
        }
        compiled.insert(name.clone(), expr);
    }
    world.peace_weariness = std::sync::Arc::new(compiled);
    Ok(())
}

impl World {
    // ---- 読み取り ----

    /// 今日が月の 1 日か (AI の講和の検討日)。
    pub fn is_month_start(&self) -> bool {
        self.clock.ymd_at_day(self.clock.day_index()).2 == 1
    }

    /// `ai_profiles` のどれかに `peace` があるか (講和の AI と戦争の開始日の記録を使うシナリオ)。
    pub fn peace_ai_enabled(&self) -> bool {
        self.scenario.ai_profiles.values().any(|d| d.peace.is_some())
    }

    /// `a` と `b` の陣営 (最上位) の戦争の日付。戦争中でない・記録が無ければ `None`。
    pub fn war_dates(&self, a: RealmId, b: RealmId) -> Option<WarDates> {
        if self.war_started.is_empty() {
            return None;
        }
        self.war_started.get(&self.war_key(a, b)).copied()
    }

    /// `a` と `b` の陣営の戦争が続いている日数 (開始日が無ければ 0)。
    pub fn war_days(&self, a: RealmId, b: RealmId) -> u64 {
        self.war_dates(a, b)
            .map_or(0, |d| self.clock.day_index().saturating_sub(d.started))
    }

    /// すべての戦争の日付 (`(小さい ID, 大きい ID)` 昇順)。
    pub fn all_war_dates(&self) -> &std::collections::BTreeMap<(RealmId, RealmId), WarDates> {
        &self.war_started
    }

    /// 保留中の講和の提案 (`(from, to)` 昇順)。
    pub fn peace_proposals(&self) -> Vec<PeaceProposal> {
        self.peace_proposals
            .iter()
            .map(|(&(from, to), p)| PeaceProposal {
                from,
                to,
                terms: p.terms,
                expires_day: p.expires_day,
            })
            .collect()
    }

    /// `realm` の陣営 (最上位) が答えるべき提案 (`from` 昇順)。
    pub fn peace_proposals_to(&self, realm: RealmId) -> Vec<PeaceProposal> {
        let top = self.top_realm(realm);
        self.peace_proposals()
            .into_iter()
            .filter(|p| p.to == top)
            .collect()
    }

    /// `a` と `b` の陣営の間の保留中の提案 (どちら向きでも)。
    pub fn peace_proposal_between(&self, a: RealmId, b: RealmId) -> Option<PeaceProposal> {
        if self.peace_proposals.is_empty() {
            return None;
        }
        let (ta, tb) = (self.top_realm(a), self.top_realm(b));
        [(ta, tb), (tb, ta)].into_iter().find_map(|(from, to)| {
            self.peace_proposals.get(&(from, to)).map(|p| PeaceProposal {
                from,
                to,
                terms: p.terms,
                expires_day: p.expires_day,
            })
        })
    }

    // ---- 変更 (crate 内) ----

    /// 宣戦の後: 講和の AI を使うシナリオなら開始日を記録する。
    pub(crate) fn record_war_start(&mut self, key: (RealmId, RealmId)) {
        if self.peace_ai_enabled() {
            let today = self.clock.day_index();
            self.war_started.insert(
                key,
                WarDates {
                    started: today,
                    front_moved: today,
                },
            );
        }
    }

    /// 戦争中の組の間の支配の変化を見て、戦線が動いた日を今日にする (記録が無ければ何もしない)。
    pub(crate) fn note_front_moves(&mut self, events: &[WorldEvent]) {
        if self.war_started.is_empty() {
            return;
        }
        // 陣営の組み替え (SetParent / Annex) の後では、処理時点の top_realm で写すと復帰・移譲の
        // イベントが別の継続中の戦争の前線移動に見えてしまう。そのコマンドのイベント列は数えない。
        if events.iter().any(|e| {
            matches!(
                e,
                WorldEvent::RealmParentChanged { .. } | WorldEvent::RealmAnnexed { .. }
            )
        }) {
            return;
        }
        let today = self.clock.day_index();
        for e in events {
            if let WorldEvent::ProvinceControllerChanged {
                old_controller,
                new_controller,
                ..
            } = *e
            {
                if old_controller.0 == 0 || new_controller.0 == 0 {
                    continue;
                }
                let key = self.war_key(old_controller, new_controller);
                if key.0 == key.1 {
                    continue;
                }
                if let Some(d) = self.war_started.get_mut(&key) {
                    d.front_moved = today;
                }
            }
        }
    }

    /// 陣営の組み替え (SetParent / Annex) の後で、戦争の日付と保留中の講和の提案から
    /// 「最上位陣営どうしの戦争の組」でなくなったエントリを外す (イベントなし、キー昇順)。
    pub(crate) fn prune_war_state(&mut self) {
        let stale_wars: Vec<(RealmId, RealmId)> = self
            .war_started
            .keys()
            .copied()
            .filter(|&(a, b)| !self.is_live_war_pair(a, b))
            .collect();
        for key in stale_wars {
            self.war_started.remove(&key);
        }
        let stale_proposals: Vec<(RealmId, RealmId)> = self
            .peace_proposals
            .keys()
            .copied()
            .filter(|&(from, to)| !self.is_live_war_pair(from, to))
            .collect();
        for key in stale_proposals {
            self.peace_proposals.remove(&key);
        }
    }

    /// 2 つの ID がそのまま最上位陣営で、互いに戦争中か (現在の戦争の組として有効か)。
    fn is_live_war_pair(&self, a: RealmId, b: RealmId) -> bool {
        a.0 != 0
            && b.0 != 0
            && a != b
            && self.top_realm(a) == a
            && self.top_realm(b) == b
            && self.at_war(a, b)
    }

    /// 戦争の終了: 開始日と、その組の保留中の提案を消す (イベントなし)。
    pub(crate) fn forget_war(&mut self, key: (RealmId, RealmId)) {
        self.war_started.remove(&key);
        if !self.peace_proposals.is_empty() {
            let (a, b) = key;
            self.peace_proposals
                .retain(|&(from, to), _| !((from == a && to == b) || (from == b && to == a)));
        }
    }

    /// 日次処理: 期限の来た提案を拒否として外す (`(from, to)` 昇順に `PeaceAnswered`)。
    pub(crate) fn expire_peace_proposals(&mut self, events: &mut Vec<WorldEvent>) {
        if self.peace_proposals.is_empty() {
            return;
        }
        let today = self.clock.day_index();
        let expired: Vec<((RealmId, RealmId), PendingPeace)> = self
            .peace_proposals
            .iter()
            .filter(|(_, p)| p.expires_day <= today)
            .map(|(&k, &p)| (k, p))
            .collect();
        for ((from, to), p) in expired {
            self.peace_proposals.remove(&(from, to));
            events.push(WorldEvent::PeaceAnswered {
                from,
                to,
                terms: p.terms,
                accepted: false,
                reason: PeaceReason::Expired,
            });
        }
    }

    /// `realm` 宛ての保留中の提案を期限切れとして外す (陣営を AI 担当にしたとき)。
    pub(crate) fn withdraw_peace_proposals_to(&mut self, realm: RealmId, events: &mut Vec<WorldEvent>) {
        let keys: Vec<(RealmId, RealmId)> =
            self.peace_proposals.keys().filter(|&&(_, to)| to == realm).copied().collect();
        for (from, to) in keys {
            if let Some(p) = self.peace_proposals.remove(&(from, to)) {
                events.push(WorldEvent::PeaceAnswered {
                    from,
                    to,
                    terms: p.terms,
                    accepted: false,
                    reason: PeaceReason::Expired,
                });
            }
        }
    }

    /// 講和のコマンドの共通の検査 (陣営・戦争中か)。最上位陣営の組 `(from, to)` を返す。
    fn check_peace_pair(&self, from: RealmId, to: RealmId) -> Result<(RealmId, RealmId), CommandError> {
        self.check_realm(from)?;
        self.check_realm(to)?;
        let key = self.war_key(from, to);
        if key.0 == key.1 {
            return Err(CommandError::SameSide { a: from, b: to });
        }
        if !self.wars.contains(&key) {
            return Err(CommandError::NotAtWar { a: key.0, b: key.1 });
        }
        Ok((self.top_realm(from), self.top_realm(to)))
    }

    /// `ProposePeace` (モジュール説明の「提案と応答」)。
    pub(crate) fn cmd_propose_peace(
        &mut self,
        from: RealmId,
        to: RealmId,
        terms: PeaceTerms,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let (tf, tt) = self.check_peace_pair(from, to)?;
        if self.is_ai(tt) {
            let verdict = peace_acceptance(self, tf, tt, terms);
            let mut events = vec![WorldEvent::PeaceAnswered {
                from: tf,
                to: tt,
                terms,
                accepted: verdict.accept,
                reason: verdict.reason,
            }];
            if !verdict.accept {
                return Ok((
                    format!(
                        "{} は講和を拒否しました ({})",
                        self.realm_label(tt),
                        verdict.reason.text_ja()
                    ),
                    events,
                ));
            }
            let (message, more) = self.cmd_make_peace(tf, tt, terms)?;
            events.extend(more);
            return Ok((
                format!("{} が講和を受諾しました ({}): {message}", self.realm_label(tt), verdict.reason.text_ja()),
                events,
            ));
        }
        if let Some(p) = self.peace_proposal_between(tf, tt) {
            return Err(CommandError::PeaceProposalPending { from: p.from, to: p.to });
        }
        let days = self
            .scenario
            .rules
            .peace_proposal_days
            .unwrap_or(crate::scenario::DEFAULT_PEACE_PROPOSAL_DAYS);
        let expires_day = self.clock.day_index() + u64::from(days);
        self.peace_proposals
            .insert((tf, tt), PendingPeace { terms, expires_day });
        Ok((
            format!(
                "{} が {} に講和 ({}) を提案しました (日 {expires_day} まで)",
                self.realm_label(tf),
                self.realm_label(tt),
                terms.console_name()
            ),
            vec![WorldEvent::PeaceProposed {
                from: tf,
                to: tt,
                terms,
                expires_day,
            }],
        ))
    }

    /// `RespondPeace`: `to` が `from` の提案に答える。
    pub(crate) fn cmd_respond_peace(
        &mut self,
        from: RealmId,
        to: RealmId,
        accept: bool,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(from)?;
        self.check_realm(to)?;
        let (tf, tt) = (self.top_realm(from), self.top_realm(to));
        let Some(&pending) = self.peace_proposals.get(&(tf, tt)) else {
            return Err(CommandError::NoPeaceProposal { from: tf, to: tt });
        };
        // 提案は戦争の終了と同時に消えるので、残っていれば戦争中 (念のため検査してから変える)。
        self.check_peace_pair(tf, tt)?;
        self.peace_proposals.remove(&(tf, tt));
        let mut events = vec![WorldEvent::PeaceAnswered {
            from: tf,
            to: tt,
            terms: pending.terms,
            accepted: accept,
            reason: PeaceReason::PlayerChoice,
        }];
        if !accept {
            return Ok((
                format!("{} は {} の講和の提案を拒否しました", self.realm_label(tt), self.realm_label(tf)),
                events,
            ));
        }
        let (message, more) = self.cmd_make_peace(tf, tt, pending.terms)?;
        events.extend(more);
        Ok((message, events))
    }
}

#[cfg(test)]
#[path = "peace_tests.rs"]
mod tests;
