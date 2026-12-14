//! ユニットの複数選択と、マップ上の範囲選択 (箱選択) のジェスチャ。
//!
//! どちらも表示状態であり `World` には持たせない (シミュレーションの決定性に影響しない)。
//! ジェスチャは egui の入力時刻 (`InputState::time`) だけで動くので、マウスでもタッチでも同じに働く。
//!
//! 範囲選択の操作:
//! - 押したまま [`LONG_PRESS_SECS`] だけ動かさず (移動 [`LONG_PRESS_SLOP`] 未満) に保つと「待機完了」になり、
//!   そのあとのドラッグが範囲選択になる。待機完了の前にドラッグしたらマップのパン (従来どおり)。
//! - `Shift` を押しながら押すと、待たずに範囲選択を始められる (PC 用の近道)。
//! - 待機完了のあとドラッグせずに離したら、通常のクリックとして扱う ([`GestureOutcome::ReleasedInPlace`])。

use eframe::egui::{Pos2, Rect};
use gsg_core::UnitId;

/// 範囲選択が「待機完了」になるまでの押しっぱなし時間 (秒)。
pub const LONG_PRESS_SECS: f64 = 0.4;
/// 長押しの間に許す指・ポインタのぶれ (論理ポイント)。これを超えて動かしたらパンになる。
pub const LONG_PRESS_SLOP: f32 = 8.0;
/// 待機完了のあと、範囲選択が始まる移動量 (論理ポイント)。
pub const BOX_START_DIST: f32 = 4.0;

// ---------------------------------------------------------------------------
// 複数選択
// ---------------------------------------------------------------------------

/// 選択中のユニット。`UnitId` 昇順・重複なし。空でなければ「主」ユニットが 1 つある
/// (ユニットを 1 つ選んだときの対象、マーカーを選び直すときの起点)。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnitSelection {
    ids: Vec<UnitId>,
    primary: Option<UnitId>,
}

impl UnitSelection {
    pub fn ids(&self) -> &[UnitId] {
        &self.ids
    }

    #[cfg(test)]
    pub fn primary(&self) -> Option<UnitId> {
        self.primary
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn contains(&self, id: UnitId) -> bool {
        self.ids.binary_search(&id).is_ok()
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.primary = None;
    }

    /// 1 つだけを選ぶ。
    pub fn set_single(&mut self, id: UnitId) {
        self.ids = vec![id];
        self.primary = Some(id);
    }

    /// 選び直す (空なら選択を解除)。主ユニットは、残っていればそのまま、なければ先頭。
    pub fn set_many(&mut self, ids: impl IntoIterator<Item = UnitId>) {
        let mut v: Vec<UnitId> = ids.into_iter().collect();
        v.sort_unstable();
        v.dedup();
        self.ids = v;
        self.fix_primary();
    }

    /// いまの選択に足す。
    pub fn add_many(&mut self, ids: impl IntoIterator<Item = UnitId>) {
        let mut v = std::mem::take(&mut self.ids);
        v.extend(ids);
        self.set_many(v);
    }

    /// 条件を満たすものだけ残す (解散・リロードで消えたユニットを外すのに使う)。
    pub fn retain(&mut self, mut keep: impl FnMut(UnitId) -> bool) {
        self.ids.retain(|&id| keep(id));
        self.fix_primary();
    }

    /// 選択中のユニットを半分 (切り捨て) に絞る。2 つ未満なら何もしないで `false`。
    pub fn select_half(&mut self) -> bool {
        if self.ids.len() < 2 {
            return false;
        }
        let keep = self.ids.len() / 2;
        self.ids.truncate(keep);
        self.fix_primary();
        true
    }

    /// 1 ユニットの選択をオン / オフする。
    pub fn toggle(&mut self, id: UnitId) {
        if self.contains(id) {
            self.ids.retain(|&x| x != id);
        } else {
            self.ids.push(id);
            self.ids.sort_unstable();
            self.ids.dedup();
        }
        self.fix_primary();
    }

    fn fix_primary(&mut self) {
        if !self.primary.is_some_and(|p| self.contains(p)) {
            self.primary = self.ids.first().copied();
        }
    }
}

// ---------------------------------------------------------------------------
// 範囲選択のジェスチャ
// ---------------------------------------------------------------------------

/// 範囲選択の状態機械。1 フレームに 1 回 [`BoxGesture::step`] を呼ぶ。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BoxGesture {
    #[default]
    Idle,
    /// 押している。`armed` なら待機完了 (またはシフトで即時) で、動かせば範囲選択になる。
    Pressed { origin: Pos2, since: f64, armed: bool },
    /// このボタン押下は範囲選択ではない (パンなど)。離すまで何もしない。
    Ignored,
    /// 範囲選択中。
    Dragging { origin: Pos2, current: Pos2 },
}

/// 1 フレーム分の入力。
#[derive(Clone, Copy, Debug)]
pub struct GestureInput {
    /// 範囲選択を受け付ける状況か (マップがある・モーダルがない・移動先の選択中でない)。
    pub enabled: bool,
    /// 主ボタン (タッチ) を押しているか。
    pub down: bool,
    /// このボタン押下がマップ上で始まったか。
    pub began_on_map: bool,
    /// 押し始めの位置と時刻。
    pub press_origin: Option<Pos2>,
    pub press_time: Option<f64>,
    /// いまのポインタ位置。
    pub pos: Option<Pos2>,
    /// いまの入力時刻 (秒)。
    pub now: f64,
    /// `Shift` を押しているか。
    pub shift: bool,
}

/// [`BoxGesture::step`] の結果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GestureOutcome {
    None,
    /// 範囲選択が確定した (このフレームでボタンを離した)。
    Box(Rect),
    /// 待機完了のあとドラッグせずに離した。通常のクリックとして扱う。
    ReleasedInPlace(Pos2),
}

impl BoxGesture {
    /// 待機完了、または範囲選択中か (パンを止めて、カーソルを変える)。
    pub fn is_armed(&self) -> bool {
        matches!(self, Self::Pressed { armed: true, .. } | Self::Dragging { .. })
    }

    /// 操作の途中で取りやめる (Esc・モーダルの表示など)。ボタンを離すまで他の操作にはならない。
    pub fn cancel(&mut self) {
        if !matches!(self, Self::Idle) {
            *self = Self::Ignored;
        }
    }

    /// 待機完了までの残り秒数 (待機中のみ)。
    pub fn remaining(&self, now: f64) -> Option<f64> {
        match *self {
            Self::Pressed { since, armed: false, .. } => Some((since + LONG_PRESS_SECS - now).max(0.0)),
            _ => None,
        }
    }

    /// 範囲選択の矩形 (ドラッグ中のみ)。
    pub fn rect(&self) -> Option<Rect> {
        match *self {
            Self::Dragging { origin, current } => Some(Rect::from_two_pos(origin, current)),
            _ => None,
        }
    }

    pub fn step(&mut self, i: &GestureInput) -> GestureOutcome {
        if !i.enabled {
            // 無効になったら、押している最中なら離すまで無視し、そうでなければ何もしない。
            if i.down {
                self.cancel();
            } else {
                *self = Self::Idle;
            }
            return GestureOutcome::None;
        }
        if matches!(self, Self::Idle) && i.down && i.began_on_map {
            if let Some(origin) = i.press_origin.or(i.pos) {
                // シフトなら待たずに「待機完了」にする。
                *self = Self::Pressed { origin, since: i.press_time.unwrap_or(i.now), armed: i.shift };
            }
        }
        match *self {
            Self::Idle => GestureOutcome::None,
            Self::Ignored => {
                if !i.down {
                    *self = Self::Idle;
                }
                GestureOutcome::None
            }
            Self::Pressed { origin, since, mut armed } => {
                let pos = i.pos.unwrap_or(origin);
                if !i.down {
                    *self = Self::Idle;
                    return if armed { GestureOutcome::ReleasedInPlace(pos) } else { GestureOutcome::None };
                }
                let moved = pos.distance(origin);
                // 時刻の判定を先に: 静止したまま十分待ってから一気に動かした場合も範囲選択にする。
                if !armed && i.now - since >= LONG_PRESS_SECS {
                    armed = true;
                } else if !armed && moved > LONG_PRESS_SLOP {
                    *self = Self::Ignored;
                    return GestureOutcome::None;
                }
                *self = if armed && moved > BOX_START_DIST {
                    Self::Dragging { origin, current: pos }
                } else {
                    Self::Pressed { origin, since, armed }
                };
                GestureOutcome::None
            }
            Self::Dragging { origin, current } => {
                let pos = i.pos.unwrap_or(current);
                if !i.down {
                    *self = Self::Idle;
                    return GestureOutcome::Box(Rect::from_two_pos(origin, pos));
                }
                *self = Self::Dragging { origin, current: pos };
                GestureOutcome::None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(down: bool, pos: Pos2, now: f64) -> GestureInput {
        GestureInput {
            enabled: true,
            down,
            began_on_map: true,
            press_origin: Some(Pos2::new(100.0, 100.0)),
            press_time: Some(0.0),
            pos: Some(pos),
            now,
            shift: false,
        }
    }

    #[test]
    fn selection_stays_sorted_unique_and_keeps_a_primary() {
        let mut s = UnitSelection::default();
        assert!(s.is_empty() && s.primary().is_none());
        s.set_many([UnitId(5), UnitId(2), UnitId(5)]);
        assert_eq!(s.ids(), [UnitId(2), UnitId(5)]);
        assert_eq!(s.primary(), Some(UnitId(2)));
        s.add_many([UnitId(3)]);
        assert_eq!(s.ids(), [UnitId(2), UnitId(3), UnitId(5)]);
        assert_eq!(s.primary(), Some(UnitId(2)), "足しても主は変わらない");
        s.retain(|id| id != UnitId(2));
        assert_eq!(s.primary(), Some(UnitId(3)), "主が消えたら先頭へ");
        s.set_many([]);
        assert!(s.is_empty() && s.primary().is_none());
        s.set_single(UnitId(9));
        assert!(s.contains(UnitId(9)) && !s.contains(UnitId(1)));
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn select_half_and_toggle_work_as_expected() {
        let mut s = UnitSelection::default();
        assert!(!s.select_half());
        s.set_single(UnitId(1));
        assert!(!s.select_half());
        assert_eq!(s.ids(), [UnitId(1)]);

        s.set_many([UnitId(1), UnitId(2), UnitId(3), UnitId(4), UnitId(5)]);
        assert!(s.select_half());
        assert_eq!(s.ids(), [UnitId(1), UnitId(2)]);
        assert!(s.select_half());
        assert_eq!(s.ids(), [UnitId(1)]);
        assert!(!s.select_half());

        s.set_many([UnitId(2), UnitId(3), UnitId(4)]);
        assert!(s.select_half());
        assert_eq!(s.ids(), [UnitId(2)]);

        s.toggle(UnitId(5));
        assert_eq!(s.ids(), [UnitId(2), UnitId(5)]);
        s.toggle(UnitId(2));
        assert_eq!(s.ids(), [UnitId(5)]);
        assert_eq!(s.primary(), Some(UnitId(5)));
    }

    #[test]
    fn dragging_before_the_hold_time_is_a_pan_not_a_box() {
        let mut g = BoxGesture::default();
        assert_eq!(g.step(&input(true, Pos2::new(100.0, 100.0), 0.05)), GestureOutcome::None);
        assert!(g.remaining(0.05).is_some());
        g.step(&input(true, Pos2::new(130.0, 100.0), 0.1));
        assert_eq!(g, BoxGesture::Ignored);
        // ホールド時間を過ぎても、一度パンと決まったら範囲選択にはならない。
        g.step(&input(true, Pos2::new(131.0, 100.0), 0.9));
        assert_eq!(g, BoxGesture::Ignored);
        assert_eq!(g.step(&input(false, Pos2::new(131.0, 100.0), 1.0)), GestureOutcome::None);
        assert_eq!(g, BoxGesture::Idle);
    }

    #[test]
    fn hold_then_drag_yields_a_box_on_release() {
        let mut g = BoxGesture::default();
        g.step(&input(true, Pos2::new(101.0, 100.0), 0.1));
        assert_eq!(g.remaining(0.1).map(|r| (r * 10.0).round()), Some(3.0));
        g.step(&input(true, Pos2::new(102.0, 101.0), 0.45));
        assert!(g.is_armed() && g.remaining(0.45).is_none());
        g.step(&input(true, Pos2::new(160.0, 160.0), 0.5));
        assert_eq!(g.rect(), Some(Rect::from_two_pos(Pos2::new(100.0, 100.0), Pos2::new(160.0, 160.0))));
        let out = g.step(&input(false, Pos2::new(180.0, 150.0), 0.6));
        assert_eq!(out, GestureOutcome::Box(Rect::from_two_pos(Pos2::new(100.0, 100.0), Pos2::new(180.0, 150.0))));
        assert_eq!(g, BoxGesture::Idle);
    }

    #[test]
    fn long_press_released_in_place_is_reported_for_a_click() {
        let mut g = BoxGesture::default();
        g.step(&input(true, Pos2::new(100.0, 100.0), 0.1));
        g.step(&input(true, Pos2::new(100.0, 100.0), 0.5));
        assert_eq!(g.step(&input(false, Pos2::new(100.0, 100.0), 1.2)), GestureOutcome::ReleasedInPlace(Pos2::new(100.0, 100.0)));
        // 待機完了前に離したのは通常のクリック (ここでは何も言わない)。
        g.step(&input(true, Pos2::new(100.0, 100.0), 0.1));
        assert_eq!(g.step(&input(false, Pos2::new(100.0, 100.0), 0.2)), GestureOutcome::None);
    }

    #[test]
    fn shift_arms_immediately_and_cancel_ignores_the_rest_of_the_press() {
        let mut g = BoxGesture::default();
        let shifted = |down, pos, now| GestureInput { shift: true, ..input(down, pos, now) };
        g.step(&shifted(true, Pos2::new(100.0, 100.0), 0.01));
        assert!(g.is_armed());
        g.step(&shifted(true, Pos2::new(120.0, 120.0), 0.02));
        assert!(g.rect().is_some());
        g.cancel();
        assert_eq!(g.step(&shifted(false, Pos2::new(120.0, 120.0), 0.03)), GestureOutcome::None);
        assert_eq!(g, BoxGesture::Idle);
    }

    #[test]
    fn presses_that_start_off_the_map_or_while_disabled_are_ignored() {
        let mut g = BoxGesture::default();
        let off = GestureInput { began_on_map: false, ..input(true, Pos2::new(100.0, 100.0), 0.1) };
        g.step(&off);
        assert_eq!(g, BoxGesture::Idle);
        g.step(&input(true, Pos2::new(100.0, 100.0), 0.1));
        let disabled = GestureInput { enabled: false, ..input(true, Pos2::new(100.0, 100.0), 0.2) };
        g.step(&disabled);
        assert_eq!(g, BoxGesture::Ignored);
    }
}
