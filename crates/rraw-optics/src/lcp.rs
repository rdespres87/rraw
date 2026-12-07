//! Pure-Rust Adobe `.lcp` (Lens Correction Profile) XML parser and `OpticalResolver` adapter.
//!
//! Supports both XML attribute and child-element representations used in Adobe XMP/RDF `.lcp`
//! files, enforces strict anti-DoS limits (byte size, XML nesting depth, profile entry count,
//! finite floats), and interpolates multi-focal-length entries into `OpticalCorrectionModel` /
//! `UvLutTable`.

use std::fs;
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use thiserror::Error;

use crate::lut::{UvLutGenerator, UvLutTable};
use crate::model::{DistortionPoly, LateralTca, OpticalCorrectionModel, RadialVignette};

/// Maximum accepted `.lcp` XML payload size (8 MiB).
pub const MAX_LCP_BYTES: usize = 8 * 1024 * 1024;
/// Maximum XML nesting depth accepted by the `.lcp` parser.
pub const MAX_XML_DEPTH: usize = 64;
/// Maximum number of `<rdf:li>` / `<rdf:Description>` calibration entries per `.lcp` file.
pub const MAX_LCP_ENTRIES: usize = 256;

/// Typed errors returned by the `.lcp` parser.
#[derive(Debug, Error)]
pub enum LcpError {
    #[error("LCP file exceeds maximum allowed size ({size} > {max} bytes)")]
    FileTooLarge { size: usize, max: usize },
    #[error("LCP XML nesting depth exceeds limit ({max})")]
    NestingTooDeep { max: usize },
    #[error("LCP profile entry count exceeds limit ({max})")]
    TooManyEntries { max: usize },
    #[error("LCP profile contains no calibration entries")]
    EmptyProfile,
    #[error("invalid numeric value for `{field}`: `{value}`")]
    InvalidNumber { field: &'static str, value: String },
    #[error("LCP XML parse error: {0}")]
    Xml(String),
    #[error("LCP I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Single focal-length / focus-distance calibration entry in an `.lcp` profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LcpLensEntry {
    pub focal_length_mm: f32,
    pub focus_distance_m: f32,
    pub aperture: f32,
    pub distortion: DistortionPoly,
    pub vignette: RadialVignette,
    pub lateral_ca: LateralTca,
}

impl Default for LcpLensEntry {
    fn default() -> Self {
        Self {
            focal_length_mm: 0.0,
            focus_distance_m: 0.0,
            aperture: 0.0,
            distortion: DistortionPoly::default(),
            vignette: RadialVignette::default(),
            lateral_ca: LateralTca::default(),
        }
    }
}

/// Parsed Adobe Lens Correction Profile (`.lcp`).
#[derive(Debug, Clone, PartialEq)]
pub struct LcpProfile {
    pub make: String,
    pub model: String,
    pub lens: String,
    pub lens_pretty_name: String,
    pub entries: Vec<LcpLensEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LcpSection {
    #[default]
    Root,
    Perspective,
    ChromaticRedGreen,
    ChromaticBlueGreen,
    Vignette,
}

#[derive(Debug, Default)]
struct LcpParseState {
    depth: usize,
    section: LcpSection,
    current_tag: String,
    make: String,
    model: String,
    lens: String,
    lens_pretty_name: String,
    in_entry: bool,
    entry_has_optics: bool,
    entry: LcpLensEntry,
    entries: Vec<LcpLensEntry>,
}

impl LcpParseState {
    fn parse_finite_f32(field: &'static str, val: &str) -> Result<f32, LcpError> {
        let parsed = val
            .trim()
            .parse::<f32>()
            .map_err(|_| LcpError::InvalidNumber {
                field,
                value: val.to_owned(),
            })?;
        if !parsed.is_finite() {
            return Err(LcpError::InvalidNumber {
                field,
                value: val.to_owned(),
            });
        }
        Ok(parsed)
    }

    fn enter_tag(&mut self, local: &str) {
        self.current_tag.clear();
        self.current_tag.push_str(local);
        match local {
            "li" | "Description" => {
                if !self.in_entry {
                    self.in_entry = true;
                    self.entry_has_optics = false;
                    self.entry = LcpLensEntry::default();
                }
            }
            "PerspectiveModel" | "FisheyeModel" => self.section = LcpSection::Perspective,
            "ChromaticRedGreenModel" => self.section = LcpSection::ChromaticRedGreen,
            "ChromaticBlueGreenModel" => self.section = LcpSection::ChromaticBlueGreen,
            "VignetteModel" => self.section = LcpSection::Vignette,
            _ => {}
        }
    }

    fn leave_tag(&mut self, local: &str) -> Result<(), LcpError> {
        match local {
            "PerspectiveModel"
            | "FisheyeModel"
            | "ChromaticRedGreenModel"
            | "ChromaticBlueGreenModel"
            | "VignetteModel" => {
                self.section = LcpSection::Root;
            }
            "li" | "Description" => {
                if self.in_entry && self.entry_has_optics {
                    if self.entries.len() >= MAX_LCP_ENTRIES {
                        return Err(LcpError::TooManyEntries {
                            max: MAX_LCP_ENTRIES,
                        });
                    }
                    self.entries.push(self.entry);
                }
                self.in_entry = false;
                self.entry_has_optics = false;
                self.entry = LcpLensEntry::default();
            }
            _ => {}
        }
        self.current_tag.clear();
        Ok(())
    }

    fn apply_field(&mut self, key: &str, val: &str) -> Result<(), LcpError> {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        match key {
            "Make" if self.make.is_empty() => self.make = trimmed.to_owned(),
            "Model" if self.model.is_empty() => self.model = trimmed.to_owned(),
            "Lens" if self.lens.is_empty() => self.lens = trimmed.to_owned(),
            "LensPrettyName" if self.lens_pretty_name.is_empty() => {
                self.lens_pretty_name = trimmed.to_owned();
            }
            "FocalLength" => {
                self.entry.focal_length_mm = Self::parse_finite_f32("FocalLength", trimmed)?;
                self.entry_has_optics = true;
            }
            "FocusDistance" => {
                self.entry.focus_distance_m = Self::parse_finite_f32("FocusDistance", trimmed)?;
            }
            "ApertureValue" => {
                self.entry.aperture = Self::parse_finite_f32("ApertureValue", trimmed)?;
            }
            "RadialDistortParam1" => {
                let v = Self::parse_finite_f32("RadialDistortParam1", trimmed)?;
                self.entry_has_optics = true;
                match self.section {
                    LcpSection::ChromaticRedGreen => self.entry.lateral_ca.scale_r = 1.0 + v,
                    LcpSection::ChromaticBlueGreen => self.entry.lateral_ca.scale_b = 1.0 + v,
                    LcpSection::Root | LcpSection::Perspective | LcpSection::Vignette => {
                        self.entry.distortion.k1 = v;
                    }
                }
            }
            "RadialDistortParam2" => {
                let v = Self::parse_finite_f32("RadialDistortParam2", trimmed)?;
                self.entry_has_optics = true;
                if matches!(self.section, LcpSection::Root | LcpSection::Perspective) {
                    self.entry.distortion.k2 = v;
                }
            }
            "RadialDistortParam3" => {
                let v = Self::parse_finite_f32("RadialDistortParam3", trimmed)?;
                self.entry_has_optics = true;
                if matches!(self.section, LcpSection::Root | LcpSection::Perspective) {
                    self.entry.distortion.k3 = v;
                }
            }
            "VignetteModelParam1" => {
                self.entry.vignette.v1 = Self::parse_finite_f32("VignetteModelParam1", trimmed)?;
                self.entry_has_optics = true;
            }
            "VignetteModelParam2" => {
                self.entry.vignette.v2 = Self::parse_finite_f32("VignetteModelParam2", trimmed)?;
                self.entry_has_optics = true;
            }
            "VignetteModelParam3" => {
                self.entry.vignette.v3 = Self::parse_finite_f32("VignetteModelParam3", trimmed)?;
                self.entry_has_optics = true;
            }
            "ScaleFactor" => {
                let v = Self::parse_finite_f32("ScaleFactor", trimmed)?;
                self.entry_has_optics = true;
                match self.section {
                    LcpSection::ChromaticRedGreen => self.entry.lateral_ca.scale_r = v,
                    LcpSection::ChromaticBlueGreen => self.entry.lateral_ca.scale_b = v,
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn apply_attributes(&mut self, e: &BytesStart<'_>) -> Result<(), LcpError> {
        for attr_res in e.attributes() {
            let attr = attr_res.map_err(|err| LcpError::Xml(err.to_string()))?;
            let key_bytes = attr.key.local_name();
            let key_str = std::str::from_utf8(key_bytes.as_ref())
                .map_err(|err| LcpError::Xml(err.to_string()))?;
            let val_str = std::str::from_utf8(attr.value.as_ref())
                .map_err(|err| LcpError::Xml(err.to_string()))?;
            self.apply_field(key_str, val_str)?;
        }
        Ok(())
    }
}

impl LcpProfile {
    /// Parses an Adobe `.lcp` XML string with strict anti-DoS limits.
    pub fn from_xml_str(xml: &str) -> Result<Self, LcpError> {
        if xml.len() > MAX_LCP_BYTES {
            return Err(LcpError::FileTooLarge {
                size: xml.len(),
                max: MAX_LCP_BYTES,
            });
        }

        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(true);
        let mut buf = Vec::new();
        let mut state = LcpParseState::default();

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(e)) => {
                    state.depth += 1;
                    if state.depth > MAX_XML_DEPTH {
                        return Err(LcpError::NestingTooDeep { max: MAX_XML_DEPTH });
                    }
                    let tag = std::str::from_utf8(e.local_name().as_ref())
                        .map_err(|err| LcpError::Xml(err.to_string()))?
                        .to_owned();
                    state.enter_tag(&tag);
                    state.apply_attributes(&e)?;
                }
                Ok(Event::Empty(e)) => {
                    state.depth += 1;
                    if state.depth > MAX_XML_DEPTH {
                        return Err(LcpError::NestingTooDeep { max: MAX_XML_DEPTH });
                    }
                    let tag = std::str::from_utf8(e.local_name().as_ref())
                        .map_err(|err| LcpError::Xml(err.to_string()))?
                        .to_owned();
                    state.enter_tag(&tag);
                    state.apply_attributes(&e)?;
                    state.leave_tag(&tag)?;
                    state.depth = state.depth.saturating_sub(1);
                }
                Ok(Event::End(e)) => {
                    let tag = std::str::from_utf8(e.local_name().as_ref())
                        .map_err(|err| LcpError::Xml(err.to_string()))?
                        .to_owned();
                    state.leave_tag(&tag)?;
                    state.depth = state.depth.saturating_sub(1);
                }
                Ok(Event::Text(t)) => {
                    let text = std::str::from_utf8(t.as_ref())
                        .map_err(|err| LcpError::Xml(err.to_string()))?;
                    let tag = state.current_tag.clone();
                    if !tag.is_empty() {
                        state.apply_field(&tag, text)?;
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(err) => return Err(LcpError::Xml(err.to_string())),
            }
            buf.clear();
        }

        if state.entries.is_empty() {
            return Err(LcpError::EmptyProfile);
        }

        state.entries.sort_by(|a, b| {
            a.focal_length_mm
                .partial_cmp(&b.focal_length_mm)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        Ok(Self {
            make: state.make,
            model: state.model,
            lens: state.lens,
            lens_pretty_name: state.lens_pretty_name,
            entries: state.entries,
        })
    }

    /// Loads and parses an Adobe `.lcp` file from disk using bounded TOCTOU-safe reading.
    pub fn from_file(path: &Path) -> Result<Self, LcpError> {
        use std::io::Read as _;

        let file = fs::File::open(path)?;
        let mut bytes = Vec::new();
        file.take(MAX_LCP_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_LCP_BYTES {
            return Err(LcpError::FileTooLarge {
                size: bytes.len(),
                max: MAX_LCP_BYTES,
            });
        }
        let xml = String::from_utf8(bytes).map_err(|e| LcpError::Xml(e.to_string()))?;
        Self::from_xml_str(&xml)
    }

    /// Returns a human-readable display name for UI presentation.
    #[must_use]
    pub fn display_name(&self) -> &str {
        if !self.lens_pretty_name.is_empty() {
            &self.lens_pretty_name
        } else if !self.lens.is_empty() {
            &self.lens
        } else if !self.model.is_empty() {
            &self.model
        } else {
            "Adobe LCP Profile"
        }
    }

    /// Interpolates calibrated distortion, vignette, and lateral CA parameters for `focal_length_mm`.
    #[must_use]
    pub fn interpolate_model(&self, focal_length_mm: Option<f32>) -> OpticalCorrectionModel {
        let Some(first) = self.entries.first() else {
            return OpticalCorrectionModel::default();
        };
        let Some(target_fl) = focal_length_mm.filter(|v| v.is_finite() && *v > 0.0) else {
            return entry_to_model(first);
        };
        if self.entries.len() == 1 || target_fl <= first.focal_length_mm {
            return entry_to_model(first);
        }
        let Some(last) = self.entries.last() else {
            return entry_to_model(first);
        };
        if target_fl >= last.focal_length_mm {
            return entry_to_model(last);
        }

        for pair in self.entries.windows(2) {
            let (lo, hi) = (pair[0], pair[1]);
            if target_fl >= lo.focal_length_mm && target_fl <= hi.focal_length_mm {
                let span = (hi.focal_length_mm - lo.focal_length_mm).max(1e-6);
                let t = ((target_fl - lo.focal_length_mm) / span).clamp(0.0, 1.0);
                return lerp_model(&entry_to_model(&lo), &entry_to_model(&hi), t);
            }
        }
        entry_to_model(first)
    }

    /// Generates a Stage 4 `UvLutTable` from this `.lcp` profile at the requested focal length.
    #[must_use]
    pub fn to_uv_lut(&self, focal_length_mm: Option<f32>, dimension: usize) -> UvLutTable {
        let model = self.interpolate_model(focal_length_mm);
        UvLutGenerator::generate(&model, dimension)
    }
}

fn entry_to_model(entry: &LcpLensEntry) -> OpticalCorrectionModel {
    OpticalCorrectionModel {
        distortion: entry.distortion,
        lateral_ca: entry.lateral_ca,
        vignette: entry.vignette,
    }
}

fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_model(
    a: &OpticalCorrectionModel,
    b: &OpticalCorrectionModel,
    t: f32,
) -> OpticalCorrectionModel {
    OpticalCorrectionModel {
        distortion: DistortionPoly {
            k1: lerp_f32(a.distortion.k1, b.distortion.k1, t),
            k2: lerp_f32(a.distortion.k2, b.distortion.k2, t),
            k3: lerp_f32(a.distortion.k3, b.distortion.k3, t),
        },
        lateral_ca: LateralTca {
            scale_r: lerp_f32(a.lateral_ca.scale_r, b.lateral_ca.scale_r, t),
            scale_b: lerp_f32(a.lateral_ca.scale_b, b.lateral_ca.scale_b, t),
        },
        vignette: RadialVignette {
            v1: lerp_f32(a.vignette.v1, b.vignette.v1, t),
            v2: lerp_f32(a.vignette.v2, b.vignette.v2, t),
            v3: lerp_f32(a.vignette.v3, b.vignette.v3, t),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_LCP_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description xmlns:stCamera="http://ns.adobe.com/photoshop/1.0/camera-profile">
      <stCamera:CameraProfiles>
        <rdf:Seq>
          <rdf:li stCamera:Make="SONY" stCamera:Model="ILCE-7M4" stCamera:Lens="FE 24-70mm F2.8 GM II" stCamera:LensPrettyName="Sony FE 24-70mm f/2.8 GM II" stCamera:FocalLength="24.0" stCamera:FocusDistance="3.0" stCamera:ApertureValue="2.8">
            <stCamera:PerspectiveModel stCamera:RadialDistortParam1="-0.08" stCamera:RadialDistortParam2="0.02" stCamera:RadialDistortParam3="-0.005" />
            <stCamera:VignetteModel stCamera:VignetteModelParam1="-0.40" stCamera:VignetteModelParam2="0.10" stCamera:VignetteModelParam3="0.0" />
            <stCamera:ChromaticRedGreenModel stCamera:ScaleFactor="1.0012" />
            <stCamera:ChromaticBlueGreenModel stCamera:ScaleFactor="0.9988" />
          </rdf:li>
          <rdf:li>
            <stCamera:FocalLength>70.0</stCamera:FocalLength>
            <stCamera:PerspectiveModel>
              <stCamera:RadialDistortParam1>0.04</stCamera:RadialDistortParam1>
              <stCamera:RadialDistortParam2>0.0</stCamera:RadialDistortParam2>
            </stCamera:PerspectiveModel>
            <stCamera:VignetteModel>
              <stCamera:VignetteModelParam1>-0.20</stCamera:VignetteModelParam1>
            </stCamera:VignetteModel>
          </rdf:li>
        </rdf:Seq>
      </stCamera:CameraProfiles>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#;

    #[test]
    fn parses_valid_lcp_and_interpolates_focal_length() -> Result<(), LcpError> {
        let profile = LcpProfile::from_xml_str(SAMPLE_LCP_XML)?;
        assert_eq!(profile.display_name(), "Sony FE 24-70mm f/2.8 GM II");
        assert_eq!(profile.entries.len(), 2);

        let mid = profile.interpolate_model(Some(47.0));
        assert!((mid.distortion.k1 - (-0.02)).abs() < 1e-4);
        assert!((mid.vignette.v1 - (-0.30)).abs() < 1e-4);

        let lut = profile.to_uv_lut(Some(24.0), 32);
        assert_eq!(lut.dimension, 32);
        Ok(())
    }

    #[test]
    fn rejects_excessive_nesting_depth_anti_dos() {
        let mut xml = String::new();
        for _ in 0..70 {
            xml.push_str("<a>");
        }
        for _ in 0..70 {
            xml.push_str("</a>");
        }
        let err = LcpProfile::from_xml_str(&xml);
        assert!(matches!(err, Err(LcpError::NestingTooDeep { .. })));
    }

    #[test]
    fn rejects_nan_and_empty_lcp() {
        let nan_xml = r#"<rdf:RDF><rdf:li stCamera:FocalLength="NaN" /></rdf:RDF>"#;
        assert!(matches!(
            LcpProfile::from_xml_str(nan_xml),
            Err(LcpError::InvalidNumber { .. })
        ));
        assert!(matches!(
            LcpProfile::from_xml_str("<rdf:RDF />"),
            Err(LcpError::EmptyProfile)
        ));
    }

    #[test]
    fn rejects_too_many_entries_and_oversized_file() -> Result<(), Box<dyn std::error::Error>> {
        let mut xml = String::from("<rdf:RDF>");
        for _ in 0..=MAX_LCP_ENTRIES {
            xml.push_str("<rdf:li stCamera:FocalLength=\"35.0\" />");
        }
        xml.push_str("</rdf:RDF>");
        assert!(matches!(
            LcpProfile::from_xml_str(&xml),
            Err(LcpError::TooManyEntries { .. })
        ));

        let dir = std::env::temp_dir().join("rraw_lcp_test_bounds");
        fs::create_dir_all(&dir)?;
        let big_path = dir.join("oversized.lcp");
        let big = vec![b' '; MAX_LCP_BYTES + 1];
        fs::write(&big_path, &big)?;
        let err = LcpProfile::from_file(&big_path);
        let _ = fs::remove_file(&big_path);
        assert!(matches!(err, Err(LcpError::FileTooLarge { .. })));

        let ok_path = dir.join("valid.lcp");
        fs::write(&ok_path, SAMPLE_LCP_XML)?;
        let loaded = LcpProfile::from_file(&ok_path)?;
        let _ = fs::remove_file(&ok_path);
        let _ = fs::remove_dir(&dir);
        assert_eq!(loaded.entries.len(), 2);
        assert_eq!(loaded.interpolate_model(None).distortion.k1, -0.08);
        Ok(())
    }
}
