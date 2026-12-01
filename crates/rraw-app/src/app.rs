#![forbid(unsafe_code)]

//! Interactive `eframe` / `egui` native macOS application shell for Rraw.

use std::path::{Path, PathBuf};

use rraw_core::{DisplayHeadroomProvider, SurfaceFormat};
#[cfg(target_os = "macos")]
use rraw_macos_edr::MacOsDisplayHeadroomProvider;
#[cfg(not(target_os = "macos"))]
use rraw_macos_edr::SdrFallbackHeadroomProvider;

pub use crate::controllers::*;
pub use crate::i18n::{I18nEngine, Key, Language};
pub use crate::preview::*;
pub use crate::state::*;

/// Root interactive application state orchestrating the window shell, darkroom inspector and EDR viewport.
pub struct RrawApp {
    /// Active macOS EDR headroom provider or SDR fallback.
    headroom_provider: Box<dyn DisplayHeadroomProvider>,
    /// Persistent layout order for right inspector sections.
    pub layout_config: AppLayoutConfig,
    /// Active inspector navigation tab.
    pub inspector_tab: InspectorTab,
    /// Active navigation tab in left panel.
    pub left_panel_tab: LeftPanelTab,
    /// Active tool family filter for categorized palette views.
    pub active_tool_family: ToolFamily,
    /// Whether only modified / active tools are displayed in the inspector.
    pub active_tools_only: bool,
    /// Status message displayed on the bottom bar.
    pub status_message: String,
    /// Surface format invariant: always Rgba16Float.
    pub surface_format: SurfaceFormat,
    /// MRU in-memory cache of previously decoded photos for instant switching.
    pub photo_cache: Vec<CachedPhotoEntry>,

    // The 5 Domain Controllers:
    /// Active photograph session and development state.
    pub session: PhotoSession,
    /// Viewport, zoom, pan, split compare and interactive guides controller.
    pub viewport: ViewportController,
    /// Image library, navigation, ratings and multi-selection controller.
    pub library: LibraryController,
    /// Batch export, modal dialogs and timelapse sequence controller.
    pub export: ExportBatchController,
    /// Background worker threads and asynchronous channels controller.
    pub workers: BackgroundWorkers,
    /// Lazily initialized live WGPU interactive preview engine with automatic CPU fallback.
    pub gpu_engine: GpuPreviewEngine,
    /// Execution backend that rendered the latest interactive preview frame.
    pub active_preview_backend: PreviewBackendKind,
}

impl RrawApp {
    /// Initializes a new interactive application instance.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.all_styles_mut(|style| {
            style.spacing.scroll.kinetic.rubber_band = false;
        });

        #[cfg(target_os = "macos")]
        let headroom_provider: Box<dyn DisplayHeadroomProvider> =
            Box::new(MacOsDisplayHeadroomProvider);
        #[cfg(not(target_os = "macos"))]
        let headroom_provider: Box<dyn DisplayHeadroomProvider> =
            Box::new(SdrFallbackHeadroomProvider);

        let workers = BackgroundWorkers::new();

        // Discover external translation catalogs across macOS .app bundle, workspace assets/i18n, and ~/.config/rraw/i18n
        let i18n_engine = crate::i18n::I18nEngine::global();
        let cfg_path = AppLayoutConfig::config_path();
        let _ = i18n_engine.discover_default_catalogs(cfg_path.as_deref());

        let layout_config = AppLayoutConfig::load();
        let active_tool_family = layout_config.inspector.active_tool_family;
        let active_tools_only = layout_config.inspector.active_tools_only;

        // Restore previous working directory if valid, otherwise fallback to user's Desktop
        let initial_dir = match layout_config
            .explorer
            .last_open_directory
            .as_ref()
            .filter(|p| p.is_dir())
            .cloned()
        {
            Some(dir) => dir,
            None => {
                let desktop_opt = std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .map(|h| h.join("Desktop"))
                    .filter(|p| p.is_dir());
                match desktop_opt {
                    Some(desk) => desk,
                    None => match std::env::current_dir() {
                        Ok(cwd) => cwd,
                        Err(_) => PathBuf::from("."),
                    },
                }
            }
        };
        let initial_entries = scan_directory_for_images(&initial_dir);
        let raw_count = initial_entries
            .iter()
            .filter(|p| {
                p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(crate::preview::is_raw_extension)
            })
            .count();
        let raw_only_filter = layout_config
            .filters
            .raw_only_filter
            .unwrap_or(raw_count > 0);

        let mut library = LibraryController::new();
        library.current_directory = Some(initial_dir.clone());
        library.directory_entries = initial_entries;
        library.filters.raw_only_filter = raw_only_filter;
        library.filters.rating_filter = layout_config.filters.rating_filter;
        library.filters.pick_filter = layout_config.filters.pick_filter;
        library.filters.label_filter = layout_config.filters.label_filter;
        library.grid.view_mode = layout_config.workspace.view_mode;
        if let Some(sz) = layout_config.workspace.grid_thumb_size {
            library.grid.grid_thumb_size = sz.clamp(130.0, 280.0);
        }
        library.refresh_subdirectories();
        library.filter_ignored_subdirectories(&layout_config.explorer.ignored_folder_patterns);
        library.folder_tree.tree_root = layout_config
            .explorer
            .explorer_tree_root
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| Some(initial_dir.clone()));
        for expanded_dir in &layout_config.explorer.explorer_expanded_folders {
            if expanded_dir.is_dir() {
                library.folder_tree.ensure_children_loaded(
                    expanded_dir,
                    &layout_config.explorer.ignored_folder_patterns,
                );
                library.folder_tree.expanded.insert(expanded_dir.clone());
            }
        }
        let left_panel_tab = layout_config.workspace.left_panel_tab;

        let mut viewport = ViewportController::new();
        viewport.show_vectorscope = layout_config.viewport.show_vectorscope;
        viewport.clipping_overlay.highlights = layout_config.viewport.clipping_highlights;
        viewport.clipping_overlay.shadows = layout_config.viewport.clipping_shadows;
        viewport.curve_editor.active_channel = layout_config.viewport.curve_active_channel;

        let mut app = Self {
            headroom_provider,
            layout_config,
            inspector_tab: InspectorTab::Develop,
            left_panel_tab,
            active_tool_family,
            active_tools_only,
            status_message: "Ready | 120 Hz Metal EDR Surface | Format: Rgba16Float".to_string(),
            surface_format: SurfaceFormat::Rgba16Float,
            photo_cache: Vec::new(),
            session: PhotoSession::new(),
            viewport,
            library,
            export: ExportBatchController::new(),
            workers,
            gpu_engine: GpuPreviewEngine::new(),
            active_preview_backend: PreviewBackendKind::CpuRayon,
        };

        // Open SQLite session DAM and preload star ratings at startup before opening the first photo
        app.initialize_session_dam(&initial_dir);

        // Restore previous photo if available, valid and matching active filters, otherwise open first filtered photo in directory
        let photo_to_open = app
            .layout_config
            .explorer
            .last_open_photo
            .as_ref()
            .filter(|p| {
                p.is_file()
                    && p.parent() == Some(initial_dir.as_path())
                    && app.matches_active_filter(p)
            })
            .cloned()
            .or_else(|| app.first_filtered_entry());

        if let Some(photo) = photo_to_open {
            app.open_raw_file(&photo);
        }

        app
    }

    /// Creates a headless `RrawApp` instance without window context for unit & integration testing.
    #[must_use]
    pub fn new_headless() -> Self {
        #[cfg(target_os = "macos")]
        let headroom_provider: Box<dyn DisplayHeadroomProvider> =
            Box::new(MacOsDisplayHeadroomProvider);
        #[cfg(not(target_os = "macos"))]
        let headroom_provider: Box<dyn DisplayHeadroomProvider> =
            Box::new(SdrFallbackHeadroomProvider);
        let layout_config = AppLayoutConfig::default();

        let mut library = LibraryController::new();
        let test_seq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        library.custom_library_db_path = Some(std::env::temp_dir().join(format!(
            "rraw_headless_lib_{}_{test_seq}.db",
            std::process::id()
        )));

        Self {
            headroom_provider,
            layout_config,
            inspector_tab: InspectorTab::Develop,
            left_panel_tab: LeftPanelTab::Explorer,
            active_tool_family: ToolFamily::All,
            active_tools_only: false,
            status_message: "Test headless instance".to_string(),
            surface_format: SurfaceFormat::Rgba16Float,
            photo_cache: Vec::new(),
            session: PhotoSession::new(),
            viewport: ViewportController::new(),
            library,
            export: ExportBatchController::new(),
            workers: BackgroundWorkers::new_headless(),
            gpu_engine: GpuPreviewEngine::new(),
            active_preview_backend: PreviewBackendKind::CpuRayon,
        }
    }

    /// Returns the currently active application UI language.
    #[must_use]
    pub fn lang(&self) -> Language {
        self.layout_config.workspace.language
    }

    /// Sets the active left panel tab and synchronizes `layout_config.workspace.left_panel_tab`.
    pub fn set_left_panel_tab(&mut self, tab: LeftPanelTab) {
        self.left_panel_tab = tab;
        self.layout_config.workspace.left_panel_tab = tab;
    }

    /// Resynchronizes and resets the darkroom inspector layout configuration and its active filters.
    pub fn reset_layout(&mut self) {
        self.layout_config = AppLayoutConfig::default();
        self.active_tool_family = self.layout_config.inspector.active_tool_family;
        self.active_tools_only = self.layout_config.inspector.active_tools_only;
        self.viewport.show_vectorscope = self.layout_config.viewport.show_vectorscope;
        self.viewport.clipping_overlay.highlights = self.layout_config.viewport.clipping_highlights;
        self.viewport.clipping_overlay.shadows = self.layout_config.viewport.clipping_shadows;
        self.viewport.curve_editor.active_channel =
            self.layout_config.viewport.curve_active_channel;
        self.library.filters.rating_filter = self.layout_config.filters.rating_filter;
        self.library.filters.pick_filter = self.layout_config.filters.pick_filter;
        self.library.filters.label_filter = self.layout_config.filters.label_filter;
        self.activate_canvas_tool(crate::controllers::viewport::ActiveCanvasTool::None);
        self.layout_config.save();
    }

    /// Sets the active darkroom tool family filter and synchronizes `layout_config.inspector.active_tool_family`.
    pub fn set_active_tool_family(&mut self, family: ToolFamily) {
        self.active_tool_family = family;
        self.layout_config.inspector.active_tool_family = family;

        if !matches!(family, ToolFamily::All | ToolFamily::LocalMasks) {
            self.session.grading.masks.active_brush_mask_idx = None;
        }

        if !matches!(family, ToolFamily::All | ToolFamily::Geometry) {
            self.viewport.crop.is_editing = false;
            self.viewport.crop.drag_handle = CropDragHandle::None;
            self.viewport.geometry_tools.horizon_active = false;
            self.viewport.geometry_tools.horizon_start_point = None;
            self.viewport.geometry_tools.parallel_phase = ParallelToolPhase::Inactive;
        }
    }

    /// Sets the active-tools-only filter and synchronizes `layout_config.inspector.active_tools_only`.
    pub fn set_active_tools_only(&mut self, active_only: bool) {
        self.active_tools_only = active_only;
        self.layout_config.inspector.active_tools_only = active_only;
    }

    /// Returns the currently active interactive canvas tool in the central viewport.
    #[must_use]
    pub fn active_canvas_tool(&self) -> crate::controllers::viewport::ActiveCanvasTool {
        use crate::controllers::viewport::ActiveCanvasTool;
        if self.viewport.crop.is_editing {
            ActiveCanvasTool::Crop
        } else if self.viewport.geometry_tools.horizon_active {
            ActiveCanvasTool::Horizon
        } else if self.viewport.geometry_tools.parallel_phase != ParallelToolPhase::Inactive {
            ActiveCanvasTool::ParallelLines(self.viewport.geometry_tools.parallel_phase)
        } else if let Some(idx) = self.session.grading.masks.active_brush_mask_idx {
            ActiveCanvasTool::FreehandBrush(idx)
        } else if self.session.grading.masks.spot_tool_active {
            ActiveCanvasTool::SpotTool
        } else if let Some(target) = self.session.grading.masks.active_parametric_picker {
            ActiveCanvasTool::ParametricEyedropper(target)
        } else {
            ActiveCanvasTool::None
        }
    }

    /// Activates an interactive canvas tool while strictly deactivating all other competing canvas tools.
    pub fn activate_canvas_tool(&mut self, tool: crate::controllers::viewport::ActiveCanvasTool) {
        use crate::controllers::viewport::ActiveCanvasTool;

        self.viewport.crop.is_editing = false;
        self.viewport.crop.drag_handle = CropDragHandle::None;
        self.viewport.geometry_tools.horizon_active = false;
        self.viewport.geometry_tools.horizon_start_point = None;
        self.viewport.geometry_tools.parallel_phase = ParallelToolPhase::Inactive;
        self.viewport.geometry_tools.parallel_line1 = None;
        self.viewport.geometry_tools.parallel_line2 = None;
        self.viewport.geometry_tools.parallel_drag_start = None;
        self.session.grading.masks.active_brush_mask_idx = None;
        self.session.grading.masks.spot_tool_active = false;
        self.session.grading.masks.active_parametric_picker = None;

        match tool {
            ActiveCanvasTool::None => {}
            ActiveCanvasTool::Crop => {
                self.viewport.crop.is_editing = true;
            }
            ActiveCanvasTool::Horizon => {
                self.viewport.geometry_tools.horizon_active = true;
            }
            ActiveCanvasTool::ParallelLines(phase) => {
                self.viewport.geometry_tools.parallel_phase =
                    if phase == ParallelToolPhase::Inactive {
                        ParallelToolPhase::DrawingLine1
                    } else {
                        phase
                    };
            }
            ActiveCanvasTool::FreehandBrush(mask_idx) => {
                self.session.grading.masks.active_brush_mask_idx = Some(mask_idx);
            }
            ActiveCanvasTool::SpotTool => {
                self.session.grading.masks.spot_tool_active = true;
            }
            ActiveCanvasTool::ParametricEyedropper(target) => {
                self.session.grading.masks.active_parametric_picker = Some(target);
            }
        }
    }

    /// Reconciles canvas tool transitions after an inspector section renders, ensuring that
    /// newly activated tools strictly deactivate any previously active competing canvas tool.
    pub fn reconcile_canvas_tool_transitions(
        &mut self,
        prev_crop: bool,
        prev_horizon: bool,
        prev_parallel: ParallelToolPhase,
        prev_brush: Option<usize>,
    ) {
        use crate::controllers::viewport::ActiveCanvasTool;

        if !prev_crop && self.viewport.crop.is_editing {
            self.activate_canvas_tool(ActiveCanvasTool::Crop);
        } else if !prev_horizon && self.viewport.geometry_tools.horizon_active {
            self.activate_canvas_tool(ActiveCanvasTool::Horizon);
        } else if prev_parallel == ParallelToolPhase::Inactive
            && self.viewport.geometry_tools.parallel_phase != ParallelToolPhase::Inactive
        {
            let phase = self.viewport.geometry_tools.parallel_phase;
            self.activate_canvas_tool(ActiveCanvasTool::ParallelLines(phase));
        } else if let Some(idx) = self.session.grading.masks.active_brush_mask_idx {
            if prev_brush != Some(idx) {
                self.activate_canvas_tool(ActiveCanvasTool::FreehandBrush(idx));
            }
        }
    }

    /// Translates a UI text key into the currently active language.
    #[must_use]
    pub fn t(&self, key: Key) -> &'static str {
        key.translate(self.layout_config.workspace.language)
    }

    /// Queries the current active display headroom (e.g. 1.0 on SDR, up to 4.0 or 16.0 on EDR).
    #[must_use]
    pub fn current_headroom(&self) -> f32 {
        self.headroom_provider.current_headroom().active_headroom()
    }

    /// Updates the main viewport texture and histogram from the active base preview.
    pub fn update_preview_textures(&mut self, ctx: &egui::Context) {
        if let Some(base) = &self.session.base_preview {
            let (mut preview, hist, _timing, backend) = self.gpu_engine.render_preview_profiled(
                base,
                &self.session.grading,
                self.layout_config.workspace.gpu_preview_enabled,
            );
            self.active_preview_backend = backend;

            // Dynamically update the active filmstrip thumbnail with live grading and crop
            if let Some(photo) = &self.session.loaded_photo {
                let thumb_img = create_thumbnail_from_preview(
                    &preview,
                    &self.session.grading,
                    THUMBNAIL_MAX_W,
                    THUMBNAIL_MAX_H,
                );
                if let Some(tex) = self.workers.thumbnail_textures.get_mut(&photo.path) {
                    tex.set(thumb_img, egui::TextureOptions::LINEAR);
                } else {
                    let tex = ctx.load_texture(
                        format!("thumb_{}", photo.path.display()),
                        thumb_img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.workers
                        .thumbnail_textures
                        .insert(photo.path.clone(), tex);
                }
            }

            // Clipping warnings are painted after the thumbnail so the filmstrip stays clean.
            crate::view_tools::apply_clipping_overlay(
                &mut preview.pixels,
                self.viewport.clipping_overlay,
            );

            if let Some(tex) = &mut self.session.preview_texture {
                if tex.name() == "raw_preview" {
                    tex.set(preview, egui::TextureOptions::LINEAR);
                } else {
                    self.session.preview_texture = Some(ctx.load_texture(
                        "raw_preview",
                        preview,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            } else {
                self.session.preview_texture =
                    Some(ctx.load_texture("raw_preview", preview, egui::TextureOptions::LINEAR));
            }
            self.viewport.histogram = hist;

            if self.session.original_texture.is_none() {
                let untouched = DarkroomGradingState::untouched_raw();
                let (orig_preview, _) = render_preview_from_base(base, &untouched);
                self.session.original_texture = Some(ctx.load_texture(
                    "raw_original",
                    orig_preview,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.session.needs_preview_update = false;
    }

    /// Persists current photo grading and rating to `.rraw/<photo>.rraw.json` and memory cache.
    pub fn save_current_photo_sidecar(&mut self) {
        if let Some(photo) = &self.session.loaded_photo {
            let rating = self
                .library
                .photo_ratings
                .get(&photo.path)
                .copied()
                .unwrap_or(photo.rating);
            self.library
                .photo_gradings
                .insert(photo.path.clone(), self.session.grading.clone());
            save_photo_sidecars_lazy(
                &photo.path,
                &self.session.grading,
                rating,
                self.library.session_read_only,
            );
            self.session.sidecar_dirty = false;
        }
    }

    /// Records the current grading state onto the session's bounded Undo stack before a discrete mutation.
    pub fn record_undo_snapshot(&mut self) {
        self.session.record_undo_snapshot();
    }

    /// Notifies the session that grading parameters were modified during a UI frame,
    /// coalescing continuous drag frames into a single Undo snapshot and deferring disk `fsync` until pointer release.
    pub fn notify_grading_edited(&mut self, pre_edit: DarkroomGradingState, pointer_down: bool) {
        self.session.notify_grading_edited(pre_edit, pointer_down);
        self.sync_active_photo_grading_cache();
    }

    /// Notifies the session of an overlay-only edit (e.g. interactive crop box dragging),
    /// recording Undo/sidecar state without forcing a preview texture rebuild on every frame.
    pub fn notify_grading_edited_deferred_preview(
        &mut self,
        pre_edit: DarkroomGradingState,
        pointer_down: bool,
    ) {
        self.session
            .notify_grading_edited_deferred_preview(pre_edit, pointer_down);
        self.sync_active_photo_grading_cache();
    }

    fn sync_active_photo_grading_cache(&mut self) {
        if let Some(photo) = &self.session.loaded_photo {
            self.library
                .photo_gradings
                .insert(photo.path.clone(), self.session.grading.clone());
        }
    }

    /// Flushes pending sidecar changes to disk once pointer dragging has stopped (`pointer_down == false`).
    /// Returns `true` if sidecars were flushed to disk during this call.
    pub fn flush_dirty_sidecar_if_idle(&mut self, pointer_down: bool) -> bool {
        if pointer_down {
            return false;
        }
        self.session.is_continuous_drag_active = false;
        if !self.session.sidecar_dirty {
            return false;
        }
        self.session.sidecar_dirty = false;
        self.save_current_photo_sidecar();
        true
    }

    /// Restores the most recent Undo snapshot (`Cmd+Z`), updating memory cache and sidecars.
    pub fn undo_grading(&mut self) -> bool {
        if !self.session.undo() {
            return false;
        }
        self.save_current_photo_sidecar();
        self.status_message = crate::i18n::tc(self.lang(), "Undo.Status").to_string();
        true
    }

    /// Re-applies the most recent Redo snapshot (`Cmd+Shift+Z`), updating memory cache and sidecars.
    pub fn redo_grading(&mut self) -> bool {
        if !self.session.redo() {
            return false;
        }
        self.save_current_photo_sidecar();
        self.status_message = crate::i18n::tc(self.lang(), "Redo.Status").to_string();
        true
    }

    /// Resolves the active photograph path even while an async RAW decode is still in flight.
    fn resolve_active_photo_path(&self) -> Option<PathBuf> {
        self.session
            .loaded_photo
            .as_ref()
            .map(|p| p.path.clone())
            .or_else(|| {
                if self.workers.is_decoding {
                    self.layout_config.explorer.last_open_photo.clone()
                } else {
                    None
                }
            })
    }

    /// Copies the active (or single-selected in Grid) photo's grading parameters into the clipboard.
    pub fn copy_active_recipe(&mut self) {
        if self.library.grid.view_mode == crate::state::AppViewMode::Grid
            && self.library.selection.selected_photos.len() == 1
        {
            if let Some(selected) = self
                .library
                .selection
                .selected_photos
                .iter()
                .next()
                .cloned()
            {
                self.copy_recipe_for_path(&selected);
                return;
            }
        }
        if self.session.loaded_photo.is_some() {
            let clipboard = GradingRecipeClipboard::from_grading(&self.session.grading);
            let summary = clipboard.summary(self.lang());
            self.library.selection.recipe_clipboard = Some(clipboard);
            self.status_message = format!("📋 Rendu copié dans le presse-papiers ({summary})");
        } else if let Some(path) = self.resolve_active_photo_path() {
            self.copy_recipe_for_path(&path);
        } else if let Some(selected) = self
            .library
            .selection
            .selected_photos
            .iter()
            .next()
            .cloned()
        {
            self.copy_recipe_for_path(&selected);
        } else {
            self.status_message = "Presse-papiers : aucune photo active à copier".to_string();
        }
    }

    /// Copies the color & tone grading parameters for a specific photograph path.
    pub fn copy_recipe_for_path(&mut self, path: &Path) {
        if self.session.loaded_photo.as_ref().map(|p| p.path.as_path()) == Some(path) {
            self.copy_active_recipe();
            return;
        }

        let grading = if let Some(g) = self.library.photo_gradings.get(path) {
            g.clone()
        } else if let (Some(g), _) = load_photo_sidecars(path) {
            g
        } else {
            DarkroomGradingState::default()
        };

        let clipboard = GradingRecipeClipboard::from_grading(&grading);
        let summary = clipboard.summary(self.lang());
        self.library.selection.recipe_clipboard = Some(clipboard);
        self.status_message = format!("📋 Rendu copié dans le presse-papiers ({summary})");
    }

    /// Opens the selective paste modal dialog (`Cmd+Shift+V`), or reports an empty clipboard.
    pub fn open_selective_paste_dialog(&mut self, target: Option<PathBuf>) {
        if self.library.selection.recipe_clipboard.is_none() {
            self.status_message =
                crate::i18n::tc(self.lang(), "SelectivePaste.EmptyClipboard").to_string();
            return;
        }
        if target.is_none()
            && self.library.selection.selected_photos.is_empty()
            && self.resolve_active_photo_path().is_none()
        {
            self.status_message = "Presse-papiers : aucune photo sélectionnée".to_string();
            return;
        }
        self.library.selection.selective_paste_target = target;
        self.library.selection.show_selective_paste_dialog = true;
    }

    /// Pastes the in-memory clipboard recipe onto a single target photograph.
    pub fn paste_recipe_to_path(&mut self, target_path: &Path, ctx: &egui::Context) {
        self.paste_selective_to_path(
            target_path,
            crate::state::SelectivePasteMask::default(),
            ctx,
        );
    }

    /// Pastes selected parameter groups from the clipboard onto a single target photograph.
    pub fn paste_selective_to_path(
        &mut self,
        target_path: &Path,
        mask: crate::state::SelectivePasteMask,
        ctx: &egui::Context,
    ) {
        let clipboard = match self.library.selection.recipe_clipboard.clone() {
            Some(c) => c,
            None => {
                self.status_message =
                    crate::i18n::tc(self.lang(), "SelectivePaste.EmptyClipboard").to_string();
                return;
            }
        };

        self.apply_clipboard_to_single_photo(target_path, &clipboard, &mask, ctx);
        self.status_message = "✓ Rendu collé avec succès sur la photo".to_string();
    }

    /// Pastes the in-memory clipboard recipe onto all selected photos in the filmstrip,
    /// or onto the currently active photo if no batch selection is active.
    pub fn paste_recipe_to_selection(&mut self, ctx: &egui::Context) {
        self.paste_selective_to_selection(crate::state::SelectivePasteMask::default(), ctx);
    }

    /// Pastes selected parameter groups from the clipboard onto the active selection or current photo.
    pub fn paste_selective_to_selection(
        &mut self,
        mask: crate::state::SelectivePasteMask,
        ctx: &egui::Context,
    ) {
        let clipboard = match self.library.selection.recipe_clipboard.clone() {
            Some(c) => c,
            None => {
                self.status_message =
                    crate::i18n::tc(self.lang(), "SelectivePaste.EmptyClipboard").to_string();
                return;
            }
        };

        let targets: Vec<PathBuf> = if !self.library.selection.selected_photos.is_empty() {
            self.library
                .selection
                .selected_photos
                .iter()
                .cloned()
                .collect()
        } else if let Some(path) = self.resolve_active_photo_path() {
            vec![path]
        } else {
            self.status_message = "Presse-papiers : aucune photo sélectionnée".to_string();
            return;
        };

        let count = targets.len();
        for target_path in &targets {
            self.apply_clipboard_to_single_photo(target_path, &clipboard, &mask, ctx);
        }

        self.status_message = format!(
            "✓ Rendu collé avec succès sur {} photo{}",
            count,
            if count > 1 { "s" } else { "" }
        );
    }

    /// Helper applying a clipboard recipe to a single photograph, saving sidecars and updating thumbnails.
    fn apply_clipboard_to_single_photo(
        &mut self,
        target_path: &Path,
        clipboard: &GradingRecipeClipboard,
        mask: &crate::state::SelectivePasteMask,
        ctx: &egui::Context,
    ) {
        let is_loaded =
            self.session.loaded_photo.as_ref().map(|p| p.path.as_path()) == Some(target_path);

        if is_loaded {
            self.record_undo_snapshot();
            clipboard.apply_selective_to_grading(&mut self.session.grading, mask);
            self.session.current_preset = self.session.grading.preset;
            self.library
                .photo_gradings
                .insert(target_path.to_path_buf(), self.session.grading.clone());
            self.session.needs_preview_update = true;
            let rating = self
                .library
                .photo_ratings
                .get(target_path)
                .copied()
                .or_else(|| self.session.loaded_photo.as_ref().map(|p| p.rating))
                .unwrap_or(0);
            save_photo_sidecars(target_path, &self.session.grading, rating);
        } else {
            let mut target_grading = if let Some(g) = self.library.photo_gradings.get(target_path) {
                g.clone()
            } else if let (Some(g), _) = load_photo_sidecars(target_path) {
                g
            } else {
                DarkroomGradingState::default()
            };

            clipboard.apply_selective_to_grading(&mut target_grading, mask);
            self.library
                .photo_gradings
                .insert(target_path.to_path_buf(), target_grading.clone());
            let rating = self
                .library
                .photo_ratings
                .get(target_path)
                .copied()
                .unwrap_or(0);
            save_photo_sidecars(target_path, &target_grading, rating);

            // If the photo is cached in memory, re-render its thumbnail immediately
            if let Some(entry) = self.photo_cache.iter_mut().find(|e| e.path == target_path) {
                let (preview, _) = render_preview_from_base(&entry.base_preview, &target_grading);
                let thumb_img = create_thumbnail_from_preview(
                    &preview,
                    &target_grading,
                    THUMBNAIL_MAX_W,
                    THUMBNAIL_MAX_H,
                );
                if let Some(tex) = self.workers.thumbnail_textures.get_mut(target_path) {
                    tex.set(thumb_img, egui::TextureOptions::LINEAR);
                } else {
                    let tex = ctx.load_texture(
                        format!("thumb_{}", target_path.display()),
                        thumb_img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.workers
                        .thumbnail_textures
                        .insert(target_path.to_path_buf(), tex);
                }
            } else {
                // Invalidate texture so background thumbnail worker reloads it with updated sidecar
                self.workers.thumbnail_textures.remove(target_path);
                self.workers.thumbnail_pending.remove(target_path);
                let _ = self
                    .workers
                    .thumbnail_req_tx
                    .send(target_path.to_path_buf());
            }
        }
    }
    /// Collects decoded photo payloads from the background worker without blocking the UI.
    fn drain_decode_results(&mut self) {
        while let Ok(payload) = self.workers.decode_receiver.try_recv() {
            if payload.is_prefetch {
                if !self.photo_cache.iter().any(|e| e.path == payload.path) {
                    self.insert_cached_photo(CachedPhotoEntry {
                        path: payload.path,
                        photo_view: payload.photo_view,
                        base_preview: payload.base_preview,
                        cfa: payload.cfa,
                        linear_rgb: payload.linear_rgb,
                    });
                }
                continue;
            }

            let file_name = payload
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("photo")
                .to_string();

            self.status_message = format!(
                "Loaded {} | {}x{} | ISO {} | {}",
                file_name,
                payload.photo_view.dimensions.0,
                payload.photo_view.dimensions.1,
                payload.photo_view.iso,
                payload.photo_view.camera_model
            );

            // Record rating if extracted from EXIF and not already tracked
            if payload.photo_view.rating > 0
                && !self.library.photo_ratings.contains_key(&payload.path)
            {
                self.library
                    .photo_ratings
                    .insert(payload.path.clone(), payload.photo_view.rating);
            }

            let is_still_active_target = self
                .workers
                .decode_coordinator
                .is_current(payload.epoch, payload.is_prefetch)
                && self
                    .layout_config
                    .explorer
                    .last_open_photo
                    .as_ref()
                    .is_some_and(|target| target == &payload.path);

            if !is_still_active_target {
                // If the user already switched to another photo while this background thread was running,
                // cache the result in memory but do NOT hijack the active viewport.
                if !self.photo_cache.iter().any(|e| e.path == payload.path) {
                    self.insert_cached_photo(CachedPhotoEntry {
                        path: payload.path,
                        photo_view: payload.photo_view,
                        base_preview: payload.base_preview,
                        cfa: payload.cfa,
                        linear_rgb: payload.linear_rgb,
                    });
                }
                continue;
            }

            let mut view = payload.photo_view.clone();
            if let Some(&rating) = self.library.photo_ratings.get(&payload.path) {
                view.rating = rating;
            }

            self.session.loaded_photo = Some(view);
            self.session.base_preview = Some(payload.base_preview.clone());
            self.session.cached_cfa = Some(payload.cfa.clone());
            self.session.cached_linear_rgb = payload.linear_rgb.clone();
            self.session.original_texture = None;

            // Restore per-photo grading state
            if let Some(saved) = self.library.photo_gradings.get(&payload.path) {
                self.session.grading = saved.clone();
                self.session.current_preset = self.session.grading.preset;
            } else {
                self.session.grading = DarkroomGradingState::default();
                self.session.current_preset = GradingPreset::AsShot;
            }

            self.insert_cached_photo(CachedPhotoEntry {
                path: payload.path.clone(),
                photo_view: payload.photo_view,
                base_preview: payload.base_preview,
                cfa: payload.cfa,
                linear_rgb: payload.linear_rgb,
            });

            self.workers.is_decoding = false;
            self.session.needs_preview_update = true;

            // Trigger background prefetching for adjacent photos
            self.trigger_prefetch(&payload.path);
        }
    }

    /// Drains background export progress and completion status updates.
    fn drain_export_results(&mut self) {
        while let Ok((progress, label, outcome)) = self.workers.export_receiver.try_recv() {
            self.export.stats.progress = progress;
            self.export.stats.progress_label = label;
            if let Some(res) = outcome {
                self.export.stats.is_exporting = false;
                match res {
                    Ok(path) => {
                        let file_name =
                            path.file_name().and_then(|n| n.to_str()).unwrap_or("image");
                        let status_txt = match self.export.config.target_mode {
                            crate::state::ExportTargetMode::CurrentPhoto => {
                                format!(
                                    "{}{file_name}",
                                    self.t(crate::i18n::Key::ExportSuccessSinglePrefix)
                                )
                            }
                            crate::state::ExportTargetMode::BatchSelection => {
                                let count = self.library.selection.selected_photos.len().max(1);
                                crate::i18n::tc(self.lang(), "Export.BatchSuccess")
                                    .replace("{count}", &count.to_string())
                            }
                            crate::state::ExportTargetMode::TimelapseSequence => {
                                let frames = self.timelapse_candidate_paths().len();
                                let fps = self.export.config.timelapse.fps.fps();
                                crate::i18n::tc(self.lang(), "Export.TimelapseSuccess")
                                    .replace("{frames}", &frames.to_string())
                                    .replace("{fps}", &fps.to_string())
                            }
                        };
                        self.status_message = status_txt.clone();
                        self.export.stats.status = Some((status_txt, true));
                        self.export
                            .close_dialog(crate::controllers::export::ActiveModalDialog::Export);
                    }
                    Err(err) => {
                        self.export.stats.status = Some((
                            format!("{}{err}", self.t(crate::i18n::Key::ExportFailedPrefix)),
                            false,
                        ));
                    }
                }
            }
        }
    }
}

impl eframe::App for RrawApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.style_mut().spacing.scroll.kinetic.rubber_band = false;

        self.handle_global_keyboard_shortcuts(ui);
        self.drain_decode_results();

        // Drain completed thumbnail images from background workers
        while let Ok((path, img)) = self.workers.thumbnail_receiver.try_recv() {
            self.workers.thumbnail_pending.remove(&path);
            let is_currently_active = self
                .session
                .loaded_photo
                .as_ref()
                .is_some_and(|p| p.path == path);
            if !is_currently_active {
                if let Some(tex) = self.workers.thumbnail_textures.get_mut(&path) {
                    tex.set(img, egui::TextureOptions::LINEAR);
                } else {
                    let tex = ui.ctx().load_texture(
                        format!("thumb_{}", path.display()),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.workers.thumbnail_textures.insert(path, tex);
                }
            }
        }

        if !self.workers.thumbnail_pending.is_empty() {
            ui.ctx().request_repaint();
        }

        // Drain background DAM session indexing updates (bounded to 128 per frame to preserve 120 FPS)
        let dam_drained = self.drain_dam_indexing_events(128);
        if dam_drained > 0 {
            ui.ctx().request_repaint();
        }

        self.drain_export_results();

        if self.export.stats.is_exporting {
            ui.ctx().request_repaint();
        }

        // Automatically detect newly added or removed photos in the active folder every 1.5s
        if self.library.last_dir_poll.elapsed() >= std::time::Duration::from_millis(1500) {
            self.library.last_dir_poll = std::time::Instant::now();
            if self.poll_current_directory_changes() {
                ui.ctx().request_repaint();
            }
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(1500));

        // Sub-millisecond zero-latency preview texture update
        if self.session.needs_preview_update {
            self.update_preview_textures(ui.ctx());
        }

        if self.workers.is_decoding {
            ui.ctx().request_repaint();
        }

        self.render_top_bar(ui);
        self.render_status_bar(ui);

        // 3. Bottom Filmstrip Panel (redundant with the Lighttable Grid, so hidden in Grid mode)
        if self.layout_config.workspace.filmstrip_visible
            && self.library.grid.view_mode != crate::state::AppViewMode::Grid
        {
            self.render_filmstrip_panel(ui);
        }

        // 4. Left Sidebar Panel (Histogram + Explorer + Presets + EXIF)
        self.render_left_panel(ui);

        // 5. Right Darkroom Inspector Panel (Categorized Palettes + Active Filter + Collapsible Cards)
        self.render_darkroom_panel(ui);

        // 6. Central Viewport Area
        self.render_central_viewport(ui);

        // 7. Render interactive Export modal dialog if active
        self.render_export_dialog(ui.ctx());

        // 8. Render shortcuts cheat sheet dialog if active
        self.render_shortcuts_dialog(ui.ctx());

        // 9. Render "About" version dialog if active
        self.render_about_dialog(ui.ctx());

        // 9b. Render selective recipe paste dialog if active
        self.render_selective_paste_dialog(ui.ctx());

        // 10. Coalesced sidecar flush once continuous slider/curve pointer drag ends
        let pointer_down = ui.input(|i| i.pointer.any_down());
        self.flush_dirty_sidecar_if_idle(pointer_down);

        // 11. Track window inner size for session persistence
        if let Some(rect) = ui.ctx().input(|i| i.viewport().inner_rect) {
            let sz = rect.size();
            if sz.x >= 960.0 && sz.y >= 600.0 {
                self.layout_config.workspace.window_width = Some(sz.x);
                self.layout_config.workspace.window_height = Some(sz.y);
            }
        }
    }

    fn on_exit(&mut self) {
        self.layout_config.workspace.view_mode = self.library.grid.view_mode;
        self.layout_config.workspace.grid_thumb_size = Some(self.library.grid.grid_thumb_size);
        if let Some(loaded) = &self.session.loaded_photo {
            self.layout_config.explorer.last_open_photo = Some(loaded.path.clone());
            if self.session.sidecar_dirty {
                let rating = match self.library.photo_ratings.get(&loaded.path).copied() {
                    Some(r) => r,
                    None => loaded.rating,
                };
                save_photo_sidecars_lazy(
                    &loaded.path,
                    &self.session.grading,
                    rating,
                    self.library.session_read_only,
                );
            }
        }
        if let Some(global) = self.library.global_library.take() {
            let _ = global.checkpoint_and_close();
        }
        if let Some(dir) = &self.library.current_directory {
            self.layout_config.explorer.last_open_directory = Some(dir.clone());
        }
        self.layout_config.save();
    }
}
