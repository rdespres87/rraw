#![forbid(unsafe_code)]

//! Pure-Rust normalized `[0.0, 1.0]²` polygon lasso evaluation and rasterization.

/// Returns `true` if point `(u, v)` is inside the closed polygon using ray-casting.
#[must_use]
pub fn point_in_polygon(points: &[[f32; 2]], u: f32, v: f32) -> bool {
    if points.len() < 3 {
        return false;
    }
    let mut inside = false;
    let n = points.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let (x1, y1) = (points[i][0], points[i][1]);
        let (x2, y2) = (points[j][0], points[j][1]);
        if (y1 > v) != (y2 > v) {
            let t = (v - y1) / (y2 - y1);
            let x = x1 + t * (x2 - x1);
            if u < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Returns the minimum Euclidean distance from `(u, v)` to any closed polygon edge.
#[must_use]
pub fn distance_to_polygon_edge(points: &[[f32; 2]], u: f32, v: f32) -> f32 {
    if points.len() < 2 {
        return 1.0;
    }
    let n = points.len();
    let mut min_d_sq = f32::MAX;
    for i in 0..n {
        let j = (i + 1) % n;
        let (ax, ay) = (points[i][0], points[i][1]);
        let (bx, by) = (points[j][0], points[j][1]);
        let dx = bx - ax;
        let dy = by - ay;
        let len_sq = dx * dx + dy * dy;
        let t = if len_sq > 0.0 {
            ((u - ax) * dx + (v - ay) * dy) / len_sq
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        let px = ax + t * dx;
        let py = ay + t * dy;
        let ddx = u - px;
        let ddy = v - py;
        let d_sq = ddx * ddx + ddy * ddy;
        if d_sq < min_d_sq {
            min_d_sq = d_sq;
        }
    }
    min_d_sq.sqrt()
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = (edge1 - edge0).max(1e-6);
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Samples the feathered lasso mask weight at `(u, v)` in `[0.0, 1.0]²`.
#[must_use]
pub fn sample_lasso_polygon(
    points: &[[f32; 2]],
    u: f32,
    v: f32,
    feather: f32,
    invert: bool,
) -> f32 {
    if points.len() < 3 {
        return if invert { 1.0 } else { 0.0 };
    }
    let dist = distance_to_polygon_edge(points, u, v);
    let inside = point_in_polygon(points, u, v);
    let signed = if inside { dist } else { -dist };
    let f = feather.clamp(0.005, 0.5) * 0.15;
    let val = smoothstep(-f, f, signed);
    if invert {
        (1.0 - val).clamp(0.0, 1.0)
    } else {
        val.clamp(0.0, 1.0)
    }
}

/// Rasterizes a closed lasso polygon into a `width x height` buffer of `[0.0, 1.0]` weights.
#[must_use]
pub fn rasterize_lasso_polygon(
    points: &[[f32; 2]],
    width: usize,
    height: usize,
    feather: f32,
    invert: bool,
) -> Vec<f32> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let outside_val = if invert { 1.0 } else { 0.0 };
    let mut out = vec![outside_val; width.saturating_mul(height)];
    let n = points.len();
    if n < 3 {
        return out;
    }

    let f = feather.clamp(0.005, 0.5) * 0.15;
    let f_sq = f * f;
    let inv_w = 1.0 / (width as f32);
    let inv_h = 1.0 / (height as f32);

    let (mut min_x, mut max_x, mut min_y, mut max_y) = (
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
    );
    for p in points {
        if !p[0].is_finite() || !p[1].is_finite() {
            return out;
        }
        min_x = min_x.min(p[0]);
        max_x = max_x.max(p[0]);
        min_y = min_y.min(p[1]);
        max_y = max_y.max(p[1]);
    }
    if !min_x.is_finite() || !max_x.is_finite() || !min_y.is_finite() || !max_y.is_finite() {
        return out;
    }

    let x_start = (((min_x - f) * width as f32) - 0.5).floor().max(0.0) as usize;
    let x_end =
        ((((max_x + f) * width as f32) - 0.5).ceil() + 1.0).clamp(0.0, width as f32) as usize;
    let y_start = (((min_y - f) * height as f32) - 0.5).floor().max(0.0) as usize;
    let y_end =
        ((((max_y + f) * height as f32) - 0.5).ceil() + 1.0).clamp(0.0, height as f32) as usize;

    for y in y_start..y_end.min(height) {
        let v = (y as f32 + 0.5) * inv_h;
        for x in x_start..x_end.min(width) {
            let u = (x as f32 + 0.5) * inv_w;
            let mut inside = false;
            let mut min_d_sq = f32::INFINITY;
            for i in 0..n {
                let j = (i + 1) % n;
                let (ax, ay) = (points[i][0], points[i][1]);
                let (bx, by) = (points[j][0], points[j][1]);
                if (ay > v) != (by > v) {
                    let t = (v - ay) / (by - ay);
                    if u < ax + t * (bx - ax) {
                        inside = !inside;
                    }
                }
                let dx = bx - ax;
                let dy = by - ay;
                let len_sq = dx * dx + dy * dy;
                let proj = if len_sq > 0.0 {
                    ((u - ax) * dx + (v - ay) * dy) / len_sq
                } else {
                    0.0
                }
                .clamp(0.0, 1.0);
                let ddx = u - (ax + proj * dx);
                let ddy = v - (ay + proj * dy);
                let d_sq = ddx * ddx + ddy * ddy;
                if d_sq < min_d_sq {
                    min_d_sq = d_sq;
                }
            }
            let val = if min_d_sq >= f_sq {
                if inside {
                    1.0
                } else {
                    0.0
                }
            } else {
                let d = min_d_sq.sqrt();
                let signed = if inside { d } else { -d };
                smoothstep(-f, f, signed)
            };
            out[y * width + x] = if invert {
                (1.0 - val).clamp(0.0, 1.0)
            } else {
                val.clamp(0.0, 1.0)
            };
        }
    }
    out
}
