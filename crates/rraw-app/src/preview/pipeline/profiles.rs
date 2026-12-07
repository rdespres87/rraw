#![forbid(unsafe_code)]

//! Cached `.lcp` and `.dcp` profile loaders for zero-I/O preview and export parity.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use rraw_color::{ColorLut3d, DcpProfile};
use rraw_optics::LcpProfile;

use crate::state::DarkroomGradingState;

fn lcp_cache() -> &'static Mutex<HashMap<String, Option<LcpProfile>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<LcpProfile>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn dcp_cache() -> &'static Mutex<HashMap<String, Option<Arc<DcpProfile>>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<DcpProfile>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn dcp_clut_cache() -> &'static Mutex<HashMap<String, Arc<ColorLut3d>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<ColorLut3d>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Loads and caches an `.lcp` profile from disk.
#[must_use]
pub fn load_cached_lcp(path_str: &str) -> Option<LcpProfile> {
    if let Ok(guard) = lcp_cache().lock() {
        if let Some(cached) = guard.get(path_str) {
            return cached.clone();
        }
    }
    let loaded = LcpProfile::from_file(Path::new(path_str)).ok();
    if let Ok(mut guard) = lcp_cache().lock() {
        if guard.len() > 64 {
            guard.clear();
        }
        guard.insert(path_str.to_owned(), loaded.clone());
    }
    loaded
}

/// Loads and caches a `.dcp` profile from disk.
#[must_use]
pub fn load_cached_dcp(path_str: &str) -> Option<Arc<DcpProfile>> {
    if let Ok(guard) = dcp_cache().lock() {
        if let Some(cached) = guard.get(path_str) {
            return cached.clone();
        }
    }
    let loaded = DcpProfile::from_file(Path::new(path_str))
        .ok()
        .map(Arc::new);
    if let Ok(mut guard) = dcp_cache().lock() {
        if guard.len() > 64 {
            guard.clear();
        }
        guard.insert(path_str.to_owned(), loaded.clone());
    }
    loaded
}

/// Resolves the effective Stage 5 3D CLUT combining optional `.dcp` profile and `.cube` LUT.
#[must_use]
pub fn resolve_effective_stage5_clut(
    grading: &DarkroomGradingState,
) -> Option<(Arc<ColorLut3d>, f32)> {
    if grading.color.dcp_profile_enabled {
        if let Some(path_str) = &grading.color.dcp_profile_path {
            if let Some(dcp) = load_cached_dcp(path_str) {
                let custom = grading
                    .custom_clut
                    .as_ref()
                    .map(|c| (c.lut.as_ref(), c.strength, Arc::as_ptr(&c.lut) as usize));
                let cache_key = match custom {
                    Some((_, s, ptr)) => format!("{path_str}|{ptr}|{s:.4}"),
                    None => path_str.clone(),
                };
                if let Ok(guard) = dcp_clut_cache().lock() {
                    if let Some(cached) = guard.get(&cache_key) {
                        return Some((Arc::clone(cached), 1.0));
                    }
                }
                let custom_ref = custom.map(|(lut, s, _)| (lut, s));
                if let Ok(baked) = dcp.compose_with_clut(custom_ref, 33, 0.5) {
                    let arc_lut = Arc::new(baked);
                    if let Ok(mut guard) = dcp_clut_cache().lock() {
                        if guard.len() > 64 {
                            guard.clear();
                        }
                        guard.insert(cache_key, Arc::clone(&arc_lut));
                    }
                    return Some((arc_lut, 1.0));
                }
            }
        }
    }

    grading
        .custom_clut
        .as_ref()
        .map(|c| (Arc::clone(&c.lut), c.strength))
}
