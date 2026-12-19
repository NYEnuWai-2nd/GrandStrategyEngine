//! M5a Step 2: 修正値の内訳カード (基礎値・出典ごとの寄与・残り日数・合計)。
//!
//! 上部バーの収入・県パネル・軍パネルの攻撃見通しや戦闘の攻防の数値を **タップ** すると開く小さなカード。
//! ホバーには依存しない (閉じるのも `×` / もう一度タップ / `Esc`)。値は [`World::modifier_breakdown_with_base`]
//! (コアが合成式で計算したもの) をそのまま並べ、GUI で式を再計算しない。内容は毎フレーム `World` から作るので、
//! 残り日数は時間が進むと減る。表示だけの状態で `World` にもセーブにも入らない。
//!
//! 構成 (上から): 見出し帯 (`×` 付き) → [陣営の切替 (見通しの攻め側・守り側。2 陣営のときだけ)] →
//! [対象数値の切替 (寄与がある数値だけ。2 つ以上のとき)] → 基礎値 → 寄与の行 (名前・出どころと残り日数・値) → 合計。
//! 圧縮レイアウト (`844×390`) では上部バーの下ではなく画面下中央に出し、左パネルと右下のマップモード帯を避ける。

use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use gsg_core::{
    compose_modifier, Fixed, ModifierBreakdown, ModifierContribution, ModifierKind, ModifierSource, ModifierTarget, RealmId,
    ResourceId, World,
};

use super::icons::{self, Icon as Picto};
use super::landmarks::tag_label;
use super::theme;
use super::widgets::{self, HoiTooltip};
use super::{loc, province_display, realm_display, UiMode};

/// 内訳の対象: 陣営と数値 (`resource` は資源を取る数値だけ意味を持つ)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BreakdownTarget {
    pub realm: RealmId,
    pub kind: ModifierKind,
    pub resource: ResourceId,
}

impl BreakdownTarget {
    /// 資源を取らない数値の `resource` は既定の資源に揃える。
    pub fn new(realm: RealmId, kind: ModifierKind, resource: ResourceId) -> Self {
        let t = ModifierTarget::with_resource(kind, resource);
        Self { realm, kind: t.kind, resource: t.resource }
    }

    /// 収入 (`resource_income`)。
    pub fn income(realm: RealmId, resource: ResourceId) -> Self {
        Self::new(realm, ModifierKind::ResourceIncome, resource)
    }

    /// 資源を取らない数値 (攻撃・防御・速度・補充)。
    pub fn of(realm: RealmId, kind: ModifierKind) -> Self {
        Self::new(realm, kind, ResourceId::MAIN)
    }

    pub fn target(self) -> ModifierTarget {
        ModifierTarget::with_resource(self.kind, self.resource)
    }
}

/// 開いているカード。`peer` は攻撃見通しから開いたときの相手の陣営 (カードの上で見比べられる)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BreakdownState {
    pub target: BreakdownTarget,
    pub peer: Option<RealmId>,
}

impl BreakdownState {
    pub fn new(target: BreakdownTarget) -> Self {
        Self { target, peer: None }
    }

    pub fn with_peer(mut self, peer: Option<RealmId>) -> Self {
        self.peer = peer.filter(|&p| p != self.target.realm);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
    Neutral,
}

impl Tone {
    fn color(self) -> Color32 {
        match self {
            Tone::Good => theme::POSITIVE,
            Tone::Bad => theme::DANGER,
            Tone::Neutral => theme::TEXT_PRIMARY,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    pub name: String,
    /// 出どころ・残り日数 (`東京（首都） / 残り 83 日`)。
    pub sub: Option<String>,
    pub value: String,
    pub tone: Tone,
    /// 期限つきの動的な修正値の残り日数 (テスト・表示の判断用)。
    pub remaining_days: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabView {
    pub state: BreakdownState,
    pub label: String,
    pub active: bool,
}

/// カードに出す内容 (画面を描くのに必要なものだけ。`World` から毎フレーム作る)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakdownView {
    /// 見出し左のピクトグラム (数値の種類ごと: 収入 = 物資・攻撃 = 剣・防御 = 盾・速度 = 羅針盤・編成費 / 補充 = 兜)。
    pub icon: Picto,
    pub title: String,
    pub realm_name: String,
    /// 陣営の切替 (攻め側・守り側。2 つのときだけ)。
    pub realms: Vec<TabView>,
    /// 対象数値の切替 (寄与がある数値だけ。1 つ以下なら空)。
    pub tabs: Vec<TabView>,
    /// 基礎値 (単位は付けない。単位は `unit_label` で見出し側に出し、数値の桁を縦に揃える)。
    pub base_text: String,
    pub rows: Vec<RowView>,
    /// 合計 (単位は付けない)。
    pub total_text: String,
    /// 単位の注記 (`（日次）`。日あたりの数値だけ。無ければ空)。基礎値・合計の見出しに添える。
    pub unit_label: &'static str,
    /// 合計の補足 (倍率が 0 に張り付く・下限や上限で止まる)。
    pub notes: Vec<String>,
}

/// 数値の表示 (`Fixed` の 10 進表記。整数は `.0` を付けて `14.0`、小数は 3 桁まで)。
pub fn num(v: Fixed) -> String {
    let s = v.to_string();
    if s.contains('.') {
        s
    } else {
        format!("{s}.0")
    }
}

/// 符号つきの数値 (`+2.0` / `-0.5`)。
fn signed(v: Fixed) -> String {
    if v >= Fixed::ZERO {
        format!("+{}", num(v))
    } else {
        num(v)
    }
}

/// 倍率の表示 (`+10%` / `-25%`)。
fn percent(mult: Fixed) -> String {
    let p = mult * Fixed::from_int(100);
    let s = p.to_string();
    if p >= Fixed::ZERO {
        format!("+{s}%")
    } else {
        format!("{s}%")
    }
}

/// 数値の短い名前 (タブ・見出し。文言の表 `modifier.target.<name>`)。
pub fn kind_label(kind: ModifierKind) -> String {
    let default = match kind {
        ModifierKind::UnitAttack => "攻撃",
        ModifierKind::UnitDefense => "防御",
        ModifierKind::UnitSpeed => "速度",
        ModifierKind::ResourceIncome => "収入",
        ModifierKind::RecruitCost => "編成費",
        ModifierKind::ReinforceRate => "補充",
    };
    loc::t(&format!("modifier.target.{}", kind.name()), default)
}

/// 資源を取る数値は、資源が 2 つ以上あるときだけ資源名を添える (`収入 (燃料)`)。
fn target_label(world: &World, t: ModifierTarget) -> String {
    let base = kind_label(t.kind);
    if t.kind.takes_resource() && world.catalog.resources.len() >= 2 {
        if let Some(r) = world.catalog.resource(t.resource) {
            return format!("{base} ({})", r.name);
        }
    }
    base
}

/// 日あたりの数値の注記。`/日` を数値の末尾に付けると行ごとに桁がずれるので、見出し側に 1 度だけ出す。
fn unit_label(kind: ModifierKind) -> &'static str {
    match kind {
        ModifierKind::ResourceIncome | ModifierKind::ReinforceRate => "（日次）",
        _ => "",
    }
}

/// 数値の種類を表す単色ピクトグラム (見出し左)。
pub fn kind_picto(kind: ModifierKind) -> Picto {
    match kind {
        ModifierKind::ResourceIncome => Picto::Supply,
        ModifierKind::UnitAttack => Picto::Swords,
        ModifierKind::UnitDefense => Picto::Shield,
        ModifierKind::UnitSpeed => Picto::Compass,
        ModifierKind::RecruitCost | ModifierKind::ReinforceRate => Picto::Helmet,
    }
}

/// その数値は大きいほど持ち主に有利か (編成費は小さいほど有利)。
fn higher_is_better(kind: ModifierKind) -> bool {
    kind != ModifierKind::RecruitCost
}

fn tone_of(kind: ModifierKind, add: Fixed, mult: Fixed) -> Tone {
    // 基礎値 1 に当てたときの合成後の増減 ((1 + add) × (1 + mult) − 1) で損得を決める。
    let net = (Fixed::ONE + add) * (Fixed::ONE + mult) - Fixed::ONE;
    match (net.cmp(&Fixed::ZERO), higher_is_better(kind)) {
        (std::cmp::Ordering::Equal, _) => Tone::Neutral,
        (std::cmp::Ordering::Greater, true) | (std::cmp::Ordering::Less, false) => Tone::Good,
        _ => Tone::Bad,
    }
}

/// 修正値が持ち主に不利な効果のほうが多いか (通知を赤にするかの判断。未知の id は `false`)。
pub fn is_detrimental(world: &World, id: &str) -> bool {
    let Some(m) = world.modifiers().index(id).and_then(|i| world.modifiers().get(i)) else {
        return false;
    };
    let (mut bad, mut good) = (0, 0);
    for e in &m.effects {
        match tone_of(e.target.kind, e.add, e.mult) {
            Tone::Bad => bad += 1,
            Tone::Good => good += 1,
            Tone::Neutral => {}
        }
    }
    bad > good
}

/// 修正値の表示名 (定義の `name` のキーを文言の表で引く。無ければ id)。
pub fn modifier_name(world: &World, id: &str) -> String {
    let key = world
        .modifiers()
        .index(id)
        .and_then(|i| world.modifiers().get(i))
        .map_or_else(|| format!("modifier.{id}"), |m| m.name.clone());
    loc::t(&key, id)
}

fn contribution_row(world: &World, kind: ModifierKind, c: &ModifierContribution, mode: UiMode) -> RowView {
    let sub = match &c.source {
        ModifierSource::ProvinceTag { province, tag } => {
            Some(format!("{}（{}）", province_display(world, *province, mode), tag_label(tag)))
        }
        // M5a Step 4: 臨時首都の修正値 (表示の作り込みは GUI 側の作業)。
        ModifierSource::TemporaryCapital { province } => {
            Some(format!("{}（{}）", province_display(world, *province, mode), super::landmarks::temporary_capital_label()))
        }
        ModifierSource::Active { origin } => {
            let left = match c.remaining_days {
                Some(d) => format!("残り {d} 日"),
                None => "期限なし".to_string(),
            };
            Some(if mode.is_developer() { format!("{left} ・ {origin}") } else { left })
        }
    };
    let value = match (c.add != Fixed::ZERO, c.mult != Fixed::ZERO) {
        (true, true) => format!("{} {}", signed(c.add), percent(c.mult)),
        (true, false) => signed(c.add),
        (false, true) => percent(c.mult),
        (false, false) => "±0".to_string(),
    };
    RowView {
        name: modifier_name(world, &c.modifier),
        sub,
        value,
        tone: tone_of(kind, c.add, c.mult),
        remaining_days: c.remaining_days,
    }
}

/// 基礎値つきの内訳。収入・編成費・補充は陣営の基礎値 (`World::modifier_base`)。
fn breakdown_of(world: &World, t: BreakdownTarget) -> ModifierBreakdown {
    world.modifier_breakdown(t.realm, t.target())
}

/// 攻撃見通しから開くカード: 攻め側の攻撃 → 守り側の防御の順で、いま寄与がある方を開く
/// (どちらにも無ければ攻め側の攻撃)。
pub fn outlook_state(world: &World, attacker: RealmId, defender: Option<RealmId>) -> BreakdownState {
    let atk = BreakdownState::new(BreakdownTarget::of(attacker, ModifierKind::UnitAttack)).with_peer(defender);
    if !breakdown_of(world, atk.target).contributions.is_empty() {
        return atk;
    }
    if let Some(d) = defender {
        let def = BreakdownState::new(BreakdownTarget::of(d, ModifierKind::UnitDefense)).with_peer(Some(attacker));
        if !breakdown_of(world, def.target).contributions.is_empty() {
            return def;
        }
    }
    atk
}

/// 陣営 `realm` で寄与がある (またはいま開いている) 数値の切替。
fn tabs_for(world: &World, state: BreakdownState) -> Vec<TabView> {
    let realm = state.target.realm;
    let mut out = Vec::new();
    for kind in ModifierKind::ALL {
        if !world.modifiers().affects(kind) {
            continue;
        }
        let resources: Vec<ResourceId> = if kind.takes_resource() {
            (0..world.catalog.resources.len().max(1)).map(|i| ResourceId(i as u16)).collect()
        } else {
            vec![ResourceId::MAIN]
        };
        for resource in resources {
            let target = BreakdownTarget::new(realm, kind, resource);
            let active = target == state.target;
            if active || !breakdown_of(world, target).contributions.is_empty() {
                out.push(TabView {
                    state: BreakdownState { target, peer: state.peer },
                    label: target_label(world, target.target()),
                    active,
                });
            }
        }
    }
    if out.len() < 2 {
        out.clear();
    }
    out
}

/// カードの内容を作る。
pub fn build_view(world: &World, state: BreakdownState, mode: UiMode) -> BreakdownView {
    let b = breakdown_of(world, state.target);
    let kind = state.target.kind;
    let rows: Vec<RowView> = b.contributions.iter().map(|c| contribution_row(world, kind, c, mode)).collect();

    // 合計の補足: 倍率が 0 以下に張り付く / 下限・上限で止まる。
    let mut notes = Vec::new();
    let raw = compose_modifier(b.base, b.total_add, b.total_mult, None, None);
    if !b.contributions.is_empty() {
        if b.total_mult <= -Fixed::ONE {
            notes.push("倍率の合計が -100% 以下のため 0 になります".to_string());
        }
        if let Some(lo) = b.min.filter(|&lo| raw < lo && b.value == lo) {
            notes.push(format!("下限 {} で止まっています", num(lo)));
        }
        if let Some(hi) = b.max.filter(|&hi| raw > hi && b.value == hi) {
            notes.push(format!("上限 {} で止まっています", num(hi)));
        }
    }

    // 陣営の切替 (見通しの攻め側・守り側)。切り替えても並びが入れ替わらないよう ID 順に並べる。
    let mut realms = Vec::new();
    if let Some(peer) = state.peer {
        let mut pair = [state.target.realm, peer];
        pair.sort();
        for realm in pair {
            let other = if realm == pair[0] { pair[1] } else { pair[0] };
            realms.push(TabView {
                state: BreakdownState { target: BreakdownTarget { realm, ..state.target }, peer: Some(other) },
                label: realm_display(world, realm, mode),
                active: realm == state.target.realm,
            });
        }
    }

    BreakdownView {
        icon: kind_picto(kind),
        title: if kind == ModifierKind::ResourceIncome {
            format!("{}（陣営全体）", target_label(world, state.target.target()))
        } else {
            target_label(world, state.target.target())
        },
        realm_name: realm_display(world, state.target.realm, mode),
        realms,
        tabs: tabs_for(world, state),
        base_text: num(b.base),
        rows,
        total_text: num(b.value),
        unit_label: unit_label(kind),
        notes,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakdownAction {
    None,
    Close,
    /// 別の数値・陣営に切り替える。
    Select(BreakdownState),
}

pub fn card_id() -> egui::Id {
    egui::Id::unique("gsg_breakdown_card")
}

/// カードの幅 (通常 `320`・圧縮 `300`。画面が狭ければ `画面幅 − 16`)。
pub fn card_width(screen_w: f32, compact: bool) -> f32 {
    let base = if compact { 75.0 * theme::U } else { 80.0 * theme::U };
    widgets::ceil4((screen_w - theme::MODAL_SCREEN_PAD).min(base)).max(theme::MIN_TOUCH * 8.0)
}

const ROW_H: f32 = 10.0 * theme::U;
const NOTE_LINE_H: f32 = 4.0 * theme::U;

/// 2 行の行 (名前 + 出どころ・残り日数、右端に値)。参照専用なので操作はない。
fn paint_row(ui: &mut egui::Ui, row: &RowView) {
    let h = if row.sub.is_some() { ROW_H } else { theme::MIN_TOUCH };
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, h));
    let painter = ui.painter();
    widgets::paint_row_divider(painter, rect);
    let value_font = theme::mono();
    let vw = widgets::text_width(painter, &row.value, &value_font);
    widgets::paint_text_right(painter, rect, rect.right() - theme::SPACE_SM, &row.value, &value_font, row.tone.color());
    let max_w = (rect.width() - 3.0 * theme::SPACE_SM - vw).max(20.0);
    let name = widgets::layout_truncated(painter, &row.name, &theme::body(), theme::TEXT_PRIMARY, max_w);
    match &row.sub {
        Some(sub) => {
            painter.galley(widgets::snap_pos(Pos2::new(rect.left() + theme::SPACE_SM, rect.top() + 3.0)), name, theme::TEXT_PRIMARY);
            let g = widgets::layout_truncated(painter, sub, &theme::small(), theme::TEXT_SECONDARY, max_w);
            painter.galley(widgets::snap_pos(Pos2::new(rect.left() + theme::SPACE_SM, rect.top() + 22.0)), g, theme::TEXT_SECONDARY);
        }
        None => {
            let pos = Pos2::new(rect.left() + theme::SPACE_SM, rect.center().y - name.size().y * 0.5);
            painter.galley(widgets::snap_pos(pos), name, theme::TEXT_PRIMARY);
        }
    }
}

/// `label … value` の 32 px 行。`strong` は合計行 (太い上線)。
fn paint_value_row(ui: &mut egui::Ui, label: &str, value: &str, color: Color32, strong: bool) {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    let painter = ui.painter();
    if strong {
        painter.line_segment([rect.left_top(), rect.right_top()], theme::PANEL_STROKE);
    }
    widgets::paint_text_left(painter, rect, rect.left() + theme::SPACE_SM, label, &theme::body(), theme::TEXT_SECONDARY);
    widgets::paint_text_right(painter, rect, rect.right() - theme::SPACE_SM, value, &theme::mono(), color);
}

/// 切替の 1 行 (均等割りのボタン。いま開いているものは黒反転)。押されたものを返す。
fn tab_row(ui: &mut egui::Ui, atlas: &icons::PictogramAtlas, salt: &str, tabs: &[TabView]) -> Option<BreakdownState> {
    let total = ui.available_width();
    let n = tabs.len().max(1) as f32;
    let each = (total / n).floor();
    let (y, x0) = (ui.cursor().top(), ui.cursor().left());
    let mut picked = None;
    for (i, tab) in tabs.iter().enumerate() {
        let w = if i + 1 == tabs.len() { total - each * (n - 1.0) } else { each };
        let r = Rect::from_min_size(Pos2::new(x0 + each * i as f32, y), Vec2::new(w, theme::MIN_TOUCH));
        let tip = HoiTooltip::new(tab.label.clone()).hint("タップで切り替え");
        if widgets::label_button(ui, (salt, i), atlas, r, None, &tab.label, tab.active, false, tip) && !tab.active {
            picked = Some(tab.state);
        }
    }
    ui.allocate_space(Vec2::new(total, theme::MIN_TOUCH));
    picked
}

/// 内訳カードを描く (`compact` なら画面下中央、そうでなければ上部バーの下の中央)。
pub fn card(ctx: &egui::Context, view: &BreakdownView, compact: bool) -> BreakdownAction {
    let atlas = icons::atlas(ctx);
    let screen = ctx.content_rect();
    let width = card_width(screen.width(), compact);
    let (anchor, offset, max_h) = if compact {
        // 上のトースト (`y = 76`・高さ 36) の下に収める。
        let top_limit = theme::TOAST_TOP_COMPACT + theme::MIN_TOUCH + 2.0 * theme::SPACE_XS;
        (egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, 0.0), (screen.height() - top_limit).max(theme::MIN_TOUCH * 6.0))
    } else {
        (
            egui::Align2::CENTER_TOP,
            egui::vec2(0.0, theme::LEFT_TOP),
            (screen.height() - theme::LEFT_TOP - theme::SPACE_MD).max(theme::MIN_TOUCH * 6.0),
        )
    };
    // 寄与の行を除いた固定部分の高さ (見出し・切替・基礎値・合計・補足・枠)。
    let fixed = theme::WIN_HEAD_H
        + if view.realms.is_empty() { 0.0 } else { theme::MIN_TOUCH }
        + if view.tabs.is_empty() { 0.0 } else { theme::MIN_TOUCH }
        + 2.0 * theme::INFO_ROW_H
        + NOTE_LINE_H * view.notes.len() as f32
        + 2.0 * theme::PANEL_BORDER_WIDTH
        + theme::SPACE_SM;
    let rows_max = (max_h - fixed).max(ROW_H);

    let mut action = BreakdownAction::None;
    egui::Area::new(card_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Foreground)
        .anchor(anchor, offset)
        .show(ctx, |ui| {
            widgets::bw_panel_frame().show(ui, |ui| {
                ui.set_width(width - 2.0 * theme::PANEL_BORDER_WIDTH);
                ui.set_max_height(screen.height());
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                if widgets::window_header(ui, &atlas, Some(view.icon), &view.title, Some(&view.realm_name), "bd_close", "内訳を閉じる (Esc)") {
                    action = BreakdownAction::Close;
                }
                if !view.realms.is_empty() {
                    if let Some(s) = tab_row(ui, &atlas, "bd_realm", &view.realms) {
                        action = BreakdownAction::Select(s);
                    }
                }
                if !view.tabs.is_empty() {
                    if let Some(s) = tab_row(ui, &atlas, "bd_tab", &view.tabs) {
                        action = BreakdownAction::Select(s);
                    }
                }
                egui::Frame::NONE.inner_margin(egui::Margin { left: 4, right: 4, top: 0, bottom: 4 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    let base_label = format!("基礎値{}", view.unit_label);
                    paint_value_row(ui, &base_label, &view.base_text, theme::TEXT_PRIMARY, false);
                    egui::ScrollArea::vertical().max_height(rows_max).auto_shrink([false, true]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        if view.rows.is_empty() {
                            let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
                            widgets::paint_text_left(
                                ui.painter(),
                                rect,
                                rect.left() + theme::SPACE_SM,
                                "いま効いている修正値はありません",
                                &theme::small(),
                                theme::TEXT_SECONDARY,
                            );
                        }
                        for row in &view.rows {
                            paint_row(ui, row);
                        }
                    });
                    let total_label = format!("合計{}", view.unit_label);
                    paint_value_row(ui, &total_label, &view.total_text, theme::TEXT_PRIMARY, true);
                    for note in &view.notes {
                        let rect = widgets::snap_rect(widgets::full_width_rect(ui, NOTE_LINE_H));
                        widgets::paint_text_left(ui.painter(), rect, rect.left() + theme::SPACE_SM, note, &theme::small(), theme::TEXT_SECONDARY);
                    }
                });
            });
        });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_shown_with_at_least_one_decimal_and_signs() {
        assert_eq!(num(Fixed::from_int(14)), "14.0");
        assert_eq!(num("0.05".parse().unwrap()), "0.05");
        assert_eq!(signed("2".parse().unwrap()), "+2.0");
        assert_eq!(signed("-0.5".parse().unwrap()), "-0.5");
        assert_eq!(percent("-0.25".parse().unwrap()), "-25%");
        assert_eq!(percent("0.1".parse().unwrap()), "+10%");
        assert_eq!(percent("0.125".parse().unwrap()), "+12.5%");
    }

    #[test]
    fn a_higher_recruit_cost_is_bad_and_a_higher_income_is_good() {
        let (z, up) = (Fixed::ZERO, Fixed::ONE);
        assert_eq!(tone_of(ModifierKind::ResourceIncome, up, z), Tone::Good);
        assert_eq!(tone_of(ModifierKind::RecruitCost, z, up), Tone::Bad);
        assert_eq!(tone_of(ModifierKind::RecruitCost, z, -up), Tone::Good);
        assert_eq!(tone_of(ModifierKind::UnitAttack, z, -up), Tone::Bad);
        assert_eq!(tone_of(ModifierKind::UnitAttack, z, z), Tone::Neutral);
    }

    #[test]
    fn card_widths_fit_the_phone_and_never_exceed_the_design_width() {
        assert_eq!(card_width(1280.0, false), 320.0);
        assert_eq!(card_width(844.0, true), 300.0);
        assert!(card_width(320.0, true) <= 320.0 - theme::MODAL_SCREEN_PAD);
        assert_eq!(card_width(844.0, true) % theme::U, 0.0);
    }

    #[test]
    fn every_modifier_kind_has_a_distinct_enough_pictogram_and_daily_units_are_in_the_label() {
        assert_eq!(kind_picto(ModifierKind::ResourceIncome), Picto::Supply);
        assert_eq!(kind_picto(ModifierKind::UnitAttack), Picto::Swords);
        assert_eq!(kind_picto(ModifierKind::UnitDefense), Picto::Shield);
        assert_eq!(kind_picto(ModifierKind::UnitSpeed), Picto::Compass);
        assert_eq!(kind_picto(ModifierKind::RecruitCost), Picto::Helmet);
        assert_eq!(kind_picto(ModifierKind::ReinforceRate), Picto::Helmet);
        for kind in ModifierKind::ALL {
            assert_ne!(kind_picto(kind), Picto::Ledger, "仮置きの帳簿アイコンは使わない");
        }
        assert_eq!(unit_label(ModifierKind::ResourceIncome), "（日次）");
        assert_eq!(unit_label(ModifierKind::UnitAttack), "");
    }

    #[test]
    fn a_peer_equal_to_the_realm_is_dropped() {
        let t = BreakdownTarget::of(RealmId(1), ModifierKind::UnitAttack);
        assert_eq!(BreakdownState::new(t).with_peer(Some(RealmId(1))).peer, None);
        assert_eq!(BreakdownState::new(t).with_peer(Some(RealmId(2))).peer, Some(RealmId(2)));
    }

    #[test]
    fn targets_without_a_resource_are_normalised() {
        let t = BreakdownTarget::new(RealmId(1), ModifierKind::UnitSpeed, ResourceId(3));
        assert_eq!(t.resource, ResourceId::MAIN);
        let t = BreakdownTarget::new(RealmId(1), ModifierKind::ResourceIncome, ResourceId(1));
        assert_eq!(t.resource, ResourceId(1));
    }
}

#[cfg(test)]
mod tone_tests {
    use super::*;

    #[test]
    fn tone_uses_the_combined_effect_of_add_and_mult() {
        let f = |s: &str| s.parse::<Fixed>().unwrap();
        // (1 − 0.2) × 1.5 = 1.2: 有利。
        assert_eq!(tone_of(ModifierKind::UnitAttack, f("-0.2"), f("0.5")), Tone::Good);
        assert_eq!(tone_of(ModifierKind::UnitAttack, Fixed::ZERO, f("-0.2")), Tone::Bad);
        // 編成費は下がるほど有利。
        assert_eq!(tone_of(ModifierKind::RecruitCost, Fixed::ZERO, f("-0.5")), Tone::Good);
        assert_eq!(tone_of(ModifierKind::UnitSpeed, Fixed::ZERO, Fixed::ZERO), Tone::Neutral);
    }
}
