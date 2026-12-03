struct PanoTileUniforms {
    canvas_width: u32,
    canvas_height: u32,
    tile_width: u32,
    tile_height: u32,
    feather_px: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
    inv_h_row0: vec4<f32>,
    inv_h_row1: vec4<f32>,
    inv_h_row2: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: PanoTileUniforms;
@group(0) @binding(1) var<storage, read> tile_pixels: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> accum_canvas: array<vec4<f32>>;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.canvas_width || gid.y >= params.canvas_height) {
        return;
    }
    let px = f32(gid.x);
    let py = f32(gid.y);
    let w_h = params.inv_h_row2.x * px + params.inv_h_row2.y * py + params.inv_h_row2.z;
    if (abs(w_h) < 1e-6) {
        return;
    }
    let tx = (params.inv_h_row0.x * px + params.inv_h_row0.y * py + params.inv_h_row0.z) / w_h;
    let ty = (params.inv_h_row1.x * px + params.inv_h_row1.y * py + params.inv_h_row1.z) / w_h;
    let max_tx = f32(params.tile_width - 1u);
    let max_ty = f32(params.tile_height - 1u);
    if (tx < 0.0 || tx > max_tx || ty < 0.0 || ty > max_ty) {
        return;
    }
    let cx = min(floor(tx), max_tx);
    let cy = min(floor(ty), max_ty);
    let fx = tx - cx;
    let fy = ty - cy;
    let x0 = u32(cx);
    let y0 = u32(cy);
    let x1 = min(x0 + 1u, params.tile_width - 1u);
    let y1 = min(y0 + 1u, params.tile_height - 1u);
    let tw = params.tile_width;
    let p00 = tile_pixels[y0 * tw + x0].xyz;
    let p10 = tile_pixels[y0 * tw + x1].xyz;
    let p01 = tile_pixels[y1 * tw + x0].xyz;
    let p11 = tile_pixels[y1 * tw + x1].xyz;
    let rgb = mix(mix(p00, p10, fx), mix(p01, p11, fx), fy);
    let d = min(min(tx, max_tx - tx), min(ty, max_ty - ty));
    let weight = clamp(d / max(params.feather_px, 1.0), 0.01, 1.0);
    let idx = gid.y * params.canvas_width + gid.x;
    accum_canvas[idx] = accum_canvas[idx] + vec4<f32>(rgb * weight, weight);
}
