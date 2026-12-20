//! M5b Step 1: 県ごとの所有の上書き・割譲講和・停戦。
//!
//! # 県ごとの所有の上書き ([`World::owner_override`])
//! 所有はステート単位 (`State.owner`) が基本で、県 (プロヴィンス) ごとに上書きを持てる
//! (`World::owner_overrides`、州 ID → 所有者の `BTreeMap`)。上書きのある県の所有者は上書き、無い県は
//! 所属ステートの所有者 ([`World::province_owner`])。所有を読む処理 (占領・解放・正規化・追放・編成できる県・
//! 臨時首都の候補・LUT・式の `province.owner`・GUI/CLI/MCP の表示) はすべて `province_owner` を通る。
//! 収入・勝敗・AI は支配 (`controller`) で数えるので、上書きは「講和後も支配が残る」ことを通して効く。
//!
//! 上書きは常に正規化しておく (`World::normalize_ownership`、所有が変わるコマンドの最後に呼ぶ):
//! 1. ステートの所有者と同じ上書きは消す (州 ID 昇順。所有者は変わらないのでイベントなし)。
//! 2. ステートの**陸地**がすべて同じ陣営の上書きなら、ステートの所有者をその陣営に移して上書きを消す
//!    (ステート ID 昇順に [`WorldEvent::StateOwnerChanged`]。県の所有者は変わらない)。
//!
//! 上書きが 1 つも無ければ `state_hash`・`data_hash`・セーブは M5a と同じ (それぞれ「あるときだけ足す節」)。
//!
//! # 割譲講和 ([`PeaceTerms::CedeOccupied`])
//! `MakePeace { a, b, terms: CedeOccupied }` は、講和する 2 陣営 (最上位) の間で「片方の陣営が所有し、
//! もう片方の陣営が支配している」陸地を、その時点の支配者 (直接の Realm) の所有に移す (双方向)。
//! **本来の首都** ([`World::original_capital_of`] がある州。`rules.capital_tag` のあるシナリオだけ) は
//! 割譲できない: 対象から外し、白紙講和と同じく元の所有者の支配に戻す (その `ProvinceControllerChanged` で
//! `on_province_controller_changed` の奪還の処理が走り、首都陥落の修正値の解除・臨時首都の消滅も
//! 通常の奪還と同じに起きる)。臨時首都は自陣営が支配している県なので、そもそも対象にならない。
//! 滅んだ陣営 ([`crate::economy`] の 3.) の本来の首都は、もう帰る陣営が無いので割譲できる。
//! 対象は [`World::peace_cessions`] で事前に分かる (GUI の「占領地で講和 (N 県)」用)。
//!
//! 講和のイベント順 (`terms` によらず決定的):
//! `WarEnded` → (割譲) `ProvinceOwnerChanged` (州 ID 昇順) → 正規化の `StateOwnerChanged` (ステート ID 昇順) →
//! 残った占領の返還 `ProvinceControllerChanged` (州 ID 昇順。首都など) → 移動の取消 → 戦闘の終了 →
//! 占領の正規化 → 追放。その後 `on_actions` の前に臨時首都の計算し直し (`TemporaryCapitalChanged`)。
//!
//! # 停戦 (`rules.truce_days`)
//! `MakePeace` (条件によらない) が成功すると、講和した最上位陣営の組 `(小さい ID, 大きい ID)` に
//! 「明ける日」 `今日 + truce_days` を記録する (`World::truces`。`truce_days` が 0・省略なら記録しない)。
//! 明ける日より前は、その組への `DeclareWar` が [`CommandError::Truce`] になる (同じ組は
//! `World::war_key` と同じく宣戦時点の最上位陣営で決める)。日次処理の最初 (修正値の期限切れの直後) に
//! `明ける日 <= 今日` の停戦を外す (イベントなし)。AI はこの組を宣戦の候補から外す。
//! `SetParent` / `Annex` による戦争の自動終了は講和ではないので停戦を作らない。
//!
//! # イベントと `on_actions`
//! 所有が県ごとに変わった県 (割譲、併合で上書きが移った県、滅んだ陣営の占領されていた県) は [`WorldEvent::ProvinceOwnerChanged`]
//! `{ province, from, to }`。`on_actions.on_province_owner_changed` が旧所有者 → 新所有者の順に走り、
//! `province` と `this` に州を束縛する。臨時首都の計算し直しのきっかけにもなる。
//!
//! # セーブ
//! 形式 v8 の `owner_overrides` (`[{ "province": 12, "owner": 2 }]`) と `truces`
//! (`[{ "a": 1, "b": 2, "until_day": 400 }]`)。どちらも無ければ書かない。v7 以前は「上書き・停戦なし」として
//! 読む (v7 にはどちらも書く手段が無いので同じ `data_hash` なら常に正しい)。読んだ上書きが正規化済みで
//! なければ拒否する。

use serde::{Deserialize, Serialize};

use crate::types::{CommandError, ProvinceId, ProvinceKind, RealmId, StateId, WorldEvent};
use crate::world::World;

/// 講和の条件 (M5b)。JSON は `"white"` / `"cede_occupied"`。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeaceTerms {
    /// 白紙講和: 双方間の占領をすべて所有者へ戻す (M3c からの挙動)。
    #[default]
    White,
    /// 占領地の割譲: 双方間の占領地を支配者の所有に移す (本来の首都を除く。モジュール説明)。
    CedeOccupied,
}

impl PeaceTerms {
    /// serde の `skip_serializing_if` 用 (既定の白紙講和は書かない = 既存のリプレイと同じ JSON)。
    pub fn is_white(&self) -> bool {
        *self == PeaceTerms::White
    }

    /// コンソール・表示用の名前 (`white` / `cede`)。
    pub const fn console_name(self) -> &'static str {
        match self {
            PeaceTerms::White => "white",
            PeaceTerms::CedeOccupied => "cede",
        }
    }
}

/// 割譲講和で所有が移る県 1 つ ([`World::peace_cessions`])。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Cession {
    pub province: ProvinceId,
    /// いまの所有者 (割譲する側)。
    pub from: RealmId,
    /// いまの支配者 (割譲を受ける側。新しい所有者)。
    pub to: RealmId,
}

impl World {
    // ---- 読み取り ----

    /// 県 `province` の所有の上書き (`None` = ステートの所有者)。
    pub fn owner_override(&self, province: ProvinceId) -> Option<RealmId> {
        self.owner_overrides.get(&province).copied()
    }

    /// すべての所有の上書き (州 ID 昇順)。
    pub fn owner_overrides(&self) -> &std::collections::BTreeMap<ProvinceId, RealmId> {
        &self.owner_overrides
    }

    /// すべての停戦 (`(小さい ID, 大きい ID)` → 明ける日。昇順)。
    pub fn truces(&self) -> &std::collections::BTreeMap<(RealmId, RealmId), u64> {
        &self.truces
    }

    /// `a` と `b` の陣営 (最上位) の停戦が明ける日 (`GameClock::day_index`)。停戦中でなければ `None`。
    pub fn truce_until(&self, a: RealmId, b: RealmId) -> Option<u64> {
        if self.truces.is_empty() {
            return None;
        }
        let key = self.war_key(a, b);
        let today = self.clock.day_index();
        self.truces.get(&key).copied().filter(|&d| d > today)
    }

    /// 割譲講和で割譲できない県か (本来の首都。`rules.capital_tag` が無いシナリオでは常に `false`)。
    /// 滅んだ陣営 (脱落の印のある陣営とその傀儡。[`crate::economy`] の 3.) の本来の首都は、もう帰る陣営が
    /// 無いので割譲できる。
    pub fn is_uncedable(&self, province: ProvinceId) -> bool {
        self.original_capital_of(province)
            .is_some_and(|r| !self.eliminated_realms.contains(&self.top_realm(r)))
    }

    /// `a` と `b` の陣営 (最上位) が今 `CedeOccupied` で講和したら所有が移る県 (州 ID 昇順)。
    /// 片方の陣営が所有し、もう片方の陣営が支配している陸地のうち、割譲できない県 ([`World::is_uncedable`])
    /// を除いたもの。戦争中かどうかは見ない (GUI の事前表示用。状態は変えない)。
    pub fn peace_cessions(&self, a: RealmId, b: RealmId) -> Vec<Cession> {
        let (ta, tb) = (self.top_realm(a), self.top_realm(b));
        if ta == tb {
            return Vec::new();
        }
        let tops = self.top_realm_table();
        let top = |id: RealmId| Self::top_of(&tops, id);
        let mut out = Vec::new();
        for p in self.provinces.iter().skip(1) {
            if p.kind != ProvinceKind::Land {
                continue;
            }
            let Some(controller) = p.controller else {
                continue;
            };
            let owner = self.province_owner(p.id);
            let (to, tc) = (top(owner), top(controller));
            let opposed = (to == ta && tc == tb) || (to == tb && tc == ta);
            if opposed && !self.is_uncedable(p.id) {
                out.push(Cession {
                    province: p.id,
                    from: owner,
                    to: controller,
                });
            }
        }
        out
    }

    // ---- 変更 (crate 内) ----

    /// 県の所有者を `to` にする (ステートの所有者と同じなら上書きを消す)。所有者が変わったら
    /// `ProvinceOwnerChanged` を積む。正規化 (ステートへの統合) は呼び出し側が最後に
    /// [`World::normalize_ownership`] で行う。
    pub(crate) fn set_province_owner(
        &mut self,
        province: ProvinceId,
        to: RealmId,
        events: &mut Vec<WorldEvent>,
    ) {
        let from = self.province_owner(province);
        if from == to {
            return;
        }
        let state_owner = self
            .province(province)
            .and_then(|p| p.state_id)
            .map_or(RealmId(0), |s| self.state_owner(s));
        if state_owner == to {
            self.owner_overrides.remove(&province);
        } else {
            self.owner_overrides.insert(province, to);
        }
        self.lookup_dirty = true;
        events.push(WorldEvent::ProvinceOwnerChanged { province, from, to });
    }

    /// 割譲を適用する (`cessions` の順 = 州 ID 昇順) → 正規化。
    pub(crate) fn cede_provinces(&mut self, cessions: &[Cession], events: &mut Vec<WorldEvent>) {
        for c in cessions {
            self.set_province_owner(c.province, c.to, events);
        }
        self.normalize_ownership(events);
    }

    /// 所有の上書きの正規化 (モジュール説明の 1. と 2.)。上書きが無ければ何もしない。
    pub(crate) fn normalize_ownership(&mut self, events: &mut Vec<WorldEvent>) {
        if self.owner_overrides.is_empty() {
            return;
        }
        // 1. ステートの所有者と同じ上書きを消す。
        let redundant: Vec<ProvinceId> = self
            .owner_overrides
            .iter()
            .filter(|&(&p, &r)| {
                self.province(p)
                    .and_then(|q| q.state_id)
                    .map_or(RealmId(0), |s| self.state_owner(s))
                    == r
            })
            .map(|(&p, _)| p)
            .collect();
        for p in redundant {
            self.owner_overrides.remove(&p);
        }
        // 2. 陸地がすべて同じ陣営の上書きのステートを、その陣営の所有に移す。
        let states: std::collections::BTreeSet<StateId> = self
            .owner_overrides
            .keys()
            .filter_map(|&p| self.province(p).and_then(|q| q.state_id))
            .collect();
        for sid in states {
            let Some(st) = self.state(sid) else { continue };
            let mut common: Option<RealmId> = None;
            let mut uniform = true;
            for &pid in &st.provinces {
                if self.province(pid).is_none_or(|q| q.kind != ProvinceKind::Land) {
                    continue;
                }
                match (self.owner_overrides.get(&pid), common) {
                    (None, _) => uniform = false,
                    (Some(&r), None) => common = Some(r),
                    (Some(&r), Some(c)) => uniform &= r == c,
                }
                if !uniform {
                    break;
                }
            }
            let Some(new_owner) = common.filter(|_| uniform) else {
                continue;
            };
            let old_owner = st.owner;
            let members = st.provinces.clone();
            self.states[usize::from(sid.0)].owner = new_owner;
            for pid in members {
                self.owner_overrides.remove(&pid);
            }
            self.lookup_dirty = true;
            events.push(WorldEvent::StateOwnerChanged {
                state: sid,
                old_owner,
                new_owner,
            });
        }
    }

    /// 上書きが正規化済みか (セーブの検査用): どの上書きも陸地でステートの所有者と違い、
    /// 陸地がすべて同じ陣営の上書きのステートが無い。
    pub(crate) fn ownership_is_normalized(&self) -> bool {
        let mut states = std::collections::BTreeSet::new();
        for (&p, &r) in &self.owner_overrides {
            let Some(q) = self.province(p) else { return false };
            let Some(sid) = q.state_id else { return false };
            if q.kind != ProvinceKind::Land || self.state_owner(sid) == r {
                return false;
            }
            states.insert(sid);
        }
        states.into_iter().all(|sid| {
            let Some(st) = self.state(sid) else { return false };
            let mut lands = st
                .provinces
                .iter()
                .filter(|&&pid| self.province(pid).is_some_and(|q| q.kind == ProvinceKind::Land))
                .map(|pid| self.owner_overrides.get(pid).copied());
            let first = lands.next().flatten();
            !(first.is_some() && lands.all(|r| r == first))
        })
    }

    /// 割譲された県の併合: `target` への上書きを `by` へ移す (州 ID 昇順に `ProvinceOwnerChanged`)。
    /// ステートの移譲の**後**に呼ぶ。正規化は呼び出し側。
    pub(crate) fn transfer_overrides(
        &mut self,
        target: RealmId,
        by: RealmId,
        events: &mut Vec<WorldEvent>,
    ) {
        let moved: Vec<ProvinceId> = self
            .owner_overrides
            .iter()
            .filter(|&(_, &r)| r == target)
            .map(|(&p, _)| p)
            .collect();
        for p in moved {
            self.set_province_owner(p, by, events);
        }
    }

    /// 講和した組の停戦を始める (`rules.truce_days` が 0・省略なら何もしない)。
    pub(crate) fn start_truce(&mut self, key: (RealmId, RealmId)) {
        let days = self.scenario.rules.truce_days.unwrap_or(0);
        if days == 0 {
            return;
        }
        let until = self.clock.day_index() + u64::from(days);
        self.truces.insert(key, until);
    }

    /// 日次処理: 明けた停戦を外す (イベントなし)。
    pub(crate) fn expire_truces(&mut self) {
        if self.truces.is_empty() {
            return;
        }
        let today = self.clock.day_index();
        self.truces.retain(|_, &mut until| until > today);
    }

    /// `DeclareWar` の検査: 停戦中ならエラー。
    pub(crate) fn check_truce(&self, a: RealmId, b: RealmId) -> Result<(), CommandError> {
        match self.truce_until(a, b) {
            Some(until_day) => {
                let (a, b) = self.war_key(a, b);
                Err(CommandError::Truce { a, b, until_day })
            }
            None => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "cession_tests.rs"]
mod tests;
