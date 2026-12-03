use glam::Vec3;
use rraw_color::{
    delta_e_00_acescg, merge_hdr_brackets, stitch_panorama_tiles, HdrBracketFrame, HdrMergeConfig,
    PanoStitchConfig, PanoTile,
};

fn make_frame(w: usize, h: usize, fill: [f32; 3]) -> Vec<f32> {
    let mut out = Vec::with_capacity(w * h * 3);
    for _ in 0..(w * h) {
        out.extend_from_slice(&fill);
    }
    out
}

fn build_scene(w: usize, h: usize) -> Vec<f32> {
    let mut buf = vec![0.0_f32; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 3;
            let val = if x < w / 2 {
                [0.18, 0.20, 0.16]
            } else {
                [2.4, 2.2, 2.0]
            };
            buf[idx] = val[0];
            buf[idx + 1] = val[1];
            buf[idx + 2] = val[2];
        }
    }
    buf
}

#[test]
fn hdr_merge_3_brackets_recovers_dynamic_range_without_clipping_or_ghosting(
) -> Result<(), Box<dyn std::error::Error>> {
    let w = 24;
    let h = 24;
    let gt = build_scene(w, h);

    let evs = [-2.0_f32, 0.0, 2.0];
    let mut buffers = Vec::new();
    for ev in evs {
        let scale = 2.0_f32.powf(ev);
        let mut f = vec![0.0_f32; w * h * 3];
        for i in 0..w * h * 3 {
            f[i] = (gt[i] * scale).clamp(0.0, 1.0);
        }
        if (ev - 2.0).abs() < 1e-6 {
            for y in 2..6 {
                for x in 2..6 {
                    let idx = (y * w + x) * 3;
                    f[idx] = 0.95;
                    f[idx + 1] = 0.1;
                    f[idx + 2] = 0.1;
                }
            }
        }
        buffers.push((ev, f));
    }

    let frames: Vec<HdrBracketFrame<'_>> = buffers
        .iter()
        .map(|(ev, buf)| HdrBracketFrame {
            width: w,
            height: h,
            ev_offset: *ev,
            acescg_rgb: buf,
        })
        .collect();

    let result = merge_hdr_brackets(&frames, &HdrMergeConfig::default())?;
    assert!(result.ghost_ratio > 0.0);

    let midtone = Vec3::new(0.18, 0.20, 0.16);
    let highlight = Vec3::new(2.4, 2.2, 2.0);

    let mid_idx = (10 * w + 10) * 3;
    let mid_pixel = Vec3::new(
        result.acescg_rgb[mid_idx],
        result.acescg_rgb[mid_idx + 1],
        result.acescg_rgb[mid_idx + 2],
    );
    let de_mid = delta_e_00_acescg(mid_pixel, midtone);
    assert!(de_mid < 0.5, "midtone deltaE = {de_mid}");

    let hl_idx = (12 * w + 18) * 3;
    let hl_pixel = Vec3::new(
        result.acescg_rgb[hl_idx],
        result.acescg_rgb[hl_idx + 1],
        result.acescg_rgb[hl_idx + 2],
    );
    let de_hl = delta_e_00_acescg(hl_pixel, highlight);
    assert!(de_hl < 0.5, "highlight deltaE = {de_hl}");

    Ok(())
}

#[test]
fn panorama_4_tiles_stitches_seamlessly() -> Result<(), Box<dyn std::error::Error>> {
    let tw = 16;
    let th = 16;
    let fill = [0.25, 0.35, 0.45];
    let tile = make_frame(tw, th, fill);

    let offsets = [(0.0_f32, 0.0_f32), (12.0, 0.0), (0.0, 12.0), (12.0, 12.0)];
    let tiles: Vec<PanoTile<'_>> = offsets
        .iter()
        .map(|&(ox, oy)| PanoTile {
            width: tw,
            height: th,
            acescg_rgb: &tile,
            homography_to_canvas: [1.0, 0.0, ox, 0.0, 1.0, oy, 0.0, 0.0, 1.0],
        })
        .collect();

    let cfg = PanoStitchConfig {
        canvas_width: 28,
        canvas_height: 28,
        feather_px: 4.0,
    };

    let stitched = stitch_panorama_tiles(&tiles, &cfg)?;
    let idx = (14 * 28 + 14) * 3;
    let pixel = Vec3::new(stitched[idx], stitched[idx + 1], stitched[idx + 2]);
    let de = delta_e_00_acescg(pixel, Vec3::from_array(fill));
    assert!(de < 0.5, "overlap deltaE = {de}");

    Ok(())
}
