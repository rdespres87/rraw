#![forbid(unsafe_code)]

//! Live Rec.709 Cb/Cr vectorscope canvas renderer for the scopes panel.

use egui::Color32;

/// Renders a circular Rec.709 Cb/Cr vectorscope from a 64x64 bin grid.
pub fn render_vectorscope_canvas(ui: &mut egui::Ui, bins: &[u32], height: f32) {
    let (rect, _response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, 4.0, Color32::from_rgb(12, 13, 16));
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0, Color32::from_rgb(38, 42, 50)),
        egui::StrokeKind::Outside,
    );

    let center = rect.center();
    let radius = (rect.height().min(rect.width()) * 0.5 - 6.0).max(16.0);

    let grid_stroke = egui::Stroke::new(1.0, Color32::from_rgb(30, 34, 42));
    for frac in [0.25_f32, 0.50, 0.75, 1.0] {
        painter.circle_stroke(center, radius * frac, grid_stroke);
    }
    painter.line_segment(
        [
            egui::pos2(center.x - radius, center.y),
            egui::pos2(center.x + radius, center.y),
        ],
        grid_stroke,
    );
    painter.line_segment(
        [
            egui::pos2(center.x, center.y - radius),
            egui::pos2(center.x, center.y + radius),
        ],
        grid_stroke,
    );

    // Skin-tone I-line (~123 deg in Cb/Cr space: upper-left orange/skin axis)
    let skin_angle = 123.0_f32.to_radians();
    let i_end = egui::pos2(
        center.x + radius * skin_angle.cos(),
        center.y - radius * skin_angle.sin(),
    );
    painter.line_segment(
        [center, i_end],
        egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(195, 145, 95, 110)),
    );

    // Rec.709 primary/secondary targets (Cb, Cr, label)
    const TARGETS: &[(f32, f32, &str)] = &[
        (-0.1146, 0.5000, "R"),
        (-0.3854, 0.1146, "Yl"),
        (-0.3854, -0.4542, "G"),
        (0.1146, -0.5000, "Cy"),
        (0.5000, -0.0458, "B"),
        (0.3854, 0.4542, "Mg"),
    ];
    for &(cb, cr, label) in TARGETS {
        let px = center.x + cb * 2.0 * radius * 0.85;
        let py = center.y - cr * 2.0 * radius * 0.85;
        let pos = egui::pos2(px, py);
        painter.rect_stroke(
            egui::Rect::from_center_size(pos, egui::vec2(5.0, 5.0)),
            0.0,
            egui::Stroke::new(1.0, Color32::from_rgb(160, 168, 180)),
            egui::StrokeKind::Middle,
        );
        painter.text(
            pos + egui::vec2(5.0, -5.0),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::monospace(8.5),
            Color32::from_rgb(160, 168, 180),
        );
    }

    let max_bin = bins.iter().copied().max().unwrap_or(1).max(1) as f32;
    let r_sq = radius * radius;
    for (idx, &count) in bins.iter().take(4096).enumerate() {
        if count == 0 {
            continue;
        }
        let vx = idx % 64;
        let vy = idx / 64;
        let cb = (vx as f32 / 63.0) - 0.5;
        let cr = 0.5 - (vy as f32 / 63.0);
        let px = center.x + cb * 2.0 * radius;
        let py = center.y - cr * 2.0 * radius;

        let dx = px - center.x;
        let dy = py - center.y;
        if dx * dx + dy * dy > r_sq {
            continue;
        }

        let r = (0.65 + 1.5748 * cr).clamp(0.0, 1.0);
        let g = (0.65 - 0.1873 * cb - 0.4681 * cr).clamp(0.0, 1.0);
        let b = (0.65 + 1.8556 * cb).clamp(0.0, 1.0);
        let intensity = (count as f32 / max_bin).sqrt().clamp(0.0, 1.0);
        let alpha = (60.0 + 195.0 * intensity).round().clamp(60.0, 255.0) as u8;

        painter.circle_filled(
            egui::pos2(px, py),
            1.6,
            Color32::from_rgba_unmultiplied(
                (r * 255.0) as u8,
                (g * 255.0) as u8,
                (b * 255.0) as u8,
                alpha,
            ),
        );
    }
}
