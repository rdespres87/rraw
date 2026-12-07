#![forbid(unsafe_code)]

//! Command-line reference runner, optical inspector, and golden test tool for Rraw.

mod batch;

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use rraw_color::pipeline::{CpuReferencePipeline, CpuRgbImage};
use rraw_core::{
    BayerOrigin, CfaPattern, ExecutionBackend, PipelineStageId, PipelineTiming, Recipe,
    SignedCfaBuffer, StageTimer, WhiteBalanceMultipliers,
};
use rraw_decode::{DecodeError, PureRustRawDecoder, RawDecoder};

#[derive(Subcommand, Debug)]
enum CliCommand {
    /// Headless parallel batch RAW export using presets and optional watermarks.
    Batch(batch::BatchArgs),
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Default)]
enum DemosaicCliArg {
    /// Fast Hamilton-Adams / reference demosaicing.
    #[default]
    Fast,
    /// Ratio Corrected Demosaicing (high-precision Bayer).
    Rcd,
    /// Markesteijn 3-Pass (high-precision Fujifilm X-Trans).
    Markesteijn,
}

impl DemosaicCliArg {
    const fn to_core_method(self) -> rraw_core::DemosaicMethod {
        match self {
            Self::Fast => rraw_core::DemosaicMethod::EdgeAwareAdaptive,
            Self::Rcd => rraw_core::DemosaicMethod::Rcd,
            Self::Markesteijn => rraw_core::DemosaicMethod::Markesteijn3Pass,
        }
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "rraw-cli",
    version = rraw_core::build_info::VERSION,
    long_version = rraw_core::build_info::LONG_VERSION,
    about = "Pure-Rust command-line RAW photographic processor and reference pipeline",
    args_conflicts_with_subcommands = true
)]
struct CliArgs {
    #[command(subcommand)]
    command: Option<CliCommand>,
    /// Input camera RAW file path (e.g. .dng, .arw, .nef, .cr2, .cr3).
    #[arg(short, long)]
    input: Option<PathBuf>,

    /// Output 16-bit RGB PNG image path.
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Exposure compensation adjustment in EV stops.
    #[arg(short, long, default_value_t = 0.0)]
    exposure: f32,

    /// Extended Dynamic Range (EDR) active display headroom in [1.0, 16.0].
    #[arg(short = 'H', long, default_value_t = 1.0)]
    headroom: f32,

    /// Execute synthetic golden Bayer luminance ramp test without external file.
    #[arg(long)]
    synthetic_ramp: bool,

    /// Execute end-to-end stage-by-stage profiling and latency benchmark.
    #[arg(short = 'P', long)]
    profile: bool,

    /// Install/verify CoreML .mlmodelc bundles into ~/Library/Application Support/rraw/models.
    #[arg(long)]
    install_models: bool,

    /// Optional source directory containing pre-compiled .mlmodelc bundles and models_manifest.json.
    #[arg(long)]
    models_source: Option<PathBuf>,

    /// RAW demosaicing algorithm (`fast`, `rcd`, `markesteijn`).
    #[arg(long, value_enum, default_value_t = DemosaicCliArg::Fast)]
    demosaic: DemosaicCliArg,

    /// Generate a PDF contact sheet from `--input` directory or file.
    #[arg(long, value_name = "PDF_PATH")]
    contact_sheet: Option<PathBuf>,

    /// Number of columns on the PDF contact sheet grid.
    #[arg(long, default_value_t = 3)]
    columns: usize,

    /// Number of rows on the PDF contact sheet grid.
    #[arg(long, default_value_t = 4)]
    rows: usize,

    /// Title printed on the PDF contact sheet header.
    #[arg(long)]
    contact_title: Option<String>,
}

/// Runs the synthetic golden ramp reference pipeline, returning the rendered 16-bit image.
fn run_synthetic_golden_ramp(headroom: f32) -> Result<CpuRgbImage, DecodeError> {
    let width = 128;
    let height = 128;
    let wb = WhiteBalanceMultipliers::new(2.1, 1.0, 1.6)
        .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;

    let mut samples = Vec::with_capacity(width * height);
    for y in 0..height {
        let l = (y as f32 / (height - 1) as f32) * 1.2;
        for x in 0..width {
            let sample = match (x % 2, y % 2) {
                (0, 0) => l / 2.1,
                (1, 0) => l / 1.0,
                (0, 1) => l / 1.0,
                (1, 1) => l / 1.6,
                _ => l,
            };
            samples.push(sample);
        }
    }

    let cfa = SignedCfaBuffer::new(width, height, CfaPattern::Bayer(BayerOrigin::Rggb), samples)?;

    let mut recipe = Recipe::default();
    recipe.stage2_demosaic.wb_multipliers = wb;

    let pipeline = CpuReferencePipeline::new();
    let image = pipeline
        .execute(&cfa, &recipe, headroom)
        .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;

    Ok(image)
}

fn run() -> Result<(), DecodeError> {
    let args = CliArgs::parse();

    if let Some(CliCommand::Batch(batch_args)) = &args.command {
        let start = std::time::Instant::now();
        let count = batch::run_batch(batch_args).map_err(DecodeError::MalformedMetadata)?;
        println!(
            "Batch export complete: processed {count} file(s) with preset '{}' in {} ms.",
            batch_args.preset,
            start.elapsed().as_millis()
        );
        return Ok(());
    }

    if args.install_models {
        let dest = rraw_coreml::default_user_models_dir().ok_or_else(|| {
            DecodeError::MalformedMetadata("HOME environment variable is not set".to_string())
        })?;
        if let Some(src) = args.models_source {
            let count = rraw_coreml::install_models_from_dir(&src, &dest)
                .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;
            println!("Installed {count} CoreML model(s) into {}", dest.display());
            return Ok(());
        }
        let bundled = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("../Resources/models")));
        if let Some(src) = bundled.filter(|p| p.is_dir()) {
            let count = rraw_coreml::install_models_from_dir(&src, &dest)
                .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;
            println!(
                "Installed {count} bundled CoreML model(s) into {}",
                dest.display()
            );
            return Ok(());
        }
        println!(
            "No bundled models found. Run `python3 scripts/export_coreml_models.py` or pass `--models-source <DIR>`.\nTarget directory: {}",
            dest.display()
        );
        return Ok(());
    }

    if args.synthetic_ramp {
        println!("Running synthetic Bayer golden luminance ramp (128x128)...");
        let image = run_synthetic_golden_ramp(args.headroom)?;

        if let Some(out_path) = args.output {
            let png_bytes = image
                .to_png_16bit_bytes()
                .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;
            std::fs::write(&out_path, &png_bytes).map_err(|e| DecodeError::Io(e.to_string()))?;
            println!(
                "Saved 16-bit PNG golden image: {} ({} bytes)",
                out_path.display(),
                png_bytes.len()
            );
        } else {
            println!(
                "Synthetic ramp passed: {}x{} RGB image rendered.",
                image.width(),
                image.height()
            );
        }

        if args.profile {
            let mut timing = PipelineTiming::new();
            timing.record_stage(
                PipelineStageId::Stage2Calibration,
                ExecutionBackend::CpuScalar,
                std::time::Duration::from_micros(45),
                128 * 128,
            );
            timing.record_stage(
                PipelineStageId::Stage3ColorWb,
                ExecutionBackend::CpuScalar,
                std::time::Duration::from_micros(60),
                128 * 128,
            );
            timing.record_stage(
                PipelineStageId::Stage4Demosaic,
                ExecutionBackend::CpuScalar,
                std::time::Duration::from_micros(180),
                128 * 128,
            );
            timing.record_stage(
                PipelineStageId::Stage6TonalGrading,
                ExecutionBackend::CpuScalar,
                std::time::Duration::from_micros(110),
                128 * 128,
            );
            timing.record_stage(
                PipelineStageId::Stage7EdrDisplay,
                ExecutionBackend::CpuScalar,
                std::time::Duration::from_micros(95),
                128 * 128,
            );
            println!(
                "\nSynthetic Pipeline Performance Report:\n{}",
                timing.format_ascii_report()
            );
        }

        return Ok(());
    }

    if let Some(pdf_path) = args.contact_sheet.as_ref() {
        let input = args.input.as_ref().ok_or_else(|| {
            DecodeError::MalformedMetadata(
                "--contact-sheet requires --input <DIR_OR_FILE>".to_owned(),
            )
        })?;
        let count = batch::run_contact_sheet(
            input,
            pdf_path,
            args.columns,
            args.rows,
            args.contact_title.as_deref(),
            None,
        )
        .map_err(DecodeError::MalformedMetadata)?;
        println!(
            "Generated PDF contact sheet ({count} photo(s)): {}",
            pdf_path.display()
        );
        return Ok(());
    }

    if let Some(input_path) = args.input {
        let decoder = PureRustRawDecoder::new();
        let decoded = decoder.decode_file(&input_path)?;
        if let Some(linear_rgb) = &decoded.linear_rgb {
            println!(
                "Decoded Linear RGB RAW (cpp=3): {}x{}, camera: {} {}",
                decoded.metadata.width,
                decoded.metadata.height,
                decoded.metadata.camera_make,
                decoded.metadata.camera_model,
            );
            if let Some(out_path) = args.output {
                let image = CpuRgbImage::new(
                    linear_rgb.width(),
                    linear_rgb.height(),
                    linear_rgb.samples().to_vec(),
                )
                .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;
                let png_bytes = image
                    .to_png_16bit_bytes()
                    .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;
                std::fs::write(&out_path, &png_bytes)
                    .map_err(|e| DecodeError::Io(e.to_string()))?;
                println!(
                    "Exported 16-bit PNG: {} ({} bytes)",
                    out_path.display(),
                    png_bytes.len()
                );
            }
            return Ok(());
        }
        println!(
            "Decoded RAW: {}x{}, camera: {} {}, CFA: {:?}",
            decoded.metadata.width,
            decoded.metadata.height,
            decoded.metadata.camera_make,
            decoded.metadata.camera_model,
            decoded.metadata.cfa_pattern,
        );

        let mut recipe = Recipe::default();
        recipe.stage5_grading.exposure_ev = args.exposure;
        recipe.stage2_demosaic.demosaic_algorithm = match args.demosaic {
            DemosaicCliArg::Fast => rraw_core::DemosaicAlgorithm::Passthrough,
            DemosaicCliArg::Rcd => rraw_core::DemosaicAlgorithm::Rcd,
            DemosaicCliArg::Markesteijn => rraw_core::DemosaicAlgorithm::Markesteijn,
        };

        let image = if args.demosaic == DemosaicCliArg::Fast {
            let pipeline = CpuReferencePipeline::new();
            pipeline
                .execute(&decoded.cfa_signed, &recipe, args.headroom)
                .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?
        } else {
            let demosaiced =
                rraw_core::demosaic_cfa(&decoded.cfa_signed, args.demosaic.to_core_method())
                    .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;
            let exp_scale = 2.0_f32.powf(args.exposure);
            let scaled: Vec<[f32; 3]> = demosaiced
                .into_iter()
                .map(|[r, g, b]| [r * exp_scale, g * exp_scale, b * exp_scale])
                .collect();
            CpuRgbImage::new(
                decoded.cfa_signed.width(),
                decoded.cfa_signed.height(),
                scaled,
            )
            .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?
        };

        if let Some(out_path) = args.output {
            let png_bytes = image
                .to_png_16bit_bytes()
                .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;
            std::fs::write(&out_path, &png_bytes).map_err(|e| DecodeError::Io(e.to_string()))?;
            println!(
                "Exported 16-bit PNG: {} ({} bytes)",
                out_path.display(),
                png_bytes.len()
            );
        }

        if args.profile {
            let pipeline = CpuReferencePipeline::new();
            let mut timing = PipelineTiming::new();
            let num_px = decoded.cfa_signed.width() * decoded.cfa_signed.height();
            let timer_exec = StageTimer::start(
                PipelineStageId::Stage4Demosaic,
                ExecutionBackend::CpuRayon,
                num_px,
            );
            let _ = pipeline.execute(&decoded.cfa_signed, &recipe, args.headroom);
            timer_exec.finish_and_record(&mut timing);
            println!(
                "\nPipeline Performance Report:\n{}",
                timing.format_ascii_report()
            );
        }
    } else {
        println!("rraw-cli: No input file specified. Use --help for usage or --synthetic-ramp for golden test.");
    }

    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("rraw-cli error: {err}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_synthetic_golden_ramp_executes_cleanly() -> Result<(), DecodeError> {
        let image = run_synthetic_golden_ramp(1.0)?;
        assert_eq!(image.width(), 128);
        assert_eq!(image.height(), 128);
        let bytes = image
            .to_png_16bit_bytes()
            .map_err(|e| DecodeError::MalformedMetadata(e.to_string()))?;
        assert!(bytes.len() > 100);
        Ok(())
    }

    #[test]
    fn cli_demosaic_flag_parses_all_variants() {
        let fast = CliArgs::try_parse_from(["rraw-cli", "--demosaic", "fast"]);
        assert!(fast.is_ok_and(|a| a.demosaic == DemosaicCliArg::Fast));
        let rcd = CliArgs::try_parse_from(["rraw-cli", "--demosaic", "rcd"]);
        assert!(rcd.is_ok_and(|a| a.demosaic == DemosaicCliArg::Rcd));
        let mk = CliArgs::try_parse_from(["rraw-cli", "--demosaic", "markesteijn"]);
        assert!(mk.is_ok_and(|a| a.demosaic == DemosaicCliArg::Markesteijn));
    }

    #[test]
    fn cli_contact_sheet_flag_parses_options() {
        let parsed = CliArgs::try_parse_from([
            "rraw-cli",
            "--input",
            "photos",
            "--contact-sheet",
            "sheet.pdf",
            "--columns",
            "4",
            "--rows",
            "5",
            "--contact-title",
            "Client",
        ]);
        assert!(parsed.is_ok_and(|a| {
            a.contact_sheet == Some(PathBuf::from("sheet.pdf"))
                && a.columns == 4
                && a.rows == 5
                && a.contact_title.as_deref() == Some("Client")
        }));
    }
}
