struct SpotUniforms {
    width: u32,
    height: u32,
    spot_count: u32,
    _pad: u32,
};

struct GpuSpotPatch {
    target_u: f32,
    target_v: f32,
    source_u: f32,
    source_v: f32,
    radius: f32,
    feather: f32,
    mode: u32,
    _pad: u32,
};

@group(0) @binding(0) var<storage, read> input_rgb: array<f32>;
@group(0) @binding(1) var<storage, read_write> output_rgb: array<f32>;
@group(0) @binding(2) var<uniform> params: SpotUniforms;
@group(0) @binding(3) var<storage, read> spots: array<GpuSpotPatch>;

fn sample_bilinear(uv: vec2<f32>) -> vec3<f32> {
    let uv_c = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let fx = clamp(uv_c.x * f32(params.width) - 0.5, 0.0, f32(params.width - 1u));
    let fy = clamp(uv_c.y * f32(params.height) - 0.5, 0.0, f32(params.height - 1u));

    let x0 = u32(floor(fx));
    let y0 = u32(floor(fy));
    let x1 = min(x0 + 1u, params.width - 1u);
    let y1 = min(y0 + 1u, params.height - 1u);

    let sx = fx - f32(x0);
    let sy = fy - f32(y0);

    let i00 = (y0 * params.width + x0) * 3u;
    let i10 = (y0 * params.width + x1) * 3u;
    let i01 = (y1 * params.width + x0) * 3u;
    let i11 = (y1 * params.width + x1) * 3u;

    let c00 = vec3<f32>(input_rgb[i00], input_rgb[i00 + 1u], input_rgb[i00 + 2u]);
    let c10 = vec3<f32>(input_rgb[i10], input_rgb[i10 + 1u], input_rgb[i10 + 2u]);
    let c01 = vec3<f32>(input_rgb[i01], input_rgb[i01 + 1u], input_rgb[i01 + 2u]);
    let c11 = vec3<f32>(input_rgb[i11], input_rgb[i11 + 1u], input_rgb[i11 + 2u]);

    let top = mix(c00, c10, sx);
    let bot = mix(c01, c11, sx);
    return mix(top, bot, sy);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) {
        return;
    }

    let idx = (gid.y * params.width + gid.x) * 3u;
    var color = vec3<f32>(input_rgb[idx], input_rgb[idx + 1u], input_rgb[idx + 2u]);

    let u = (f32(gid.x) + 0.5) / f32(params.width);
    let v = (f32(gid.y) + 0.5) / f32(params.height);
    let aspect = f32(params.width) / max(f32(params.height), 1.0);

    let count = min(params.spot_count, 64u);
    for (var i = 0u; i < count; i++) {
        let s = spots[i];

        let dx = (u - s.target_u) * aspect;
        let dy = v - s.target_v;
        let dist = sqrt(dx * dx + dy * dy);

        if (dist < s.radius && s.radius > 1e-5) {
            let r_inner = s.radius * (1.0 - clamp(s.feather, 0.0, 1.0));
            var w: f32;
            if (dist <= r_inner) {
                w = 1.0;
            } else {
                let t = clamp((s.radius - dist) / max(s.radius - r_inner, 1e-5), 0.0, 1.0);
                w = t * t * (3.0 - 2.0 * t);
            }

            let src_uv = clamp(vec2<f32>(s.source_u + (u - s.target_u), s.source_v + (v - s.target_v)), vec2<f32>(0.0), vec2<f32>(1.0));
            let src_rgb = sample_bilinear(src_uv);

            if (s.mode == 1u) {
                color = mix(color, src_rgb, w);
            } else if (s.mode == 2u) {
                let r_ring = min(s.radius * 1.25, 0.49);
                var fill = vec3<f32>(0.0);
                var wsum = 0.0;
                for (var k = 0u; k < 16u; k++) {
                    let ang = f32(k) * 0.39269908169872414;
                    let rx = cos(ang) * r_ring;
                    let ry = sin(ang) * r_ring;
                    let ring_uv = clamp(vec2<f32>(s.target_u + rx / aspect, s.target_v + ry), vec2<f32>(0.0), vec2<f32>(1.0));
                    let d = max(length(vec2<f32>(dx - rx, dy - ry)), 1e-5);
                    let iw = 1.0 / (d * d);
                    wsum += iw;
                    fill += sample_bilinear(ring_uv) * iw;
                }
                if (wsum > 1e-8) {
                    fill /= wsum;
                }
                var w_cos = w;
                if (dist > r_inner) {
                    let t_cos = clamp((dist - r_inner) / max(s.radius - r_inner, 1e-5), 0.0, 1.0);
                    let c = cos(t_cos * 1.5707963267948966);
                    w_cos = c * c;
                }
                color = mix(color, fill, w_cos);
            } else {
                let r_ring = min(s.radius * 1.15, 0.49);
                var tgt_sum = vec3<f32>(0.0);
                var src_sum = vec3<f32>(0.0);
                for (var k = 0u; k < 8u; k++) {
                    let ang = f32(k) * 0.7853981633974483;
                    let rdx = cos(ang) * r_ring / aspect;
                    let rdy = sin(ang) * r_ring;
                    let tgt_uv = clamp(vec2<f32>(s.target_u + rdx, s.target_v + rdy), vec2<f32>(0.0), vec2<f32>(1.0));
                    let src_uv_r = clamp(vec2<f32>(s.source_u + rdx, s.source_v + rdy), vec2<f32>(0.0), vec2<f32>(1.0));
                    tgt_sum += sample_bilinear(tgt_uv);
                    src_sum += sample_bilinear(src_uv_r);
                }
                let tgt_mean = tgt_sum * (1.0 / 8.0);
                let src_mean = src_sum * (1.0 / 8.0);
                let gain = clamp(tgt_mean / max(src_mean, vec3<f32>(1e-4)), vec3<f32>(0.25), vec3<f32>(4.0));
                color = mix(color, src_rgb * gain, w);
            }
        }
    }

    let out = max(color, vec3<f32>(0.0));
    output_rgb[idx] = out.r;
    output_rgb[idx + 1u] = out.g;
    output_rgb[idx + 2u] = out.b;
}
