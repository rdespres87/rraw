#![forbid(unsafe_code)]

//! Lock-free multi-image sensor dust detector using `rayon::par_iter`.

use rayon::prelude::*;
use rraw_core::{AiError, PhotoId, Stage0Epoch, Stage0Token};
use std::collections::VecDeque;

/// Normalized luminance frame metadata and buffer for sensor dust correlation.
#[derive(Debug, Clone)]
pub struct DustFrame {
    pub photo_id: String,
    pub camera_serial: String,
    pub aperture_f_number: f32,
    pub width: usize,
    pub height: usize,
    pub luma: Vec<f32>,
}

/// Detected persistent sensor dust spot in normalized `[0.0, 1.0]^2` sensor coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedDustSpot {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub confidence: f32,
}

/// Configuration thresholds for multi-image sensor dust detection.
#[derive(Debug, Clone, Copy)]
pub struct DustDetectorConfig {
    pub analysis_size: usize,
    pub min_frames: usize,
    pub aperture_tolerance_f_stops: f32,
    pub dark_residual_threshold: f32,
    pub min_consistency: f32,
}

impl Default for DustDetectorConfig {
    fn default() -> Self {
        Self {
            analysis_size: 128,
            min_frames: 2,
            aperture_tolerance_f_stops: 1.0,
            dark_residual_threshold: 0.04,
            min_consistency: 0.7,
        }
    }
}

/// Detects persistent sensor dust spots across a series of photos matching `target_serial`
/// and `target_aperture` using lock-free `rayon` map/collect correlation.
pub fn detect_sensor_dust_series(
    frames: &[DustFrame],
    target_serial: &str,
    target_aperture: f32,
    config: DustDetectorConfig,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Vec<DetectedDustSpot>, AiError> {
    let cancel_token = Stage0Token {
        photo_id: PhotoId(0),
        epoch: Stage0Epoch(0),
    };
    if is_cancelled() {
        return Err(AiError::Cancelled(cancel_token));
    }

    let matching: Vec<&DustFrame> = frames
        .iter()
        .filter(|f| {
            f.camera_serial == target_serial
                && (f.aperture_f_number - target_aperture).abs()
                    <= config.aperture_tolerance_f_stops
                && f.width > 0
                && f.height > 0
                && f.luma.len() == f.width * f.height
        })
        .collect();

    if matching.len() < config.min_frames.max(2) {
        return Ok(Vec::new());
    }

    let n = config.analysis_size.max(32);
    let results: Vec<Result<Vec<f32>, AiError>> = matching
        .par_iter()
        .map(|f| {
            if is_cancelled() {
                return Err(AiError::Cancelled(cancel_token));
            }
            let grid = downsample(&f.luma, f.width, f.height, n);
            Ok(compute_score_map(&grid, n, config.dark_residual_threshold))
        })
        .collect();

    let mut maps = Vec::with_capacity(results.len());
    for res in results {
        maps.push(res?);
    }

    let num_frames = maps.len();
    let mut consistency = vec![0.0_f32; n * n];
    let mut score_sum = vec![0.0_f32; n * n];
    for map in &maps {
        for i in 0..(n * n) {
            if map[i] > 0.0 {
                consistency[i] += 1.0;
                score_sum[i] += map[i];
            }
        }
    }

    Ok(extract_dust_clusters(
        &consistency,
        &score_sum,
        num_frames,
        n,
        config,
    ))
}

fn bilinear_sample(luma: &[f32], w: usize, h: usize, fx: f32, fy: f32) -> f32 {
    let x0 = fx.floor() as isize;
    let y0 = fy.floor() as isize;
    let x1 = (x0 + 1).clamp(0, w as isize - 1) as usize;
    let y1 = (y0 + 1).clamp(0, h as isize - 1) as usize;
    let x0c = x0.clamp(0, w as isize - 1) as usize;
    let y0c = y0.clamp(0, h as isize - 1) as usize;
    let tx = (fx - x0 as f32).clamp(0.0, 1.0);
    let ty = (fy - y0 as f32).clamp(0.0, 1.0);
    let top = luma[y0c * w + x0c] * (1.0 - tx) + luma[y0c * w + x1] * tx;
    let bot = luma[y1 * w + x0c] * (1.0 - tx) + luma[y1 * w + x1] * tx;
    top * (1.0 - ty) + bot * ty
}

fn downsample(luma: &[f32], w: usize, h: usize, n: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; n * n];
    for j in 0..n {
        let fy = (j as f32 + 0.5) * (h as f32 / n as f32) - 0.5;
        for i in 0..n {
            let fx = (i as f32 + 0.5) * (w as f32 / n as f32) - 0.5;
            out[j * n + i] = bilinear_sample(luma, w, h, fx, fy);
        }
    }
    out
}

fn compute_score_map(grid: &[f32], n: usize, threshold: f32) -> Vec<f32> {
    let mut scores = vec![0.0_f32; n * n];
    let margin = 9_usize;
    let unit_compass: [(isize, isize); 8] = [
        (0, -1),
        (1, -1),
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
    ];
    let ring_radii = [3_isize, 6, 9];
    for y in margin..n.saturating_sub(margin) {
        for x in margin..n.saturating_sub(margin) {
            let idx = y * n + x;
            let center = grid[idx];
            let mut c_sum = 0.0_f32;
            for dy in -1_isize..=1 {
                for dx in -1_isize..=1 {
                    let nx = (x as isize + dx).clamp(0, n as isize - 1) as usize;
                    let ny = (y as isize + dy).clamp(0, n as isize - 1) as usize;
                    c_sum += grid[ny * n + nx];
                }
            }
            let center_mean = c_sum / 9.0;

            let mut best_res = 0.0_f32;
            for &r in &ring_radii {
                let diag = ((r as f32) * std::f32::consts::FRAC_1_SQRT_2).round() as isize;
                let mut ring_sum = 0.0_f32;
                let mut brighter_count = 0_usize;
                for &(ux, uy) in &unit_compass {
                    let step_x = if ux != 0 && uy != 0 {
                        ux * diag
                    } else {
                        ux * r
                    };
                    let step_y = if ux != 0 && uy != 0 {
                        uy * diag
                    } else {
                        uy * r
                    };
                    let nx = (x as isize + step_x).clamp(0, n as isize - 1) as usize;
                    let ny = (y as isize + step_y).clamp(0, n as isize - 1) as usize;
                    let nv = grid[ny * n + nx];
                    ring_sum += nv;
                    if nv > center + threshold * 0.5 {
                        brighter_count += 1;
                    }
                }
                let ring_mean = ring_sum * 0.125;
                let res = (ring_mean - center_mean).max(0.0);
                if res >= threshold && brighter_count >= 6 && res > best_res {
                    best_res = res;
                }
            }
            scores[idx] = best_res;
        }
    }
    scores
}

fn extract_dust_clusters(
    consistency: &[f32],
    score_sum: &[f32],
    num_frames: usize,
    n: usize,
    config: DustDetectorConfig,
) -> Vec<DetectedDustSpot> {
    let total = n * n;
    let nf = num_frames.max(1) as f32;
    let mut visited = vec![false; total];
    let mut spots = Vec::new();
    let offsets: [(isize, isize); 8] = [
        (-1, -1),
        (-1, 0),
        (-1, 1),
        (0, -1),
        (0, 1),
        (1, -1),
        (1, 0),
        (1, 1),
    ];

    for start in 0..total {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let cons = consistency[start];
        let ss = score_sum[start];
        if cons / nf < config.min_consistency || ss / cons.max(1.0) < config.dark_residual_threshold
        {
            continue;
        }

        let mut queue = VecDeque::new();
        queue.push_back(start);
        let mut area = 0_usize;
        let mut sum_x = 0.0_f32;
        let mut sum_y = 0.0_f32;
        let mut sum_cons = 0.0_f32;

        while let Some(idx) = queue.pop_front() {
            area += 1;
            let py = idx / n;
            let px = idx % n;
            sum_x += px as f32;
            sum_y += py as f32;
            sum_cons += consistency[idx];

            for &(dy, dx) in &offsets {
                let ny = py as isize + dy;
                let nx = px as isize + dx;
                if ny < 0 || ny >= n as isize || nx < 0 || nx >= n as isize {
                    continue;
                }
                let nidx = ny as usize * n + nx as usize;
                if visited[nidx] {
                    continue;
                }
                visited[nidx] = true;
                let nc = consistency[nidx];
                let ns = score_sum[nidx];
                if nc / nf >= config.min_consistency
                    && ns / nc.max(1.0) >= config.dark_residual_threshold
                {
                    queue.push_back(nidx);
                }
            }
        }

        let confidence = (sum_cons / (area as f32 * nf)).clamp(0.0, 1.0);
        let x = (sum_x / area as f32 + 0.5) / n as f32;
        let y = (sum_y / area as f32 + 0.5) / n as f32;
        let radius = ((area as f32 / std::f32::consts::PI).sqrt() / n as f32).clamp(0.004, 0.15);
        spots.push(DetectedDustSpot {
            x,
            y,
            radius,
            confidence,
        });
    }

    spots.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    spots
}
