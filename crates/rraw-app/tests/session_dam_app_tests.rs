use rraw_app::RrawApp;
use rraw_core::{ColorLabel, PickStatus};
use rraw_storage::SqliteDamIndex;
use std::fs;
use std::path::PathBuf;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn create_temp_dir(prefix: &str) -> Result<(TempDirGuard, PathBuf), std::io::Error> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let p = std::env::temp_dir().join(format!("rraw_test_app_{prefix}_{now}"));
    fs::create_dir_all(&p)?;
    Ok((TempDirGuard(p.clone()), p))
}

#[test]
fn test_open_directory_does_not_pollute_folder() -> Result<(), Box<dyn std::error::Error>> {
    let (_guard, session_dir) = create_temp_dir("open_no_pollution")?;
    let (_db_guard, db_dir) = create_temp_dir("open_no_pollution_db")?;
    let dummy_photo = session_dir.join("SAMPLE_01.DNG");
    fs::write(&dummy_photo, b"dummy dng content")?;

    let mut app = RrawApp::new_headless();
    app.library.custom_library_db_path = Some(db_dir.join("library.db"));
    app.open_directory(&session_dir);

    // Option A: browsing a folder must NEVER create .rraw/ or cache.db
    let rraw_dir = session_dir.join(".rraw");
    assert!(
        !rraw_dir.exists(),
        ".rraw/ must NOT be created when browsing a directory"
    );
    assert!(
        app.library.session_dam.is_none(),
        "LibraryController.session_dam must remain None under Option A"
    );
    assert!(
        app.library.global_library.is_some(),
        "LibraryController.global_library must be initialized"
    );

    Ok(())
}

#[test]
fn test_open_directory_preloads_ratings_from_sqlite() -> Result<(), Box<dyn std::error::Error>> {
    let (_guard, session_dir) = create_temp_dir("preload_sqlite")?;
    let photo_path = session_dir.join("PHOTO_01.DNG");
    fs::write(&photo_path, b"dummy dng content")?;

    // Pre-populate legacy .rraw/cache.db with rating 4
    let dam = SqliteDamIndex::open_session_database(&session_dir)?;
    dam.update_ratings(&photo_path, 4, ColorLabel::Green, PickStatus::Pick)?;
    drop(dam);

    let mut app = RrawApp::new_headless();
    app.open_directory(&session_dir);

    // Verify rating was imported read-only from legacy cache.db into global library & photo_ratings
    assert_eq!(
        app.library.photo_ratings.get(&photo_path),
        Some(&4),
        "Rating must be preloaded from legacy SQLite cache into global library"
    );

    Ok(())
}

#[test]
fn test_set_rating_bidirectional_sync() -> Result<(), Box<dyn std::error::Error>> {
    let (_guard, session_dir) = create_temp_dir("bidi_sync")?;
    let photo_path = session_dir.join("PHOTO_BIDI.DNG");
    fs::write(&photo_path, b"dummy dng content")?;

    let mut app = RrawApp::new_headless();
    app.open_directory(&session_dir);

    // Rate photo via app
    app.set_photo_rating_for_path(&photo_path, 5);

    // 1. Verify in-memory rating
    assert_eq!(app.library.photo_ratings.get(&photo_path), Some(&5));

    // 2. Verify lazy .rraw.json sidecar was created with rating 5 in .rraw/
    let sidecars = rraw_storage::SidecarPaths::from_raw_path(&photo_path);
    assert!(
        sidecars.recipe_json.exists(),
        "Sidecar .rraw.json must be written in .rraw/"
    );

    // 3. Verify global library.db was updated
    let global = app
        .library
        .global_library
        .as_ref()
        .ok_or("global_library missing")?;
    let norm = rraw_storage::normalize_path_key(&photo_path);
    let rows = global.query_folder_ratings(&session_dir)?;
    assert_eq!(
        rows.iter().find(|(p, _)| *p == norm).map(|(_, r)| *r),
        Some(5)
    );

    // 4. Rapid burst ratings coalesce deterministically in order
    for r in 1..=4_u8 {
        app.set_photo_rating_for_path(&photo_path, r);
    }
    let global = app
        .library
        .global_library
        .as_ref()
        .ok_or("global_library missing")?;
    let rows = global.query_folder_ratings(&session_dir)?;
    assert_eq!(
        rows.iter().find(|(p, _)| *p == norm).map(|(_, r)| *r),
        Some(4)
    );

    Ok(())
}

#[test]
fn test_directory_indexer_survives_decode_epoch_and_populates_unselected_stars(
) -> Result<(), Box<dyn std::error::Error>> {
    let (_guard, session_dir) = create_temp_dir("unselected_stars")?;
    let photo_a = session_dir.join("A_FIRST.DNG");
    let photo_b = session_dir.join("B_SECOND.DNG");
    fs::write(&photo_a, b"dummy dng a")?;
    fs::write(&photo_b, b"dummy dng b")?;

    // Persist a 5-star sidecar on photo_b only (without pre-populating cache.db)
    let grading = rraw_app::state::DarkroomGradingState::default();
    rraw_app::state::save_photo_sidecars(&photo_b, &grading, 5);

    let mut app = RrawApp::new_headless();
    app.open_directory(&session_dir);

    // Simulate immediate photo decode epoch bump (opening photo_a must NOT cancel directory indexing!)
    let _ = app
        .workers
        .decode_coordinator
        .create_request(photo_a.clone(), false);

    // Drain background indexer events until photo_b's 5-star rating arrives without ever opening photo_b
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app.library.photo_ratings.get(&photo_b).copied() != Some(5)
        && std::time::Instant::now() < deadline
    {
        app.drain_dam_indexing_events(64);
        std::thread::yield_now();
    }

    assert_eq!(
        app.library.photo_ratings.get(&photo_b).copied(),
        Some(5),
        "Unselected photo_b must display its 5-star rating even after decode_coordinator epoch increments"
    );

    Ok(())
}

#[test]
fn test_lazy_sidecar_skips_unmodified_default_grading() -> Result<(), Box<dyn std::error::Error>> {
    let (_guard, session_dir) = create_temp_dir("lazy_unmodified")?;
    let photo = session_dir.join("UNMODIFIED.DNG");
    fs::write(&photo, b"dummy dng")?;

    let default_grading = rraw_app::state::DarkroomGradingState::default();
    rraw_app::state::save_photo_sidecars_lazy(&photo, &default_grading, 0, false);

    assert!(
        !session_dir.join(".rraw").exists(),
        "Opening/closing an unmodified photo must NOT create .rraw/ or .rraw.json"
    );
    Ok(())
}

#[test]
fn test_switching_unmodified_exif_rated_photo_does_not_create_rraw(
) -> Result<(), Box<dyn std::error::Error>> {
    let (_guard, session_dir) = create_temp_dir("unmodified_exif_rated")?;
    let photo_a = session_dir.join("EXIF_RATED.DNG");
    let photo_b = session_dir.join("SECOND.DNG");
    fs::write(&photo_a, b"dummy dng a")?;
    fs::write(&photo_b, b"dummy dng b")?;

    let mut app = RrawApp::new_headless();
    app.open_directory(&session_dir);
    // Simulate a loaded photo that had an embedded EXIF rating of 4, untouched by user
    app.session.loaded_photo = Some(rraw_app::preview::LoadedPhotoView {
        path: photo_a.clone(),
        camera_make: "Ricoh".to_owned(),
        camera_model: "GR III".to_owned(),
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
    app.session.sidecar_dirty = false;

    // Switching to another photo must NOT write .rraw/ for photo_a since user never edited it
    app.open_raw_file(&photo_b);

    assert!(
        !session_dir.join(".rraw").exists(),
        "Switching away from an untouched EXIF-rated photo must NOT create .rraw/"
    );
    Ok(())
}

#[test]
fn test_w2_decoupled_browse_preserves_loaded_photo() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!("rraw_w2_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir_a = root.join("a");
    let dir_b = root.join("b");
    std::fs::create_dir_all(&dir_a)?;
    std::fs::create_dir_all(&dir_b)?;
    let mut app = RrawApp::new_headless();
    assert!(
        !app.layout_config
            .explorer
            .auto_open_first_photo_on_folder_change
    );
    assert!(!app.layout_config.workspace.left_panel_collapsed);
    app.workers.thumbnail_pending.insert(dir_a.join("p.dng"));
    app.open_directory(&dir_b);
    assert_eq!(app.library.current_directory, Some(dir_b.clone()));
    assert_eq!(
        app.layout_config.explorer.recent_folders.first(),
        Some(&dir_b)
    );
    assert!(!app.workers.thumbnail_pending.contains(&dir_a.join("p.dng")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn test_reset_cleaned_folder_state_clears_ratings_gradings_and_db(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("rraw_test_reset_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let photo = dir.join("photo.dng");
    std::fs::write(&photo, b"")?;
    let mut app = RrawApp::new_headless();
    app.open_directory(&dir);
    app.set_photo_rating_for_path(&photo, 5);
    assert_eq!(app.library.photo_ratings.get(&photo), Some(&5));
    app.library.photo_gradings.insert(
        photo.clone(),
        rraw_app::state::DarkroomGradingState::default(),
    );
    app.reset_cleaned_folder_state(&dir);
    assert!(app.library.photo_ratings.is_empty());
    assert!(app.library.photo_gradings.is_empty());
    assert!(!app.session.sidecar_dirty);
    let ratings = app
        .library
        .global_library
        .as_ref()
        .and_then(|db| db.query_folder_ratings(&dir).ok());
    assert!(ratings.is_none_or(|r| r.is_empty()));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn test_w3_pick_label_persistence_filtering_and_cleanup() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = std::env::temp_dir().join(format!("rraw_test_w3_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let a = dir.join("a.arw");
    let b = dir.join("b.arw");
    std::fs::write(&a, b"")?;
    std::fs::write(&b, b"")?;

    let mut app = RrawApp::new_headless();
    app.library.custom_library_db_path = Some(dir.join("library.db"));
    app.open_directory(&dir);

    app.set_photo_pick_for_path(&a, rraw_core::PickStatus::Pick);
    app.set_photo_label_for_path(&a, rraw_core::ColorLabel::Green);
    app.set_photo_pick_for_path(&b, rraw_core::PickStatus::Reject);
    app.set_photo_label_for_path(&b, rraw_core::ColorLabel::Red);

    let sc = rraw_app::state::load_photo_sidecars_full(&a);
    assert_eq!(sc.pick_status, rraw_core::PickStatus::Pick);
    assert_eq!(sc.color_label, rraw_core::ColorLabel::Green);

    app.library.filters.pick_filter = rraw_app::state::PickFilter::PicksOnly;
    app.library.filters.label_filter = None;
    assert!(app.matches_active_filter(&a));
    assert!(!app.matches_active_filter(&b));

    app.library.filters.pick_filter = rraw_app::state::PickFilter::HideRejected;
    assert!(app.matches_active_filter(&a));
    assert!(!app.matches_active_filter(&b));

    app.library.filters.pick_filter = rraw_app::state::PickFilter::RejectedOnly;
    assert!(!app.matches_active_filter(&a));
    assert!(app.matches_active_filter(&b));

    app.library.filters.pick_filter = rraw_app::state::PickFilter::All;
    app.library.filters.label_filter = Some(rraw_core::ColorLabel::Red);
    assert!(!app.matches_active_filter(&a));
    assert!(app.matches_active_filter(&b));

    app.reset_cleaned_folder_state(&dir);
    assert!(app.library.photo_picks.is_empty());
    assert!(app.library.photo_labels.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
