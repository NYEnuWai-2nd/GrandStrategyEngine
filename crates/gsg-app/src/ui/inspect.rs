//! UI Rev4 Step 2: 統一インスペクトカード (内訳・修正値の出どころ・講和の受諾要因を 1 枚のカードで見せる)。
//!
//! - **PC**: 入口 (収入・要所・攻撃見通し・講和の行) にホバーすると、**カードが即プレビュー** で出る (操作は受けない)。
//!   クリック / 1 タップで **固定** (`×` が付き、中の行を押せる)。プレビューも固定も **同じ内容** を同じ関数
//!   ([`build`]) で作るので、「ホバーでしか見えない情報」は無い。タッチでは最初から 1 タップで固定。
//! - **ページ**: カードの中の行 (修正値の行・講和の要因の行) を押すと、**同じ枠の中** で次のページに切り替わる
//!   (新しい窓は開かない)。履歴は最大 [`MAX_PAGES`] ページで、見出し左の `←` で 1 つ前に戻る。`×` / `Esc` / 入口を
//!   もう一度押すと全体を閉じる。
//! - 用語集のような仕組みは作らない: 1 修正値 (出どころ) = 1 ページ、1 要因 = 1 ページで、1 行の決まりを添えるだけ。
//!
//! 表示だけの状態で `World` にもセーブにも入らない。内容は毎フレーム `World` から作るので、残り日数などは時間とともに動く。

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Sense, StrokeKind, Vec2};
use gsg_core::{ModifierSource, PeaceTerms, RealmId, World};

use super::breakdown::{self, BreakdownState};
use super::buildings::{self, BuildingRow, SlotsView};
use super::icons::{self, Icon as Picto};
use super::loc;
use super::diplomacy::{self, AllianceTerm};
use super::peace::{self, PeaceTerm};
use super::theme::{self, Icon};
use super::widgets::{self, HoiTooltip, TouchKind};
use super::UiMode;

/// 固定したカードの履歴の最大ページ数 (入口のページを含む)。
pub const MAX_PAGES: usize = 3;

/// カードの 1 ページ分の「何を見せるか」。`World` と合わせて [`build`] が [`CardView`] にする。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InspectPage {
    /// 数値の内訳 (基礎値・修正値ごとの寄与・合計)。
    Breakdown(BreakdownState),
    /// 内訳の中の 1 つの修正値 (出どころ・期限・効果・1 行の決まり)。
    Source { state: BreakdownState, modifier: String, source: ModifierSource },
    /// M7c-2: 県から見える、シナリオが宣言した数値の一覧 (支配国・ステート・県)。
    Stats { province: gsg_core::ProvinceId },
    /// M7d-1: 仕事の 1 日の進みを決めている数値の一覧 (2 つ以上あるとき)。
    ProjectSpeed { realm: RealmId, project: usize, target: gsg_core::ProjectTarget },
    /// M7d-2: 県から開く施設の一覧 (この県とステート)。`player` は始められるものへの入口に使う。
    Buildings { province: gsg_core::ProvinceId, player: Option<RealmId> },
    /// M7d-2: 施設 1 種の説明。
    Building { province: gsg_core::ProvinceId, place: gsg_core::ModifierPlace, building: usize },
    /// 講和の提案の受諾の見込みの内訳 (`proposer` が `target` に `terms` を提案したとき)。
    Peace { proposer: RealmId, target: RealmId, terms: PeaceTerms },
    /// 受諾の見込みの 1 要因 (値と 1 行の決まり)。
    PeaceTerm { proposer: RealmId, target: RealmId, terms: PeaceTerms, term: PeaceTerm },
    /// M6: 同盟の提案の受諾の見込みの内訳 (`proposer` が `target` に同盟を提案したとき)。
    Alliance { proposer: RealmId, target: RealmId },
    /// M6: 同盟の受諾の見込みの 1 要因 (値と 1 行の決まり)。
    AllianceTerm { proposer: RealmId, target: RealmId, term: AllianceTerm },
}

/// 数値の損得の色分け。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
    Neutral,
}

impl Tone {
    pub fn color(self) -> Color32 {
        match self {
            Tone::Good => theme::POSITIVE,
            Tone::Bad => theme::DANGER,
            Tone::Neutral => theme::TEXT_PRIMARY,
        }
    }
}

/// 2 行の行 (名前 + 出どころ・残り日数、右端に値)。`go` があれば固定したカードの中で押せる (右端に `›`)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    pub name: String,
    /// 出どころ・残り日数 (`東京（首都） / 残り 83 日`)。
    pub sub: Option<String>,
    pub value: String,
    pub tone: Tone,
    /// 期限つきの動的な修正値の残り日数 (テスト・表示の判断用)。
    pub remaining_days: Option<u64>,
    /// 押したときに切り替わる次のページ。
    pub go: Option<InspectPage>,
}

/// 切替 (均等割りのボタン。いま開いているものは黒反転)。押すと同じ階層のまま別のページに替わる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabView {
    pub page: InspectPage,
    pub label: String,
    pub active: bool,
}

/// カードの 1 行分の内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// `ラベル … 値` の 32 px 行。`strong` は合計行 (太い上線)。
    Value { label: String, value: String, tone: Tone, strong: bool },
    Row(RowView),
    /// 折り返す説明の文。`emphasis` は本文の大きさ・濃さ、そうでなければ小さく淡い補足。
    Text { text: String, tone: Tone, emphasis: bool },
    /// M7d-2: 区切りの見出し (薄い面)。
    Section(String),
    /// M7d-2: 枠の四角と数。
    Slots(SlotsView),
    /// M7d-2: 施設の 1 行。
    Building(BuildingRow),
    /// M7d-2: その場所で始められるものの一覧への入口。
    Jobs { place: super::projects::Place, label: String, value: String },
}

impl Line {
    pub fn text(text: impl Into<String>) -> Self {
        Line::Text { text: text.into(), tone: Tone::Neutral, emphasis: false }
    }

    pub fn value(label: impl Into<String>, value: impl Into<String>, tone: Tone, strong: bool) -> Self {
        Line::Value { label: label.into(), value: value.into(), tone, strong }
    }
}

/// カードに出す内容 (画面を描くのに必要なものだけ。`World` から毎フレーム作る)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardView {
    /// 見出し左のピクトグラム。
    pub icon: Picto,
    pub title: String,
    pub subtitle: Option<String>,
    /// 切替の段 (上から)。1 つ以下の段は作らない。
    pub switchers: Vec<Vec<TabView>>,
    /// 本体の上に固定で出す行 (基礎値など)。
    pub head: Vec<Line>,
    /// 長ければスクロールする本体。
    pub body: Vec<Line>,
    /// 本体の下に固定で出す行 (合計・補足など)。
    pub foot: Vec<Line>,
}

/// ページの内容を作る (プレビューも固定カードもこの 1 つの関数)。
pub fn build(world: &World, page: &InspectPage, mode: UiMode) -> CardView {
    match page {
        InspectPage::Breakdown(state) => breakdown::build_view(world, *state, mode),
        InspectPage::Source { state, modifier, source } => breakdown::source_view(world, *state, modifier, source, mode),
        InspectPage::Stats { province } => breakdown::stats_view(world, *province, mode),
        InspectPage::ProjectSpeed { realm, project, target } => breakdown::project_speed_view(world, *realm, *project, *target, mode),
        InspectPage::Buildings { province, player } => buildings::list_view(world, *province, *player, mode),
        InspectPage::Building { place, building, .. } => buildings::building_view(world, *place, *building, mode),
        InspectPage::Peace { proposer, target, terms } => peace::build_view(world, *proposer, *target, *terms, mode),
        InspectPage::PeaceTerm { proposer, target, terms, term } => {
            peace::term_view(world, *proposer, *target, *terms, *term, mode)
        }
        InspectPage::Alliance { proposer, target } => diplomacy::build_view(world, *proposer, *target, mode),
        InspectPage::AllianceTerm { proposer, target, term } => diplomacy::term_view(world, *proposer, *target, *term, mode),
    }
}

// ---------------------------------------------------------------------------
// 状態: 固定したページの履歴とホバーのプレビュー
// ---------------------------------------------------------------------------

/// カードの状態。`pinned` が固定したページの履歴 (最後が見えているページ)、`hover` はこのフレームで入口にホバーしているページ。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inspect {
    pinned: Vec<InspectPage>,
    hover: Option<InspectPage>,
    /// 閉じた直後に同じ入口へホバーしたままでもプレビューを出さないための印 (ホバーが外れたら消える)。
    suppress: Option<InspectPage>,
}

impl Inspect {
    /// 固定したカードが開いているか。
    pub fn is_open(&self) -> bool {
        !self.pinned.is_empty()
    }

    /// いま見えているページ。
    pub fn current(&self) -> Option<&InspectPage> {
        self.pinned.last()
    }

    /// 入口のページ (履歴の最初)。
    pub fn root(&self) -> Option<&InspectPage> {
        self.pinned.first()
    }

    /// 入口が数値の内訳なら、その状態 (入口のセルの押された見た目に使う)。
    pub fn root_breakdown(&self) -> Option<BreakdownState> {
        match self.root() {
            Some(InspectPage::Breakdown(s)) => Some(*s),
            _ => None,
        }
    }

    /// 履歴のページ数。
    #[cfg(test)]
    pub fn depth(&self) -> usize {
        self.pinned.len()
    }

    /// `←` で戻れるか。
    pub fn can_back(&self) -> bool {
        self.pinned.len() > 1
    }

    /// `page` を入口として固定する (履歴は作り直す)。
    pub fn pin(&mut self, page: InspectPage) {
        self.pinned.clear();
        self.pinned.push(page);
        self.hover = None;
        self.suppress = None;
    }

    /// 入口を押したとき: すでに同じ入口で開いていれば閉じ、そうでなければそれを固定する。
    pub fn toggle(&mut self, page: InspectPage) {
        if self.root() == Some(&page) {
            self.close();
        } else {
            self.pin(page);
        }
    }

    /// カードの中で次のページへ進む (履歴が `MAX_PAGES` を超えたら一番古いものを捨てる)。
    pub fn push(&mut self, page: InspectPage) {
        if self.current() == Some(&page) || self.pinned.is_empty() {
            return;
        }
        self.pinned.push(page);
        while self.pinned.len() > MAX_PAGES {
            self.pinned.remove(0);
        }
    }

    /// 見えているページを同じ階層の別ページに替える (切替)。
    pub fn select(&mut self, page: InspectPage) {
        if let Some(top) = self.pinned.last_mut() {
            *top = page;
        }
    }

    /// 1 つ前のページへ戻る。
    pub fn back(&mut self) {
        if self.pinned.len() > 1 {
            self.pinned.pop();
        }
    }

    /// 全体を閉じる。
    pub fn close(&mut self) {
        self.suppress = self.pinned.first().cloned();
        self.pinned.clear();
        // このフレームのうちは、閉じた入口へのホバーとみなす (同じフレームの `preview` が印を消して、すぐ開き直さないように)。
        self.hover = self.suppress.clone();
    }

    /// 対象が消えたページ (終わった戦争の講和の見込みなど) から先を捨てる。入口が消えたら閉じる。
    pub fn retain(&mut self, keep: impl Fn(&InspectPage) -> bool) {
        if let Some(i) = self.pinned.iter().position(|p| !keep(p)) {
            self.pinned.truncate(i);
        }
    }

    /// 対局の開始・やり直し・ロードで何も無い状態に戻す。
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// フレームの頭: ホバーの記録を捨てる (入口が毎フレーム書き直す)。
    pub fn begin_frame(&mut self) {
        self.hover = None;
    }

    /// 入口にホバーしているページを記録する。
    pub fn hover(&mut self, page: InspectPage) {
        self.hover = Some(page);
    }

    /// 出すべきプレビュー (固定したカードが無く、閉じた直後の同じ入口でもないとき)。
    pub fn preview(&mut self) -> Option<InspectPage> {
        if self.hover != self.suppress {
            self.suppress = None;
        }
        if self.is_open() || self.hover.is_none() || self.suppress.is_some() {
            return None;
        }
        self.hover.clone()
    }
}

/// カードの描き方。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardMode {
    /// ホバーのプレビュー (操作は受けない。`×` も `›` も無い)。
    Preview,
    /// 固定したカード。`can_back` なら見出し左に `←`。
    Pinned { can_back: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardAction {
    None,
    Close,
    Back,
    /// 同じ階層の別ページへ切り替える。
    Select(InspectPage),
    /// 次のページへ進む (履歴に積む)。
    Go(InspectPage),
    /// M7d-2: その場所で始められるものの一覧を開く。
    OpenProjects(super::projects::Place),
}

// ---------------------------------------------------------------------------
// 描画
// ---------------------------------------------------------------------------

pub fn card_id() -> egui::Id {
    egui::Id::unique("gsg_breakdown_card")
}

/// カードの幅 (通常 `320`・圧縮 `300`。画面が狭ければ `画面幅 − 16`)。
pub fn card_width(screen_w: f32, compact: bool) -> f32 {
    let base = if compact { 75.0 * theme::U } else { 80.0 * theme::U };
    widgets::ceil4((screen_w - theme::MODAL_SCREEN_PAD).min(base)).max(theme::MIN_TOUCH * 8.0)
}

const ROW_H: f32 = 10.0 * theme::U;
/// プレビューの最下段 (`クリックで固定`)。
const HINT_H: f32 = 6.0 * theme::U;
/// プレビューの最下段の文言。
#[cfg(test)]
pub const PREVIEW_HINT: &str = "クリックで固定";

/// [`PREVIEW_HINT`] の表示言語版。
pub fn preview_hint() -> String {
    loc::t("inspect.preview_hint", "クリックで固定")
}

fn text_font(emphasis: bool) -> egui::FontId {
    if emphasis {
        theme::body()
    } else {
        theme::small()
    }
}

fn text_color(tone: Tone, emphasis: bool) -> Color32 {
    match (tone, emphasis) {
        (Tone::Neutral, true) => theme::TEXT_PRIMARY,
        (Tone::Neutral, false) => theme::TEXT_SECONDARY,
        (t, _) => t.color(),
    }
}

fn line_h(painter: &egui::Painter, line: &Line, inner_w: f32) -> f32 {
    match line {
        Line::Value { .. } => theme::INFO_ROW_H,
        Line::Row(r) => {
            if r.sub.is_some() {
                ROW_H
            } else {
                theme::MIN_TOUCH
            }
        }
        Line::Text { text, emphasis, .. } => {
            let wrap = (inner_w - 2.0 * theme::SPACE_SM).max(40.0);
            let g = painter.layout(text.clone(), text_font(*emphasis), Color32::BLACK, wrap);
            widgets::ceil4(g.size().y) + 2.0 * theme::SPACE_XS
        }
        Line::Section(_) => theme::STRIP_H,
        Line::Slots(_) | Line::Jobs { .. } => theme::MIN_TOUCH,
        Line::Building(b) => b.height(),
    }
}

fn paint_value_line(ui: &mut egui::Ui, label: &str, value: &str, tone: Tone, strong: bool) {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    let painter = ui.painter();
    if strong {
        painter.line_segment([rect.left_top(), rect.right_top()], theme::PANEL_STROKE);
    }
    let value_font = theme::mono();
    let vw = widgets::text_width(painter, value, &value_font);
    widgets::paint_text_right(painter, rect, rect.right() - theme::SPACE_SM, value, &value_font, tone.color());
    let max_w = (rect.width() - 3.0 * theme::SPACE_SM - vw).max(20.0);
    let g = widgets::layout_truncated(painter, label, &theme::body(), theme::TEXT_SECONDARY, max_w);
    let pos = Pos2::new(rect.left() + theme::SPACE_SM, rect.center().y - g.size().y * 0.5);
    painter.galley(widgets::snap_pos(pos), g, theme::TEXT_SECONDARY);
}

fn paint_text_line(ui: &mut egui::Ui, line: &Line) {
    let Line::Text { text, tone, emphasis } = line else {
        return;
    };
    let w = ui.available_width();
    let h = line_h(ui.painter(), line, w);
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, h));
    let color = text_color(*tone, *emphasis);
    let g = ui.painter().layout(text.clone(), text_font(*emphasis), color, (rect.width() - 2.0 * theme::SPACE_SM).max(40.0));
    let pos = Pos2::new(rect.left() + theme::SPACE_SM, rect.top() + theme::SPACE_XS);
    ui.painter().galley(widgets::snap_pos(pos), g, color);
}

/// 行を描く。`interactive` で `go` のある行は押せる (右端に `›`)。押されたら次のページを返す。
fn paint_row(ui: &mut egui::Ui, row: &RowView, key: usize, interactive: bool) -> Option<InspectPage> {
    let h = if row.sub.is_some() { ROW_H } else { theme::MIN_TOUCH };
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, h));
    let tappable = interactive && row.go.is_some();
    let mut hot = false;
    let mut fired = false;
    if tappable {
        let t = widgets::touch(ui, rect, ("insp_row", key), HoiTooltip::new(row.name.clone()), TouchKind::Inspect);
        hot = t.hovered || t.pressed;
        fired = t.fired;
        if hot {
            widgets::paint_row_hover(ui.painter(), rect);
        }
    }
    let painter = ui.painter();
    widgets::paint_row_divider(painter, rect);
    let mut right = rect.right() - theme::SPACE_SM;
    if tappable {
        let color = if hot { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY };
        widgets::paint_chevron_right(painter, rect, right, color);
        right -= widgets::CHEVRON_SLOT;
    }
    let value_font = theme::mono();
    let vw = widgets::text_width(painter, &row.value, &value_font);
    widgets::paint_text_right(painter, rect, right, &row.value, &value_font, row.tone.color());
    let max_w = (right - rect.left() - 2.0 * theme::SPACE_SM - vw).max(20.0);
    let name = widgets::layout_truncated(painter, &row.name, &theme::body(), theme::TEXT_PRIMARY, max_w);
    match &row.sub {
        Some(sub) => {
            let top = rect.top() + 3.0;
            painter.galley(widgets::snap_pos(Pos2::new(rect.left() + theme::SPACE_SM, top)), name, theme::TEXT_PRIMARY);
            let g = widgets::layout_truncated(painter, sub, &theme::small(), theme::TEXT_SECONDARY, max_w);
            painter.galley(widgets::snap_pos(Pos2::new(rect.left() + theme::SPACE_SM, rect.top() + 22.0)), g, theme::TEXT_SECONDARY);
        }
        None => {
            let pos = Pos2::new(rect.left() + theme::SPACE_SM, rect.center().y - name.size().y * 0.5);
            painter.galley(widgets::snap_pos(pos), name, theme::TEXT_PRIMARY);
        }
    }
    if fired {
        row.go.clone()
    } else {
        None
    }
}

/// 区切りの見出し (薄い面)。
fn paint_section(ui: &mut egui::Ui, text: &str) {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::STRIP_H));
    ui.painter().rect_filled(rect, CornerRadius::ZERO, theme::SURFACE_SUNK);
    let max = (rect.width() - 2.0 * theme::SPACE_SM).max(20.0);
    let g = widgets::layout_truncated(ui.painter(), text, &theme::small(), theme::TEXT_SECONDARY, max);
    let pos = Pos2::new(rect.left() + theme::SPACE_SM, rect.center().y - g.size().y * 0.5);
    ui.painter().galley(widgets::snap_pos(pos), g, theme::TEXT_SECONDARY);
}

/// 始められるものの一覧への入口 (名前と件数の行)。押されたら `true`。
fn paint_jobs(ui: &mut egui::Ui, label: &str, value: &str, interactive: bool) -> bool {
    let row = RowView { name: label.to_string(), sub: None, value: value.to_string(), tone: Tone::Neutral, remaining_days: None, go: None };
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::MIN_TOUCH));
    let mut hot = false;
    let mut fired = false;
    if interactive {
        let tip = HoiTooltip::new(row.name.clone()).hint(loc::t("projects.open_hint", "タップで詳細を開く"));
        let t = widgets::touch(ui, rect, "insp_jobs", tip, TouchKind::Action);
        hot = t.hovered || t.pressed;
        fired = t.fired;
        if hot {
            widgets::paint_row_hover(ui.painter(), rect);
        }
    }
    let painter = ui.painter();
    painter.line_segment([rect.left_top(), rect.right_top()], theme::PANEL_STROKE);
    let mut right = rect.right() - theme::SPACE_SM;
    if interactive {
        let color = if hot { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY };
        widgets::paint_chevron_right(painter, rect, right, color);
        right -= widgets::CHEVRON_SLOT;
    }
    let atlas = icons::atlas(painter.ctx());
    let x = widgets::paint_row_icon(painter, &atlas, rect, Picto::Progress, theme::TEXT_PRIMARY);
    widgets::paint_text_right(painter, rect, right, &row.value, &theme::mono_small(), theme::TEXT_PRIMARY);
    let vw = widgets::text_width(painter, &row.value, &theme::mono_small());
    let max = (right - vw - theme::SPACE_SM - x).max(20.0);
    let g = widgets::layout_truncated(painter, &row.name, &theme::body(), theme::TEXT_PRIMARY, max);
    painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
    fired
}

fn paint_line(ui: &mut egui::Ui, line: &Line, key: usize, interactive: bool) -> Option<CardAction> {
    match line {
        Line::Value { label, value, tone, strong } => {
            paint_value_line(ui, label, value, *tone, *strong);
            None
        }
        Line::Row(row) => paint_row(ui, row, key, interactive).map(CardAction::Go),
        Line::Text { .. } => {
            paint_text_line(ui, line);
            None
        }
        Line::Section(text) => {
            paint_section(ui, text);
            None
        }
        Line::Slots(slots) => {
            buildings::paint_slots(ui, slots);
            None
        }
        Line::Building(row) => buildings::paint_building_row(ui, row, key, interactive).map(CardAction::Go),
        Line::Jobs { place, label, value } => {
            paint_jobs(ui, label, value, interactive).then_some(CardAction::OpenProjects(*place))
        }
    }
}

/// 切替の 1 段 (均等割り)。`interactive` でなければ見た目だけ (プレビュー)。押されたページを返す。
fn tab_row(ui: &mut egui::Ui, atlas: &icons::PictogramAtlas, salt: usize, tabs: &[TabView], interactive: bool) -> Option<InspectPage> {
    let total = ui.available_width();
    let n = tabs.len().max(1) as f32;
    let each = (total / n).floor();
    let (y, x0) = (ui.cursor().top(), ui.cursor().left());
    let mut picked = None;
    for (i, tab) in tabs.iter().enumerate() {
        let w = if i + 1 == tabs.len() { total - each * (n - 1.0) } else { each };
        let r = Rect::from_min_size(Pos2::new(x0 + each * i as f32, y), Vec2::new(w, theme::MIN_TOUCH));
        if interactive {
            let tip = HoiTooltip::new(tab.label.clone()).hint(loc::t("inspect.tab_hint", "タップで切り替え"));
            if widgets::label_button(ui, ("insp_tab", salt, i), atlas, r, None, &tab.label, tab.active, false, tip) && !tab.active {
                picked = Some(tab.page.clone());
            }
        } else {
            let r = widgets::snap_rect(r);
            let look = widgets::cell_look(tab.active, false, false);
            widgets::paint_cell(ui.painter(), r, look);
            widgets::paint_glyph_label(ui.painter(), atlas, r, None, &tab.label, &theme::body(), look.fg);
        }
    }
    ui.allocate_space(Vec2::new(total, theme::MIN_TOUCH));
    picked
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeaderAction {
    None,
    Close,
    Back,
}

/// 黒地反転の見出し帯。固定のときだけ右端に `×`、履歴があれば左端に `←`。
fn header(ui: &mut egui::Ui, atlas: &icons::PictogramAtlas, view: &CardView, mode: CardMode) -> HeaderAction {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::WIN_HEAD_H));
    let mut action = HeaderAction::None;
    let pinned = matches!(mode, CardMode::Pinned { .. });
    let can_back = matches!(mode, CardMode::Pinned { can_back: true });
    let btn = |left: f32| Rect::from_min_size(Pos2::new(left, rect.top()), Vec2::splat(theme::CLOSE_BTN));
    let close_r = btn(rect.right() - theme::CLOSE_BTN);
    let back_r = btn(rect.left());

    let back_resp = can_back.then(|| {
        let resp = ui.interact(back_r, ui.scope_id().with("insp_back"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, loc::t("inspect.back", "前のページへ戻る")));
        resp
    });
    let close_resp = pinned.then(|| {
        let resp = ui.interact(close_r, ui.scope_id().with("insp_close"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, loc::t("hud.close_esc", "閉じる (Esc)")));
        resp
    });

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, theme::HEADER_BG);
    painter.rect_stroke(rect, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
    let mut x = rect.left() + theme::SPACE_SM;
    if can_back {
        x = back_r.right() + theme::SPACE_XS;
    }
    let ic_r = Rect::from_center_size(Pos2::new(x + 8.0, rect.center().y), Vec2::splat(16.0));
    icons::paint_icon(painter, atlas, view.icon, ic_r, theme::HEADER_FG);
    x += 16.0 + theme::SPACE_SM;
    let max_text_right = if pinned { close_r.left() - theme::SPACE_XS } else { rect.right() - theme::SPACE_SM };
    let sub_font = theme::small();
    let sub_w = view.subtitle.as_deref().map_or(0.0, |s| widgets::text_width(painter, s, &sub_font) + theme::SPACE_SM);
    let title_max = (max_text_right - x - sub_w).max(20.0);
    let title_g = widgets::layout_truncated(painter, &view.title, &theme::large(), theme::HEADER_FG, title_max);
    let title_w = title_g.size().x;
    painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - title_g.size().y * 0.5)), title_g, theme::HEADER_FG);
    x += title_w + theme::SPACE_SM;
    if let Some(sub) = &view.subtitle {
        let rem = (max_text_right - x).max(0.0);
        if rem > 6.0 {
            let g = widgets::layout_truncated(painter, sub, &sub_font, theme::HEADER_MUTED, rem);
            painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, theme::HEADER_MUTED);
        }
    }
    let paint_btn = |r: Rect, hovered: bool, paint: &dyn Fn(Rect, Color32)| {
        let (bg, fg) = if hovered {
            (theme::SURFACE_BG, theme::TEXT_PRIMARY)
        } else {
            (theme::HEADER_BG, theme::HEADER_FG)
        };
        painter.rect_filled(r, CornerRadius::ZERO, bg);
        painter.rect_stroke(r, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
        paint(r, fg);
    };
    if let Some(resp) = back_resp {
        paint_btn(back_r, resp.hovered(), &|r, fg| widgets::paint_arrow_left_icon(painter, r, fg));
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(loc::t("inspect.back", "前のページへ戻る")).clicked() {
            action = HeaderAction::Back;
        }
    }
    if let Some(resp) = close_resp {
        paint_btn(close_r, resp.hovered(), &|r, fg| theme::paint_icon(painter, r, Icon::Close, fg));
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(loc::t("hud.close_esc", "閉じる (Esc)")).clicked() {
            action = HeaderAction::Close;
        }
    }
    action
}

/// 左に出ている枠 (軍・県パネル、外交・決定のポップアップ) の右端 + 余白。デスクトップでカードがこれらに重ならないようにする。
fn left_limit(ctx: &egui::Context) -> f32 {
    let gap = theme::SPACE_SM;
    [
        (egui::Order::Middle, super::hud::army_panel_id()),
        (egui::Order::Middle, super::hud::province_panel_id()),
        (egui::Order::Foreground, super::hud::diplomacy_popup_id()),
        (egui::Order::Foreground, super::screens::decisions_popup_id()),
        (egui::Order::Foreground, super::projects::popup_id()),
    ]
    .into_iter()
    .filter_map(|(order, id)| widgets::visible_rect(ctx, order, id))
    .map(|r| r.right() + gap)
    .fold(0.0, f32::max)
}

/// カードを描く (`compact` なら画面下中央、そうでなければ上部バーの下の中央。左の枠があればその右へずらす)。
pub fn card(ctx: &egui::Context, view: &CardView, compact: bool, mode: CardMode) -> CardAction {
    let atlas = icons::atlas(ctx);
    let screen = ctx.content_rect();
    let width = card_width(screen.width(), compact);
    let max_h = if compact {
        // 上のトースト (`y = 76`・高さ 36) の下に収める。
        let top_limit = theme::TOAST_TOP_COMPACT + theme::MIN_TOUCH + 2.0 * theme::SPACE_XS;
        (screen.height() - top_limit).max(theme::MIN_TOUCH * 6.0)
    } else {
        (screen.height() - theme::LEFT_TOP - theme::SPACE_MD).max(theme::MIN_TOUCH * 6.0)
    };
    let interactive = matches!(mode, CardMode::Pinned { .. });
    // 本体の高さの上限 = 画面 − 固定部分 (見出し・切替・上下の固定行・枠)。
    let inner_w = width - 2.0 * theme::PANEL_BORDER_WIDTH - 8.0;
    let measure = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("gsg_measure_inspect")));
    let fixed_lines: f32 = view.head.iter().chain(&view.foot).map(|l| line_h(&measure, l, inner_w)).sum();
    let fixed = theme::WIN_HEAD_H
        + theme::MIN_TOUCH * view.switchers.len() as f32
        + fixed_lines
        + if interactive { 0.0 } else { HINT_H }
        + 2.0 * theme::PANEL_BORDER_WIDTH
        + theme::SPACE_SM;
    let body_max = (max_h - fixed).max(ROW_H);

    let mut action = CardAction::None;
    let area = egui::Area::new(card_id())
        .fade_in(false)
        .movable(false)
        .interactable(interactive)
        .order(egui::Order::Foreground);
    let safe = theme::safe_insets(ctx);
    let area = if compact {
        area.anchor(egui::Align2::CENTER_BOTTOM, safe.offset_for(egui::Align2::CENTER_BOTTOM))
    } else {
        let centered = ((screen.width() - width) * 0.5).floor();
        let x = centered.max(left_limit(ctx)).min(screen.width() - safe.right - width - theme::SPACE_XS).max(safe.left);
        area.pivot(egui::Align2::LEFT_TOP).fixed_pos(Pos2::new(widgets::snap(x), safe.top + theme::LEFT_TOP))
    };
    area.show(ctx, |ui| {
        widgets::bw_panel_frame().show(ui, |ui| {
            ui.set_width(width - 2.0 * theme::PANEL_BORDER_WIDTH);
            ui.set_max_height(screen.height());
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            match header(ui, &atlas, view, mode) {
                HeaderAction::None => {}
                HeaderAction::Close => action = CardAction::Close,
                HeaderAction::Back => action = CardAction::Back,
            }
            for (i, tabs) in view.switchers.iter().enumerate() {
                if let Some(page) = tab_row(ui, &atlas, i, tabs, interactive) {
                    action = CardAction::Select(page);
                }
            }
            egui::Frame::NONE.inner_margin(egui::Margin { left: 4, right: 4, top: 0, bottom: 4 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let mut key = 0;
                for line in &view.head {
                    if let Some(a) = paint_line(ui, line, key, interactive) {
                        action = a;
                    }
                    key += 1;
                }
                egui::ScrollArea::vertical().max_height(body_max).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for line in &view.body {
                        if let Some(a) = paint_line(ui, line, key, interactive) {
                            action = a;
                        }
                        key += 1;
                    }
                });
                for line in &view.foot {
                    if let Some(a) = paint_line(ui, line, key, interactive) {
                        action = a;
                    }
                    key += 1;
                }
                if !interactive {
                    let rect = widgets::snap_rect(widgets::full_width_rect(ui, HINT_H));
                    widgets::paint_text_left(ui.painter(), rect, rect.left() + theme::SPACE_SM, &preview_hint(), &theme::small(), theme::TEXT_SECONDARY);
                }
            });
        });
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use gsg_core::{ModifierKind, ResourceId};

    use breakdown::BreakdownTarget;

    fn bd(realm: u16, kind: ModifierKind) -> InspectPage {
        InspectPage::Breakdown(BreakdownState::new(BreakdownTarget::of(RealmId(realm), kind)))
    }

    fn peace_page(terms: PeaceTerms) -> InspectPage {
        InspectPage::Peace { proposer: RealmId(1), target: RealmId(2), terms }
    }

    #[test]
    fn card_widths_fit_the_phone_and_never_exceed_the_design_width() {
        assert_eq!(card_width(1280.0, false), 320.0);
        assert_eq!(card_width(844.0, true), 300.0);
        assert!(card_width(320.0, true) <= 320.0 - theme::MODAL_SCREEN_PAD);
        assert_eq!(card_width(844.0, true) % theme::U, 0.0);
    }

    #[test]
    fn toggling_the_same_entry_closes_and_a_different_one_replaces() {
        let mut s = Inspect::default();
        let a = bd(1, ModifierKind::UnitAttack);
        let b = bd(1, ModifierKind::UnitDefense);
        s.toggle(a.clone());
        assert_eq!(s.current(), Some(&a));
        s.toggle(a.clone());
        assert!(!s.is_open());
        s.toggle(a);
        s.toggle(b.clone());
        assert_eq!(s.current(), Some(&b));
        assert_eq!(s.depth(), 1);
    }

    #[test]
    fn the_history_keeps_three_pages_and_back_pops_one() {
        let mut s = Inspect::default();
        let pages = [
            bd(1, ModifierKind::UnitAttack),
            bd(1, ModifierKind::UnitDefense),
            bd(1, ModifierKind::UnitSpeed),
            bd(1, ModifierKind::RecruitCost),
        ];
        s.pin(pages[0].clone());
        assert!(!s.can_back());
        s.push(pages[1].clone());
        s.push(pages[2].clone());
        assert_eq!(s.depth(), 3);
        assert_eq!(s.root(), Some(&pages[0]));
        s.push(pages[3].clone());
        assert_eq!(s.depth(), MAX_PAGES, "4 ページ目で一番古いものを捨てる");
        assert_eq!(s.root(), Some(&pages[1]));
        assert_eq!(s.current(), Some(&pages[3]));
        s.back();
        assert_eq!(s.current(), Some(&pages[2]));
        s.back();
        s.back();
        assert_eq!(s.depth(), 1, "最後の 1 ページは戻っても残る");
        assert!(!s.can_back());
        // 同じページをもう一度積んでも増えない。
        s.push(pages[1].clone());
        assert_eq!(s.depth(), 1);
    }

    #[test]
    fn retain_drops_the_first_stale_page_and_everything_after_it() {
        let mut s = Inspect::default();
        let a = bd(1, ModifierKind::UnitAttack);
        s.pin(a.clone());
        s.push(peace_page(PeaceTerms::White));
        s.push(bd(1, ModifierKind::UnitDefense));
        s.retain(|p| !matches!(p, InspectPage::Peace { .. }));
        assert_eq!(s.depth(), 1);
        assert_eq!(s.current(), Some(&a));
        // 入口が消えたら閉じる。
        s.pin(peace_page(PeaceTerms::CedeOccupied));
        s.retain(|p| !matches!(p, InspectPage::Peace { .. }));
        assert!(!s.is_open());
    }

    #[test]
    fn select_replaces_the_visible_page_only() {
        let mut s = Inspect::default();
        s.pin(bd(1, ModifierKind::UnitAttack));
        s.push(bd(1, ModifierKind::UnitDefense));
        s.select(bd(1, ModifierKind::UnitSpeed));
        assert_eq!(s.depth(), 2);
        assert_eq!(s.current(), Some(&bd(1, ModifierKind::UnitSpeed)));
        assert_eq!(s.root(), Some(&bd(1, ModifierKind::UnitAttack)));
    }

    #[test]
    fn the_preview_shows_only_while_nothing_is_pinned_and_not_right_after_closing() {
        let mut s = Inspect::default();
        let a = bd(1, ModifierKind::UnitAttack);
        assert_eq!(s.preview(), None);
        s.hover(a.clone());
        assert_eq!(s.preview(), Some(a.clone()), "固定が無ければホバーで即プレビュー");
        s.pin(a.clone());
        s.begin_frame();
        s.hover(a.clone());
        assert_eq!(s.preview(), None, "固定したあとはプレビューを重ねない");
        s.close();
        s.begin_frame();
        s.hover(a.clone());
        assert_eq!(s.preview(), None, "閉じた直後は同じ入口へホバーしたままでも再プレビューしない");
        s.begin_frame();
        assert_eq!(s.preview(), None);
        s.hover(a.clone());
        assert_eq!(s.preview(), Some(a), "ホバーが外れたあとはまたプレビューできる");
    }

    #[test]
    fn root_breakdown_is_only_for_breakdown_roots() {
        let mut s = Inspect::default();
        assert_eq!(s.root_breakdown(), None);
        s.pin(peace_page(PeaceTerms::White));
        assert_eq!(s.root_breakdown(), None);
        let state = BreakdownState::new(BreakdownTarget::income(RealmId(1), ResourceId::MAIN));
        s.pin(InspectPage::Breakdown(state));
        assert_eq!(s.root_breakdown(), Some(state));
        s.close();
        assert_eq!(s.root_breakdown(), None);
        s.pin(peace_page(PeaceTerms::CedeOccupied));
        s.reset();
        assert!(!s.is_open());
    }
}
