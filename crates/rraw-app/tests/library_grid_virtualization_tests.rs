#![forbid(unsafe_code)]

use std::path::PathBuf;

use rraw_app::state::{AppLayoutConfig, AppViewMode};
use rraw_app::RrawApp;
use rraw_core::{ColorLabel, PickStatus};
use rraw_storage::LibraryPhotoEntry;

#[test]
fn library_grid_virtualization_50k_entries() {
    let mut app = RrawApp::new_headless();
    app.library.grid.view_mode = AppViewMode::Grid;
    app.library.grid.federated_mode = true;
    app.library.grid.federated_dirty = false;
    app.library.grid.federated_entries = (0..50_000)
        .map(|idx| LibraryPhotoEntry {
            raw_path: format!("/tmp/root/DSC_{idx:05}.ARW"),
            folder_key: "/tmp/root".to_owned(),
            root_key: "/tmp/root".to_owned(),
            camera_make: "Sony".to_owned(),
            camera_model: "ILCE-7M4".to_owned(),
            lens_model: "FE 35mm F1.4 GM".to_owned(),
            date_taken: "2026-06-15".to_owned(),
            rating: (idx % 6) as u8,
            pick_status: PickStatus::Unflagged,
            color_label: ColorLabel::None,
            file_mtime: 1_700_000_000,
            phash: None,
            sharpness: None,
            has_semantic_embedding: false,
            semantic_score: None,
        })
        .collect();
    app.library.grid.federated_facets.total_count = 50_000;

    let ctx = egui::Context::default();
    let raw_input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 800.0),
        )),
        ..Default::default()
    };
    let start = std::time::Instant::now();
    for _ in 0..3 {
        let mut output = ctx.run_ui(raw_input.clone(), |ui| {
            app.render_library_grid(ui);
        });
        output.textures_delta.clear();
    }
    assert!(
        start.elapsed() < std::time::Duration::from_secs(2),
        "50k virtualized grid took too long: {:?}",
        start.elapsed()
    );
}

#[test]
fn layout_config_persists_watched_roots_and_library_grid_mode(
) -> Result<(), Box<dyn std::error::Error>> {
    let mut cfg = AppLayoutConfig::default();
    cfg.workspace.view_mode = AppViewMode::Grid;
    cfg.workspace.library_grid_federated = true;
    cfg.workspace.watched_roots = vec![
        PathBuf::from("/tmp/photos_a"),
        PathBuf::from("/tmp/photos_b"),
    ];
    cfg.workspace.library_filter.year = Some("2026".to_owned());
    cfg.workspace.library_filter.month = Some("06".to_owned());
    cfg.workspace.library_filter.day = Some("15".to_owned());
    cfg.workspace.library_filter.camera_model = Some("Pentax KP".to_owned());
    cfg.workspace.library_filter.raw_only = Some(false);
    let json = serde_json::to_string_pretty(&cfg)?;
    let decoded: AppLayoutConfig = serde_json::from_str(&json)?;
    assert_eq!(decoded.workspace.view_mode, AppViewMode::Grid);
    assert!(decoded.workspace.library_grid_federated);
    assert_eq!(decoded.workspace.watched_roots.len(), 2);
    assert_eq!(
        decoded.workspace.library_filter.year.as_deref(),
        Some("2026")
    );
    assert_eq!(decoded.workspace.library_filter.raw_only, Some(false));
    Ok(())
}
