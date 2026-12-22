//! M5a Step 4: 勝利点 (VP) と臨時首都。
//!
//! # データ
//! - `provinces.json` の州に任意の `victory_points` (0..=[`MAX_VICTORY_POINTS`] の整数、既定 0)。静的データで、
//!   1 つでも 0 でない州があるときだけ `data_hash` に書く。式からは `province.victory_points` で読める。
//! - `scenario.json` の `rules.capital_tag` (任意): 「本来の首都」を表す州タグの名前。書いたときだけ
//!   臨時首都の仕組みが動く (書かないシナリオは `state_hash`・セーブの形も変わらない)。首都の意味は
//!   Rust に持たず、タグの名前はシナリオが決める。
//!
//! # 本来の首都 ([`World::original_capital`])
//! ロード時に、各陣営が**所有**する `capital_tag` の州のうち ID の最小のもの。静的で、占領・併合・割譲が
//! あっても変わらない (占領されても本来の首都のまま)。M5b の割譲講和は本来の首都を割譲しない
//! ([`crate::cession`])。
//!
//! # 今の首都 ([`World::capital`]、式の `realm.capital`)
//! その国の今の首都の州。遷都の仕組みは無いので、今は本来の首都と同じ。首都タグは州に固定されていて、国が
//! 滅んで所有者が変わっても残るため、「自国の首都か」は `province.tag.capital` ではなく
//! `realm.capital == province` で判定する。
//!
//! # 臨時首都 ([`World::temporary_capital`])
//! 陣営が本来の首都を**直接支配していない**間だけある。候補は、その陣営が所有 ([`World::province_owner`])
//! かつ直接支配している陸地で、`victory_points` の最大 (同点は州 ID の小さい方)。候補が無ければ無い。
//! 支配・所有が変わるたびに全陣営を決定論的に計算し直す (候補の中で最大のものを毎回選ぶので、
//! より VP の高い自領を取り返せばそちらへ移る)。本来の首都を取り返すと消える。
//!
//! 計算し直すのは、支配・所有が変わりうるイベント (`ProvinceControllerChanged` / `ProvinceOwnerChanged` (M5b) /
//! `StateOwnerChanged` / `RealmAnnexed`) が出たとき。tick の処理・日次処理・コマンドの適用・`on_actions` の各世代の後で、
//! `on_actions` を走らせる前に行う ([`World::dispatch_on_actions`])。変わった陣営ごとに (ID 昇順)
//! [`WorldEvent::TemporaryCapitalChanged`] を出す。ロード時 (`on_startup` の前) にも計算するが、イベントは出さない。
//!
//! # 臨時首都の修正値
//! `modifiers.json` の `province_tags` の予約名 [`TEMPORARY_CAPITAL_KEY`] (`@temporary_capital`) に修正値の id を
//! 書くと、臨時首都を持つ陣営に寄与する (内訳の出典は [`crate::modifiers::ModifierSource::TemporaryCapital`])。
//! `rules.capital_tag` が無いシナリオで書くとロードの誤り。
//!
//! # 状態とセーブ
//! `capital_tag` があるときだけ `state_hash` に見出し `temporary_capitals` (件数、陣営 ID 昇順に陣営・州) を書く。
//! セーブ形式 v7 の `temporary_capitals` (無ければ書かない)。v6 のセーブは臨時首都なしとして読む
//! (v6 の時点で `capital_tag` を持つアセットは無いので、同じ `data_hash` なら常に正しい)。
//! 読んだ値は支配・所有から計算し直した値と一致しなければ拒否する。

use std::collections::{BTreeMap, BTreeSet};

use crate::types::{LoadError, ProvinceId, ProvinceKind, RealmId, WorldEvent};
use crate::world::World;

/// `victory_points` の上限。
pub const MAX_VICTORY_POINTS: u32 = 10_000;

/// `modifiers.json` の `province_tags` で臨時首都を表す予約名。
pub const TEMPORARY_CAPITAL_KEY: &str = "@temporary_capital";

/// ロード時: `rules.capital_tag` を解決し、各陣営の本来の首都を決め、臨時首都を (イベントなしで) 計算する。
pub(crate) fn install(world: &mut World) -> Result<(), LoadError> {
    world.capital_tag = None;
    world.original_capitals = vec![None; world.realms.len()];
    world.temporary_capitals.clear();
    let Some(tag) = world.scenario.rules.capital_tag.clone() else {
        return Ok(());
    };
    let Ok(t) = world.tag_names.binary_search(&tag) else {
        return Err(LoadError::InvalidRule {
            key: "capital_tag",
            value: tag,
            expected: "provinces.json の tags にある州タグ / must be a tag used in provinces.json",
        });
    };
    let t = t as u16;
    world.capital_tag = Some(t);
    for p in 1..world.provinces.len() {
        let id = ProvinceId(p as u16);
        if !world.province_tags.get(p).is_some_and(|tags| tags.contains(&t)) {
            continue;
        }
        let owner = world.province_owner(id);
        if owner.0 == 0 {
            continue;
        }
        if let Some(slot) = world.original_capitals.get_mut(usize::from(owner.0)) {
            if slot.is_none() {
                *slot = Some(id);
            }
        }
    }
    world.init_temporary_capitals();
    Ok(())
}

impl World {
    /// 州の勝利点 (`provinces.json` の `victory_points`。無ければ 0)。
    pub fn province_victory_points(&self, province: ProvinceId) -> u32 {
        self.province_vp.get(usize::from(province.0)).copied().unwrap_or(0)
    }

    /// 本来の首都を表す州タグ (`rules.capital_tag`。`None` = 首都の仕組みを使わない)。
    pub fn capital_tag(&self) -> Option<&str> {
        self.capital_tag.map(|t| self.tag_names[usize::from(t)].as_str())
    }

    /// `realm` の本来の首都 (ロード時に所有していた首都タグの州。占領されても変わらない)。
    pub fn original_capital(&self, realm: RealmId) -> Option<ProvinceId> {
        self.original_capitals.get(usize::from(realm.0)).copied().flatten()
    }

    /// `realm` の今の首都 (式の `realm.capital`)。首都の無い国・無所属・`capital_tag` の無いシナリオでは `None`。
    ///
    /// 遷都の仕組みが無い間は本来の首都と同じ。占領されていても臨時首都があっても変わらず、臨時首都は返さない。
    /// 遷都を入れるときはここだけを変え、式とシナリオのデータは書き換えずに済むようにする。
    pub fn capital(&self, realm: RealmId) -> Option<ProvinceId> {
        self.original_capital(realm)
    }

    /// 州 `province` を本来の首都とする陣営 (無ければ `None`)。
    pub fn original_capital_of(&self, province: ProvinceId) -> Option<RealmId> {
        self.original_capitals
            .iter()
            .position(|&c| c == Some(province))
            .map(|i| RealmId(i as u16))
    }

    /// `realm` の臨時首都 (本来の首都を直接支配していない間だけ。モジュール説明)。
    pub fn temporary_capital(&self, realm: RealmId) -> Option<ProvinceId> {
        self.temporary_capitals.get(&realm).copied()
    }

    /// 州 `province` を臨時首都とする陣営 (無ければ `None`)。
    pub fn temporary_capital_of(&self, province: ProvinceId) -> Option<RealmId> {
        self.temporary_capitals
            .iter()
            .find(|&(_, &p)| p == province)
            .map(|(&r, _)| r)
    }

    /// すべての臨時首都 (陣営 ID 昇順)。
    pub fn temporary_capitals(&self) -> &BTreeMap<RealmId, ProvinceId> {
        &self.temporary_capitals
    }

    /// いまの支配・所有から決まる臨時首都 (モジュール説明の規則)。
    pub(crate) fn compute_temporary_capitals(&self) -> BTreeMap<RealmId, ProvinceId> {
        let mut out = BTreeMap::new();
        if self.capital_tag.is_none() {
            return out;
        }
        let need: Vec<RealmId> = self
            .original_capitals
            .iter()
            .enumerate()
            .filter_map(|(r, c)| {
                let r = RealmId(r as u16);
                let c = (*c)?;
                (self.province(c).and_then(|p| p.controller) != Some(r)).then_some(r)
            })
            .collect();
        if need.is_empty() {
            return out;
        }
        // 陣営ごとの最良の候補 (VP 最大、同点は ID の小さい方 = 先に見たもの)。
        let mut best: BTreeMap<RealmId, (u32, ProvinceId)> = BTreeMap::new();
        for p in self.provinces.iter().skip(1) {
            let Some(c) = p.controller else { continue };
            if p.kind != ProvinceKind::Land || need.binary_search(&c).is_err() {
                continue;
            }
            if self.province_owner(p.id) != c {
                continue;
            }
            let vp = self.province_victory_points(p.id);
            let slot = best.entry(c).or_insert((vp, p.id));
            if vp > slot.0 {
                *slot = (vp, p.id);
            }
        }
        for (r, (_, p)) in best {
            out.insert(r, p);
        }
        out
    }

    /// ロード時: 臨時首都をイベントなしで計算する。
    pub(crate) fn init_temporary_capitals(&mut self) {
        self.temporary_capitals = self.compute_temporary_capitals();
    }

    /// `events[start..]` に支配・所有が変わりうるイベントがあれば臨時首都を計算し直し、変わった陣営ごとに
    /// (ID 昇順) [`WorldEvent::TemporaryCapitalChanged`] を足す。
    pub(crate) fn refresh_temporary_capitals(&mut self, events: &mut Vec<WorldEvent>, start: usize) {
        if self.capital_tag.is_none() {
            return;
        }
        let triggered = events.get(start..).is_some_and(|tail| {
            tail.iter().any(|e| {
                matches!(
                    e,
                    WorldEvent::ProvinceControllerChanged { .. }
                        | WorldEvent::ProvinceOwnerChanged { .. }
                        | WorldEvent::StateOwnerChanged { .. }
                        | WorldEvent::RealmAnnexed { .. }
                )
            })
        });
        if !triggered {
            return;
        }
        let next = self.compute_temporary_capitals();
        if next == self.temporary_capitals {
            return;
        }
        let realms: BTreeSet<RealmId> =
            self.temporary_capitals.keys().chain(next.keys()).copied().collect();
        for realm in realms {
            let (from, to) = (self.temporary_capitals.get(&realm).copied(), next.get(&realm).copied());
            if from != to {
                events.push(WorldEvent::TemporaryCapitalChanged { realm, from, to });
            }
        }
        self.temporary_capitals = next;
    }

    /// `state_hash` に書く節 (`capital_tag` があるときだけ呼ばれる)。
    pub(crate) fn temporary_capitals_hash_bytes(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.temporary_capitals.len() as u64).to_le_bytes());
        for (r, p) in &self.temporary_capitals {
            out.extend_from_slice(&r.0.to_le_bytes());
            out.extend_from_slice(&p.0.to_le_bytes());
        }
    }
}

#[cfg(test)]
#[path = "capitals_tests.rs"]
mod tests;
