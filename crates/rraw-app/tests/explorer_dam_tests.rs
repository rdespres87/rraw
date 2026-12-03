use rraw_app::i18n::Language;
use rraw_app::RrawApp;
use rraw_core::{
    BayerOrigin, CfaPattern, ColorLabel, NoiseProfile, NoiseProfileSource, PhotoMetadata,
    PickStatus,
};
use rraw_storage::{DamFilter, SmartCollection, SqliteDamIndex};
use std::path::{Path, PathBuf};

fn make_meta(camera: &str, lens: &str) -> Result<PhotoMetadata, Box<dyn std::error::Error>> {
    let noise_profile =
        NoiseProfile::new([0.0001; 3], [0.0001; 3], NoiseProfileSource::CameraTable)?;
    Ok(PhotoMetadata {
        camera_make: "TestMake".to_owned(),
        camera_model: camera.to_owned(),
        lens_model: Some(lens.to_owned()),
        focal_length_mm: Some(35.0),
        aperture_f_number: Some(2.0),
        iso: Some(400),
        width: 6000,
        height: 4000,
        black_levels: [512.0; 4],
        white_levels: [16383.0; 4],
        cfa_pattern: CfaPattern::Bayer(BayerOrigin::Rggb),
        noise_profile,
        vignette_handled_by_gainmap: false,
        dng_warp_rectilinear: None,
        rating: 4,
        pick: PickStatus::Pick,
        label: ColorLabel::None,
        keywords: vec!["street".to_owned()],
    })
}

#[test]
fn test_explorer_dam_panel_width_320_all_languages() -> Result<(), Box<dyn std::error::Error>> {
    for lang in [
        Language::En,
        Language::Fr,
        Language::custom("es", "Español"),
    ] {
        let mut app = RrawApp::new_headless();
        app.layout_config.workspace.language = lang;
        app.library.filters.dam_available_cameras = vec!["Sony A7RV".to_owned()];
        app.library.filters.dam_available_lenses = vec!["FE 35mm F1.4 GM".to_owned()];
        app.library.filters.smart_collections.push(SmartCollection {
            id: "sc-favs".to_owned(),
            name: "Favorites 4+".to_owned(),
            filter: DamFilter {
                min_rating: Some(4),
                ..DamFilter::default()
            },
        });

        let ctx = egui::Context::default();
        let mut full_output = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::Panel::left("explorer")
                .exact_size(320.0)
                .show(ui, |ui| {
                    app.render_dam_filters_and_collections(ui);
                    assert!(ui.min_rect().width() <= 320.0 + 1.0);
                });
        });
        full_output.textures_delta.clear();
    }
    Ok(())
}

#[test]
fn test_dam_query_mpsc_non_blocking() -> Result<(), Box<dyn std::error::Error>> {
    let dam = SqliteDamIndex::open_in_memory()?;
    dam.index_photo(
        Path::new("/photos/a.raw"),
        &make_meta("Sony A7RV", "FE 35mm F1.4 GM")?,
    )?;
    dam.index_photo(
        Path::new("/photos/b.raw"),
        &make_meta("Canon R5", "RF 50mm F1.2")?,
    )?;

    let mut app = RrawApp::new_headless();
    app.library.filters.rating_filter = rraw_app::state::RatingFilter::All;
    app.library.filters.pick_filter = rraw_app::state::PickFilter::All;
    app.library.filters.label_filter = None;
    app.library.filters.raw_only_filter = false;
    app.library.session_dam = Some(dam);
    app.library.filters.dam_filter.camera_model = Some("Sony A7RV".to_owned());

    app.dispatch_dam_query(None);

    let mut settled = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        app.drain_dam_query_results();
        if !app.library.filters.dam_query_busy {
            settled = true;
            break;
        }
        std::thread::yield_now();
    }
    assert!(settled);

    let matched = app
        .library
        .filters
        .dam_matched_paths
        .as_ref()
        .ok_or("expected dam_matched_paths to be populated")?;
    assert!(matched.contains(&PathBuf::from("/photos/a.raw")));
    assert!(!matched.contains(&PathBuf::from("/photos/b.raw")));
    assert_eq!(matched.len(), 1);
    assert!(app.matches_active_filter(Path::new("/photos/a.raw")));
    assert!(!app.matches_active_filter(Path::new("/photos/b.raw")));

    Ok(())
}

#[test]
fn test_explorer_collapsing_header_stays_open_across_language_switch(
) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = RrawApp::new_headless();
    app.layout_config.explorer.explorer_photo_filters_open = true;

    for lang in [
        Language::Fr,
        Language::En,
        Language::custom("es", "Español"),
    ] {
        // Fresh egui::Context simulates app relaunch / language switch without egui memory cache.
        let ctx = egui::Context::default();
        app.layout_config.workspace.language = lang;
        let title = rraw_app::i18n::tc(lang, "Explorer.DamFiltersTitle");
        assert!(
            !title.contains("DAM"),
            "Explorer filter title should not expose internal jargon 'DAM': {title}"
        );
        let mut full_output = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::Panel::left("explorer")
                .exact_size(320.0)
                .show(ui, |ui| {
                    let scoped = ui.scope(|ui| {
                        app.render_dam_filters_and_collections(ui);
                    });
                    assert!(scoped.response.rect.width() <= 320.0 + 1.0);
                    assert!(
                        scoped.response.rect.height() < 340.0,
                        "filters section should stay compact without vertical stretching (got {})",
                        scoped.response.rect.height()
                    );
                });
        });
        full_output.textures_delta.clear();
        assert!(
            app.layout_config.explorer.explorer_photo_filters_open,
            "persisted open flag should remain true across relaunches and language switches"
        );
    }
    Ok(())
}

#[test]
fn test_explorer_smart_collection_long_name_width_and_exit(
) -> Result<(), Box<dyn std::error::Error>> {
    let dam = SqliteDamIndex::open_in_memory()?;
    dam.index_photo(
        Path::new("/photos/a.raw"),
        &make_meta("Sony A7RV", "FE 35mm F1.4 GM")?,
    )?;
    dam.index_photo(
        Path::new("/photos/b.raw"),
        &make_meta("Canon R5", "RF 50mm F1.2")?,
    )?;

    let mut app = RrawApp::new_headless();
    app.library.filters.rating_filter = rraw_app::state::RatingFilter::All;
    app.library.filters.pick_filter = rraw_app::state::PickFilter::All;
    app.library.filters.label_filter = None;
    app.library.filters.raw_only_filter = false;
    app.library.session_dam = Some(dam);
    app.library.filters.dam_filter.camera_model = Some("Sony A7RV".to_owned());
    app.save_smart_collection(
        "Collection très longue 2026 pour vérifier la visibilité du bouton x",
        None,
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        app.drain_dam_query_results();
        if !app.library.filters.dam_query_busy {
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(app.library.filters.smart_collections.len(), 1);
    assert!(app.library.filters.active_smart_collection_id.is_some());
    assert!(app.library.filters.dam_matched_paths.is_some());

    // Render open panel with long collection name + delete icon: must stay <= 320.0 px and compact.
    let ctx = egui::Context::default();
    app.layout_config.explorer.explorer_photo_filters_open = true;
    let mut full_output = ctx.run_ui(egui::RawInput::default(), |ui| {
        egui::Panel::left("explorer")
            .exact_size(320.0)
            .show(ui, |ui| {
                let scoped = ui.scope(|ui| {
                    app.render_dam_filters_and_collections(ui);
                });
                assert!(scoped.response.rect.width() <= 320.0 + 1.0);
                assert!(scoped.response.rect.height() < 340.0);
            });
    });
    full_output.textures_delta.clear();

    // Deleting the active collection clears active_smart_collection_id and restores all photos.
    let id = app.library.filters.smart_collections[0].id.clone();
    app.library.filters.dam_filter = DamFilter::default();
    app.delete_smart_collection(&id, None);
    let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline2 {
        app.drain_dam_query_results();
        if !app.library.filters.dam_query_busy {
            break;
        }
        std::thread::yield_now();
    }
    assert!(app.library.filters.smart_collections.is_empty());
    assert!(app.library.filters.active_smart_collection_id.is_none());
    assert!(app.library.filters.dam_matched_paths.is_none());
    assert!(app.matches_active_filter(Path::new("/photos/b.raw")));

    Ok(())
}

#[test]
fn test_empty_filter_smart_collection_never_drops_photos() -> Result<(), Box<dyn std::error::Error>>
{
    let dam = SqliteDamIndex::open_in_memory()?;
    let mut app = RrawApp::new_headless();
    app.library.filters.rating_filter = rraw_app::state::RatingFilter::All;
    app.library.filters.pick_filter = rraw_app::state::PickFilter::All;
    app.library.filters.label_filter = None;
    app.library.filters.raw_only_filter = false;
    app.library.session_dam = Some(dam);
    app.library.directory_entries = vec![
        PathBuf::from("/photos/raw_1.dng"),
        PathBuf::from("/photos/unindexed.png"),
    ];
    app.save_smart_collection("All Photos", None);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        app.drain_dam_query_results();
        if !app.library.filters.dam_query_busy {
            break;
        }
        std::thread::yield_now();
    }

    assert!(app.library.filters.active_smart_collection_id.is_some());
    assert!(app.library.filters.dam_matched_paths.is_none());
    assert_eq!(
        app.library
            .directory_entries
            .iter()
            .filter(|p| app.matches_active_filter(p))
            .count(),
        2
    );

    Ok(())
}

#[test]
fn test_smart_collection_repeated_toggle_preserves_all_photos(
) -> Result<(), Box<dyn std::error::Error>> {
    let dam = SqliteDamIndex::open_in_memory()?;
    let mut meta_a = make_meta("Sony A7RV", "FE 35mm F1.4 GM")?;
    meta_a.keywords = vec!["portrait".to_owned()];
    let mut meta_b = make_meta("Sony A7RV", "FE 35mm F1.4 GM")?;
    meta_b.keywords = vec!["portrait".to_owned()];
    let meta_c = make_meta("Canon R5", "RF 50mm F1.2")?;

    dam.index_photo(Path::new("/photos/a.dng"), &meta_a)?;
    dam.index_photo(Path::new("/photos/b.dng"), &meta_b)?;
    dam.index_photo(Path::new("/photos/c.dng"), &meta_c)?;

    let mut app = RrawApp::new_headless();
    app.library.filters.rating_filter = rraw_app::state::RatingFilter::All;
    app.library.filters.pick_filter = rraw_app::state::PickFilter::All;
    app.library.filters.label_filter = None;
    app.library.filters.raw_only_filter = false;
    app.library.session_dam = Some(dam);
    app.library.directory_entries = vec![
        PathBuf::from("/photos/a.dng"),
        PathBuf::from("/photos/b.dng"),
        PathBuf::from("/photos/c.dng"),
    ];
    let collection_filter = DamFilter {
        camera_model: Some("Sony A7RV".to_owned()),
        keyword: Some("portrait".to_owned()),
        ..DamFilter::default()
    };
    app.library.filters.dam_filter = collection_filter.clone();
    app.save_smart_collection("Sony Portraits", None);

    for _ in 0..5 {
        // Activate collection
        app.library.filters.dam_filter = collection_filter.clone();
        app.library.filters.active_smart_collection_id = Some("sc-sony-portraits".to_owned());
        app.dispatch_dam_query(None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            app.drain_dam_query_results();
            if !app.library.filters.dam_query_busy {
                break;
            }
            std::thread::yield_now();
        }
        let active_count = app
            .library
            .directory_entries
            .iter()
            .filter(|p| app.matches_active_filter(p))
            .count();
        assert_eq!(active_count, 2);

        // Deactivate collection
        app.library.filters.dam_filter = DamFilter::default();
        app.library.filters.active_smart_collection_id = None;
        app.dispatch_dam_query(None);
        let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline2 {
            app.drain_dam_query_results();
            if !app.library.filters.dam_query_busy {
                break;
            }
            std::thread::yield_now();
        }
        let all_count = app
            .library
            .directory_entries
            .iter()
            .filter(|p| app.matches_active_filter(p))
            .count();
        assert_eq!(all_count, 3);
    }

    Ok(())
}

#[test]
fn test_smart_collection_selection_restores_filter_on_reload(
) -> Result<(), Box<dyn std::error::Error>> {
    let dam = SqliteDamIndex::open_in_memory()?;
    let meta_a = make_meta("Sony A7RV", "FE 35mm F1.4 GM")?;
    let meta_c = make_meta("Canon R5", "RF 50mm F1.2")?;
    dam.index_photo(Path::new("/photos/a.dng"), &meta_a)?;
    dam.index_photo(Path::new("/photos/c.dng"), &meta_c)?;
    dam.upsert_smart_collection(&SmartCollection {
        id: "sc-sony".to_owned(),
        name: "Sony".to_owned(),
        filter: DamFilter {
            camera_model: Some("Sony A7RV".to_owned()),
            ..DamFilter::default()
        },
    })?;

    let mut app = RrawApp::new_headless();
    app.library.filters.rating_filter = rraw_app::state::RatingFilter::All;
    app.library.filters.pick_filter = rraw_app::state::PickFilter::All;
    app.library.filters.label_filter = None;
    app.library.filters.raw_only_filter = false;
    app.library.session_dam = Some(dam);
    app.library.directory_entries = vec![
        PathBuf::from("/photos/a.dng"),
        PathBuf::from("/photos/c.dng"),
    ];
    app.library.filters.active_smart_collection_id = Some("sc-sony".to_owned());

    // First query loads collections from SQLite and restores the persisted collection's filter.
    app.dispatch_dam_query(None);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        app.drain_dam_query_results();
        if !app.library.filters.dam_query_busy {
            break;
        }
        std::thread::yield_now();
    }

    assert_eq!(
        app.library.filters.dam_filter.camera_model.as_deref(),
        Some("Sony A7RV")
    );
    assert!(app.matches_active_filter(Path::new("/photos/a.dng")));
    assert!(!app.matches_active_filter(Path::new("/photos/c.dng")));

    Ok(())
}
