#![forbid(unsafe_code)]

//! Pure-Rust PDF 1.4 contact sheet generator.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};

use crate::ExportError;

/// Supported physical page dimensions for contact sheet PDFs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContactSheetPageSize {
    #[default]
    A4,
    Letter,
}

impl ContactSheetPageSize {
    const fn dimensions_pt(self) -> (f32, f32) {
        match self {
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
        }
    }
}

/// Layout and rendering configuration for a PDF contact sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactSheetConfig {
    pub columns: usize,
    pub rows: usize,
    pub page_size: ContactSheetPageSize,
    pub margin_pt: f32,
    pub title: String,
    pub watermark_text: Option<String>,
    pub jpeg_quality: u8,
}

impl Default for ContactSheetConfig {
    fn default() -> Self {
        Self {
            columns: 3,
            rows: 4,
            page_size: ContactSheetPageSize::A4,
            margin_pt: 36.0,
            title: "Rraw Contact Sheet".to_owned(),
            watermark_text: None,
            jpeg_quality: 82,
        }
    }
}

/// Single thumbnail entry placed in a contact sheet grid cell.
#[derive(Debug, Clone)]
pub struct ContactSheetItem {
    pub filename: String,
    pub exif_caption: String,
    pub width: usize,
    pub height: usize,
    pub rgb_u8: Vec<u8>,
}

struct EncodedPageImage<'a> {
    width: usize,
    height: usize,
    jpeg: &'a [u8],
}

fn escape_pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for b in s.bytes() {
        match b {
            b'(' => out.push_str(r"\("),
            b')' => out.push_str(r"\)"),
            b'\\' => out.push_str(r"\\"),
            0x20..=0x7E => out.push(b as char),
            _ => out.push('?'),
        }
    }
    out
}

fn encode_item_jpeg(item: &ContactSheetItem, quality: u8) -> Result<Vec<u8>, ExportError> {
    let expected = item.width.saturating_mul(item.height).saturating_mul(3);
    if item.width == 0 || item.height == 0 || item.rgb_u8.len() != expected {
        return Err(ExportError::BufferLengthMismatch {
            expected,
            actual: item.rgb_u8.len(),
        });
    }
    let mut jpeg_buf = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg_buf, quality.clamp(1, 100))
        .write_image(
            &item.rgb_u8,
            item.width as u32,
            item.height as u32,
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| ExportError::EncodingError(e.to_string()))?;
    Ok(jpeg_buf)
}

fn build_page_content(
    page_items: &[&ContactSheetItem],
    page_idx: usize,
    total_pages: usize,
    config: &ContactSheetConfig,
    cols: usize,
    rows: usize,
) -> String {
    let (page_w, page_h) = config.page_size.dimensions_pt();
    let margin = config.margin_pt.clamp(12.0, 96.0);
    let mut content = String::new();

    let _ = writeln!(
        content,
        "BT /F1 14 Tf {margin:.2} {:.2} Td ({}) Tj ET",
        page_h - margin - 4.0,
        escape_pdf_string(&config.title)
    );
    let _ = writeln!(
        content,
        "BT /F1 9 Tf {:.2} {:.2} Td (Page {}/{}) Tj ET",
        page_w - margin - 64.0,
        page_h - margin - 4.0,
        page_idx + 1,
        total_pages
    );
    if let Some(wm) = config.watermark_text.as_deref().filter(|s| !s.is_empty()) {
        let _ = writeln!(
            content,
            "q 0.55 0.55 0.55 rg BT /F1 10 Tf {margin:.2} {:.2} Td ({}) Tj ET Q",
            margin * 0.45,
            escape_pdf_string(wm)
        );
    }

    let header_h = 24.0_f32;
    let usable_w = (page_w - 2.0 * margin).max(32.0);
    let usable_h = (page_h - 2.0 * margin - header_h).max(32.0);
    let cell_w = usable_w / cols as f32;
    let cell_h = usable_h / rows as f32;
    let label_h = (cell_h * 0.22).clamp(18.0, 32.0);
    let thumb_max_w = (cell_w - 8.0).max(8.0);
    let thumb_max_h = (cell_h - label_h - 6.0).max(8.0);

    for (local_idx, item) in page_items.iter().enumerate() {
        let col = local_idx % cols;
        let row = local_idx / cols;
        let cell_x = margin + col as f32 * cell_w;
        let cell_y = margin + (rows - 1 - row) as f32 * cell_h;

        let scale = (thumb_max_w / item.width as f32).min(thumb_max_h / item.height as f32);
        let draw_w = item.width as f32 * scale;
        let draw_h = item.height as f32 * scale;
        let draw_x = cell_x + (cell_w - draw_w) * 0.5;
        let draw_y = cell_y + label_h + (thumb_max_h - draw_h) * 0.5;

        let _ = writeln!(
            content,
            "q {draw_w:.2} 0 0 {draw_h:.2} {draw_x:.2} {draw_y:.2} cm /Im{local_idx} Do Q"
        );
        let _ = writeln!(
            content,
            "BT /F1 7 Tf {:.2} {:.2} Td ({}) Tj ET",
            cell_x + 4.0,
            cell_y + label_h - 9.0,
            escape_pdf_string(&item.filename)
        );
        if !item.exif_caption.is_empty() {
            let _ = writeln!(
                content,
                "BT /F1 6 Tf {:.2} {:.2} Td ({}) Tj ET",
                cell_x + 4.0,
                cell_y + label_h - 18.0,
                escape_pdf_string(&item.exif_caption)
            );
        }
    }

    content
}

fn assemble_pdf(
    pages: &[(String, Vec<EncodedPageImage<'_>>)],
    page_w: f32,
    page_h: f32,
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(8192);
    buf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut page_obj_ids = Vec::with_capacity(pages.len());
    let mut next_id = 4_u32;
    for (_, images) in pages {
        page_obj_ids.push(next_id);
        next_id += 2 + images.len() as u32;
    }

    let mut offsets = Vec::with_capacity(next_id as usize);
    offsets.push(buf.len());
    buf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    let kids = page_obj_ids
        .iter()
        .map(|id| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    offsets.push(buf.len());
    buf.extend_from_slice(
        format!(
            "2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {} >>\nendobj\n",
            pages.len()
        )
        .as_bytes(),
    );

    offsets.push(buf.len());
    buf.extend_from_slice(
        b"3 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
    );

    let mut cur_id = 4_u32;
    for (content, images) in pages {
        let page_id = cur_id;
        let content_id = cur_id + 1;
        cur_id += 2;

        let mut xobj_refs = String::new();
        let mut img_ids = Vec::with_capacity(images.len());
        for idx in 0..images.len() {
            let img_id = cur_id;
            cur_id += 1;
            img_ids.push(img_id);
            let _ = write!(xobj_refs, "/Im{idx} {img_id} 0 R ");
        }

        offsets.push(buf.len());
        buf.extend_from_slice(
            format!(
                "{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2} {page_h:.2}] /Resources << /Font << /F1 3 0 R >> /XObject << {} >> >> /Contents {content_id} 0 R >>\nendobj\n",
                xobj_refs.trim_end()
            )
            .as_bytes(),
        );

        let content_bytes = content.as_bytes();
        offsets.push(buf.len());
        buf.extend_from_slice(
            format!(
                "{content_id} 0 obj\n<< /Length {} >>\nstream\n",
                content_bytes.len()
            )
            .as_bytes(),
        );
        buf.extend_from_slice(content_bytes);
        buf.extend_from_slice(b"\nendstream\nendobj\n");

        for (img_id, image) in img_ids.into_iter().zip(images.iter()) {
            offsets.push(buf.len());
            buf.extend_from_slice(
                format!(
                    "{img_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                    image.width,
                    image.height,
                    image.jpeg.len()
                )
                .as_bytes(),
            );
            buf.extend_from_slice(image.jpeg);
            buf.extend_from_slice(b"\nendstream\nendobj\n");
        }
    }

    let xref_offset = buf.len();
    let total_objects = offsets.len() + 1;
    let _ = writeln!(buf, "xref\n0 {total_objects}");
    buf.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets {
        buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    buf.extend_from_slice(
        format!(
            "trailer\n<< /Size {total_objects} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
        )
        .as_bytes(),
    );
    buf
}

/// Renders a multi-page PDF 1.4 contact sheet into an in-memory byte vector.
pub fn render_contact_sheet_pdf(
    items: &[ContactSheetItem],
    config: &ContactSheetConfig,
) -> Result<Vec<u8>, ExportError> {
    let cols = config.columns.clamp(1, 8);
    let rows = config.rows.clamp(1, 10);
    let per_page = cols * rows;

    let mut encoded_jpegs = Vec::with_capacity(items.len());
    for item in items {
        encoded_jpegs.push(encode_item_jpeg(item, config.jpeg_quality)?);
    }

    let total_pages = if items.is_empty() {
        1
    } else {
        items.len().div_ceil(per_page)
    };
    let mut pages = Vec::with_capacity(total_pages);
    if items.is_empty() {
        pages.push((
            build_page_content(&[], 0, 1, config, cols, rows),
            Vec::new(),
        ));
    } else {
        for (page_idx, chunk) in items.chunks(per_page).enumerate() {
            let start = page_idx * per_page;
            let refs: Vec<&ContactSheetItem> = chunk.iter().collect();
            let content = build_page_content(&refs, page_idx, total_pages, config, cols, rows);
            let images = chunk
                .iter()
                .enumerate()
                .map(|(offset, item)| EncodedPageImage {
                    width: item.width,
                    height: item.height,
                    jpeg: &encoded_jpegs[start + offset],
                })
                .collect();
            pages.push((content, images));
        }
    }

    let (page_w, page_h) = config.page_size.dimensions_pt();
    Ok(assemble_pdf(&pages, page_w, page_h))
}

/// Renders and writes a PDF 1.4 contact sheet atomically to `path`.
pub fn write_contact_sheet_pdf(
    path: &Path,
    items: &[ContactSheetItem],
    config: &ContactSheetConfig,
) -> Result<(), ExportError> {
    let pdf_bytes = render_contact_sheet_pdf(items, config)?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.rraw_tmp_{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("contact_sheet"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    let write_res = (|| -> Result<(), ExportError> {
        let file = File::create(&tmp_path)?;
        let mut writer = BufWriter::new(file);
        writer.write_all(&pdf_bytes)?;
        writer.flush()?;
        writer
            .into_inner()
            .map_err(|e| ExportError::Io(e.into_error()))?
            .sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ExportError::Io(err));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item(name: &str, w: usize, h: usize) -> ContactSheetItem {
        ContactSheetItem {
            filename: name.to_owned(),
            exif_caption: "ISO 200 · f/2.8 · 1/125s · 35mm".to_owned(),
            width: w,
            height: h,
            rgb_u8: vec![128; w * h * 3],
        }
    }

    #[test]
    fn renders_valid_multipage_pdf_with_xref_and_eof() -> Result<(), Box<dyn std::error::Error>> {
        let items: Vec<ContactSheetItem> = (0..5)
            .map(|i| sample_item(&format!("DSC_{i:04}.ARW (test)"), 16, 12))
            .collect();
        let cfg = ContactSheetConfig {
            columns: 2,
            rows: 2,
            watermark_text: Some("PROOF".to_owned()),
            ..Default::default()
        };
        let bytes = render_contact_sheet_pdf(&items, &cfg)?;
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("%PDF-1.4\n"));
        assert!(text.contains("/Count 2"));
        assert!(text.contains("/Filter /DCTDecode"));
        assert!(text.contains(r"\(test\)"));
        assert!(text.contains("PROOF"));
        assert!(text.contains("\nxref\n0 "));
        assert!(text.ends_with("%%EOF\n"));
        Ok(())
    }

    #[test]
    fn empty_items_produces_single_blank_page() -> Result<(), Box<dyn std::error::Error>> {
        let bytes = render_contact_sheet_pdf(&[], &ContactSheetConfig::default())?;
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Count 1"));
        assert!(text.contains("Page 1/1"));
        Ok(())
    }

    #[test]
    fn rejects_invalid_buffer_dimensions() {
        let bad = ContactSheetItem {
            filename: "bad.dng".to_owned(),
            exif_caption: String::new(),
            width: 8,
            height: 8,
            rgb_u8: vec![0; 10],
        };
        let err = render_contact_sheet_pdf(&[bad], &ContactSheetConfig::default());
        assert!(matches!(err, Err(ExportError::BufferLengthMismatch { .. })));
    }
}
