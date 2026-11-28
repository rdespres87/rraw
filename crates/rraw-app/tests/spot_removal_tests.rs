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
