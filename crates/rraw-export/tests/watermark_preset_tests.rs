#![forbid(unsafe_code)]

use std::error::Error;
use std::path::Path;

use rraw_export::watermark::image::validate_confined_path;
use rraw_export::{
    apply_watermark_rgb8, composite_rgba_over_rgb16, composite_rgba_over_rgb8, ExportError,
    ExportFormat, ExportPreset, ExportProfile, RgbTarget, RgbaOverlay, WatermarkAnchor,
    WatermarkSpec,
};

#[test]
fn golden_alpha_compositing_rgb8_and_rgb16() -> Result<(), Box<dyn Error>> {
    let mut buf8 = vec![100_u8; 4 * 4 * 3];
    let overlay8 = [200_u8, 0, 100, 255].repeat(4);
    let mut target8 = RgbTarget {
        pixels: &mut buf8,
        width: 4,
        height: 4,
    };
    let ov8 = RgbaOverlay {
        pixels: &overlay8,
        width: 2,
        height: 2,
        origin: (1, 1),
        opacity: 0.5,
    };
    composite_rgba_over_rgb8(&mut target8, &ov8)?;
    let idx = (4 + 1) * 3;
    assert_eq!(&buf8[idx..idx + 3], &[150, 50, 100]);
    assert_eq!(&buf8[0..3], &[100, 100, 100]);

    let mut buf16 = vec![20000_u16; 4 * 4 * 3];
    let overlay16 = [255_u8, 0, 0, 255].repeat(4);
    let mut target16 = RgbTarget {
        pixels: &mut buf16,
        width: 4,
        height: 4,
    };
    let ov16 = RgbaOverlay {
        pixels: &overlay16,
        width: 2,
        height: 2,
        origin: (1, 1),
        opacity: 0.5,
    };
    composite_rgba_over_rgb16(&mut target16, &ov16)?;
    let idx16 = (4 + 1) * 3;
    assert!((buf16[idx16] as f64 - 42768.0).abs() <= 2.0);
    assert_eq!(buf16[idx16 + 1], 10000);
    assert_eq!(buf16[idx16 + 2], 10000);
    Ok(())
}

#[test]
fn text_watermark_renders_visible_pixels_in_bottom_right() -> Result<(), Box<dyn Error>> {
    let w = 120_u32;
    let h = 80_u32;
    let mut buf = vec![0_u8; (w * h * 3) as usize];
    let wm = WatermarkSpec::Text {
        text: "RRAW".to_owned(),
        opacity: 1.0,
        scale: 0.25,
        anchor: WatermarkAnchor::BottomRight,
        margin_px: 4,
        color_rgb: [255, 255, 255],
    };
    apply_watermark_rgb8(&mut buf, w, h, &wm, None)?;
    assert_eq!(&buf[0..3], &[0, 0, 0]);
    let br_start = ((h - 20) * w * 3) as usize;
    assert!(buf[br_start..].iter().any(|&v| v > 0));
    Ok(())
}

#[test]
fn path_traversal_rejected_for_watermark_and_output() -> Result<(), Box<dyn Error>> {
    let root = std::env::temp_dir().join(format!("rraw_wm_test_{}", std::process::id()));
    std::fs::create_dir_all(&root)?;

    let res_wm = validate_confined_path(Path::new("../secret.png"), Some(&root));
    assert!(matches!(res_wm, Err(ExportError::PathTraversal(_))));

    let res_out = ExportPreset::validate_output_path(&root, Path::new("../escape.jpg"));
    assert!(matches!(res_out, Err(ExportError::PathTraversal(_))));

    let valid_out = ExportPreset::validate_output_path(&root, Path::new("photo_01.jpg"))?;
    assert!(valid_out.ends_with("photo_01.jpg"));

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn builtin_presets_lookup_and_serde_roundtrip() -> Result<(), Box<dyn Error>> {
    let web = ExportPreset::find_by_name("Web").ok_or("missing web preset")?;
    assert_eq!(web.profile, ExportProfile::Web);
    assert_eq!(web.format, ExportFormat::Jpeg);

    let print = ExportPreset::find_by_name("PRINT").ok_or("missing print preset")?;
    assert_eq!(print.profile, ExportProfile::Print);
    assert_eq!(print.format, ExportFormat::Tiff16);

    let client = ExportPreset::find_by_name("client").ok_or("missing client preset")?;
    assert_eq!(client.profile, ExportProfile::Client);
    assert!(client.watermark.is_some());

    assert!(ExportPreset::find_by_name("unknown").is_none());

    let json = serde_json::to_string(&client)?;
    let back: ExportPreset = serde_json::from_str(&json)?;
    assert_eq!(back, client);
    Ok(())
}
