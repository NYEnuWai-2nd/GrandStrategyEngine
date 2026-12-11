//! `validate` サブコマンド: マップ自動バリデータ。
//!
//! `load_from_dir_with_warnings` のエラー・警告をそのまま報告したうえで、ロードだけでは
//! 検出されない編集ミスを警告として追加する。警告は終了コードに影響しない (エラーのみ終了コード 1)。
//!
//! 追加チェック:
//! - 陸プロヴィンスに隣接する陸プロヴィンスが無い (孤立)。
//! - 陸地の連結成分が 2 個以上 (海峡を含む既存 [`AdjacencyGraph`] に従う)。
//! - 所有ステートを 1 つも持たない Realm。
//! - 定義されているがマップ画像に出現しないプロヴィンス。
//!
//! 「画像にあるが定義に無い色」はローダーが [`LoadError::UnknownMapColor`] で拒否するため、
//! ここでは重複チェックしない (ロードエラーとして報告される)。
//!
//! [`AdjacencyGraph`]: gsg_core::AdjacencyGraph
//! [`LoadError::UnknownMapColor`]: gsg_core::LoadError::UnknownMapColor

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::Path;

use gsg_core::{load_from_dir_with_warnings, ProvinceId, ProvinceKind, World};
use serde::Serialize;

use crate::args::ValidateArgs;
use crate::runner::{exit_code, CliOutput};

/// ローダーが返した警告 (旧 `countries.json` など) をそのまま運ぶ種別。
pub const KIND_LOAD_WARNING: &str = "load_warning";
/// 隣接する陸プロヴィンスが無い陸プロヴィンス。
pub const KIND_ISOLATED_LAND: &str = "isolated_land";
/// 陸地の連結成分が複数ある。
pub const KIND_LAND_COMPONENTS: &str = "land_components";
/// 所有ステートを 1 つも持たない Realm。
pub const KIND_REALM_WITHOUT_STATES: &str = "realm_without_states";
/// 定義はあるがマップ画像に出現しないプロヴィンス。
pub const KIND_PROVINCE_NOT_IN_MAP: &str = "province_not_in_map";

/// 1 件の警告。`province` はプロヴィンス単位の警告だけに付く。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WarningEntry {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub province: Option<u16>,
    pub message: String,
}

/// マップの集計値 (`ProvinceId(0)` / `StateId(0)` / `RealmId(0)` の予約エントリは除く)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidateStats {
    pub provinces: usize,
    pub land: usize,
    pub sea: usize,
    pub lake: usize,
    pub impassable: usize,
    pub states: usize,
    pub realms: usize,
    pub land_components: usize,
}

#[derive(Debug, Serialize)]
struct ValidateReport {
    ok: bool,
    errors: Vec<String>,
    warnings: Vec<WarningEntry>,
    stats: ValidateStats,
}

fn is_land(world: &World, id: u16) -> bool {
    matches!(world.provinces.get(usize::from(id)), Some(p) if p.kind == ProvinceKind::Land)
}

/// 隣接グラフ (`adjacencies.json` の海峡・運河を含む) を辿り、陸プロヴィンス同士の
/// 連結成分の代表 (各成分の最小 ID) を ID 昇順で返す。
///
/// `ProvinceId` 昇順に開始点を走査するので、開始点は必ずその成分の最小 ID になる。
/// `HashMap` の反復順には依存しない。
fn land_components(world: &World) -> Vec<u16> {
    let n = world.provinces.len();
    let mut visited = vec![false; n];
    let mut reps = Vec::new();
    let mut queue = VecDeque::new();

    for start in 1..n {
        if visited[start] || world.provinces[start].kind != ProvinceKind::Land {
            continue;
        }
        visited[start] = true;
        queue.push_back(start as u16);
        reps.push(start as u16);
        while let Some(current) = queue.pop_front() {
            for edge in world.adjacency().neighbors(ProvinceId(current)) {
                let to = usize::from(edge.to.0);
                // CSR の各頂点スライスは `to` 昇順なので探索順も決定論的。
                if to < n && !visited[to] && world.provinces[to].kind == ProvinceKind::Land {
                    visited[to] = true;
                    queue.push_back(edge.to.0);
                }
            }
        }
    }
    reps
}

fn count_kinds(world: &World, land_components: usize) -> ValidateStats {
    let mut stats = ValidateStats {
        land_components,
        ..ValidateStats::default()
    };
    for province in world.provinces.iter().skip(1) {
        stats.provinces += 1;
        match province.kind {
            ProvinceKind::Land => stats.land += 1,
            ProvinceKind::Sea => stats.sea += 1,
            ProvinceKind::Lake => stats.lake += 1,
            ProvinceKind::Impassable => stats.impassable += 1,
        }
    }
    stats.states = world.states.len().saturating_sub(1);
    stats.realms = world.realms.len().saturating_sub(1);
    stats
}

/// ロード済み `World` に対して追加チェックを行い、警告と stats を返す。
fn analyze(world: &World, load_warnings: &[String]) -> (Vec<WarningEntry>, ValidateStats) {
    let mut warnings: Vec<WarningEntry> = load_warnings
        .iter()
        .map(|message| WarningEntry {
            kind: KIND_LOAD_WARNING,
            province: None,
            message: message.clone(),
        })
        .collect();

    // --- 孤立した陸プロヴィンス ---
    for id in 1..world.provinces.len() {
        let province = &world.provinces[id];
        if province.kind != ProvinceKind::Land {
            continue;
        }
        let has_land_neighbor = world
            .adjacency()
            .neighbors(province.id)
            .iter()
            .any(|edge| is_land(world, edge.to.0));
        if !has_land_neighbor {
            warnings.push(WarningEntry {
                kind: KIND_ISOLATED_LAND,
                province: Some(province.id.0),
                message: format!(
                    "陸プロヴィンス {} (`{}`) に隣接する陸プロヴィンスがありません (孤立)",
                    province.id.0, province.name
                ),
            });
        }
    }

    // --- 陸地の連結成分 ---
    let reps = land_components(world);
    if reps.len() >= 2 {
        let list = reps
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        warnings.push(WarningEntry {
            kind: KIND_LAND_COMPONENTS,
            province: None,
            message: format!(
                "陸地の連結成分が {} 個あります。代表プロヴィンス (各成分の最小 ID): {list}",
                reps.len()
            ),
        });
    }

    // --- 所有ステートを持たない Realm ---
    let mut owns_state = vec![false; world.realms.len()];
    for state in world.states.iter().skip(1) {
        if let Some(slot) = owns_state.get_mut(usize::from(state.owner.0)) {
            *slot = true;
        }
    }
    for realm in world.realms.iter().skip(1) {
        let owned = owns_state
            .get(usize::from(realm.id.0))
            .copied()
            .unwrap_or(false);
        if !owned {
            warnings.push(WarningEntry {
                kind: KIND_REALM_WITHOUT_STATES,
                province: None,
                message: format!(
                    "Realm `{}` (id {}, {}) は所有ステートを 1 つも持ちません",
                    realm.tag, realm.id.0, realm.name
                ),
            });
        }
    }

    // --- マップ画像に出現しないプロヴィンス ---
    let mut appears = vec![false; world.provinces.len()];
    for &id in &world.id_grid {
        if let Some(slot) = appears.get_mut(usize::from(id)) {
            *slot = true;
        }
    }
    for (id, appears_in_map) in appears.iter().enumerate().skip(1) {
        if !appears_in_map {
            let province = &world.provinces[id];
            warnings.push(WarningEntry {
                kind: KIND_PROVINCE_NOT_IN_MAP,
                province: Some(province.id.0),
                message: format!(
                    "プロヴィンス {} (`{}`, {}) はマップ画像に出現しません",
                    province.id.0,
                    province.name,
                    province.kind.as_str()
                ),
            });
        }
    }

    let stats = count_kinds(world, reps.len());
    (warnings, stats)
}

fn format_human(report: &ValidateReport) -> String {
    let mut out = String::new();
    let s = &report.stats;
    let _ = writeln!(
        out,
        "{}: provinces={} (land={}, sea={}, lake={}, impassable={}), states={}, realms={}, land_components={}",
        if report.ok { "OK" } else { "ERROR" },
        s.provinces,
        s.land,
        s.sea,
        s.lake,
        s.impassable,
        s.states,
        s.realms,
        s.land_components
    );
    for error in &report.errors {
        let _ = writeln!(out, "  ERROR: {error}");
    }
    let _ = writeln!(out, "warnings: {}", report.warnings.len());
    for warning in &report.warnings {
        match warning.province {
            Some(id) => {
                let _ = writeln!(
                    out,
                    "  [{}] province {}: {}",
                    warning.kind, id, warning.message
                );
            }
            None => {
                let _ = writeln!(out, "  [{}] {}", warning.kind, warning.message);
            }
        }
    }
    out.trim_end().to_string()
}

pub fn execute_validate(args: &ValidateArgs, assets_dir: &Path) -> CliOutput {
    let (world, load_warnings) = match load_from_dir_with_warnings(assets_dir) {
        Ok(loaded) => loaded,
        Err(error) => {
            let message = format!("アセット読み込み失敗: {error}");
            if !args.json {
                return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, message);
            }
            let report = ValidateReport {
                ok: false,
                errors: vec![message],
                warnings: Vec::new(),
                stats: ValidateStats::default(),
            };
            return CliOutput {
                exit_code: exit_code::ARG_OR_LOAD_ERROR,
                stdout: Some(
                    serde_json::to_string_pretty(&report)
                        .expect("ValidateReport は常に JSON 化できる"),
                ),
                stderr: None,
            };
        }
    };

    let (warnings, stats) = analyze(&world, &load_warnings);
    let report = ValidateReport {
        ok: true,
        errors: Vec::new(),
        warnings,
        stats,
    };
    let stdout = if args.json {
        serde_json::to_string_pretty(&report).expect("ValidateReport は常に JSON 化できる")
    } else {
        format_human(&report)
    };
    CliOutput::ok(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warning_entry_omits_absent_province_in_json() {
        let entry = WarningEntry {
            kind: KIND_LAND_COMPONENTS,
            province: None,
            message: "x".into(),
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert!(!json.contains("province"), "{json}");

        let entry = WarningEntry {
            kind: KIND_ISOLATED_LAND,
            province: Some(7),
            message: "y".into(),
        };
        let json: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&entry).unwrap()).unwrap();
        assert_eq!(json["province"], 7);
        assert_eq!(json["kind"], "isolated_land");
    }

    #[test]
    fn stats_default_is_zero() {
        let stats = ValidateStats::default();
        assert_eq!(stats.provinces, 0);
        assert_eq!(stats.land_components, 0);
    }
}
