#![forbid(unsafe_code)]

use rraw_app::controllers::viewport::ActiveCanvasTool;
use rraw_app::i18n::{Key, Language};
use rraw_app::sidecar::SidecarRecipe;
use rraw_app::state::{DarkroomGradingState, DarkroomSection, ToolFamily};
use rraw_core::{SpotMode, SpotPatch};

#[test]
fn sidecar_spots_serde_roundtrip_and_legacy_default() -> Result<(), Box<dyn std::error::Error>> {
    let mut grading = DarkroomGradingState::default();
    grading
        .masks
        .spots
        .push(SpotPatch::new("s1", [0.3, 0.4], [0.5, 0.4], 0.03));
    let mut clone = SpotPatch::new("s2", [0.7, 0.6], [0.2, 0.2], 0.02);
    clone.mode = SpotMode::Clone;
    clone.enabled = false;
    grading.masks.spots.push(clone);

    let sidecar = SidecarRecipe::from_state(&grading, 3);
    let json = serde_json::to_string(&sidecar)?;
    let roundtrip: SidecarRecipe = serde_json::from_str(&json)?;

    let mut restored = DarkroomGradingState::default();
    roundtrip.apply_to(&mut restored);
    assert_eq!(restored.masks.spots, grading.masks.spots);

    let mut value: serde_json::Value = serde_json::from_str(&json)?;
    if let Some(obj) = value.as_object_mut() {
        obj.remove("spots");
    }
    let legacy: SidecarRecipe = serde_json::from_value(value)?;
    assert!(legacy.spots.is_empty());
    Ok(())
}

#[test]
fn darkroom_section_spots_registered_and_localized() {
    assert!(DarkroomSection::ALL.contains(&DarkroomSection::Spots));
    assert_eq!(DarkroomSection::Spots.family(), ToolFamily::LocalMasks);
    assert_eq!(Key::SectionSpots.translate(Language::En), "Spot Removal");
    assert_eq!(
        Key::SectionSpots.translate(Language::Fr),
        "Correcteur de taches"
    );
}

#[test]
fn canvas_tool_spot_mutual_exclusion() {
    assert_ne!(ActiveCanvasTool::SpotTool, ActiveCanvasTool::None);
    assert_ne!(ActiveCanvasTool::Crop, ActiveCanvasTool::SpotTool);
    assert_ne!(
        ActiveCanvasTool::FreehandBrush(0),
        ActiveCanvasTool::SpotTool
    );
}

#[test]
fn ai_inpaint_mode_and_batch_dust_propagation() -> Result<(), Box<dyn std::error::Error>> {
    use rraw_ai::DetectedDustSpot;
    use rraw_app::dust_sync::cache_and_propagate_dust_spots;
    use rraw_app::sidecar::{load_photo_sidecars, save_photo_sidecars};
    use rraw_storage::{format_dust_series_key, SqliteDamIndex};
    use std::path::PathBuf;

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let root = std::env::temp_dir().join(format!("rraw_spot_sync_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root)?;
    let dir = TempDir(root);
    let p1 = dir.0.join("IMG_001.DNG");
    let p2 = dir.0.join("IMG_002.DNG");
    std::fs::write(&p1, b"stub1")?;
    std::fs::write(&p2, b"stub2")?;

    let mut manual_state = DarkroomGradingState::default();
    let mut manual = SpotPatch::new("manual_1", [0.15, 0.25], [0.20, 0.25], 0.02);
    manual.mode = SpotMode::AiInpaint;
    manual_state.masks.spots.push(manual);
    save_photo_sidecars(&p1, &manual_state, 4);

    let dam = SqliteDamIndex::open_session_database(&dir.0)?;
    let series_key = format_dust_series_key("SN-42", 11.0);
    let detected = vec![DetectedDustSpot {
        x: 0.45,
        y: 0.55,
        radius: 0.03,
        confidence: 0.92,
    }];
    let updated =
        cache_and_propagate_dust_spots(&dam, &series_key, &[p1.clone(), p2.clone()], &detected)?;
    assert_eq!(updated, 2);

    let (g1, r1) = load_photo_sidecars(&p1);
    let g1 = g1.ok_or("missing g1")?;
    assert_eq!(r1, Some(4));
    assert_eq!(g1.masks.spots.len(), 2);
    assert_eq!(g1.masks.spots[0].id, "manual_1");
    assert_eq!(g1.masks.spots[0].mode, SpotMode::AiInpaint);
    assert_eq!(g1.masks.spots[1].id, "dust_1");
    assert_eq!(g1.masks.spots[1].mode, SpotMode::AiInpaint);

    let (g2, _) = load_photo_sidecars(&p2);
    let g2 = g2.ok_or("missing g2")?;
    assert_eq!(g2.masks.spots.len(), 1);
    assert_eq!(g2.masks.spots[0].id, "dust_1");
    Ok(())
}
