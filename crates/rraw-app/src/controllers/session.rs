#![forbid(unsafe_code)]

//! Dedicated domain controller managing the active photograph session and its development state.

use crate::preview::{BaseRgbPreview, LoadedPhotoView};
use crate::sidecar::{current_epoch_secs, GradingSnapshot, SidecarRecipe, VirtualCopy};
use crate::state::{DarkroomGradingState, GradingPreset};
use rraw_core::SignedCfaBuffer;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

/// Active photo session state: raw sensor buffers, pre-demosaiced preview, grading state, and bounded Undo/Redo stack.
pub struct PhotoSession {
    /// Currently loaded photograph metadata, if any.
    pub loaded_photo: Option<LoadedPhotoView>,
    /// Decoded signed CFA buffer in RAM.
    pub cached_cfa: Option<SignedCfaBuffer>,
    /// Decoded full-resolution linear RGB buffer for pre-demosaiced / special sensors.
    pub cached_linear_rgb: Option<rraw_decode::LinearRgbBuffer>,
    /// Pre-demosaiced linear RGB base preview for zero-latency slider scrubbing.
    pub base_preview: Option<BaseRgbPreview>,
    /// Demosaicing method used to build the current `base_preview`.
    pub base_preview_demosaic: rraw_core::DemosaicMethod,
    /// Monotonic epoch incremented on each asynchronous re-demosaic request.
    pub demosaic_epoch: u64,
    /// Currently running `(path, method)` re-demosaic job, if any.
    pub in_flight_demosaic: Option<(std::path::PathBuf, rraw_core::DemosaicMethod)>,
    /// Darkroom development parameters.
    pub grading: DarkroomGradingState,
    /// Currently active development preset.
    pub current_preset: GradingPreset,
    /// Cached GPU texture handle for rendering in egui viewport.
    pub preview_texture: Option<egui::TextureHandle>,
    /// Cached GPU texture handle for rendering the untouched original photo.
    pub original_texture: Option<egui::TextureHandle>,
    /// Whether the user has toggled comparison mode to view the original untouched photo.
    pub is_comparing_original: bool,
    /// Flag signaling that preview texture must be re-rendered.
    pub needs_preview_update: bool,
    /// Bounded history stack of prior grading states for `Cmd+Z` Undo.
    pub undo_stack: VecDeque<Arc<DarkroomGradingState>>,
    /// History stack of undone grading states for `Cmd+Shift+Z` Redo.
    pub redo_stack: Vec<Arc<DarkroomGradingState>>,
    /// Indicates whether `grading` has been modified in memory and needs to be flushed to disk sidecars when pointer interaction ends.
    pub sidecar_dirty: bool,
    /// Tracks whether a continuous slider/curve drag is currently active so intermediate drag frames coalesce into a single Undo snapshot.
    pub is_continuous_drag_active: bool,
    /// Persistent named grading snapshots stored in the photo's sidecar (capped at `MAX_SNAPSHOTS`).
    pub snapshots: Vec<GradingSnapshot>,
    /// Persistent named virtual copies stored in the photo's sidecar (capped at `MAX_VIRTUAL_COPIES`).
    pub virtual_copies: Vec<VirtualCopy>,
    /// Active virtual copy index (`None` = Master copy).
    pub active_virtual_copy: Option<usize>,
    /// Preserved Master recipe when a virtual copy is currently active.
    pub master_recipe: Option<Box<SidecarRecipe>>,
}

impl Default for PhotoSession {
    fn default() -> Self {
        Self::new()
    }
}

impl PhotoSession {
    /// Maximum number of Undo snapshots retained per active photograph session.
    pub const MAX_UNDO_HISTORY: usize = 64;
    /// Maximum number of persistent snapshots retained per photograph.
    pub const MAX_SNAPSHOTS: usize = crate::sidecar::MAX_SNAPSHOTS;
    /// Maximum number of virtual copies retained per photograph.
    pub const MAX_VIRTUAL_COPIES: usize = crate::sidecar::MAX_VIRTUAL_COPIES;

    /// Creates an empty initial photo session with default grading and no loaded photo.
    #[must_use]
    pub fn new() -> Self {
        Self {
            loaded_photo: None,
            cached_cfa: None,
            cached_linear_rgb: None,
            base_preview: None,
            base_preview_demosaic: rraw_core::DemosaicMethod::EdgeAwareAdaptive,
            demosaic_epoch: 0,
            in_flight_demosaic: None,
            grading: DarkroomGradingState::default(),
            current_preset: GradingPreset::AsShot,
            preview_texture: None,
            original_texture: None,
            is_comparing_original: false,
            needs_preview_update: false,
            undo_stack: VecDeque::with_capacity(Self::MAX_UNDO_HISTORY),
            redo_stack: Vec::new(),
            sidecar_dirty: false,
            is_continuous_drag_active: false,
            snapshots: Vec::new(),
            virtual_copies: Vec::new(),
            active_virtual_copy: None,
            master_recipe: None,
        }
    }

    /// Returns the absolute path of the currently loaded photo, if present.
    #[must_use]
    pub fn active_path(&self) -> Option<&Path> {
        self.loaded_photo.as_ref().map(|p| p.path.as_path())
    }

    /// Returns true if a photo is loaded in the active session.
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.loaded_photo.is_some()
    }

    /// Signals that the active grading has changed and the preview texture must be regenerated.
    pub fn mark_dirty(&mut self) {
        self.needs_preview_update = true;
    }

    /// Records the current grading state onto the bounded Undo stack before a discrete mutation,
    /// deduplicating identical consecutive snapshots and clearing Redo history.
    pub fn record_undo_snapshot(&mut self) {
        if self.undo_stack.back().map(AsRef::as_ref) == Some(&self.grading) {
            return;
        }
        if self.undo_stack.len() >= Self::MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(Arc::new(self.grading.clone()));
        self.redo_stack.clear();
    }

    /// Pushes an explicit pre-edit snapshot onto the Undo stack if it differs from the current grading state.
    pub fn push_pre_edit_snapshot(&mut self, pre_edit: DarkroomGradingState) {
        if pre_edit == self.grading {
            return;
        }
        if self.undo_stack.back().map(AsRef::as_ref) != Some(&pre_edit) {
            if self.undo_stack.len() >= Self::MAX_UNDO_HISTORY {
                self.undo_stack.pop_front();
            }
            self.undo_stack.push_back(Arc::new(pre_edit));
        }
        self.redo_stack.clear();
    }

    /// Notifies the session that grading parameters were edited during a UI frame.
    /// When `pointer_down` is true across consecutive frames (continuous slider or curve scrubbing),
    /// only the initial pre-drag snapshot is pushed onto `undo_stack`, and `sidecar_dirty` is set
    /// without blocking the UI thread on disk `fsync`.
    pub fn notify_grading_edited(&mut self, pre_edit: DarkroomGradingState, pointer_down: bool) {
        if self.record_grading_edit_without_preview(pre_edit, pointer_down) {
            self.needs_preview_update = true;
        }
    }

    /// Notifies the session that overlay-only geometry parameters (such as the interactive crop box)
    /// were edited, coalescing Undo snapshots and marking sidecars dirty without forcing a full
    /// preview texture recomputation on every drag frame.
    pub fn notify_grading_edited_deferred_preview(
        &mut self,
        pre_edit: DarkroomGradingState,
        pointer_down: bool,
    ) {
        let _ = self.record_grading_edit_without_preview(pre_edit, pointer_down);
    }

    fn record_grading_edit_without_preview(
        &mut self,
        pre_edit: DarkroomGradingState,
        pointer_down: bool,
    ) -> bool {
        if pre_edit == self.grading {
            if !pointer_down {
                self.is_continuous_drag_active = false;
            }
            return false;
        }

        if pointer_down {
            if !self.is_continuous_drag_active {
                self.push_pre_edit_snapshot(pre_edit);
                self.is_continuous_drag_active = true;
            }
        } else {
            self.is_continuous_drag_active = false;
            self.push_pre_edit_snapshot(pre_edit);
        }

        self.sidecar_dirty = true;
        true
    }

    /// Returns true if at least one Undo snapshot is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Returns true if at least one Redo snapshot is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Returns the number of available Undo snapshots.
    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Returns the number of available Redo snapshots.
    #[must_use]
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Restores the most recent Undo snapshot, moving the current state to the Redo stack.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop_back() else {
            return false;
        };
        let current = Arc::new(std::mem::replace(
            &mut self.grading,
            Arc::unwrap_or_clone(prev),
        ));
        self.redo_stack.push(current);
        self.current_preset = self.grading.preset;
        self.needs_preview_update = true;
        self.sidecar_dirty = true;
        self.is_continuous_drag_active = false;
        true
    }

    /// Re-applies the most recent Redo snapshot, pushing the prior state back onto the Undo stack.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        if self.undo_stack.len() >= Self::MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        let current = Arc::new(std::mem::replace(
            &mut self.grading,
            Arc::unwrap_or_clone(next),
        ));
        self.undo_stack.push_back(current);
        self.current_preset = self.grading.preset;
        self.needs_preview_update = true;
        self.sidecar_dirty = true;
        self.is_continuous_drag_active = false;
        true
    }

    /// Clears all Undo/Redo history and resets continuous drag and dirty sidecar flags (called on photo switch).
    pub fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.is_continuous_drag_active = false;
        self.sidecar_dirty = false;
        self.snapshots.clear();
        self.virtual_copies.clear();
        self.active_virtual_copy = None;
        self.master_recipe = None;
    }

    /// Resets the active grading parameters to the untouched raw sensor reference state, recording an Undo snapshot.
    pub fn reset_to_untouched(&mut self) {
        self.record_undo_snapshot();
        self.grading = DarkroomGradingState::untouched_raw();
        self.current_preset = GradingPreset::AsShot;
        self.sidecar_dirty = true;
        self.mark_dirty();
    }

    /// Creates a named persistent snapshot of the current grading state, capped at `MAX_SNAPSHOTS`.
    pub fn create_snapshot(
        &mut self,
        name: impl Into<String>,
        rating: u8,
    ) -> Result<(), &'static str> {
        if self.snapshots.len() >= Self::MAX_SNAPSHOTS {
            return Err("Snapshot limit reached (10)");
        }
        let snap = GradingSnapshot {
            name: name.into(),
            created_at_epoch_secs: current_epoch_secs(),
            recipe: Box::new(SidecarRecipe::from_state(&self.grading, rating)),
        };
        self.snapshots.push(snap);
        self.sidecar_dirty = true;
        Ok(())
    }

    /// Restores a persistent snapshot onto the active grading state, recording an Undo entry first.
    pub fn restore_snapshot(&mut self, index: usize) -> bool {
        let Some(snap) = self.snapshots.get(index).cloned() else {
            return false;
        };
        self.record_undo_snapshot();
        snap.recipe.apply_to(&mut self.grading);
        self.current_preset = self.grading.preset;
        self.needs_preview_update = true;
        self.sidecar_dirty = true;
        true
    }

    /// Deletes a persistent snapshot by index.
    pub fn delete_snapshot(&mut self, index: usize) -> bool {
        if index >= self.snapshots.len() {
            return false;
        }
        self.snapshots.remove(index);
        self.sidecar_dirty = true;
        true
    }

    /// Creates a new virtual copy initialized from the current grading state, capped at `MAX_VIRTUAL_COPIES`.
    pub fn create_virtual_copy(
        &mut self,
        name: impl Into<String>,
        rating: u8,
    ) -> Result<usize, &'static str> {
        if self.virtual_copies.len() >= Self::MAX_VIRTUAL_COPIES {
            return Err("Virtual copy limit reached (8)");
        }
        let copy = VirtualCopy {
            name: name.into(),
            created_at_epoch_secs: current_epoch_secs(),
            recipe: Box::new(SidecarRecipe::from_state(&self.grading, rating)),
        };
        let idx = self.virtual_copies.len();
        self.virtual_copies.push(copy);
        self.sidecar_dirty = true;
        Ok(idx)
    }

    /// Switches between the Master copy (`None`) and a Virtual Copy (`Some(index)`), persisting the outgoing state.
    pub fn switch_virtual_copy(&mut self, target: Option<usize>, rating: u8) -> bool {
        if target == self.active_virtual_copy {
            return false;
        }
        if let Some(i) = target {
            if i >= self.virtual_copies.len() {
                return false;
            }
        }

        if let Some(cur) = self.active_virtual_copy {
            if let Some(slot) = self.virtual_copies.get_mut(cur) {
                *slot.recipe = SidecarRecipe::from_state(&self.grading, rating);
            }
        } else {
            self.master_recipe = Some(Box::new(SidecarRecipe::from_state(&self.grading, rating)));
        }

        match target {
            Some(i) => {
                if let Some(slot) = self.virtual_copies.get(i) {
                    slot.recipe.apply_to(&mut self.grading);
                }
            }
            None => {
                if let Some(master) = self.master_recipe.as_deref() {
                    master.apply_to(&mut self.grading);
                }
            }
        }

        self.active_virtual_copy = target;
        self.current_preset = self.grading.preset;
        self.needs_preview_update = true;
        self.sidecar_dirty = true;
        self.undo_stack.clear();
        self.redo_stack.clear();
        true
    }

    /// Deletes a virtual copy by index, switching back to Master if it was active.
    pub fn delete_virtual_copy(&mut self, index: usize, rating: u8) -> bool {
        if index >= self.virtual_copies.len() {
            return false;
        }
        if self.active_virtual_copy == Some(index) {
            self.switch_virtual_copy(None, rating);
        }
        self.virtual_copies.remove(index);
        if let Some(cur) = self.active_virtual_copy {
            if cur > index {
                self.active_virtual_copy = Some(cur - 1);
            }
        }
        self.sidecar_dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deferred_preview_edit_preserves_undo_without_forcing_preview_rerender() {
        let mut session = PhotoSession {
            needs_preview_update: false,
            ..Default::default()
        };

        let initial = session.grading.clone();
        session.grading.geometry.crop_left = 0.1;
        session.notify_grading_edited_deferred_preview(initial.clone(), true);

        assert!(!session.needs_preview_update);
        assert!(session.sidecar_dirty);
        assert_eq!(session.undo_len(), 1);

        // Second continuous drag frame coalesces into the same Undo snapshot and still skips preview rerender
        let mid_drag = session.grading.clone();
        session.grading.geometry.crop_left = 0.25;
        session.notify_grading_edited_deferred_preview(mid_drag, true);

        assert!(!session.needs_preview_update);
        assert_eq!(session.undo_len(), 1);

        // Undo restores the initial pre-drag crop rectangle
        assert!(session.undo());
        assert_eq!(session.grading, initial);
    }

    #[test]
    fn test_arc_cow_undo_redo_dedup_and_bounded() {
        let mut s = PhotoSession::default();
        let initial = s.grading.clone();

        // 1. Dedup: recording the same state twice yields one entry
        s.record_undo_snapshot();
        s.record_undo_snapshot();
        assert_eq!(s.undo_len(), 1);

        // 2. Undo/Redo preserve exact values
        let mut modified = initial.clone();
        modified.tone.exposure_ev = 1.25;
        s.grading = modified.clone();
        assert!(s.undo());
        assert_eq!(s.grading, initial);
        assert!(s.redo());
        assert_eq!(s.grading, modified);

        // 3. MAX_UNDO_HISTORY bound
        for i in 0..(PhotoSession::MAX_UNDO_HISTORY + 10) {
            s.grading.tone.exposure_ev = (i as f32) * 0.1;
            s.record_undo_snapshot();
        }
        assert_eq!(s.undo_len(), PhotoSession::MAX_UNDO_HISTORY);
    }

    #[test]
    fn test_snapshot_lifecycle_and_cap() {
        let mut session = PhotoSession::new();
        assert_eq!(PhotoSession::MAX_SNAPSHOTS, 10);

        for i in 0..PhotoSession::MAX_SNAPSHOTS {
            session.grading.tone.exposure_ev = i as f32 * 0.1;
            assert!(session.create_snapshot(format!("Snap {i}"), 3).is_ok());
        }
        assert!(session.create_snapshot("Snap overflow", 3).is_err());

        session.grading.tone.exposure_ev = 2.5;
        assert!(session.restore_snapshot(0));
        assert!((session.grading.tone.exposure_ev - 0.0).abs() < 1e-6);
        assert!(!session.undo_stack.is_empty());

        assert!(session.undo());
        assert!((session.grading.tone.exposure_ev - 2.5).abs() < 1e-6);

        assert!(session.delete_snapshot(0));
        assert!(session.create_snapshot("New Snap", 3).is_ok());
    }

    #[test]
    fn test_virtual_copy_lifecycle_and_master_isolation() {
        let mut session = PhotoSession::new();
        assert_eq!(PhotoSession::MAX_VIRTUAL_COPIES, 8);
        session.grading.tone.exposure_ev = 0.25;

        for i in 0..PhotoSession::MAX_VIRTUAL_COPIES {
            assert!(session.create_virtual_copy(format!("VC {i}"), 3).is_ok());
        }
        assert!(session.create_virtual_copy("VC overflow", 3).is_err());

        assert!(session.switch_virtual_copy(Some(0), 3));
        assert_eq!(session.active_virtual_copy, Some(0));
        session.grading.tone.exposure_ev = 1.75;

        assert!(session.switch_virtual_copy(None, 3));
        assert_eq!(session.active_virtual_copy, None);
        assert!((session.grading.tone.exposure_ev - 0.25).abs() < 1e-6);

        assert!(session.switch_virtual_copy(Some(0), 3));
        assert!((session.grading.tone.exposure_ev - 1.75).abs() < 1e-6);
        assert!(session.delete_virtual_copy(0, 3));
        assert_eq!(session.active_virtual_copy, None);
    }

    #[test]
    fn test_undo_history_does_not_evict_snapshots_or_virtual_copies() {
        let mut session = PhotoSession::new();
        for i in 0..PhotoSession::MAX_SNAPSHOTS {
            assert!(session.create_snapshot(format!("Snap {i}"), 3).is_ok());
        }
        for i in 0..PhotoSession::MAX_VIRTUAL_COPIES {
            assert!(session.create_virtual_copy(format!("VC {i}"), 3).is_ok());
        }

        for i in 0..(PhotoSession::MAX_UNDO_HISTORY + 10) {
            session.grading.tone.exposure_ev = (i as f32) * 0.05;
            session.record_undo_snapshot();
        }

        assert_eq!(session.snapshots.len(), PhotoSession::MAX_SNAPSHOTS);
        assert_eq!(
            session.virtual_copies.len(),
            PhotoSession::MAX_VIRTUAL_COPIES
        );
    }
}
