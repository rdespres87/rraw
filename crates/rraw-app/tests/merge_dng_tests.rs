use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rraw_app::merge::{
    camera_preview_to_acescg_flat, decoded_raw_to_acescg_full_res, horizontal_pano_tiles,
    merge_hdr_frames_to_dng, stitch_panorama_to_dng,
};
use rraw_app::preview::{BaseRgbPreview, PREVIEW_PROXY_MAX_WIDTH};
use rraw_color::{HdrBracketFrame, HdrMergeConfig};
use rraw_core::{
    BayerOrigin, CfaPattern, ColorLabel, NoiseProfile, PhotoMetadata, PickStatus, SignedCfaBuffer,
};
use rraw_decode::{DecodedRaw, LinearRgbBuffer, PureRustRawDecoder, RawDecoder};
use rraw_export::LinearDngMetadata;
use rraw_storage::SidecarPaths;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("rraw_app_merge_{name}_{nanos}"));
        let _ = std::fs::create_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn app_merge_hdr_and_pano_create_valid_dng_and_sidecar() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new("hdr_pano");
    let hdr_path = dir.0.join("merged_hdr.dng");
    let pano_path = dir.0.join("merged_pano.dng");

    let w = 8;
    let h = 8;
    let f0 = vec![0.12_f32; w * h * 3];
    let f1 = vec![0.48_f32; w * h * 3];
    let frames = [
        HdrBracketFrame {
            width: w,
            height: h,
            ev_offset: -2.0,
            acescg_rgb: &f0,
        },
        HdrBracketFrame {
            width: w,
            height: h,
            ev_offset: 0.0,
            acescg_rgb: &f1,
        },
    ];

    let meta = LinearDngMetadata::default();
    let res = merge_hdr_frames_to_dng(&hdr_path, &frames, &meta, &HdrMergeConfig::default())?;
    assert_eq!(res.width, w);
    assert!(hdr_path.exists());
    assert!(SidecarPaths::from_raw_path(&hdr_path).recipe_json.exists());

    let decoded_hdr = PureRustRawDecoder::new().decode_file(&hdr_path)?;
    assert_eq!(decoded_hdr.metadata.width, w);
    assert_eq!(decoded_hdr.metadata.height, h);

    let tile_refs = [(w, h, f1.as_slice()), (w, h, f1.as_slice())];
    let (tiles, cfg) = horizontal_pano_tiles(&tile_refs, 2);
    stitch_panorama_to_dng(&pano_path, &tiles, &meta, &cfg)?;
    assert!(pano_path.exists());
    assert!(SidecarPaths::from_raw_path(&pano_path).recipe_json.exists());

    let decoded_pano = PureRustRawDecoder::new().decode_file(&pano_path)?;
    assert_eq!(decoded_pano.metadata.width, cfg.canvas_width);
    assert_eq!(decoded_pano.metadata.height, cfg.canvas_height);

    Ok(())
}

#[test]
fn merged_dng_preserves_neutral_gray_without_green_cast() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = TempDir::new("neutral_gray");
    let pano_path = dir.0.join("neutral_pano.dng");

    // Simulate a real camera RAW: green channel is ~2x stronger than red/blue in raw sensor space,
    // compensated by as_shot_wb = [2.0, 1.0, 1.5].
    let w = 8;
    let h = 8;
    let wb = [2.0_f32, 1.0, 1.5];
    let cam_cm: [f32; 9] = [
        0.672, -0.075, -0.097, -0.447, 1.246, 0.223, -0.095, 0.193, 0.671,
    ];
    let neutral_cam_px = [0.25_f32, 0.50_f32, 0.333_333_34_f32];
    let raw_samples: Vec<[f32; 3]> = vec![neutral_cam_px; w * h];
    let base_src =
        BaseRgbPreview::from_linear_rgb_with_color(&raw_samples, w, h, wb, Some(&cam_cm));

    let flat_acescg = camera_preview_to_acescg_flat(&base_src, wb);
    let tile_refs = [
        (w, h, flat_acescg.as_slice()),
        (w, h, flat_acescg.as_slice()),
    ];
    let (tiles, cfg) = horizontal_pano_tiles(&tile_refs, 2);
    stitch_panorama_to_dng(&pano_path, &tiles, &LinearDngMetadata::default(), &cfg)?;

    let decoded = PureRustRawDecoder::new().decode_file(&pano_path)?;
    let dec_wb = [
        decoded.wb_coeffs[0],
        decoded.wb_coeffs[1],
        decoded.wb_coeffs[2],
    ];
    let linear = decoded.linear_rgb.ok_or("expected linear_rgb")?;
    let base_out = BaseRgbPreview::from_linear_rgb_with_color(
        linear.samples(),
        linear.width(),
        linear.height(),
        dec_wb,
        decoded.color_matrix.as_ref(),
    );

    let px = base_out.samples_rgb[0];
    let wb_px = [px[0] * dec_wb[0], px[1] * dec_wb[1], px[2] * dec_wb[2]];
    let m = base_out.cam_to_srgb;
    let srgb = [
        m[0] * wb_px[0] + m[1] * wb_px[1] + m[2] * wb_px[2],
        m[3] * wb_px[0] + m[4] * wb_px[1] + m[5] * wb_px[2],
        m[6] * wb_px[0] + m[7] * wb_px[1] + m[8] * wb_px[2],
    ];

    assert!(
        (srgb[0] - srgb[1]).abs() < 0.02 && (srgb[2] - srgb[1]).abs() < 0.02,
        "neutral gray has color cast! srgb={srgb:?}, dec_wb={dec_wb:?}, cm={:?}",
        decoded.color_matrix
    );
    Ok(())
}

#[test]
fn is_generated_merge_dng_rejects_original_raws_and_accepts_merges() {
    use std::path::Path;
    assert!(!rraw_app::merge::is_generated_merge_dng(Path::new(
        "IMG_001.CR3"
    )));
    assert!(!rraw_app::merge::is_generated_merge_dng(Path::new(
        "DSC00123.ARW"
    )));
    assert!(!rraw_app::merge::is_generated_merge_dng(Path::new(
        "original_photo.dng"
    )));
    assert!(!rraw_app::merge::is_generated_merge_dng(Path::new(
        "IMG_001.NEF"
    )));
    assert!(rraw_app::merge::is_generated_merge_dng(Path::new(
        "IMG_001_hdr.dng"
    )));
    assert!(rraw_app::merge::is_generated_merge_dng(Path::new(
        "IMG_001_pano.dng"
    )));
}

#[test]
fn identical_frames_produce_zero_ev_offsets() {
    let img = vec![0.25_f32; 16 * 16 * 3];
    let evs = rraw_app::merge::estimate_relative_ev_offsets(&[
        (Some(-4.0), img.as_slice()),
        (Some(-4.0), img.as_slice()),
    ]);
    assert_eq!(evs, vec![0.0, 0.0]);

    let evs_luma = rraw_app::merge::estimate_relative_ev_offsets(&[
        (None, img.as_slice()),
        (None, img.as_slice()),
    ]);
    assert_eq!(evs_luma, vec![0.0, 0.0]);
}

fn dummy_metadata(width: usize, height: usize) -> PhotoMetadata {
    PhotoMetadata {
        camera_make: "Test".to_owned(),
        camera_model: "Cam".to_owned(),
        lens_model: None,
        focal_length_mm: None,
        aperture_f_number: None,
        iso: Some(100),
        width,
        height,
        black_levels: [0.0; 4],
        white_levels: [1.0; 4],
        cfa_pattern: CfaPattern::Bayer(BayerOrigin::Rggb),
        noise_profile: NoiseProfile::default(),
        vignette_handled_by_gainmap: false,
        dng_warp_rectilinear: None,
        rating: 0,
        pick: PickStatus::default(),
        label: ColorLabel::None,
        keywords: Vec::new(),
    }
}

#[test]
fn full_res_merge_preserves_dimensions_above_preview_proxy_max_width(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new("full_res_merge");
    let hdr_path = dir.0.join("full_res_hdr.dng");
    let pano_path = dir.0.join("full_res_pano.dng");

    let w = PREVIEW_PROXY_MAX_WIDTH + 100;
    let h = 8;
    let cfa = SignedCfaBuffer::new(
        w,
        h,
        CfaPattern::Bayer(BayerOrigin::Rggb),
        vec![0.25_f32; w * h],
    )?;
    let decoded = DecodedRaw {
        metadata: dummy_metadata(w, h),
        cfa_signed: cfa,
        linear_rgb: None,
        wb_coeffs: [1.0, 1.0, 1.0, 1.0],
        color_matrix: None,
        exif_tags: Vec::new(),
        orientation: 1,
    };

    let (out_w, out_h, flat) = decoded_raw_to_acescg_full_res(&decoded)?;
    assert_eq!(out_w, w);
    assert_eq!(out_h, h);
    assert_eq!(flat.len(), w * h * 3);

    let frames = [
        HdrBracketFrame {
            width: out_w,
            height: out_h,
            ev_offset: -1.0,
            acescg_rgb: &flat,
        },
        HdrBracketFrame {
            width: out_w,
            height: out_h,
            ev_offset: 0.0,
            acescg_rgb: &flat,
        },
    ];
    let meta = LinearDngMetadata::default();
    let res = merge_hdr_frames_to_dng(&hdr_path, &frames, &meta, &HdrMergeConfig::default())?;
    assert_eq!(res.width, w);
    assert_eq!(res.height, h);

    let decoded_hdr = PureRustRawDecoder::new().decode_file(&hdr_path)?;
    assert_eq!(decoded_hdr.metadata.width, w);
    assert_eq!(decoded_hdr.metadata.height, h);

    let tile_refs = [
        (out_w, out_h, flat.as_slice()),
        (out_w, out_h, flat.as_slice()),
    ];
    let (tiles, cfg) = horizontal_pano_tiles(&tile_refs, 100);
    stitch_panorama_to_dng(&pano_path, &tiles, &meta, &cfg)?;

    let decoded_pano = PureRustRawDecoder::new().decode_file(&pano_path)?;
    assert_eq!(decoded_pano.metadata.width, cfg.canvas_width);
    assert!(cfg.canvas_width > w);

    Ok(())
}

#[test]
fn full_res_linear_rgb_and_exif_orientation_swap_dimensions(
) -> Result<(), Box<dyn std::error::Error>> {
    let w = PREVIEW_PROXY_MAX_WIDTH + 100;
    let h = 10;
    let linear = LinearRgbBuffer::new(w, h, vec![[0.25_f32; 3]; w * h])?;
    let decoded = DecodedRaw {
        metadata: dummy_metadata(w, h),
        cfa_signed: SignedCfaBuffer::default(),
        linear_rgb: Some(linear),
        wb_coeffs: [1.0, 1.0, 1.0, 1.0],
        color_matrix: None,
        exif_tags: Vec::new(),
        orientation: 6,
    };

    let (out_w, out_h, flat) = decoded_raw_to_acescg_full_res(&decoded)?;
    assert_eq!(out_w, h);
    assert_eq!(out_h, w);
    assert_eq!(flat.len(), w * h * 3);

    Ok(())
}

#[test]
fn full_res_empty_decoded_raw_returns_error() {
    let decoded = DecodedRaw {
        metadata: dummy_metadata(0, 0),
        cfa_signed: SignedCfaBuffer::default(),
        linear_rgb: None,
        wb_coeffs: [1.0, 1.0, 1.0, 1.0],
        color_matrix: None,
        exif_tags: Vec::new(),
        orientation: 1,
    };
    assert!(decoded_raw_to_acescg_full_res(&decoded).is_err());
}
