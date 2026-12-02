#![forbid(unsafe_code)]

//! Left-sidebar History, persistent Snapshots, and Virtual Copies panel.

use crate::app::RrawApp;
use crate::controllers::session::PhotoSession;
use crate::i18n::tc;

impl RrawApp {
    /// Renders the `History` tab containing Virtual Copies (`<= 8`), persistent Snapshots (`<= 10`),
    /// and the volatile session Undo/Redo stack controls.
    pub(crate) fn render_history_tab(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();

        let Some(photo) = &self.session.loaded_photo else {
            ui.label(tc(lang, "History.EmptyUndo"));
            return;
        };

        let rating = self
            .library
            .photo_ratings
            .get(&photo.path)
            .copied()
            .unwrap_or(photo.rating);

        egui::ScrollArea::vertical().show(ui, |ui| {
            // 1. Virtual Copies
            let vc_count = self.session.virtual_copies.len();
            ui.horizontal(|ui| {
                ui.strong(tc(lang, "History.VirtualCopiesTitle"));
                ui.weak(format!("{vc_count}/{}", PhotoSession::MAX_VIRTUAL_COPIES));
            });

            if vc_count < PhotoSession::MAX_VIRTUAL_COPIES {
                if ui.button(tc(lang, "History.VirtualCopyCreate")).clicked() {
                    let next_idx = vc_count + 1;
                    if self
                        .session
                        .create_virtual_copy(format!("Copy {next_idx}"), rating)
                        .is_ok()
                    {
                        self.save_current_photo_sidecar();
                    }
                }
            } else {
                ui.weak(tc(lang, "History.VirtualCopyLimit"));
            }

            let master_selected = self.session.active_virtual_copy.is_none();
            if ui
                .selectable_label(master_selected, tc(lang, "History.MasterCopy"))
                .clicked()
                && self.session.switch_virtual_copy(None, rating)
            {
                self.save_current_photo_sidecar();
            }

            let mut switch_target: Option<usize> = None;
            let mut delete_vc_idx: Option<usize> = None;
            for (i, copy) in self.session.virtual_copies.iter().enumerate() {
                let selected = self.session.active_virtual_copy == Some(i);
                ui.horizontal(|ui| {
                    if ui.selectable_label(selected, copy.name.as_str()).clicked() {
                        switch_target = Some(i);
                    }
                    if ui.small_button("✖").clicked() {
                        delete_vc_idx = Some(i);
                    }
                });
            }
            if let Some(idx) = switch_target {
                if self.session.switch_virtual_copy(Some(idx), rating) {
                    self.save_current_photo_sidecar();
                }
            }
            if let Some(idx) = delete_vc_idx {
                if self.session.delete_virtual_copy(idx, rating) {
                    self.save_current_photo_sidecar();
                }
            }

            ui.separator();

            // 2. Persistent Snapshots
            let snap_count = self.session.snapshots.len();
            ui.horizontal(|ui| {
                ui.strong(tc(lang, "History.SnapshotsTitle"));
                ui.weak(format!("{snap_count}/{}", PhotoSession::MAX_SNAPSHOTS));
            });

            if snap_count < PhotoSession::MAX_SNAPSHOTS {
                if ui.button(tc(lang, "History.SnapshotCreate")).clicked() {
                    let next_idx = snap_count + 1;
                    if self
                        .session
                        .create_snapshot(format!("Snapshot {next_idx}"), rating)
                        .is_ok()
                    {
                        self.save_current_photo_sidecar();
                    }
                }
            } else {
                ui.weak(tc(lang, "History.SnapshotLimit"));
            }

            if snap_count == 0 {
                ui.weak(tc(lang, "History.EmptySnapshots"));
            }

            let mut restore_idx: Option<usize> = None;
            let mut delete_snap_idx: Option<usize> = None;
            for (i, snap) in self.session.snapshots.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button(snap.name.as_str()).clicked() {
                        restore_idx = Some(i);
                    }
                    if ui.small_button("✖").clicked() {
                        delete_snap_idx = Some(i);
                    }
                });
            }
            if let Some(idx) = restore_idx {
                if self.session.restore_snapshot(idx) {
                    self.save_current_photo_sidecar();
                }
            }
            if let Some(idx) = delete_snap_idx {
                if self.session.delete_snapshot(idx) {
                    self.save_current_photo_sidecar();
                }
            }

            ui.separator();

            // 3. Volatile Session Undo Stack
            ui.strong(tc(lang, "History.UndoTitle"));
            let undo_label = tc(lang, "History.UndoSteps")
                .replace("{count}", &self.session.undo_len().to_string());
            ui.label(undo_label);

            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.session.can_undo(), egui::Button::new("↩ Undo"))
                    .clicked()
                    && self.undo_grading()
                {
                    self.sync_active_photo_grading_cache();
                    ui.ctx().request_repaint();
                }
                if ui
                    .add_enabled(self.session.can_redo(), egui::Button::new("↪ Redo"))
                    .clicked()
                    && self.redo_grading()
                {
                    self.sync_active_photo_grading_cache();
                    ui.ctx().request_repaint();
                }
            });
        });
    }
}
