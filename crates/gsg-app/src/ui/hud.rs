//! HUD: 上部バー、ホバーツールチップ、選択詳細パネル。

use eframe::egui::{self, Color32, RichText};
use gsg_core::{MapMode, ProvinceId, World};

use super::{color_swatch, country_color, country_label, occupied_badge};
use crate::render::GpuStats;

/// 上部バーから要求された操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudAction {
    SetMapMode(MapMode),
    ToggleConsole,
    Reload,
    ResetCamera,
}

/// 上部バーの表示に必要な状態。
pub struct TopBarState {
    pub map_mode: MapMode,
    pub console_open: bool,
    pub zoom: f32,
    pub stats: GpuStats,
}

const MAP_MODES: [(MapMode, &str, &str); 3] = [
    (MapMode::Country, "国家 (Country)", "1"),
    (MapMode::State, "地方 (State)", "2"),
    (MapMode::Province, "都道府県 (Province)", "3"),
];

/// 上部バーを描き、押された操作を返す。
pub fn top_bar(ui: &mut egui::Ui, state: &TopBarState) -> Vec<HudAction> {
    let mut actions = Vec::new();
    egui::Panel::top("gsg_top_bar").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("マップモード").strong());
            for (mode, label, key) in MAP_MODES {
                let resp = ui
                    .selectable_label(state.map_mode == mode, label)
                    .on_hover_text(format!("ショートカット: {key}"));
                if resp.clicked() && state.map_mode != mode {
                    actions.push(HudAction::SetMapMode(mode));
                }
            }
            ui.separator();
            if ui
                .selectable_label(state.console_open, "コンソール (F1)")
                .on_hover_text("F1 または ` で開閉")
                .clicked()
            {
                actions.push(HudAction::ToggleConsole);
            }
            if ui
                .button("リロード")
                .on_hover_text("assets/ を再読み込み (失敗時は現状維持)")
                .clicked()
            {
                actions.push(HudAction::Reload);
            }
            if ui
                .button("カメラリセット")
                .on_hover_text("Home / R")
                .clicked()
            {
                actions.push(HudAction::ResetCamera);
            }
            ui.separator();
            ui.label(
                RichText::new(format!(
                    "ズーム ×{:.2}   LUT転送 {}   ID転送 {}   ({}×{})",
                    state.zoom,
                    state.stats.lut_upload_count,
                    state.stats.id_upload_count,
                    state.stats.id_tex_size.0,
                    state.stats.id_tex_size.1,
                ))
                .monospace()
                .color(Color32::from_gray(95)),
            );
        });
    });
    actions
}

/// マップ上の陸地プロヴィンスにホバー中のコンパクトなツールチップ。
pub fn hover_tooltip(ctx: &egui::Context, world: &World, prov: ProvinceId, pointer: egui::Pos2) {
    if prov.0 == 0 {
        return;
    }
    let Some(p) = world.province(prov) else {
        return;
    };
    let owner = world.province_owner(prov);
    let state_name = world.state(p.state_id).map_or("?", |s| s.name.as_str());
    egui::Area::new(egui::Id::unique("gsg_hover_tooltip"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pointer + egui::vec2(18.0, 18.0))
        .constrain(true)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(280.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&p.name).strong().size(15.0));
                    ui.label(RichText::new(state_name).color(Color32::from_gray(100)));
                });
                ui.horizontal(|ui| {
                    color_swatch(ui, country_color(world, owner));
                    ui.label(format!("所有: {}", country_label(world, owner)));
                });
                if p.controller != owner {
                    ui.horizontal(|ui| {
                        color_swatch(ui, country_color(world, p.controller));
                        ui.label(format!("占領: {}", country_label(world, p.controller)));
                        occupied_badge(ui);
                    });
                }
            });
        });
}

/// 選択中プロヴィンス / ステート / 国家の詳細パネル (左下の半透明オーバーレイ)。
///
/// 閉じるボタンが押されたら `true`。
pub fn selection_panel(ctx: &egui::Context, world: &World, selected: ProvinceId) -> bool {
    if selected.0 == 0 {
        return false;
    }
    let Some(p) = world.province(selected) else {
        return false;
    };
    let owner = world.province_owner(selected);
    let state = world.state(p.state_id);
    let mut close = false;

    egui::Area::new(egui::Id::unique("gsg_selection_panel"))
        .order(egui::Order::Middle)
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -12.0))
        .show(ctx, |ui| {
            egui::Frame::window(ui.style())
                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 242))
                .stroke(egui::Stroke::new(1.0, Color32::from_gray(205)))
                .show(ui, |ui| {
                    ui.set_min_width(260.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&p.name).heading().strong());
                        if p.controller != owner {
                            occupied_badge(ui);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✕").on_hover_text("選択解除").clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.separator();
                    egui::Grid::new("gsg_selection_grid")
                        .num_columns(2)
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| {
                            ui.label("プロヴィンス");
                            ui.horizontal(|ui| {
                                color_swatch(ui, Color32::from_rgb(p.rgb[0], p.rgb[1], p.rgb[2]));
                                ui.label(format!(
                                    "ID {}  {}",
                                    p.id,
                                    gsg_core::format_rgb_hex(&p.rgb)
                                ));
                            });
                            ui.end_row();

                            ui.label("ステート");
                            match state {
                                Some(s) => {
                                    ui.horizontal(|ui| {
                                        color_swatch(ui, Color32::from_rgb(s.color[0], s.color[1], s.color[2]));
                                        ui.label(format!(
                                            "{} (ID {}, {} プロヴィンス)",
                                            s.name,
                                            s.id,
                                            s.provinces.len()
                                        ));
                                    });
                                }
                                None => {
                                    ui.label("?");
                                }
                            }
                            ui.end_row();

                            ui.label("所有国");
                            ui.horizontal(|ui| {
                                color_swatch(ui, country_color(world, owner));
                                ui.label(country_label(world, owner));
                            });
                            ui.end_row();

                            ui.label("占領国");
                            ui.horizontal(|ui| {
                                color_swatch(ui, country_color(world, p.controller));
                                ui.label(country_label(world, p.controller));
                            });
                            ui.end_row();

                            if owner.0 != 0 {
                                let owned_states = world.states.iter().filter(|s| s.owner == owner).count();
                                let controlled = world
                                    .provinces
                                    .iter()
                                    .filter(|q| q.id.0 != 0 && q.controller == owner)
                                    .count();
                                ui.label("国家規模");
                                ui.label(format!("ステート {owned_states} / 支配プロヴィンス {controlled}"));
                                ui.end_row();
                            }
                        });
                });
        });
    close
}
