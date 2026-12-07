#![forbid(unsafe_code)]

//! IPTC/XMP keyword chips, addition/removal, and read-only `.xmp` sidecar indicator.

use crate::app::RrawApp;
use crate::i18n;
use crate::sidecar::{save_photo_sidecars_with_history, SidecarHistoryRef};
use crate::ui::inspector;

const MAX_PHOTO_KEYWORDS: usize = 256;

impl RrawApp {
    /// Renders the collapsible IPTC/XMP Keywords section inside the Metadata/EXIF sidebar.
    pub fn render_keywords_section(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let mut kw_open = self.layout_config.inspector.keywords_section_open;
        let mut kw_changed = false;

        let Some(photo_path) = self.session.loaded_photo.as_ref().map(|p| p.path.clone()) else {
            return;
        };

        let xmp_detected = rraw_storage::find_xmp_sidecar(&photo_path).is_some();
        let base_title = i18n::tc(lang, "Keywords.Title");
        let title_str = if xmp_detected {
            format!("{base_title}  {}", i18n::tc(lang, "Keywords.XmpDetected"))
        } else {
            base_title.to_owned()
        };
        let title = egui::RichText::new(title_str)
            .strong()
            .size(12.0)
            .color(egui::Color32::from_rgb(200, 215, 235));

        inspector::show_persisted_collapsing(
            ui,
            "section_keywords_iptc",
            title,
            &mut kw_open,
            &mut kw_changed,
            |ui| {
                if xmp_detected && !self.library.photo_keywords.contains_key(&photo_path) {
                    if let Some(xmp) = rraw_storage::read_xmp_sidecar(&photo_path) {
                        if !xmp.keywords.is_empty() {
                            self.library
                                .photo_keywords
                                .insert(photo_path.clone(), xmp.keywords);
                        } else {
                            self.library
                                .photo_keywords
                                .insert(photo_path.clone(), Vec::new());
                        }
                        if self
                            .library
                            .photo_ratings
                            .get(&photo_path)
                            .copied()
                            .unwrap_or(0)
                            == 0
                        {
                            if let Some(xr) = xmp.rating {
                                self.library.photo_ratings.insert(photo_path.clone(), xr);
                            }
                        }
                        if self
                            .library
                            .photo_labels
                            .get(&photo_path)
                            .copied()
                            .unwrap_or_default()
                            == rraw_core::ColorLabel::None
                        {
                            if let Some(xl) = xmp.label {
                                if xl != rraw_core::ColorLabel::None {
                                    self.library.photo_labels.insert(photo_path.clone(), xl);
                                }
                            }
                        }
                    }
                }

                let current_keywords: Vec<String> = self
                    .library
                    .photo_keywords
                    .get(&photo_path)
                    .cloned()
                    .unwrap_or_default();

                if current_keywords.is_empty() {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(i18n::tc(lang, "Keywords.EmptyHint"))
                                .small()
                                .italics()
                                .weak(),
                        )
                        .wrap(),
                    );
                } else {
                    for kw in &current_keywords {
                        let selected =
                            self.library.filters.dam_filter.keyword.as_deref() == Some(kw.as_str());
                        ui.horizontal(|ui| {
                            ui.scope(|ui| {
                                ui.set_max_width((ui.available_width() - 32.0).max(80.0));
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                if ui
                                    .selectable_label(selected, kw)
                                    .on_hover_text(i18n::tc(lang, "Keywords.FilterTooltip"))
                                    .clicked()
                                {
                                    if selected {
                                        self.library.filters.dam_filter.keyword = None;
                                        self.library.filters.dam_keyword_input.clear();
                                    } else {
                                        self.library.filters.dam_filter.keyword = Some(kw.clone());
                                        self.library.filters.dam_keyword_input = kw.clone();
                                    }
                                    self.library.filters.active_smart_collection_id = None;
                                    self.dispatch_dam_query(Some(ui.ctx()));
                                }
                            });
                            ui.add_space(4.0);
                            if ui
                                .small_button("✖")
                                .on_hover_text(i18n::tc(lang, "Keywords.RemoveTooltip"))
                                .clicked()
                            {
                                let mut updated = current_keywords.clone();
                                updated.retain(|k| k != kw);
                                self.persist_photo_keywords(&photo_path, &updated, ui.ctx());
                            }
                        });
                    }
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let input_w = (ui.available_width() - 88.0).max(80.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.library.new_keyword_input)
                            .desired_width(input_w)
                            .clip_text(true)
                            .hint_text(i18n::tc(lang, "Keywords.InputHint")),
                    );

                    let add_clicked = ui.small_button(i18n::tc(lang, "Keywords.AddBtn")).clicked();
                    let enter_pressed =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                    if add_clicked || enter_pressed {
                        let input = std::mem::take(&mut self.library.new_keyword_input);
                        let mut updated = current_keywords.clone();
                        let mut changed = false;
                        for token in input.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                            if updated.len() >= MAX_PHOTO_KEYWORDS {
                                break;
                            }
                            if !updated.iter().any(|existing| existing == token) {
                                updated.push(token.to_owned());
                                changed = true;
                            }
                        }
                        if changed {
                            self.persist_photo_keywords(&photo_path, &updated, ui.ctx());
                        }
                    }
                });

                if xmp_detected
                    && ui
                        .small_button(i18n::tc(lang, "Keywords.ImportXmpBtn"))
                        .clicked()
                {
                    if let Some(xmp) = rraw_storage::read_xmp_sidecar(&photo_path) {
                        let mut updated = current_keywords.clone();
                        for kw in xmp.keywords {
                            if updated.len() >= MAX_PHOTO_KEYWORDS {
                                break;
                            }
                            if !updated.contains(&kw) {
                                updated.push(kw);
                            }
                        }
                        if let Some(xr) = xmp.rating {
                            self.library.photo_ratings.insert(photo_path.clone(), xr);
                        }
                        if let Some(xl) = xmp.label {
                            if xl != rraw_core::ColorLabel::None {
                                self.library.photo_labels.insert(photo_path.clone(), xl);
                            }
                        }
                        self.persist_photo_keywords(&photo_path, &updated, ui.ctx());
                    }
                }

                let suggestions: Vec<String> = self
                    .library
                    .filters
                    .dam_available_keywords
                    .iter()
                    .filter(|kw| !current_keywords.contains(*kw))
                    .take(8)
                    .cloned()
                    .collect();

                if !suggestions.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for kw in suggestions {
                            if ui.small_button(format!("+ {kw}")).clicked()
                                && current_keywords.len() < MAX_PHOTO_KEYWORDS
                            {
                                let mut updated = current_keywords.clone();
                                updated.push(kw);
                                self.persist_photo_keywords(&photo_path, &updated, ui.ctx());
                            }
                        }
                    });
                }
            },
        );

        if kw_changed {
            self.layout_config.inspector.keywords_section_open = kw_open;
            self.layout_config.save();
        }
    }

    fn persist_photo_keywords(
        &mut self,
        path: &std::path::Path,
        keywords: &[String],
        ui_ctx: &egui::Context,
    ) {
        self.library
            .photo_keywords
            .insert(path.to_path_buf(), keywords.to_vec());

        if !self.library.session_read_only {
            let grading = self
                .library
                .photo_gradings
                .get(path)
                .cloned()
                .unwrap_or_else(|| self.session.grading.clone());
            let rating = self.library.photo_ratings.get(path).copied().unwrap_or(0);
            let pick_status = self
                .library
                .photo_picks
                .get(path)
                .copied()
                .unwrap_or_default();
            let color_label = self
                .library
                .photo_labels
                .get(path)
                .copied()
                .unwrap_or_default();
            let history = SidecarHistoryRef {
                snapshots: &self.session.snapshots,
                virtual_copies: &self.session.virtual_copies,
                active_virtual_copy: self.session.active_virtual_copy,
                master_recipe: self.session.master_recipe.as_deref(),
                keywords: Some(keywords),
            };
            save_photo_sidecars_with_history(
                path,
                &grading,
                rating,
                pick_status,
                color_label,
                history,
            );
        }

        if let Some(dam) = self.library.session_dam.as_ref().or(self
            .library
            .filters
            .dam_query_index
            .as_ref())
        {
            let _ = dam.update_photo_keywords(path, keywords);
        }
        self.dispatch_dam_query(Some(ui_ctx));
    }
}
