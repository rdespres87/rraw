#![forbid(unsafe_code)]

//! Centralized CoreML / Apple Neural Engine AI models status and folder manager modal.

use egui::Color32;
use rraw_coreml::{CoreMlEngine, CoreMlModelKind, ModelLoadStatus};

use crate::app::RrawApp;
use crate::controllers::export::ActiveModalDialog;
use crate::i18n::Key;

/// Creates (if needed) and opens `~/Library/Application Support/rraw/models` in Finder.
pub(crate) fn open_models_folder() {
    let Some(dest) = rraw_coreml::default_user_models_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dest);
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&dest).spawn();
    }
}

impl RrawApp {
    /// Renders the centralized CoreML / ANE AI Models manager modal.
    pub fn render_models_dialog(&mut self, ctx: &egui::Context) {
        if !self.export.show_models_dialog {
            return;
        }

        let mut is_open = self.export.show_models_dialog;
        let mut close_requested = false;

        egui::Window::new(self.t(Key::AiModelsModalTitle))
            .id(egui::Id::NULL.with("ai_models_modal"))
            .open(&mut is_open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(self.t(Key::AiModelsModalSubtitle))
                            .small()
                            .weak(),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);

                let engine = CoreMlEngine::new();
                let denoise_status = match engine.model_status(CoreMlModelKind::DenoiseRgb) {
                    s @ ModelLoadStatus::Loaded { .. } => s,
                    _ => engine.model_status(CoreMlModelKind::DenoiseCfa),
                };
                let clip_status = match (
                    engine.model_status(CoreMlModelKind::MobileClip),
                    engine.model_status(CoreMlModelKind::MobileClipText),
                ) {
                    (s @ ModelLoadStatus::Loaded { .. }, ModelLoadStatus::Loaded { .. }) => s,
                    (s @ ModelLoadStatus::ValidationFailed(_), _)
                    | (_, s @ ModelLoadStatus::ValidationFailed(_)) => s,
                    _ => &ModelLoadStatus::NotFound,
                };
                let roles = [
                    (
                        Key::AiModelsRoleDenoise,
                        denoise_status,
                        "denoise_rgb.mlmodelc / denoise_cfa.mlmodelc",
                    ),
                    (
                        Key::AiModelsRoleSharpen,
                        engine.model_status(CoreMlModelKind::SharpenRgb),
                        "sharpen_rgb.mlmodelc",
                    ),
                    (
                        Key::AiModelsRoleSemantic,
                        engine.model_status(CoreMlModelKind::SemanticSegmenter),
                        "semantic_segmenter.mlmodelc",
                    ),
                    (
                        Key::AiModelsRoleSam,
                        engine.model_status(CoreMlModelKind::SamSegmenter),
                        "sam_segmenter.mlmodelc",
                    ),
                    (
                        Key::AiModelsRoleClip,
                        clip_status,
                        "mobile_clip.mlmodelc + mobile_clip_text.mlmodelc",
                    ),
                ];

                egui::Frame::group(ui.style())
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        for (idx, (role_key, status, bundle_name)) in roles.iter().enumerate() {
                            if idx > 0 {
                                ui.separator();
                            }
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.strong(self.t(*role_key));
                                    ui.label(egui::RichText::new(*bundle_name).small().weak());
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| match status {
                                        ModelLoadStatus::Loaded { .. } => {
                                            ui.label(
                                                egui::RichText::new(self.t(Key::AiModelsStatusAne))
                                                    .small()
                                                    .strong()
                                                    .color(Color32::from_rgb(100, 220, 145)),
                                            );
                                        }
                                        ModelLoadStatus::ValidationFailed(reason) => {
                                            ui.label(
                                                egui::RichText::new(
                                                    self.t(Key::AiModelsStatusError),
                                                )
                                                .small()
                                                .color(Color32::from_rgb(245, 190, 80)),
                                            )
                                            .on_hover_text(reason);
                                        }
                                        ModelLoadStatus::NotFound => {
                                            ui.label(
                                                egui::RichText::new(self.t(Key::AiModelsStatusCpu))
                                                    .small()
                                                    .color(Color32::from_rgb(160, 165, 175)),
                                            );
                                        }
                                    },
                                );
                            });
                        }
                    });

                ui.add_space(6.0);
                if let Some(dir) = rraw_coreml::default_user_models_dir() {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}: {}",
                            self.t(Key::AiModelsFolderPathLabel),
                            dir.display()
                        ))
                        .small()
                        .weak(),
                    );
                }

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(self.t(Key::DetailAneOpenModelsFolder))
                        .on_hover_text(self.t(Key::DetailAneOpenModelsFolderTooltip))
                        .clicked()
                    {
                        open_models_folder();
                    }
                    if ui.button(self.t(Key::AiModelsRefresh)).clicked() {
                        ctx.request_repaint();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(self.t(Key::AiModelsClose)).clicked() {
                            close_requested = true;
                        }
                    });
                });
            });

        if close_requested {
            is_open = false;
        }
        self.export
            .set_dialog_open(ActiveModalDialog::Models, is_open);
    }
}
