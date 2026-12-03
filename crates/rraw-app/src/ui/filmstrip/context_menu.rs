#![forbid(unsafe_code)]

//! Right-click context menu for filmstrip and lighttable grid thumbnail cards.

use std::path::{Path, PathBuf};

use egui::Color32;
use rraw_core::{ColorLabel, PickStatus};

use crate::i18n::{tc, Key, Language};

/// Ordered color labels offered in menus and filters, with their shortcut hint.
pub const COLOR_LABEL_CHOICES: [(ColorLabel, &str, Option<&str>); 5] = [
    (ColorLabel::Red, "Label.Red", Some("6")),
    (ColorLabel::Yellow, "Label.Yellow", Some("7")),
    (ColorLabel::Green, "Label.Green", Some("8")),
    (ColorLabel::Blue, "Label.Blue", Some("9")),
    (ColorLabel::Purple, "Label.Purple", None),
];

/// Deferred actions emitted by a thumbnail card context menu.
#[derive(Default)]
pub struct CardContextActions {
    pub copy_recipe_path: Option<PathBuf>,
    pub paste_recipe_path: Option<PathBuf>,
    pub paste_selective_path: Option<PathBuf>,
    pub toggle_export_path: Option<PathBuf>,
    pub clear_selection: bool,
    pub set_rating: Option<(PathBuf, u8)>,
    pub set_pick: Option<(PathBuf, PickStatus)>,
    pub set_label: Option<(PathBuf, ColorLabel)>,
    pub delete_file_path: Option<PathBuf>,
}

/// Parameters required to display a card's right-click context menu.
pub struct ContextMenuParams<'a> {
    pub entry: &'a Path,
    pub lang: Language,
    pub is_in_selection: bool,
    pub selection_len: usize,
    pub has_clipboard: bool,
    pub clipboard_summary: Option<&'a str>,
    pub rating: u8,
    pub pick: PickStatus,
    pub label: ColorLabel,
    pub is_generated_merge: bool,
}

/// Paints a small filled color swatch followed by a selectable label; returns `true` when clicked.
pub fn swatch_selectable(
    ui: &mut egui::Ui,
    color: Option<Color32>,
    selected: bool,
    text: &str,
) -> bool {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
        let center = rect.center();
        match color {
            Some(col) => {
                ui.painter().circle_filled(center, 5.5, col);
            }
            None => {
                ui.painter().circle_stroke(
                    center,
                    5.0,
                    egui::Stroke::new(1.0, Color32::from_rgb(130, 136, 150)),
                );
            }
        }
        ui.selectable_label(selected, text).clicked()
    })
    .inner
}

/// Attaches the right-click context menu: rating, pick status, color label, recipe copy/paste,
/// and batch selection toggling.
pub fn attach_card_context_menu(
    response: &egui::Response,
    params: &ContextMenuParams<'_>,
    actions: &mut CardContextActions,
) {
    let lang = params.lang;
    let t = |k: Key| k.translate(lang);

    response.context_menu(|ui| {
        ui.set_min_width(230.0);

        if params.is_in_selection && params.selection_len > 1 {
            ui.label(
                egui::RichText::new(format!(
                    "{} : {}",
                    tc(lang, "Card.SelectionScope"),
                    params.selection_len
                ))
                .small()
                .color(Color32::from_rgb(120, 170, 240)),
            );
            ui.separator();
        }

        render_rating_submenu(ui, params, actions);
        render_status_submenu(ui, params, actions);
        render_color_submenu(ui, params, actions);

        ui.separator();
        if ui.button(t(Key::FilmstripCopyRecipe)).clicked() {
            actions.copy_recipe_path = Some(params.entry.to_path_buf());
            ui.close();
        }

        let paste_label = if params.is_in_selection && params.selection_len > 1 {
            format!(
                "{} ({})",
                t(Key::FilmstripPasteRecipeSelection),
                params.selection_len
            )
        } else {
            t(Key::FilmstripPasteRecipeThis).to_owned()
        };
        let paste_btn = egui::Button::new(paste_label);
        if ui.add_enabled(params.has_clipboard, paste_btn).clicked() {
            actions.paste_recipe_path = Some(params.entry.to_path_buf());
            ui.close();
        }
        if ui
            .add_enabled(
                params.has_clipboard,
                egui::Button::new(tc(lang, "Card.PasteSelective")),
            )
            .clicked()
        {
            actions.paste_selective_path = Some(params.entry.to_path_buf());
            ui.close();
        }

        if let Some(summary) = params.clipboard_summary {
            ui.label(
                egui::RichText::new(crate::i18n::filmstrip_clipboard_prefix(lang, summary))
                    .small()
                    .color(Color32::from_rgb(140, 150, 165)),
            );
        }

        ui.separator();
        let chk_label = crate::i18n::filmstrip_toggle_batch_label(lang, params.is_in_selection);
        if ui.button(chk_label).clicked() {
            actions.toggle_export_path = Some(params.entry.to_path_buf());
            ui.close();
        }
        if params.selection_len > 0
            && ui
                .button(format!(
                    "{} ({})",
                    tc(lang, "Filters.ClearSelection"),
                    params.selection_len
                ))
                .clicked()
        {
            actions.clear_selection = true;
            ui.close();
        }
        if params.is_generated_merge {
            ui.separator();
            if ui
                .button(
                    egui::RichText::new(tc(lang, "CardContextDeleteFile"))
                        .color(egui::Color32::from_rgb(235, 100, 100)),
                )
                .clicked()
            {
                actions.delete_file_path = Some(params.entry.to_path_buf());
                ui.close();
            }
        }
    });
}

fn render_rating_submenu(
    ui: &mut egui::Ui,
    params: &ContextMenuParams<'_>,
    actions: &mut CardContextActions,
) {
    let lang = params.lang;
    ui.menu_button(tc(lang, "Card.Rating"), |ui| {
        for stars in 0..=5_u8 {
            let text = if stars == 0 {
                format!("{}   0", tc(lang, "Card.NoRating"))
            } else {
                format!("{}   {stars}", "★".repeat(usize::from(stars)))
            };
            if ui.selectable_label(params.rating == stars, text).clicked() {
                actions.set_rating = Some((params.entry.to_path_buf(), stars));
                ui.close();
            }
        }
    });
}

fn render_status_submenu(
    ui: &mut egui::Ui,
    params: &ContextMenuParams<'_>,
    actions: &mut CardContextActions,
) {
    let lang = params.lang;
    ui.menu_button(tc(lang, "Card.Status"), |ui| {
        let choices = [
            (
                PickStatus::Pick,
                "Card.Pick",
                "F",
                Some(Color32::from_rgb(70, 215, 110)),
            ),
            (
                PickStatus::Reject,
                "Card.Reject",
                "X",
                Some(Color32::from_rgb(235, 80, 80)),
            ),
            (PickStatus::Unflagged, "Card.Unflag", "U", None),
        ];
        for (pick, key, hint, color) in choices {
            let text = format!("{}   {hint}", tc(lang, key));
            if swatch_selectable(ui, color, params.pick == pick, &text) {
                actions.set_pick = Some((params.entry.to_path_buf(), pick));
                ui.close();
            }
        }
    });
}

fn render_color_submenu(
    ui: &mut egui::Ui,
    params: &ContextMenuParams<'_>,
    actions: &mut CardContextActions,
) {
    let lang = params.lang;
    ui.menu_button(tc(lang, "Card.Color"), |ui| {
        for (label, key, hint) in COLOR_LABEL_CHOICES {
            let text = match hint {
                Some(h) => format!("{}   {h}", tc(lang, key)),
                None => tc(lang, key).to_owned(),
            };
            let color = super::badges::color_label_rgb(label);
            if swatch_selectable(ui, color, params.label == label, &text) {
                actions.set_label = Some((params.entry.to_path_buf(), label));
                ui.close();
            }
        }
        ui.separator();
        if swatch_selectable(
            ui,
            None,
            params.label == ColorLabel::None,
            tc(lang, "Label.None"),
        ) {
            actions.set_label = Some((params.entry.to_path_buf(), ColorLabel::None));
            ui.close();
        }
    });
}
