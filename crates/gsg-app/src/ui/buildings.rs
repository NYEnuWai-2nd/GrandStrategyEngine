//! M7d-2 Step 4: 施設の画面 (県パネルの 1 行、インスペクトカードの一覧と 1 件の説明、枠の四角)。
//!
//! 定義 (`data/buildings.json`) の無いシナリオでは何も出さず、何も数えない。名前はシナリオが決め、
//! 見出しは文言の `buildings.title` (無ければ「施設」)。表示だけで、`World` は読むだけ。

use std::collections::BTreeMap;

use eframe::egui::{self, CornerRadius, Pos2, Rect, StrokeKind, Vec2};
use gsg_core::{Building, BuildingSlots, ModifierPlace, ProjectTarget, ProvinceId, ProvinceKind, RealmId, World};

use super::breakdown;
use super::icons::{self, Icon as Picto, PictogramAtlas};
use super::inspect::{CardView, InspectPage, Line, Tone};
use super::widgets::{self, HoiTooltip, TouchKind};
use super::{is_occupied, loc, projects, province_display, realm_display, theme, UiMode};

/// 枠を四角で並べる上限。これを超えたら数と横棒にする。
pub const MAX_SQUARES: u32 = 10;
/// 枠の四角の 1 辺と間隔。
const SQUARE: f32 = theme::SWATCH;
const SQUARE_GAP: f32 = theme::SPACE_XS;
/// 枠が多いときの横棒の幅。
const BAR_W: f32 = 24.0 * theme::U;
/// 名前の下に添える 1 段の高さ。
const SUB_H: f32 = 4.0 * theme::U;
/// 県パネルの行で、アイコンの無い施設の名前に使う幅の上限。
const NAME_MAX: f32 = 16.0 * theme::U;

/// データの `icon` の名前と、組み込みのピクトグラムの対応。知らない名前と未指定は `None` (文字だけで出す)。
pub fn picto(name: Option<&str>) -> Option<Picto> {
    match name? {
        "factory" => Some(Picto::Factory),
        "arms" => Some(Picto::Arms),
        "fort" => Some(Picto::Fort),
        "port" => Some(Picto::Port),
        _ => None,
    }
}

pub fn title() -> String {
    loc::t("buildings.title", "施設")
}

pub fn building_name(b: &Building) -> String {
    loc::t(&b.name, &b.id)
}

fn name_of(world: &World, building: usize) -> String {
    world.buildings().get(building).map(building_name).unwrap_or_default()
}

/// 県から見える場所: この県と、県のあるステート (ID 0 は除く)。
fn places(world: &World, province: ProvinceId) -> Vec<ModifierPlace> {
    let Some(p) = world.province(province).filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land) else {
        return Vec::new();
    };
    let state = p.state_id.filter(|s| s.0 != 0).map(ModifierPlace::State);
    std::iter::once(ModifierPlace::Province(p.id)).chain(state).collect()
}

fn place_name(world: &World, place: ModifierPlace, mode: UiMode) -> String {
    match place {
        ModifierPlace::State(s) => world.state(s).map(loc::state_name_of).unwrap_or_default(),
        ModifierPlace::Province(p) => province_display(world, p, mode),
    }
}

/// 場所の種類に合う枠のまとまりのうち、枠があるか使っているもの (定義の順)。式が評価できなければ `None`。
fn slot_lines(world: &World, place: ModifierPlace) -> Vec<(usize, Option<BuildingSlots>)> {
    let state = matches!(place, ModifierPlace::State(_));
    world
        .buildings()
        .groups()
        .iter()
        .enumerate()
        .filter(|(_, g)| (g.scope == gsg_core::script::ScopeKind::State) == state)
        .filter_map(|(i, _)| match world.building_slot_usage(place, i) {
            Ok(u) => (u.slots > 0 || u.used() > 0).then_some((i, Some(u))),
            Err(_) => Some((i, None)),
        })
        .collect()
}

// ---- 県パネルの行 ----

/// 県パネルの行の内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelRow {
    /// レベル 1 以上の施設: (アイコン, 名前, レベル)。この県の分、ステートの分の順。
    pub items: Vec<(Option<Picto>, String, u32)>,
    /// 建っているものが無いときに出す、建設中の数と空いている枠の数。
    pub constructing: u32,
    pub free: u32,
}

/// 県パネルに出す行。施設の定義が無いか、この県とステートにレベルも枠も建設中のものも無ければ `None`。
pub fn panel_row(world: &World, province: ProvinceId) -> Option<PanelRow> {
    if !world.buildings().is_present() {
        return None;
    }
    let mut row = PanelRow { items: Vec::new(), constructing: 0, free: 0 };
    let mut any = false;
    for place in places(world, province) {
        for b in world.place_buildings(place) {
            any |= b.level > 0 || b.constructing > 0;
            row.constructing += b.constructing;
            if let Some(def) = world.buildings().get(b.building).filter(|_| b.level > 0) {
                row.items.push((picto(def.icon.as_deref()), building_name(def), b.level));
            }
        }
        // 式が評価できない枠は、空きが分からないので数えない。
        for u in slot_lines(world, place).into_iter().filter_map(|(_, u)| u) {
            any = true;
            row.free += u.free();
        }
    }
    any.then_some(row)
}

fn row_text(row: &PanelRow) -> String {
    if row.constructing > 0 {
        loc::tf("buildings.constructing", "建設中 +{n}", &[("n", &row.constructing.to_string())])
    } else {
        loc::tf("buildings.free", "空き {n}", &[("n", &row.free.to_string())])
    }
}

/// 県パネルの「施設」の行: 見出し、右寄せのアイコンとレベル (入りきらなければ `+N`)、`›`。
pub fn paint_panel_row(ui: &mut egui::Ui, atlas: &PictogramAtlas, row: &PanelRow) -> widgets::Touch {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    let label = title();
    let mut tip = HoiTooltip::new(label.clone()).hint(loc::t("buildings.row_hint", "タップで枠と効果を開く"));
    for (_, name, level) in &row.items {
        tip = tip.line(format!("{name} {level}"));
    }
    let t = widgets::touch(ui, rect, "prov_buildings", tip, TouchKind::Inspect);
    let painter = ui.painter();
    if t.hovered || t.pressed {
        widgets::paint_row_hover(painter, rect);
    }
    widgets::paint_row_divider(painter, rect);
    let edge = rect.right() - theme::SPACE_SM;
    let chevron = if t.hovered || t.pressed { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY };
    widgets::paint_chevron_right(painter, rect, edge, chevron);
    let right = edge - widgets::CHEVRON_SLOT;
    let left = rect.left() + theme::SPACE_SM;
    let font = theme::mono_small();
    let label_w = widgets::paint_text_left(painter, rect, left, &label, &theme::body(), theme::TEXT_SECONDARY);
    if row.items.is_empty() {
        widgets::paint_text_right(painter, rect, right, &row_text(row), &font, theme::TEXT_PRIMARY);
        return t;
    }
    let avail = right - left - label_w - theme::SPACE_SM;
    // 1 件の幅: アイコン (無ければ名前) + 間 + レベル。
    let lead_w = |item: &(Option<Picto>, String, u32)| match item.0 {
        Some(_) => widgets::GLYPH_PX,
        None => widgets::text_width(painter, &item.1, &theme::small()).min(NAME_MAX),
    };
    let widths: Vec<f32> = row
        .items
        .iter()
        .map(|i| lead_w(i) + theme::SPACE_XS + widgets::text_width(painter, &i.2.to_string(), &font))
        .collect();
    let total = |n: usize| widths[..n].iter().sum::<f32>() + theme::SPACE_SM * n.saturating_sub(1) as f32;
    let more = |n: usize| format!("+{}", row.items.len() - n);
    let mut shown = row.items.len();
    while shown > 0 {
        let extra = if shown < row.items.len() {
            theme::SPACE_SM + widgets::text_width(painter, &more(shown), &font)
        } else {
            0.0
        };
        if total(shown) + extra <= avail {
            break;
        }
        shown -= 1;
    }
    let mut x = right;
    if shown < row.items.len() {
        let text = more(shown);
        widgets::paint_text_right(painter, rect, x, &text, &font, theme::TEXT_PRIMARY);
        x -= widgets::text_width(painter, &text, &font) + theme::SPACE_SM;
    }
    x -= total(shown);
    for (i, item) in row.items.iter().take(shown).enumerate() {
        match item.0 {
            Some(icon) => {
                let c = Pos2::new(x + widgets::GLYPH_PX * 0.5, rect.center().y);
                let ic = Rect::from_center_size(c, Vec2::splat(widgets::GLYPH_PX));
                icons::paint_icon(painter, atlas, icon, widgets::snap_rect(ic), theme::TEXT_PRIMARY);
            }
            None => {
                let g = widgets::layout_truncated(painter, &item.1, &theme::small(), theme::TEXT_PRIMARY, NAME_MAX);
                painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
            }
        }
        let lx = x + lead_w(item) + theme::SPACE_XS;
        widgets::paint_text_left(painter, rect, lx, &item.2.to_string(), &font, theme::TEXT_PRIMARY);
        x += widths[i] + theme::SPACE_SM;
    }
    t
}

// ---- カードの内容 ----

/// 枠の 1 行: まとまりの名前、四角 (多ければ横棒)、`4/6` と `+1`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotsView {
    pub name: String,
    pub built: u32,
    pub constructing: u32,
    /// 枠の数 (式が評価できなければ `None`)。
    pub slots: Option<u32>,
}

impl SlotsView {
    /// `4/6` (枠の数が分からなければ `?`)。
    pub fn count(&self) -> String {
        self.slots.map_or_else(|| "?".to_string(), |s| format!("{}/{s}", self.built))
    }

    /// `+1` (建設中が無ければ `None`)。
    pub fn plus(&self) -> Option<String> {
        (self.constructing > 0).then(|| format!("+{}", self.constructing))
    }

    /// 並べる枠の数 (使っている数が枠より多いときは、使っている数)。
    pub fn cells(&self) -> u32 {
        self.slots.unwrap_or(0).max(self.built.saturating_add(self.constructing))
    }

    /// 枠が後から減って、使っている数が超えている。
    pub fn over(&self) -> bool {
        self.slots.is_some_and(|s| self.built.saturating_add(self.constructing) > s)
    }
}

/// 施設の 1 行 (アイコン・名前・レベル、効果、建設中などの状況)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildingRow {
    pub icon: Option<Picto>,
    pub name: String,
    pub value: String,
    pub effects: Option<String>,
    pub status: Option<String>,
    pub go: InspectPage,
}

impl BuildingRow {
    pub fn height(&self) -> f32 {
        match usize::from(self.effects.is_some()) + usize::from(self.status.is_some()) {
            0 => theme::MIN_TOUCH,
            1 => 10.0 * theme::U,
            _ => 14.0 * theme::U,
        }
    }
}

/// 建設中・転換中・取り壊し中の説明 (進行中のプロジェクトから数える)。
fn status_text(world: &World, place: ModifierPlace, building: usize) -> Option<String> {
    // (並べる順, 相手の施設) → 件数。
    let mut counts: BTreeMap<(u8, Option<usize>), u32> = BTreeMap::new();
    for realm in &world.realms {
        for a in world.active_projects(realm.id) {
            let at = match a.target {
                ProjectTarget::State(s) => Some(ModifierPlace::State(s)),
                ProjectTarget::Province(p) => Some(ModifierPlace::Province(p)),
                ProjectTarget::None | ProjectTarget::Realm(_) => None,
            };
            if at != Some(place) {
                continue;
            }
            let Some(p) = world.projects().get(a.project) else {
                continue;
            };
            if p.builds == Some(building) {
                *counts.entry((u8::from(p.removes.is_some()), p.removes)).or_default() += 1;
            }
            if p.removes == Some(building) {
                *counts.entry((if p.builds.is_some() { 2 } else { 3 }, p.builds)).or_default() += 1;
            }
        }
    }
    let parts: Vec<String> = counts
        .into_iter()
        .map(|((kind, other), n)| {
            let n = n.to_string();
            let name = other.map(|b| name_of(world, b)).unwrap_or_default();
            let args: [(&str, &str); 2] = [("n", &n), ("name", &name)];
            match kind {
                0 => loc::tf("buildings.constructing", "建設中 +{n}", &args),
                1 => loc::tf("buildings.converting_from", "{name}から転換中 +{n}", &args),
                2 => loc::tf("buildings.converting_to", "{name}へ転換中 −{n}", &args),
                _ => loc::tf("buildings.removing", "取り壊し中 −{n}", &args),
            }
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// 今のレベルでの効果の合計の行 `(名前, 値, 損得)`。式の強さがまだ評価されていなければ値は `—`。
fn effect_rows(world: &World, place: ModifierPlace, building: usize) -> Vec<(String, String, Tone)> {
    if world.building_level(place, building) == 0 {
        return Vec::new();
    }
    world
        .building_effects(place, building)
        .into_iter()
        .map(|(target, strength)| breakdown::effect_row(world, target, strength))
        .collect()
}

/// 占領されているときの 1 行: 占領している国と、ステートならその国が占領している陸の県の数 (`1/7`)。
fn occupant_text(world: &World, place: ModifierPlace, mode: UiMode) -> Option<String> {
    let ids: Vec<ProvinceId> = match place {
        ModifierPlace::Province(p) => vec![p],
        ModifierPlace::State(s) => world.state(s)?.provinces.clone(),
    };
    let land: Vec<_> = ids.iter().filter_map(|&p| world.province(p)).filter(|p| p.kind == ProvinceKind::Land).collect();
    let mut occupiers: BTreeMap<RealmId, usize> = BTreeMap::new();
    for p in land.iter().filter(|p| is_occupied(world, p)) {
        if let Some(r) = p.controller {
            *occupiers.entry(r).or_default() += 1;
        }
    }
    let names: Vec<String> = occupiers
        .iter()
        .map(|(&r, n)| match place {
            ModifierPlace::Province(_) => realm_display(world, r, mode),
            ModifierPlace::State(_) => format!("{} {n}/{}", realm_display(world, r, mode), land.len()),
        })
        .collect();
    let names = names.join(&loc::t("hud.list_sep", "・"));
    (!names.is_empty()).then(|| loc::tf("buildings.occupied", "占領中: {names}", &[("names", &names)]))
}

fn building_row(world: &World, province: ProvinceId, place: ModifierPlace, building: usize, level: u32) -> Option<BuildingRow> {
    let def = world.buildings().get(building)?;
    let effects: Vec<String> = effect_rows(world, place, building).into_iter().map(|(l, v, _)| format!("{l} {v}")).collect();
    Some(BuildingRow {
        icon: picto(def.icon.as_deref()),
        name: building_name(def),
        value: match (level, def.max_level) {
            (0, _) => String::new(),
            (n, Some(max)) => format!("Lv {n}/{max}"),
            (n, None) => format!("Lv {n}"),
        },
        effects: (!effects.is_empty()).then(|| effects.join(" · ")),
        status: status_text(world, place, building),
        go: InspectPage::Building { province, place, building },
    })
}

/// 一覧のページ: 「この県」とステート名の見出しごとに、枠・占領中の 1 行・施設の行。下に始められるものへの入口。
pub fn list_view(world: &World, province: ProvinceId, player: Option<RealmId>, mode: UiMode) -> CardView {
    let mut body = Vec::new();
    for place in places(world, province) {
        let slots = slot_lines(world, place);
        let built = world.place_buildings(place);
        if slots.is_empty() && built.is_empty() {
            continue;
        }
        let heading = match place {
            ModifierPlace::Province(_) => {
                loc::tf("buildings.this_province", "この{pl}", &[("pl", &loc::label_province(world))])
            }
            ModifierPlace::State(_) => place_name(world, place, mode),
        };
        body.push(Line::Section(heading));
        if let Some(text) = occupant_text(world, place, mode) {
            body.push(Line::Text { text, tone: Tone::Bad, emphasis: false });
        }
        for (g, usage) in slots {
            let Some(group) = world.buildings().groups().get(g) else {
                continue;
            };
            body.push(Line::Slots(SlotsView {
                name: loc::t(&group.name, &group.id),
                built: usage.map_or(0, |u| u.built),
                constructing: usage.map_or(0, |u| u.constructing),
                slots: usage.map(|u| u.slots),
            }));
        }
        for b in built {
            body.extend(building_row(world, province, place, b.building, b.level).map(Line::Building));
        }
    }
    if body.is_empty() {
        body.push(Line::text(loc::t("buildings.none", "施設はありません")));
    }
    let foot = projects::province_counts(world, player, province)
        .map(|(running, startable)| Line::Jobs {
            place: projects::Place::Province(province),
            label: projects::title(world),
            value: projects::row_value(running, startable),
        })
        .into_iter()
        .collect();
    CardView {
        icon: Picto::Factory,
        title: title(),
        subtitle: Some(province_display(world, province, mode)),
        switchers: Vec::new(),
        head: Vec::new(),
        body,
        foot,
    }
}

/// 施設 1 種のページ: レベル・状況・効果・説明・決まり。
pub fn building_view(world: &World, place: ModifierPlace, building: usize, mode: UiMode) -> CardView {
    let def = world.buildings().get(building);
    let level = world.building_level(place, building);
    let mut body = Vec::new();
    let value = def.and_then(|d| d.max_level).map_or_else(|| level.to_string(), |max| format!("{level}/{max}"));
    body.push(Line::value(loc::t("buildings.level", "レベル"), value, Tone::Neutral, false));
    if let Some(text) = status_text(world, place, building) {
        body.push(Line::text(text));
    }
    for (label, value, tone) in effect_rows(world, place, building) {
        body.push(Line::value(label, value, tone, false));
    }
    if let Some(desc) = def.and_then(|d| loc::scenario_text(&d.desc)) {
        body.push(Line::Text { text: desc, tone: Tone::Neutral, emphasis: true });
    }
    if let Some(text) = occupant_text(world, place, mode) {
        body.push(Line::Text { text, tone: Tone::Bad, emphasis: false });
    }
    body.push(Line::text(loc::t(
        "modifier.rule.building",
        "ここにある施設の効果です。施設のある場所を支配している側に効きます。",
    )));
    CardView {
        // アイコンの無い施設では、置く場所の種類のアイコン。
        icon: def.and_then(|d| picto(d.icon.as_deref())).unwrap_or(match place {
            ModifierPlace::State(_) => Picto::MapReg,
            ModifierPlace::Province(_) => Picto::MapTer,
        }),
        title: def.map(building_name).unwrap_or_default(),
        subtitle: Some(place_name(world, place, mode)),
        switchers: Vec::new(),
        head: Vec::new(),
        body,
        foot: Vec::new(),
    }
}

/// 施設のページの県と施設がまだあるか (データの読み直しで古くなったページを閉じるため)。
pub fn page_is_current(world: &World, province: ProvinceId, building: Option<(ModifierPlace, usize)>) -> bool {
    let places = places(world, province);
    world.buildings().is_present()
        && match building {
            None => !places.is_empty(),
            Some((place, b)) => {
                places.contains(&place) && world.buildings().get(b).is_some_and(|d| (d.scope == gsg_core::script::ScopeKind::State) == matches!(place, ModifierPlace::State(_)))
            }
        }
}

// ---- カードの描画 ----

/// 枠の四角 (黒塗り = 完成、灰色＋枠線 = 建設中、白＋細い線 = 空き)、または横棒。
pub fn paint_slots(ui: &mut egui::Ui, v: &SlotsView) {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::MIN_TOUCH));
    let painter = ui.painter();
    widgets::paint_row_divider(painter, rect);
    let font = theme::mono_small();
    let mut right = rect.right() - theme::SPACE_SM;
    if let Some(plus) = v.plus() {
        widgets::paint_text_right(painter, rect, right, &plus, &font, theme::TEXT_SECONDARY);
        right -= widgets::text_width(painter, &plus, &font) + theme::SPACE_XS;
    }
    let count = v.count();
    let color = if v.over() { theme::DANGER } else { theme::TEXT_PRIMARY };
    widgets::paint_text_right(painter, rect, right, &count, &font, color);
    right -= widgets::text_width(painter, &count, &font) + theme::SPACE_SM;

    let cell = |r: Rect, i: u32| {
        if i < v.built {
            painter.rect_filled(r, CornerRadius::ZERO, theme::HEADER_BG);
        } else if i < v.built.saturating_add(v.constructing) {
            painter.rect_filled(r, CornerRadius::ZERO, theme::SLOT_PENDING);
            painter.rect_stroke(r, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
        } else {
            painter.rect_filled(r, CornerRadius::ZERO, theme::SURFACE_BG);
            painter.rect_stroke(r, CornerRadius::ZERO, theme::HAIRLINE_STROKE, StrokeKind::Inside);
        }
    };
    let cells = v.cells();
    let top = rect.center().y - SQUARE * 0.5;
    let left = if cells <= MAX_SQUARES {
        let width = cells as f32 * SQUARE + cells.saturating_sub(1) as f32 * SQUARE_GAP;
        let x0 = widgets::snap(right - width);
        for i in 0..cells {
            let min = Pos2::new(x0 + i as f32 * (SQUARE + SQUARE_GAP), widgets::snap(top));
            cell(Rect::from_min_size(min, Vec2::splat(SQUARE)), i);
        }
        x0
    } else {
        let x0 = widgets::snap(right - BAR_W);
        let bar = Rect::from_min_size(Pos2::new(x0, widgets::snap(top)), Vec2::new(BAR_W, SQUARE));
        let at = |n: u32| x0 + widgets::snap(BAR_W * (n.min(cells) as f32 / cells as f32));
        let built = v.built;
        let used = v.built.saturating_add(v.constructing);
        painter.rect_filled(bar, CornerRadius::ZERO, theme::SURFACE_BG);
        let part = |a: f32, b: f32| Rect::from_min_max(Pos2::new(a, bar.top()), Pos2::new(b, bar.bottom()));
        painter.rect_filled(part(at(built), at(used)), CornerRadius::ZERO, theme::SLOT_PENDING);
        painter.rect_filled(part(x0, at(built)), CornerRadius::ZERO, theme::HEADER_BG);
        painter.rect_stroke(bar, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
        x0
    };
    let x = rect.left() + theme::SPACE_SM;
    let max = (left - theme::SPACE_SM - x).max(8.0);
    let g = widgets::layout_truncated(painter, &v.name, &theme::body(), theme::TEXT_SECONDARY, max);
    painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, theme::TEXT_SECONDARY);
}

/// 施設の行を描く。`interactive` なら押せて、説明のページを返す。
pub fn paint_building_row(ui: &mut egui::Ui, v: &BuildingRow, key: usize, interactive: bool) -> Option<InspectPage> {
    let atlas = icons::atlas(ui.ctx());
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, v.height()));
    let mut hot = false;
    let mut fired = false;
    if interactive {
        let t = widgets::touch(ui, rect, ("insp_building", key), HoiTooltip::new(v.name.clone()), TouchKind::Inspect);
        hot = t.hovered || t.pressed;
        fired = t.fired;
        if hot {
            widgets::paint_row_hover(ui.painter(), rect);
        }
    }
    let painter = ui.painter();
    widgets::paint_row_divider(painter, rect);
    let top = Rect::from_min_size(rect.min, Vec2::new(rect.width(), if v.height() > theme::MIN_TOUCH { 6.0 * theme::U } else { theme::MIN_TOUCH }));
    let mut right = rect.right() - theme::SPACE_SM;
    if interactive {
        let color = if hot { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY };
        widgets::paint_chevron_right(painter, top, right, color);
        right -= widgets::CHEVRON_SLOT;
    }
    let font = theme::mono();
    widgets::paint_text_right(painter, top, right, &v.value, &font, theme::TEXT_PRIMARY);
    let value_w = widgets::text_width(painter, &v.value, &font);
    let left = rect.left() + theme::SPACE_SM;
    let x = match v.icon {
        Some(icon) => widgets::paint_row_icon(painter, &atlas, top, icon, theme::TEXT_PRIMARY),
        None => left,
    };
    let max = (right - value_w - theme::SPACE_SM - x).max(8.0);
    let g = widgets::layout_truncated(painter, &v.name, &theme::body(), theme::TEXT_PRIMARY, max);
    painter.galley(widgets::snap_pos(Pos2::new(x, top.center().y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
    let mut y = top.bottom() - 2.0;
    for text in [&v.effects, &v.status].into_iter().flatten() {
        let g = widgets::layout_truncated(painter, text, &theme::small(), theme::TEXT_SECONDARY, rect.right() - theme::SPACE_SM - x);
        painter.galley(widgets::snap_pos(Pos2::new(x, y)), g, theme::TEXT_SECONDARY);
        y += SUB_H;
    }
    fired.then(|| v.go.clone())
}
