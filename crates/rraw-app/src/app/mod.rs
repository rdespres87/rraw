#![forbid(unsafe_code)]

//! Interactive `eframe` / `egui` native macOS application shell for Rraw.

use std::path::PathBuf;

use rraw_core::{DisplayHeadroomProvider, SurfaceFormat};
#[cfg(target_os = "macos")]
use rraw_macos_edr::MacOsDisplayHeadroomProvider;
#[cfg(not(target_os = "macos"))]
use rraw_macos_edr::SdrFallbackHeadroomProvider;

pub use crate::controllers::*;
pub use crate::i18n::{I18nEngine, Key, Language};
pub use crate::preview::*;
pub use crate::state::*;

mod actions;
mod worker_drain;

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
    /// Synchronized 2-Up / 4-Up multi-image comparison and culling state.
    pub compare: crate::controllers::CompareViewportState,
    /// Image library, navigation, ratings and multi-selection controller.
    pub library: LibraryController,
    /// Batch export, modal dialogs and timelapse sequence controller.
    pub export: ExportBatchController,
    /// Live tethering (watched folder & USB/PTP) controller.
    pub tether: TetherController,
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
        library.grid.federated_mode = layout_config.workspace.library_grid_federated;
        library.grid.federated_filter = layout_config.workspace.library_filter.clone();
        library.grid.federated_filter.only_watched_roots = true;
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
                    None,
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

        let mut compare = crate::controllers::CompareViewportState::default();
        compare.set_layout(layout_config.workspace.compare_layout);
        for (dst, src) in compare
            .slots
            .iter_mut()
            .zip(layout_config.workspace.compare_slots.iter())
        {
            *dst = src.as_ref().filter(|p| p.is_file()).cloned();
        }

        let mut tether = TetherController::default();
        tether.watch_dir = layout_config
            .explorer
            .tether_watch_dir
            .as_ref()
            .filter(|p| p.is_dir())
            .cloned();
        tether.auto_switch = layout_config.explorer.tether_auto_switch;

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
            compare,
            library,
            export: ExportBatchController::new(),
            tether,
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
            compare: crate::controllers::CompareViewportState::default(),
            library,
            export: ExportBatchController::new(),
            tether: TetherController::default(),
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
            self.session.grading.masks.active_lasso_mask_idx = None;
            self.session.grading.masks.active_parametric_picker = None;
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
        } else if let Some(idx) = self.session.grading.masks.active_lasso_mask_idx {
            ActiveCanvasTool::Lasso(idx)
        } else if self.session.grading.masks.spot_tool_active {
            ActiveCanvasTool::SpotTool
        } else if let Some(target) = self.session.grading.masks.active_parametric_picker {
            ActiveCanvasTool::ParametricEyedropper(target)
        } else if self.viewport.point_color_picker_active {
            ActiveCanvasTool::PointColorEyedropper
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
        self.session.grading.masks.active_lasso_mask_idx = None;
        self.session.grading.masks.spot_tool_active = false;
        self.session.grading.masks.active_parametric_picker = None;
        self.viewport.point_color_picker_active = false;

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
            ActiveCanvasTool::Lasso(lasso_idx) => {
                self.session.grading.masks.active_lasso_mask_idx = Some(lasso_idx);
            }
            ActiveCanvasTool::SpotTool => {
                self.session.grading.masks.spot_tool_active = true;
            }
            ActiveCanvasTool::ParametricEyedropper(target) => {
                self.session.grading.masks.active_parametric_picker = Some(target);
            }
            ActiveCanvasTool::PointColorEyedropper => {
                self.viewport.point_color_picker_active = true;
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

    /// Drains completed or failed background thumbnail generation results into GPU textures.
    pub fn drain_thumbnail_results(&mut self, ctx: &egui::Context) {
        while let Ok((path, img_opt)) = self.workers.thumbnail_receiver.try_recv() {
            self.workers.thumbnail_pending.remove(&path);
            let Some(img) = img_opt else {
                self.workers.thumbnail_failed.insert(path);
                continue;
            };
            let is_currently_active = self
                .session
                .loaded_photo
                .as_ref()
                .is_some_and(|p| p.path == path);
            if !is_currently_active {
                if let Some(tex) = self.workers.thumbnail_textures.get_mut(&path) {
                    tex.set(img, egui::TextureOptions::LINEAR);
                } else {
                    let tex = ctx.load_texture(
                        format!("thumb_{}", path.display()),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.workers.thumbnail_textures.insert(path, tex);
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
        self.drain_demosaic_results();
        self.sync_active_demosaic_algorithm();
        self.library.folder_tree.drain_background_results();

        self.drain_thumbnail_results(ui.ctx());

        if !self.workers.thumbnail_pending.is_empty() {
            ui.ctx().request_repaint();
        }

        // Drain background DAM session indexing updates (bounded to 128 per frame to preserve 120 FPS)
        let dam_drained = self.drain_dam_indexing_events(128);
        if dam_drained > 0 {
            ui.ctx().request_repaint();
        }
        self.drain_dam_query_results();

        self.drain_export_results();
        self.drain_tether_events(ui.ctx());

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
        self.render_models_dialog(ui.ctx());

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
        self.library
            .grid
            .semantic_worker_cancel
            .store(true, std::sync::atomic::Ordering::Release);
        self.layout_config.workspace.view_mode = self.library.grid.view_mode;
        self.layout_config.workspace.library_grid_federated = self.library.grid.federated_mode;
        self.layout_config.workspace.library_filter = self.library.grid.federated_filter.clone();
        self.layout_config.workspace.grid_thumb_size = Some(self.library.grid.grid_thumb_size);
        if let Some(loaded) = &self.session.loaded_photo {
            self.layout_config.explorer.last_open_photo = Some(loaded.path.clone());
            if self.session.sidecar_dirty && !self.library.session_read_only {
                let rating = match self.library.photo_ratings.get(&loaded.path).copied() {
                    Some(r) => r,
                    None => loaded.rating,
                };
                let pick_status = self
                    .library
                    .photo_picks
                    .get(&loaded.path)
                    .copied()
                    .unwrap_or(rraw_core::PickStatus::Unflagged);
                let color_label = self
                    .library
                    .photo_labels
                    .get(&loaded.path)
                    .copied()
                    .unwrap_or(rraw_core::ColorLabel::None);
                let history = crate::sidecar::SidecarHistoryRef {
                    snapshots: &self.session.snapshots,
                    virtual_copies: &self.session.virtual_copies,
                    active_virtual_copy: self.session.active_virtual_copy,
                    master_recipe: self.session.master_recipe.as_deref(),
                    keywords: self
                        .library
                        .photo_keywords
                        .get(&loaded.path)
                        .map(Vec::as_slice),
                };
                crate::sidecar::save_photo_sidecars_with_history(
                    &loaded.path,
                    &self.session.grading,
                    rating,
                    pick_status,
                    color_label,
                    history,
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
