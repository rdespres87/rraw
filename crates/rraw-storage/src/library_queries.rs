#![forbid(unsafe_code)]

//! Federated query filters, facet aggregations, and collection records for `GlobalLibraryDb`.

use crate::error::StorageError;
use crate::paths::normalize_path_key;
use rraw_core::{ColorLabel, PickStatus};
use rusqlite::types::Value;
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeMap;
use std::path::Path;

use super::library_db::{
    db_err, label_to_str, pick_to_str, str_to_label, str_to_pick, GlobalLibraryDb,
};

/// Quality and duplicate filter for the federated global library.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LibraryQualityFilter {
    #[default]
    All,
    BlurryOnly,
    DuplicatesOnly,
}

/// Progress counters for background semantic + pHash indexing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SemanticIndexStats {
    pub total_photos: usize,
    pub indexed_photos: usize,
}

/// Multi-criteria query filter for the federated global library.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LibraryQueryFilter {
    pub year: Option<String>,
    pub month: Option<String>,
    pub day: Option<String>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub min_rating: Option<u8>,
    pub color_label: Option<ColorLabel>,
    pub pick_status: Option<PickStatus>,
    pub root_key: Option<String>,
    #[serde(default)]
    pub only_watched_roots: bool,
    #[serde(default)]
    pub rating_exact_zero: bool,
    #[serde(default)]
    pub hide_rejected: bool,
    #[serde(default)]
    pub raw_only: Option<bool>,
    #[serde(default)]
    pub quality_filter: LibraryQualityFilter,
    #[serde(skip)]
    pub semantic_query_embedding: Option<Vec<f32>>,
    #[serde(default)]
    pub blur_threshold: Option<f32>,
    #[serde(default)]
    pub duplicate_hamming_max: Option<u32>,
    pub limit: usize,
    pub offset: usize,
}

/// Full federated photo row returned by `GlobalLibraryDb::query_library_photos`.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryPhotoEntry {
    pub raw_path: String,
    pub folder_key: String,
    pub root_key: String,
    pub camera_make: String,
    pub camera_model: String,
    pub lens_model: String,
    pub date_taken: String,
    pub rating: u8,
    pub pick_status: PickStatus,
    pub color_label: ColorLabel,
    pub file_mtime: i64,
    pub phash: Option<u64>,
    pub sharpness: Option<f32>,
    pub has_semantic_embedding: bool,
    pub semantic_score: Option<f32>,
}

/// Monthly bucket inside a calendar year facet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarMonthCount {
    pub month: String,
    pub count: usize,
    pub days: Vec<(String, usize)>,
}

/// Yearly bucket in the federated library calendar tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarYearCount {
    pub year: String,
    pub count: usize,
    pub months: Vec<CalendarMonthCount>,
}

/// Aggregated facets (calendar, cameras, lenses, total count) across all watched roots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryFacets {
    pub calendar: Vec<CalendarYearCount>,
    pub cameras: Vec<String>,
    pub lenses: Vec<String>,
    pub total_count: usize,
}

/// Registered watched root directory persisted in `library.db`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedRootRecord {
    pub root_key: String,
    pub label: String,
    pub added_at: i64,
    pub last_scan: i64,
}

/// Saved global smart collection across all watched roots.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GlobalCollectionRecord {
    pub id: String,
    pub name: String,
    pub filter: LibraryQueryFilter,
    pub created_at: i64,
}

pub(crate) fn parse_date_parts(date_taken: &str) -> Option<(&str, &str, &str)> {
    let bytes = date_taken.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let sep = bytes[4];
    if (sep != b':' && sep != b'-') || bytes[7] != sep {
        return None;
    }
    let year = std::str::from_utf8(&bytes[0..4]).ok()?;
    let month = std::str::from_utf8(&bytes[5..7]).ok()?;
    let day = std::str::from_utf8(&bytes[8..10]).ok()?;
    if !year.bytes().all(|b| b.is_ascii_digit())
        || !month.bytes().all(|b| b.is_ascii_digit())
        || !day.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((year, month, day))
}

fn build_where_clause(filter: &LibraryQueryFilter) -> (String, Vec<Value>) {
    let mut conditions: Vec<&'static str> = Vec::new();
    let mut values: Vec<Value> = Vec::new();

    if let Some(ref year) = filter.year {
        conditions.push("substr(date_taken, 1, 4) = ?");
        values.push(Value::Text(year.clone()));
    }
    if let Some(ref month) = filter.month {
        conditions.push("substr(date_taken, 6, 2) = ?");
        values.push(Value::Text(month.clone()));
    }
    if let Some(ref day) = filter.day {
        conditions.push("substr(date_taken, 9, 2) = ?");
        values.push(Value::Text(day.clone()));
    }
    if let Some(ref camera_model) = filter.camera_model {
        conditions.push("camera_model = ? COLLATE NOCASE");
        values.push(Value::Text(camera_model.clone()));
    }
    if let Some(ref lens_model) = filter.lens_model {
        conditions.push("lens_model = ? COLLATE NOCASE");
        values.push(Value::Text(lens_model.clone()));
    }
    if filter.rating_exact_zero {
        conditions.push("rating = 0");
    } else if let Some(min_rating) = filter.min_rating {
        conditions.push("rating >= ?");
        values.push(Value::Integer(i64::from(min_rating)));
    }
    if let Some(color_label) = filter.color_label {
        conditions.push("color_label = ?");
        values.push(Value::Text(label_to_str(color_label).to_owned()));
    }
    if filter.hide_rejected {
        conditions.push("pick_status != 'reject'");
    } else if let Some(pick_status) = filter.pick_status {
        conditions.push("pick_status = ?");
        values.push(Value::Text(pick_to_str(pick_status).to_owned()));
    }
    if let Some(ref root_key) = filter.root_key {
        conditions.push("root_key = ?");
        values.push(Value::Text(root_key.clone()));
    }
    if filter.only_watched_roots {
        conditions.push("root_key != ''");
    }
    let raw_ext_sql = "(LOWER(raw_path) LIKE '%.arw' OR LOWER(raw_path) LIKE '%.cr2' OR LOWER(raw_path) LIKE '%.cr3' OR LOWER(raw_path) LIKE '%.nef' OR LOWER(raw_path) LIKE '%.nrw' OR LOWER(raw_path) LIKE '%.dng' OR LOWER(raw_path) LIKE '%.raf' OR LOWER(raw_path) LIKE '%.orf' OR LOWER(raw_path) LIKE '%.rw2' OR LOWER(raw_path) LIKE '%.pef' OR LOWER(raw_path) LIKE '%.srw' OR LOWER(raw_path) LIKE '%.iiq' OR LOWER(raw_path) LIKE '%.x3f')";
    match filter.raw_only {
        Some(true) => conditions.push(raw_ext_sql),
        Some(false) => {
            conditions.push("NOT (LOWER(raw_path) LIKE '%.arw' OR LOWER(raw_path) LIKE '%.cr2' OR LOWER(raw_path) LIKE '%.cr3' OR LOWER(raw_path) LIKE '%.nef' OR LOWER(raw_path) LIKE '%.nrw' OR LOWER(raw_path) LIKE '%.dng' OR LOWER(raw_path) LIKE '%.raf' OR LOWER(raw_path) LIKE '%.orf' OR LOWER(raw_path) LIKE '%.rw2' OR LOWER(raw_path) LIKE '%.pef' OR LOWER(raw_path) LIKE '%.srw' OR LOWER(raw_path) LIKE '%.iiq' OR LOWER(raw_path) LIKE '%.x3f')");
        }
        None => {}
    }

    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };
    (where_clause, values)
}

impl GlobalLibraryDb {
    /// Returns the stored disk `file_mtime` for `photo_path`, or `None` if not yet indexed.
    pub fn get_file_mtime(&self, photo_path: &Path) -> Result<Option<i64>, StorageError> {
        let conn = self.open_reader()?;
        let path_key = normalize_path_key(photo_path);
        conn.query_row(
            "SELECT file_mtime FROM photos WHERE raw_path = ?1",
            params![path_key],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map_err(db_err)
    }

    /// Lists all registered watched root directories sorted by path.
    pub fn list_watched_roots(&self) -> Result<Vec<WatchedRootRecord>, StorageError> {
        let conn = self.open_reader()?;
        let mut stmt = conn
            .prepare(
                "SELECT root_key, label, added_at, last_scan FROM watched_roots ORDER BY root_key ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(WatchedRootRecord {
                    root_key: r.get(0)?,
                    label: r.get(1)?,
                    added_at: r.get(2)?,
                    last_scan: r.get(3)?,
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Lists all saved global collections ordered by creation timestamp descending.
    pub fn list_global_collections(&self) -> Result<Vec<GlobalCollectionRecord>, StorageError> {
        let conn = self.open_reader()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, filter_json, created_at FROM global_collections ORDER BY created_at DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let name: String = r.get(1)?;
                let filter_json: String = r.get(2)?;
                let created_at: i64 = r.get(3)?;
                Ok((id, name, filter_json, created_at))
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, filter_json, created_at) = row.map_err(db_err)?;
            let filter: LibraryQueryFilter = serde_json::from_str(&filter_json)
                .map_err(|e| StorageError::Database(format!("Invalid collection filter: {e}")))?;
            out.push(GlobalCollectionRecord {
                id,
                name,
                filter,
                created_at,
            });
        }
        Ok(out)
    }

    /// Returns `true` if `dir` is registered as an export output folder in `library.db`.
    pub fn is_export_folder(&self, dir: &Path) -> Result<bool, StorageError> {
        let conn = self.open_reader()?;
        let key = normalize_path_key(dir);
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM export_folders WHERE folder_key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(found.is_some())
    }

    /// Removes indexed entries whose `raw_path` no longer exists on disk or lives inside an ignored/export folder.
    pub fn prune_missing_photos(&self) -> Result<usize, StorageError> {
        let conn = self.open_reader()?;
        let mut stmt = conn
            .prepare("SELECT raw_path, root_key FROM photos")
            .map_err(db_err)?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_err)?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);
        drop(conn);

        let ignored = crate::paths::default_ignored_folder_patterns();
        let mut removed = 0usize;
        for (raw_path, root_key) in rows {
            let path = Path::new(&raw_path);
            let mut should_remove = !path.exists();
            if !should_remove && !root_key.is_empty() {
                let root = Path::new(&root_key);
                let mut cur = path.parent();
                while let Some(dir) = cur {
                    if dir == root {
                        break;
                    }
                    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name.starts_with('.')
                        || name.eq_ignore_ascii_case("export")
                        || name.eq_ignore_ascii_case("exports")
                        || name.eq_ignore_ascii_case("timelapse")
                        || name.eq_ignore_ascii_case("timelapses")
                        || crate::paths::is_folder_ignored(dir, &ignored)
                        || self.is_export_folder(dir).unwrap_or(false)
                    {
                        should_remove = true;
                        break;
                    }
                    cur = dir.parent();
                }
            }
            if should_remove {
                self.delete_photo(path)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Queries federated library photos matching `filter`.
    pub fn query_library_photos(
        &self,
        filter: &LibraryQueryFilter,
    ) -> Result<Vec<LibraryPhotoEntry>, StorageError> {
        let conn = self.open_reader()?;
        let (where_sql, mut values) = build_where_clause(filter);
        let limit = if filter.limit == 0 {
            50_000
        } else {
            filter.limit
        };
        let load_blobs = filter.semantic_query_embedding.is_some();
        let blob_col = if load_blobs { "clip_embedding" } else { "NULL" };
        let sql = format!(
            "SELECT CASE WHEN display_path != '' THEN display_path ELSE raw_path END,
                    folder_key, root_key, camera_make, camera_model, lens_model,
                    date_taken, rating, pick_status, color_label, file_mtime,
                    phash, sharpness, clip_embedding IS NOT NULL, {blob_col}
             FROM photos{where_sql}
             ORDER BY date_taken DESC, raw_path ASC
             LIMIT ? OFFSET ?"
        );
        values.push(Value::Integer(limit as i64));
        values.push(Value::Integer(filter.offset as i64));

        let mut stmt = conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(values.iter()), |r| {
                let pick: String = r.get(8)?;
                let label: String = r.get(9)?;
                let phash_opt: Option<i64> = r.get(11)?;
                let sharp_opt: Option<f64> = r.get(12)?;
                let has_emb: bool = r.get(13)?;
                let blob_opt: Option<Vec<u8>> = r.get(14)?;
                let semantic_score = match (&filter.semantic_query_embedding, blob_opt.as_deref()) {
                    (Some(q), Some(bytes)) => cosine_le_blob(q, bytes),
                    _ => None,
                };
                Ok(LibraryPhotoEntry {
                    raw_path: r.get(0)?,
                    folder_key: r.get(1)?,
                    root_key: r.get(2)?,
                    camera_make: r.get(3)?,
                    camera_model: r.get(4)?,
                    lens_model: r.get(5)?,
                    date_taken: r.get(6)?,
                    rating: r.get::<_, i64>(7)?.clamp(0, 5) as u8,
                    pick_status: str_to_pick(&pick),
                    color_label: str_to_label(&label),
                    file_mtime: r.get(10)?,
                    phash: phash_opt.map(|v| v as u64),
                    sharpness: sharp_opt.map(|v| v as f32),
                    has_semantic_embedding: has_emb,
                    semantic_score,
                })
            })
            .map_err(db_err)?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }

        match filter.quality_filter {
            LibraryQualityFilter::All => {}
            LibraryQualityFilter::BlurryOnly => {
                let threshold = filter.blur_threshold.unwrap_or(0.015);
                out.retain(|e| e.sharpness.is_some_and(|s| s < threshold));
            }
            LibraryQualityFilter::DuplicatesOnly => {
                let max_hamming = filter.duplicate_hamming_max.unwrap_or(6);
                out = filter_duplicate_entries(out, max_hamming);
            }
        }

        if filter.semantic_query_embedding.is_some() {
            out.retain(|e| e.semantic_score.is_some());
            if !out.is_empty() {
                let n = out.len() as f32;
                let mean = out.iter().filter_map(|e| e.semantic_score).sum::<f32>() / n;
                let var = out
                    .iter()
                    .filter_map(|e| e.semantic_score)
                    .map(|s| (s - mean) * (s - mean))
                    .sum::<f32>()
                    / n;
                let std = var.sqrt();
                let max_score = out
                    .iter()
                    .filter_map(|e| e.semantic_score)
                    .fold(f32::NEG_INFINITY, f32::max);
                let adaptive = (mean + 1.65 * std).min(max_score - 0.005);
                let cutoff = adaptive.max(max_score - 0.035).max(0.22);
                out.retain(|e| e.semantic_score.is_some_and(|s| s >= cutoff));
                out.sort_by(|a, b| {
                    b.semantic_score
                        .unwrap_or(-1.0)
                        .total_cmp(&a.semantic_score.unwrap_or(-1.0))
                });
            }
        }

        Ok(out)
    }

    /// Returns up to `limit` watched-root photos needing semantic/pHash indexing.
    pub fn query_unindexed_semantic_photos(
        &self,
        limit: usize,
    ) -> Result<Vec<(String, i64)>, StorageError> {
        let conn = self.open_reader()?;
        let mut stmt = conn
            .prepare(
                "SELECT CASE WHEN display_path != '' THEN display_path ELSE raw_path END,
                        file_mtime
                 FROM photos
                 WHERE (clip_embedding IS NULL OR semantic_indexed_mtime < file_mtime)
                   AND (
                       EXISTS (SELECT 1 FROM watched_roots)
                       AND EXISTS (
                           SELECT 1 FROM watched_roots wr
                           WHERE photos.root_key = wr.root_key
                              OR photos.folder_key = wr.root_key
                              OR instr(photos.raw_path, wr.root_key || '/') = 1
                       )
                   )
                 ORDER BY file_mtime DESC
                 LIMIT ?",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([limit.max(1) as i64], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Returns total and semantically-indexed photo counts across watched roots.
    pub fn query_semantic_index_stats(&self) -> Result<SemanticIndexStats, StorageError> {
        let conn = self.open_reader()?;
        let mut stmt = conn
            .prepare(
                "SELECT COUNT(*),
                        SUM(CASE WHEN clip_embedding IS NOT NULL THEN 1 ELSE 0 END)
                 FROM photos
                 WHERE EXISTS (
                     SELECT 1 FROM watched_roots wr
                     WHERE photos.root_key = wr.root_key
                        OR photos.folder_key = wr.root_key
                        OR instr(photos.raw_path, wr.root_key || '/') = 1
                 )",
            )
            .map_err(db_err)?;
        stmt.query_row([], |r| {
            let total: i64 = r.get(0)?;
            let indexed: Option<i64> = r.get(1)?;
            Ok(SemanticIndexStats {
                total_photos: total.max(0) as usize,
                indexed_photos: indexed.unwrap_or(0).max(0) as usize,
            })
        })
        .map_err(db_err)
    }

    fn is_extension_placeholder(model: &str) -> bool {
        matches!(
            model.trim().to_ascii_uppercase().as_str(),
            "" | "UNKNOWN"
                | "3FR"
                | "ARI"
                | "ARW"
                | "CR2"
                | "CR3"
                | "CRW"
                | "DCR"
                | "DNG"
                | "ERF"
                | "FFF"
                | "IIQ"
                | "KDC"
                | "MEF"
                | "MOS"
                | "MRW"
                | "NEF"
                | "NRW"
                | "ORF"
                | "PEF"
                | "RAF"
                | "RAW"
                | "RW2"
                | "RWL"
                | "SRW"
                | "X3F"
                | "JPG"
                | "JPEG"
                | "PNG"
                | "TIF"
                | "TIFF"
        )
    }

    /// Aggregates calendar hierarchy, camera/lens facets, and total indexed photo count.
    pub fn query_library_facets(&self) -> Result<LibraryFacets, StorageError> {
        self.query_library_facets_filtered(false, None)
    }

    /// Aggregates calendar, camera, and lens facets scoped to watched roots (and optional active root).
    pub fn query_library_facets_filtered(
        &self,
        only_watched_roots: bool,
        root_key: Option<&str>,
    ) -> Result<LibraryFacets, StorageError> {
        let conn = self.open_reader()?;
        let mut conds: Vec<&'static str> = Vec::new();
        let mut vals: Vec<Value> = Vec::new();
        if only_watched_roots {
            conds.push("root_key != ''");
        }
        if let Some(rk) = root_key {
            conds.push("root_key = ?");
            vals.push(Value::Text(rk.to_owned()));
        }
        let scope_where = if conds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conds.join(" AND "))
        };
        let scope_and = if conds.is_empty() {
            String::new()
        } else {
            format!(" AND {}", conds.join(" AND "))
        };

        let count_sql = format!("SELECT COUNT(*) FROM photos{scope_where}");
        let total_count: usize = conn
            .query_row(&count_sql, rusqlite::params_from_iter(vals.iter()), |r| {
                r.get::<_, i64>(0)
            })
            .map_err(db_err)?
            .max(0) as usize;

        let cam_sql = format!(
            "SELECT DISTINCT camera_model FROM photos WHERE camera_model != ''{scope_and} ORDER BY camera_model COLLATE NOCASE ASC"
        );
        let mut cam_stmt = conn.prepare(&cam_sql).map_err(db_err)?;
        let mut seen_cams = std::collections::HashSet::new();
        let cameras: Vec<String> = cam_stmt
            .query_map(rusqlite::params_from_iter(vals.iter()), |r| {
                r.get::<_, String>(0)
            })
            .map_err(db_err)?
            .filter_map(Result::ok)
            .filter(|c| {
                !Self::is_extension_placeholder(c) && seen_cams.insert(c.to_ascii_lowercase())
            })
            .collect();

        let lens_sql = format!(
            "SELECT DISTINCT lens_model FROM photos WHERE lens_model != ''{scope_and} ORDER BY lens_model COLLATE NOCASE ASC"
        );
        let mut lens_stmt = conn.prepare(&lens_sql).map_err(db_err)?;
        let mut seen_lenses = std::collections::HashSet::new();
        let lenses: Vec<String> = lens_stmt
            .query_map(rusqlite::params_from_iter(vals.iter()), |r| {
                r.get::<_, String>(0)
            })
            .map_err(db_err)?
            .filter_map(Result::ok)
            .filter(|l| seen_lenses.insert(l.to_ascii_lowercase()))
            .collect();

        let cal_sql = format!("SELECT date_taken FROM photos WHERE date_taken != ''{scope_and}");
        let mut cal_stmt = conn.prepare(&cal_sql).map_err(db_err)?;
        let mut tree: BTreeMap<String, BTreeMap<String, BTreeMap<String, usize>>> = BTreeMap::new();
        let date_rows = cal_stmt
            .query_map(rusqlite::params_from_iter(vals.iter()), |r| {
                r.get::<_, String>(0)
            })
            .map_err(db_err)?;
        for dt in date_rows.flatten() {
            if let Some((y, m, d)) = parse_date_parts(&dt) {
                *tree
                    .entry(y.to_owned())
                    .or_default()
                    .entry(m.to_owned())
                    .or_default()
                    .entry(d.to_owned())
                    .or_insert(0) += 1;
            }
        }

        let calendar = tree
            .into_iter()
            .rev()
            .map(|(year, months_map)| {
                let mut year_total = 0usize;
                let months = months_map
                    .into_iter()
                    .map(|(month, days_map)| {
                        let month_total: usize = days_map.values().sum();
                        year_total += month_total;
                        CalendarMonthCount {
                            month,
                            count: month_total,
                            days: days_map.into_iter().collect(),
                        }
                    })
                    .collect();
                CalendarYearCount {
                    year,
                    count: year_total,
                    months,
                }
            })
            .collect();

        Ok(LibraryFacets {
            calendar,
            cameras,
            lenses,
            total_count,
        })
    }
}

fn filter_duplicate_entries(
    entries: Vec<LibraryPhotoEntry>,
    max_hamming: u32,
) -> Vec<LibraryPhotoEntry> {
    let n = entries.len();
    let mut is_dup = vec![false; n];

    if max_hamming <= 7 {
        for band in 0..8u32 {
            let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); 256];
            for (i, entry) in entries.iter().enumerate() {
                let Some(hi) = entry.phash else { continue };
                let byte = ((hi >> (band * 8)) & 0xff) as usize;
                let bucket = &mut buckets[byte];
                for &j in bucket.iter() {
                    if is_dup[i] && is_dup[j] {
                        continue;
                    }
                    if let Some(hj) = entries[j].phash {
                        if (hi ^ hj).count_ones() <= max_hamming {
                            is_dup[i] = true;
                            is_dup[j] = true;
                        }
                    }
                }
                bucket.push(i);
            }
        }
    } else {
        for (i, entry) in entries.iter().enumerate() {
            let Some(hi) = entry.phash else { continue };
            for j in 0..i {
                if is_dup[i] && is_dup[j] {
                    continue;
                }
                if let Some(hj) = entries[j].phash {
                    if (hi ^ hj).count_ones() <= max_hamming {
                        is_dup[i] = true;
                        is_dup[j] = true;
                    }
                }
            }
        }
    }

    let mut kept: Vec<LibraryPhotoEntry> = entries
        .into_iter()
        .enumerate()
        .filter(|(i, _)| is_dup[*i])
        .map(|(_, e)| e)
        .collect();
    kept.sort_by_key(|e| e.phash.unwrap_or(u64::MAX));
    kept
}

fn cosine_le_blob(query: &[f32], bytes: &[u8]) -> Option<f32> {
    if query.is_empty() || bytes.len() != query.len() * 4 {
        return None;
    }
    let mut dot = 0.0_f32;
    let mut nq = 0.0_f32;
    let mut nb = 0.0_f32;
    for (q, &arr) in query.iter().zip(bytes.as_chunks::<4>().0) {
        let b = f32::from_le_bytes(arr);
        if !b.is_finite() {
            return None;
        }
        dot += q * b;
        nq += q * q;
        nb += b * b;
    }
    let denom = nq.sqrt() * nb.sqrt();
    if denom <= 1e-8 {
        return None;
    }
    Some((dot / denom).clamp(-1.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_with_phash(name: &str, phash: Option<u64>) -> LibraryPhotoEntry {
        LibraryPhotoEntry {
            raw_path: name.to_owned(),
            folder_key: String::new(),
            root_key: String::new(),
            camera_make: String::new(),
            camera_model: String::new(),
            lens_model: String::new(),
            date_taken: String::new(),
            rating: 0,
            pick_status: PickStatus::Unflagged,
            color_label: ColorLabel::None,
            file_mtime: 0,
            phash,
            sharpness: None,
            has_semantic_embedding: false,
            semantic_score: None,
        }
    }

    #[test]
    fn duplicate_filter_matches_hamming_bands_and_fallback() {
        let a = 0x1122_3344_5566_7788_u64;
        // 5-bit difference across 5 different bytes -> still shares 3 identical bytes
        let b = a ^ 0x0101_0101_0100_0000_u64;
        let c = 0xFFFF_FFFF_FFFF_FFFF_u64 ^ a;
        let entries = vec![
            entry_with_phash("a", Some(a)),
            entry_with_phash("b", Some(b)),
            entry_with_phash("c", Some(c)),
            entry_with_phash("none", None),
        ];
        let dups = filter_duplicate_entries(entries.clone(), 6);
        let names: Vec<&str> = dups.iter().map(|e| e.raw_path.as_str()).collect();
        assert_eq!(names, vec!["b", "a"]);

        let fallback = filter_duplicate_entries(entries, 10);
        assert_eq!(fallback.len(), 2);
    }
}
