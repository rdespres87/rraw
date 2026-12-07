#![forbid(unsafe_code)]

//! Right-hand darkroom development inspector panel and collapsible sections.

use crate::app::RrawApp;
use crate::i18n::Key;
use crate::state::*;

mod sections_dispatch;

/// Renders a collapsible header whose open/collapsed state is persisted via `persisted_open`.
pub(crate) fn show_persisted_collapsing(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: impl Into<egui::WidgetText>,
    persisted_open: &mut bool,
    changed: &mut bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let id = ui.make_persistent_id(id_salt);
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        *persisted_open,
    );
    state.set_open(*persisted_open);
    state
        .show_header(ui, |ui| {
            ui.label(title);
        })
        .body(body);
    if let Some(reloaded) = egui::collapsing_header::CollapsingState::load(ui.ctx(), id) {
        if reloaded.is_open() != *persisted_open {
            *persisted_open = reloaded.is_open();
            *changed = true;
        }
    }
}

impl RrawApp {
    /// Renders the complete right-hand darkroom development panel with family filters, search, and active-only toggle.
    pub fn render_darkroom_panel(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let t = |key: Key| key.translate(lang);

        egui::Panel::right("darkroom_panel_fixed")
            .resizable(false)
            .exact_size(360.0)
            .frame(
                egui::Frame::side_top_panel(ui.style()).fill(egui::Color32::from_rgb(24, 26, 31)),
            )
            .show(ui, |ui| {
                let panel_w = ui.available_width();
                ui.set_max_width(panel_w);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                ui.add_space(4.0);

                // 1. Header with panel title and layout reset
                ui.horizontal(|ui| {
                    ui.heading(t(Key::DarkroomTitle));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(t(Key::DarkroomResetLayout))
                            .on_hover_text(t(Key::DarkroomResetLayoutTooltip))
                            .clicked()
                        {
                            self.reset_layout();
                        }
                    });
                });

                ui.add_space(4.0);

                // 2. Family Category Filter Bar (2 rows: 3 + 4 buttons)
                let btn_w = ((ui.available_width() - 8.0) / 3.0).floor();
                let btn_w_row2 = ((ui.available_width() - 12.0) / 4.0).floor();
                let row1 = [ToolFamily::All, ToolFamily::Light, ToolFamily::Color];
                let row2 = [
                    ToolFamily::Detail,
                    ToolFamily::Effects,
                    ToolFamily::Geometry,
                    ToolFamily::LocalMasks,
                ];

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
                    for &family in &row1 {
                        let is_sel = self.active_tool_family == family;
                        let text = egui::RichText::new(family.label_lang(lang)).size(11.0);
                        if ui
                            .add_sized([btn_w, 22.0], egui::Button::new(text).selected(is_sel))
                            .clicked()
                        {
                            self.set_active_tool_family(family);
                            self.layout_config.save();
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
                    for &family in &row2 {
                        let is_sel = self.active_tool_family == family;
                        let text = egui::RichText::new(family.label_lang(lang)).size(11.0);
                        if ui
                            .add_sized([btn_w_row2, 22.0], egui::Button::new(text).selected(is_sel))
                            .clicked()
                        {
                            self.set_active_tool_family(family);
                            self.layout_config.save();
                        }
                    }
                });

                ui.add_space(3.0);

                // 3. Active-only toggle full width
                let active_label = if self.active_tools_only {
                    egui::RichText::new(t(Key::DarkroomActiveOnlyActive))
                        .color(egui::Color32::from_rgb(100, 190, 255))
                        .size(11.5)
                } else {
                    egui::RichText::new(t(Key::DarkroomActiveOnly)).size(11.5)
                };
                if ui
                    .add_sized(
                        [ui.available_width(), 22.0],
                        egui::Button::new(active_label).selected(self.active_tools_only),
                    )
                    .on_hover_text(t(Key::DarkroomActiveOnlyTooltip))
                    .clicked()
                {
                    self.set_active_tools_only(!self.active_tools_only);
                    self.layout_config.save();
                }

                ui.separator();

                // 4. Scrollable Sections List with Dynamic Filtering
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_width(panel_w)
                    .show(ui, |ui| {
                        ui.set_max_width(panel_w);
                        let mut rendered_count = 0;

                        let order_len = self.layout_config.inspector.section_order.len();
                        for idx in 0..order_len {
                            let section = self.layout_config.inspector.section_order[idx];
                            // Filter by ToolFamily
                            if self.active_tool_family != ToolFamily::All
                                && section.family() != self.active_tool_family
                            {
                                continue;
                            }

                            // Filter by Active Only
                            if self.active_tools_only && !self.is_section_active(section) {
                                continue;
                            }

                            self.render_darkroom_section(ui, section, idx);
                            rendered_count += 1;
                        }

                        if rendered_count == 0 {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new(t(Key::InspectorNoMatchingTools))
                                        .color(egui::Color32::GRAY)
                                        .italics(),
                                );
                                if self.active_tools_only
                                    && ui.button(t(Key::InspectorShowAllTools)).clicked()
                                {
                                    self.set_active_tools_only(false);
                                    self.layout_config.save();
                                }
                            });
                        }
                    });
            });
    }

    /// Moves a darkroom section up or down in the persistent layout order.
    pub fn move_section(&mut self, idx: usize, up: bool) {
        if up && idx > 0 {
            self.layout_config
                .inspector
                .section_order
                .swap(idx, idx - 1);
            self.layout_config.save();
        } else if !up && idx + 1 < self.layout_config.inspector.section_order.len() {
            self.layout_config
                .inspector
                .section_order
                .swap(idx, idx + 1);
            self.layout_config.save();
        }
    }

    /// Renders a single collapsible section in the darkroom inspector.
    pub fn render_darkroom_section(
        &mut self,
        ui: &mut egui::Ui,
        section: DarkroomSection,
        idx: usize,
    ) {
        let is_first = idx == 0;
        let is_last = idx + 1 == self.layout_config.inspector.section_order.len();
        let is_active = self.is_section_active(section);
        let is_toggleable = section.is_toggleable();
        let mut section_enabled = self.session.grading.is_section_enabled(section);

        let cur_lang = self.lang();
        let t = |key: Key| key.translate(cur_lang);
        let header_title = if section_enabled {
            egui::RichText::new(section.title_lang(cur_lang)).strong()
        } else {
            egui::RichText::new(section.title_lang(cur_lang))
                .strong()
                .color(egui::Color32::GRAY)
        };

        let persisted_open = self
            .layout_config
            .is_section_open_in_family(self.active_tool_family, section);

        egui::Frame::group(ui.style())
            .fill(egui::Color32::from_rgb(20, 22, 27))
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                let id =
                    ui.make_persistent_id(format!("sec_{:?}_{section:?}", self.active_tool_family));
                let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
                    ui.ctx(),
                    id,
                    persisted_open,
                );
                state.set_open(persisted_open);
                let is_section_open = state.is_open();
                if matches!(section, DarkroomSection::LocalMasks) && !is_section_open {
                    self.session.grading.masks.active_brush_mask_idx = None;
                    self.session.grading.masks.active_parametric_picker = None;
                }
                if matches!(section, DarkroomSection::AiSemanticMasks) && !is_section_open {
                    self.session.grading.masks.active_lasso_mask_idx = None;
                }

                state
                    .show_header(ui, |ui| {
                        if is_toggleable
                            && ui
                                .checkbox(&mut section_enabled, "")
                                .on_hover_text(t(Key::InspectorToggleModuleTooltip))
                                .changed()
                        {
                            let pre_toggle = self.session.grading.clone();
                            self.session
                                .grading
                                .set_section_enabled(section, section_enabled);
                            if !section_enabled {
                                match section {
                                    DarkroomSection::Crop => {
                                        self.viewport.crop.is_editing = false;
                                    }
                                    DarkroomSection::Straighten => {
                                        self.viewport.geometry_tools.horizon_active = false;
                                        self.viewport.geometry_tools.horizon_start_point = None;
                                    }
                                    DarkroomSection::Geometry => {
                                        self.viewport.geometry_tools.parallel_phase =
                                            crate::state::ParallelToolPhase::Inactive;
                                        self.viewport.geometry_tools.parallel_line1 = None;
                                        self.viewport.geometry_tools.parallel_line2 = None;
                                        self.viewport.geometry_tools.parallel_drag_start = None;
                                    }
                                    DarkroomSection::Spots => {
                                        self.session.grading.masks.spot_tool_active = false;
                                    }
                                    DarkroomSection::LocalMasks => {
                                        self.session.grading.masks.active_brush_mask_idx = None;
                                        self.session.grading.masks.active_parametric_picker = None;
                                        self.session.grading.masks.show_local_mask_overlay = None;
                                    }
                                    DarkroomSection::AiSemanticMasks => {
                                        self.session.grading.masks.active_lasso_mask_idx = None;
                                        self.session.grading.masks.show_semantic_mask_overlay =
                                            None;
                                        self.session.grading.masks.show_person_mask_overlay = None;
                                        self.session.grading.masks.show_lasso_mask_overlay = None;
                                    }
                                    _ => {}
                                }
                            }
                            self.notify_grading_edited(pre_toggle, false);
                            self.session.needs_preview_update = true;
                            ui.ctx().request_repaint();
                        }
                        if is_active {
                            ui.label(
                                egui::RichText::new("●")
                                    .color(egui::Color32::from_rgb(100, 190, 255))
                                    .size(9.0),
                            )
                            .on_hover_text(crate::i18n::tc(
                                cur_lang,
                                "Inspector.ActiveModuleTooltip",
                            ));
                        }
                        ui.add(egui::Label::new(header_title).truncate());

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !is_last
                                && ui
                                    .small_button("▼")
                                    .on_hover_text(t(Key::InspectorMoveDown))
                                    .clicked()
                            {
                                self.move_section(idx, false);
                            }
                            if !is_first
                                && ui
                                    .small_button("▲")
                                    .on_hover_text(t(Key::InspectorMoveUp))
                                    .clicked()
                            {
                                self.move_section(idx, true);
                            }
                            if ui
                                .small_button("↺")
                                .on_hover_text(t(Key::ResetModuleTooltip))
                                .clicked()
                            {
                                self.reset_section(section);
                            }
                        });
                    })
                    .body_unindented(|ui| {
                        ui.add_space(2.0);
                        let pre_edit_grading = self.session.grading.clone();
                        let pointer_down = ui.ctx().input(|i| i.pointer.any_down());

                        let out = if !is_toggleable || section_enabled {
                            self.render_darkroom_section_body(ui, section, cur_lang)
                        } else {
                            ui.add_enabled_ui(false, |ui| {
                                self.render_darkroom_section_body(ui, section, cur_lang)
                            })
                            .inner
                        };
                        self.apply_section_output(ui, section, pre_edit_grading, pointer_down, out);
                    });

                if let Some(updated) = egui::collapsing_header::CollapsingState::load(ui.ctx(), id)
                {
                    let now_open = updated.is_open();
                    if now_open != persisted_open {
                        self.layout_config.set_section_open_in_family(
                            self.active_tool_family,
                            section,
                            now_open,
                        );
                        self.layout_config.save();
                    }
                }
            });

        if self.session.needs_preview_update {
            if let Some(photo) = &self.session.loaded_photo {
                self.library
                    .photo_gradings
                    .insert(photo.path.clone(), self.session.grading.clone());
            }
        }

        ui.add_space(4.0);
    }

    /// Snapshots active canvas tool flags, executes `f`, and reconciles mutual-exclusion transitions.
    fn with_canvas_tool_reconcile<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let prev_crop = self.viewport.crop.is_editing;
        let prev_horizon = self.viewport.geometry_tools.horizon_active;
        let prev_phase = self.viewport.geometry_tools.parallel_phase;
        let prev_brush = self.session.grading.masks.active_brush_mask_idx;
        let prev_lasso = self.session.grading.masks.active_lasso_mask_idx;
        let prev_spot = self.session.grading.masks.spot_tool_active;
        let prev_picker = self.session.grading.masks.active_parametric_picker;
        let prev_point_picker = self.viewport.point_color_picker_active;
        let result = f(self);
        self.reconcile_canvas_tool_transitions(prev_crop, prev_horizon, prev_phase, prev_brush);
        if prev_lasso != self.session.grading.masks.active_lasso_mask_idx {
            if let Some(lasso_idx) = self.session.grading.masks.active_lasso_mask_idx {
                self.activate_canvas_tool(crate::controllers::viewport::ActiveCanvasTool::Lasso(
                    lasso_idx,
                ));
            }
        }
        if !prev_spot && self.session.grading.masks.spot_tool_active {
            self.activate_canvas_tool(crate::controllers::viewport::ActiveCanvasTool::SpotTool);
        }
        if prev_picker != self.session.grading.masks.active_parametric_picker {
            if let Some(target) = self.session.grading.masks.active_parametric_picker {
                self.activate_canvas_tool(
                    crate::controllers::viewport::ActiveCanvasTool::ParametricEyedropper(target),
                );
            }
        }
        if !prev_point_picker && self.viewport.point_color_picker_active {
            self.activate_canvas_tool(
                crate::controllers::viewport::ActiveCanvasTool::PointColorEyedropper,
            );
        }
        result
    }
}

#[cfg(test)]
mod panel_width_tests {
    use super::*;
    use crate::i18n::Language;

    #[test]
    fn darkroom_panel_width_stays_fixed_across_all_families_in_french() {
        let mut app = RrawApp::new_headless();
        app.layout_config.workspace.language = Language::Fr;

        let families = [
            ToolFamily::All,
            ToolFamily::Light,
            ToolFamily::Color,
            ToolFamily::Detail,
            ToolFamily::Effects,
            ToolFamily::Geometry,
            ToolFamily::LocalMasks,
        ];

        for family in families {
            app.set_active_tool_family(family);

            let ctx = egui::Context::default();
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                ..Default::default()
            };

            let mut panel_w = 0.0f32;
            for _ in 0..2 {
                let mut full = ctx.run_ui(raw.clone(), |ui| {
                    app.render_darkroom_panel(ui);
                    panel_w = 1280.0 - ui.available_width();
                });
                full.textures_delta.clear();
            }

            assert!(
                (panel_w - 360.0).abs() <= 0.5,
                "panel shifted to {panel_w} in {family:?}"
            );
        }
    }
}
