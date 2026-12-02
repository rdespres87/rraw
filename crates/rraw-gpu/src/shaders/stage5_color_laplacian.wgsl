struct Stage5Uniforms {
    width: u32,
    height: u32,
    mipmap_level: u32,
    effective_octaves: u32,
    local_contrast_strength: f32,
    enable_tone_curves: u32,
    enable_clut_3d: u32,
    clut_3d_strength: f32,
    enable_smart_lighting: u32,
    smart_lighting_shadow_lift: f32,
    smart_lighting_highlight_compression: f32,
    _pad_sl: f32,
    enable_color_balance: u32,
    _pad_cb0: u32,
    _pad_cb1: u32,
    _pad_cb2: u32,
    cb_slope: vec4<f32>,
    cb_offset: vec4<f32>,
    cb_power: vec4<f32>,
    hsl_bands: array<vec4<f32>, 8>,
    pt_target: vec4<f32>,
    pt_range: vec4<f32>,
    pt_shift: vec4<f32>,
    local_detail: vec4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Stage5Uniforms;
@group(0) @binding(1) var<storage, read> rgb_input: array<f32>;
@group(0) @binding(2) var<storage, read_write> rgb_output: array<f32>;
@group(0) @binding(3) var<storage, read> tone_curves_lut: array<vec4<f32>>;
@group(0) @binding(4) var clut_3d_texture: texture_3d<f32>;
@group(0) @binding(5) var clut_3d_sampler: sampler;

fn sample_pixel(x: i32, y: i32) -> vec3<f32> {
    let cx = u32(clamp(x, 0, i32(uniforms.width) - 1));
    let cy = u32(clamp(y, 0, i32(uniforms.height) - 1));
    let idx = (cy * uniforms.width + cx) * 3u;
    return vec3<f32>(rgb_input[idx], rgb_input[idx + 1u], rgb_input[idx + 2u]);
}

fn sample_lut_channel(val: f32, ch: u32) -> f32 {
    let x = clamp(val, 0.0, 1.0) * 1023.0;
    let idx = min(u32(floor(x)), 1022u);
    let frac = x - f32(idx);
    let entry0 = tone_curves_lut[idx];
    let entry1 = tone_curves_lut[idx + 1u];
    var v0: f32;
    var v1: f32;
    if (ch == 0u) {
        v0 = entry0.r;
        v1 = entry1.r;
    } else if (ch == 1u) {
        v0 = entry0.g;
        v1 = entry1.g;
    } else if (ch == 2u) {
        v0 = entry0.b;
        v1 = entry1.b;
    } else {
        v0 = entry0.a;
        v1 = entry1.a;
    }
    return v0 * (1.0 - frac) + v1 * frac;
}

fn apply_tone_curves(rgb: vec3<f32>) -> vec3<f32> {
    let r = sample_lut_channel(rgb.r, 0u);
    let g = sample_lut_channel(rgb.g, 1u);
    let b = sample_lut_channel(rgb.b, 2u);

    // AP1 ACEScg Rec.2020/AP1 luma coefficients
    let cur_luma = 0.2722287 * r + 0.6740818 * g + 0.0536895 * b;
    let target_luma = sample_lut_channel(cur_luma, 3u);
    var luma_scale = 1.0;
    if (cur_luma > 1e-6) {
        luma_scale = clamp(target_luma / cur_luma, 0.0, 4.0);
    }
    return vec3<f32>(r * luma_scale, g * luma_scale, b * luma_scale);
}

fn apply_color_balance(rgb: vec3<f32>) -> vec3<f32> {
    let x = rgb * uniforms.cb_slope.xyz + uniforms.cb_offset.xyz;
    let p = uniforms.cb_power.xyz;
    let abs_x = abs(x);
    let r = select(0.0, sign(x.r) * pow(abs_x.r, p.r), abs_x.r > 1e-7);
    let g = select(0.0, sign(x.g) * pow(abs_x.g, p.g), abs_x.g > 1e-7);
    let b = select(0.0, sign(x.b) * pow(abs_x.b, p.b), abs_x.b > 1e-7);
    return vec3<f32>(r, g, b);
}

fn apply_hsl_color(rgb_in: vec3<f32>) -> vec3<f32> {
    let rgb = max(rgb_in, vec3<f32>(0.0));
    let y = 0.2722287 * rgb.r + 0.6740818 * rgb.g + 0.0536895 * rgb.b;
    let max_c = max(rgb.r, max(rgb.g, rgb.b));
    let min_c = min(rgb.r, min(rgb.g, rgb.b));
    let delta = max_c - min_c;
    if (delta <= 1e-6) {
        return rgb;
    }

    let sat = clamp(delta / max(max_c, 1e-6), 0.0, 1.0);
    var hue_deg = 0.0;
    if (abs(rgb.r - max_c) <= 1e-7) {
        var h = (rgb.g - rgb.b) / delta;
        h = h - 6.0 * floor(h / 6.0);
        hue_deg = h * 60.0;
    } else if (abs(rgb.g - max_c) <= 1e-7) {
        hue_deg = ((rgb.b - rgb.r) / delta + 2.0) * 60.0;
    } else {
        hue_deg = ((rgb.r - rgb.g) / delta + 4.0) * 60.0;
    }

    var dh = 0.0;
    var ds = 0.0;
    var dl = 0.0;
    let pi = 3.14159265;
    for (var i = 0u; i < 8u; i = i + 1u) {
        let band = uniforms.hsl_bands[i];
        let diff = abs(hue_deg - band.w);
        let dist = min(diff, 360.0 - diff);
        let w = 0.5 * (1.0 + cos(pi * min(dist / 45.0, 1.0))) * sat;
        dh += band.x * w;
        ds += band.y * w;
        dl += band.z * w;
    }

    if (uniforms.pt_range.w > 0.5) {
        let hue_norm = hue_deg / 360.0;
        let t_hue = uniforms.pt_target.x - 360.0 * floor(uniforms.pt_target.x / 360.0);
        let target_norm = t_hue / 360.0;
        let dhue_raw = abs(hue_norm - target_norm);
        let dhue = min(dhue_raw, 1.0 - dhue_raw);
        let dsat = abs(sat - uniforms.pt_target.y);
        let dy = abs(clamp(y, 0.0, 1.0) - uniforms.pt_target.z);
        let hr = max(uniforms.pt_range.x, 0.05);
        let sr = max(uniforms.pt_range.y, 0.05);
        let lr = max(uniforms.pt_range.z, 0.05);
        let d2 = (dhue / hr) * (dhue / hr) + (dsat / sr) * (dsat / sr) + (dy / lr) * (dy / lr);
        let w_pt = exp(-3.5 * d2);
        dh += uniforms.pt_shift.x * w_pt;
        ds += uniforms.pt_shift.y * w_pt;
        dl += uniforms.pt_shift.z * w_pt;
    }

    let angle = clamp(dh, -1.0, 1.0) * 0.52359878;
    let cos_a = cos(angle);
    let sin_a = sin(angle);
    let inv_sqrt3 = 0.57735027;
    let c = rgb - vec3<f32>(y);
    let k_dot_v = (c.r + c.g + c.b) * inv_sqrt3;
    let kx = vec3<f32>(c.b - c.g, c.r - c.b, c.g - c.r) * inv_sqrt3;
    let one_minus_c = (1.0 - cos_a) * k_dot_v * inv_sqrt3;
    let rot = c * cos_a + kx * sin_a + vec3<f32>(one_minus_c);

    let sat_scale = max(1.0 + clamp(ds, -1.0, 1.0), 0.0);
    let luma_scale = exp2(clamp(dl, -1.0, 1.0));
    return max((vec3<f32>(y) + rot * sat_scale) * luma_scale, vec3<f32>(0.0));
}

fn sample_clut_3d(rgb: vec3<f32>) -> vec3<f32> {
    let dims = vec3<f32>(textureDimensions(clut_3d_texture));
    let clamped = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    // Half-texel offset for exact boundary alignment
    let uvw = (clamped * (dims - vec3<f32>(1.0)) + vec3<f32>(0.5)) / dims;
    let sampled = textureSampleLevel(clut_3d_texture, clut_3d_sampler, uvw, 0.0);
    return sampled.rgb;
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) global_id: vec3<u32>) {
    let x = global_id.x;
    let y = global_id.y;

    if (x >= uniforms.width || y >= uniforms.height) {
        return;
    }

    let ix = i32(x);
    let iy = i32(y);

    var current_rgb = sample_pixel(ix, iy);
    var base_rgb = current_rgb;
    var detail_fine = vec3<f32>(0.0);
    var detail_mid = vec3<f32>(0.0);

    let detail_enabled = uniforms.local_detail.w > 0.5;
    let loop_octaves = select(uniforms.effective_octaves, max(uniforms.effective_octaves, 5u), detail_enabled);

    // Multi-scale Laplacian pyramid local contrast & Texture/Clarity detail bands
    for (var k = 0u; k < loop_octaves; k = k + 1u) {
        let step = i32(1u << k);

        // 5-tap separable-like cross blur
        let c0 = sample_pixel(ix - step, iy);
        let c1 = sample_pixel(ix + step, iy);
        let c2 = sample_pixel(ix, iy - step);
        let c3 = sample_pixel(ix, iy + step);

        let blurred = (c0 + c1 + c2 + c3 + 4.0 * current_rgb) * 0.125;
        let detail = current_rgb - blurred;

        if (k < uniforms.effective_octaves) {
            let scale = uniforms.local_contrast_strength / (1.0 + f32(k) * 0.5);
            current_rgb = current_rgb + detail * scale * 0.1;
        }
        if (detail_enabled) {
            if (k < 2u) {
                detail_fine += detail * (1.0 / (1.0 + f32(k)));
            } else {
                detail_mid += detail * (1.0 / (1.0 + f32(k - 2u) * 0.5));
            }
        }
        base_rgb = blurred;
    }

    // Texture, Clarity, and Dehaze in linear ACEScg
    if (detail_enabled) {
        let tex = clamp(uniforms.local_detail.x, -1.0, 1.0);
        let clar = clamp(uniforms.local_detail.y, -1.0, 1.0);
        let dehaze = clamp(uniforms.local_detail.z, -1.0, 1.0);
        let y_base = 0.2722287 * max(base_rgb.r, 0.0) + 0.6740818 * max(base_rgb.g, 0.0) + 0.0536895 * max(base_rgb.b, 0.0);
        let y_norm = y_base / (1.0 + y_base);
        let mid_w = clamp(4.0 * y_norm * (1.0 - y_norm), 0.15, 1.0);
        current_rgb = current_rgb + detail_fine * (tex * 0.45) + detail_mid * (clar * 0.55 * mid_w);

        if (abs(dehaze) > 1e-4) {
            let dark = clamp(min(base_rgb.r, min(base_rgb.g, base_rgb.b)), 0.0, 0.95);
            if (dehaze > 0.0) {
                let t = max(1.0 - dehaze * 0.75 * dark, 0.15);
                current_rgb = (current_rgb - vec3<f32>(0.95 * (1.0 - t))) / t;
            } else {
                let veil = (-dehaze) * 0.35;
                current_rgb = current_rgb * (1.0 - veil) + vec3<f32>(veil * 0.85);
            }
        }
        current_rgb = max(current_rgb, vec3<f32>(0.0));
    }

    // Smart Lighting: scene-aware adaptive local tone mapping with chromaticity preservation
    if (uniforms.enable_smart_lighting != 0u) {
        let cur_luma = 0.2722287 * current_rgb.r + 0.6740818 * current_rgb.g + 0.0536895 * current_rgb.b;
        let base_luma = 0.2722287 * base_rgb.r + 0.6740818 * base_rgb.g + 0.0536895 * base_rgb.b;

        let mid_log = -2.47393;   // log2(0.18)
        let floor_log = -13.2877; // log2(1e-4)
        let ceil_log = 2.0;       // log2(4.0)

        let b = log2(max(base_luma, 1e-6));
        let d = log2(max(cur_luma, 1e-6)) - b;
        var b_mapped = b;

        // Shadow lift (smooth toe lift below midtones with black floor preservation)
        if (b < mid_log && uniforms.smart_lighting_shadow_lift > 0.0) {
            let stops_below = max(mid_log - b, 0.0);
            let t_shadow = clamp(stops_below / 6.0, 0.0, 1.0);
            let black_taper = clamp((b - floor_log) / 3.0, 0.0, 1.0);
            let lift_delta = uniforms.smart_lighting_shadow_lift * 3.0 * pow(t_shadow, 0.65) * (1.0 - 0.32 * t_shadow) * black_taper;
            b_mapped += lift_delta;
        }

        // Highlight compression (smooth shoulder rolloff above midtones)
        if (b > mid_log && uniforms.smart_lighting_highlight_compression > 0.0) {
            let stops_above = max(b - mid_log, 0.0);
            let t_high = clamp(stops_above / max(ceil_log - mid_log, 1.0), 0.0, 1.0);
            let comp_delta = uniforms.smart_lighting_highlight_compression * 1.6 * t_high * (1.0 - 0.3 * t_high);
            b_mapped -= comp_delta;
        }

        let luma_out = exp2(b_mapped + d);
        var scale = 1.0;
        if (cur_luma > 1e-7) {
            scale = max(luma_out / cur_luma, 0.0);
        }

        // Rescale RGB proportionally to preserve chromaticity
        current_rgb = max(current_rgb * scale, vec3<f32>(0.0));
    }

    // Stage 5a-bis: 3-Way Color Balance in linear ACEScg
    if (uniforms.enable_color_balance != 0u) {
        current_rgb = apply_color_balance(current_rgb);
    }

    // Stage 5a-ter: 8-band HSL & Point Color in linear ACEScg
    if (uniforms.pt_target.w > 0.5) {
        current_rgb = apply_hsl_color(current_rgb);
    }

    // Gamut Guard: strictly non-negative inside AP1 core
    current_rgb = max(current_rgb, vec3<f32>(0.0));

    // Stage 5b: PCHIP Tone Curves evaluation in VRAM
    if (uniforms.enable_tone_curves != 0u) {
        current_rgb = apply_tone_curves(current_rgb);
        current_rgb = max(current_rgb, vec3<f32>(0.0));
    }

    // Stage 5c: 3D CLUT evaluation in VRAM (120 FPS hardware trilinear interpolation)
    if (uniforms.enable_clut_3d != 0u && uniforms.clut_3d_strength > 0.0) {
        let lut_rgb = sample_clut_3d(current_rgb);
        current_rgb = mix(current_rgb, lut_rgb, uniforms.clut_3d_strength);
        current_rgb = max(current_rgb, vec3<f32>(0.0));
    }

    let out_idx = (y * uniforms.width + x) * 3u;
    rgb_output[out_idx] = current_rgb.r;
    rgb_output[out_idx + 1u] = current_rgb.g;
    rgb_output[out_idx + 2u] = current_rgb.b;
}
