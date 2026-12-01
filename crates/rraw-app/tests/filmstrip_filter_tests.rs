#![forbid(unsafe_code)]

use rraw_app::app::RrawApp;
use rraw_app::state::{AppLayoutConfig, RatingFilter};
use std::path::{Path, PathBuf};

#[test]
fn test_matches_active_filter_raw_and_raster() {
    let mut app = RrawApp::new_headless();

    // With raw_only_filter = true, only genuine RAW formats match
    app.library.filters.raw_only_filter = true;
    assert!(app.matches_active_filter(Path::new("photo.DNG")));
    assert!(app.matches_active_filter(Path::new("photo.dng")));
    assert!(app.matches_active_filter(Path::new("photo.arw")));
    assert!(app.matches_active_filter(Path::new("photo.nef")));
    assert!(app.matches_active_filter(Path::new("photo.cr3")));

    // Raster files must not match
    assert!(!app.matches_active_filter(Path::new("screenshot.png")));
    assert!(!app.matches_active_filter(Path::new("Capture d'écran.png")));
    assert!(!app.matches_active_filter(Path::new("export.jpg")));
    assert!(!app.matches_active_filter(Path::new("image.jpeg")));
    assert!(!app.matches_active_filter(Path::new("rendered.tiff")));

    // When raw_only_filter = false, both match
    app.library.filters.raw_only_filter = false;
    assert!(app.matches_active_filter(Path::new("photo.DNG")));
    assert!(app.matches_active_filter(Path::new("screenshot.png")));
    assert!(app.matches_active_filter(Path::new("export.jpg")));
}

#[test]
fn test_first_filtered_entry_skips_non_raw() {
    let mut app = RrawApp::new_headless();

    app.library.directory_entries = vec![
        PathBuf::from("Capture d'écran 21.11.2026.png"),
        PathBuf::from("IMGP3879_export.jpg"),
        PathBuf::from("IMGP3879.DNG"),
        PathBuf::from("IMGP3898.DNG"),
    ];

    // Under raw_only_filter, the first entry should be the first RAW (skipping PNG and JPG)
    app.library.filters.raw_only_filter = true;
    let first = app.first_filtered_entry();
    assert_eq!(first.as_deref(), Some(Path::new("IMGP3879.DNG")));

    // Without raw_only_filter, the first entry should be the first alphabetical file
    app.library.filters.raw_only_filter = false;
    let first_all = app.first_filtered_entry();
    assert_eq!(
        first_all.as_deref(),
        Some(Path::new("Capture d'écran 21.11.2026.png"))
    );
}

#[test]
fn test_matches_active_filter_with_rating() {
    let mut app = RrawApp::new_headless();

    let dng_path = PathBuf::from("IMGP3879.DNG");
    let png_path = PathBuf::from("screenshot.png");

    app.library.photo_ratings.insert(dng_path.clone(), 3);
    app.library.photo_ratings.insert(png_path.clone(), 4);

    // Rating filter MinStars(3)
    app.library.filters.rating_filter = RatingFilter::MinStars(3);
    app.library.filters.raw_only_filter = true;

    // DNG has 3 stars and is RAW -> matches
    assert!(app.matches_active_filter(&dng_path));
    // PNG has 4 stars (>= 3) but is NOT RAW -> does NOT match under raw_only_filter
    assert!(!app.matches_active_filter(&png_path));

    // When raw_only_filter is disabled, PNG matches
    app.library.filters.raw_only_filter = false;
    assert!(app.matches_active_filter(&png_path));

    // When rating filter is MinStars(5), neither matches
    app.library.filters.rating_filter = RatingFilter::MinStars(5);
    assert!(!app.matches_active_filter(&dng_path));
    assert!(!app.matches_active_filter(&png_path));
}

#[test]
fn test_filter_switch_fallback_when_no_raw_match() {
    let mut app = RrawApp::new_headless();

    app.library.directory_entries = vec![
        PathBuf::from("screenshot1.png"),
        PathBuf::from("screenshot2.png"),
        PathBuf::from("photo.jpg"),
    ];

    app.library.filters.raw_only_filter = true;
    assert_eq!(app.first_filtered_entry(), None);
}

#[test]
fn test_layout_config_raw_only_filter_serialization() -> Result<(), Box<dyn std::error::Error>> {
    let mut config = AppLayoutConfig::default();
    assert_eq!(config.filters.raw_only_filter, None);

    config.filters.raw_only_filter = Some(false);
    let json = serde_json::to_string(&config)?;
    assert!(json.contains("\"raw_only_filter\":false"));

    let loaded: AppLayoutConfig = serde_json::from_str(&json)?;
    assert_eq!(loaded.filters.raw_only_filter, Some(false));

    config.filters.raw_only_filter = Some(true);
    let json = serde_json::to_string(&config)?;
    let loaded: AppLayoutConfig = serde_json::from_str(&json)?;
    assert_eq!(loaded.filters.raw_only_filter, Some(true));

    // Key omitted from previous layout.json versions deserializes to None
    let mut val: serde_json::Value = serde_json::to_value(&config)?;
    val.as_object_mut()
        .and_then(|obj| obj.remove("raw_only_filter"));
    let loaded_omitted: AppLayoutConfig = serde_json::from_value(val)?;
    assert_eq!(loaded_omitted.filters.raw_only_filter, None);
    Ok(())
}

#[test]
fn test_directory_open_respects_persisted_raw_only_filter() -> Result<(), Box<dyn std::error::Error>>
{
    let temp_dir = std::env::temp_dir().join("rraw_test_raw_filter_persisted");
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir)?;
    std::fs::write(temp_dir.join("photo.DNG"), b"dummy dng")?;
    std::fs::write(temp_dir.join("image.jpg"), b"dummy jpg")?;

    let mut app = RrawApp::new_headless();

    // 1. With raw_only_filter = None, opening a folder with RAW files defaults to true
    app.layout_config.filters.raw_only_filter = None;
    app.open_directory(&temp_dir);
    assert!(app.library.filters.raw_only_filter);

    // 2. With raw_only_filter = Some(false), opening a folder with RAW files respects user preference (false)
    app.layout_config.filters.raw_only_filter = Some(false);
    app.open_directory(&temp_dir);
    assert!(!app.library.filters.raw_only_filter);

    // 3. With raw_only_filter = Some(true), opening respects user preference (true)
    app.layout_config.filters.raw_only_filter = Some(true);
    app.open_directory(&temp_dir);
    assert!(app.library.filters.raw_only_filter);

    let _ = std::fs::remove_dir_all(&temp_dir);
    Ok(())
}

/// Test that pruning selection to the active filter clears the loaded photo when no entry matches.
#[test]
fn test_prune_selection_to_active_filter_clears_loaded_photo_when_no_match() {
    let mut app = RrawApp::new_headless();
    let a = PathBuf::from("photo_a.DNG");
    let b = PathBuf::from("photo_b.DNG");
    app.library.directory_entries = vec![a.clone(), b.clone()];
    app.library.selection.selected_photos.insert(a.clone());
    app.session.loaded_photo = Some(rraw_app::preview::LoadedPhotoView {
        path: a.clone(),
        camera_make: String::new(),
        camera_model: String::new(),
        lens_model: String::new(),
        dimensions: (100, 100),
        iso: 100,
        shutter_str: String::new(),
        aperture_str: String::new(),
        focal_length_str: String::new(),
        date_time: String::new(),
        exposure_bias: String::new(),
        rating: 0,
        exif_tags: Vec::new(),
    });
    app.session.needs_preview_update = true;
    app.library.filters.rating_filter = RatingFilter::MinStars(5);
    app.prune_selection_to_active_filter();
    assert!(app.session.loaded_photo.is_none());
    assert!(!app.session.needs_preview_update);
    assert!(app.library.selection.selected_photos.is_empty());
}

/// Test that opening the first filtered entry clears the loaded photo when the filter matches none.
#[test]
fn test_open_first_filtered_or_clear_clears_when_filter_matches_none() {
    let mut app = RrawApp::new_headless();
    let a = PathBuf::from("photo_a.DNG");
    app.library.directory_entries = vec![a.clone()];
    app.session.loaded_photo = Some(rraw_app::preview::LoadedPhotoView {
        path: a,
        camera_make: String::new(),
        camera_model: String::new(),
        lens_model: String::new(),
        dimensions: (100, 100),
        iso: 100,
        shutter_str: String::new(),
        aperture_str: String::new(),
        focal_length_str: String::new(),
        date_time: String::new(),
        exposure_bias: String::new(),
        rating: 0,
        exif_tags: Vec::new(),
    });
    app.library.filters.rating_filter = RatingFilter::MinStars(5);
    app.open_first_filtered_or_clear();
    assert!(app.session.loaded_photo.is_none());
}

#[test]
fn test_prune_selection_advances_to_next_filtered_entry_when_current_filtered_out() {
    let mut app = RrawApp::new_headless();
    let a = PathBuf::from("photo_a.DNG");
    let b = PathBuf::from("photo_b.DNG");
    let c = PathBuf::from("photo_c.DNG");
    app.library.directory_entries = vec![a.clone(), b.clone(), c.clone()];
    app.library.photo_ratings.insert(a.clone(), 4);
    app.library.photo_ratings.insert(b.clone(), 4);
    app.library.photo_ratings.insert(c.clone(), 4);
    app.library.filters.rating_filter = RatingFilter::MinStars(3);
    app.session.loaded_photo = Some(rraw_app::preview::LoadedPhotoView {
        path: b.clone(),
        camera_make: String::new(),
        camera_model: String::new(),
        lens_model: String::new(),
        dimensions: (100, 100),
        iso: 100,
        shutter_str: String::new(),
        aperture_str: String::new(),
        focal_length_str: String::new(),
        date_time: String::new(),
        exposure_bias: String::new(),
        rating: 4,
        exif_tags: Vec::new(),
    });
    app.library.photo_ratings.insert(b, 1);
    app.prune_selection_to_active_filter();
    assert!(app
        .layout_config
        .explorer
        .last_open_photo
        .as_ref()
        .is_some_and(|p| p.ends_with("photo_c.DNG")));
}

#[test]
fn test_prune_selection_falls_back_to_previous_filtered_entry_when_last_filtered_out() {
    let mut app = RrawApp::new_headless();
    let a = PathBuf::from("photo_a.DNG");
    let b = PathBuf::from("photo_b.DNG");
    app.library.directory_entries = vec![a.clone(), b.clone()];
    app.library.photo_ratings.insert(a.clone(), 4);
    app.library.photo_ratings.insert(b.clone(), 4);
    app.library.filters.rating_filter = RatingFilter::MinStars(3);
    app.session.loaded_photo = Some(rraw_app::preview::LoadedPhotoView {
        path: b.clone(),
        camera_make: String::new(),
        camera_model: String::new(),
        lens_model: String::new(),
        dimensions: (100, 100),
        iso: 100,
        shutter_str: String::new(),
        aperture_str: String::new(),
        focal_length_str: String::new(),
        date_time: String::new(),
        exposure_bias: String::new(),
        rating: 4,
        exif_tags: Vec::new(),
    });
    app.library.photo_ratings.insert(b, 1);
    app.prune_selection_to_active_filter();
    assert!(app
        .layout_config
        .explorer
        .last_open_photo
        .as_ref()
        .is_some_and(|p| p.ends_with("photo_a.DNG")));
}
