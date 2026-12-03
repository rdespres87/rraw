use glam::Vec3;
use rraw_color::{
    delta_e_00_acescg, merge_hdr_brackets, stitch_panorama_tiles, HdrBracketFrame, HdrMergeConfig,
    PanoStitchConfig, PanoTile,
};
use rraw_gpu::{GpuContext, HdrMergePipeline, PanoStitchPipeline};

#[test]
fn gpu_hdr_merge_and_pano_stitch_match_cpu_reference() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let w = 16;
    let h = 16;

    let mut base = vec![0.0_f32; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 3;
            base[idx] = if x < w / 2 { 0.22 } else { 2.0 };
            base[idx + 1] = if x < w / 2 { 0.24 } else { 1.8 };
            base[idx + 2] = if x < w / 2 { 0.19 } else { 1.6 };
        }
    }

    let evs = [-2.0_f32, 0.0, 2.0];
    let buffers: Vec<(f32, Vec<f32>)> = evs
        .iter()
        .map(|&ev| {
            let scale = 2.0_f32.powf(ev);
            let f = base.iter().map(|&v| (v * scale).clamp(0.0, 1.0)).collect();
            (ev, f)
        })
        .collect();
    let frames: Vec<HdrBracketFrame<'_>> = buffers
        .iter()
        .map(|(ev, buf)| HdrBracketFrame {
            width: w,
            height: h,
            ev_offset: *ev,
            acescg_rgb: buf,
        })
        .collect();

    let cpu_hdr = merge_hdr_brackets(&frames, &HdrMergeConfig::default())?;
    let gpu_hdr_pipe = HdrMergePipeline::new(&ctx)?;
    let gpu_hdr = gpu_hdr_pipe.merge_frames(&ctx, &frames, &HdrMergeConfig::default())?;

    for p in 0..(w * h) {
        let i = p * 3;
        let c = Vec3::new(
            cpu_hdr.acescg_rgb[i],
            cpu_hdr.acescg_rgb[i + 1],
            cpu_hdr.acescg_rgb[i + 2],
        );
        let g = Vec3::new(
            gpu_hdr.acescg_rgb[i],
            gpu_hdr.acescg_rgb[i + 1],
            gpu_hdr.acescg_rgb[i + 2],
        );
        let de = delta_e_00_acescg(g, c);
        assert!(de < 0.1, "HDR CPU/GPU deltaE = {de} at pixel {p}");
    }

    let tile_rgb = vec![0.3_f32; 12 * 12 * 3];
    let offsets = [(0.0_f32, 0.0_f32), (8.0, 0.0), (0.0, 8.0), (8.0, 8.0)];
    let tiles: Vec<PanoTile<'_>> = offsets
        .iter()
        .map(|&(ox, oy)| PanoTile {
            width: 12,
            height: 12,
            acescg_rgb: &tile_rgb,
            homography_to_canvas: [1.0, 0.0, ox, 0.0, 1.0, oy, 0.0, 0.0, 1.0],
        })
        .collect();
    let pano_cfg = PanoStitchConfig {
        canvas_width: 20,
        canvas_height: 20,
        feather_px: 3.0,
    };

    let cpu_pano = stitch_panorama_tiles(&tiles, &pano_cfg)?;
    let gpu_pano_pipe = PanoStitchPipeline::new(&ctx)?;
    let gpu_pano = gpu_pano_pipe.stitch_tiles(&ctx, &tiles, &pano_cfg)?;

    for p in 0..(20 * 20) {
        let i = p * 3;
        let c = Vec3::new(cpu_pano[i], cpu_pano[i + 1], cpu_pano[i + 2]);
        let g = Vec3::new(gpu_pano[i], gpu_pano[i + 1], gpu_pano[i + 2]);
        let de = delta_e_00_acescg(g, c);
        assert!(de < 0.1, "Pano CPU/GPU deltaE = {de} at pixel {p}");
    }

    Ok(())
}
