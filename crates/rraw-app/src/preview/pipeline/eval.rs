use rraw_color::{apply_agx_edr, apply_opendrt, DisplayTransform, SoftProofResult};

use super::super::masks::{eval_all_mask_adjustments_full, MaskEvalInputs};
use super::{clip_saturated_sensor_highlights, PreparedGradingFrame};

impl<'a> PreparedGradingFrame<'a> {
    #[inline]
    #[must_use]
    fn sample_geometry_and_vignette(
        &self,
        orig_x: f32,
        orig_y: f32,
        identity_xy: Option<(usize, usize)>,
    ) -> (usize, f32, f32, f32, f32, f32) {
        let geom = &self.geometry;
        let max_sample_idx = self.effective_samples().len().saturating_sub(1);
        let compute_vignette = |kx: f32, ky: f32| -> f32 {
            if geom.v_gain > 1e-4 {
                let norm_r2 = (kx * kx + ky * ky) / geom.max_radius_sq;
                1.0 + geom.v_gain * norm_r2 + (geom.v_gain * 0.4) * (norm_r2 * norm_r2)
            } else {
                1.0
            }
        };

        if let Some((ix, iy)) = identity_xy {
            let s_idx = (iy * geom.preview_w + ix).min(max_sample_idx);
            let v = compute_vignette(ix as f32 - geom.cx, iy as f32 - geom.cy);
            let un = (ix as f32 + 0.5) / (geom.preview_w.max(1) as f32);
            let vn = (iy as f32 + 0.5) / (geom.preview_h.max(1) as f32);
            return (s_idx, v, un, vn, un, vn);
        }

        let (kx, ky, src_x, src_y) = geom.map_output_xy_to_source_xy(orig_x, orig_y);
        let sx =
            (src_x.round() as isize).clamp(0, geom.preview_w.saturating_sub(1) as isize) as usize;
        let sy =
            (src_y.round() as isize).clamp(0, geom.preview_h.saturating_sub(1) as isize) as usize;
        let s_idx = (sy * geom.preview_w + sx).min(max_sample_idx);
        let v = compute_vignette(kx, ky);
        let inv_w = 1.0 / (geom.preview_w.max(1) as f32);
        let inv_h = 1.0 / (geom.preview_h.max(1) as f32);
        let un = (orig_x * inv_w).clamp(0.0, 1.0);
        let vn = (orig_y * inv_h).clamp(0.0, 1.0);
        let src_u = (src_x * inv_w).clamp(0.0, 1.0);
        let src_v = (src_y * inv_h).clamp(0.0, 1.0);
        (s_idx, v, un, vn, src_u, src_v)
    }

    #[inline]
    #[must_use]
    fn evaluate_pre_stage5_from_sample(&self, sample_idx: usize, v_mult: f32) -> [f32; 3] {
        let u = &self.uniforms;
        let sample = self
            .effective_samples()
            .get(sample_idx)
            .copied()
            .unwrap_or([0.0; 3]);
        let [mean_r, mean_g, mean_b] = clip_saturated_sensor_highlights(sample, u.eff_wb);
        let mut r_s =
            (u.combined_mat[0] * mean_r + u.combined_mat[1] * mean_g + u.combined_mat[2] * mean_b)
                .max(0.0)
                * v_mult;
        let mut g_s =
            (u.combined_mat[3] * mean_r + u.combined_mat[4] * mean_g + u.combined_mat[5] * mean_b)
                .max(0.0)
                * v_mult;
        let mut b_s =
            (u.combined_mat[6] * mean_r + u.combined_mat[7] * mean_g + u.combined_mat[8] * mean_b)
                .max(0.0)
                * v_mult;

        if let Some(gains) = self.smart_lighting_map() {
            let sl_idx = sample_idx.min(gains.len().saturating_sub(1));
            let g = gains[sl_idx];
            r_s *= g;
            g_s *= g;
            b_s *= g;
        }

        if u.has_tonal_adjustment {
            let lum = 0.2126 * r_s + 0.7152 * g_s + 0.0722 * b_s;
            let y_norm = lum / (lum + 0.18);
            let shadow_shift = (self.grading.tone.shadows / 100.0) * 2.5 * (1.0 - y_norm).powi(2);
            let highlight_shift = (self.grading.tone.highlights / 100.0) * 2.5 * y_norm.powi(2);
            let blacks_shift = (self.grading.tone.blacks / 100.0) * 1.5 * (1.0 - y_norm).powi(4);
            let tone_gain = 2.0_f32.powf(shadow_shift + highlight_shift + blacks_shift);
            [
                (r_s * tone_gain).max(0.0),
                (g_s * tone_gain).max(0.0),
                (b_s * tone_gain).max(0.0),
            ]
        } else {
            [r_s, g_s, b_s]
        }
    }

    /// Bilinearly samples the pre-Stage-5 linear buffer at a normalized UV coordinate.
    #[must_use]
    fn sample_pre_stage5_bilinear_uv(&self, uv: [f32; 2]) -> [f32; 3] {
        let w = self.geometry.preview_w;
        let h = self.geometry.preview_h;
        if w == 0 || h == 0 {
            return [0.0; 3];
        }
        let u = uv[0].clamp(0.0, 1.0);
        let v = uv[1].clamp(0.0, 1.0);
        let fx = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let fy = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let c00 = self.evaluate_pre_stage5_linear(x0, y0);
        let c10 = self.evaluate_pre_stage5_linear(x1, y0);
        let c01 = self.evaluate_pre_stage5_linear(x0, y1);
        let c11 = self.evaluate_pre_stage5_linear(x1, y1);
        let mut out = [0.0_f32; 3];
        for c in 0..3 {
            let top = c00[c] + (c10[c] - c00[c]) * tx;
            let bot = c01[c] + (c11[c] - c01[c]) * tx;
            out[c] = top + (bot - top) * ty;
        }
        out
    }

    /// Evaluates enabled spot heal/clone patches matching `spot_heal.wgsl`.
    #[must_use]
    fn evaluate_pre_stage5_with_spots(
        &self,
        orig_x: f32,
        orig_y: f32,
        base_rgb: [f32; 3],
    ) -> [f32; 3] {
        let pw = self.geometry.preview_w;
        let ph = self.geometry.preview_h;
        if self.grading.masks.spots.is_empty()
            || !self.grading.masks.spots.iter().any(|s| s.enabled)
            || pw == 0
            || ph == 0
        {
            return base_rgb;
        }
        let u = (orig_x + 0.5) / pw as f32;
        let v = (orig_y + 0.5) / ph as f32;
        let aspect = pw as f32 / (ph as f32).max(1.0);
        let mut color = base_rgb;
        for spot in self
            .grading
            .masks
            .spots
            .iter()
            .filter(|s| s.enabled)
            .take(64)
        {
            let dx = (u - spot.target_uv[0]) * aspect;
            let dy = v - spot.target_uv[1];
            let dist = dx.hypot(dy);
            if dist < spot.radius && spot.radius > 1e-5 {
                let r_inner = spot.radius * (1.0 - spot.feather.clamp(0.0, 1.0));
                let w = if dist <= r_inner {
                    1.0
                } else {
                    let t =
                        ((spot.radius - dist) / (spot.radius - r_inner).max(1e-5)).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                };
                let src_uv = [
                    (spot.source_uv[0] + u - spot.target_uv[0]).clamp(0.0, 1.0),
                    (spot.source_uv[1] + v - spot.target_uv[1]).clamp(0.0, 1.0),
                ];
                let src_rgb = self.sample_pre_stage5_bilinear_uv(src_uv);
                match spot.mode {
                    rraw_core::SpotMode::Clone => {
                        for c in 0..3 {
                            color[c] = color[c] * (1.0 - w) + src_rgb[c] * w;
                        }
                    }
                    rraw_core::SpotMode::Heal => {
                        let r_ring = (spot.radius * 1.15).min(0.49);
                        let mut tgt_mean = [0.0_f32; 3];
                        let mut src_mean = [0.0_f32; 3];
                        for k in 0..8 {
                            let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                            let rdx = ang.cos() * r_ring / aspect;
                            let rdy = ang.sin() * r_ring;
                            let tgt_uv = [
                                (spot.target_uv[0] + rdx).clamp(0.0, 1.0),
                                (spot.target_uv[1] + rdy).clamp(0.0, 1.0),
                            ];
                            let suv = [
                                (spot.source_uv[0] + rdx).clamp(0.0, 1.0),
                                (spot.source_uv[1] + rdy).clamp(0.0, 1.0),
                            ];
                            let tgt = self.sample_pre_stage5_bilinear_uv(tgt_uv);
                            let src = self.sample_pre_stage5_bilinear_uv(suv);
                            for c in 0..3 {
                                tgt_mean[c] += tgt[c] * 0.125;
                                src_mean[c] += src[c] * 0.125;
                            }
                        }
                        for c in 0..3 {
                            let raw_gain = tgt_mean[c] / src_mean[c].max(1e-4);
                            let gain = if raw_gain.is_finite() {
                                raw_gain.clamp(0.25, 4.0)
                            } else {
                                1.0
                            };
                            color[c] = color[c] * (1.0 - w) + (src_rgb[c] * gain) * w;
                        }
                    }
                    rraw_core::SpotMode::AiInpaint => {
                        let r_ring = (spot.radius * 1.25).min(0.49);
                        let mut fill = [0.0_f32; 3];
                        let mut wsum = 0.0_f32;
                        for k in 0..16 {
                            let ang = (k as f32 / 16.0) * std::f32::consts::TAU;
                            let rx = ang.cos() * r_ring;
                            let ry = ang.sin() * r_ring;
                            let ring_uv = [
                                (spot.target_uv[0] + rx / aspect).clamp(0.0, 1.0),
                                (spot.target_uv[1] + ry).clamp(0.0, 1.0),
                            ];
                            let d = (dx - rx).hypot(dy - ry).max(1e-5);
                            let iw = 1.0 / (d * d);
                            wsum += iw;
                            let r_rgb = self.sample_pre_stage5_bilinear_uv(ring_uv);
                            for c in 0..3 {
                                fill[c] += r_rgb[c] * iw;
                            }
                        }
                        if wsum > 1e-8 {
                            for fill_c in &mut fill {
                                *fill_c /= wsum;
                            }
                        }
                        let w_cos = if dist <= r_inner {
                            1.0
                        } else {
                            let t_cos = ((dist - r_inner) / (spot.radius - r_inner).max(1e-5))
                                .clamp(0.0, 1.0);
                            (t_cos * std::f32::consts::FRAC_PI_2).cos().powi(2)
                        };
                        for c in 0..3 {
                            color[c] = color[c] * (1.0 - w_cos) + fill[c] * w_cos;
                        }
                    }
                }
            }
        }
        [color[0].max(0.0), color[1].max(0.0), color[2].max(0.0)]
    }

    /// Evaluates the pre-Stage-5 linear RGB value at `(px, py)` including optical lens distortion,
    /// radial vignetting, geometric warp (rotation, flip, keystone), white balance, exposure,
    /// camera-to-sRGB matrix, Smart Lighting gain map, and shadows/highlights/blacks tonal shift.
    #[inline]
    #[must_use]
    pub fn evaluate_pre_stage5_linear(&self, px: usize, py: usize) -> [f32; 3] {
        let identity_xy = self.geometry.is_identity_geom_base.then_some((px, py));
        let (sample_idx, v_mult, _, _, _, _) =
            self.sample_geometry_and_vignette(px as f32, py as f32, identity_xy);
        self.evaluate_pre_stage5_from_sample(sample_idx, v_mult)
    }

    /// Returns the base preview width in pixels.
    #[inline]
    #[must_use]
    pub const fn preview_w(&self) -> usize {
        self.geometry.preview_w
    }

    /// Returns the base preview height in pixels.
    #[inline]
    #[must_use]
    pub const fn preview_h(&self) -> usize {
        self.geometry.preview_h
    }

    /// Returns true if the frame has identity geometry (no rotation, distortion, keystone, flip, or auto-zoom).
    #[inline]
    #[must_use]
    pub const fn is_identity_geom_base(&self) -> bool {
        self.geometry.is_identity_geom_base
    }

    /// Evaluates Texture, Clarity, and Dehaze on CPU with the same 5-tap Laplacian bands as Stage 5 WGSL.
    #[must_use]
    fn evaluate_local_detail_cpu(
        &self,
        orig_x: f32,
        orig_y: f32,
        center_rgb: [f32; 3],
    ) -> [f32; 3] {
        let max_x = self.geometry.preview_w.saturating_sub(1);
        let max_y = self.geometry.preview_h.saturating_sub(1);
        let ix = (orig_x.round() as isize).clamp(0, max_x as isize);
        let iy = (orig_y.round() as isize).clamp(0, max_y as isize);
        let sample_clamped = |sx: isize, sy: isize| -> [f32; 3] {
            let cx = sx.clamp(0, max_x as isize) as usize;
            let cy = sy.clamp(0, max_y as isize) as usize;
            self.evaluate_pre_stage5_linear(cx, cy)
        };

        let mut base_rgb = center_rgb;
        let mut detail_micro = [0.0f32; 3];
        let mut detail_fine = [0.0f32; 3];
        let mut detail_mid = [0.0f32; 3];
        for k in 0..5u32 {
            let step = 1isize << k;
            let c0 = sample_clamped(ix - step, iy);
            let c1 = sample_clamped(ix + step, iy);
            let c2 = sample_clamped(ix, iy - step);
            let c3 = sample_clamped(ix, iy + step);
            let mut blurred = [0.0f32; 3];
            for ch in 0..3 {
                blurred[ch] = (c0[ch] + c1[ch] + c2[ch] + c3[ch] + 4.0 * center_rgb[ch]) * 0.125;
                let detail = center_rgb[ch] - blurred[ch];
                if k == 0 {
                    detail_micro[ch] = detail;
                }
                if k < 2 {
                    detail_fine[ch] += detail / (1.0 + k as f32);
                } else {
                    detail_mid[ch] += detail / (1.0 + (k - 2) as f32 * 0.5);
                }
            }
            base_rgb = blurred;
        }

        rraw_core::apply_local_detail_acescg(
            center_rgb,
            detail_micro,
            detail_fine,
            detail_mid,
            base_rgb,
            &self.grading.tone.local_detail,
        )
    }

    #[inline]
    #[must_use]
    fn evaluate_tone_equalizer_cpu(
        &self,
        orig_x: f32,
        orig_y: f32,
        center_rgb: [f32; 3],
    ) -> [f32; 3] {
        let te = &self.grading.tone.tone_equalizer;
        let ap1_luma = |rgb: [f32; 3]| -> f32 {
            0.2722287 * rgb[0].max(0.0) + 0.6740818 * rgb[1].max(0.0) + 0.0536895 * rgb[2].max(0.0)
        };
        let y_center = ap1_luma(center_rgb);
        let smoothing = te.smoothing.clamp(0.0, 1.0);
        let guided_luma = if smoothing <= 0.01 {
            y_center
        } else {
            let max_x = self.geometry.preview_w.saturating_sub(1);
            let max_y = self.geometry.preview_h.saturating_sub(1);
            let ix = (orig_x.round() as isize).clamp(0, max_x as isize);
            let iy = (orig_y.round() as isize).clamp(0, max_y as isize);
            let ev_center = y_center.max(1e-5).log2();
            let sigma_ev = 0.75 + 1.25 * smoothing;
            let mut sum_w = 0.0f32;
            let mut sum_wy = 0.0f32;
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    let ws = match (dx, dy) {
                        (0, 0) => 4.0,
                        (0, _) | (_, 0) => 2.0,
                        _ => 1.0,
                    };
                    let cx = (ix + dx).clamp(0, max_x as isize) as usize;
                    let cy = (iy + dy).clamp(0, max_y as isize) as usize;
                    let yn = ap1_luma(self.evaluate_pre_stage5_linear(cx, cy));
                    let d = (yn.max(1e-5).log2() - ev_center) / sigma_ev;
                    let w = ws * (-0.5 * d * d).exp();
                    sum_w += w;
                    sum_wy += w * yn;
                }
            }
            let y_smooth = if sum_w > 0.0 {
                sum_wy / sum_w
            } else {
                y_center
            };
            y_center * (1.0 - smoothing) + y_smooth * smoothing
        };
        rraw_core::apply_tone_equalizer_acescg(center_rgb, guided_luma, te)
    }

    /// Evaluates the pre-Stage-6 linear ACEScg RGB value `(r, g, b)` and normalized coordinates `(u, v)`.
    #[inline]
    #[must_use]
    fn evaluate_pre_stage6_acescg(
        &self,
        orig_x: f32,
        orig_y: f32,
        identity_xy: Option<(usize, usize)>,
    ) -> ([f32; 3], f32, f32, f32, f32) {
        let u = &self.uniforms;
        let (sample_idx, v_mult, u_norm, v_norm, src_u, src_v) =
            self.sample_geometry_and_vignette(orig_x, orig_y, identity_xy);
        let base_toned = self.evaluate_pre_stage5_from_sample(sample_idx, v_mult);
        let spots_toned = self.evaluate_pre_stage5_with_spots(orig_x, orig_y, base_toned);
        let [r_detail, g_detail, b_detail] = if !self.grading.tone.local_detail.is_neutral() {
            self.evaluate_local_detail_cpu(orig_x, orig_y, spots_toned)
        } else {
            spots_toned
        };
        let [r_toned, g_toned, b_toned] = if !self.grading.tone.tone_equalizer.is_neutral() {
            self.evaluate_tone_equalizer_cpu(orig_x, orig_y, [r_detail, g_detail, b_detail])
        } else {
            [r_detail, g_detail, b_detail]
        };
        let [r_cb, g_cb, b_cb] = if !self.grading.color.color_balance.is_neutral() {
            let [r, g, b] = rraw_core::apply_color_balance_acescg(
                [r_toned, g_toned, b_toned],
                &self.grading.color.color_balance,
            );
            [r.max(0.0), g.max(0.0), b.max(0.0)]
        } else {
            [r_toned, g_toned, b_toned]
        };
        let [r_hsl, g_hsl, b_hsl] = if !self.grading.color.hsl_color.is_neutral() {
            rraw_core::apply_hsl_color_acescg([r_cb, g_cb, b_cb], &self.grading.color.hsl_color)
        } else {
            [r_cb, g_cb, b_cb]
        };

        let (r_curved, g_curved, b_curved) = if u.has_curves {
            let c = rraw_color::curves::apply_tone_curves_lut(
                glam::Vec3::new(r_hsl, g_hsl, b_hsl),
                &self.buffers.curves_lut,
            );
            (c.x, c.y, c.z)
        } else {
            (r_hsl, g_hsl, b_hsl)
        };

        let (r_lut, g_lut, b_lut) = if let Some(clut) = &self.grading.custom_clut {
            let out = clut
                .lut
                .sample_tetrahedral(glam::Vec3::new(r_curved, g_curved, b_curved));
            let w = clut.strength.clamp(0.0, 1.0);
            (
                r_curved * (1.0 - w) + out.x * w,
                g_curved * (1.0 - w) + out.y * w,
                b_curved * (1.0 - w) + out.z * w,
            )
        } else {
            (r_curved, g_curved, b_curved)
        };

        let gh_raw = self.grading.effects.grain_halation;
        let out_rgb = if !gh_raw.is_neutral() {
            let mut gh = gh_raw;
            if gh.seed == 0 {
                gh.seed = rraw_color::pcg_hash(
                    (self.base.width as u32)
                        ^ ((self.base.height as u32) << 16)
                        ^ self.base.as_shot_wb[0].to_bits(),
                );
            }
            let px_u = orig_x.max(0.0) as u32;
            let py_u = orig_y.max(0.0) as u32;
            let max_x = self.geometry.preview_w.saturating_sub(1) as i32;
            let max_y = self.geometry.preview_h.saturating_sub(1) as i32;
            let halated = if gh.effective_halation_strength() > 0.01
                || gh.effective_bloom_strength() > 0.01
            {
                rraw_color::apply_halation_bloom_pixel(
                    |sx, sy| {
                        self.evaluate_pre_stage5_linear(
                            sx.clamp(0, max_x) as usize,
                            sy.clamp(0, max_y) as usize,
                        )
                    },
                    px_u,
                    py_u,
                    [r_lut, g_lut, b_lut],
                    &gh,
                )
            } else {
                [r_lut, g_lut, b_lut]
            };
            rraw_color::apply_grain_pixel(halated, px_u, py_u, &gh)
        } else {
            [r_lut, g_lut, b_lut]
        };

        (out_rgb, u_norm, v_norm, src_u, src_v)
    }

    /// Samples the pre-Stage-6 linear ACEScg RGB value at normalized coordinates `(u_norm, v_norm)` in `[0, 1]`.
    #[must_use]
    pub fn sample_pre_stage6_acescg(&self, u_norm: f32, v_norm: f32) -> [f32; 3] {
        let u = u_norm.clamp(0.0, 1.0);
        let v = v_norm.clamp(0.0, 1.0);
        let orig_x = u * (self.geometry.preview_w.saturating_sub(1)) as f32;
        let orig_y = v * (self.geometry.preview_h.saturating_sub(1)) as f32;
        self.evaluate_pre_stage6_acescg(orig_x, orig_y, None).0
    }

    /// Evaluates the full per-pixel optical, tonal, curve, 3D LUT, local mask, DRT, and soft-proofing chain.
    ///
    /// Returns `([r_post, g_post, b_post], soft_proof_result, u_norm, v_norm)` prior to display OETF quantization.
    #[inline]
    #[must_use]
    pub fn evaluate_pixel(
        &self,
        orig_x: f32,
        orig_y: f32,
        identity_xy: Option<(usize, usize)>,
    ) -> ([f32; 3], SoftProofResult, f32, f32) {
        let geom = &self.geometry;
        let u = &self.uniforms;
        let ([r_lut, g_lut, b_lut], u_norm, v_norm, src_u, src_v) =
            self.evaluate_pre_stage6_acescg(orig_x, orig_y, identity_xy);

        let (sem_ev, sem_contrast, sem_sat, sem_temp) = if !self.grading.masks.is_empty() {
            let mask_inputs = MaskEvalInputs {
                semantic_masks: &self.base.semantic_masks,
                person_masks: self.person_masks.as_deref(),
                semantic_layers: &self.grading.masks.semantic_masks,
                person_layers: &self.grading.masks.person_masks,
                lasso_layers: &self.grading.masks.lasso_masks,
                local_masks: &self.grading.masks.local_masks,
                brush_grids: &self.buffers.brush_grids,
                lasso_grids: &self.buffers.lasso_grids,
            };
            eval_all_mask_adjustments_full(
                &mask_inputs,
                (src_u, src_v),
                (u_norm, v_norm),
                [r_lut, g_lut, b_lut],
            )
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };

        let (r_sem, g_sem, b_sem) = if sem_ev.abs() > 1e-4 || sem_temp.abs() > 1e-3 {
            let g_ev = 2.0_f32.powf(sem_ev);
            let r_t = (1.0 + sem_temp * 0.004).max(0.1);
            let b_t = (1.0 - sem_temp * 0.004).max(0.1);
            (
                (r_lut * g_ev * r_t).max(0.0),
                (g_lut * g_ev).max(0.0),
                (b_lut * g_ev * b_t).max(0.0),
            )
        } else {
            (r_lut, g_lut, b_lut)
        };

        let (r_drt, g_drt, b_drt) = match self.grading.color.display_transform {
            DisplayTransform::AgX => (
                apply_agx_edr(r_sem, 1.0),
                apply_agx_edr(g_sem, 1.0),
                apply_agx_edr(b_sem, 1.0),
            ),
            DisplayTransform::OpenDrt => (
                apply_opendrt(r_sem, 1.0),
                apply_opendrt(g_sem, 1.0),
                apply_opendrt(b_sem, 1.0),
            ),
        };

        let eff_factor =
            (u.base_contrast_factor * (1.0 + (sem_contrast / 100.0).clamp(-0.8, 2.0))).max(0.05);
        let r_c = ((r_drt - 0.18) * eff_factor + 0.18).max(0.0);
        let g_c = ((g_drt - 0.18) * eff_factor + 0.18).max(0.0);
        let b_c = ((b_drt - 0.18) * eff_factor + 0.18).max(0.0);

        let lum_c = 0.2126 * r_c + 0.7152 * g_c + 0.0722 * b_c;
        let max_val = r_c.max(g_c).max(b_c);
        let min_val = r_c.min(g_c).min(b_c);
        let current_sat = if max_val > 1e-4 {
            (max_val - min_val) / max_val
        } else {
            0.0
        };
        let vib_weight = (1.0 - current_sat).clamp(0.0, 1.0);
        let eff_sat = ((1.0 + u.user_sat + (sem_sat / 100.0))
            * (1.0 + (u.base_vibrance + u.user_vibrance) * vib_weight))
            .max(0.0);

        let r_s = lum_c + (r_c - lum_c) * eff_sat;
        let g_s = lum_c + (g_c - lum_c) * eff_sat;
        let b_s = lum_c + (b_c - lum_c) * eff_sat;

        let (r_s, g_s, b_s) = if u.has_creative_vignette {
            let u_rel = (orig_x - geom.cx) / geom.cx.max(1.0);
            let v_rel = (orig_y - geom.cy) / geom.cy.max(1.0);
            let r_ellip = (u_rel * u_rel + v_rel * v_rel).sqrt();
            let r_circ = ((orig_x - geom.cx).powi(2) + (orig_y - geom.cy).powi(2)).sqrt()
                / geom.cx.min(geom.cy).max(1.0);
            let r_rect = u_rel.abs().max(v_rel.abs());
            let r_dist = if u.cv_round > 0.0 {
                r_ellip * (1.0 - u.cv_round) + r_circ * u.cv_round
            } else {
                r_ellip * (1.0 + u.cv_round) + r_rect * (-u.cv_round)
            };
            let t = ((r_dist - u.cv_mid) / (u.cv_feather.max(0.05) * 1.2)).clamp(0.0, 1.0);
            let smooth_t = t * t * (3.0 - 2.0 * t);
            let cv_mult = (1.0 + u.cv_amt * smooth_t).max(0.0);
            (r_s * cv_mult, g_s * cv_mult, b_s * cv_mult)
        } else {
            (r_s, g_s, b_s)
        };

        let sp_res = rraw_color::evaluate_soft_proof(
            glam::Vec3::new(r_s, g_s, b_s),
            &self.grading.soft_proof,
        );

        let rgb_post = if self.grading.soft_proof.enabled {
            [
                sp_res.proofed_rgb.x,
                sp_res.proofed_rgb.y,
                sp_res.proofed_rgb.z,
            ]
        } else {
            [r_s.max(0.0), g_s.max(0.0), b_s.max(0.0)]
        };

        (rgb_post, sp_res, u_norm, v_norm)
    }

    /// Applies the display toe and gamma 2.2 OETF in floating point `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub fn map_display_oetf(x: f32) -> f32 {
        let clamped = x.clamp(0.0, 1.0);
        let toe = if clamped < 0.35 {
            clamped.powf(1.08)
        } else {
            clamped
        };
        toe.powf(1.0 / 2.2)
    }

    /// Quantizes a single post-DRT linear channel to 8-bit display space.
    #[inline]
    #[must_use]
    pub fn to_u8_fast(x: f32) -> u8 {
        (Self::map_display_oetf(x) * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    }

    /// Converts post-DRT `[r_post, g_post, b_post]` to 8-bit display RGB `[u8; 3]`, honoring monochrome luminance mixing.
    #[inline]
    #[must_use]
    pub fn quantize_display_u8(&self, rgb_post: [f32; 3]) -> [u8; 3] {
        let ur = Self::to_u8_fast(rgb_post[0]);
        let ug = Self::to_u8_fast(rgb_post[1]);
        let ub = Self::to_u8_fast(rgb_post[2]);
        if self.grading.color.is_monochrome {
            let lum_val = ((ur as u32 * 54 + ug as u32 * 183 + ub as u32 * 19) >> 8) as u8;
            [lum_val, lum_val, lum_val]
        } else {
            [ur, ug, ub]
        }
    }

    /// Converts post-DRT `[r_post, g_post, b_post]` to 16-bit display RGB `[u16; 3]`, honoring monochrome luminance mixing.
    #[inline]
    #[must_use]
    pub fn quantize_display_u16(&self, rgb_post: [f32; 3]) -> [u16; 3] {
        let fr = Self::map_display_oetf(rgb_post[0]);
        let fg = Self::map_display_oetf(rgb_post[1]);
        let fb = Self::map_display_oetf(rgb_post[2]);
        let [mr, mg, mb] = if self.grading.color.is_monochrome {
            let lum_val = (fr * 54.0 + fg * 183.0 + fb * 19.0) / 256.0;
            [lum_val, lum_val, lum_val]
        } else {
            [fr, fg, fb]
        };
        [
            (mr * 65535.0).clamp(0.0, 65535.0).round() as u16,
            (mg * 65535.0).clamp(0.0, 65535.0).round() as u16,
            (mb * 65535.0).clamp(0.0, 65535.0).round() as u16,
        ]
    }
}

struct AneDenoiseCache {
    width: usize,
    height: usize,
    fingerprint: u64,
    denoised: Vec<[f32; 3]>,
}

static ANE_DENOISE_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<AneDenoiseCache>>> =
    std::sync::OnceLock::new();

fn sample_rgb_fingerprint(samples: &[[f32; 3]]) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0001_0000_01b3;
    let mut h = FNV_OFFSET ^ (samples.len() as u64).wrapping_mul(FNV_PRIME);
    let n = samples.len();
    let step = if n > 64 { n / 64 } else { 1 };
    let count = n.div_ceil(step).min(64);
    for i in 0..count {
        let idx = i * step;
        if idx >= n {
            break;
        }
        for &v in &samples[idx] {
            h ^= v.to_bits() as u64;
            h = h.wrapping_mul(FNV_PRIME);
        }
    }
    h
}

fn get_or_compute_ane_rgb(
    samples: &[[f32; 3]],
    width: usize,
    height: usize,
) -> Option<Vec<[f32; 3]>> {
    let fp = sample_rgb_fingerprint(samples);
    let cache = ANE_DENOISE_CACHE.get_or_init(|| std::sync::Mutex::new(None));

    if let Ok(guard) = cache.lock() {
        if let Some(c) = &*guard {
            if c.width == width && c.height == height && c.fingerprint == fp {
                return Some(c.denoised.clone());
            }
        }
    }

    let engine = rraw_coreml::CoreMlEngine::new();
    if !engine.has_loaded_model(rraw_coreml::CoreMlModelKind::DenoiseRgb) {
        return None;
    }
    let denoised = engine.run_rgb_denoise(samples, width, height).ok()?;

    if let Ok(mut guard) = cache.lock() {
        *guard = Some(AneDenoiseCache {
            width,
            height,
            fingerprint: fp,
            denoised: denoised.clone(),
        });
    }
    Some(denoised)
}

/// Blend original and denoised RGB, suppressing chroma noise at full strength
/// while preserving fine luminance detail via a reduced luma blend weight.
pub(super) fn blend_ane_rgb_chroma_first(
    orig: [f32; 3],
    denoised: [f32; 3],
    strength: f32,
) -> [f32; 3] {
    let s = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let sanitized_orig = [
        if orig[0].is_finite() && orig[0] >= 0.0 {
            orig[0]
        } else {
            0.0
        },
        if orig[1].is_finite() && orig[1] >= 0.0 {
            orig[1]
        } else {
            0.0
        },
        if orig[2].is_finite() && orig[2] >= 0.0 {
            orig[2]
        } else {
            0.0
        },
    ];

    let sanitized_denoised = [
        if !denoised[0].is_finite() {
            sanitized_orig[0]
        } else if denoised[0] < 0.0 {
            0.0
        } else {
            denoised[0]
        },
        if !denoised[1].is_finite() {
            sanitized_orig[1]
        } else if denoised[1] < 0.0 {
            0.0
        } else {
            denoised[1]
        },
        if !denoised[2].is_finite() {
            sanitized_orig[2]
        } else if denoised[2] < 0.0 {
            0.0
        } else {
            denoised[2]
        },
    ];

    let luma = |rgb: &[f32; 3]| 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    let orig_y = luma(&sanitized_orig);
    let denoised_y = luma(&sanitized_denoised);

    let luma_alpha = s * 0.55;
    let target_y = orig_y * (1.0 - luma_alpha) + denoised_y * luma_alpha;
    let chroma_alpha = s;

    [
        (target_y
            + (sanitized_orig[0] - orig_y) * (1.0 - chroma_alpha)
            + (sanitized_denoised[0] - denoised_y) * chroma_alpha)
            .max(0.0),
        (target_y
            + (sanitized_orig[1] - orig_y) * (1.0 - chroma_alpha)
            + (sanitized_denoised[1] - denoised_y) * chroma_alpha)
            .max(0.0),
        (target_y
            + (sanitized_orig[2] - orig_y) * (1.0 - chroma_alpha)
            + (sanitized_denoised[2] - denoised_y) * chroma_alpha)
            .max(0.0),
    ]
}

/// Applies Apple Neural Engine / CoreML structure-preserving luminance denoising to linear RGB samples.
pub(super) fn apply_ane_neural_denoise_rgb(
    samples: &mut [[f32; 3]],
    width: usize,
    height: usize,
    strength: f32,
) {
    if width == 0
        || height == 0
        || samples.is_empty()
        || samples.len() != width.saturating_mul(height)
        || strength <= 1e-4
    {
        return;
    }

    if let Some(denoised_rgb) = get_or_compute_ane_rgb(samples, width, height) {
        for (sample, &denoised) in samples.iter_mut().zip(denoised_rgb.iter()) {
            *sample = blend_ane_rgb_chroma_first(*sample, denoised, strength);
        }
        return;
    }

    let count = samples.len();
    let mut luma = Vec::with_capacity(count);
    for &[r, g, b] in samples.iter() {
        let r_v = if r.is_finite() { r.max(0.0) } else { 0.0 };
        let g_v = if g.is_finite() { g.max(0.0) } else { 0.0 };
        let b_v = if b.is_finite() { b.max(0.0) } else { 0.0 };
        luma.push(0.2126 * r_v + 0.7152 * g_v + 0.0722 * b_v);
    }

    let mut cb = Vec::with_capacity(count);
    let mut cr = Vec::with_capacity(count);
    for (i, &[r, _, b]) in samples.iter().enumerate() {
        let l = luma[i];
        cr.push(if r.is_finite() { r.max(0.0) - l } else { 0.0 });
        cb.push(if b.is_finite() { b.max(0.0) - l } else { 0.0 });
    }

    let engine = rraw_coreml::CoreMlEngine::new();
    let denoised_luma = engine.run_tile_denoise(&luma, width, height);
    let denoised_cr = engine.run_tile_denoise(&cr, width, height);
    let denoised_cb = engine.run_tile_denoise(&cb, width, height);

    if let Ok(dl_buf) = denoised_luma {
        let cr_buf = denoised_cr.ok();
        let cb_buf = denoised_cb.ok();
        for (i, sample) in samples.iter_mut().enumerate() {
            if let Some(&dl) = dl_buf.get(i) {
                let orig_l = luma[i];
                let safe_dl = if dl.is_finite() { dl.max(0.0) } else { orig_l };
                let target_l = (orig_l + (safe_dl - orig_l) * strength).max(0.0);
                let target_cr = cr_buf
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .filter(|v| v.is_finite())
                    .map_or(cr[i], |&dcr| cr[i] + (dcr - cr[i]) * strength);
                let target_cb = cb_buf
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .filter(|v| v.is_finite())
                    .map_or(cb[i], |&dcb| cb[i] + (dcb - cb[i]) * strength);

                let new_r = (target_l + target_cr).max(0.0);
                let new_b = (target_l + target_cb).max(0.0);
                let new_g = ((target_l - 0.2126 * new_r - 0.0722 * new_b) / 0.7152).max(0.0);
                sample[0] = new_r;
                sample[1] = new_g;
                sample[2] = new_b;
            }
        }
    }
}

static ANE_SHARPEN_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<AneDenoiseCache>>> =
    std::sync::OnceLock::new();

fn get_or_compute_ane_sharpen_rgb(
    samples: &[[f32; 3]],
    width: usize,
    height: usize,
) -> Option<Vec<[f32; 3]>> {
    let fp = sample_rgb_fingerprint(samples);
    let cache = ANE_SHARPEN_CACHE.get_or_init(|| std::sync::Mutex::new(None));

    if let Ok(guard) = cache.lock() {
        if let Some(c) = &*guard {
            if c.width == width && c.height == height && c.fingerprint == fp {
                return Some(c.denoised.clone());
            }
        }
    }

    let engine = rraw_coreml::CoreMlEngine::new();
    let sharpened = engine.run_rgb_sharpen(samples, width, height).ok()?;

    if let Ok(mut guard) = cache.lock() {
        *guard = Some(AneDenoiseCache {
            width,
            height,
            fingerprint: fp,
            denoised: sharpened.clone(),
        });
    }
    Some(sharpened)
}

/// Transfers neural luminance sharpening while preserving original chrominance.
pub(super) fn blend_ane_rgb_luma_sharpen(
    orig: [f32; 3],
    sharpened: [f32; 3],
    strength: f32,
) -> [f32; 3] {
    let s = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let san = |v: f32| if v.is_finite() && v >= 0.0 { v } else { 0.0 };
    let o = [san(orig[0]), san(orig[1]), san(orig[2])];
    let sh = [
        if sharpened[0].is_finite() {
            sharpened[0].max(0.0)
        } else {
            o[0]
        },
        if sharpened[1].is_finite() {
            sharpened[1].max(0.0)
        } else {
            o[1]
        },
        if sharpened[2].is_finite() {
            sharpened[2].max(0.0)
        } else {
            o[2]
        },
    ];
    let orig_y = 0.2126 * o[0] + 0.7152 * o[1] + 0.0722 * o[2];
    let sharp_y = 0.2126 * sh[0] + 0.7152 * sh[1] + 0.0722 * sh[2];
    let target_y = (orig_y + (sharp_y - orig_y) * s).max(0.0);
    if orig_y > 1e-6 {
        let scale = (target_y / orig_y).clamp(0.0, 4.0);
        [o[0] * scale, o[1] * scale, o[2] * scale]
    } else {
        [target_y; 3]
    }
}

/// Applies Apple Neural Engine / CoreML deblurring & sharpening to linear RGB samples.
pub(super) fn apply_ane_neural_sharpen_rgb(
    samples: &mut [[f32; 3]],
    width: usize,
    height: usize,
    strength: f32,
) {
    if width == 0
        || height == 0
        || samples.is_empty()
        || samples.len() != width.saturating_mul(height)
        || strength <= 1e-4
    {
        return;
    }

    if let Some(sharpened_rgb) = get_or_compute_ane_sharpen_rgb(samples, width, height) {
        for (sample, &sharpened) in samples.iter_mut().zip(sharpened_rgb.iter()) {
            *sample = blend_ane_rgb_luma_sharpen(*sample, sharpened, strength);
        }
    }
}
