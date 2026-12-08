#![forbid(unsafe_code)]

use std::path::Path;

use rraw_storage::{GlobalLibraryDb, IndexedPhotoInput, LibraryQualityFilter, LibraryQueryFilter};

fn encode_f32_le(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

#[test]
fn semantic_query_and_quality_filters_work() -> Result<(), Box<dyn std::error::Error>> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rraw_semantic_test_{unique}"));
    let root = dir.join("Photos");
    std::fs::create_dir_all(&root)?;
    let db = GlobalLibraryDb::open(dir.join("library.db"))?;
    db.add_watched_root(&root)?;

    let p_sunset = root.join("sunset.ARW");
    let p_sky = root.join("sky.ARW");
    let p_blur = root.join("blur.ARW");
    let p_dup = root.join("sunset_copy.ARW");

    for (idx, p) in [&p_sunset, &p_sky, &p_blur, &p_dup].iter().enumerate() {
        db.upsert_indexed_photo(IndexedPhotoInput {
            photo_path: p,
            root_path: &root,
            camera_make: "Sony".to_owned(),
            camera_model: "ILCE-7M4".to_owned(),
            lens_model: "FE 35mm".to_owned(),
            date_taken: format!("2026-12-0{}T12:00:00Z", idx + 1),
            rating: 0,
            pick_status: None,
            color_label: None,
            file_mtime: 100,
        })?;
    }

    let stats_before = db.query_semantic_index_stats()?;
    assert_eq!(stats_before.total_photos, 4);
    assert_eq!(stats_before.indexed_photos, 0);
    assert_eq!(db.query_unindexed_semantic_photos(10)?.len(), 4);

    let mut sunset_vec = vec![0.0_f32; 512];
    sunset_vec[0] = 1.0;
    let mut sky_vec = vec![0.0_f32; 512];
    sky_vec[1] = 1.0;

    db.update_photo_semantic_features(
        &p_sunset,
        Some(&encode_f32_le(&sunset_vec)),
        Some(0xAAAA_AAAA_AAAA_AAAA),
        Some(0.65),
        100,
    )?;
    db.update_photo_semantic_features(
        &p_dup,
        Some(&encode_f32_le(&sunset_vec)),
        Some(0xAAAA_AAAA_AAAA_AAAB),
        Some(0.60),
        100,
    )?;
    db.update_photo_semantic_features(
        &p_sky,
        Some(&encode_f32_le(&sky_vec)),
        Some(0x0000_FFFF_0000_FFFF),
        Some(0.45),
        100,
    )?;
    db.update_photo_semantic_features(
        &p_blur,
        Some(&encode_f32_le(&sky_vec)),
        Some(0x5555_5555_5555_5555),
        Some(0.004),
        100,
    )?;

    let stats_after = db.query_semantic_index_stats()?;
    assert_eq!(stats_after.indexed_photos, 4);
    assert!(db.query_unindexed_semantic_photos(10)?.is_empty());

    let sem_res = db.query_library_photos(&LibraryQueryFilter {
        only_watched_roots: true,
        semantic_query_embedding: Some(sunset_vec),
        ..Default::default()
    })?;
    assert_eq!(sem_res.len(), 2);

    let blur_res = db.query_library_photos(&LibraryQueryFilter {
        only_watched_roots: true,
        quality_filter: LibraryQualityFilter::BlurryOnly,
        blur_threshold: Some(0.015),
        ..Default::default()
    })?;
    assert_eq!(blur_res.len(), 1);
    assert!(Path::new(&blur_res[0].raw_path)
        .file_name()
        .is_some_and(|n| n == "blur.ARW"));

    let dup_res = db.query_library_photos(&LibraryQueryFilter {
        only_watched_roots: true,
        quality_filter: LibraryQualityFilter::DuplicatesOnly,
        duplicate_hamming_max: Some(6),
        ..Default::default()
    })?;
    assert_eq!(dup_res.len(), 2);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
