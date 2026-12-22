//! M5a: スクリプトの構造化診断 (効果・trigger の失敗と `on_actions` の発火)。
//!
//! `gsg-core` は I/O をしない。`World` が診断を貯め ([`World::take_diagnostics`] で取り出す)、
//! `gsg-cli` (`run --diagnostics` / `observe --diagnostics`) と `gsg-mcp` (`simulate` の `diagnostics`) が
//! JSON Lines にして出す。種類と出どころごとの件数 ([`World::diagnostic_counts`]) は取り出しても残る。
//!
//! 診断はデバッグ用の記録で、`state_hash` にもセーブにも入らない (記録の有無でシミュレーションは
//! 変わらない)。ロード時の `on_startup` の分も残る。1 つの `World` に貯める件数には上限
//! ([`MAX_DIAGNOSTIC_ENTRIES`]) があり、超えた分は件数だけ数える ([`World::diagnostics_dropped`])。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::types::{ProvinceId, RealmId};
use crate::world::World;

/// 取り出さずに貯めておける診断の件数の上限。
pub const MAX_DIAGNOSTIC_ENTRIES: usize = 10_000;

/// 診断の種類。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticKind {
    /// `on_actions` の効果の列を実行した (`source` は `on_startup` などの名前)。
    OnAction,
    /// 効果・trigger の 1 つが失敗して飛ばした (`WorldEvent::ScriptEffectFailed` と同じもの)。
    EffectFailed,
}

impl DiagnosticKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            DiagnosticKind::OnAction => "on_action",
            DiagnosticKind::EffectFailed => "effect_failed",
        }
    }
}

/// 診断 1 件 (JSON Lines の 1 行)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScriptDiagnostic {
    pub tick: u64,
    pub day: u64,
    pub kind: DiagnosticKind,
    /// 陣営の国タグ。
    pub realm: String,
    /// `on_province_controller_changed` の州。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub province: Option<u16>,
    /// 出どころ (`on_monthly`、`decision <id>`、`event <id> option <n>` など)。
    pub source: String,
    /// 失敗の理由。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 診断の貯め場所。
#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    entries: Vec<ScriptDiagnostic>,
    /// `"<種類>:<出どころ>"` → 件数。
    counts: BTreeMap<String, u64>,
    dropped: u64,
    /// M7c-2: 数値・修正値・変数の評価の失敗を最後に知らせた日 (出どころごと)。
    reported: BTreeMap<String, u64>,
}

impl Diagnostics {
    /// `source` の失敗を `day` に知らせるのが初めてか (初めてなら、知らせたことにする)。
    pub(crate) fn first_today(&mut self, source: &str, day: u64) -> bool {
        self.reported.insert(source.to_string(), day) != Some(day)
    }

    /// 別の時点のセーブを読んだとき: 知らせた日の記録を捨てる。
    pub(crate) fn forget_reported(&mut self) {
        self.reported.clear();
    }
}

impl World {
    pub(crate) fn record_diagnostic(
        &mut self,
        kind: DiagnosticKind,
        realm: RealmId,
        province: Option<ProvinceId>,
        source: &str,
        reason: Option<&str>,
    ) {
        let tag = self
            .realm(realm)
            .map_or_else(|| realm.0.to_string(), |r| r.tag.clone());
        let (tick, day) = (self.clock.tick, self.clock.day_index());
        let d = &mut self.diagnostics;
        *d.counts
            .entry(format!("{}:{source}", kind.as_str()))
            .or_insert(0) += 1;
        if d.entries.len() >= MAX_DIAGNOSTIC_ENTRIES {
            d.dropped += 1;
            return;
        }
        d.entries.push(ScriptDiagnostic {
            tick,
            day,
            kind,
            realm: tag,
            province: province.map(|p| p.0),
            source: source.to_string(),
            reason: reason.map(str::to_string),
        });
    }

    /// 貯まっている診断 (古い順)。
    pub fn diagnostics(&self) -> &[ScriptDiagnostic] {
        &self.diagnostics.entries
    }

    /// 貯まっている診断を取り出す (件数の集計は残る)。
    pub fn take_diagnostics(&mut self) -> Vec<ScriptDiagnostic> {
        std::mem::take(&mut self.diagnostics.entries)
    }

    /// 種類と出どころごとの件数 (`"on_action:on_monthly"`・`"effect_failed:decision x"` など)。
    pub fn diagnostic_counts(&self) -> &BTreeMap<String, u64> {
        &self.diagnostics.counts
    }

    /// 上限を超えて捨てた診断の件数。
    pub fn diagnostics_dropped(&self) -> u64 {
        self.diagnostics.dropped
    }
}
