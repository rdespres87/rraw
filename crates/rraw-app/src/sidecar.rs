#![forbid(unsafe_code)]

//! Non-destructive `<photo>.rraw.json` sidecar serialization and atomic persistence.

use std::path::Path;

use rraw_storage::SidecarPaths;
use serde::{Deserialize, Serialize};

use crate::grading::*;
use crate::mask_layers::{LassoMaskLayer, LocalMaskLayer, PersonMaskLayer, SemanticMaskLayer};
use crate::presets::GradingPreset;
use crate::state::{CustomClutState, DarkroomGradingState, SectionToggles};

/// Maximum number of persistent snapshots retained per photograph sidecar.
pub const MAX_SNAPSHOTS: usize = 10;

/// Maximum number of virtual copies retained per photograph sidecar.
pub const MAX_VIRTUAL_COPIES: usize = 8;

/// Returns the current UNIX timestamp in seconds, saturating to 0 if system clock predates epoch.
#[must_use]
pub fn current_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Persistent named grading snapshot stored in `<photo>.rraw.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradingSnapshot {
    pub name: String,
    #[serde(default)]
    pub created_at_epoch_secs: u64,
    pub recipe: Box<SidecarRecipe>,
}

/// Persistent named virtual copy stored in `<photo>.rraw.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VirtualCopy {
    pub name: String,
    #[serde(default)]
    pub created_at_epoch_secs: u64,
    pub recipe: Box<SidecarRecipe>,
}

/// Serialized recipe saved into adjacent `<photo>.rraw.json` sidecar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SidecarRecipe {
    pub schema_version: u32,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub rating: u8,
    #[serde(default)]
    pub pick_status: rraw_core::PickStatus,
    #[serde(default)]
    pub color_label: rraw_core::ColorLabel,
    #[serde(flatten)]
    pub tone: ToneGradingParams,
    #[serde(flatten)]
    pub color: ColorRecipeParams,
    #[serde(flatten)]
    pub denoise_sharpen: DenoiseSharpenParams,
    #[serde(flatten)]
    pub optics: OpticsGradingParams,
    #[serde(flatten)]
    pub effects: EffectsGradingParams,
    #[serde(flatten)]
    pub geometry: GeometryRecipeParams,
    #[serde(default)]
    pub tone_curves: rraw_core::curves::ToneCurvesRecipe,
    pub custom_lut_path: Option<String>,
    #[serde(default = "default_one_f32")]
    pub custom_lut_strength: f32,
    #[serde(default)]
    pub semantic_masks: Vec<SemanticMaskLayer>,
    #[serde(default)]
    pub person_masks: Vec<PersonMaskLayer>,
    #[serde(default)]
    pub lasso_masks: Vec<LassoMaskLayer>,
    #[serde(default)]
    pub local_masks: Vec<LocalMaskLayer>,
    #[serde(default)]
    pub spots: Vec<rraw_core::SpotPatch>,
    #[serde(default)]
    pub soft_proof: rraw_color::SoftProofConfig,
    #[serde(default)]
    pub smart_lighting: rraw_core::SmartLightingParams,
    #[serde(default)]
    pub section_toggles: SectionToggles,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snapshots: Vec<GradingSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub virtual_copies: Vec<VirtualCopy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_virtual_copy: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
}

impl SidecarRecipe {
    #[must_use]
    pub fn from_state(grading: &DarkroomGradingState, rating: u8) -> Self {
        Self::from_state_with_flags(
            grading,
            rating,
            rraw_core::PickStatus::Unflagged,
            rraw_core::ColorLabel::None,
        )
    }

    #[must_use]
    pub fn from_state_with_flags(
        grading: &DarkroomGradingState,
        rating: u8,
        pick_status: rraw_core::PickStatus,
        color_label: rraw_core::ColorLabel,
    ) -> Self {
        Self {
            schema_version: 1,
            preset: Some(grading.preset.id_str().to_string()),
            rating,
            pick_status,
            color_label,
            tone: grading.tone.clone(),
            color: ColorRecipeParams::from(&grading.color),
            denoise_sharpen: grading.denoise_sharpen.clone(),
            optics: grading.optics.clone(),
            effects: grading.effects.clone(),
            geometry: GeometryRecipeParams::from(&grading.geometry),
            tone_curves: grading.tone_curves.clone(),
            custom_lut_path: grading
                .custom_clut
                .as_ref()
                .and_then(|c| c.path.as_ref().map(|p| p.to_string_lossy().to_string())),
            custom_lut_strength: grading.custom_clut.as_ref().map_or(1.0, |c| c.strength),
            semantic_masks: grading.masks.semantic_masks.clone(),
            person_masks: grading.masks.person_masks.clone(),
            lasso_masks: grading.masks.lasso_masks.clone(),
            local_masks: grading.masks.local_masks.clone(),
            spots: grading.masks.spots.clone(),
            soft_proof: grading.soft_proof,
            smart_lighting: grading.smart_lighting.clone(),
            section_toggles: grading.section_toggles,
            snapshots: Vec::new(),
            virtual_copies: Vec::new(),
            active_virtual_copy: None,
            keywords: Vec::new(),
        }
    }

    pub fn apply_to(&self, grading: &mut DarkroomGradingState) {
        grading.tone = self.tone.clone();
        self.color.apply_to(&mut grading.color);
        grading.denoise_sharpen = self.denoise_sharpen.clone();
        grading.optics = self.optics.clone();
        grading.effects = self.effects.clone();
        self.geometry.apply_to(&mut grading.geometry);
        grading.tone_curves = self.tone_curves.clone();
        if let Some(path_str) = &self.custom_lut_path {
            let path = std::path::PathBuf::from(path_str);
            if path.exists() {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    if let Ok(lut) = rraw_color::ColorLut3d::from_cube_str(&content) {
                        let name = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Custom LUT")
                            .to_string();
                        grading.custom_clut = Some(CustomClutState {
                            name,
                            path: Some(path),
                            lut: std::sync::Arc::new(lut),
                            strength: self.custom_lut_strength.clamp(0.0, 1.0),
                        });
                    }
                }
            }
        } else {
            grading.custom_clut = None;
        }
        grading.masks.semantic_masks = self.semantic_masks.clone();
        grading.masks.person_masks = self.person_masks.clone();
        grading.masks.lasso_masks = self.lasso_masks.clone();
        grading.masks.local_masks = self.local_masks.clone();
        grading.masks.spots = self.spots.clone();
        grading.soft_proof = self.soft_proof;
        grading.smart_lighting = self.smart_lighting.clone();
        grading.section_toggles = self.section_toggles;
        if let Some(ref pid) = self.preset {
            if let Some(preset) = GradingPreset::from_id_str(pid) {
                grading.preset = preset;
            }
        }
    }
}

/// Writes `bytes` to `target` atomically using a temporary adjacent file and POSIX/OS rename.
pub fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("sidecar");
    let tmp_path = target.with_file_name(format!(".{file_name}.tmp.{pid}.{seq}"));

    let mut file = std::fs::File::create(&tmp_path)?;
    if let Err(err) = file
        .write_all(bytes)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all())
    {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    drop(file);

    if let Err(err) = std::fs::rename(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// Writes `content` to `target` atomically using a temporary adjacent file and POSIX/OS rename.
pub fn atomic_write_str(target: &Path, content: &str) -> std::io::Result<()> {
    atomic_write_bytes(target, content.as_bytes())
}

pub fn save_photo_sidecars(photo_path: &Path, grading: &DarkroomGradingState, rating: u8) {
    save_photo_sidecars_with_flags(
        photo_path,
        grading,
        rating,
        rraw_core::PickStatus::Unflagged,
        rraw_core::ColorLabel::None,
    );
}

/// History & virtual copy metadata bundled for atomic sidecar persistence.
#[derive(Debug, Clone, Copy, Default)]
pub struct SidecarHistoryRef<'a> {
    pub snapshots: &'a [GradingSnapshot],
    pub virtual_copies: &'a [VirtualCopy],
    pub active_virtual_copy: Option<usize>,
    pub master_recipe: Option<&'a SidecarRecipe>,
    pub keywords: Option<&'a [String]>,
}

/// Persists `<photo>.rraw.json` including rating, pick status, and color label,
/// preserving any existing snapshots, virtual copies, and keywords already stored on disk.
pub fn save_photo_sidecars_with_flags(
    photo_path: &Path,
    grading: &DarkroomGradingState,
    rating: u8,
    pick_status: rraw_core::PickStatus,
    color_label: rraw_core::ColorLabel,
) {
    let existing = load_photo_sidecars_full(photo_path);
    let history = SidecarHistoryRef {
        snapshots: &existing.snapshots,
        virtual_copies: &existing.virtual_copies,
        active_virtual_copy: existing.active_virtual_copy,
        master_recipe: existing.master_recipe.as_deref(),
        keywords: Some(&existing.keywords),
    };
    save_photo_sidecars_with_history(
        photo_path,
        grading,
        rating,
        pick_status,
        color_label,
        history,
    );
}

/// Persists `<photo>.rraw.json` including rating, pick status, color label, snapshots, and virtual copies.
pub fn save_photo_sidecars_with_history(
    photo_path: &Path,
    grading: &DarkroomGradingState,
    rating: u8,
    pick_status: rraw_core::PickStatus,
    color_label: rraw_core::ColorLabel,
    history: SidecarHistoryRef<'_>,
) {
    if let Some(parent) = photo_path.parent() {
        if rraw_storage::is_path_read_only(parent) {
            return;
        }
    }
    let sidecars = SidecarPaths::from_raw_path(photo_path);

    // 1. Ensure canonical .rraw directory exists
    if let Some(parent) = sidecars.recipe_json.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    // 2. Build canonical recipe; when a virtual copy is active, keep master at top level
    // and store the active grading inside the active virtual copy slot.
    let mut virtual_copies_vec: Vec<VirtualCopy> = history
        .virtual_copies
        .iter()
        .take(MAX_VIRTUAL_COPIES)
        .cloned()
        .collect();
    let mut recipe = match (history.active_virtual_copy, history.master_recipe) {
        (Some(idx), Some(master)) if idx < virtual_copies_vec.len() => {
            let mut base = master.clone();
            base.rating = rating;
            base.pick_status = pick_status;
            base.color_label = color_label;
            *virtual_copies_vec[idx].recipe =
                SidecarRecipe::from_state_with_flags(grading, rating, pick_status, color_label);
            base
        }
        _ => SidecarRecipe::from_state_with_flags(grading, rating, pick_status, color_label),
    };
    recipe.snapshots = history
        .snapshots
        .iter()
        .take(MAX_SNAPSHOTS)
        .cloned()
        .collect();
    recipe.virtual_copies = virtual_copies_vec;
    recipe.active_virtual_copy = history
        .active_virtual_copy
        .filter(|&i| i < recipe.virtual_copies.len());
    if let Some(kws) = history.keywords {
        recipe.keywords = kws.to_vec();
    }

    if let Ok(json_str) = serde_json::to_string_pretty(&recipe) {
        if let Err(err) = atomic_write_str(&sidecars.recipe_json, &json_str) {
            eprintln!(
                "rraw: failed to persist recipe sidecar {}: {err}",
                sidecars.recipe_json.display()
            );
        }
    }
}

/// Persists `.rraw/<photo>.rraw.json` only when `session_read_only` is `false` AND
/// either the photo has edits/rating > 0 or a sidecar already exists on disk.
pub fn save_photo_sidecars_lazy(
    photo_path: &Path,
    grading: &DarkroomGradingState,
    rating: u8,
    session_read_only: bool,
) {
    save_photo_sidecars_lazy_with_flags(
        photo_path,
        grading,
        rating,
        rraw_core::PickStatus::Unflagged,
        rraw_core::ColorLabel::None,
        session_read_only,
    );
}

/// Lazy sidecar persistence respecting pick status and color label alongside rating/grading.
pub fn save_photo_sidecars_lazy_with_flags(
    photo_path: &Path,
    grading: &DarkroomGradingState,
    rating: u8,
    pick_status: rraw_core::PickStatus,
    color_label: rraw_core::ColorLabel,
    session_read_only: bool,
) {
    if session_read_only {
        return;
    }
    let sidecars = SidecarPaths::from_raw_path(photo_path);
    if !sidecars.recipe_json.exists()
        && rating == 0
        && pick_status == rraw_core::PickStatus::Unflagged
        && color_label == rraw_core::ColorLabel::None
        && (*grading == DarkroomGradingState::default()
            || *grading == DarkroomGradingState::untouched_raw())
    {
        return;
    }
    save_photo_sidecars_with_flags(photo_path, grading, rating, pick_status, color_label);
}

/// Complete non-destructive metadata loaded from `.rraw/<photo>.rraw.json`.
#[derive(Debug, Clone, Default)]
pub struct LoadedSidecar {
    pub grading: Option<DarkroomGradingState>,
    pub rating: Option<u8>,
    pub pick_status: rraw_core::PickStatus,
    pub color_label: rraw_core::ColorLabel,
    pub snapshots: Vec<GradingSnapshot>,
    pub virtual_copies: Vec<VirtualCopy>,
    pub active_virtual_copy: Option<usize>,
    pub master_recipe: Option<Box<SidecarRecipe>>,
    pub keywords: Vec<String>,
}

/// Attempts to load non-destructive settings from canonical `.rraw/<photo>.rraw.json`.
#[must_use]
pub fn load_photo_sidecars(photo_path: &Path) -> (Option<DarkroomGradingState>, Option<u8>) {
    let full = load_photo_sidecars_full(photo_path);
    (full.grading, full.rating)
}

/// Loads grading, rating, pick status, color label, snapshots, and virtual copies from `.rraw/<photo>.rraw.json`.
#[must_use]
pub fn load_photo_sidecars_full(photo_path: &Path) -> LoadedSidecar {
    let sidecars = SidecarPaths::from_raw_path(photo_path);
    let mut out = LoadedSidecar::default();

    // Primary source of truth: canonical .rraw/<photo>.rraw.json
    if sidecars.recipe_json.exists() {
        if let Ok(content) = std::fs::read_to_string(&sidecars.recipe_json) {
            if let Ok(mut recipe) = serde_json::from_str::<SidecarRecipe>(&content) {
                let snapshots = std::mem::take(&mut recipe.snapshots);
                let mut snapshots = snapshots;
                snapshots.truncate(MAX_SNAPSHOTS);
                let mut virtual_copies = std::mem::take(&mut recipe.virtual_copies);
                virtual_copies.truncate(MAX_VIRTUAL_COPIES);
                let keywords = std::mem::take(&mut recipe.keywords);
                let active_virtual_copy = recipe
                    .active_virtual_copy
                    .filter(|&idx| idx < virtual_copies.len());

                let mut state = DarkroomGradingState::default();
                if let Some(idx) = active_virtual_copy {
                    virtual_copies[idx].recipe.apply_to(&mut state);
                } else {
                    recipe.apply_to(&mut state);
                }
                recipe.active_virtual_copy = None;
                out.rating = Some(recipe.rating);
                out.pick_status = recipe.pick_status;
                out.color_label = recipe.color_label;
                out.snapshots = snapshots;
                out.virtual_copies = virtual_copies;
                out.active_virtual_copy = active_virtual_copy;
                out.keywords = keywords;
                out.master_recipe = Some(Box::new(recipe));
                out.grading = Some(state);
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_recipe_deserializes_legacy_json_without_history_fields(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let base = SidecarRecipe::from_state(&DarkroomGradingState::default(), 4);
        let mut value = serde_json::to_value(&base)?;
        if let Some(obj) = value.as_object_mut() {
            obj.remove("snapshots");
            obj.remove("virtual_copies");
            obj.remove("active_virtual_copy");
        }
        let legacy_json = serde_json::to_string(&value)?;
        let parsed: SidecarRecipe = serde_json::from_str(&legacy_json)?;
        assert!(parsed.snapshots.is_empty());
        assert!(parsed.virtual_copies.is_empty());
        assert_eq!(parsed.active_virtual_copy, None);
        assert_eq!(parsed.rating, 4);
        assert!(parsed.keywords.is_empty());
        Ok(())
    }

    #[test]
    fn sidecar_recipe_roundtrips_keywords() -> Result<(), Box<dyn std::error::Error>> {
        let mut recipe = SidecarRecipe::from_state(&DarkroomGradingState::default(), 5);
        recipe.keywords = vec!["Alps".to_owned(), "Nature|Mountain".to_owned()];
        let json = serde_json::to_string(&recipe)?;
        let parsed: SidecarRecipe = serde_json::from_str(&json)?;
        assert_eq!(parsed.keywords, recipe.keywords);
        Ok(())
    }
}
