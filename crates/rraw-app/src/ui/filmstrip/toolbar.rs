#![forbid(unsafe_code)]

//! Top toolbar of the bottom filmstrip panel (rating filters, batch selection, clipboard, navigation).

use std::path::PathBuf;

use egui::Color32;

use crate::app::RrawApp;
use rraw_core::PickStatus;

use super::badges;
use super::context_menu::COLOR_LABEL_CHOICES;
use crate::i18n::{tc, Key, Language};
use crate::state::{ExportTargetMode, PickFilter, RatingFilter};

impl RrawApp {
    /// Renders the filmstrip toolbar with rating filter chips, selection controls, clipboard, and nav buttons.
    pub(super) fn render_filmstrip_toolbar(&mut self, ui: &mut egui::Ui, lang: Language) {
        ui.horizontal(|ui| {
            self.render_library_filters(ui, lang);
            ui.separator();
            let sel_count = self.render_selection_controls(ui, lang);
            ui.separator();
            self.render_clipboard_controls(ui, lang, sel_count);
            self.render_navigation_controls(ui, lang);
        });
    }

    fn filter_source_paths(&self) -> Vec<PathBuf> {
        if self.library.grid.view_mode == crate::state::AppViewMode::Grid
            && self.library.grid.federated_mode
        {
            self.library
                .grid
                .federated_entries
                .iter()
                .map(|e| PathBuf::from(&e.raw_path))
                .collect()
        } else {
            self.library.directory_entries.clone()
        }
    }

    /// Returns the active base photo count (respecting `raw_only_filter` when enabled).
    #[must_use]
    pub(crate) fn active_base_total(&self) -> usize {
        let src = self.filter_source_paths();
        if self.library.filters.raw_only_filter {
            src.iter()
                .filter(|p| {
                    p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(crate::preview::is_raw_extension)
                })
                .count()
        } else {
            src.len()
        }
    }

    fn base_entries(&self) -> Vec<PathBuf> {
        self.filter_source_paths()
            .into_iter()
            .filter(|p| {
                !self.library.filters.raw_only_filter
                    || p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(crate::preview::is_raw_extension)
            })
            .collect()
    }

    /// Renders simple clickable filter chips: stars, RAW toggle, pick/reject status,
    /// painted color-label circles, and a quick clear-selection button.
    pub(crate) fn render_library_filters(&mut self, ui: &mut egui::Ui, lang: Language) {
        let before = (
            self.library.filters.rating_filter,
            self.library.filters.pick_filter,
            self.library.filters.label_filter,
            self.library.filters.raw_only_filter,
        );

        let source = self.filter_source_paths();
        let total = source.len();
        let raw_count = source
            .iter()
            .filter(|p| {
                p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(crate::preview::is_raw_extension)
            })
            .count();
        let base = self.base_entries();
        let base_total = base.len();

        let all_label = crate::i18n::filmstrip_filter_all(lang, base_total);
        if ui
            .selectable_label(
                self.library.filters.rating_filter == RatingFilter::All,
                all_label,
            )
            .clicked()
        {
            self.library.filters.rating_filter = RatingFilter::All;
        }

        for stars in 1..=5_u8 {
            let count = base
                .iter()
                .filter(|p| self.library.photo_ratings.get(*p).copied().unwrap_or(0) >= stars)
                .count();
            if ui
                .selectable_label(
                    self.library.filters.rating_filter == RatingFilter::MinStars(stars),
                    format!("★ {stars}+ ({count})"),
                )
                .clicked()
            {
                self.library.filters.rating_filter = RatingFilter::MinStars(stars);
            }
        }

        let unrated_count = base
            .iter()
            .filter(|p| self.library.photo_ratings.get(*p).copied().unwrap_or(0) == 0)
            .count();
        if ui
            .selectable_label(
                self.library.filters.rating_filter == RatingFilter::Unrated,
                format!("0★ ({unrated_count})"),
            )
            .clicked()
        {
            self.library.filters.rating_filter = RatingFilter::Unrated;
        }

        if ((raw_count < total && raw_count > 0) || self.library.filters.raw_only_filter)
            && ui
                .selectable_label(
                    self.library.filters.raw_only_filter,
                    format!("RAW ({raw_count})"),
                )
                .on_hover_text(crate::i18n::filmstrip_raw_only_tooltip(lang))
                .clicked()
        {
            self.library.filters.raw_only_filter = !self.library.filters.raw_only_filter;
            self.layout_config.filters.raw_only_filter = Some(self.library.filters.raw_only_filter);
            self.layout_config.save();
        }

        ui.separator();

        let pick_count = base
            .iter()
            .filter(|p| {
                self.library
                    .photo_picks
                    .get(*p)
                    .copied()
                    .unwrap_or_default()
                    == PickStatus::Pick
            })
            .count();
        let rej_count = base
            .iter()
            .filter(|p| {
                self.library
                    .photo_picks
                    .get(*p)
                    .copied()
                    .unwrap_or_default()
                    == PickStatus::Reject
            })
            .count();

        let pick_opts = [
            (PickFilter::All, tc(lang, "Filters.StatusAll").to_owned()),
            (
                PickFilter::PicksOnly,
                format!("{} ({pick_count})", tc(lang, "Card.Pick")),
            ),
            (
                PickFilter::HideRejected,
                tc(lang, "Filters.HideRejected").to_owned(),
            ),
            (
                PickFilter::RejectedOnly,
                format!("{} ({rej_count})", tc(lang, "Card.Reject")),
            ),
        ];
        for (filter, text) in pick_opts {
            if ui
                .selectable_label(self.library.filters.pick_filter == filter, text)
                .clicked()
            {
                self.library.filters.pick_filter = filter;
            }
        }

        ui.separator();

        for (label, key, _) in COLOR_LABEL_CHOICES {
            let active = self.library.filters.label_filter == Some(label);
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
            let painter = ui.painter_at(rect);
            let center = rect.center();
            if let Some(col) = badges::color_label_rgb(label) {
                painter.circle_filled(center, 6.0, col);
            }
            if active {
                painter.circle_stroke(center, 7.0, egui::Stroke::new(1.5, Color32::WHITE));
            }
            if resp.on_hover_text(tc(lang, key)).clicked() {
                self.library.filters.label_filter = if active { None } else { Some(label) };
            }
        }

        if !self.library.selection.selected_photos.is_empty() {
            ui.separator();
            let clear_txt = format!(
                "{} ({})",
                tc(lang, "Filters.ClearSelection"),
                self.library.selection.selected_photos.len()
            );
            if ui.button(clear_txt).clicked() {
                self.library.selection.selected_photos.clear();
            }
        }

        let after = (
            self.library.filters.rating_filter,
            self.library.filters.pick_filter,
            self.library.filters.label_filter,
            self.library.filters.raw_only_filter,
        );
        if before != after {
            self.layout_config.filters.rating_filter = self.library.filters.rating_filter;
            self.layout_config.filters.pick_filter = self.library.filters.pick_filter;
            self.layout_config.filters.label_filter = self.library.filters.label_filter;
            self.layout_config.save();
            self.prune_selection_to_active_filter();
        }
    }

    /// Prunes selected photos to match active filters and updates or clears the loaded photo.
    pub fn prune_selection_to_active_filter(&mut self) {
        let to_remove: Vec<PathBuf> = self
            .library
            .selection
            .selected_photos
            .iter()
            .filter(|p| !self.matches_active_filter(p))
            .cloned()
            .collect();
        for p in to_remove {
            self.library.selection.selected_photos.remove(&p);
        }
        if let Some(loaded_path) = self.session.loaded_photo.as_ref().map(|p| p.path.clone()) {
            if !self.matches_active_filter(&loaded_path) {
                if let Some(next) = self.next_filtered_entry_after(&loaded_path) {
                    self.open_raw_file(&next);
                    self.library.grid.scroll_filmstrip_to_active = true;
                } else {
                    self.clear_loaded_photo();
                }
            }
        } else if !self.workers.is_decoding {
            self.open_first_filtered_or_clear();
        }
    }

    fn render_selection_controls(&mut self, ui: &mut egui::Ui, lang: Language) -> usize {
        let sel_count = self
            .library
            .selection
            .selected_photos
            .iter()
            .filter(|p| self.matches_active_filter(p))
            .count();
        let sel_text = crate::i18n::filmstrip_export_batch_count(lang, sel_count);
        ui.label(
            egui::RichText::new(sel_text)
                .small()
                .color(if sel_count > 0 {
                    Color32::from_rgb(100, 190, 255)
                } else {
                    Color32::GRAY
                }),
        );

        if ui
            .small_button(self.t(Key::FilmstripSelectAll))
            .on_hover_text(self.t(Key::FilmstripSelectAllTooltip))
            .clicked()
        {
            for entry in &self.library.directory_entries {
                if self.matches_active_filter(entry) {
                    self.library.selection.selected_photos.insert(entry.clone());
                }
            }
        }
        if sel_count > 0 && ui.small_button(self.t(Key::FilmstripDeselectAll)).clicked() {
            self.library.selection.selected_photos.clear();
        }
        if let Some(photo) = &self.session.loaded_photo {
            if !self.library.selection.selected_photos.contains(&photo.path)
                && ui
                    .small_button(crate::i18n::filmstrip_check_active_button(lang))
                    .on_hover_text(crate::i18n::filmstrip_check_active_tooltip(lang))
                    .clicked()
            {
                self.library
                    .selection
                    .selected_photos
                    .insert(photo.path.clone());
            }
        }

        if sel_count > 0 {
            let export_btn = egui::Button::new(
                egui::RichText::new(crate::i18n::filmstrip_export_selection_button(
                    lang, sel_count,
                ))
                .strong()
                .color(Color32::WHITE),
            )
            .fill(Color32::from_rgb(30, 120, 225));
            if ui
                .add(export_btn)
                .on_hover_text(crate::i18n::filmstrip_export_selection_tooltip(lang))
                .clicked()
            {
                self.export
                    .set_target_mode(ExportTargetMode::BatchSelection);
                self.export
                    .open_dialog(crate::controllers::export::ActiveModalDialog::Export);
                self.export.stats.status = None;
            }
        }

        sel_count
    }

    fn render_clipboard_controls(&mut self, ui: &mut egui::Ui, lang: Language, sel_count: usize) {
        let copy_btn = ui
            .small_button(self.t(Key::FilmstripToolbarCopy))
            .on_hover_text(self.t(Key::FilmstripToolbarCopyTooltip));
        if copy_btn.clicked() {
            self.copy_active_recipe();
        }

        if let Some(clip) = &self.library.selection.recipe_clipboard {
            let clip_summary = clip.summary(self.lang());
            let paste_label = if sel_count > 0 {
                format!(
                    "{} ({sel_count})",
                    self.t(Key::FilmstripToolbarPasteSelection)
                )
            } else {
                self.t(Key::FilmstripToolbarPaste).to_owned()
            };
            let paste_btn = egui::Button::new(
                egui::RichText::new(paste_label)
                    .small()
                    .color(Color32::from_rgb(180, 240, 180)),
            )
            .fill(Color32::from_rgb(32, 54, 38));
            if ui
                .add(paste_btn)
                .on_hover_text(crate::i18n::filmstrip_paste_tooltip(lang, &clip_summary))
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.paste_recipe_to_selection(&ctx);
            }
        }
    }

    fn render_navigation_controls(&mut self, ui: &mut egui::Ui, lang: Language) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button("▶")
                .on_hover_text(crate::i18n::filmstrip_next_photo_tooltip(lang))
                .clicked()
            {
                self.navigate_relative(1);
            }
            if ui
                .button("◀")
                .on_hover_text(crate::i18n::filmstrip_prev_photo_tooltip(lang))
                .clicked()
            {
                self.navigate_relative(-1);
            }
            ui.label(
                egui::RichText::new(crate::i18n::filmstrip_shortcuts_hint(lang))
                    .small()
                    .color(Color32::GRAY),
            );
        });
    }
}
