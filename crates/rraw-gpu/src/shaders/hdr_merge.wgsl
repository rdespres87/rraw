struct HdrMergeUniforms {
    width: u32,
    height: u32,
    frame_count: u32,
    ref_idx: u32,
    ghost_threshold: f32,
    min_ev: f32,
    max_ev: f32,
    _pad: f32,
    ev_offsets: array<vec4<f32>, 8>,
}

@group(0) @binding(0) var<uniform> params: HdrMergeUniforms;
@group(0) @binding(1) var<storage, read> input_frames: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> output_hdr: array<vec4<f32>>;

fn luma_acescg(c: vec3<f32>) -> f32 {
    return 0.2722287 * c.x + 0.6740818 * c.y + 0.0536895 * c.z;
}

fn sample_bilinear(frame_idx: u32, fx: f32, fy: f32) -> vec3<f32> {
    let max_x = f32(params.width - 1u);
    let max_y = f32(params.height - 1u);
    let cx = clamp(fx, 0.0, max_x);
    let cy = clamp(fy, 0.0, max_y);
    let x0 = floor(cx);
    let y0 = floor(cy);
    let x1 = min(x0 + 1.0, max_x);
    let y1 = min(y0 + 1.0, max_y);
    let tx = cx - x0;
    let ty = cy - y0;
    let base = frame_idx * params.width * params.height;
    let i00 = base + (u32(y0) * params.width + u32(x0));
    let i10 = base + (u32(y0) * params.width + u32(x1));
    let i01 = base + (u32(y1) * params.width + u32(x0));
    let i11 = base + (u32(y1) * params.width + u32(x1));
    let top = mix(input_frames[i00].xyz, input_frames[i10].xyz, tx);
    let bot = mix(input_frames[i01].xyz, input_frames[i11].xyz, tx);
    return mix(top, bot, ty);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }
    let ref_ev = params.ev_offsets[params.ref_idx].x;
    let ref_raw = sample_bilinear(params.ref_idx, f32(gid.x), f32(gid.y));
    let ref_raw_luma = luma_acescg(ref_raw);
    let ref_norm_luma = ref_raw_luma * exp2(-ref_ev);
    var acc = vec3<f32>(0.0);
    var total_w = 0.0;
    for (var i = 0u; i < params.frame_count; i = i + 1u) {
        let ev = params.ev_offsets[i].x;
        let sx = params.ev_offsets[i].y;
        let sy = params.ev_offsets[i].z;
        let raw = sample_bilinear(i, f32(gid.x) + sx, f32(gid.y) + sy);
        let raw_luma = luma_acescg(raw);
        let scale = exp2(-ev);
        let norm_luma = raw_luma * scale;
        var w = exp(-pow((clamp(raw_luma, 0.0, 2.0) - 0.5) / 0.42, 2.0));
        if (raw_luma > 0.96 && abs(ev - params.min_ev) > 1e-5) {
            w = w * 1e-5;
        }
        if (raw_luma < 0.01 && abs(ev - params.max_ev) > 1e-5) {
            w = w * 0.05;
        }
        if (i != params.ref_idx && ref_raw_luma > 0.02 && ref_raw_luma < 0.92 && raw_luma < 0.92) {
            let rel = abs(norm_luma - ref_norm_luma) / max(ref_norm_luma, 0.02);
            let lo = params.ghost_threshold * 0.75;
            let hi = params.ghost_threshold * 1.5;
            if (rel > lo) {
                let t = clamp((rel - lo) / max(hi - lo, 1e-5), 0.0, 1.0);
                let blend_t = t * t * (3.0 - 2.0 * t);
                w = w * (1.0 - blend_t);
            }
        }
        acc += raw * scale * w;
        total_w += w;
    }
    let idx = gid.y * params.width + gid.x;
    if (total_w > 1e-8) {
        output_hdr[idx] = vec4<f32>(acc / total_w, 1.0);
    } else {
        output_hdr[idx] = vec4<f32>(ref_raw * exp2(-ref_ev), 1.0);
    }
}
