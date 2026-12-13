//! 直角・1 px 線・4 px 格子で組む小さな部品 (セル・ボタン・表の行・色見本)。
//!
//! egui 標準のウィジェットは余白や角を自動で決めるので、上部バーのような「寸法が規則で決まる」
//! 要素は、ここで文字の幅を測って矩形を並べ、`Painter` で直接描く。クリックは `Ui::interact` で取る
//! (マウス・タッチのどちらでも同じ)。座標は画素の格子に丸める。

use std::sync::Arc;

use eframe::egui::{self, Color32, FontId, Galley, Pos2, Rect, Response, Sense, Stroke, StrokeKind};

use super::theme::{self, Icon};

/// 同じフォント・色でひと続きに描く文字列。
#[derive(Clone, Debug)]
pub struct Run {
    pub text: String,
    pub font: FontId,
    pub color: Color32,
}

impl Run {
    pub fn new(text: impl Into<String>, font: FontId, color: Color32) -> Self {
        Self { text: text.into(), font, color }
    }
}

/// セルの内容の並べ方。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
}

/// 区切り線をどちら側に引くか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    None,
}

/// 上部バーなどに並べる 1 つのセル。
#[derive(Clone, Debug)]
pub struct Cell {
    pub runs: Vec<Run>,
    /// 文字の前に出す色見本 (陣営色)。
    pub swatch: Option<Color32>,
    pub icon: Option<(Icon, Color32)>,
    pub fill: Color32,
    pub min_width: f32,
    pub align: Align,
    pub edge: Edge,
    /// `Some` のときクリックできる (キーはセルごとに一意)。
    pub key: Option<&'static str>,
    pub tooltip: Option<String>,
    /// セルの下端に引く進み具合の細い帯 (0.0..=1.0)。
    pub meter: Option<f32>,
}

impl Cell {
    pub fn new(fill: Color32) -> Self {
        Self {
            runs: Vec::new(),
            swatch: None,
            icon: None,
            fill,
            min_width: 0.0,
            align: Align::Left,
            edge: Edge::Right,
            key: None,
            tooltip: None,
            meter: None,
        }
    }

    pub fn meter(mut self, ratio: f32) -> Self {
        self.meter = Some(ratio.clamp(0.0, 1.0));
        self
    }

    pub fn run(mut self, text: impl Into<String>, font: FontId, color: Color32) -> Self {
        self.runs.push(Run::new(text, font, color));
        self
    }

    pub fn swatch(mut self, color: Color32) -> Self {
        self.swatch = Some(color);
        self
    }

    pub fn icon(mut self, icon: Icon, color: Color32) -> Self {
        self.icon = Some((icon, color));
        self
    }

    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }

    pub fn centered(mut self) -> Self {
        self.align = Align::Center;
        self
    }

    pub fn edge(mut self, edge: Edge) -> Self {
        self.edge = edge;
        self
    }

    pub fn key(mut self, key: &'static str) -> Self {
        self.key = Some(key);
        self
    }

    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = Some(text.into());
        self
    }
}

/// 画素の格子に丸める。
pub fn snap(v: f32) -> f32 {
    v.round()
}

pub fn snap_pos(p: Pos2) -> Pos2 {
    Pos2::new(snap(p.x), snap(p.y))
}

/// 文字列を 1 行で配置したときの `Galley`。
pub fn layout(painter: &egui::Painter, text: &str, font: &FontId, color: Color32) -> Arc<Galley> {
    painter.layout_no_wrap(text.to_owned(), font.clone(), color)
}

/// 文字列の幅 (1 行)。
pub fn text_width(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    layout(painter, text, font, Color32::BLACK).size().x
}

/// 幅 `max_w` に収まらなければ末尾を「…」で省く 1 行の `Galley`。
pub fn layout_truncated(painter: &egui::Painter, text: &str, font: &FontId, color: Color32, max_w: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(font.clone(), color),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(1.0));
    painter.layout_job(job)
}

/// `rect` の縦中央・左端 (`x`) に文字列を描き、描いた幅を返す。
pub fn paint_text_left(painter: &egui::Painter, rect: Rect, x: f32, text: &str, font: &FontId, color: Color32) -> f32 {
    let galley = layout(painter, text, font, color);
    let size = galley.size();
    painter.galley(snap_pos(Pos2::new(x, rect.center().y - size.y / 2.0)), galley, color);
    size.x
}

/// `rect` の縦中央・右端 (`right`) に文字列を描く。
pub fn paint_text_right(painter: &egui::Painter, rect: Rect, right: f32, text: &str, font: &FontId, color: Color32) {
    let galley = layout(painter, text, font, color);
    let size = galley.size();
    painter.galley(snap_pos(Pos2::new(right - size.x, rect.center().y - size.y / 2.0)), galley, color);
}

/// `rect` の中央に文字列を描く。
pub fn paint_text_center(painter: &egui::Painter, rect: Rect, text: &str, font: &FontId, color: Color32) {
    let galley = layout(painter, text, font, color);
    let size = galley.size();
    painter.galley(snap_pos(rect.center() - size / 2.0), galley, color);
}

/// 色見本 (直角の四角と 1 px の枠) を `rect` に描く。
pub fn paint_swatch(painter: &egui::Painter, rect: Rect, color: Color32, outline: Color32) {
    painter.rect_filled(rect, theme::CORNER_RADIUS, color);
    painter.rect_stroke(rect, theme::CORNER_RADIUS, Stroke::new(1.0, outline), StrokeKind::Inside);
}

/// 縦中央に置く色見本の矩形。
pub fn swatch_rect(row: Rect, x: f32) -> Rect {
    Rect::from_min_size(snap_pos(Pos2::new(x, row.center().y - theme::SWATCH / 2.0)), egui::vec2(theme::SWATCH, theme::SWATCH))
}

/// 1 px の外枠を指定した辺にだけ引く (`[上, 右, 下, 左]`)。線は `rect` の内側の画素に引く。
pub fn paint_edges(painter: &egui::Painter, rect: Rect, edges: [bool; 4], color: Color32) {
    let stroke = Stroke::new(1.0, color);
    let (l, r, t, b) = (rect.left() + 0.5, rect.right() - 0.5, rect.top() + 0.5, rect.bottom() - 0.5);
    if edges[0] {
        painter.line_segment([Pos2::new(rect.left(), t), Pos2::new(rect.right(), t)], stroke);
    }
    if edges[1] {
        painter.line_segment([Pos2::new(r, rect.top()), Pos2::new(r, rect.bottom())], stroke);
    }
    if edges[2] {
        painter.line_segment([Pos2::new(rect.left(), b), Pos2::new(rect.right(), b)], stroke);
    }
    if edges[3] {
        painter.line_segment([Pos2::new(l, rect.top()), Pos2::new(l, rect.bottom())], stroke);
    }
}

/// 1 px の外枠 (4 辺)。
pub fn paint_frame(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(rect, theme::CORNER_RADIUS, theme::BORDER_STROKE, StrokeKind::Inside);
}

const RUN_GAP: f32 = theme::SPACE_SM;

/// セルの幅 (文字・色見本・アイコン・余白を含む)。
pub fn cell_width(painter: &egui::Painter, cell: &Cell) -> f32 {
    let mut w = 0.0;
    if cell.swatch.is_some() {
        w += theme::SWATCH + theme::SPACE_SM;
    }
    if cell.icon.is_some() {
        w += theme::SPACE_MD;
    }
    for (i, run) in cell.runs.iter().enumerate() {
        if i > 0 {
            w += RUN_GAP;
        }
        w += text_width(painter, &run.text, &run.font);
    }
    let pad = if cell.align == Align::Center && cell.min_width > 0.0 { 0.0 } else { 2.0 * theme::CELL_PAD };
    snap((w + pad).max(cell.min_width))
}

/// セルを `rect` に描き、クリックできるセルなら `Response` を返す。
pub fn paint_cell(ui: &mut egui::Ui, rect: Rect, cell: &Cell, index: usize) -> Option<Response> {
    let response = cell.key.map(|key| {
        let r = ui.interact(rect, ui.scope_id().with((key, index)), Sense::click());
        r.widget_info(|| {
            let label = cell.runs.first().map_or("", |r| r.text.as_str());
            egui::WidgetInfo::labeled(egui::Role::Button, true, label)
        });
        r
    });
    let hovered = response.as_ref().is_some_and(|r| r.hovered());
    let fill = if hovered && (cell.fill == theme::SURFACE_BG || cell.fill == theme::BAR_BG) {
        theme::SUBTLE_BG
    } else {
        cell.fill
    };
    let painter = ui.painter();
    painter.rect_filled(rect, theme::CORNER_RADIUS, fill);
    if let Some(ratio) = cell.meter {
        let track = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - theme::U), Pos2::new(rect.right() - 1.0, rect.bottom()));
        painter.rect_filled(track, theme::CORNER_RADIUS, theme::DIVIDER);
        let fill_w = snap(track.width() * ratio);
        painter.rect_filled(Rect::from_min_size(track.min, egui::vec2(fill_w, track.height())), theme::CORNER_RADIUS, theme::ACCENT);
    }
    match cell.edge {
        Edge::Right => paint_edges(painter, rect, [false, true, false, false], theme::BORDER),
        Edge::Left => paint_edges(painter, rect, [false, false, false, true], theme::BORDER),
        Edge::None => {}
    }

    // 内容の幅を測って、左揃え (左の余白) か中央に置く。
    let content_w = {
        let mut w = 0.0;
        if cell.swatch.is_some() {
            w += theme::SWATCH + theme::SPACE_SM;
        }
        if cell.icon.is_some() {
            w += theme::SPACE_MD;
        }
        for (i, run) in cell.runs.iter().enumerate() {
            if i > 0 {
                w += RUN_GAP;
            }
            w += text_width(painter, &run.text, &run.font);
        }
        w
    };
    let mut x = match cell.align {
        Align::Left => rect.left() + theme::CELL_PAD,
        Align::Center => rect.center().x - content_w / 2.0,
    };
    x = snap(x);
    if let Some(color) = cell.swatch {
        let outline = if fill == theme::HEADER_BG || fill == theme::DANGER_BG { theme::HEADER_FG } else { theme::BORDER };
        paint_swatch(painter, swatch_rect(rect, x), color, outline);
        x += theme::SWATCH + theme::SPACE_SM;
    }
    if let Some((icon, color)) = cell.icon {
        let box_rect = Rect::from_center_size(Pos2::new(x + theme::SPACE_MD / 2.0, rect.center().y), egui::vec2(theme::ICON_BOX, theme::ICON_BOX));
        theme::paint_icon(painter, box_rect, icon, color);
        x += theme::SPACE_MD;
    }
    for (i, run) in cell.runs.iter().enumerate() {
        if i > 0 {
            x += RUN_GAP;
        }
        x += paint_text_left(painter, rect, x, &run.text, &run.font, run.color);
    }

    response.map(|r| {
        let r = if let Some(tip) = &cell.tooltip { r.on_hover_text(tip) } else { r };
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    })
}

/// 左から右へセルを並べる。戻り値は各セルの `Response` (クリックできるセルのみ `Some`) と終端の x。
pub fn layout_cells_left(ui: &mut egui::Ui, x0: f32, y: f32, h: f32, cells: &[Cell]) -> (Vec<Option<Response>>, f32) {
    let mut x = snap(x0);
    let mut out = Vec::with_capacity(cells.len());
    for (i, cell) in cells.iter().enumerate() {
        let w = cell_width(ui.painter(), cell);
        let rect = Rect::from_min_size(Pos2::new(x, y), egui::vec2(w, h));
        out.push(paint_cell(ui, rect, cell, i));
        x += w;
    }
    (out, x)
}

/// 右端 `x_right` から左へ向かって並べる (配列の順序は画面の左から右)。
pub fn layout_cells_right(ui: &mut egui::Ui, x_right: f32, y: f32, h: f32, cells: &[Cell]) -> Vec<Option<Response>> {
    let widths: Vec<f32> = cells.iter().map(|c| cell_width(ui.painter(), c)).collect();
    let total: f32 = widths.iter().sum();
    let mut x = snap(x_right - total);
    let mut out = Vec::with_capacity(cells.len());
    for (i, cell) in cells.iter().enumerate() {
        let rect = Rect::from_min_size(Pos2::new(x, y), egui::vec2(widths[i], h));
        out.push(paint_cell(ui, rect, cell, 1000 + i));
        x += widths[i];
    }
    out
}

/// 見た目の指定付きの矩形ボタン (インスペクタの操作欄・メニュー・ダイアログ用)。
#[derive(Clone, Copy, Debug)]
pub struct ButtonStyle {
    pub fill: Color32,
    pub fg: Color32,
    pub border: bool,
}

impl ButtonStyle {
    /// 通常 (白地・黒文字・枠線)。
    pub const NORMAL: Self = Self { fill: theme::SURFACE_BG, fg: theme::TEXT_PRIMARY, border: true };
    /// 主操作・選択中 (濃色反転)。
    pub const PRIMARY: Self = Self { fill: theme::HEADER_BG, fg: theme::HEADER_FG, border: true };
    /// 危険な操作 (宣戦布告など)。
    pub const DANGER: Self = Self { fill: theme::DANGER_BG, fg: theme::DANGER_FG, border: true };
    /// 控えめな操作 (メニュー・初期化)。
    pub const SUBTLE: Self = Self { fill: theme::SUBTLE_BG, fg: theme::TEXT_PRIMARY, border: true };
}

/// `rect` いっぱいのボタンを描く。タップ・クリックで `Response::clicked()` が真になる。
pub fn button(ui: &mut egui::Ui, rect: Rect, id_salt: impl std::hash::Hash + std::fmt::Debug, label: &str, style: ButtonStyle) -> Response {
    let response = ui.interact(rect, ui.scope_id().with(id_salt), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let fill = if response.hovered() && style.fill == theme::SURFACE_BG { theme::SUBTLE_BG } else { style.fill };
    let painter = ui.painter();
    painter.rect_filled(rect, theme::CORNER_RADIUS, fill);
    if style.border {
        paint_frame(painter, rect);
    }
    paint_text_center(painter, rect, label, &theme::body(), style.fg);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 現在の行の幅いっぱい・高さ `h` の矩形を確保する。
pub fn full_width_rect(ui: &mut egui::Ui, h: f32) -> Rect {
    let w = ui.available_width();
    ui.allocate_exact_size(egui::vec2(w, h), Sense::hover()).0
}

/// 値の種類 (表の値列の揃え方)。
#[derive(Clone, Debug)]
pub enum Value {
    /// 文字 (左揃え。色見本を前に付けられる)。
    Text { text: String, swatch: Option<Color32> },
    /// 数値 (右揃え・等幅数字)。
    Number(String),
}

impl Value {
    pub fn text(text: impl Into<String>) -> Self {
        Value::Text { text: text.into(), swatch: None }
    }

    pub fn swatch(text: impl Into<String>, color: Color32) -> Self {
        Value::Text { text: text.into(), swatch: Some(color) }
    }

    pub fn number(text: impl Into<String>) -> Self {
        Value::Number(text.into())
    }
}

/// 値の文字列を、幅に収まるよう最大 2 行に折り返した `Galley` (収まらなければ末尾を「…」で省く)。
fn layout_wrapped2(painter: &egui::Painter, text: &str, font: &FontId, color: Color32, max_w: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(font.clone(), color));
    job.wrap = egui::text::TextWrapping { max_width: max_w.max(1.0), max_rows: 2, break_anywhere: true, overflow_character: Some('…') };
    painter.layout_job(job)
}

/// 2 行に折り返した値の行の高さ (`ROW_H` の 2 倍に近い、U の倍数)。
pub const ROW_H_TALL: f32 = 10.0 * theme::U;

/// ラベル列と値列にそろえた表の 1 行 (高さ `ROW_H`。値が長くて折り返すときは `ROW_H_TALL`。下に区切り線)。
/// `last` なら区切り線を引かない。
pub fn kv_row(ui: &mut egui::Ui, label: &str, value: &Value, last: bool) {
    let width = ui.available_width();
    let value_w = (width - theme::LABEL_W).max(1.0);
    // 値の `Galley` を先に作って、行数から行の高さを決める。
    let text_galley = match value {
        Value::Text { text, swatch } => {
            let off = if swatch.is_some() { theme::SWATCH + theme::SPACE_SM } else { 0.0 };
            Some((layout_wrapped2(ui.painter(), text, &theme::body(), theme::TEXT_PRIMARY, value_w - off), off))
        }
        Value::Number(_) => None,
    };
    let tall = text_galley.as_ref().is_some_and(|(g, _)| g.rows.len() > 1);
    let rect = ui.allocate_exact_size(egui::vec2(width, if tall { ROW_H_TALL } else { theme::ROW_H }), Sense::hover()).0;
    let painter = ui.painter();
    let left = rect.left();
    let label_row = Rect::from_min_size(rect.min, egui::vec2(rect.width(), theme::ROW_H));
    paint_text_left(painter, label_row, left, label, &theme::small(), theme::TEXT_SECONDARY);
    let value_left = left + theme::LABEL_W;
    match (value, text_galley) {
        (Value::Text { swatch, .. }, Some((galley, off))) => {
            let row = if tall { rect } else { label_row };
            if let Some(color) = swatch {
                let first = Rect::from_min_size(rect.min, egui::vec2(rect.width(), theme::ROW_H));
                paint_swatch(painter, swatch_rect(if tall { first } else { row }, value_left), *color, theme::BORDER);
            }
            let y = row.center().y - galley.size().y / 2.0;
            painter.galley(snap_pos(Pos2::new(value_left + off, y)), galley, theme::TEXT_PRIMARY);
        }
        (Value::Number(text), _) => {
            paint_text_right(painter, label_row, rect.right(), text, &theme::mono(), theme::TEXT_PRIMARY);
        }
        _ => {}
    }
    if !last {
        let y = rect.bottom() - 0.5;
        painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], theme::DIVIDER_STROKE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_width_is_a_whole_number_of_pixels() {
        let ctx = egui::Context::default();
        let mut widths = Vec::new();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let cell = Cell::new(theme::BAR_BG).run("物資", theme::small(), theme::TEXT_SECONDARY).run("142.5", theme::mono(), theme::TEXT_PRIMARY);
            widths.push(cell_width(ui.painter(), &cell));
            widths.push(cell_width(ui.painter(), &Cell::new(theme::BAR_BG).min_width(28.0).centered().run("1", theme::mono(), theme::TEXT_PRIMARY)));
        });
        out.textures_delta.clear();
        assert!(widths[0] > 2.0 * theme::CELL_PAD && widths[0].fract() == 0.0, "{widths:?}");
        assert_eq!(widths[1], 28.0, "固定幅の中央揃えセルは最小幅のまま");
    }
}
