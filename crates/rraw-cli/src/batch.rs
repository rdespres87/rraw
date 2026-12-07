#![forbid(unsafe_code)]

//! Headless parallel RAW batch exporter for `rraw-cli batch`.

use std::io::BufWriter;
use std::path::{Path, PathBuf};

use std::sync::atomic::AtomicBool;

use clap::Args;
use image::ImageEncoder;
use rayon::prelude::*;
use rraw_color::pipeline::CpuReferencePipeline;
use rraw_core::Recipe;
use rraw_decode::{PureRustRawDecoder, RawDecoder};
use rraw_export::{
    apply_watermark_rgb16, apply_watermark_rgb8, execute_multi_target_for_image,
    resize_rgb_bilinear, write_contact_sheet_pdf, ContactSheetConfig, ContactSheetItem,
    ContactSheetPageSize, ExportFormat, ExportPreset, ExportPresetGroup, WatermarkAnchor,
    WatermarkSpec,
};

#[derive(Args, Debug, Clone)]
pub struct BatchArgs {
    /// Input directory containing RAW files.
    #[arg(short, long)]
    pub input: PathBuf,
    /// Output directory for exported files.
    #[arg(short, long)]
    pub output: PathBuf,
    /// Export preset name (`web`, `print`, `client`).
    #[arg(short, long, default_value = "web")]
    pub preset: String,
    /// Optional multi-target preset group (`archive_web`, `client_delivery`).
    #[arg(long)]
    pub group: Option<String>,
    /// Optional text watermark override.
    #[arg(long)]
    pub watermark_text: Option<String>,
    /// Optional PNG image watermark override.
    #[arg(long)]
    pub watermark_image: Option<PathBuf>,
    /// Optional allowed root directory confining image watermark paths.
    #[arg(long)]
    pub watermark_root: Option<PathBuf>,
    /// Recurse into subdirectories.
    #[arg(short, long)]
    pub recursive: bool,
}

const RAW_EXTS: &[&str] = &[
    "dng", "arw", "nef", "cr2", "cr3", "pef", "raf", "orf", "rw2",
];

fn is_raw_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| RAW_EXTS.iter().any(|cand| cand.eq_ignore_ascii_case(ext)))
}

fn collect_raw_files(dir: &Path, recursive: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if recursive {
                out.extend(collect_raw_files(&path, true));
            }
        } else if is_raw_file(&path) {
            out.push(path);
        }
    }
    out.sort();
    out
}

fn load_sidecar_recipe(raw_path: &Path) -> Recipe {
    let sidecar_dot = PathBuf::from(format!("{}.rraw.json", raw_path.display()));
    let sidecar_ext = raw_path.with_extension("rraw.json");
    let candidate = if sidecar_dot.exists() {
        sidecar_dot
    } else {
        sidecar_ext
    };
    std::fs::read_to_string(&candidate)
        .ok()
        .and_then(|text| serde_json::from_str::<Recipe>(&text).ok())
        .unwrap_or_default()
}

fn target_dimensions(src_w: usize, src_h: usize, max_long_edge: Option<u32>) -> (usize, usize) {
    let Some(max_edge) = max_long_edge.map(|v| v as usize).filter(|&v| v > 0) else {
        return (src_w, src_h);
    };
    let long_edge = src_w.max(src_h);
    if long_edge <= max_edge {
        return (src_w, src_h);
    }
    let scale = max_edge as f64 / long_edge as f64;
    let dst_w = ((src_w as f64 * scale).round() as usize).max(1);
    let dst_h = ((src_h as f64 * scale).round() as usize).max(1);
    (dst_w, dst_h)
}

fn decode_to_linear_rgb(
    path: &Path,
) -> Result<(usize, usize, Vec<f32>, rraw_core::PhotoMetadata), String> {
    let decoded = PureRustRawDecoder::new()
        .decode_file(path)
        .map_err(|e| format!("decode {}: {e}", path.display()))?;
    let recipe = load_sidecar_recipe(path);
    let (src_w, src_h, rgb) = if let Some(linear) = &decoded.linear_rgb {
        let mut flat = Vec::with_capacity(linear.width() * linear.height() * 3);
        for px in linear.samples() {
            flat.extend_from_slice(px);
        }
        (linear.width(), linear.height(), flat)
    } else {
        let img = CpuReferencePipeline::new()
            .execute(&decoded.cfa_signed, &recipe, 1.0)
            .map_err(|e| format!("pipeline {}: {e}", path.display()))?;
        let mut flat = Vec::with_capacity(img.width() * img.height() * 3);
        for y in 0..img.height() {
            for x in 0..img.width() {
                flat.extend_from_slice(&img.pixel(x, y));
            }
        }
        (img.width(), img.height(), flat)
    };
    Ok((src_w, src_h, rgb, decoded.metadata))
}

fn format_exif_caption(meta: &rraw_core::PhotoMetadata) -> String {
    let mut parts = Vec::new();
    if let Some(iso) = meta.iso.filter(|&v| v > 0) {
        parts.push(format!("ISO {iso}"));
    }
    if let Some(ap) = meta.aperture_f_number.filter(|&v| v > 0.0) {
        parts.push(format!("f/{ap:.1}"));
    }
    if let Some(fl) = meta.focal_length_mm.filter(|&v| v > 0.0) {
        parts.push(format!("{fl:.0}mm"));
    }
    if parts.is_empty() && !meta.camera_model.is_empty() {
        parts.push(meta.camera_model.clone());
    }
    parts.join(" | ")
}

/// Generates a pure-Rust PDF contact sheet from a RAW file or directory.
pub fn run_contact_sheet(
    input: &Path,
    output_pdf: &Path,
    columns: usize,
    rows: usize,
    title: Option<&str>,
    watermark: Option<&str>,
) -> Result<usize, String> {
    let files = if input.is_file() {
        vec![input.to_path_buf()]
    } else {
        collect_raw_files(input, false)
    };
    if files.is_empty() {
        return Err(format!("No RAW files found in {}", input.display()));
    }

    let mut items = Vec::with_capacity(files.len());
    for path in &files {
        let (src_w, src_h, rgb, meta) = decode_to_linear_rgb(path)?;
        let (dst_w, dst_h) = target_dimensions(src_w, src_h, Some(320));
        let resized = if (dst_w, dst_h) != (src_w, src_h) {
            resize_rgb_bilinear(&rgb, src_w, src_h, dst_w, dst_h)
        } else {
            rgb
        };
        let rgb_u8: Vec<u8> = resized
            .iter()
            .map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_owned();
        items.push(ContactSheetItem {
            filename,
            exif_caption: format_exif_caption(&meta),
            width: dst_w,
            height: dst_h,
            rgb_u8,
        });
    }

    let config = ContactSheetConfig {
        columns,
        rows,
        page_size: ContactSheetPageSize::A4,
        title: title.unwrap_or("Rraw Contact Sheet").to_owned(),
        watermark_text: watermark.map(str::to_owned),
        ..ContactSheetConfig::default()
    };
    write_contact_sheet_pdf(output_pdf, &items, &config)
        .map_err(|e| format!("contact sheet error: {e}"))?;
    Ok(items.len())
}

fn encode_and_write(
    preset: &ExportPreset,
    out_path: &Path,
    rgb: &[f32],
    w: usize,
    h: usize,
    wm_root: Option<&Path>,
) -> Result<(), String> {
    let is_16bit = matches!(preset.format, ExportFormat::Tiff16 | ExportFormat::Png16);
    if is_16bit {
        let mut buf16: Vec<u16> = rgb
            .iter()
            .map(|&v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16)
            .collect();
        if let Some(wm) = &preset.watermark {
            apply_watermark_rgb16(&mut buf16, w as u32, h as u32, wm, wm_root)
                .map_err(|e| format!("watermark error: {e}"))?;
        }
        let img =
            image::ImageBuffer::<image::Rgb<u16>, Vec<u16>>::from_raw(w as u32, h as u32, buf16)
                .ok_or_else(|| "invalid 16-bit RGB buffer dimensions".to_owned())?;
        img.save(out_path).map_err(|e| e.to_string())?;
        return Ok(());
    }

    let mut buf8: Vec<u8> = rgb
        .iter()
        .map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    if let Some(wm) = &preset.watermark {
        apply_watermark_rgb8(&mut buf8, w as u32, h as u32, wm, wm_root)
            .map_err(|e| format!("watermark error: {e}"))?;
    }

    if matches!(
        preset.format,
        ExportFormat::Jpeg | ExportFormat::Jpeg8Chroma444
    ) {
        let file = std::fs::File::create(out_path).map_err(|e| e.to_string())?;
        let mut writer = BufWriter::new(file);
        image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut writer,
            preset.jpeg_quality.clamp(1, 100),
        )
        .write_image(&buf8, w as u32, h as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    } else {
        let img = image::RgbImage::from_raw(w as u32, h as u32, buf8)
            .ok_or_else(|| "invalid 8-bit RGB buffer dimensions".to_owned())?;
        img.save(out_path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Executes headless parallel batch export for all RAW files in `args.input`.
pub fn run_batch(args: &BatchArgs) -> Result<usize, String> {
    let mut preset = ExportPreset::find_by_name(&args.preset)
        .ok_or_else(|| format!("unknown export preset: '{}'", args.preset))?;

    if let Some(text) = &args.watermark_text {
        preset.watermark = Some(WatermarkSpec::Text {
            text: text.clone(),
            opacity: 0.4,
            scale: 0.18,
            anchor: WatermarkAnchor::BottomRight,
            margin_px: 24,
            color_rgb: [255, 255, 255],
        });
    } else if let Some(img_path) = &args.watermark_image {
        preset.watermark = Some(WatermarkSpec::Image {
            path: img_path.clone(),
            opacity: 0.5,
            scale: 0.18,
            anchor: WatermarkAnchor::BottomRight,
            margin_px: 24,
        });
    }

    std::fs::create_dir_all(&args.output)
        .map_err(|e| format!("failed to create output directory: {e}"))?;

    let files = collect_raw_files(&args.input, args.recursive);
    let wm_root = args.watermark_root.as_deref();

    if let Some(group_name) = &args.group {
        let group = ExportPresetGroup::find_group_by_name(group_name)
            .ok_or_else(|| format!("unknown export preset group '{group_name}'"))?;
        let cancel = AtomicBool::new(false);
        let results: Vec<Result<(), String>> = files
            .par_iter()
            .map(|path| {
                let (src_w, src_h, rgb, _meta) = decode_to_linear_rgb(path)?;
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("export");
                execute_multi_target_for_image(
                    stem,
                    src_w,
                    src_h,
                    &rgb,
                    &group,
                    &args.output,
                    &cancel,
                )
                .map(|_| ())
                .map_err(|e| format!("multi-target {}: {e}", path.display()))
            })
            .collect();
        let mut processed = 0_usize;
        for res in results {
            res?;
            processed += 1;
        }
        return Ok(processed);
    }

    let results: Vec<Result<(), String>> = files
        .par_iter()
        .map(|path| {
            let (src_w, src_h, mut rgb, _meta) = decode_to_linear_rgb(path)?;

            let (dst_w, dst_h) = target_dimensions(src_w, src_h, preset.max_long_edge_px);
            if (dst_w, dst_h) != (src_w, src_h) {
                rgb = resize_rgb_bilinear(&rgb, src_w, src_h, dst_w, dst_h);
            }

            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("export");
            let file_name = format!("{stem}.{}", preset.format.extension());
            let safe_out = ExportPreset::validate_output_path(&args.output, Path::new(&file_name))
                .map_err(|e| format!("output path error: {e}"))?;

            encode_and_write(&preset, &safe_out, &rgb, dst_w, dst_h, wm_root)
        })
        .collect();

    let mut processed = 0_usize;
    for res in results {
        res?;
        processed += 1;
    }
    Ok(processed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rraw_export::{write_linear_acescg_dng, LinearDngMetadata};

    #[test]
    fn batch_exports_dng_folder_with_client_preset_and_watermark(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let base = std::env::temp_dir().join(format!("rraw_cli_batch_test_{}", std::process::id()));
        let in_dir = base.join("in");
        let out_dir = base.join("out");
        std::fs::create_dir_all(&in_dir)?;

        let w = 32_usize;
        let h = 32_usize;
        let rgb = vec![0.4_f32; w * h * 3];
        let dng_path = in_dir.join("sample_01.dng");
        write_linear_acescg_dng(&dng_path, w, h, &rgb, &LinearDngMetadata::default())?;

        let args = BatchArgs {
            input: in_dir,
            output: out_dir.clone(),
            preset: "client".to_owned(),
            group: None,
            watermark_text: Some("RRAW".to_owned()),
            watermark_image: None,
            watermark_root: None,
            recursive: false,
        };

        let count = run_batch(&args)?;
        assert_eq!(count, 1);
        let exported = out_dir.join("sample_01.jpg");
        assert!(exported.exists());
        assert!(std::fs::metadata(&exported)?.len() > 100);

        let _ = std::fs::remove_dir_all(&base);
        Ok(())
    }

    #[test]
    fn batch_rejects_unknown_preset() {
        let args = BatchArgs {
            input: PathBuf::from("."),
            output: PathBuf::from("."),
            preset: "nonexistent".to_owned(),
            group: None,
            watermark_text: None,
            watermark_image: None,
            watermark_root: None,
            recursive: false,
        };
        assert!(run_batch(&args).is_err());
    }

    #[test]
    fn contact_sheet_cli_writes_pdf_from_dng_folder() -> Result<(), Box<dyn std::error::Error>> {
        let base = std::env::temp_dir().join(format!("rraw_cli_cs_test_{}", std::process::id()));
        let in_dir = base.join("in");
        let pdf_path = base.join("sheet.pdf");
        std::fs::create_dir_all(&in_dir)?;

        let rgb = vec![0.4_f32; 16 * 16 * 3];
        write_linear_acescg_dng(
            &in_dir.join("img_01.dng"),
            16,
            16,
            &rgb,
            &LinearDngMetadata::default(),
        )?;

        let count = run_contact_sheet(&in_dir, &pdf_path, 3, 4, Some("CLI Test"), None)?;
        assert_eq!(count, 1);
        let bytes = std::fs::read(&pdf_path)?;
        assert!(bytes.starts_with(b"%PDF-1.4\n"));

        let _ = std::fs::remove_dir_all(&base);
        Ok(())
    }
}
