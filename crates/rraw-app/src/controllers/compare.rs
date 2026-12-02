#![forbid(unsafe_code)]

//! Isolated state controller for synchronized 2-Up / 4-Up comparison and culling.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Grid layout for multi-image comparison mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CompareLayoutMode {
    #[default]
    TwoUp,
    FourUp,
}

impl CompareLayoutMode {
    /// Returns the number of visible comparison slots (`2` or `4`).
    #[must_use]
    pub const fn slot_count(self) -> usize {
        match self {
            Self::TwoUp => 2,
            Self::FourUp => 4,
        }
    }
}

/// Isolated viewport state for synchronized 2-Up / 4-Up image comparison.
#[derive(Debug, Clone)]
pub struct CompareViewportState {
    pub layout: CompareLayoutMode,
    pub slots: [Option<PathBuf>; 4],
    pub active_slot: usize,
    pub sync_pan_zoom: bool,
    pub slot_zooms: [f32; 4],
    pub slot_pans: [egui::Vec2; 4],
    pub focus_peaking: bool,
}

impl Default for CompareViewportState {
    fn default() -> Self {
        Self {
            layout: CompareLayoutMode::default(),
            slots: [None, None, None, None],
            active_slot: 0,
            sync_pan_zoom: true,
            slot_zooms: [1.0; 4],
            slot_pans: [egui::Vec2::ZERO; 4],
            focus_peaking: false,
        }
    }
}

impl CompareViewportState {
    /// Returns `(zoom_level, pan_offset)` for `idx` (clamped to `0..4`).
    #[must_use]
    pub fn slot_camera(&self, idx: usize) -> (f32, egui::Vec2) {
        let i = idx.min(3);
        (self.slot_zooms[i], self.slot_pans[i])
    }

    /// Switches between 2-Up and 4-Up layouts, clamping `active_slot`.
    pub fn set_layout(&mut self, layout: CompareLayoutMode) {
        self.layout = layout;
        if self.active_slot >= layout.slot_count() {
            self.active_slot = layout.slot_count().saturating_sub(1);
        }
    }

    /// Selects the active slot index, clamped to the current layout capacity.
    pub fn set_active_slot(&mut self, idx: usize) {
        let count = self.layout.slot_count();
        self.active_slot = idx.min(count.saturating_sub(1));
    }

    /// Returns the file path assigned to the active slot, if any.
    #[must_use]
    pub fn active_slot_path(&self) -> Option<&PathBuf> {
        self.slots.get(self.active_slot).and_then(|s| s.as_ref())
    }

    /// Advances or rewinds the active slot index modulo the layout slot count.
    pub fn cycle_active_slot(&mut self, delta: isize) {
        let count = self.layout.slot_count();
        if count == 0 {
            return;
        }
        let current = self.active_slot as isize;
        self.active_slot = (current + delta).rem_euclid(count as isize) as usize;
    }

    /// Resets zoom and pan back to fit-to-slot defaults (all slots if synced, else active slot).
    pub fn reset_view(&mut self) {
        if self.sync_pan_zoom {
            self.slot_zooms = [1.0; 4];
            self.slot_pans = [egui::Vec2::ZERO; 4];
        } else {
            let i = self.active_slot.min(3);
            self.slot_zooms[i] = 1.0;
            self.slot_pans[i] = egui::Vec2::ZERO;
        }
    }

    /// Copies the active slot's zoom and pan to all comparison slots.
    pub fn align_to_active_slot(&mut self) {
        let i = self.active_slot.min(3);
        let zoom = self.slot_zooms[i];
        let pan = self.slot_pans[i];
        self.slot_zooms = [zoom; 4];
        self.slot_pans = [pan; 4];
    }

    /// Applies a pan delta to `idx` (or all slots when `sync_pan_zoom` is enabled).
    pub fn apply_pan_slot(&mut self, idx: usize, delta: egui::Vec2) {
        if self.sync_pan_zoom {
            for p in &mut self.slot_pans {
                *p += delta;
            }
        } else {
            self.slot_pans[idx.min(3)] += delta;
        }
    }

    /// Applies a pan delta to the active slot (or all slots when synced).
    pub fn apply_pan(&mut self, delta: egui::Vec2) {
        self.apply_pan_slot(self.active_slot, delta);
    }

    /// Applies a multiplicative zoom factor to `idx` (or all slots when synced), clamped to `[0.25, 16.0]`.
    pub fn apply_zoom_slot(&mut self, idx: usize, factor: f32) {
        if self.sync_pan_zoom {
            for z in &mut self.slot_zooms {
                *z = (*z * factor).clamp(0.25, 16.0);
            }
        } else {
            let i = idx.min(3);
            self.slot_zooms[i] = (self.slot_zooms[i] * factor).clamp(0.25, 16.0);
        }
    }

    /// Applies a multiplicative zoom factor to the active slot (or all slots when synced).
    pub fn apply_zoom(&mut self, factor: f32) {
        self.apply_zoom_slot(self.active_slot, factor);
    }

    /// Populates up to 4 unique slots from `selected` (if >= 2) or `active` + `entries`.
    pub fn populate_slots(
        &mut self,
        selected: &[PathBuf],
        entries: &[PathBuf],
        active: Option<&PathBuf>,
    ) {
        let mut filled: Vec<PathBuf> = Vec::with_capacity(4);
        if selected.len() >= 2 {
            for p in selected.iter().take(4) {
                if !filled.contains(p) {
                    filled.push(p.clone());
                }
            }
        } else {
            if let Some(a) = active {
                filled.push(a.clone());
            }
            for p in entries {
                if filled.len() >= 4 {
                    break;
                }
                if !filled.contains(p) {
                    filled.push(p.clone());
                }
            }
        }

        for (i, slot) in self.slots.iter_mut().enumerate() {
            *slot = filled.get(i).cloned();
        }

        if self.active_slot >= self.layout.slot_count() {
            self.active_slot = self.layout.slot_count().saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_set_layout_clamps_active_slot() {
        let mut state = CompareViewportState {
            layout: CompareLayoutMode::FourUp,
            active_slot: 3,
            ..Default::default()
        };
        state.set_layout(CompareLayoutMode::TwoUp);
        assert_eq!(state.active_slot, 1);
    }

    #[test]
    fn test_active_slot_path() {
        let mut state = CompareViewportState::default();
        state.slots[0] = Some(PathBuf::from("a.png"));
        state.slots[1] = Some(PathBuf::from("b.png"));
        state.active_slot = 1;
        assert_eq!(state.active_slot_path(), Some(&PathBuf::from("b.png")));
    }

    #[test]
    fn test_apply_zoom_clamping() {
        let mut state = CompareViewportState::default();
        state.apply_zoom(100.0);
        assert!((state.slot_camera(0).0 - 16.0).abs() < f32::EPSILON);
        state.apply_zoom(0.001);
        assert!((state.slot_camera(0).0 - 0.25).abs() < f32::EPSILON);
    }

    #[test]
    fn test_apply_pan() {
        let mut state = CompareViewportState::default();
        state.apply_pan(egui::Vec2::new(1.0, 2.0));
        assert_eq!(state.slot_camera(0).1, egui::Vec2::new(1.0, 2.0));
        assert_eq!(state.slot_camera(1).1, egui::Vec2::new(1.0, 2.0));
    }

    #[test]
    fn test_unsynced_pan_zoom_only_affects_target_slot() {
        let mut state = CompareViewportState {
            sync_pan_zoom: false,
            ..Default::default()
        };
        state.apply_zoom_slot(1, 2.5);
        state.apply_pan_slot(1, egui::Vec2::new(10.0, -5.0));
        assert!((state.slot_camera(0).0 - 1.0).abs() < f32::EPSILON);
        assert_eq!(state.slot_camera(0).1, egui::Vec2::ZERO);
        assert!((state.slot_camera(1).0 - 2.5).abs() < f32::EPSILON);
        assert_eq!(state.slot_camera(1).1, egui::Vec2::new(10.0, -5.0));

        state.set_active_slot(1);
        state.align_to_active_slot();
        assert!((state.slot_camera(0).0 - 2.5).abs() < f32::EPSILON);
        assert_eq!(state.slot_camera(0).1, egui::Vec2::new(10.0, -5.0));
    }

    #[test]
    fn test_populate_slots_selected() {
        let mut state = CompareViewportState::default();
        let selected = vec![PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")];
        let entries = vec![PathBuf::from("d")];
        state.populate_slots(&selected, &entries, None);
        assert_eq!(state.slots[0], Some(PathBuf::from("a")));
        assert_eq!(state.slots[1], Some(PathBuf::from("b")));
        assert_eq!(state.slots[2], Some(PathBuf::from("c")));
        assert_eq!(state.slots[3], None);
    }

    #[test]
    fn test_populate_slots_active_and_entries() {
        let mut state = CompareViewportState::default();
        let selected = vec![PathBuf::from("a")];
        let entries = vec![PathBuf::from("b"), PathBuf::from("c")];
        let active = Some(PathBuf::from("a"));
        state.populate_slots(&selected, &entries, active.as_ref());
        assert_eq!(state.slots[0], Some(PathBuf::from("a")));
        assert_eq!(state.slots[1], Some(PathBuf::from("b")));
        assert_eq!(state.slots[2], Some(PathBuf::from("c")));
        assert_eq!(state.slots[3], None);
    }

    #[test]
    fn test_cycle_active_slot() {
        let mut state = CompareViewportState {
            layout: CompareLayoutMode::TwoUp,
            active_slot: 0,
            ..Default::default()
        };
        state.cycle_active_slot(1);
        assert_eq!(state.active_slot, 1);
        state.cycle_active_slot(1);
        assert_eq!(state.active_slot, 0);
        state.cycle_active_slot(-1);
        assert_eq!(state.active_slot, 1);
    }
}
