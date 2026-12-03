use rraw_core::{
    BayerOrigin, CfaPattern, ColorLabel, NoiseProfile, NoiseProfileSource, PhotoMetadata,
    PickStatus,
};
use rraw_storage::{DamFilter, SmartCollection, SqliteDamIndex};
use std::path::Path;

fn build_meta(i: usize) -> Result<PhotoMetadata, Box<dyn std::error::Error>> {
    let cameras = ["Sony A7RV", "Nikon Z8", "Leica Q3", "Fujifilm X-T5"];
    let lenses = [
        "FE 35mm F1.4 GM",
        "NIKKOR Z 50mm f/1.2 S",
        "Summilux 28mm f/1.7",
        "XF 23mm F1.4 R LM WR",
    ];
    let isos = [100, 400, 1600, 6400, 12800];
    let picks = [PickStatus::Pick, PickStatus::Unflagged, PickStatus::Reject];
    let labels = [
        ColorLabel::None,
        ColorLabel::Red,
        ColorLabel::Green,
        ColorLabel::Blue,
    ];
    let noise_profile =
        NoiseProfile::new([0.0001; 3], [0.0001; 3], NoiseProfileSource::CameraTable)?;
    Ok(PhotoMetadata {
        camera_make: "TestMake".to_owned(),
        camera_model: cameras[i % 4].to_owned(),
        lens_model: Some(lenses[i % 4].to_owned()),
        focal_length_mm: Some(35.0),
        aperture_f_number: Some(2.8),
        iso: Some(isos[i % 5]),
        width: 6000,
        height: 4000,
        black_levels: [512.0; 4],
        white_levels: [16383.0; 4],
        cfa_pattern: CfaPattern::Bayer(BayerOrigin::Rggb),
        noise_profile,
        vignette_handled_by_gainmap: false,
        dng_warp_rectilinear: None,
        rating: (i % 6) as u8,
        pick: picks[i % 3],
        label: labels[i % 4],
        keywords: if i.is_multiple_of(10) {
            vec!["landscape".to_owned()]
        } else {
            vec!["portrait".to_owned()]
        },
    })
}

#[test]
fn test_1000_photos_multicriteria_queries() -> Result<(), Box<dyn std::error::Error>> {
    let idx = SqliteDamIndex::open_in_memory()?;
    for i in 0..1000 {
        let path = format!("/tmp/img_{i:04}.dng");
        idx.index_photo(Path::new(&path), &build_meta(i)?)?;
    }

    let f1 = DamFilter {
        min_rating: Some(4),
        pick_status: Some(PickStatus::Pick),
        ..DamFilter::default()
    };
    let expected1 = (0..1000)
        .filter(|&i| {
            build_meta(i)
                .map(|m| m.rating >= 4 && m.pick == PickStatus::Pick)
                .unwrap_or(false)
        })
        .count();
    assert_eq!(idx.query_filtered_paths(&f1)?.len(), expected1);

    let f2 = DamFilter {
        camera_model: Some("Sony A7RV".to_owned()),
        lens_model: Some("FE 35mm F1.4 GM".to_owned()),
        ..DamFilter::default()
    };
    let expected2 = (0..1000)
        .filter(|&i| {
            build_meta(i)
                .map(|m| {
                    m.camera_model == "Sony A7RV"
                        && m.lens_model.as_deref() == Some("FE 35mm F1.4 GM")
                })
                .unwrap_or(false)
        })
        .count();
    assert_eq!(idx.query_filtered_paths(&f2)?.len(), expected2);

    let f3 = DamFilter {
        min_iso: Some(1600),
        max_iso: Some(6400),
        color_label: Some(ColorLabel::Green),
        ..DamFilter::default()
    };
    let expected3 = (0..1000)
        .filter(|&i| {
            build_meta(i)
                .map(|m| {
                    m.iso.unwrap_or(0) >= 1600
                        && m.iso.unwrap_or(0) <= 6400
                        && m.label == ColorLabel::Green
                })
                .unwrap_or(false)
        })
        .count();
    assert_eq!(idx.query_filtered_paths(&f3)?.len(), expected3);

    let f4 = DamFilter {
        keyword: Some("landscape".to_owned()),
        min_rating: Some(3),
        ..DamFilter::default()
    };
    let expected4 = (0..1000)
        .filter(|&i| {
            build_meta(i)
                .map(|m| m.keywords.iter().any(|k| k == "landscape") && m.rating >= 3)
                .unwrap_or(false)
        })
        .count();
    assert_eq!(idx.query_filtered_paths(&f4)?.len(), expected4);

    let f5 = DamFilter::default();
    assert_eq!(idx.query_filtered_paths(&f5)?.len(), 1000);

    Ok(())
}

#[test]
fn test_smart_collections_crud_and_facets() -> Result<(), Box<dyn std::error::Error>> {
    let idx = SqliteDamIndex::open_in_memory()?;
    for i in 0..1000 {
        let path = format!("/tmp/img_{i:04}.dng");
        idx.index_photo(Path::new(&path), &build_meta(i)?)?;
    }

    let sc1 = SmartCollection {
        id: "sc-1".to_owned(),
        name: "Alpha".to_owned(),
        filter: DamFilter {
            min_rating: Some(4),
            ..DamFilter::default()
        },
    };
    let sc2 = SmartCollection {
        id: "sc-2".to_owned(),
        name: "Beta".to_owned(),
        filter: DamFilter {
            camera_model: Some("Nikon Z8".to_owned()),
            ..DamFilter::default()
        },
    };
    idx.upsert_smart_collection(&sc1)?;
    idx.upsert_smart_collection(&sc2)?;

    let list = idx.list_smart_collections()?;
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].name, "Alpha");
    assert_eq!(list[1].name, "Beta");

    let sc1_paths = idx.query_smart_collection_paths("sc-1")?;
    let sc1_filtered = idx.query_filtered_paths(&sc1.filter)?;
    assert_eq!(sc1_paths, sc1_filtered);

    let sc2_paths = idx.query_smart_collection_paths("sc-2")?;
    let sc2_filtered = idx.query_filtered_paths(&sc2.filter)?;
    assert_eq!(sc2_paths, sc2_filtered);

    let cams = idx.distinct_camera_models()?;
    assert_eq!(
        cams,
        vec![
            "Fujifilm X-T5".to_owned(),
            "Leica Q3".to_owned(),
            "Nikon Z8".to_owned(),
            "Sony A7RV".to_owned()
        ]
    );

    let lenses = idx.distinct_lens_models()?;
    assert_eq!(
        lenses,
        vec![
            "FE 35mm F1.4 GM".to_owned(),
            "NIKKOR Z 50mm f/1.2 S".to_owned(),
            "Summilux 28mm f/1.7".to_owned(),
            "XF 23mm F1.4 R LM WR".to_owned()
        ]
    );

    assert!(idx.delete_smart_collection("sc-1")?);
    assert!(!idx.delete_smart_collection("sc-1")?);
    assert!(idx.delete_smart_collection("sc-2")?);

    // Ensure generic format placeholders like DNG/PNG are never returned as camera models.
    let mut dng_meta = build_meta(0)?;
    dng_meta.camera_model = "DNG".to_owned();
    idx.index_photo(Path::new("/tmp/generic_dng.dng"), &dng_meta)?;
    let mut png_meta = build_meta(0)?;
    png_meta.camera_model = "PNG".to_owned();
    idx.index_photo(Path::new("/tmp/generic_png.png"), &png_meta)?;
    let cams_after = idx.distinct_camera_models()?;
    assert!(!cams_after.iter().any(|c| c == "DNG" || c == "PNG"));

    // Case-variant camera models (e.g. "PENTAX KP" vs "Pentax KP") must deduplicate and match together.
    let mut upper_kp = build_meta(0)?;
    upper_kp.camera_model = "PENTAX KP".to_owned();
    idx.index_photo(Path::new("/tmp/kp_upper.dng"), &upper_kp)?;
    let mut title_kp = build_meta(0)?;
    title_kp.camera_model = "Pentax KP".to_owned();
    idx.index_photo(Path::new("/tmp/kp_title.dng"), &title_kp)?;
    let kp_models: Vec<_> = idx
        .distinct_camera_models()?
        .into_iter()
        .filter(|m| m.eq_ignore_ascii_case("Pentax KP"))
        .collect();
    assert_eq!(kp_models.len(), 1);
    let kp_filter = DamFilter {
        camera_model: Some(kp_models[0].clone()),
        ..DamFilter::default()
    };
    assert_eq!(idx.query_filtered_paths(&kp_filter)?.len(), 2);

    Ok(())
}
