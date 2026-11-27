#![forbid(unsafe_code)]

//! Overlay badges, selection checkboxes, filenames, and star ratings for filmstrip cards.

use egui::Color32;

/// Paints the top-left RAW/format extension pill inside `thumb_rect`.
pub fn paint_format_badge(painter: &egui::Painter, thumb_rect: egui::Rect, ext: &str) {
    let badge_rect = egui::Rect::from_min_size(
        thumb_rect.min + egui::vec2(3.0, 3.0),
        egui::vec2(30.0, 13.0),
    );
    painter.rect_filled(
        badge_rect,
        2.0,
        Color32::from_rgba_premultiplied(0, 0, 0, 180),
    );
    painter.text(
        badge_rect.center(),
        egui::Align2::CENTER_CENTER,
        ext,
        egui::FontId::monospace(9.0),
        Color32::from_rgb(200, 210, 230),
    );
}

/// Paints the green dot indicating the photo is warm in the decoded cache.
pub fn paint_cache_indicator(painter: &egui::Painter, thumb_rect: egui::Rect) {
    painter.text(
        egui::pos2(thumb_rect.max.x - 26.0, thumb_rect.min.y + 3.0),
        egui::Align2::RIGHT_TOP,
        "●",
        egui::FontId::proportional(11.0),
        Color32::from_rgb(80, 220, 120),
    );
}

/// Paints the top-right batch selection checkbox and returns `true` if clicked this frame.
pub fn paint_selection_checkbox(
    ui: &egui::Ui,
    painter: &egui::Painter,
    response: &egui::Response,
    thumb_rect: egui::Rect,
    is_multi_selected: bool,
) -> bool {
    let chk_rect = egui::Rect::from_min_size(
        egui::pos2(thumb_rect.max.x - 23.0, thumb_rect.min.y + 2.0),
        egui::vec2(20.0, 20.0),
    );
    let pointer_pos = ui.input(|i| i.pointer.interact_pos());
    let hovered_chk = ui
        .input(|i| i.pointer.hover_pos())
        .is_some_and(|p| chk_rect.expand(2.0).contains(p));
    if hovered_chk {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let clicked_chk =
        response.clicked() && pointer_pos.is_some_and(|p| chk_rect.expand(3.0).contains(p));

    if is_multi_selected {
        painter.circle_filled(chk_rect.center(), 9.0, Color32::from_rgb(30, 130, 240));
        painter.text(
            chk_rect.center(),
            egui::Align2::CENTER_CENTER,
            "✓",
            egui::FontId::proportional(12.0),
            Color32::WHITE,
        );
    } else {
        let circle_col = if hovered_chk {
            Color32::from_rgba_premultiplied(50, 130, 230, 220)
        } else {
            Color32::from_rgba_premultiplied(0, 0, 0, 140)
        };
        painter.circle_filled(chk_rect.center(), 8.0, circle_col);
        painter.circle_stroke(
            chk_rect.center(),
            8.0,
            egui::Stroke::new(1.2, Color32::from_rgb(160, 175, 200)),
        );
    }

    clicked_chk
}

/// Safely truncates a filename to at most 14 Unicode scalar values for card display.
#[must_use]
pub fn truncate_card_filename(file_name: &str) -> String {
    if file_name.chars().count() > 14 {
        let prefix: String = file_name.chars().take(13).collect();
        format!("{prefix}…")
    } else {
        file_name.to_owned()
    }
}

/// Paints the truncated filename label centered below the thumbnail.
pub fn paint_file_name(
    painter: &egui::Painter,
    card_rect: egui::Rect,
    file_name: &str,
    is_selected: bool,
) {
    let name_color = if is_selected {
        Color32::WHITE
    } else {
        Color32::from_rgb(200, 205, 215)
    };
    painter.text(
        egui::pos2(card_rect.center().x, card_rect.min.y + 70.0),
        egui::Align2::CENTER_TOP,
        truncate_card_filename(file_name),
        egui::FontId::proportional(10.5),
        name_color,
    );
}

/// Paints the 5 interactive star rating glyphs and returns the new rating if a star was clicked.
pub fn paint_star_rating_row(
    ui: &egui::Ui,
    painter: &egui::Painter,
    response: &egui::Response,
    card_rect: egui::Rect,
    current_rating: u8,
) -> Option<u8> {
    let star_y = card_rect.min.y + 90.0;
    let star_spacing = 15.0;
    let star_start_x = card_rect.center().x - (2.0 * star_spacing);

    let hover_pos = ui.input(|i| i.pointer.hover_pos());
    let pointer_pos = ui.input(|i| i.pointer.interact_pos());
    let mut hovered_star = None;
    let mut new_rating = None;

    for s in 1..=5_u8 {
        let star_pos = egui::pos2(star_start_x + (f32::from(s) - 1.0) * star_spacing, star_y);
        let star_rect = egui::Rect::from_center_size(star_pos, egui::vec2(14.0, 14.0));
        if hover_pos.is_some_and(|p| star_rect.contains(p)) {
            hovered_star = Some(s);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() && pointer_pos.is_some_and(|p| star_rect.contains(p)) {
            new_rating = Some(if current_rating == s { 0 } else { s });
        }
    }

    for s in 1..=5_u8 {
        let star_pos = egui::pos2(star_start_x + (f32::from(s) - 1.0) * star_spacing, star_y);
        let is_lit = hovered_star.map_or(s <= current_rating, |h| s <= h);
        let (star_char, star_col) = if is_lit {
            ("★", Color32::from_rgb(255, 205, 50))
        } else {
            ("☆", Color32::from_rgb(75, 80, 95))
        };
        painter.text(
            star_pos,
            egui::Align2::CENTER_CENTER,
            star_char,
            egui::FontId::proportional(13.0),
            star_col,
        );
    }

    new_rating
}

/// Saturated RGB for a color label; `None` for `ColorLabel::None`.
#[must_use]
pub const fn color_label_rgb(label: rraw_core::ColorLabel) -> Option<Color32> {
    Some(match label {
        rraw_core::ColorLabel::None => return None,
        rraw_core::ColorLabel::Red => Color32::from_rgb(220, 40, 40),
        rraw_core::ColorLabel::Yellow => Color32::from_rgb(230, 200, 30),
        rraw_core::ColorLabel::Green => Color32::from_rgb(50, 200, 60),
        rraw_core::ColorLabel::Blue => Color32::from_rgb(40, 110, 230),
        rraw_core::ColorLabel::Purple => Color32::from_rgb(165, 70, 220),
    })
}

/// Paints a small bottom-left pill indicating pick (green flag) or reject (red cross) status.
///
/// Shapes are drawn with vector primitives so they never depend on font glyph coverage.
pub fn paint_pick_badge(
    painter: &egui::Painter,
    thumb_rect: egui::Rect,
    pick: rraw_core::PickStatus,
) {
    if pick == rraw_core::PickStatus::Unflagged {
        return;
    }
    let pill = egui::Rect::from_min_max(
        egui::pos2(thumb_rect.min.x + 3.0, thumb_rect.max.y - 18.0),
        egui::pos2(thumb_rect.min.x + 21.0, thumb_rect.max.y - 3.0),
    );
    painter.rect_filled(pill, 3.0, Color32::from_rgba_premultiplied(0, 0, 0, 200));
    let c = pill.center();
    match pick {
        rraw_core::PickStatus::Pick => {
            let col = Color32::from_rgb(70, 215, 110);
            let pole_top = egui::pos2(c.x - 4.0, c.y - 5.0);
            let pole_bottom = egui::pos2(c.x - 4.0, c.y + 5.5);
            painter.line_segment([pole_top, pole_bottom], egui::Stroke::new(1.6, col));
            painter.add(egui::Shape::convex_polygon(
                vec![
                    pole_top,
                    egui::pos2(c.x + 5.0, c.y - 2.5),
                    egui::pos2(c.x - 4.0, c.y + 0.5),
                ],
                col,
                egui::Stroke::NONE,
            ));
        }
        rraw_core::PickStatus::Reject => {
            let stroke = egui::Stroke::new(2.0, Color32::from_rgb(235, 80, 80));
            let d = 4.0;
            painter.line_segment(
                [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x - d, c.y + d), egui::pos2(c.x + d, c.y - d)],
                stroke,
            );
        }
        rraw_core::PickStatus::Unflagged => {}
    }
}

/// Paints a filled circle at bottom-right of `thumb_rect` for a color label.
pub fn paint_color_label_dot(
    painter: &egui::Painter,
    thumb_rect: egui::Rect,
    label: rraw_core::ColorLabel,
) {
    let Some(col) = color_label_rgb(label) else {
        return;
    };
    let center = egui::pos2(thumb_rect.max.x - 9.0, thumb_rect.max.y - 9.0);
    painter.circle_filled(center, 5.5, col);
    painter.circle_stroke(
        center,
        5.5,
        egui::Stroke::new(1.2, Color32::from_rgb(20, 22, 26)),
    );
}

#[cfg(test)]
mod tests {
    use super::truncate_card_filename;

    #[test]
    fn truncates_multibyte_utf8_filename_safely() {
        let short = truncate_card_filename("IMG_001.CR3");
        assert_eq!(short, "IMG_001.CR3");

        let utf8_long = truncate_card_filename("été_pyrénées_2026_raw.dng");
        assert_eq!(utf8_long.chars().count(), 14);
        assert!(utf8_long.ends_with('…'));
    }
}
