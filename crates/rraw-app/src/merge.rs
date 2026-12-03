#![forbid(unsafe_code)]

//! HDR bracketing merge and panorama stitching orchestration producing linear `ACEScg` DNGs.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use rraw_color::{
    merge_hdr_brackets, stitch_panorama_tiles, HdrBracketFrame, HdrMergeConfig, HdrMergeResult,
    PanoStitchConfig, PanoTile,
};
use rraw_decode::{PureRustRawDecoder, RawDecoder};
use rraw_export::{write_linear_acescg_dng, LinearDngMetadata};
use rraw_gpu::{GpuContext, HdrMergePipeline, PanoStitchPipeline};

use crate::app::RrawApp;
use crate::preview::{apply_exif_orientation_rgb, compute_cam_to_srgb_matrix, BaseRgbPreview};
use crate::sidecar::save_photo_sidecars;
use crate::state::DarkroomGradingState;

const SRGB_D65_TO_ACESCG: [f32; 9] = [
    0.613_097, 0.339_523, 0.047_379, 0.070_194, 0.916_354, 0.013_452, 0.020_616, 0.109_570,
    0.869_815,
];

#[inline]
fn mul_mat3(m: [f32; 9], v: [f32; 3]) -> [f32; 3] {
    [
        m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
        m[3] * v[0] + m[4] * v[1] + m[5] * v[2],
        m[6] * v[0] + m[7] * v[1] + m[8] * v[2],
    ]
}

/// Returns `true` if `path` is a generated HDR merge or panorama DNG (`*_hdr.dng` / `*_pano.dng`).
#[must_use]
pub fn is_generated_merge_dng(path: &Path) -> bool {
    let is_dng = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("dng"));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    is_dng && (name.ends_with("_hdr.dng") || name.ends_with("_pano.dng"))
}

/// Converts camera-RGB samples to a flat linear `ACEScg` (`AP1`) vector.
fn camera_rgb_to_acescg_flat(
    samples: &[[f32; 3]],
    cam_to_srgb: [f32; 9],
    wb: [f32; 3],
) -> Vec<f32> {
    let mut out = Vec::with_capacity(samples.len() * 3);
    for &px in samples {
        let wb_px = [px[0] * wb[0], px[1] * wb[1], px[2] * wb[2]];
        let srgb = mul_mat3(cam_to_srgb, wb_px);
        let acescg = mul_mat3(SRGB_D65_TO_ACESCG, srgb);
        out.extend_from_slice(&acescg);
    }
    out
}

/// Converts un-white-balanced camera preview RGB into linear `ACEScg` (`AP1`) flat RGB.
#[must_use]
pub fn camera_preview_to_acescg_flat(base: &BaseRgbPreview, wb: [f32; 3]) -> Vec<f32> {
    camera_rgb_to_acescg_flat(&base.samples_rgb, base.cam_to_srgb, wb)
}

/// Converts a decoded RAW frame at full 1:1 sensor resolution into linear `ACEScg` (`AP1`) flat RGB.
pub fn decoded_raw_to_acescg_full_res(
    decoded: &rraw_decode::DecodedRaw,
) -> Result<(usize, usize, Vec<f32>), String> {
    let wb = [
        decoded.wb_coeffs[0],
        decoded.wb_coeffs[1],
        decoded.wb_coeffs[2],
    ];
    let cam_to_srgb = compute_cam_to_srgb_matrix(decoded.color_matrix.as_ref(), &wb);

    let (width, height, samples): (usize, usize, Cow<'_, [[f32; 3]]>) = match &decoded.linear_rgb {
        Some(buf) => (buf.width(), buf.height(), Cow::Borrowed(buf.samples())),
        None => {
            let w = decoded.cfa_signed.width();
            let h = decoded.cfa_signed.height();
            let rgb = rraw_core::demosaic_cfa(
                &decoded.cfa_signed,
                rraw_core::DemosaicMethod::EdgeAwareAdaptive,
            )
            .map_err(|e| format!("Full-resolution demosaic failed: {e}"))?;
            (w, h, Cow::Owned(rgb))
        }
    };

    if width == 0 || height == 0 || samples.len() != width.saturating_mul(height) {
        return Err(format!(
            "Invalid decoded frame dimensions: {width}x{height} ({} samples)",
            samples.len()
        ));
    }

    let (final_w, final_h, oriented_samples): (usize, usize, Cow<'_, [[f32; 3]]>) =
        if matches!(decoded.orientation, 2..=8) {
            let (new_w, new_h, rotated) =
                apply_exif_orientation_rgb(&samples, width, height, decoded.orientation);
            (new_w, new_h, Cow::Owned(rotated))
        } else {
            (width, height, samples)
        };

    let flat_rgb = camera_rgb_to_acescg_flat(&oriented_samples, cam_to_srgb, wb);
    Ok((final_w, final_h, flat_rgb))
}

/// Estimates relative EV offsets from per-frame EXIF exposure values or mean ACEScg luminance.
/// Identical frames (e.g. two copies of the same photo) yield `0.0` EV for all frames.
#[must_use]
pub fn estimate_relative_ev_offsets(frames: &[(Option<f32>, &[f32])]) -> Vec<f32> {
    if frames.is_empty() {
        return Vec::new();
    }
    let exif_evs: Option<Vec<f32>> = frames.iter().map(|(ev, _)| *ev).collect();
    if let Some(evs) = exif_evs {
        let mut sorted = evs.clone();
        sorted.sort_by(f32::total_cmp);
        let ref_ev = sorted[sorted.len() / 2];
        return evs
            .into_iter()
            .map(|ev| {
                let diff = ev - ref_ev;
                if diff.abs() < 0.05 {
                    0.0
                } else {
                    diff
                }
            })
            .collect();
    }
    let mean_lumas: Vec<f32> = frames
        .iter()
        .map(|(_, rgb)| {
            let mut sum = 0.0_f64;
            let mut n = 0_usize;
            for px in rgb.as_chunks::<3>().0.iter().step_by(16) {
                sum += f64::from(0.272_228_7 * px[0] + 0.674_081_8 * px[1] + 0.053_689_5 * px[2]);
                n += 1;
            }
            if n > 0 {
                (sum / n as f64) as f32
            } else {
                0.18
            }
        })
        .collect();
    let mut sorted = mean_lumas.clone();
    sorted.sort_by(f32::total_cmp);
    let ref_luma = sorted[sorted.len() / 2].max(1e-6);
    mean_lumas
        .into_iter()
        .map(|l| {
            let ev = (l.max(1e-6) / ref_luma).log2();
            if ev.abs() < 0.15 {
                0.0
            } else {
                ev
            }
        })
        .collect()
}

fn parse_exif_exposure_ev(decoded: &rraw_decode::DecodedRaw) -> Option<f32> {
    let shutter_s = decoded
        .exif_tags
        .iter()
        .find(|(k, _)| k == "Shutter Speed")
        .and_then(|(_, v)| {
            let s = v.trim().trim_end_matches('s').trim();
            if let Some((num, den)) = s.split_once('/') {
                let n = num.trim().parse::<f32>().ok()?;
                let d = den.trim().parse::<f32>().ok()?;
                (d > 0.0).then_some(n / d)
            } else {
                s.parse::<f32>().ok()
            }
        })?;
    let iso = decoded.metadata.iso.unwrap_or(100).max(1) as f32;
    let fnum = decoded.metadata.aperture_f_number.unwrap_or(4.0).max(0.7);
    Some((shutter_s * (iso / 100.0) / (fnum * fnum)).max(1e-9).log2())
}

/// Computes the default output DNG path alongside the first source photo.
#[must_use]
pub fn default_merge_output_path(first_input: &Path, suffix: &str) -> PathBuf {
    let stem = first_input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("merge");
    let parent = first_input.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!("{stem}_{suffix}.dng"))
}

/// Merges exposure-bracketed linear `ACEScg` frames into a standalone 32-bit DNG + `.rraw.json`.
pub fn merge_hdr_frames_to_dng(
    output_dng: &Path,
    frames: &[HdrBracketFrame<'_>],
    metadata: &LinearDngMetadata,
    config: &HdrMergeConfig,
) -> Result<HdrMergeResult, String> {
    let merged = if let Ok(ctx) = GpuContext::new_headless() {
        if let Ok(pipe) = HdrMergePipeline::new(&ctx) {
            pipe.merge_frames(&ctx, frames, config)
                .or_else(|_| merge_hdr_brackets(frames, config).map_err(|e| format!("{e}")))
        } else {
            merge_hdr_brackets(frames, config).map_err(|e| format!("{e}"))
        }
    } else {
        merge_hdr_brackets(frames, config).map_err(|e| format!("{e}"))
    }
    .map_err(|e| format!("HDR merge failed: {e}"))?;

    write_linear_acescg_dng(
        output_dng,
        merged.width,
        merged.height,
        &merged.acescg_rgb,
        metadata,
    )
    .map_err(|e| format!("DNG write failed: {e}"))?;
    save_photo_sidecars(output_dng, &DarkroomGradingState::default(), 0);
    Ok(merged)
}

/// Stitches panorama tiles into a standalone 32-bit linear `ACEScg` DNG + `.rraw.json`.
pub fn stitch_panorama_to_dng(
    output_dng: &Path,
    tiles: &[PanoTile<'_>],
    metadata: &LinearDngMetadata,
    config: &PanoStitchConfig,
) -> Result<(), String> {
    let stitched = if let Ok(ctx) = GpuContext::new_headless() {
        if let Ok(pipe) = PanoStitchPipeline::new(&ctx) {
            pipe.stitch_tiles(&ctx, tiles, config)
                .or_else(|_| stitch_panorama_tiles(tiles, config).map_err(|e| format!("{e}")))
        } else {
            stitch_panorama_tiles(tiles, config).map_err(|e| format!("{e}"))
        }
    } else {
        stitch_panorama_tiles(tiles, config).map_err(|e| format!("{e}"))
    }
    .map_err(|e| format!("Panorama stitch failed: {e}"))?;

    write_linear_acescg_dng(
        output_dng,
        config.canvas_width,
        config.canvas_height,
        &stitched,
        metadata,
    )
    .map_err(|e| format!("DNG write failed: {e}"))?;
    save_photo_sidecars(output_dng, &DarkroomGradingState::default(), 0);
    Ok(())
}

/// Builds a horizontal panorama tile layout with `overlap_px` overlap between adjacent frames.
#[must_use]
pub fn horizontal_pano_tiles<'a>(
    frames: &'a [(usize, usize, &'a [f32])],
    overlap_px: usize,
) -> (Vec<PanoTile<'a>>, PanoStitchConfig) {
    let mut tiles = Vec::with_capacity(frames.len());
    let mut x_offset = 0_usize;
    let mut canvas_width = 0_usize;
    let mut canvas_height = 0_usize;

    for &(w, h, acescg_rgb) in frames {
        let step_x = w.saturating_sub(overlap_px).max(1);
        tiles.push(PanoTile {
            width: w,
            height: h,
            acescg_rgb,
            homography_to_canvas: [1.0, 0.0, x_offset as f32, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        });
        canvas_width = canvas_width.max(x_offset + w);
        canvas_height = canvas_height.max(h);
        x_offset += step_x;
    }

    let config = PanoStitchConfig {
        canvas_width,
        canvas_height,
        feather_px: (overlap_px as f32 * 0.5).max(4.0),
    };
    (tiles, config)
}

impl RrawApp {
    /// Launches a background worker to merge the multi-selected RAW photos into a linear `ACEScg` DNG.
    pub fn spawn_background_merge(&mut self, is_panorama: bool, egui_ctx: &egui::Context) {
        let mut paths: Vec<PathBuf> = self
            .library
            .selection
            .selected_photos
            .iter()
            .cloned()
            .collect();
        paths.sort();
        if paths.len() < 2 {
            return;
        }
        let label = if is_panorama {
            "Panorama Stitch...".to_owned()
        } else {
            "HDR Merge...".to_owned()
        };
        self.export.stats.is_exporting = true;
        self.export.stats.progress = 0.05;
        self.export.stats.progress_label = label.clone();
        self.export.stats.status = None;
        self.status_message = label;

        let tx = self.workers.export_sender.clone();
        let output_path =
            default_merge_output_path(&paths[0], if is_panorama { "pano" } else { "hdr" });
        let repaint_ctx = egui_ctx.clone();

        std::thread::spawn(move || {
            let send_update = |frac: f32, msg: String, out: Option<Result<PathBuf, String>>| {
                let _ = tx.send((frac, msg, out));
                repaint_ctx.request_repaint();
            };

            let decoder = PureRustRawDecoder::new();
            let mut decoded_frames: Vec<(usize, usize, Option<f32>, Vec<f32>)> =
                Vec::with_capacity(paths.len());
            let mut dng_meta = LinearDngMetadata::default();

            for (i, path) in paths.iter().enumerate() {
                let frac = (i as f32 / paths.len() as f32) * 0.6;
                send_update(frac, format!("Decoding {}/{}...", i + 1, paths.len()), None);
                let Ok(decoded) = decoder.decode_file(path) else {
                    let msg = format!("Failed to decode {}", path.display());
                    send_update(1.0, msg.clone(), Some(Err(msg)));
                    return;
                };
                if i == 0 {
                    dng_meta.camera_make = decoded.metadata.camera_make.clone();
                    dng_meta.camera_model = decoded.metadata.camera_model.clone();
                    dng_meta.lens_model = decoded.metadata.lens_model.clone();
                    dng_meta.focal_length_mm = decoded.metadata.focal_length_mm;
                    dng_meta.aperture_f_number = decoded.metadata.aperture_f_number;
                    dng_meta.iso = decoded.metadata.iso;
                }
                let exif_ev = parse_exif_exposure_ev(&decoded);
                let (frame_w, frame_h, flat_rgb) = match decoded_raw_to_acescg_full_res(&decoded) {
                    Ok(frame) => frame,
                    Err(err) => {
                        send_update(1.0, err.clone(), Some(Err(err)));
                        return;
                    }
                };
                decoded_frames.push((frame_w, frame_h, exif_ev, flat_rgb));
            }

            send_update(0.75, "Merging linear ACEScg DNG...".to_owned(), None);
            let res = if is_panorama {
                let refs: Vec<(usize, usize, &[f32])> = decoded_frames
                    .iter()
                    .map(|(w, h, _, rgb)| (*w, *h, rgb.as_slice()))
                    .collect();
                let overlap = refs.first().map_or(16, |(w, _, _)| (w / 4).max(8));
                let (tiles, cfg) = horizontal_pano_tiles(&refs, overlap);
                stitch_panorama_to_dng(&output_path, &tiles, &dng_meta, &cfg)
            } else {
                let ev_inputs: Vec<(Option<f32>, &[f32])> = decoded_frames
                    .iter()
                    .map(|(_, _, ev, rgb)| (*ev, rgb.as_slice()))
                    .collect();
                let ev_offsets = estimate_relative_ev_offsets(&ev_inputs);
                let frames: Vec<HdrBracketFrame<'_>> = decoded_frames
                    .iter()
                    .zip(ev_offsets.iter())
                    .map(|((w, h, _, rgb), &ev)| HdrBracketFrame {
                        width: *w,
                        height: *h,
                        ev_offset: ev,
                        acescg_rgb: rgb.as_slice(),
                    })
                    .collect();
                merge_hdr_frames_to_dng(
                    &output_path,
                    &frames,
                    &dng_meta,
                    &HdrMergeConfig::default(),
                )
                .map(|_| ())
            };

            match res {
                Ok(()) => {
                    send_update(1.0, "Linear DNG merged".to_owned(), Some(Ok(output_path)));
                }
                Err(err) => {
                    send_update(1.0, err.clone(), Some(Err(err)));
                }
            }
        });
    }
}
