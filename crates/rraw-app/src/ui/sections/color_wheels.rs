//! 3-Way ACEScg Color Wheels inspector section (Shadows, Midtones, Highlights).
#![forbid(unsafe_code)]

use crate::i18n::{Key, Language};
use crate::ui::sections::SectionOutput;
use egui::{Color32, Pos2, Sense, Stroke, Ui, Vec2};
use rraw_core::{ColorBalanceParams, ColorBalanceWheel};

const WHEEL_SEGMENTS: usize = 128;

/// Renders the interactive 3-way ACEScg color wheels and luma sliders.
pub fn render(ui: &mut Ui, params: &mut ColorBalanceParams, cur_lang: Language) -> SectionOutput {
    let mut changed = false;
    let t = |k: Key| k.translate(cur_lang);

    for (id_salt, title_key, wheel) in [
        ("cw_shadows", Key::ColorBalanceShadows, &mut params.shadows),
        (
            "cw_midtones",
            Key::ColorBalanceMidtones,
            &mut params.midtones,
        ),
        (
            "cw_highlights",
            Key::ColorBalanceHighlights,
            &mut params.highlights,
        ),
    ] {
        changed |= render_single_wheel(ui, id_salt, t(title_key), wheel, t(Key::ColorBalanceLuma));
    }

    if changed {
        ui.ctx().request_repaint();
        SectionOutput::custom_and_preview()
    } else {
        SectionOutput::nothing()
    }
}

fn paint_gradient_wheel(painter: &egui::Painter, center: Pos2, radius: f32) {
    let mut mesh = egui::epaint::Mesh::default();
    mesh.vertices.push(egui::epaint::Vertex {
        pos: center,
        uv: egui::epaint::WHITE_UV,
        color: Color32::from_rgb(192, 194, 198),
    });

    let inner_r = (radius - 0.75).max(1.0);
    let outer_r = radius + 0.75;

    for i in 0..WHEEL_SEGMENTS {
        let frac = i as f32 / WHEEL_SEGMENTS as f32;
        let angle = frac * std::f32::consts::TAU;
        let cos_a = angle.cos();
        let sin_a = angle.sin();
        let base = Color32::from(egui::epaint::Hsva::new(frac, 0.85, 0.88, 1.0));
        let aa_outer = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 0);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(center.x + cos_a * inner_r, center.y - sin_a * inner_r),
            uv: egui::epaint::WHITE_UV,
            color: base,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: Pos2::new(center.x + cos_a * outer_r, center.y - sin_a * outer_r),
            uv: egui::epaint::WHITE_UV,
            color: aa_outer,
        });
    }

    for i in 0..WHEEL_SEGMENTS {
        let next = (i + 1) % WHEEL_SEGMENTS;
        let i_in = (1 + i * 2) as u32;
        let i_out = i_in + 1;
        let n_in = (1 + next * 2) as u32;
        let n_out = n_in + 1;
        mesh.indices.extend_from_slice(&[0, i_in, n_in]);
        mesh.indices.extend_from_slice(&[i_in, i_out, n_in]);
        mesh.indices.extend_from_slice(&[n_in, i_out, n_out]);
    }

    painter.add(egui::Shape::mesh(mesh));
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(1.5, Color32::from_rgb(56, 60, 68)),
    );
}

fn render_single_wheel(
    ui: &mut Ui,
    id_salt: &str,
    title: &str,
    wheel: &mut ColorBalanceWheel,
    luma_label: &str,
) -> bool {
    let mut changed = false;

    ui.horizontal(|ui| {
        ui.strong(title);
        if ui
            .add_enabled(!wheel.is_neutral(), egui::Button::new("↺").small())
            .clicked()
        {
            *wheel = ColorBalanceWheel::default();
            changed = true;
        }
    });

    ui.horizontal(|ui| {
        ui.push_id(id_salt, |ui| {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click_and_drag());
            let center = Pos2::new(rect.center().x.round(), rect.center().y.round());
            let radius = 19.0;
            let painter = ui.painter();

            paint_gradient_wheel(painter, center, radius);

            painter.circle_filled(
                center,
                2.0,
                Color32::from_rgba_unmultiplied(40, 42, 48, 170),
            );

            let rad = wheel.hue_deg.to_radians();
            let chroma = wheel.chroma.clamp(0.0, 1.0);
            let puck = Pos2::new(
                center.x + rad.cos() * chroma * radius,
                center.y - rad.sin() * chroma * radius,
            );
            painter.line_segment(
                [center, puck],
                Stroke::new(1.8, Color32::from_rgb(40, 42, 48)),
            );
            painter.circle(puck, 2.5, Color32::WHITE, Stroke::new(0.9, Color32::BLACK));

            if resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let dx = pos.x - center.x;
                    let dy = -(pos.y - center.y);
                    wheel.chroma = (dx.hypot(dy) / radius).clamp(0.0, 1.0);
                    wheel.hue_deg = dy.atan2(dx).to_degrees().rem_euclid(360.0);
                    changed = true;
                }
            }
        });

        ui.vertical(|ui| {
            ui.add_space(12.0);
            let luma_resp = ui.add(
                egui::Slider::new(&mut wheel.luma, -1.0..=1.0)
                    .text(luma_label)
                    .show_value(true),
            );
            if luma_resp.changed() {
                changed = true;
            }
        });
    });

    changed
}
