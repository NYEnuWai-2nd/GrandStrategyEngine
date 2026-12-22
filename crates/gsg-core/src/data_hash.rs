//! 正規化データハッシュ (FNV-1a 64bit)。
//!
//! ロード後のコア構造体から決定論的にハッシュを計算する。JSON の生バイトは使わないので、
//! 空白・改行コード (CRLF/LF)・キー順の違いでは値が変わらない。
//! `HashMap` (`tag_to_realm` / `rgb_to_province`) は反復しない — タグや RGB は
//! `realms` / `provinces` の Vec 側から読むので、ハッシュ順序は常にファイル由来の Vec 順。
//!
//! 対象: `realms` / `states` / `provinces` / `scenario` / 隣接グラフ / `id_grid` と
//! マップ寸法・`sea_rgb`・wrap 設定。`units.json` の初期配置と `scenario.json` の
//! `rules.*` (M3c の戦闘ルールと `units.json` の `strength`、M4a の資源・勝敗ルールと `realms.json` の
//! `stockpile`・既定値以外の `labels.resource` を含む) は指定されているときだけ末尾に書く (無いアセットのハッシュは M3a と同じ)。
//! 対象外: `lookup_dirty` / `id_texture_dirty` / `clock.tick` (表示・進行状態) と `scenario.display`
//! (表示名・バージョン・区分・海の色。変えただけで既存のセーブとリプレイが読めなくなるのを防ぐ。[`compute_state`] にも入れない)。
//!
//! **Province のフィールドを増やすときは [`hash_province`] だけを直せばよい**
//! (Step 3 の `kind` 追加など)。
//!
//! 同じ FNV-1a で動的状態ハッシュ [`compute_state`] (`World::state_hash`) も計算する。
//! `data_hash` は静的データ、`state_hash` は毎 tick 変わりうる状態で、対象は重ならない。
//! `scenario.seed` / PRNG 状態は `data_hash` に含めない (実行パラメータ・動的状態)。

use crate::adjacency::AdjacencyGraph;
use crate::scenario::Scenario;
use crate::types::{Province, Realm, State};
use crate::world::World;

/// FNV-1a 64bit。外部クレートを使わず、プラットフォーム非依存。
struct Fnv1a(u64);

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

impl Fnv1a {
    fn new() -> Self {
        Self(FNV_OFFSET_BASIS)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(FNV_PRIME);
        }
    }

    fn u8(&mut self, value: u8) {
        self.write(&[value]);
    }

    fn bool(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    fn u16(&mut self, value: u16) {
        self.write(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.write(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.write(&value.to_le_bytes());
    }

    fn i32(&mut self, value: i32) {
        self.write(&value.to_le_bytes());
    }

    fn i64(&mut self, value: i64) {
        self.write(&value.to_le_bytes());
    }

    /// 長さを先に書くので、連結の区切りが曖昧にならない。
    fn string(&mut self, value: &str) {
        self.u64(value.len() as u64);
        self.write(value.as_bytes());
    }

    fn strings(&mut self, values: &[String]) {
        self.u64(values.len() as u64);
        for value in values {
            self.string(value);
        }
    }
}

fn hash_realm(h: &mut Fnv1a, realm: &Realm) {
    h.u16(realm.id.0);
    h.string(&realm.tag);
    h.string(&realm.name);
    h.write(&realm.color);
    match realm.parent {
        Some(parent) => {
            h.u8(1);
            h.u16(parent.0);
        }
        None => h.u8(0),
    }
}

fn hash_state(h: &mut Fnv1a, state: &State) {
    h.u16(state.id.0);
    h.string(&state.name);
    h.u16(state.owner.0);
    h.write(&state.color);
    h.u64(state.provinces.len() as u64);
    for province in &state.provinces {
        h.u16(province.0);
    }
}

/// Province のハッシュ対象フィールドを列挙する唯一の関数。
/// **フィールド追加時はここだけを更新する** (Step 3 の `kind` など)。
fn hash_province(h: &mut Fnv1a, province: &Province) {
    h.u16(province.id.0);
    h.string(&province.name);
    h.write(&province.rgb);
    h.u8(match province.kind {
        crate::types::ProvinceKind::Land => 0,
        crate::types::ProvinceKind::Sea => 1,
        crate::types::ProvinceKind::Lake => 2,
        crate::types::ProvinceKind::Impassable => 3,
    });
    match province.state_id {
        Some(sid) => {
            h.u8(1);
            h.u16(sid.0);
        }
        None => h.u8(0),
    }
    match province.controller {
        Some(ctl) => {
            h.u8(1);
            h.u16(ctl.0);
        }
        None => h.u8(0),
    }
}

fn hash_scenario(h: &mut Fnv1a, scenario: &Scenario) {
    h.i32(scenario.start.year);
    h.u8(scenario.start.month);
    h.u8(scenario.start.day);
    h.u8(scenario.start.hour);
    h.u8(match scenario.tick_unit {
        crate::clock::TickUnit::Hour => 0,
        crate::clock::TickUnit::Day => 1,
    });
    h.u64(scenario.calendar.month_days().len() as u64);
    for &days in scenario.calendar.month_days() {
        h.u16(days);
    }
    match &scenario.month_names {
        Some(names) => {
            h.u8(1);
            h.strings(names);
        }
        None => h.u8(0),
    }
    h.string(&scenario.labels.realm);
    h.string(&scenario.labels.state);
    h.string(&scenario.labels.province);
}

/// 隣接グラフ。CSR は `(from, to)` 昇順に正規化済みなので反復は決定的。
/// 浮動小数の重心は環境差を避けるため含めない (整数のエッジとコストで入力差は捉えられる)。
fn hash_adjacency(h: &mut Fnv1a, graph: &AdjacencyGraph) {
    h.u64(graph.num_provinces() as u64);
    h.bool(graph.wrap_x);
    h.bool(graph.wrap_y);
    h.u64(graph.offsets.len() as u64);
    for &offset in &graph.offsets {
        h.u32(offset);
    }
    h.u64(graph.edges.len() as u64);
    for edge in &graph.edges {
        h.u16(edge.to.0);
        h.u8(edge.kind as u8);
        h.u32(edge.cost);
    }
    if !graph.through_entries().is_empty() {
        h.u8(1);
        h.u64(graph.through_entries().len() as u64);
        for &(a, b, t) in graph.through_entries() {
            h.u16(a.0);
            h.u16(b.0);
            h.u16(t.0);
        }
    }
    if !graph.blocked_entries().is_empty() {
        h.u8(2);
        h.u64(graph.blocked_entries().len() as u64);
        for &(a, b) in graph.blocked_entries() {
            h.u16(a.0);
            h.u16(b.0);
        }
    }
}

/// `World::data_hash` の実体。
pub(crate) fn compute(world: &World) -> u64 {
    let mut h = Fnv1a::new();
    // ハッシュ対象のバージョン。構造を変えたら更新する。
    h.string("gsg-core/data-hash/v1");

    h.u32(world.map_width);
    h.u32(world.map_height);
    h.write(&world.sea_rgb);
    h.bool(world.wrap_x);
    h.bool(world.wrap_y);

    h.u64(world.realms.len() as u64);
    for realm in &world.realms {
        hash_realm(&mut h, realm);
    }

    h.u64(world.states.len() as u64);
    for state in &world.states {
        hash_state(&mut h, state);
    }

    h.u64(world.provinces.len() as u64);
    for province in &world.provinces {
        hash_province(&mut h, province);
    }

    hash_scenario(&mut h, &world.scenario);
    hash_adjacency(&mut h, &world.adjacency);

    h.u64(world.id_grid.len() as u64);
    for &id in &world.id_grid {
        h.u16(id);
    }

    // M3b: `units.json` と `scenario.json` の `rules` は「あるときだけ」書く
    // (どちらも無い既存アセットの data_hash を変えないため)。
    if let Some(units) = &world.initial_units {
        h.string("units");
        h.u64(units.len() as u64);
        for unit in units {
            h.u16(unit.owner.0);
            h.u16(unit.province.0);
        }
    }
    if let Some(speed) = world.scenario.rules.unit_speed {
        h.string("rules.unit_speed");
        h.i64(speed.raw());
    }
    // M3c: `units.json` の `strength` と戦闘ルールも、指定があるときだけ書く。
    if let Some(units) = &world.initial_units {
        if units.iter().any(|u| u.strength.is_some()) {
            h.string("units.strength");
            h.u64(units.len() as u64);
            for unit in units {
                match unit.strength {
                    Some(s) => {
                        h.u8(1);
                        h.i64(s.raw());
                    }
                    None => h.u8(0),
                }
            }
        }
    }
    let rules = &world.scenario.rules;
    for (key, value) in [
        ("rules.unit_max_strength", rules.unit_max_strength),
        ("rules.combat_damage_rate", rules.combat_damage_rate),
        ("rules.defender_bonus", rules.defender_bonus),
        ("rules.retreat_threshold", rules.retreat_threshold),
        ("rules.recovery_per_day", rules.recovery_per_day),
    ] {
        if let Some(v) = value {
            h.string(key);
            h.i64(v.raw());
        }
    }
    if let Some(v) = rules.combat_spread_permille {
        h.string("rules.combat_spread_permille");
        h.u32(v);
    }

    // M4a: 資源・勝敗のルール、`realms.json` の `stockpile`、`labels.resource` も指定があるときだけ書く
    // (どれも無い既存アセットの data_hash を変えないため。`labels.resource` は既定値と違うときだけ)。
    for (key, value) in [
        ("rules.initial_stockpile", rules.initial_stockpile),
        ("rules.max_stockpile", rules.max_stockpile),
        ("rules.base_daily_income", rules.base_daily_income),
        ("rules.province_daily_income", rules.province_daily_income),
        ("rules.reinforce_cost_per_strength", rules.reinforce_cost_per_strength),
        ("rules.recruit_cost", rules.recruit_cost),
        ("rules.recruit_initial_strength", rules.recruit_initial_strength),
        ("rules.victory_land_ratio", rules.victory_land_ratio),
    ] {
        if let Some(v) = value {
            h.string(key);
            h.i64(v.raw());
        }
    }
    if let Some(v) = rules.max_days {
        h.string("rules.max_days");
        h.u32(v);
    }
    if let Some(v) = rules.recruit_in_occupied {
        h.string("rules.recruit_in_occupied");
        h.u8(u8::from(v));
    }
    if world.initial_stockpiles.iter().any(Option::is_some) {
        h.string("realms.stockpile");
        h.u64(world.initial_stockpiles.len() as u64);
        for value in &world.initial_stockpiles {
            match value {
                Some(v) => {
                    h.u8(1);
                    h.i64(v.raw());
                }
                None => h.u8(0),
            }
        }
    }
    if world.scenario.labels.resource != crate::scenario::DEFAULT_RESOURCE_LABEL {
        h.string("labels.resource");
        h.string(&world.scenario.labels.resource);
    }

    // M4a Step 4: AI の調整値と `realms.json` の `"ai": true` も指定があるときだけ書く。
    if let Some(v) = rules.ai_declare_war {
        h.string("rules.ai_declare_war");
        h.u8(u8::from(v));
    }
    for (key, value) in [
        ("rules.ai_war_strength_ratio", rules.ai_war_strength_ratio),
        ("rules.ai_attack_ratio", rules.ai_attack_ratio),
        ("rules.ai_reserve_stockpile", rules.ai_reserve_stockpile),
    ] {
        if let Some(v) = value {
            h.string(key);
            h.i64(v.raw());
        }
    }
    if world.initial_ai.iter().any(|&ai| ai) {
        h.string("realms.ai");
        h.u64(world.initial_ai.len() as u64);
        for &ai in &world.initial_ai {
            h.u8(u8::from(ai));
        }
    }
    // M4b-1: AI プロファイルの定義と割り当ても指定があるときだけ。
    if !world.scenario.ai_profiles.is_empty() {
        h.string("ai_profiles");
        let bytes = crate::ai_profile::canonical_bytes(&world.scenario.ai_profiles);
        h.u64(bytes.len() as u64);
        h.write(&bytes);
    }
    if world.realm_ai_profiles.iter().any(Option::is_some) {
        h.string("realms.ai_profile");
        h.u64(world.realm_ai_profiles.len() as u64);
        for profile in &world.realm_ai_profiles {
            match profile {
                Some(name) => {
                    h.u8(1);
                    h.string(name);
                }
                None => h.u8(0),
            }
        }
    }
    // M4b-1: `variables.json` があるときだけ (無いアセットのハッシュは変えない)。
    if world.script.present {
        h.string("variables");
        let bytes = world.script.canonical_bytes();
        h.u64(bytes.len() as u64);
        h.write(&bytes);
    }
    // M4d: 部隊の種類・地形・資源と、土地の地形・産出・初期配置の種類・Realm の他の資源の初期値。
    // どれも指定があるときだけ書く (M4d のデータを使わないアセットのハッシュを変えない)。
    if let Some(bytes) = world.catalog.canonical_bytes() {
        h.string("catalog");
        h.u64(bytes.len() as u64);
        h.write(&bytes);
    }
    // M4b-2: `events.json` があるときだけ。
    if world.scripted.present {
        h.string("events");
        h.u64(world.scripted.canonical.len() as u64);
        h.write(&world.scripted.canonical);
    }
    if world.province_terrain.iter().any(Option::is_some) {
        h.string("provinces.terrain");
        h.u64(world.province_terrain.len() as u64);
        for t in &world.province_terrain {
            opt_id(&mut h, t.map(|t| t.0));
        }
    }
    if world.province_production.iter().any(|v| !v.is_empty()) {
        h.string("provinces.production");
        h.u64(world.province_production.len() as u64);
        for list in &world.province_production {
            h.u64(list.len() as u64);
            for &(r, v) in list {
                h.u16(r.0);
                h.i64(v.raw());
            }
        }
    }
    if let Some(units) = &world.initial_units {
        if units.iter().any(|u| u.unit_type.0 != 0) {
            h.string("units.type");
            h.u64(units.len() as u64);
            for unit in units {
                h.u16(unit.unit_type.0);
            }
        }
    }
    if world.initial_extra_stockpiles.iter().flatten().any(Option::is_some) {
        h.string("realms.stockpile.resources");
        h.u64(world.initial_extra_stockpiles.len() as u64);
        for row in &world.initial_extra_stockpiles {
            h.u64(row.len() as u64);
            for v in row {
                match v {
                    Some(v) => {
                        h.u8(1);
                        h.i64(v.raw());
                    }
                    None => h.u8(0),
                }
            }
        }
    }
    // M5a: 州タグと `modifiers.json` も、あるときだけ書く (使わないアセットのハッシュを変えない)。
    if world.province_tags.iter().any(|t| !t.is_empty()) {
        h.string("provinces.tags");
        h.u64(world.province_tags.len() as u64);
        for tags in &world.province_tags {
            h.u64(tags.len() as u64);
            for &t in tags {
                h.string(&world.tag_names[usize::from(t)]);
            }
        }
    }
    if world.modifiers.present {
        h.string("modifiers");
        h.u64(world.modifiers.canonical.len() as u64);
        h.write(&world.modifiers.canonical);
    }
    // M7d-1: `projects.json` があるときだけ。
    if world.projects.present {
        h.string("projects");
        h.u64(world.projects.canonical.len() as u64);
        h.write(&world.projects.canonical);
    }
    // M7d-2: `buildings.json` があるときだけ。
    if world.buildings.present {
        h.string("buildings");
        h.u64(world.buildings.canonical.len() as u64);
        h.write(&world.buildings.canonical);
    }
    // M5a Step 4: 勝利点と首都のタグも、あるときだけ。
    if world.province_vp.iter().any(|&v| v != 0) {
        h.string("provinces.victory_points");
        h.u64(world.province_vp.len() as u64);
        for &v in &world.province_vp {
            h.u32(v);
        }
    }
    if let Some(tag) = &world.scenario.rules.capital_tag {
        h.string("rules.capital_tag");
        h.string(tag);
    }
    // M5b: 停戦の日数も、あるときだけ。
    if let Some(v) = world.scenario.rules.truce_days {
        h.string("rules.truce_days");
        h.u32(v);
    }
    // M5b Step 2: 講和の提案の期限も、あるときだけ。
    if let Some(v) = world.scenario.rules.peace_proposal_days {
        h.string("rules.peace_proposal_days");
        h.u32(v);
    }
    // M6: 外交の規則も、あるときだけ (全項目を固定の順に)。
    if let Some(d) = &world.scenario.rules.diplomacy {
        h.string("rules.diplomacy");
        h.u8(d.max_allies);
        h.u32(d.break_truce_days);
        h.u32(d.alliance_proposal_days);
        h.u32(d.reject_cooldown_days);
        h.i64(d.coalition_threshold.raw());
        h.i64(d.coalition_dissolve_ratio.raw());
    }
    // M5b: 県ごとの所有の上書き (動的。`states[].owner` と同じく `data_hash` にも書く。無ければ書かない)。
    if !world.owner_overrides.is_empty() {
        h.string("owner_overrides");
        h.u64(world.owner_overrides.len() as u64);
        for (p, r) in &world.owner_overrides {
            h.u16(p.0);
            h.u16(r.0);
        }
    }

    h.0
}

/// `World::state_hash` の対象のバージョン。**対象を増やしたら上げる** (M3b のユニットなど)。
///
/// v1: `clock.tick` / `rng.state()` / `states[].owner` / `provinces[].controller` / `realms[].parent`。
/// v2 (M3b): v1 に続けて `units` (ID 昇順に id・owner・location・movement の有無・path・
/// progress の raw `i64`) / `next_unit_id` / `wars` (昇順のペア) を追記。
/// v3 (M3c): v2 に続けて、各ユニット (ID 昇順) の id・`strength` の raw `i64`、`battles`
/// (ID 昇順に id・province・attackers・defenders・start_tick)、`next_battle_id` を追記。
/// v4 (M4a Step 3): v3 に続けて、各 Realm (ID 順、`realms` の件数ぶん) の資源 `stockpile` の raw `i64`、
/// 決着 `match_outcome` (有無・勝者 (有無と ID)・理由・tick) を追記。
/// v5 (M4a Step 4): v4 に続けて、AI 担当の Realm `ai_realms` (昇順の ID 列) と AI の目標の記憶
/// `ai_orders` (`UnitId` 昇順に unit・target・attack・battle (有無と ID)) を追記。
/// v6 (M4a Step 7): v5 に続けて、`RealmEliminated` を出し済みの陣営 `eliminated_realms` (昇順の ID 列) を追記。
/// v7 (M4b-1): v6 に続けて、カスタム変数の値 `variables` (件数、`(変数の添字, 持ち主)` 昇順に
/// 添字・持ち主・値の正規の並び) を追記。
///
/// M4d (版は 7 のまま): 部隊の種類が 2 つ以上あるときだけ `unit_types` (件数、ID 昇順に id・種類の添字)、
/// 資源が 2 種類以上あるときだけ `resources` (Realm ごとに既定以外の資源の raw `i64`) を、それぞれ
/// 見出しの文字列つきで追記する。どちらも無いシナリオのハッシュは M4b-1 と同じ。
///
/// M5a (版は 7 のまま): `modifiers.json` があるときだけ、見出し `modifiers` に続けて動的な修正値
/// (件数、`(陣営, 修正値の番号)` 昇順に陣営・番号・期限の日 (有無と値)・出典の文字列) を追記する。
/// 修正値を使わないシナリオのハッシュは M4 と同じ。
///
/// M5a Step 4 (版は 7 のまま): `rules.capital_tag` があるときだけ、見出し `temporary_capitals` に続けて
/// 臨時首都 (件数、陣営 ID 昇順に陣営・州) を追記する。`ai_war_jitter` を引いた後は、見出し `ai_war_jitter` に
/// 続けて揺らぎ (件数、`RealmId` 順の raw `i64`) を追記する (`ai_profiles` に `war_margin_jitter` が無ければ書かない)。
///
/// M5b Step 1 (版は 7 のまま): 県ごとの所有の上書きがあるときだけ見出し `owner_overrides` (件数、州 ID 昇順に
/// 州・所有者)、停戦があるときだけ見出し `truces` (件数、`(a, b)` 昇順に a・b・明ける日) を追記する。
/// 割譲講和・停戦を使わない軌跡のハッシュは M5a と同じ。
///
/// M5b Step 2 (版は 7 のまま): 戦争の開始日があるときだけ見出し `war_started` (件数、`(a, b)` 昇順に
/// a・b・開始日・戦線が最後に動いた日)、プレイヤーへの講和の提案があるときだけ見出し `peace_proposals` (件数、`(from, to)` 昇順に
/// from・to・条件 (白紙 0 / 割譲 1)・期限の日) を追記する。開始日は `ai_profiles` に `peace` があるシナリオだけ
/// 記録するので、講和の AI を使わない軌跡のハッシュは M5b Step 1 と同じ。
///
/// M6 (版は 7 のまま): 同盟があるときだけ見出し `alliances` (件数、`(a, b)` 昇順に a・b)、同盟の提案があるときだけ
/// `alliance_proposals` (件数、`(from, to)` 昇順に from・to・期限の日)、待ち期間があるときだけ `alliance_cooldowns`
/// (件数、`(a, b)` 昇順に a・b・明ける日)、包囲網があるときだけ `coalitions` (件数、標的の昇順に標的・加盟国の件数・
/// 加盟国の昇順の ID) を追記する。外交を使わない軌跡のハッシュは M5b Step 2 と同じ。
///
/// M7c-2 (版は 7 のまま): ステート・県の修正値か、日次に評価する式 (数値の基礎値・修正値の条件と強さ) が定義されて
/// いるときだけ、見出し `stats` に続けて、ステートと県の修正値 (件数、`(修正値の番号, 実体)` 昇順)、修正値の番号ごとの
/// 効いている実体と強さ、数値の番号ごとの基礎値を追記する。数値の合成結果は、他の対象から決まるので含めない。
///
/// M7d-1 (版は 7 のまま): `projects.json` があるときだけ、見出し `projects` に続けて、進行中のプロジェクト (件数、
/// `(陣営, プロジェクトの番号, 対象)` 昇順に陣営・番号・対象・進みの raw `i64`・始めた日) と、完了した回数 (件数、
/// `(陣営, プロジェクトの番号)` 昇順に陣営・番号・回数) を追記する。番号は id の昇順なので、定義の書き順では変わらない。
pub const STATE_HASH_VERSION: u32 = 7;

fn opt_id(h: &mut Fnv1a, id: Option<u16>) {
    match id {
        Some(id) => {
            h.u8(1);
            h.u16(id);
        }
        None => h.u8(0),
    }
}

/// `World::state_hash` の実体。対象は [`STATE_HASH_VERSION`] の説明を参照。
/// 各列は件数を先に書くので、要素数が変わっても区切りは曖昧にならない。
pub(crate) fn compute_state(world: &World) -> u64 {
    let mut h = Fnv1a::new();
    h.u32(STATE_HASH_VERSION);
    h.u64(world.clock.tick);
    for word in world.rng().state() {
        h.u64(word);
    }

    h.u64(world.states.len() as u64);
    for state in &world.states {
        h.u16(state.owner.0);
    }

    h.u64(world.provinces.len() as u64);
    for province in &world.provinces {
        opt_id(&mut h, province.controller.map(|c| c.0));
    }

    h.u64(world.realms.len() as u64);
    for realm in &world.realms {
        opt_id(&mut h, realm.parent.map(|p| p.0));
    }

    // v2: ユニット (ID 昇順)・採番カウンタ・戦争状態。
    h.u64(world.units().len() as u64);
    for unit in world.units() {
        h.u32(unit.id.0);
        h.u16(unit.owner.0);
        h.u16(unit.location.0);
        match &unit.movement {
            Some(mv) => {
                h.u8(1);
                h.u64(mv.path.len() as u64);
                for p in &mv.path {
                    h.u16(p.0);
                }
                h.i64(mv.progress.raw());
            }
            None => h.u8(0),
        }
    }
    h.u32(world.next_unit_id());
    h.u64(world.wars().len() as u64);
    for &(a, b) in world.wars() {
        h.u16(a.0);
        h.u16(b.0);
    }

    // v3: 兵力・戦闘・戦闘の採番カウンタ。
    h.u64(world.units().len() as u64);
    for unit in world.units() {
        h.u32(unit.id.0);
        h.i64(unit.strength.raw());
    }
    h.u64(world.battles().len() as u64);
    for battle in world.battles() {
        h.u32(battle.id.0);
        h.u16(battle.province.0);
        h.u64(battle.attackers.len() as u64);
        for u in &battle.attackers {
            h.u32(u.0);
        }
        h.u64(battle.defenders.len() as u64);
        for u in &battle.defenders {
            h.u32(u.0);
        }
        h.u64(battle.start_tick);
    }
    h.u32(world.next_battle_id());

    // v4: 資源・決着。
    h.u64(world.realms.len() as u64);
    for realm in &world.realms {
        h.i64(world.stockpile(realm.id).raw());
    }
    match world.match_outcome() {
        Some(outcome) => {
            h.u8(1);
            opt_id(&mut h, outcome.winner.map(|r| r.0));
            h.u8(match outcome.reason {
                crate::types::MatchEndReason::LandControl => 0,
                crate::types::MatchEndReason::Elimination => 1,
                crate::types::MatchEndReason::TimeLimit => 2,
            });
            h.u64(outcome.tick);
        }
        None => h.u8(0),
    }

    // v5: AI 担当と AI の目標の記憶。
    h.u64(world.ai_realms().len() as u64);
    for r in world.ai_realms() {
        h.u16(r.0);
    }
    h.u64(world.ai_orders().len() as u64);
    for (unit, order) in world.ai_orders() {
        h.u32(unit.0);
        h.u16(order.target.0);
        h.u8(u8::from(order.attack));
        match order.battle {
            Some(b) => {
                h.u8(1);
                h.u32(b.0);
            }
            None => h.u8(0),
        }
    }

    // v6: 脱落の印。
    h.u64(world.eliminated_realms().len() as u64);
    for r in world.eliminated_realms() {
        h.u16(r.0);
    }

    // v7: カスタム変数。
    h.u64(world.variables.len() as u64);
    let mut buf = Vec::new();
    for (&(var, key), value) in &world.variables {
        buf.clear();
        h.u32(var);
        key.encode(&mut buf);
        value.encode(&mut buf);
        h.u64(buf.len() as u64);
        h.write(&buf);
    }

    // M4d: 部隊の種類・他の資源 (該当があるときだけ)。
    if world.catalog.unit_types.len() > 1 {
        h.string("unit_types");
        h.u64(world.units().len() as u64);
        for unit in world.units() {
            h.u32(unit.id.0);
            h.u16(unit.unit_type.0);
        }
    }
    if world.catalog.resources.len() > 1 {
        h.string("resources");
        h.u64(world.realms.len() as u64);
        for realm in &world.realms {
            for k in 1..world.catalog.resources.len() {
                h.i64(world.stockpile_of(realm.id, crate::catalog::ResourceId(k as u16)).raw());
            }
        }
    }
    // M4b-2: イベント・ディシジョンの動的状態 (`events.json` があるときだけ)。
    if world.scripted.present {
        h.string("scripted");
        let mut buf = Vec::new();
        world.scripted_hash_bytes(&mut buf);
        h.u64(buf.len() as u64);
        h.write(&buf);
    }
    // M5a: 動的な修正値 (`modifiers.json` があるときだけ)。
    if world.modifiers.present {
        h.string("modifiers");
        let mut buf = Vec::new();
        world.modifiers_hash_bytes(&mut buf);
        h.u64(buf.len() as u64);
        h.write(&buf);
    }
    // M7c-2: ステートと県の修正値・日次に評価した値 (使う定義があるときだけ)。
    if world.modifiers.has_place_state() {
        h.string("stats");
        let mut buf = Vec::new();
        world.stats_hash_bytes(&mut buf);
        h.u64(buf.len() as u64);
        h.write(&buf);
    }
    // M7d-1: 進行中のプロジェクトと完了した回数 (`projects.json` があるときだけ)。
    if world.projects.present {
        h.string("projects");
        let mut buf = Vec::new();
        world.projects_hash_bytes(&mut buf);
        h.u64(buf.len() as u64);
        h.write(&buf);
    }
    // M7d-2: 施設のレベル (`buildings.json` があるときだけ)。
    if world.buildings.present {
        h.string("buildings");
        let mut buf = Vec::new();
        world.buildings_hash_bytes(&mut buf);
        h.u64(buf.len() as u64);
        h.write(&buf);
    }
    // M5a Step 4: AI の宣戦の閾値の揺らぎ (引いた後だけ。揺らぎを使わないシナリオでは常に空)。
    if !world.ai_war_jitter.is_empty() {
        h.string("ai_war_jitter");
        h.u64(world.ai_war_jitter.len() as u64);
        for v in &world.ai_war_jitter {
            h.i64(v.raw());
        }
    }
    // M5a Step 4: 臨時首都 (`rules.capital_tag` があるときだけ)。
    if world.capital_tag.is_some() {
        h.string("temporary_capitals");
        let mut buf = Vec::new();
        world.temporary_capitals_hash_bytes(&mut buf);
        h.u64(buf.len() as u64);
        h.write(&buf);
    }
    // M5b: 県ごとの所有の上書きと停戦 (それぞれ 1 件以上あるときだけ)。
    if !world.owner_overrides.is_empty() {
        h.string("owner_overrides");
        h.u64(world.owner_overrides.len() as u64);
        for (p, r) in &world.owner_overrides {
            h.u16(p.0);
            h.u16(r.0);
        }
    }
    if !world.truces.is_empty() {
        h.string("truces");
        h.u64(world.truces.len() as u64);
        for (&(a, b), &until) in &world.truces {
            h.u16(a.0);
            h.u16(b.0);
            h.u64(until);
        }
    }
    // M5b Step 2: 戦争の開始日と、プレイヤーへの講和の提案 (それぞれ 1 件以上あるときだけ)。
    if !world.war_started.is_empty() {
        h.string("war_started");
        h.u64(world.war_started.len() as u64);
        for (&(a, b), d) in &world.war_started {
            h.u16(a.0);
            h.u16(b.0);
            h.u64(d.started);
            h.u64(d.front_moved);
        }
    }
    if !world.peace_proposals.is_empty() {
        h.string("peace_proposals");
        h.u64(world.peace_proposals.len() as u64);
        for (&(from, to), p) in &world.peace_proposals {
            h.u16(from.0);
            h.u16(to.0);
            h.u8(match p.terms {
                crate::cession::PeaceTerms::White => 0,
                crate::cession::PeaceTerms::CedeOccupied => 1,
            });
            h.u64(p.expires_day);
        }
    }
    // M6: 同盟・同盟の提案・待ち期間・包囲網 (それぞれ 1 件以上あるときだけ)。
    if !world.alliances.is_empty() {
        h.string("alliances");
        h.u64(world.alliances.len() as u64);
        for &(a, b) in &world.alliances {
            h.u16(a.0);
            h.u16(b.0);
        }
    }
    if !world.alliance_proposals.is_empty() {
        h.string("alliance_proposals");
        h.u64(world.alliance_proposals.len() as u64);
        for p in world.alliance_proposals.values() {
            h.u16(p.from.0);
            h.u16(p.to.0);
            h.u64(p.expires_day);
        }
    }
    if !world.alliance_cooldowns.is_empty() {
        h.string("alliance_cooldowns");
        h.u64(world.alliance_cooldowns.len() as u64);
        for (&(a, b), &until) in &world.alliance_cooldowns {
            h.u16(a.0);
            h.u16(b.0);
            h.u64(until);
        }
    }
    if !world.coalitions.is_empty() {
        h.string("coalitions");
        h.u64(world.coalitions.len() as u64);
        for (&target, members) in &world.coalitions {
            h.u16(target.0);
            h.u64(members.len() as u64);
            for &m in members {
                h.u16(m.0);
            }
        }
    }

    h.0
}
