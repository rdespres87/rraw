#![forbid(unsafe_code)]

//! Background worker orchestration for pure-Rust PDF contact sheet export.

use std::path::{Path, PathBuf};

use crate::app::RrawApp;
use crate::preview::*;
use crate::state::*;

impl RrawApp {
    /// Collects filmstrip-ordered photos and spawns the background PDF contact sheet worker.
    pub(super) fn spawn_background_contact_sheet_export(&mut self) -> Result<(), String> {
        let visible_filmstrip: Vec<PathBuf> = self
            .library
            .directory_entries
            .iter()
            .filter(|p| self.matches_active_filter(p))
            .cloned()
            .collect();
        let selected_in_filmstrip: Vec<PathBuf> = visible_filmstrip
            .iter()
            .filter(|p| self.library.selection.selected_photos.contains(*p))
            .cloned()
            .collect();
        let mut photos = if !selected_in_filmstrip.is_empty() {
            selected_in_filmstrip
        } else if !visible_filmstrip.is_empty() {
            visible_filmstrip
        } else {
            let mut fallback: Vec<PathBuf> = self
                .library
                .selection
                .selected_photos
                .iter()
                .filter(|p| self.matches_active_filter(p))
                .cloned()
                .collect();
            fallback.sort();
            fallback
        };
        if photos.is_empty() {
            if let Some(loaded) = &self.session.loaded_photo {
                photos.push(loaded.path.clone());
            } else {
                return Err("No photos available for contact sheet.".to_string());
            }
        }

        let base_dest = self
            .export
            .config
            .custom_dir
            .clone()
            .or_else(|| self.library.current_directory.clone())
            .or_else(|| {
                self.session
                    .loaded_photo
                    .as_ref()
                    .and_then(|p| p.path.parent().map(Path::to_path_buf))
            })
            .unwrap_or_else(|| {
                photos
                    .first()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
                    .unwrap_or_else(|| PathBuf::from("."))
            });
        let final_dest = if self.export.config.use_subfolder
            && !self.export.config.subfolder.trim().is_empty()
        {
            base_dest.join(self.export.config.subfolder.trim())
        } else {
            base_dest
        };
        let _ = std::fs::create_dir_all(&final_dest);
        let pdf_path = final_dest.join("contact_sheet.pdf");

        let config = rraw_export::ContactSheetConfig {
            columns: self.export.config.contact_sheet_columns,
            rows: self.export.config.contact_sheet_rows,
            page_size: rraw_export::ContactSheetPageSize::A4,
            title: self.export.config.contact_sheet_title.clone(),
            watermark_text: if self.export.config.watermark_enabled {
                Some(self.export.config.watermark_text.clone())
            } else {
                None
            },
            ..rraw_export::ContactSheetConfig::default()
        };
        let tx = self.workers.export_sender.clone();
        let cancel = self.workers.reset_export_cancel();

        std::thread::spawn(move || {
            let total = photos.len().max(1);
            let mut sheet_items = Vec::with_capacity(photos.len());
            for (idx, path) in photos.iter().enumerate() {
                if Self::is_export_cancelled(&cancel, &tx) {
                    return;
                }
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("photo")
                    .to_owned();
                let _ = tx.send((
                    (idx as f32) / (total as f32),
                    format!("Contact sheet: {fname} ({}/{total})", idx + 1),
                    None,
                ));
                if let Some(payload) = decode_photo_file_payload(path, false, 0) {
                    let grading = load_photo_sidecars(path).0.unwrap_or_default();
                    let base = Self::build_export_base_with_method_static(
                        ExportScaleMode::CustomLongEdge(320),
                        &payload.cfa,
                        payload.linear_rgb.as_ref(),
                        &payload.base_preview,
                        grading.denoise_sharpen.demosaic_algorithm.to_core_method(),
                    );
                    let (w, h, buf) =
                        render_export_image_with_depth(&base, &grading, 1.0, ExportBitDepth::Bits8);
                    let pv = &payload.photo_view;
                    let caption = format!(
                        "ISO {} | {} | {} | {}",
                        pv.iso, pv.aperture_str, pv.shutter_str, pv.focal_length_str
                    );
                    sheet_items.push(rraw_export::ContactSheetItem {
                        filename: fname,
                        exif_caption: caption,
                        width: w,
                        height: h,
                        rgb_u8: buf.as_u8_slice().unwrap_or(&[]).to_vec(),
                    });
                }
            }
            if Self::is_export_cancelled(&cancel, &tx) {
                return;
            }
            match rraw_export::write_contact_sheet_pdf(&pdf_path, &sheet_items, &config) {
                Ok(()) => {
                    let _ = tx.send((
                        1.0,
                        format!("Contact sheet PDF saved: {}", pdf_path.display()),
                        Some(Ok(pdf_path)),
                    ));
                }
                Err(e) => {
                    let msg = e.to_string();
                    let _ = tx.send((1.0, format!("Error: {msg}"), Some(Err(msg))));
                }
            }
        });
        Ok(())
    }
}
