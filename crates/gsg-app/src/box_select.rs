//! マップ上の範囲選択 (箱選択) のうち、アプリの状態に触れる部分: 入力の読み取り・選択への反映・描画。
//!
//! ジェスチャの判定そのもの (長押しの待機・パンとの区別) は [`crate::ui::selection::BoxGesture`] にある。
//! ここは egui の入力時刻とポインタ状態を渡して、結果を `GsgApp::selection` に反映するだけ。
use std::time::Duration;

use eframe::egui::{self, Rect, StrokeKind};

use crate::ui::selection::{BoxGesture, GestureInput, GestureOutcome};
use crate::ui::theme;
use crate::ui::units::UnitMarker;
use crate::GsgApp;

impl GsgApp {
    /// 範囲選択のジェスチャを 1 フレーム進める。`enabled` が偽 (モーダル表示中・移動先の選択中など) なら無効。
    ///
    /// 待機完了を待つ間だけ、待機完了の時刻に合わせた再描画を予約する (一時停止中のアイドルを保つ)。
    pub(crate) fn step_box_gesture(&mut self, ctx: &egui::Context, response: &egui::Response, enabled: bool) -> GestureOutcome {
        let input = ctx.input(|i| GestureInput {
            enabled,
            down: i.pointer.primary_down(),
            began_on_map: response.is_pointer_button_down_on(),
            press_origin: i.pointer.press_origin(),
            press_time: i.pointer.press_start_time(),
            pos: i.pointer.latest_pos(),
            now: i.time,
            shift: i.modifiers.shift,
        });
        let outcome = self.box_gesture.step(&input);
        if self.box_gesture.is_armed() {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if let Some(remaining) = self.box_gesture.remaining(input.now) {
            ctx.request_repaint_after(Duration::from_secs_f64(remaining + 0.01));
        }
        outcome
    }

    /// 範囲選択が確定したときの選択の更新。枠の中にマーカーの中心があるユニットすべて (重なったマーカーは全員) を選ぶ。
    /// プレイヤーモードでは命令できる (自陣営の) ユニットだけ、開発者モードでは全ユニット。
    /// 離したときに Shift / Ctrl を押していれば今の選択に足し、そうでなければ置き換える
    /// (置き換えで 1 つも入らなければ、ユニットの選択を解除する)。
    pub(crate) fn apply_box_selection(&mut self, ctx: &egui::Context, rect: Rect, markers: &[UnitMarker]) {
        let additive = ctx.input(|i| i.modifiers.shift || i.modifiers.ctrl || i.modifiers.command);
        let inside: Vec<_> = markers
            .iter()
            .filter(|m| rect.contains(m.pos))
            .flat_map(|m| m.units.iter().copied())
            .filter(|&u| self.can_command_unit(u))
            .collect();
        if additive {
            self.selection.add_many(inside);
        } else {
            self.selection.set_many(inside);
        }
        if !self.selection.is_empty() {
            self.inspector_tab = crate::ui::hud::InspectorTab::Unit;
        }
        ctx.request_repaint();
    }

    /// 範囲選択の枠 (角は直角、1 px の線 + 半透明の塗り)。待機完了の間は、押した位置に小さな正方形を出す。
    pub(crate) fn paint_box_gesture(&self, painter: &egui::Painter) {
        let snap = crate::ui::widgets::snap_pos;
        let rect = match self.box_gesture {
            BoxGesture::Dragging { .. } => {
                let r = self.box_gesture.rect().unwrap_or(Rect::NOTHING);
                Rect::from_two_pos(snap(r.min), snap(r.max))
            }
            BoxGesture::Pressed { origin, armed: true, .. } => {
                Rect::from_center_size(snap(origin), egui::Vec2::splat(theme::BOX_SELECT_ARMED_SIDE))
            }
            _ => return,
        };
        painter.rect_filled(rect, theme::CORNER_RADIUS, theme::BOX_SELECT_FILL);
        painter.rect_stroke(rect, theme::CORNER_RADIUS, theme::BOX_SELECT_STROKE, StrokeKind::Inside);
    }
}
