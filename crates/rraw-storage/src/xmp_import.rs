#![forbid(unsafe_code)]

//! Read-only XMP sidecar parser (`xmp:Rating`, `xmp:Label`, `dc:subject`, `lr:hierarchicalSubject`).
//!
//! Rraw never writes or mutates third-party `.xmp` sidecars on disk; parsed metadata is
//! imported into `.rraw.json` and the local SQLite DAM cache on demand.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use rraw_core::ColorLabel;

use crate::error::StorageError;

/// Maximum XMP sidecar size accepted to guard against malformed or adversarial payloads (2 MiB).
pub const MAX_XMP_BYTES: usize = 2 * 1024 * 1024;
/// Maximum number of keywords retained per XMP sidecar.
pub const MAX_KEYWORDS: usize = 256;
/// Maximum byte length of a single keyword token.
pub const MAX_KEYWORD_LEN: usize = 256;

/// Read-only metadata extracted from an adjacent `.xmp` sidecar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XmpMetadata {
    pub rating: Option<u8>,
    pub label: Option<ColorLabel>,
    pub keywords: Vec<String>,
}

/// Locates an adjacent `.xmp` sidecar for `raw_path` without modifying disk state.
#[must_use]
pub fn find_xmp_sidecar(raw_path: &Path) -> Option<PathBuf> {
    let parent = raw_path.parent()?;
    let stem = raw_path.file_stem()?.to_string_lossy();
    let file_name = raw_path.file_name()?.to_string_lossy();

    let candidates = [
        format!("{stem}.xmp"),
        format!("{stem}.XMP"),
        format!("{file_name}.xmp"),
        format!("{file_name}.XMP"),
    ];

    for name in &candidates {
        let path = parent.join(name);
        if path.is_file() {
            return Some(path);
        }
    }

    None
}

/// Reads and parses an adjacent `.xmp` sidecar if present and within anti-DoS bounds.
#[must_use]
pub fn read_xmp_sidecar(raw_path: &Path) -> Option<XmpMetadata> {
    use std::io::Read as _;

    let sidecar = find_xmp_sidecar(raw_path)?;
    let file = fs::File::open(&sidecar).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_XMP_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_XMP_BYTES {
        return None;
    }
    let content = String::from_utf8(buf).ok()?;
    parse_xmp_str(&content).ok()
}

fn parse_rating(s: &str) -> Option<u8> {
    let val: i32 = s.trim().parse().ok()?;
    if val < 0 {
        return None;
    }
    Some(val.min(5) as u8)
}

fn parse_label(s: &str) -> Option<ColorLabel> {
    match s.trim().to_ascii_lowercase().as_str() {
        "red" | "rouge" => Some(ColorLabel::Red),
        "yellow" | "jaune" => Some(ColorLabel::Yellow),
        "green" | "vert" => Some(ColorLabel::Green),
        "blue" | "bleu" => Some(ColorLabel::Blue),
        "purple" | "violet" => Some(ColorLabel::Purple),
        "none" => Some(ColorLabel::None),
        _ => None,
    }
}

fn parse_description_attrs(e: &BytesStart<'_>, meta: &mut XmpMetadata) {
    for attr in e.attributes().flatten() {
        let key = attr.key.local_name();
        let key_bytes = key.as_ref();
        let val = std::str::from_utf8(attr.value.as_ref()).unwrap_or("");
        if key_bytes.eq_ignore_ascii_case(b"rating") {
            if let Some(r) = parse_rating(val) {
                meta.rating = Some(r);
            }
        } else if key_bytes.eq_ignore_ascii_case(b"label") {
            if let Some(l) = parse_label(val) {
                meta.label = Some(l);
            }
        }
    }
}

/// Parses an XMP XML string into [`XmpMetadata`], enforcing strict size and keyword bounds.
pub fn parse_xmp_str(xml: &str) -> Result<XmpMetadata, StorageError> {
    if xml.len() > MAX_XMP_BYTES {
        return Err(StorageError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "XMP payload exceeds maximum size",
        )));
    }

    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut meta = XmpMetadata::default();
    let mut seen: HashSet<String> = HashSet::new();

    let mut in_rating = false;
    let mut in_label = false;
    let mut in_subject = false;
    let mut in_hierarchical_subject = false;
    let mut in_li = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.name();
                let local = name.local_name();
                let local_bytes = local.as_ref();
                if local_bytes.eq_ignore_ascii_case(b"description") {
                    parse_description_attrs(&e, &mut meta);
                } else if local_bytes.eq_ignore_ascii_case(b"rating") {
                    in_rating = true;
                } else if local_bytes.eq_ignore_ascii_case(b"label") {
                    in_label = true;
                } else if local_bytes.eq_ignore_ascii_case(b"subject") {
                    in_subject = true;
                } else if local_bytes.eq_ignore_ascii_case(b"hierarchicalsubject") {
                    in_hierarchical_subject = true;
                } else if local_bytes.eq_ignore_ascii_case(b"li") {
                    in_li = true;
                }
            }
            Ok(Event::Empty(e)) => {
                let name = e.name();
                if name
                    .local_name()
                    .as_ref()
                    .eq_ignore_ascii_case(b"description")
                {
                    parse_description_attrs(&e, &mut meta);
                }
            }
            Ok(Event::Text(t)) => {
                let text = std::str::from_utf8(t.as_ref()).unwrap_or("");
                if in_rating {
                    if let Some(r) = parse_rating(text) {
                        meta.rating = Some(r);
                    }
                } else if in_label {
                    if let Some(l) = parse_label(text) {
                        meta.label = Some(l);
                    }
                } else if (in_subject || in_hierarchical_subject) && in_li {
                    let kw = text.trim();
                    if !kw.is_empty()
                        && kw.len() <= MAX_KEYWORD_LEN
                        && meta.keywords.len() < MAX_KEYWORDS
                        && seen.insert(kw.to_owned())
                    {
                        meta.keywords.push(kw.to_owned());
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                let local = name.local_name();
                let local_bytes = local.as_ref();
                if local_bytes.eq_ignore_ascii_case(b"rating") {
                    in_rating = false;
                } else if local_bytes.eq_ignore_ascii_case(b"label") {
                    in_label = false;
                } else if local_bytes.eq_ignore_ascii_case(b"subject") {
                    in_subject = false;
                } else if local_bytes.eq_ignore_ascii_case(b"hierarchicalsubject") {
                    in_hierarchical_subject = false;
                } else if local_bytes.eq_ignore_ascii_case(b"li") {
                    in_li = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => {
                return Err(StorageError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid XMP XML",
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lightroom_xmp_attributes_and_subject_bags() -> Result<(), Box<dyn std::error::Error>>
    {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <x:xmpmeta xmlns:x="adobe:ns:meta/">
            <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
                <rdf:Description rdf:about=""
                    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
                    xmlns:dc="http://purl.org/dc/elements/1.1/"
                    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
                    xmp:Rating="4"
                    xmp:Label="Red">
                    <dc:subject>
                        <rdf:Bag>
                            <rdf:li>Mountain</rdf:li>
                            <rdf:li>Alps</rdf:li>
                        </rdf:Bag>
                    </dc:subject>
                    <lr:hierarchicalSubject>
                        <rdf:Bag>
                            <rdf:li>Nature|Mountain</rdf:li>
                            <rdf:li>Alps</rdf:li>
                        </rdf:Bag>
                    </lr:hierarchicalSubject>
                </rdf:Description>
            </rdf:RDF>
        </x:xmpmeta>"#;

        let meta = parse_xmp_str(xml)?;
        assert_eq!(meta.rating, Some(4));
        assert_eq!(meta.label, Some(ColorLabel::Red));
        assert_eq!(
            meta.keywords,
            vec![
                "Mountain".to_owned(),
                "Alps".to_owned(),
                "Nature|Mountain".to_owned()
            ]
        );
        Ok(())
    }

    #[test]
    fn parses_child_element_rating_and_french_label() -> Result<(), Box<dyn std::error::Error>> {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <x:xmpmeta xmlns:x="adobe:ns:meta/">
            <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
                <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/">
                    <xmp:Rating>5</xmp:Rating>
                    <xmp:Label>Bleu</xmp:Label>
                </rdf:Description>
            </rdf:RDF>
        </x:xmpmeta>"#;

        let meta = parse_xmp_str(xml)?;
        assert_eq!(meta.rating, Some(5));
        assert_eq!(meta.label, Some(ColorLabel::Blue));
        Ok(())
    }

    #[test]
    fn rejects_oversized_xmp_payload() {
        let mut xml = String::from("<x:xmpmeta>");
        xml.push_str(&"a".repeat(MAX_XMP_BYTES + 100));
        xml.push_str("</x:xmpmeta>");
        assert!(parse_xmp_str(&xml).is_err());
    }

    #[test]
    fn find_xmp_sidecar_resolves_stem_and_full_filename() -> Result<(), Box<dyn std::error::Error>>
    {
        let temp_dir = std::env::temp_dir().join(format!("rraw_xmp_test_{}", std::process::id()));
        fs::create_dir_all(&temp_dir)?;

        let xmp_path = temp_dir.join("IMG_001.xmp");
        fs::write(&xmp_path, "<x:xmpmeta/>")?;

        let found = find_xmp_sidecar(&temp_dir.join("IMG_001.ARW"));
        assert_eq!(found.as_deref(), Some(xmp_path.as_path()));

        let full_xmp = temp_dir.join("IMG_002.NEF.xmp");
        fs::write(&full_xmp, "<x:xmpmeta/>")?;
        let found_full = find_xmp_sidecar(&temp_dir.join("IMG_002.NEF"));
        assert_eq!(found_full.as_deref(), Some(full_xmp.as_path()));

        fs::remove_dir_all(&temp_dir)?;
        Ok(())
    }
}
