#![forbid(unsafe_code)]

//! Detail, denoising and capture sharpening inspector section.

use egui::Ui;

use super::SectionOutput;
use crate::grading::{DemosaicAlgorithm, DenoiseSharpenParams};
use crate::i18n::{Key, Language};

/// Renders the Detail & Denoise darkroom section.
pub fn render(
    ui: &mut Ui,
    denoise_sharpen: &mut DenoiseSharpenParams,
    local_detail: &mut rraw_core::LocalDetailParams,
    photo_iso: Option<u32>,
    cur_lang: Language,
) -> SectionOutput {
    let mut out = SectionOutput::nothing();
    let t = |key: Key| key.translate(cur_lang);

    render_demosaic_card(ui, denoise_sharpen, cur_lang, &mut out);
    ui.add_space(6.0);

    // Hardware ANE Neural Denoising Section
    let caps = rraw_coreml::CoreMlHardwareCapabilities::detect();
    let engine = rraw_coreml::CoreMlEngine::new();
    let active_status = match engine.model_status(rraw_coreml::CoreMlModelKind::DenoiseRgb) {
        loaded @ rraw_coreml::ModelLoadStatus::Loaded { .. } => loaded,
        _ => engine.model_status(rraw_coreml::CoreMlModelKind::DenoiseCfa),
    };
    let models_loaded = matches!(active_status, rraw_coreml::ModelLoadStatus::Loaded { .. });
    egui::Frame::group(ui.style())
        .fill(egui::Color32::from_rgb(26, 32, 40))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let r_ane = ui
                    .checkbox(
                        &mut denoise_sharpen.ane_neural_denoise,
                        egui::RichText::new(t(Key::DetailAneDenoise)).strong(),
                    )
                    .on_hover_text(t(Key::DetailAneDenoiseTooltip));
                if r_ane.changed() {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    match (caps.has_ane, active_status) {
                        (true, rraw_coreml::ModelLoadStatus::Loaded { path, .. }) => {
                            ui.label(
                                egui::RichText::new(t(Key::DetailAneBadgeActive))
                                    .small()
                                    .color(egui::Color32::from_rgb(90, 220, 140)),
                            )
                            .on_hover_text(path.display().to_string());
                        }
                        (_, rraw_coreml::ModelLoadStatus::ValidationFailed(reason)) => {
                            ui.label(
                                egui::RichText::new(t(Key::DetailAneBadgeFallback))
                                    .small()
                                    .color(egui::Color32::from_rgb(235, 170, 60)),
                            )
                            .on_hover_text(reason);
                        }
                        _ => {
                            ui.label(
                                egui::RichText::new(t(Key::DetailAneBadgeFallback))
                                    .small()
                                    .color(egui::Color32::GRAY),
                            )
                            .on_hover_text(
                                "~/Library/Application Support/rraw/models/{denoise_rgb,denoise_cfa}.mlmodelc",
                            );
                        }
                    }
                });
            });

            ui.add_enabled_ui(denoise_sharpen.ane_neural_denoise, |ui| {
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.label(t(Key::DetailAneStrength));
                    let r_strength = ui.add(
                        egui::Slider::new(&mut denoise_sharpen.ane_denoise_strength, 0.0..=100.0)
                            .show_value(true)
                            .suffix("%"),
                    );
                    if r_strength.changed() {
                        out.mark_custom_preset = true;
                        out.needs_preview_update = true;
                        ui.ctx().request_repaint();
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(t(Key::DetailAneStatusTile))
                            .small()
                            .color(egui::Color32::from_rgb(130, 180, 240)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (btn_key, tip_key) = if models_loaded {
                            (
                                Key::DetailAneOpenModelsFolder,
                                Key::DetailAneOpenModelsFolderTooltip,
                            )
                        } else {
                            (
                                Key::DetailAneInstallModels,
                                Key::DetailAneInstallModelsTooltip,
                            )
                        };
                        if ui
                            .small_button(t(btn_key))
                            .on_hover_text(t(tip_key))
                            .clicked()
                        {
                            if models_loaded {
                                open_models_folder();
                            } else {
                                install_models_background(ui.ctx().clone());
                            }
                        }
                    });
                });
            });
        });

    ui.add_space(6.0);
    render_ane_sharpen_card(ui, denoise_sharpen, cur_lang, &caps, &engine, &mut out);
    ui.add_space(6.0);

    egui::Frame::group(ui.style())
        .fill(egui::Color32::from_rgb(26, 32, 40))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let r_classical = ui.checkbox(
                    &mut denoise_sharpen.classical_denoise_enabled,
                    egui::RichText::new(t(Key::DetailClassicalDenoise)).strong(),
                );
                if r_classical.changed() {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_label = if let Some(iso) = photo_iso {
                        format!("{} ({iso})", t(Key::DetailAutoIsoButton))
                    } else {
                        t(Key::DetailAutoIsoButton).to_string()
                    };
                    let r_auto = ui
                        .add_enabled(photo_iso.is_some(), egui::Button::new(btn_label).small())
                        .on_hover_text(t(Key::DetailAutoIsoTooltip));
                    if r_auto.clicked() {
                        if let Some(iso) = photo_iso {
                            denoise_sharpen.apply_auto_iso_exif(iso);
                            out.mark_custom_preset = true;
                            out.needs_preview_update = true;
                            ui.ctx().request_repaint();
                        }
                    }
                });
            });

            ui.add_enabled_ui(denoise_sharpen.classical_denoise_enabled, |ui| {
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(t(Key::InspectorParamChromaDenoise)).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if (denoise_sharpen.color_denoise - 25.0).abs() > 0.1
                            && ui
                                .small_button(t(Key::DetailAutoDenoise))
                                .on_hover_text(t(Key::DetailAutoDenoiseTooltip))
                                .clicked()
                        {
                            denoise_sharpen.color_denoise = 25.0;
                            out.needs_preview_update = true;
                            ui.ctx().request_repaint();
                        }
                    });
                });

                let r_cd = ui
                    .add(
                        egui::Slider::new(&mut denoise_sharpen.color_denoise, 0.0..=100.0)
                            .show_value(true)
                            .suffix("%"),
                    )
                    .on_hover_text(t(Key::DetailChromaTooltip));
                if r_cd.changed() {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }

                ui.add_space(4.0);
                ui.label(egui::RichText::new(t(Key::InspectorParamLumaDenoise)).strong());
                let r_ld = ui
                    .add(
                        egui::Slider::new(&mut denoise_sharpen.luma_denoise, 0.0..=100.0)
                            .show_value(true)
                            .suffix("%"),
                    )
                    .on_hover_text(t(Key::DetailLumaTooltip));
                if r_ld.changed() {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }

                ui.add_space(4.0);
                ui.label(t(Key::InspectorParamCaptureSharpening));
                let r_s = ui.add(
                    egui::Slider::new(&mut denoise_sharpen.capture_sharpening_amount, 0.0..=2.0)
                        .show_value(true),
                );
                if r_s.changed() {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }
            });
        });

    ui.add_space(6.0);
    render_presence_card(ui, local_detail, cur_lang, &mut out);

    out
}

fn render_presence_card(
    ui: &mut Ui,
    local_detail: &mut rraw_core::LocalDetailParams,
    cur_lang: Language,
    out: &mut SectionOutput,
) {
    let bypass_id = ui.scope_id().with("presence_card_bypass");
    let stash_id = ui.scope_id().with("presence_card_stash");
    let mut enabled = !ui.data(|d| d.get_temp::<bool>(bypass_id).unwrap_or(false));

    egui::Frame::group(ui.style())
        .fill(egui::Color32::from_rgb(26, 32, 40))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut enabled,
                        egui::RichText::new(crate::i18n::tc(cur_lang, "DetailPresenceTitle"))
                            .strong(),
                    )
                    .changed()
                {
                    if enabled {
                        if let Some(prev) =
                            ui.data(|d| d.get_temp::<rraw_core::LocalDetailParams>(stash_id))
                        {
                            *local_detail = prev;
                        }
                        ui.data_mut(|d| d.insert_temp(bypass_id, false));
                    } else {
                        let snap = *local_detail;
                        ui.data_mut(|d| {
                            d.insert_temp(stash_id, snap);
                            d.insert_temp(bypass_id, true);
                        });
                        *local_detail = rraw_core::LocalDetailParams::neutral();
                    }
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("↺").clicked() && !local_detail.is_neutral() {
                        *local_detail = rraw_core::LocalDetailParams::neutral();
                        ui.data_mut(|d| d.insert_temp(bypass_id, false));
                        out.mark_custom_preset = true;
                        out.needs_preview_update = true;
                        ui.ctx().request_repaint();
                    }
                });
            });
            ui.add_space(2.0);

            for (label_key, field) in [
                ("InspectorParamMicroDetail", &mut local_detail.micro_detail),
                ("InspectorParamTexture", &mut local_detail.texture),
                ("InspectorParamClarity", &mut local_detail.clarity),
                ("InspectorParamDehaze", &mut local_detail.dehaze),
            ] {
                ui.label(crate::i18n::tc(cur_lang, label_key));
                let mut pct = *field * 100.0;
                let resp = ui.add_enabled(
                    enabled,
                    egui::Slider::new(&mut pct, -100.0..=100.0).show_value(true),
                );
                if resp.double_clicked() {
                    *field = 0.0;
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                } else if resp.changed() {
                    *field = (pct / 100.0).clamp(-1.0, 1.0);
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }
            }
        });
}

fn render_ane_sharpen_card(
    ui: &mut Ui,
    denoise_sharpen: &mut DenoiseSharpenParams,
    cur_lang: Language,
    caps: &rraw_coreml::CoreMlHardwareCapabilities,
    engine: &rraw_coreml::CoreMlEngine,
    out: &mut SectionOutput,
) {
    let t = |key: Key| key.translate(cur_lang);
    egui::Frame::group(ui.style())
        .fill(egui::Color32::from_rgb(26, 32, 40))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let resp = ui
                    .checkbox(
                        &mut denoise_sharpen.ane_neural_sharpen,
                        egui::RichText::new(t(Key::DetailAneSharpen)).strong(),
                    )
                    .on_hover_text(t(Key::DetailAneSharpenTooltip));
                if resp.changed() {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let status = engine.model_status(rraw_coreml::CoreMlModelKind::SharpenRgb);
                    let (color, key, hover) = match (caps.has_ane, status) {
                        (true, rraw_coreml::ModelLoadStatus::Loaded { path, .. }) => (
                            egui::Color32::from_rgb(90, 220, 140),
                            Key::DetailAneBadgeActive,
                            path.display().to_string(),
                        ),
                        (_, rraw_coreml::ModelLoadStatus::ValidationFailed(reason)) => (
                            egui::Color32::from_rgb(235, 170, 60),
                            Key::DetailAneBadgeFallback,
                            reason.clone(),
                        ),
                        _ => (
                            egui::Color32::GRAY,
                            Key::DetailAneBadgeFallback,
                            "~/Library/Application Support/rraw/models/sharpen_rgb.mlmodelc"
                                .to_string(),
                        ),
                    };
                    ui.label(egui::RichText::new(t(key)).color(color).small())
                        .on_hover_text(hover);
                });
            });

            ui.add_enabled_ui(denoise_sharpen.ane_neural_sharpen, |ui| {
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.label(t(Key::DetailAneSharpenStrength));
                    let resp = ui.add(
                        egui::Slider::new(&mut denoise_sharpen.ane_sharpen_strength, 0.0..=100.0)
                            .show_value(true)
                            .suffix("%"),
                    );
                    if resp.changed() {
                        out.mark_custom_preset = true;
                        out.needs_preview_update = true;
                        ui.ctx().request_repaint();
                    }
                });
            });
        });
}

fn render_demosaic_card(
    ui: &mut Ui,
    denoise_sharpen: &mut DenoiseSharpenParams,
    cur_lang: Language,
    out: &mut SectionOutput,
) {
    let t = |key: Key| key.translate(cur_lang);
    egui::Frame::group(ui.style())
        .fill(egui::Color32::from_rgb(26, 32, 40))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut hp = denoise_sharpen.demosaic_algorithm.is_high_precision();
                if ui
                    .checkbox(
                        &mut hp,
                        egui::RichText::new(t(Key::DetailDemosaicHighPrecisionToggle)).strong(),
                    )
                    .on_hover_text(t(Key::DetailDemosaicTooltip))
                    .changed()
                {
                    denoise_sharpen
                        .demosaic_algorithm
                        .toggle_high_precision(false);
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(t(Key::DetailDemosaicAlgorithm));
                let prev = denoise_sharpen.demosaic_algorithm;
                let selected_label = match prev {
                    DemosaicAlgorithm::FastHamiltonAdams => t(Key::DetailDemosaicFast),
                    DemosaicAlgorithm::Rcd => t(Key::DetailDemosaicRcd),
                    DemosaicAlgorithm::Markesteijn3Pass => t(Key::DetailDemosaicMarkesteijn),
                };
                egui::ComboBox::from_id_salt("detail_demosaic_algo_combo")
                    .selected_text(selected_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut denoise_sharpen.demosaic_algorithm,
                            DemosaicAlgorithm::FastHamiltonAdams,
                            t(Key::DetailDemosaicFast),
                        );
                        ui.selectable_value(
                            &mut denoise_sharpen.demosaic_algorithm,
                            DemosaicAlgorithm::Rcd,
                            t(Key::DetailDemosaicRcd),
                        );
                        ui.selectable_value(
                            &mut denoise_sharpen.demosaic_algorithm,
                            DemosaicAlgorithm::Markesteijn3Pass,
                            t(Key::DetailDemosaicMarkesteijn),
                        );
                    });
                if denoise_sharpen.demosaic_algorithm != prev {
                    out.mark_custom_preset = true;
                    out.needs_preview_update = true;
                    ui.ctx().request_repaint();
                }
            });
        });
}

fn open_models_folder() {
    let Some(dest) = rraw_coreml::default_user_models_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dest);
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&dest).spawn();
    }
}

fn install_models_background(ctx: egui::Context) {
    let Some(dest) = rraw_coreml::default_user_models_dir() else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("rraw-models-install".to_string())
        .spawn(move || {
            let _ = std::fs::create_dir_all(&dest);
            if let Ok(exe) = std::env::current_exe() {
                if let Some(parent) = exe.parent() {
                    let bundled = parent.join("../Resources/models");
                    if bundled.is_dir()
                        && rraw_coreml::install_models_from_dir(&bundled, &dest).is_ok()
                    {
                        ctx.request_repaint();
                        return;
                    }
                }
            }
            if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
                let py = home.join(".rraw-coreml-venv/bin/python3");
                let script = std::path::Path::new("scripts/export_coreml_models.py");
                if py.exists() && script.exists() {
                    if let Ok(status) = std::process::Command::new(&py)
                        .args(["scripts/export_coreml_models.py", "--model", "all"])
                        .status()
                    {
                        if status.success() {
                            ctx.request_repaint();
                            return;
                        }
                    }
                }
            }
            if let Some(picked) = rfd::FileDialog::new()
                .set_title("Select folder containing .mlmodelc bundles")
                .pick_folder()
            {
                let _ = rraw_coreml::install_models_from_dir(&picked, &dest);
            }
            ctx.request_repaint();
        });
}
