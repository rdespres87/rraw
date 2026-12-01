use rraw_optics::lensfun::LensfunDatabase;

#[test]
fn lensfun_parses_ptlens_tca_vignette_and_cropfactor_xml() -> Result<(), Box<dyn std::error::Error>>
{
    let xml = r#"<lensdatabase><lens><maker>TestMaker</maker><model>Test 50mm f/1.8</model><mount>TestMount</mount><cropfactor>1.5</cropfactor><calibration><distortion model="ptlens" focal="50" a="0.01" b="-0.02" c="0.005"/><distortion model="poly3" focal="35" k1="-0.01"/><tca model="poly3" focal="50" vr="1.0002" vb="0.9998"/><vignetting model="pa" focal="50" aperture="2.8" distance="10" k1="-0.5" k2="0.1" k3="-0.02"/></calibration></lens></lensdatabase>"#;
    let db = LensfunDatabase::from_xml_str(xml)?;
    let lens = db
        .find_lens("Test 50mm")
        .ok_or("expected synthetic Test 50mm lens")?;
    let model = db.interpolate_model(lens, 50.0, Some(2.8));
    assert!(model.distortion.k1.is_finite());
    assert!(model.vignette.v1.is_finite());
    Ok(())
}

#[test]
fn lensfun_load_with_system_and_discover_paths() {
    let _paths = LensfunDatabase::discover_system_paths();
    let db = LensfunDatabase::load_with_system();
    assert!(!db.lenses().is_empty());
}

#[test]
fn lensfun_xml_child_tags_and_model_variants() -> Result<(), Box<dyn std::error::Error>> {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<lensdatabase>
  <lens>
    <maker>Canon</maker>
    <model>EF 50mm f/1.4</model>
    <mount>Canon EF</mount>
    <cropfactor>1.0</cropfactor>
    <calibration>
      <distortion model="poly5" focal="50" k1="-0.01" k2="0.002"/>
      <distortion model="poly3" focal="35" k1="1.0"/>
      <distortion model="ptlens" focal="24" a="0.5" b="0.5" c="0.0"/>
      <distortion model="unknown" focal="18"/>
      <distortion model="poly3" focal="0" k1="0.1"/>
      <tca model="poly3" focal="50" kr="1.0002" kb="0.9998" br="0.0001" bb="-0.0001"/>
      <tca model="linear" focal="0" vr="1.0"/>
      <vignetting model="pa" focal="50" aperture="1.4" distance="5.0" k1="-0.3" k2="0.05" k3="-0.01"/>
      <vignetting model="pa" focal="0" aperture="2.8" k1="-0.2"/>
    </calibration>
  </lens>
</lensdatabase>"#;
    let db = rraw_optics::LensfunDatabase::from_xml_str(xml)?;
    assert_eq!(db.lenses().len(), 1);
    let lens = &db.lenses()[0];
    assert_eq!(lens.maker, "Canon");
    assert_eq!(lens.model, "EF 50mm f/1.4");
    assert_eq!(lens.mounts, ["Canon EF"]);
    assert_eq!(lens.crop_factor, Some(1.0));
    assert_eq!(lens.distortions.len(), 4);
    assert_eq!(lens.tcas.len(), 1);
    assert_eq!(lens.vignettings.len(), 1);
    Ok(())
}

#[test]
fn lensfun_from_reader_merge_and_interpolation_bounds() -> Result<(), Box<dyn std::error::Error>> {
    let xml_a = r#"<lensdatabase>
  <lens>
    <maker>Sony</maker>
    <model>FE 24-70mm F2.8 GM</model>
    <calibration>
      <distortion model="poly3" focal="24" k1="-0.02"/>
      <distortion model="poly3" focal="70" k1="0.01"/>
      <tca model="linear" focal="24" vr="1.001" vb="0.999"/>
      <tca model="linear" focal="70" vr="0.999" vb="1.001"/>
      <vignetting model="pa" focal="24" aperture="2.8" k1="-0.4" k2="0.1" k3="0.0"/>
      <vignetting model="pa" focal="70" aperture="5.6" k1="-0.2" k2="0.05" k3="0.0"/>
    </calibration>
  </lens>
</lensdatabase>"#;

    let xml_b = r#"<lensdatabase>
  <lens>
    <maker>Sigma</maker>
    <model>35mm F1.4 DG HSM</model>
    <calibration>
      <distortion model="poly5" focal="35" k1="-0.01" k2="0.001"/>
    </calibration>
  </lens>
</lensdatabase>"#;

    let temp_dir = std::env::temp_dir().join(format!("rraw_lf_test_{}", std::process::id()));
    std::fs::create_dir_all(&temp_dir)?;
    let xml_path = temp_dir.join("sony.xml");
    std::fs::write(&xml_path, xml_a)?;

    let file = std::fs::File::open(&xml_path)?;
    let mut db = rraw_optics::LensfunDatabase::from_reader(std::io::BufReader::new(file))?;
    let db_b = rraw_optics::LensfunDatabase::from_xml_str(xml_b)?;
    db.merge(db_b);
    let _ = std::fs::remove_dir_all(&temp_dir);

    assert_eq!(db.lenses().len(), 2);
    assert!(db.search_lenses("", 1).len() <= 1);
    assert!(!db.search_lenses("Sony", 5).is_empty());

    assert!(db.find_lens("").is_none());
    assert!(db.find_lens("FE 24-70mm F2.8 GM").is_some());
    assert!(db.find_lens("Sony FE 24-70mm F2.8 GM").is_some());
    assert!(db.find_lens("24-70mm").is_some());
    Ok(())
}

#[test]
fn lensfun_interpolation_multi_focal_and_aperture() -> Result<(), String> {
    let xml = r#"<lensdatabase><lens><maker>TestMaker</maker><model>Alpha 35mm</model><calibration><distortion model="poly3" focal="24" k1="-0.02"/><distortion model="poly3" focal="70" k1="0.01"/><tca model="linear" focal="24" vr="1.001" vb="0.999"/><tca model="linear" focal="70" vr="0.999" vb="1.001"/><vignetting model="pa" focal="24" aperture="2.8" k1="-0.4" k2="0.1" k3="0.0"/><vignetting model="pa" focal="24" aperture="5.6" k1="-0.2" k2="0.05" k3="0.0"/><vignetting model="pa" focal="70" aperture="2.8" k1="-0.3" k2="0.08" k3="0.0"/><vignetting model="pa" focal="70" aperture="5.6" k1="-0.15" k2="0.04" k3="0.0"/></calibration></lens></lensdatabase>"#;
    let db = LensfunDatabase::from_xml_str(xml).map_err(|e| e.to_string())?;
    let lens = db.find_lens("Alpha 35mm").ok_or("lens not found")?;
    for (f, ap) in [
        (20.0, Some(2.0)),
        (45.0, Some(4.0)),
        (100.0, Some(8.0)),
        (45.0, None),
    ] {
        let model = db.interpolate_model(lens, f, ap);
        assert!(model.distortion.k1.is_finite());
        assert!(model.lateral_ca.scale_r.is_finite());
        assert!(model.vignette.v1.is_finite());
    }
    Ok(())
}

#[test]
fn lensfun_merge_skips_duplicate_and_adds_new() -> Result<(), String> {
    let xml1 = r#"<lensdatabase><lens><maker>TestMaker</maker><model>Alpha 35mm</model><calibration/></lens></lensdatabase>"#;
    let xml2 = r#"<lensdatabase><lens><maker>TestMaker</maker><model>Alpha 35mm</model><calibration/></lens><lens><maker>Other</maker><model>Beta 50mm</model><calibration/></lens></lensdatabase>"#;
    let mut db1 = LensfunDatabase::from_xml_str(xml1).map_err(|e| e.to_string())?;
    let db2 = LensfunDatabase::from_xml_str(xml2).map_err(|e| e.to_string())?;
    db1.merge(db2);
    assert_eq!(db1.lenses().len(), 2);
    Ok(())
}

#[test]
fn lensfun_match_metadata_dng_warp_and_maker_prefix() -> Result<(), String> {
    let xml = r#"<lensdatabase><lens><maker>TestMaker</maker><model>Alpha 35mm</model><calibration/></lens><lens><maker>Alpha</maker><model>Alpha Beta 50mm</model><calibration/></lens></lensdatabase>"#;
    let db = LensfunDatabase::from_xml_str(xml).map_err(|e| e.to_string())?;
    let noise_profile = rraw_core::NoiseProfile::new(
        [0.0001; 3],
        [0.0004; 3],
        rraw_core::NoiseProfileSource::CameraTable,
    )
    .map_err(|e| e.to_string())?;
    let mut meta = rraw_core::PhotoMetadata {
        camera_make: "Test".to_owned(),
        camera_model: "Cam".to_owned(),
        lens_model: Some("Alpha 35mm".to_owned()),
        focal_length_mm: Some(35.0),
        aperture_f_number: Some(2.8),
        iso: Some(100),
        width: 1000,
        height: 1000,
        black_levels: [0.0; 4],
        white_levels: [4095.0; 4],
        cfa_pattern: rraw_core::CfaPattern::Bayer(rraw_core::BayerOrigin::Rggb),
        noise_profile,
        vignette_handled_by_gainmap: false,
        dng_warp_rectilinear: Some(rraw_core::DngWarpRectilinearData {
            planes: 3,
            coefficients: vec![0.0; 18],
        }),
        rating: 0,
        label: rraw_core::ColorLabel::None,
        pick: rraw_core::PickStatus::Unflagged,
        keywords: Vec::new(),
    };
    let m1 = db.match_metadata(&meta);
    assert!(m1.is_exact_match);
    meta.dng_warp_rectilinear = None;
    let m2 = db.match_metadata(&meta);
    assert_eq!(m2.profile_name, "TestMaker Alpha 35mm");
    meta.lens_model = Some("Alpha Beta 50mm".to_owned());
    let m3 = db.match_metadata(&meta);
    assert_eq!(m3.profile_name, "Alpha Beta 50mm");
    meta.lens_model = None;
    let m4 = db.match_metadata(&meta);
    assert!(!m4.is_exact_match);
    Ok(())
}

#[test]
fn resolver_all_tiers_and_defringe_edge_cases() -> Result<(), String> {
    use rraw_optics::{defringe_rgb, DefringeConfig, OpticalResolutionTier, OpticalResolver};

    let np = rraw_core::NoiseProfile::new(
        [0.0001; 3],
        [0.0004; 3],
        rraw_core::NoiseProfileSource::CameraTable,
    )
    .map_err(|e| e.to_string())?;
    let mut meta = rraw_core::PhotoMetadata {
        camera_make: "Test".to_owned(),
        camera_model: "Cam".to_owned(),
        lens_model: None,
        focal_length_mm: Some(50.0),
        aperture_f_number: Some(2.8),
        iso: Some(100),
        width: 100,
        height: 100,
        black_levels: [0.0; 4],
        white_levels: [4095.0; 4],
        cfa_pattern: rraw_core::CfaPattern::Bayer(rraw_core::BayerOrigin::Rggb),
        noise_profile: np,
        vignette_handled_by_gainmap: false,
        dng_warp_rectilinear: None,
        rating: 0,
        label: rraw_core::ColorLabel::None,
        pick: rraw_core::PickStatus::Unflagged,
        keywords: Vec::new(),
    };

    let resolver = OpticalResolver;
    assert_eq!(
        resolver.resolve_tier(&meta),
        OpticalResolutionTier::Tier4ManualSliders
    );
    let _ = resolver.resolve_model(&meta, OpticalResolutionTier::Tier1EmbeddedRawOpcodes);
    let _ = resolver.resolve_model(&meta, OpticalResolutionTier::Tier3LocalAdobeLcp);
    let _ = resolver.resolve_model(&meta, OpticalResolutionTier::Tier4ManualSliders);
    meta.lens_model = Some("Canon EF 50mm f/1.4".to_owned());
    let _ = resolver.resolve_model(&meta, OpticalResolutionTier::Tier2LensfunXml);

    let mut small = vec![[0.5_f32; 3]; 4];
    defringe_rgb(
        &mut small,
        2,
        2,
        &DefringeConfig {
            purple_amount: 0.5,
            green_amount: 0.5,
            threshold: 0.05,
        },
    );
    let mut short = vec![[0.5_f32; 3]; 4];
    defringe_rgb(
        &mut short,
        4,
        4,
        &DefringeConfig {
            purple_amount: 0.5,
            green_amount: 0.5,
            threshold: 0.05,
        },
    );
    let mut buf = vec![[0.1_f32; 3]; 25];
    buf[12] = [0.95, 0.1, 0.95]; // purple fringe
    buf[13] = [0.1, 0.95, 0.1]; // green fringe
    defringe_rgb(
        &mut buf,
        5,
        5,
        &DefringeConfig {
            purple_amount: 0.8,
            green_amount: 0.8,
            threshold: 0.05,
        },
    );
    Ok(())
}
