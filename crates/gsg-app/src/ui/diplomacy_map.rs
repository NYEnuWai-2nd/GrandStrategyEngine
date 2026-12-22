//! M7b: 外交マップ (マップモードの 1 つ)。
//!
//! 中心の国から見た関係 (同盟・戦争・停戦) を県の色で、戦争中と同盟中の国の組を弧で、包囲網の参加国を枠で見せる。
//! 表示だけで、`World` には触れない。関係の読み取りは最上位 Realm (`top_realm`) の単位で行う。
//!
//! 宣戦・講和・同盟・包囲網の変化では `World::lookup_dirty` が立たないので、[`Scene`] が元になった関係の写しを持ち、
//! 違いが出たときだけ作り直して世代番号を進める。`render.rs` は世代番号が変わったときだけ LUT を転送する。
//! ほかのモードを表示している間の領土の変化は写しに残らないので、外交マップへ切り替えるときと `World` を入れ替えたときは
//! [`Scene::invalidate`] で必ず作り直させる。

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, Color32, CornerRadius, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use gsg_core::{LookupTables, MapMode, ProvinceId, ProvinceKind, RealmId, World};

use super::hud::{HudAction, OverlayView};
use super::icons::{self, Icon as Picto, PictogramAtlas};
use super::widgets::{self, HoiTooltip, TouchKind};
use super::{loc, realm_display, theme, units, UiMode};

// ---------------------------------------------------------------------------
// マップモード
// ---------------------------------------------------------------------------

/// 画面のマップモード。コアの LUT をそのまま使う 3 種と、`gsg-app` だけの外交マップ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapView {
    Core(MapMode),
    Diplomacy,
}

impl Default for MapView {
    fn default() -> Self {
        Self::Core(MapMode::default())
    }
}

impl From<MapMode> for MapView {
    fn from(mode: MapMode) -> Self {
        Self::Core(mode)
    }
}

impl PartialEq<MapMode> for MapView {
    fn eq(&self, other: &MapMode) -> bool {
        *self == Self::Core(*other)
    }
}

impl MapView {
    /// コンソールで使う小文字名。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core(mode) => mode.as_str(),
            Self::Diplomacy => "diplomacy",
        }
    }
}

// ---------------------------------------------------------------------------
// 関係
// ---------------------------------------------------------------------------

/// 中心の国から見た関係。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Relation {
    Center,
    War,
    Ally,
    Truce,
    #[default]
    Neutral,
}

impl Relation {
    pub fn fill(self) -> Color32 {
        match self {
            Self::Center => theme::DIPLO_CENTER,
            Self::War => theme::DIPLO_WAR,
            Self::Ally => theme::DIPLO_ALLY,
            Self::Truce => theme::DIPLO_TRUCE,
            Self::Neutral => theme::DIPLO_NEUTRAL,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    War,
    Alliance,
}

impl LinkKind {
    fn color(self) -> Color32 {
        match self {
            Self::War => theme::DANGER,
            Self::Alliance => theme::POSITIVE,
        }
    }

    fn icon(self) -> Picto {
        match self {
            Self::War => Picto::Swords,
            Self::Alliance => Picto::Shield,
        }
    }
}

/// 戦争中か同盟中の国の組 (`a < b`)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub a: RealmId,
    pub b: RealmId,
    pub kind: LinkKind,
    /// 中心の国がかかわる組か (太く描く)。
    pub center: bool,
}

/// [`Scene`] の元になった関係の写し。
#[derive(Clone, Debug, Default, PartialEq)]
struct Source {
    pick: Option<RealmId>,
    home: Option<RealmId>,
    wars: BTreeSet<(RealmId, RealmId)>,
    truces: BTreeMap<(RealmId, RealmId), u64>,
    alliances: BTreeSet<(RealmId, RealmId)>,
    coalitions: BTreeMap<RealmId, BTreeSet<RealmId>>,
}

impl Source {
    /// 写しを作らずに比べる (毎フレーム呼ぶので、変化がなければメモリを確保しない)。
    fn matches(&self, world: &World, pick: Option<RealmId>, home: Option<RealmId>) -> bool {
        self.pick == pick
            && self.home == home
            && &self.wars == world.wars()
            && &self.truces == world.truces()
            && &self.alliances == world.alliances()
            && &self.coalitions == world.coalitions()
    }
}

/// 外交マップ 1 枚分の内容。
#[derive(Clone, Debug, Default)]
pub struct Scene {
    source: Source,
    /// 作り直すたびに 1 増える (`invalidate` でも戻さない。`render.rs` が転送済みの LUT と比べるため)。
    generation: u64,
    /// 関係が同じでも、次の [`Scene::refresh`] で作り直すか。
    stale: bool,
    center: Option<RealmId>,
    /// 選んだ国が領土を失っていても中心にし続けるか (国家ビューのページと中心を合わせるため)。
    keep_landless: bool,
    /// 最上位 Realm の ID (添字) ごとの関係。
    relations: Vec<Relation>,
    /// 最上位 Realm の ID (添字) ごとの、線の端の位置 (UV)。領土がなければ `None`。
    anchors: Vec<Option<[f32; 2]>>,
    links: Vec<Link>,
}

impl Scene {
    /// 次の [`Scene::refresh`] で必ず作り直す。
    ///
    /// `World::lookup_dirty` は、外交マップを出していない間も GPU への転送で下りる。そのため、開き直したときに関係が
    /// 同じだと領土の変化に気づけない。`World` の入れ替え (`reload`・セーブの読み込み・新しい対局) と、
    /// ほかのモードからの切り替えで呼ぶ。
    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    /// 国のページが出ている間は、領土のない国を選んでいても自国に戻さない。
    pub fn set_keep_landless(&mut self, keep: bool) {
        if self.keep_landless != keep {
            self.keep_landless = keep;
            self.stale = true;
        }
    }

    /// 関係か領土が変わっていれば作り直す。`pick` は地図で選んだ国、`home` は選んでいないときの中心。
    ///
    /// 領土の変化は `World::lookup_dirty` で知る。GPU への転送 (フラグを下ろす) より前に呼ぶこと。
    pub fn refresh(&mut self, world: &World, pick: Option<RealmId>, home: Option<RealmId>) {
        let (pick, home) = (pick.map(|r| world.top_realm(r)), home.map(|r| world.top_realm(r)));
        if self.generation != 0 && !self.stale && !world.lookup_dirty && self.source.matches(world, pick, home) {
            return;
        }
        self.source = Source {
            pick,
            home,
            wars: world.wars().clone(),
            truces: world.truces().clone(),
            alliances: world.alliances().clone(),
            coalitions: world.coalitions().clone(),
        };
        self.generation += 1;
        self.stale = false;
        self.anchors = realm_anchors(world);
        // 選んだ国が滅んで領土を失ったら、自国に戻す (国のページが出ている間は除く)。
        self.center = pick.filter(|&r| self.keep_landless || self.anchor(r).is_some()).or(home);
        self.relations = (0..world.realms.len().max(1)).map(|i| relation(world, self.center, RealmId(i as u16))).collect();
        let link = |kind: LinkKind, &(a, b): &(RealmId, RealmId)| Link {
            a,
            b,
            kind,
            center: self.center.is_some_and(|c| c == a || c == b),
        };
        self.links = world
            .wars()
            .iter()
            .map(|p| link(LinkKind::War, p))
            .chain(world.alliances().iter().map(|p| link(LinkKind::Alliance, p)))
            .collect();
        // 中心の国にかかわる線を後に描いて上に重ねる。
        self.links.sort_by_key(|l| l.center);
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn center(&self) -> Option<RealmId> {
        self.center
    }

    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// 最上位 Realm `realm` との関係。
    pub fn relation(&self, realm: RealmId) -> Relation {
        self.relations.get(usize::from(realm.0)).copied().unwrap_or_default()
    }

    /// 最上位 Realm `realm` の線の端の位置 (UV)。領土がなければ `None`。
    pub fn anchor(&self, realm: RealmId) -> Option<[f32; 2]> {
        self.anchors.get(usize::from(realm.0)).copied().flatten()
    }

    fn count(&self, relation: Relation) -> usize {
        self.relations.iter().filter(|&&r| r == relation).count()
    }

    /// 包囲網の枠の番号 (`1..=255`。参加していなければ 0)。同じ包囲網の参加国は同じ番号になる。
    fn coalition_mark(&self, realm: RealmId) -> u16 {
        let index = self.source.coalitions.values().position(|members| members.contains(&realm));
        index.map_or(0, |i| (i + 1).min(255) as u16)
    }

    /// 県ごとの色と包囲網の番号を入れた LUT。国境・前線の判定に使う列はコアのもののまま。
    pub fn lookup(&self, world: &World) -> LookupTables {
        let mut tables = world.build_lookup(MapMode::Country);
        let marks: Vec<u16> = (0..world.realms.len()).map(|i| self.coalition_mark(RealmId(i as u16))).collect();
        for p in &world.provinces {
            let i = usize::from(p.id.0) * 4;
            let Some(&[_, owner, controller, _]) = tables.hierarchy.get(i..i + 4).and_then(|s| <&[u16; 4]>::try_from(s).ok()) else {
                continue;
            };
            if p.kind.is_water() {
                continue;
            }
            let own = self.relation(RealmId(owner));
            let held = if p.kind == ProvinceKind::Land { self.relation(RealmId(controller)) } else { own };
            let stripe = if held != own {
                Some(held.fill())
            } else if own == Relation::War {
                Some(theme::DIPLO_WAR_STRIPE)
            } else {
                None
            };
            let fill = own.fill();
            tables.primary[i..i + 4].copy_from_slice(&[fill.r(), fill.g(), fill.b(), if stripe.is_some() { 255 } else { 0 }]);
            if let Some(s) = stripe {
                tables.secondary[i..i + 4].copy_from_slice(&[s.r(), s.g(), s.b(), 255]);
            }
            tables.hierarchy[i + 3] |= marks.get(usize::from(owner)).copied().unwrap_or(0) << 8;
        }
        tables
    }
}

fn relation(world: &World, center: Option<RealmId>, realm: RealmId) -> Relation {
    let Some(center) = center.filter(|_| realm.0 != 0) else {
        return Relation::Neutral;
    };
    if realm == center {
        Relation::Center
    } else if world.at_war(center, realm) {
        Relation::War
    } else if world.is_allied(center, realm) {
        Relation::Ally
    } else if world.truce_until(center, realm).is_some() {
        Relation::Truce
    } else {
        Relation::Neutral
    }
}

/// 最上位 Realm ごとに、所有する陸地の中央にいちばん近い県の表示アンカーを求める。
fn realm_anchors(world: &World) -> Vec<Option<[f32; 2]>> {
    let anchors = super::anchors::display_anchors(world);
    let mut lands: Vec<Vec<(ProvinceId, [f32; 2])>> = vec![Vec::new(); world.realms.len()];
    for p in world.provinces.iter().filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land) {
        let owner = world.top_realm(world.province_owner(p.id));
        if let (Some(land), Some(uv)) = (lands.get_mut(usize::from(owner.0)), anchors.get(p.id)) {
            land.push((p.id, uv));
        }
    }
    let wrap = [world.wrap_x, world.wrap_y];
    let size = [world.map_width as f32, world.map_height as f32];
    lands
        .iter()
        .enumerate()
        .map(|(realm, land)| {
            if realm == 0 || land.is_empty() {
                return None;
            }
            let mean = [0, 1].map(|axis| mean_coord(land.iter().map(|(_, uv)| uv[axis]), wrap[axis]));
            let distance = |uv: &[f32; 2]| {
                [0, 1]
                    .map(|axis| {
                        let d = (uv[axis] - mean[axis]).abs();
                        let d = if wrap[axis] { d.min(1.0 - d) } else { d };
                        (d * size[axis]).powi(2)
                    })
                    .iter()
                    .sum::<f32>()
            };
            land.iter().min_by(|a, b| distance(&a.1).total_cmp(&distance(&b.1)).then(a.0.cmp(&b.0))).map(|&(_, uv)| uv)
        })
        .collect()
}

/// 座標の平均。ループする軸では円周上の平均 (地図の継ぎ目をまたぐ国でも中央になる)。
fn mean_coord(values: impl Iterator<Item = f32>, wrap: bool) -> f32 {
    let (mut sum, mut sin, mut cos, mut n) = (0.0, 0.0, 0.0, 0.0);
    for v in values {
        let angle = v * std::f32::consts::TAU;
        sum += v;
        sin += angle.sin();
        cos += angle.cos();
        n += 1.0;
    }
    if wrap {
        (sin.atan2(cos) / std::f32::consts::TAU).rem_euclid(1.0)
    } else {
        sum / f32::max(n, 1.0)
    }
}

// ---------------------------------------------------------------------------
// 線と記号
// ---------------------------------------------------------------------------

/// 弧を近似する折れ線の分割数。
const ARC_STEPS: usize = 20;
/// 弧のふくらみ (両端の距離に対する割合)。
const ARC_BOW: f32 = 0.16;
/// 画面上の両端の距離がこれより短い線は描かない (国の印と重なって読めない)。
const MIN_LINK_PX: f32 = 16.0;
/// 画面の線がこれより多いとき、中心の国がかかわらない線は薄くして記号も省く (8 か国の総当たりは 28 本)。
const CROWDED_LINKS: usize = 30;
/// そのときの不透明度。
const CROWDED_OPACITY: f32 = 0.45;

/// 画面に描く弧 1 本。
#[derive(Clone, Debug, PartialEq)]
pub struct Arc {
    pub link: Link,
    pub points: Vec<Pos2>,
    style: LinkStyle,
    /// 記号の枠 (ほかの記号と重なる場合と、線が短い場合は `None`)。
    pub badge: Option<Rect>,
}

/// 線と記号の大きさ (論理 pt)。
#[derive(Clone, Copy, Debug, PartialEq)]
struct LinkStyle {
    width: f32,
    badge: f32,
    /// 端の印の 1 辺。
    end: f32,
    opacity: f32,
}

/// 中心の国がかかわる線を大きく描く。遠景 (部隊を小さな記号で描く段) では、どちらも 1 段小さくする。
fn link_style(center: bool, far: bool) -> LinkStyle {
    let (width, badge, end) = match (center, far) {
        (true, false) => (theme::DIPLO_LINE, theme::DIPLO_BADGE, theme::SPACE_SM),
        (false, false) => (theme::DIPLO_LINE_THIN, theme::DIPLO_BADGE_SMALL, 1.5 * theme::U),
        (true, true) => (0.7 * theme::DIPLO_LINE, theme::DIPLO_BADGE_SMALL, 1.5 * theme::U),
        (false, true) => (0.7 * theme::DIPLO_LINE_THIN, theme::DIPLO_BADGE_SMALL - 2.0, theme::U),
    };
    LinkStyle { width, badge, end, opacity: 1.0 }
}

/// 画面に見える弧を作る。描く順 (後のものほど上) に並ぶ。
pub fn build_arcs(view: &OverlayView<'_>, scene: &Scene) -> Vec<Arc> {
    let clip = view.rect.expand(theme::DIPLO_BADGE);
    let far = units::is_chip(units::marker_radius(view));
    let mut arcs = Vec::new();
    for &link in scene.links() {
        let (Some(a), Some(b)) = (scene.anchor(link.a), scene.anchor(link.b)) else {
            continue;
        };
        for (p0, p1) in view.camera.project_uv_segment(a, b, view.rect, view.map_size) {
            let d = p1 - p0;
            if d.length() < MIN_LINK_PX {
                continue;
            }
            // 戦争は上側、同盟は下側へふくらませて、同じ方向に並ぶ国の線を分ける。
            let up = if d.x >= 0.0 { egui::vec2(d.y, -d.x) } else { egui::vec2(-d.y, d.x) };
            let bow = up * (2.0 * ARC_BOW) * if link.kind == LinkKind::War { 1.0 } else { -1.0 };
            let control = p0 + d * 0.5 + bow;
            let at = |t: f32| {
                let (u, v) = (1.0 - t, t);
                (p0.to_vec2() * (u * u) + control.to_vec2() * (2.0 * u * v) + p1.to_vec2() * (v * v)).to_pos2()
            };
            let points: Vec<Pos2> = (0..=ARC_STEPS).map(|i| at(i as f32 / ARC_STEPS as f32)).collect();
            if !Rect::from_points(&points).intersects(clip) {
                continue;
            }
            arcs.push(Arc { link, points, style: link_style(link.center, far), badge: None });
        }
    }
    let crowded = arcs.len() > CROWDED_LINKS;
    if crowded {
        for arc in arcs.iter_mut().filter(|a| !a.link.center) {
            arc.style.opacity = CROWDED_OPACITY;
        }
    }
    // 記号は上に描く線 (中心の国の線) から順に場所を取り、重なるものは省く。
    let mut placed: Vec<Rect> = Vec::new();
    for arc in arcs.iter_mut().rev() {
        let side = arc.style.badge;
        let (first, last) = (arc.points[0], arc.points[ARC_STEPS]);
        if first.distance(last) < 2.5 * side || (crowded && !arc.link.center) {
            continue;
        }
        let rect = widgets::snap_rect(Rect::from_center_size(arc.points[ARC_STEPS / 2], Vec2::splat(side)));
        if placed.iter().any(|r| r.expand(1.0).intersects(rect)) {
            continue;
        }
        placed.push(rect);
        arc.badge = Some(rect);
    }
    arcs
}

/// 線 1 本 (白い縁 → 色)。同盟は中に白い筋を通して二重線にする。
fn paint_line(painter: &Painter, points: &[Pos2], kind: LinkKind, w: f32, opacity: f32) {
    let (color, outline) = (kind.color().gamma_multiply(opacity), theme::MARKER_OUTLINE.gamma_multiply(opacity));
    // 混み合うときの薄い線は、縁を省いて描く量も減らす。
    if opacity >= 1.0 {
        painter.add(Shape::line(points.to_vec(), Stroke::new(w + 2.0, outline)));
    }
    painter.add(Shape::line(points.to_vec(), Stroke::new(w, color)));
    if kind == LinkKind::Alliance {
        painter.add(Shape::line(points.to_vec(), Stroke::new(w / 3.0, outline)));
    }
}

fn paint_badge(painter: &Painter, atlas: &PictogramAtlas, rect: Rect, kind: LinkKind) {
    painter.rect_filled(rect, CornerRadius::ZERO, theme::SURFACE_BG);
    painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(theme::BTN_BORDER_WIDTH, kind.color()), StrokeKind::Inside);
    icons::paint_icon(painter, atlas, kind.icon(), rect.shrink(2.0), kind.color());
}

/// 弧・端の印・記号を描く。
pub fn draw_arcs(painter: &Painter, atlas: &PictogramAtlas, arcs: &[Arc]) {
    for arc in arcs {
        paint_line(painter, &arc.points, arc.link.kind, arc.style.width, arc.style.opacity);
    }
    for arc in arcs {
        for end in [arc.points[0], arc.points[ARC_STEPS]] {
            let r = widgets::snap_rect(Rect::from_center_size(end, Vec2::splat(arc.style.end)));
            painter.rect_filled(r.expand(1.0), CornerRadius::ZERO, theme::MARKER_OUTLINE.gamma_multiply(arc.style.opacity));
            painter.rect_filled(r, CornerRadius::ZERO, arc.link.kind.color().gamma_multiply(arc.style.opacity));
        }
    }
    for arc in arcs {
        if let Some(rect) = arc.badge {
            paint_badge(painter, atlas, rect, arc.link.kind);
        }
    }
}

// ---------------------------------------------------------------------------
// 凡例
// ---------------------------------------------------------------------------

pub fn legend_id() -> egui::Id {
    egui::Id::unique("gsg_diplomacy_legend")
}

/// 凡例の見本。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sample {
    Fill(Relation),
    /// 占領地 (2 つの関係の色の斜線)。
    Occupied,
    Link(LinkKind),
    Coalition,
}

const SAMPLE_W: f32 = 6.0 * theme::U;
const SAMPLE_H: f32 = 3.0 * theme::U;
const LEGEND_ROW_H: f32 = 5.0 * theme::U;

fn paint_hatch(painter: &Painter, rect: Rect, a: Color32, b: Color32) {
    painter.rect_filled(rect, CornerRadius::ZERO, a);
    let p = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let step = 2.0 * theme::U;
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        // 地図の斜線 (x + y が一定の向き) と揃える。
        p.line_segment([Pos2::new(x, rect.bottom()), Pos2::new(x + rect.height(), rect.top())], Stroke::new(0.36 * step, b));
        x += step;
    }
}

fn paint_sample(painter: &Painter, atlas: &PictogramAtlas, rect: Rect, sample: Sample) {
    let outline = |r: Rect| painter.rect_stroke(r, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
    match sample {
        Sample::Fill(Relation::War) => {
            paint_hatch(painter, rect, theme::DIPLO_WAR, theme::DIPLO_WAR_STRIPE);
            outline(rect);
        }
        Sample::Fill(relation) => {
            painter.rect_filled(rect, CornerRadius::ZERO, relation.fill());
            outline(rect);
            if relation == Relation::Center {
                painter.rect_stroke(rect.shrink(1.0), CornerRadius::ZERO, Stroke::new(1.0, theme::MARKER_OUTLINE), StrokeKind::Inside);
            }
        }
        Sample::Occupied => {
            paint_hatch(painter, rect, theme::DIPLO_WAR, theme::DIPLO_CENTER);
            outline(rect);
        }
        Sample::Link(kind) => {
            let y = rect.center().y;
            paint_line(painter, &[Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], kind, theme::DIPLO_LINE, 1.0);
            let side = SAMPLE_H + 2.0;
            paint_badge(painter, atlas, widgets::snap_rect(Rect::from_center_size(rect.center(), Vec2::splat(side))), kind);
        }
        Sample::Coalition => {
            painter.rect_filled(rect, CornerRadius::ZERO, theme::DIPLO_NEUTRAL);
            let r = rect.shrink(1.5);
            let edge = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            painter.add(Shape::closed_line(edge[..4].to_vec(), Stroke::new(3.0, theme::MARKER_OUTLINE)));
            painter.extend(Shape::dashed_line(&edge, Stroke::new(3.0, theme::DIPLO_COALITION), 4.0, 3.0));
        }
    }
}

/// 凡例の 1 行 (`wide` は 2 列ぶんの幅を使う)。
struct Row {
    sample: Sample,
    label: String,
    count: Option<usize>,
    wide: bool,
}

fn legend_rows(world: &World, scene: &Scene, mode: UiMode) -> Vec<Row> {
    let row = |sample, label: String, count| Row { sample, label, count, wide: false };
    let diplomacy = world.diplomacy_rules().is_some();
    let mut rows = Vec::new();
    if scene.center().is_some() {
        rows.push(row(Sample::Fill(Relation::Center), loc::t("diplomap.center", "中心の国"), None));
        rows.push(row(Sample::Fill(Relation::War), loc::t("diplomap.war", "戦争中"), Some(scene.count(Relation::War))));
        if diplomacy {
            rows.push(row(Sample::Fill(Relation::Ally), loc::t("diplomap.ally", "同盟"), Some(scene.count(Relation::Ally))));
        }
        // 停戦のないルールでは、起こり得ない行を出さない。
        if world.scenario().rules.truce_days.is_some_and(|d| d > 0) || !scene.source.truces.is_empty() {
            rows.push(row(Sample::Fill(Relation::Truce), loc::t("diplomap.truce", "停戦中"), Some(scene.count(Relation::Truce))));
        }
    }
    rows.push(row(Sample::Fill(Relation::Neutral), loc::t("diplomap.neutral", "そのほか"), None));
    if scene.center().is_some() {
        rows.push(row(Sample::Occupied, loc::t("diplomap.occupied", "占領地"), None));
    }
    rows.push(row(Sample::Link(LinkKind::War), loc::t("diplomap.link_war", "交戦国どうし"), None));
    if diplomacy {
        rows.push(row(Sample::Link(LinkKind::Alliance), loc::t("diplomap.link_ally", "同盟国どうし"), None));
        for &target in scene.source.coalitions.keys() {
            let name = realm_display(world, target, mode);
            rows.push(Row {
                sample: Sample::Coalition,
                label: loc::tf("diplomap.coalition", "{realm}への包囲網", &[("realm", &name)]),
                count: None,
                wide: true,
            });
        }
    }
    rows
}

pub struct LegendState<'a> {
    pub world: &'a World,
    pub scene: &'a Scene,
    pub player: Option<RealmId>,
    pub mode: UiMode,
    pub open: bool,
    /// 凡例の下端 (マップモード帯の上端) までの、画面の下からの距離と、帯の外寸の幅。
    pub bottom: f32,
    pub width: f32,
}

/// 右下のマップモード帯の上に出す凡例。見出しのタップで開閉する。
pub fn legend(ctx: &egui::Context, s: &LegendState<'_>) -> Vec<HudAction> {
    let mut actions = Vec::new();
    let atlas = icons::atlas(ctx);
    let safe = theme::safe_insets(ctx).offset_for(egui::Align2::RIGHT_BOTTOM);
    egui::Area::new(legend_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Middle)
        .anchor(egui::Align2::RIGHT_BOTTOM, safe + egui::vec2(0.0, -s.bottom))
        .show(ctx, |ui| {
            widgets::bw_panel_frame().show(ui, |ui| {
                ui.set_width(s.width - 2.0 * theme::PANEL_BORDER_WIDTH);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                legend_header(ui, &atlas, s, &mut actions);
                if s.open {
                    ui.add_space(theme::SPACE_XS);
                    legend_body(ui, &atlas, &legend_rows(s.world, s.scene, s.mode));
                    ui.add_space(theme::SPACE_XS);
                }
            });
        });
    actions
}

fn legend_header(ui: &mut egui::Ui, atlas: &PictogramAtlas, s: &LegendState<'_>, actions: &mut Vec<HudAction>) {
    let head = widgets::snap_rect(widgets::full_width_rect(ui, theme::WIN_HEAD_H));
    let away = s.player.map(|p| s.world.top_realm(p)).filter(|&p| s.scene.center().is_some_and(|c| c != p));
    let home_label = loc::t("diplomap.home", "自国");
    let home_w = widgets::ceil4(widgets::text_width(ui.painter(), &home_label, &theme::small()) + 2.0 * theme::SPACE_SM).max(theme::MIN_TOUCH);
    let split = head.right() - if away.is_some() { home_w } else { 0.0 };
    let bar = Rect::from_min_max(head.min, Pos2::new(split, head.bottom()));

    let title = match s.scene.center() {
        Some(c) => loc::tf("diplomap.title", "{realm}から見た外交", &[("realm", &realm_display(s.world, c, s.mode))]),
        None => loc::t("diplomap.title_none", "地図の国をタップ"),
    };
    let tip = HoiTooltip::new(title.clone())
        .icon(Picto::Globe, theme::TEXT_PRIMARY)
        .line(loc::t("diplomap.tip", "地図の国をタップすると、その国から見た関係に切り替わります"))
        .hint(loc::t("diplomap.tip_hint", "見出しのタップで凡例を開閉します"));
    let t = widgets::touch(ui, bar, "diplomap_toggle", tip, TouchKind::Action);
    let p = ui.painter();
    p.rect_filled(head, CornerRadius::ZERO, theme::HEADER_BG);
    let icon = Rect::from_center_size(Pos2::new(bar.left() + theme::SPACE_SM + 8.0, bar.center().y), Vec2::splat(widgets::GLYPH_PX));
    icons::paint_icon(p, atlas, Picto::Globe, icon, theme::HEADER_FG);
    // 開閉の印 (開いていれば下向き、閉じていれば上向きの三角)。
    let c = widgets::snap_pos(Pos2::new(bar.right() - theme::SPACE_MD, bar.center().y));
    let dy = if s.open { 3.0 } else { -3.0 };
    let triangle = vec![Pos2::new(c.x - 5.0, c.y - dy), Pos2::new(c.x + 5.0, c.y - dy), Pos2::new(c.x, c.y + dy)];
    p.add(Shape::convex_polygon(triangle, theme::HEADER_FG, Stroke::NONE));
    let x = icon.right() + theme::SPACE_SM;
    let g = widgets::layout_truncated(p, &title, &theme::body(), theme::HEADER_FG, c.x - theme::SPACE_SM - 5.0 - x);
    p.galley(widgets::snap_pos(Pos2::new(x, bar.center().y - g.size().y * 0.5)), g, theme::HEADER_FG);
    if t.fired {
        actions.push(HudAction::ToggleDiplomacyLegend);
    }

    if let Some(home) = away {
        let rect = Rect::from_min_max(Pos2::new(split, head.top()), head.max);
        let tip = HoiTooltip::new(loc::tf("diplomap.home_title", "{realm}に戻す", &[("realm", &realm_display(s.world, home, s.mode))]))
            .icon(Picto::Globe, theme::TEXT_PRIMARY)
            .line(loc::t("diplomap.home_line", "自国から見た関係を表示します"));
        let t = widgets::touch(ui, rect, "diplomap_home", tip, TouchKind::Action);
        widgets::paint_cell(ui.painter(), rect, widgets::cell_look(false, false, t.hovered || t.pressed));
        widgets::paint_text_center(ui.painter(), rect, &home_label, &theme::small(), theme::TEXT_PRIMARY);
        if t.fired {
            actions.push(HudAction::ResetDiplomacyCenter);
        }
    }
}

fn legend_body(ui: &mut egui::Ui, atlas: &PictogramAtlas, rows: &[Row]) {
    let paint = |painter: &Painter, cell: Rect, row: &Row| {
        let y = cell.center().y;
        let sample = widgets::snap_rect(Rect::from_min_size(
            Pos2::new(cell.left() + theme::SPACE_SM, y - SAMPLE_H * 0.5),
            Vec2::new(SAMPLE_W, SAMPLE_H),
        ));
        paint_sample(painter, atlas, sample, row.sample);
        let x = sample.right() + theme::SPACE_SM;
        let right = cell.right() - theme::SPACE_SM;
        let mut limit = right;
        if let Some(n) = row.count {
            let text = n.to_string();
            let color = if n > 0 { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY };
            widgets::paint_text_right(painter, cell, right, &text, &theme::small(), color);
            limit -= widgets::text_width(painter, &text, &theme::small()) + theme::SPACE_XS;
        }
        let g = widgets::layout_truncated(painter, &row.label, &theme::small(), theme::TEXT_PRIMARY, limit - x);
        painter.galley(widgets::snap_pos(Pos2::new(x, y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
    };
    let (narrow, wide): (Vec<&Row>, Vec<&Row>) = rows.iter().partition(|r| !r.wide);
    for pair in narrow.chunks(2) {
        let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), LEGEND_ROW_H), Sense::hover());
        let mid = widgets::snap(line.center().x);
        for (row, (l, r)) in pair.iter().zip([(line.left(), mid), (mid, line.right())]) {
            paint(ui.painter(), Rect::from_min_max(Pos2::new(l, line.top()), Pos2::new(r, line.bottom())), row);
        }
    }
    for row in wide {
        let line = widgets::full_width_rect(ui, LEGEND_ROW_H);
        paint(ui.painter(), line, row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera2D;
    use gsg_core::{PeaceTerms, SimCommand, HIERARCHY_FLAG_OCCUPIED};

    fn load(dir: &str) -> World {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets").join(dir);
        let mut world = gsg_core::load_from_dir(&root).expect("シナリオを読み込めること");
        world.lookup_dirty = false;
        world
    }

    fn tag(world: &World, tag: &str) -> RealmId {
        world.realm_by_tag(tag).unwrap_or_else(|| panic!("{tag} がない"))
    }

    fn run(world: &mut World, command: SimCommand) {
        world.apply_command(command).unwrap_or_else(|e| panic!("{e}"));
    }

    fn land(world: &World, realm: RealmId) -> ProvinceId {
        world.provinces.iter().find(|p| p.kind == ProvinceKind::Land && world.province_owner(p.id) == realm).unwrap().id
    }

    fn px<T: Copy>(lut: &[T], id: ProvinceId) -> [T; 4] {
        let i = usize::from(id.0) * 4;
        [lut[i], lut[i + 1], lut[i + 2], lut[i + 3]]
    }

    fn rgb(c: Color32, a: u8) -> [u8; 4] {
        [c.r(), c.g(), c.b(), a]
    }

    /// 関係ごとの色・斜線・占領地と、包囲網の番号。国境の判定に使う列はコアのもののまま。
    #[test]
    fn lookup_paints_relations_occupation_and_coalition_marks() {
        let mut w = load("japan_regions");
        let [hok, toh, kan, chu, kin, kyu] = ["HOK", "TOH", "KAN", "CHU", "KIN", "KYU"].map(|t| tag(&w, t));
        // 大国 KAN を作り、CHU の州を取り込ませる。
        let states: Vec<_> = w
            .states
            .iter()
            .filter(|s| s.provinces.iter().any(|&p| [chu, kin].contains(&w.province_owner(p))))
            .map(|s| s.id)
            .collect();
        for state in states {
            run(&mut w, SimCommand::SetOwner { state, realm: kan });
        }
        run(&mut w, SimCommand::DeclareWar { a: toh, b: kyu });
        run(&mut w, SimCommand::MakePeace { a: toh, b: kyu, terms: PeaceTerms::White });
        run(&mut w, SimCommand::JoinCoalition { realm: hok, target: kan });
        run(&mut w, SimCommand::JoinCoalition { realm: kyu, target: kan });
        run(&mut w, SimCommand::FormAlliance { a: toh, b: hok });
        run(&mut w, SimCommand::DeclareWar { a: toh, b: kan });
        let taken = land(&w, kan);
        run(&mut w, SimCommand::SetController { province: taken, realm: toh });
        let kept = w.provinces.iter().rev().find(|p| p.kind == ProvinceKind::Land && w.province_owner(p.id) == kan).unwrap().id;
        assert_ne!(taken, kept);

        let mut scene = Scene::default();
        scene.refresh(&w, None, Some(toh));
        let t = scene.lookup(&w);
        assert_eq!(px(&t.primary, land(&w, toh)), rgb(theme::DIPLO_CENTER, 0));
        assert_eq!(px(&t.primary, land(&w, hok)), rgb(theme::DIPLO_ALLY, 0));
        assert_eq!(px(&t.primary, land(&w, kyu)), rgb(theme::DIPLO_TRUCE, 0));
        assert_eq!(px(&t.primary, land(&w, tag(&w, "SHK"))), rgb(theme::DIPLO_NEUTRAL, 0));
        assert_eq!((px(&t.primary, kept), px(&t.secondary, kept)), (rgb(theme::DIPLO_WAR, 255), rgb(theme::DIPLO_WAR_STRIPE, 255)));
        assert_eq!((px(&t.primary, taken), px(&t.secondary, taken)), (rgb(theme::DIPLO_WAR, 255), rgb(theme::DIPLO_CENTER, 255)));

        // 包囲網の参加国は同じ番号、標的とほかの国は 0。残りの列と下位ビットは変えない。
        let core = w.build_lookup(MapMode::Country);
        let mark = |id: ProvinceId| px(&t.hierarchy, id)[3] >> 8;
        assert!(mark(land(&w, hok)) == 1 && mark(land(&w, kyu)) == 1);
        assert!(mark(kept) == 0 && mark(land(&w, toh)) == 0);
        assert_eq!(px(&t.hierarchy, taken)[3] & 0xFF, HIERARCHY_FLAG_OCCUPIED);
        for p in &w.provinces {
            let (a, b) = (px(&t.hierarchy, p.id), px(&core.hierarchy, p.id));
            assert_eq!((&a[..3], a[3] & 0xFF), (&b[..3], b[3]), "{:?}", p.id);
        }
        assert_eq!(t.flags, core.flags);

        // KYU を中心にすると、TOH との停戦だけが残り、KAN とは無関係。
        scene.refresh(&w, Some(kyu), Some(toh));
        assert_eq!((scene.relation(kyu), scene.relation(toh), scene.relation(kan)), (Relation::Center, Relation::Truce, Relation::Neutral));
    }

    /// 作り直すのは、中心・戦争・停戦・同盟・包囲網・領土が変わったときだけ。
    #[test]
    fn scene_is_rebuilt_only_when_relations_or_land_change() {
        let mut w = load("japan_regions");
        let [hok, toh, kan] = ["HOK", "TOH", "KAN"].map(|t| tag(&w, t));
        let mut scene = Scene::default();
        scene.refresh(&w, None, Some(toh));
        let mut last = scene.generation();
        let mut step = |w: &World, pick: Option<RealmId>, changed: bool, what: &str| {
            scene.refresh(w, pick, Some(toh));
            assert_eq!(scene.generation() != last, changed, "{what}");
            last = scene.generation();
        };
        step(&w, None, false, "変化なし");
        step(&w, Some(kan), true, "中心の変更");
        run(&mut w, SimCommand::FormAlliance { a: toh, b: hok });
        assert!(!w.lookup_dirty, "同盟では lookup_dirty が立たない");
        step(&w, Some(kan), true, "同盟");
        run(&mut w, SimCommand::DeclareWar { a: toh, b: kan });
        assert!(!w.lookup_dirty, "宣戦では lookup_dirty が立たない");
        step(&w, Some(kan), true, "宣戦");
        run(&mut w, SimCommand::MakePeace { a: toh, b: kan, terms: PeaceTerms::White });
        step(&w, Some(kan), true, "講和と停戦");
        w.lookup_dirty = false;
        step(&w, Some(kan), false, "変化なし");
        w.lookup_dirty = true;
        step(&w, Some(kan), true, "領土");
    }

    /// `invalidate` の後は、関係が同じで `lookup_dirty` が下りていても 1 回だけ作り直す。世代番号は戻らない。
    #[test]
    fn invalidate_forces_one_rebuild_and_keeps_the_generation_increasing() {
        let mut w = load("japan_regions");
        let [toh, kan, chu] = ["TOH", "KAN", "CHU"].map(|t| tag(&w, t));
        let mut scene = Scene::default();
        scene.refresh(&w, Some(chu), Some(toh));
        let (first, old) = (scene.generation(), scene.anchor(kan));
        // ほかのモードを表示中に CHU が KAN に取り込まれ、`sync_world` がフラグを下ろした状態。
        let states: Vec<_> = w.states.iter().filter(|s| s.provinces.iter().any(|&p| w.province_owner(p) == chu)).map(|s| s.id).collect();
        for state in states {
            run(&mut w, SimCommand::SetOwner { state, realm: kan });
        }
        w.lookup_dirty = false;
        scene.invalidate();
        scene.invalidate();
        assert_eq!(scene.generation(), first, "作り直すのは refresh のとき");
        scene.refresh(&w, Some(chu), Some(toh));
        assert_eq!((scene.generation(), scene.center(), scene.anchor(chu)), (first + 1, Some(toh), None));
        assert_ne!(scene.anchor(kan), old, "線の端が新しい領土に合う");
        scene.refresh(&w, Some(chu), Some(toh));
        assert_eq!(scene.generation(), first + 1, "変化がなければ作り直さない");
    }

    /// 選んだ国が領土をすべて失ったら自国に戻る。線の端は、その国が所有する県の中にある。
    #[test]
    fn center_falls_back_home_and_link_ends_sit_on_own_land() {
        let mut w = load("japan_regions");
        let [toh, kan, chu] = ["TOH", "KAN", "CHU"].map(|t| tag(&w, t));
        let mut scene = Scene::default();
        scene.refresh(&w, Some(chu), Some(toh));
        assert_eq!(scene.center(), Some(chu));
        for r in w.realms.iter().filter(|r| r.id.0 != 0) {
            let uv = scene.anchor(r.id).expect("領土のある国には端の位置がある");
            assert_eq!(w.province_owner(w.pick_province_uv(uv[0], uv[1])), r.id, "{}", r.tag);
        }
        let states: Vec<_> = w.states.iter().filter(|s| s.provinces.iter().any(|&p| w.province_owner(p) == chu)).map(|s| s.id).collect();
        for state in states {
            run(&mut w, SimCommand::SetOwner { state, realm: kan });
        }
        scene.refresh(&w, Some(chu), Some(toh));
        assert_eq!((scene.center(), scene.anchor(chu)), (Some(toh), None));
        // 自国もない (観戦) なら中心なし。すべて無関係の色になる。
        scene.refresh(&w, None, None);
        assert_eq!(scene.center(), None);
        assert!(w.realms.iter().all(|r| scene.relation(r.id) == Relation::Neutral));
    }

    /// 中心の国の線を最後に (上に) 描き、記号どうしは重ならない。外交ルールのないシナリオでも戦争の線が出る。
    #[test]
    fn arcs_draw_center_links_on_top_and_keep_badges_apart() {
        let mut w = load("prototype");
        let tops: Vec<RealmId> = ["EJP", "CJP", "WJP", "KYU"].map(|t| tag(&w, t)).to_vec();
        for (i, &a) in tops.iter().enumerate() {
            for &b in &tops[i + 1..] {
                if !w.at_war(a, b) {
                    run(&mut w, SimCommand::DeclareWar { a, b });
                }
            }
        }
        let mut scene = Scene::default();
        scene.refresh(&w, None, Some(tops[0]));
        let camera = Camera2D::default();
        for size in [egui::vec2(1920.0, 1200.0), egui::vec2(844.0, 390.0)] {
            let view = OverlayView {
                camera: &camera,
                rect: Rect::from_min_size(Pos2::ZERO, size),
                map_size: (w.map_width, w.map_height),
            };
            let arcs = build_arcs(&view, &scene);
            assert_eq!(arcs.len(), 6, "{size:?}: 4 陣営の総当たり");
            assert!(arcs.windows(2).all(|p| p[0].link.center <= p[1].link.center), "中心の国の線は後");
            let badges: Vec<Rect> = arcs.iter().filter_map(|a| a.badge).collect();
            assert!(badges.len() >= 3, "{size:?}: {badges:?}");
            for (i, a) in badges.iter().enumerate() {
                assert!(badges[i + 1..].iter().all(|b| !a.intersects(*b)), "{size:?}: 記号が重なる");
            }
        }
    }

    /// 地図の継ぎ目をまたぐ値の平均は、継ぎ目の側になる。
    #[test]
    fn mean_coord_follows_the_wrap() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(mean_coord([0.2, 0.4].into_iter(), false), 0.3));
        assert!(near(mean_coord([0.2, 0.4].into_iter(), true), 0.3));
        assert!(near(mean_coord([0.9, 0.1].into_iter(), false), 0.5));
        let m = mean_coord([0.9, 0.1].into_iter(), true);
        assert!(near(m, 0.0) || near(m, 1.0), "{m}");
    }
}
