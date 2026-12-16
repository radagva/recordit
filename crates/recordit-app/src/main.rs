#![forbid(unsafe_code)]

//! Recordit — personalized macOS video recording studio built with Rust and anomalyco/rune.

mod canvas;
mod dock;
mod engine;
mod guides_overlay;
mod hotkeys;
mod modals;
mod pill;
mod safe_zone;

use canvas::preview_stage;
use dock::{bottom_studio_dock, telemetry_status_bar};
use engine::{
    CanvasSettings, EngineCommand, EngineSnapshot, StudioEngineHandle, render_placeholder_preview,
};
use guides_overlay::{
    ScreenGuidesState, build_guides_overlay, render_monitor_guides_frame, sync_guides_overlay,
};
use hotkeys::{HotkeyAction, hotkeys_modal, key_event_to_accelerator, sync_global_shortcuts};
use modals::{ReplaySession, phone_qr_modal, replay_trim_modal};
use pill::{
    PillState, build_pill_overlay, create_tray, demo_notch_ears, render_notch_shell, sync_pill,
    update_tray,
};
use recordit_core::{
    CameraBackground, FrameRate, LayerConfig, LayerMaskShape, LayerSource, NormRect, PresetKind,
    ResolutionTier, Scene, ScreenTarget, StudioPreferences, SystemTelemetry, default_output_dir,
    generate_recording_path,
};
use rune::{
    App, AppHandle, AppSpec, Chrome, Color, ColorScheme, Cx, El, Key, KeyEvent, OverlayHandle,
    Pixels, ShortcutId, SurfaceFit, TextEdit, TextStyle, Titlebar, Tray, Tx, col, el, oklch,
    oklcha, row, spacer, text,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Divider, Kit, Switch};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DOCK_ICON_IDLE_PNG: &[u8] = include_bytes!("../assets/icon_idle_512.png");
const DOCK_ICON_RECORDING_PNG: &[u8] = include_bytes!("../assets/icon_recording_512.png");
const TITLEBAR_ICON_IDLE_PNG: &[u8] = include_bytes!("../assets/icon_idle_64.png");
const TITLEBAR_ICON_RECORDING_PNG: &[u8] = include_bytes!("../assets/icon_recording_64.png");

// ---------------------------------------------------------------------------
// Studio Color Tokens (Obsidian + Violet Creator Studio)
// ---------------------------------------------------------------------------

pub(crate) struct StudioColors {
    pub bg: Color,
    pub panel: Color,
    pub stage: Color,
    pub card: Color,
    pub card_active: Color,
    pub border: Color,
    pub border_active: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub record_red: Color,
    pub record_red_dim: Color,
    pub meter_green: Color,
    pub meter_amber: Color,
}

pub(crate) fn studio_colors() -> StudioColors {
    StudioColors {
        bg: oklch(0.115, 0.010, 275.0),
        panel: oklch(0.135, 0.012, 275.0),
        stage: oklch(0.095, 0.008, 275.0),
        card: oklch(0.175, 0.014, 275.0),
        card_active: oklch(0.24, 0.075, 285.0),
        border: oklcha(1.0, 0.0, 0.0, 0.08),
        border_active: oklch(0.62, 0.21, 285.0),
        text: oklch(0.95, 0.005, 275.0),
        muted: oklch(0.65, 0.012, 275.0),
        accent: oklch(0.64, 0.21, 285.0),
        record_red: oklch(0.60, 0.23, 25.0),
        record_red_dim: oklcha(0.60, 0.23, 25.0, 0.18),
        meter_green: oklch(0.73, 0.17, 150.0),
        meter_amber: oklch(0.78, 0.16, 75.0),
    }
}

// ---------------------------------------------------------------------------
// Application State
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenMenu {
    Camera,
    Screen,
    Mic,
    AppAudio,
    CameraMask,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScreenCropMode {
    Full,
    CenterPortrait,
}

pub(crate) struct StudioState {
    pub prefs: StudioPreferences,
    prefs_path: PathBuf,
    persist_enabled: bool,

    pub canvas: CanvasSettings,
    pub preview: Pixels,
    pub phone_qr: Pixels,
    pub brand_icon_idle: Pixels,
    pub brand_icon_recording: Pixels,
    pub engine: Option<StudioEngineHandle>,
    pub snap: EngineSnapshot,

    app_handle: Option<AppHandle<StudioState>>,
    pill_handle: Option<OverlayHandle<PillState>>,
    guides_handle: Option<OverlayHandle<ScreenGuidesState>>,
    tray: Option<Tray>,
    registered_shortcuts: Vec<ShortcutId>,

    // Interactive canvas & scene editing state
    pub selected_layer: Option<usize>,
    pub drag_origin: Option<(usize, LayerConfig)>,
    pub active_snap: (Option<f32>, Option<f32>),
    pub renaming_scene_id: Option<String>,
    pub rename_edit: TextEdit,

    // Countdown, hotkeys, phone QR & replay/trim modals
    pub countdown_secs: Option<u8>,
    countdown_started_at: Option<Instant>,
    pub hotkeys_open: bool,
    pub capturing_hotkey: Option<HotkeyAction>,
    pub hotkey_error: Option<String>,
    pub phone_modal_open: bool,
    pub use_phone_camera: bool,
    pub replay: Option<ReplaySession>,
    last_finished_seq: u64,

    // Device & audio state
    pub selected_camera: Option<String>,
    pub selected_screen_key: String,
    pub screen_crop: ScreenCropMode,
    pub selected_mic: Option<String>,
    pub selected_audio_app_key: String,

    pub mic_volume: f32,
    pub mic_muted: bool,
    pub sys_audio_enabled: bool,
    pub sys_volume: f32,
    pub sys_muted: bool,
    pub phone_volume: f32,
    pub phone_muted: bool,

    output_dir: PathBuf,
    pub open_menu: Option<OpenMenu>,

    /// Synthetic overrides used only for headless preview scenes (`--snap`).
    pub demo_recording: bool,
    pub demo_paused: bool,
    pub demo_telemetry: Option<SystemTelemetry>,
    pub demo_notch_preview: bool,
    pub demo_guides_preview: bool,

    // Last tray, Dock icon & monitor-guides sync values so we don't rebuild unnecessarily.
    last_tray_state: (bool, bool, u64, bool, String),
    last_dock_icon_recording: Option<bool>,
    last_guides_display: Option<Option<u32>>,
}

impl Default for StudioState {
    fn default() -> Self {
        let prefs = StudioPreferences::default();
        let state = Self::from_preferences(prefs, StudioPreferences::default_path(), false);
        render_placeholder_preview(&state.preview, &state.canvas);
        state
    }
}

impl StudioState {
    fn from_preferences(
        prefs: StudioPreferences,
        prefs_path: PathBuf,
        persist_enabled: bool,
    ) -> Self {
        let mut canvas = CanvasSettings::default();
        if let Some(sc) = prefs
            .scenes
            .iter()
            .find(|s| s.id == prefs.active_scene_id)
            .or_else(|| prefs.scenes.first())
        {
            canvas.layers = sc.layers(canvas.is_portrait()).to_vec();
        }
        canvas.camera_background = prefs.camera_background.clone();
        let preview = Pixels::new();
        let phone_qr = Pixels::new();
        let brand_icon_idle = Pixels::new();
        let brand_icon_recording = Pixels::new();
        if let Some((w, h, rgba)) =
            recordit_compositor::decode_image_bytes_rgba(TITLEBAR_ICON_IDLE_PNG)
        {
            brand_icon_idle.set(w, h, rgba);
        }
        if let Some((w, h, rgba)) =
            recordit_compositor::decode_image_bytes_rgba(TITLEBAR_ICON_RECORDING_PNG)
        {
            brand_icon_recording.set(w, h, rgba);
        }
        render_placeholder_preview(&preview, &canvas);
        Self {
            prefs,
            prefs_path,
            persist_enabled,
            canvas,
            preview,
            phone_qr,
            brand_icon_idle,
            brand_icon_recording,
            engine: None,
            snap: EngineSnapshot::default(),
            app_handle: None,
            pill_handle: None,
            guides_handle: None,
            tray: None,
            registered_shortcuts: Vec::new(),
            selected_layer: None,
            drag_origin: None,
            active_snap: (None, None),
            renaming_scene_id: None,
            rename_edit: TextEdit::new(""),
            countdown_secs: None,
            countdown_started_at: None,
            hotkeys_open: false,
            capturing_hotkey: None,
            hotkey_error: None,
            phone_modal_open: false,
            use_phone_camera: false,
            replay: None,
            last_finished_seq: 0,
            selected_camera: None,
            selected_screen_key: "display:default".into(),
            screen_crop: ScreenCropMode::Full,
            selected_mic: None,
            selected_audio_app_key: "all".into(),
            mic_volume: 1.0,
            mic_muted: false,
            sys_audio_enabled: true,
            sys_volume: 0.85,
            sys_muted: false,
            phone_volume: 1.0,
            phone_muted: false,
            output_dir: default_output_dir(),
            open_menu: None,
            demo_recording: false,
            demo_paused: false,
            demo_telemetry: None,
            demo_notch_preview: false,
            demo_guides_preview: false,
            last_tray_state: (false, false, 0, false, String::new()),
            last_dock_icon_recording: None,
            last_guides_display: None,
        }
    }

    fn start_live_services(
        &mut self,
        handle: AppHandle<StudioState>,
        pill: OverlayHandle<PillState>,
        guides: OverlayHandle<ScreenGuidesState>,
    ) {
        self.app_handle = Some(handle.clone());
        self.pill_handle = Some(pill);
        self.guides_handle = Some(guides);

        let loaded = StudioPreferences::load_from(&self.prefs_path);
        self.prefs = loaded;
        self.canvas.camera_background = self.prefs.camera_background.clone();
        self.persist_enabled = true;
        self.sync_canvas_from_active_scene();

        self.rebind_global_shortcuts();

        if self.tray.is_none() {
            self.tray = create_tray(handle);
        }

        // Apply our classic camera lens Dock icon immediately on launch.
        recordit_compositor::set_macos_dock_icon(DOCK_ICON_IDLE_PNG);
        self.last_dock_icon_recording = Some(false);

        if self.engine.is_none() {
            let engine = StudioEngineHandle::start(
                self.preview.clone(),
                self.phone_qr.clone(),
                self.canvas.clone(),
            );
            engine.send(EngineCommand::SetMicAudio {
                volume: self.mic_volume,
                muted: self.mic_muted,
            });
            engine.send(EngineCommand::SetSystemAudio {
                volume: self.sys_volume,
                muted: self.sys_muted || !self.sys_audio_enabled,
            });
            engine.send(EngineCommand::SetPhoneAudio {
                volume: self.phone_volume,
                muted: self.phone_muted,
            });
            engine.send(EngineCommand::SetSeparateAudioTracks(
                self.prefs.separate_audio_tracks,
            ));
            self.engine = Some(engine);
        }

        self.sync_status_surfaces();
    }

    pub fn save_preferences(&self) {
        if self.persist_enabled {
            let _ = self.prefs.save_to(&self.prefs_path);
        }
    }

    pub fn rebind_global_shortcuts(&mut self) {
        if let Some(handle) = &self.app_handle {
            self.hotkey_error = sync_global_shortcuts(
                handle,
                &mut self.registered_shortcuts,
                &self.prefs.hotkeys,
            );
        }
    }

    pub fn is_recording(&self) -> bool {
        self.demo_recording || self.snap.is_recording
    }

    pub fn is_paused(&self) -> bool {
        self.demo_paused || self.snap.is_paused
    }

    pub fn elapsed_secs(&self) -> u64 {
        if self.demo_recording {
            14
        } else {
            self.snap.recording_elapsed_secs
        }
    }

    pub fn effective_telemetry(&self) -> SystemTelemetry {
        self.demo_telemetry.unwrap_or(self.snap.telemetry)
    }

    pub fn active_scene(&self) -> Option<&Scene> {
        self.prefs
            .scenes
            .iter()
            .find(|s| s.id == self.prefs.active_scene_id)
            .or_else(|| self.prefs.scenes.first())
    }

    pub fn active_scene_mut(&mut self) -> Option<&mut Scene> {
        let active_id = self.prefs.active_scene_id.clone();
        if let Some(pos) = self.prefs.scenes.iter().position(|s| s.id == active_id) {
            self.prefs.scenes.get_mut(pos)
        } else {
            self.prefs.scenes.first_mut()
        }
    }

    pub fn active_layers(&self) -> &[LayerConfig] {
        let portrait = self.canvas.is_portrait();
        self.active_scene()
            .map(|sc| sc.layers(portrait))
            .unwrap_or(&[])
    }

    fn sync_canvas_from_active_scene(&mut self) {
        let portrait = self.canvas.is_portrait();
        let layers = self
            .active_scene()
            .map(|sc| sc.layers(portrait).to_vec())
            .unwrap_or_default();
        self.canvas.layers = layers;
        self.sync_canvas();
    }

    fn sync_canvas(&mut self) {
        if let Some(engine) = &self.engine {
            engine.send(EngineCommand::UpdateCanvas(self.canvas.clone()));
        } else {
            render_placeholder_preview(&self.preview, &self.canvas);
        }
        self.sync_guides_surface();
    }

    pub fn update_layer(&mut self, idx: usize, f: impl FnOnce(&mut LayerConfig)) {
        let portrait = self.canvas.is_portrait();
        if let Some(sc) = self.active_scene_mut()
            && let Some(layer) = sc.layers_mut(portrait).get_mut(idx)
        {
            f(layer);
        }
        self.sync_canvas_from_active_scene();
    }

    pub fn toggle_layer_locked(&mut self, idx: usize) {
        self.update_layer(idx, |l| l.locked = !l.locked);
        self.save_preferences();
    }

    pub fn toggle_layer_visible(&mut self, idx: usize) {
        self.update_layer(idx, |l| l.visible = !l.visible);
        self.save_preferences();
    }

    pub fn set_camera_background(&mut self, bg: CameraBackground) {
        self.prefs.camera_background = bg.clone();
        self.canvas.camera_background = bg;
        self.sync_canvas();
        self.save_preferences();
        self.sync_status_surfaces();
    }

    /// Quick one-click toggle from the MacBook Notch drawer (`Off → Cutout → Blur → Off`).
    pub fn cycle_camera_bg_quick(&mut self) {
        let next = match self.prefs.camera_background {
            CameraBackground::None => CameraBackground::Remove,
            CameraBackground::Remove => CameraBackground::Blur { strength: 0.65 },
            _ => CameraBackground::None,
        };
        self.set_camera_background(next);
    }

    pub fn pick_custom_background_file(&self, is_video: bool) {
        let Some(handle) = self.app_handle.clone() else {
            return;
        };
        std::thread::spawn(move || {
            if let Some(path) = recordit_compositor::pick_background_file(is_video) {
                let bg = if is_video {
                    CameraBackground::Video { path }
                } else {
                    CameraBackground::Image { path }
                };
                handle.update(move |st, _| st.set_camera_background(bg));
            }
        });
    }

    pub fn open_phone_qr_modal(&mut self) {
        self.phone_modal_open = true;
        if let Some(engine) = &self.engine {
            engine.send(EngineCommand::StartPhoneServer);
        }
    }

    pub fn set_use_phone_camera(&mut self, use_phone: bool) {
        self.use_phone_camera = use_phone;
        if let Some(engine) = &self.engine {
            engine.send(EngineCommand::SetUsePhoneCamera(use_phone));
        }
    }

    pub fn snap_canvas_to_orientation(&mut self, portrait: bool) {
        if self.is_recording() || self.countdown_secs.is_some() {
            return;
        }
        if self.canvas.preset == PresetKind::Custom {
            let (w, h) = self.canvas.custom_size;
            if (h > w) != portrait {
                self.canvas.custom_size = (h, w);
            }
        } else if portrait {
            self.canvas.preset = PresetKind::InstagramReels;
        } else {
            self.canvas.preset = PresetKind::YouTubeVideo;
        }
        self.selected_layer = None;
        self.sync_canvas_from_active_scene();
    }

    pub fn open_replay(&mut self, path: PathBuf) {
        self.replay = Some(ReplaySession::open_clip(path));
    }

    pub fn close_replay(&mut self) {
        if let Some(r) = self.replay.take()
            && let Some(p) = r.player
        {
            p.pause();
        }
    }

    pub fn reveal_replay_in_finder(&self) {
        if let Some(r) = &self.replay {
            let _ = std::process::Command::new("open")
                .arg("-R")
                .arg(&r.path)
                .spawn();
        }
    }

    pub fn export_trimmed_copy(&mut self) {
        let Some(r) = self.replay.as_mut() else {
            return;
        };
        if r.trimming {
            return;
        }
        let src = r.path.clone();
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "clip".into());
        let dst = src.with_file_name(format!("{stem}_trimmed.mp4"));
        let start = r.trim_in;
        let end = r.trim_out;
        r.trimming = true;
        r.trim_status = Some("Saving lossless trimmed copy…".into());

        let Some(handle) = self.app_handle.clone() else {
            return;
        };
        std::thread::spawn(move || {
            let res = recordit_encode::trim_mp4_lossless(&src, &dst, start, end);
            handle.update(move |st, _| {
                if let Some(r) = st.replay.as_mut() {
                    r.trimming = false;
                    match res {
                        Ok(saved) => {
                            let name = saved
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            r.trim_status = Some(format!("Saved: {name}"));
                        }
                        Err(e) => {
                            r.trim_status = Some(format!("Trim error: {e}"));
                        }
                    }
                }
            });
        });
    }

    pub fn sync_phone_audio(&self) {
        if let Some(engine) = &self.engine {
            engine.send(EngineCommand::SetPhoneAudio {
                volume: self.phone_volume,
                muted: self.phone_muted,
            });
        }
    }

    pub fn reorder_layer(&mut self, idx: usize) {
        let portrait = self.canvas.is_portrait();
        if let Some(sc) = self.active_scene_mut() {
            let layers = sc.layers_mut(portrait);
            if idx < layers.len() && layers.len() > 1 {
                let item = layers.remove(idx);
                if idx + 1 < layers.len() + 1 {
                    layers.push(item);
                    self.selected_layer = Some(layers.len() - 1);
                } else {
                    layers.insert(0, item);
                    self.selected_layer = Some(0);
                }
            }
        }
        self.sync_canvas_from_active_scene();
        self.save_preferences();
    }

    pub fn toggle_source_in_active_scene(&mut self, source: LayerSource) {
        let portrait = self.canvas.is_portrait();
        if let Some(sc) = self.active_scene_mut() {
            let layers = sc.layers_mut(portrait);
            if let Some(pos) = layers.iter().position(|l| l.source == source) {
                if layers.len() > 1 {
                    layers.remove(pos);
                    self.selected_layer = None;
                }
            } else {
                let new_layer = match source {
                    LayerSource::Screen => LayerConfig::full_bleed(LayerSource::Screen, false),
                    LayerSource::Camera => LayerConfig {
                        source: LayerSource::Camera,
                        x: if portrait { 0.54 } else { 0.72 },
                        y: if portrait { 0.62 } else { 0.64 },
                        width: if portrait { 0.42 } else { 0.25 },
                        height: if portrait { 0.26 } else { 0.31 },
                        fit: recordit_core::FitMode::Cover,
                        corner_radius: 0.10,
                        mirror_x: true,
                        visible: true,
                        is_circle: false,
                        mask_shape: LayerMaskShape::Rounded,
                        border_width: 2.5,
                        border_color: [255, 255, 255, 220],
                        shadow: true,
                        locked: false,
                    },
                };
                if source == LayerSource::Screen {
                    layers.insert(0, new_layer);
                    self.selected_layer = Some(0);
                } else {
                    layers.push(new_layer);
                    self.selected_layer = Some(layers.len() - 1);
                }
            }
        }
        self.sync_canvas_from_active_scene();
        self.save_preferences();
    }

    pub fn toggle_dock_collapsed(&mut self) {
        self.prefs.dock_collapsed = !self.prefs.dock_collapsed;
        self.open_menu = None;
        self.save_preferences();
    }

    pub fn toggle_on_screen_guides(&mut self) {
        self.prefs.on_screen_guides_enabled = !self.prefs.on_screen_guides_enabled;
        self.save_preferences();
        self.sync_status_surfaces();
    }

    fn selected_display_id(&self) -> Option<u32> {
        if let Some(id_str) = self.selected_screen_key.strip_prefix("display:")
            && let Ok(id) = id_str.parse::<u32>()
        {
            return Some(id);
        }
        self.snap
            .displays
            .iter()
            .find(|d| d.is_main)
            .or_else(|| self.snap.displays.first())
            .map(|d| d.id)
    }

    pub fn sync_guides_surface(&mut self) {
        let Some(guides) = self.guides_handle.clone() else {
            return;
        };
        let (canvas_w, canvas_h) = self.canvas.output_dimensions();
        let screen_region = match self.screen_crop {
            ScreenCropMode::Full => NormRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            ScreenCropMode::CenterPortrait => NormRect {
                x: 0.25,
                y: 0.0,
                width: 0.50,
                height: 1.0,
            },
        };
        let screen_layer = self
            .canvas
            .layers
            .iter()
            .find(|l| l.source == LayerSource::Screen && l.visible)
            .cloned();
        let next_state = ScreenGuidesState {
            is_recording: self.is_recording(),
            is_paused: self.is_paused(),
            countdown_secs: self.countdown_secs,
            preset: self.canvas.preset,
            canvas_w,
            canvas_h,
            screen_region,
            screen_layer,
            safe_zone: self.canvas.preset.safe_zone(),
        };
        let display_id = self.selected_display_id();
        sync_guides_overlay(
            &guides,
            self.prefs.on_screen_guides_enabled,
            display_id,
            next_state,
            &mut self.last_guides_display,
        );
    }

    pub fn active_camera_mask_shape(&self) -> LayerMaskShape {
        self.active_layers()
            .iter()
            .find(|l| l.source == LayerSource::Camera)
            .map(LayerConfig::effective_mask_shape)
            .unwrap_or(LayerMaskShape::Rect)
    }

    pub fn set_camera_mask_shape(&mut self, shape: LayerMaskShape) {
        let cam_idx = self
            .active_layers()
            .iter()
            .position(|l| l.source == LayerSource::Camera);
        if let Some(idx) = cam_idx {
            self.update_layer(idx, |l| l.set_mask_shape(shape));
            self.save_preferences();
        }
    }

    pub fn pick_camera_mask_image(&mut self, target_idx: Option<usize>) {
        if let Some(path) = recordit_compositor::pick_background_file(false) {
            let idx = target_idx.or_else(|| {
                self.active_layers()
                    .iter()
                    .position(|l| l.source == LayerSource::Camera)
            });
            if let Some(i) = idx {
                self.update_layer(i, |l| {
                    l.set_mask_shape(LayerMaskShape::CustomImage { path });
                });
                self.save_preferences();
            }
        }
    }

    pub fn reset_active_scene_layout(&mut self) {
        let portrait = self.canvas.is_portrait();
        if let Some(sc) = self.active_scene_mut() {
            sc.reset_layout(portrait);
        }
        self.selected_layer = None;
        self.sync_canvas_from_active_scene();
        self.save_preferences();
    }

    pub fn select_scene(&mut self, id: &str) {
        if self.prefs.scenes.iter().any(|s| s.id == id) {
            self.prefs.active_scene_id = id.to_string();
            self.selected_layer = None;
            self.sync_canvas_from_active_scene();
            self.save_preferences();
            self.sync_status_surfaces();
        }
    }

    pub fn select_scene_by_index(&mut self, idx: usize) {
        if let Some(sc) = self.prefs.scenes.get(idx) {
            let id = sc.id.clone();
            self.select_scene(&id);
        }
    }

    pub fn cycle_next_scene(&mut self) {
        if self.prefs.scenes.is_empty() {
            return;
        }
        let cur = self
            .prefs
            .scenes
            .iter()
            .position(|s| s.id == self.prefs.active_scene_id)
            .unwrap_or(0);
        let next = (cur + 1) % self.prefs.scenes.len();
        let next_id = self.prefs.scenes[next].id.clone();
        self.select_scene(&next_id);
    }

    pub fn add_custom_scene(&mut self) {
        let n = self.prefs.scenes.len() + 1;
        let mut id = format!("custom-{n}");
        let mut bump = n;
        while self.prefs.scenes.iter().any(|s| s.id == id) {
            bump += 1;
            id = format!("custom-{bump}");
        }
        let mut scene = Scene::new_custom(id.clone(), format!("Custom {bump}"));
        if let Some(cur) = self.active_scene() {
            scene.portrait_layers = cur.portrait_layers.clone();
            scene.landscape_layers = cur.landscape_layers.clone();
        }
        self.prefs.scenes.push(scene);
        self.prefs.active_scene_id = id.clone();
        self.selected_layer = None;
        self.start_rename_scene(&id);
        self.sync_canvas_from_active_scene();
        self.save_preferences();
    }

    pub fn duplicate_active_scene(&mut self) {
        let Some(cur) = self.active_scene().cloned() else {
            return;
        };
        let mut bump = self.prefs.scenes.len() + 1;
        let mut id = format!("copy-{bump}");
        while self.prefs.scenes.iter().any(|s| s.id == id) {
            bump += 1;
            id = format!("copy-{bump}");
        }
        let copy = Scene {
            id: id.clone(),
            name: format!("{} Copy", cur.name),
            builtin: None,
            portrait_layers: cur.portrait_layers,
            landscape_layers: cur.landscape_layers,
        };
        self.prefs.scenes.push(copy);
        self.prefs.active_scene_id = id;
        self.selected_layer = None;
        self.sync_canvas_from_active_scene();
        self.save_preferences();
    }

    pub fn delete_scene(&mut self, id: &str) {
        if self.prefs.scenes.len() <= 1 {
            return;
        }
        if let Some(pos) = self.prefs.scenes.iter().position(|s| s.id == id) {
            if self.prefs.scenes[pos].builtin.is_some() {
                return;
            }
            self.prefs.scenes.remove(pos);
            if self.prefs.active_scene_id == id {
                let fallback = self.prefs.scenes[pos.saturating_sub(1)].id.clone();
                self.prefs.active_scene_id = fallback;
            }
            if self.renaming_scene_id.as_deref() == Some(id) {
                self.renaming_scene_id = None;
            }
            self.selected_layer = None;
            self.sync_canvas_from_active_scene();
            self.save_preferences();
        }
    }

    pub fn start_rename_scene(&mut self, id: &str) {
        if let Some(sc) = self.prefs.scenes.iter().find(|s| s.id == id) {
            let mut edit = TextEdit::new(&sc.name);
            edit.focused = true;
            edit.set_selection(0, edit.text.len());
            self.rename_edit = edit;
            self.renaming_scene_id = Some(id.to_string());
        }
    }

    pub fn commit_rename_scene(&mut self) {
        if let Some(id) = self.renaming_scene_id.take() {
            let new_name = self.rename_edit.text.trim().to_string();
            if !new_name.is_empty()
                && let Some(sc) = self.prefs.scenes.iter_mut().find(|s| s.id == id)
            {
                sc.name = new_name;
                self.save_preferences();
            }
        }
    }

    pub fn sync_mic_audio(&self) {
        if let Some(engine) = &self.engine {
            engine.send(EngineCommand::SetMicAudio {
                volume: self.mic_volume,
                muted: self.mic_muted,
            });
        }
    }

    pub fn sync_sys_audio(&self) {
        if let Some(engine) = &self.engine {
            engine.send(EngineCommand::SetSystemAudio {
                volume: self.sys_volume,
                muted: self.sys_muted || !self.sys_audio_enabled,
            });
        }
    }

    pub fn toggle_mic_mute(&mut self) {
        self.mic_muted = !self.mic_muted;
        self.sync_mic_audio();
        self.sync_status_surfaces();
    }

    fn set_preset(&mut self, preset: PresetKind) {
        if self.is_recording() || self.countdown_secs.is_some() {
            return;
        }
        self.canvas.preset = preset;
        self.selected_layer = None;
        self.sync_canvas_from_active_scene();
    }

    pub fn trigger_record_toggle(&mut self) {
        if self.demo_recording {
            self.demo_recording = false;
            self.demo_paused = false;
            return;
        }
        if self.countdown_secs.is_some() {
            self.cancel_countdown();
            return;
        }
        if self.snap.is_recording {
            self.stop_recording();
        } else if self.prefs.countdown_enabled {
            self.countdown_secs = Some(3);
            self.countdown_started_at = Some(Instant::now());
            self.sync_status_surfaces();
        } else {
            self.begin_recording_now();
        }
    }

    pub fn cancel_countdown(&mut self) {
        self.countdown_secs = None;
        self.countdown_started_at = None;
        self.sync_status_surfaces();
    }

    fn begin_recording_now(&mut self) {
        self.countdown_secs = None;
        self.countdown_started_at = None;
        if let Some(engine) = &self.engine {
            let path = generate_recording_path(&self.output_dir, self.canvas.preset);
            engine.send(EngineCommand::StartRecording(path));
        }
        self.sync_status_surfaces();
    }

    pub fn stop_recording(&mut self) {
        self.countdown_secs = None;
        self.countdown_started_at = None;
        if let Some(engine) = &self.engine {
            engine.send(EngineCommand::StopRecording);
        }
        self.sync_status_surfaces();
    }

    pub fn toggle_pause(&mut self) {
        if self.demo_recording {
            self.demo_paused = !self.demo_paused;
            return;
        }
        if self.snap.is_recording
            && let Some(engine) = &self.engine
        {
            engine.send(EngineCommand::SetPaused(!self.snap.is_paused));
        }
    }

    pub fn sync_status_surfaces(&mut self) {
        let scene_name = self
            .active_scene()
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Scene".into());
        let rec = self.is_recording();
        let paused = self.is_paused();
        let elapsed = self.elapsed_secs();

        if let Some(pill) = &self.pill_handle {
            let scenes: Vec<(String, String)> = self
                .prefs
                .scenes
                .iter()
                .map(|sc| (sc.id.clone(), sc.name.clone()))
                .collect();
            let bg_label = match self.prefs.camera_background {
                CameraBackground::Remove => "Cutout".to_string(),
                _ => self.prefs.camera_background.mode_label().to_string(),
            };
            sync_pill(
                pill,
                self.prefs.floating_pill_enabled,
                rec,
                paused,
                self.countdown_secs,
                elapsed,
                self.prefs.active_scene_id.clone(),
                scenes,
                self.mic_muted,
                self.snap.mic_level,
                bg_label,
                self.prefs.on_screen_guides_enabled,
            );
        }

        self.sync_guides_surface();

        let next_tray = (rec, paused, elapsed, self.mic_muted, scene_name.clone());
        if next_tray != self.last_tray_state {
            if let Some(tray) = &self.tray {
                update_tray(tray, rec, paused, elapsed, self.mic_muted, &scene_name);
            }
            self.last_tray_state = next_tray;
        }

        if self.app_handle.is_some() && self.last_dock_icon_recording != Some(rec) {
            let icon_bytes = if rec {
                DOCK_ICON_RECORDING_PNG
            } else {
                DOCK_ICON_IDLE_PNG
            };
            recordit_compositor::set_macos_dock_icon(icon_bytes);
            self.last_dock_icon_recording = Some(rec);
        }
    }

    pub fn apply_screen_selection(&mut self, key: String) {
        self.selected_screen_key = key.clone();
        let target = if let Some(id_str) = key.strip_prefix("window:") {
            id_str.parse::<u32>().ok().map(ScreenTarget::Window)
        } else if let Some(id_str) = key.strip_prefix("display:") {
            id_str.parse::<u32>().ok().map(|display_id| match self.screen_crop {
                ScreenCropMode::Full => ScreenTarget::Display(display_id),
                ScreenCropMode::CenterPortrait => ScreenTarget::Region {
                    display_id,
                    x: 0.25,
                    y: 0.0,
                    width: 0.50,
                    height: 1.0,
                },
            })
        } else {
            None
        };

        if let (Some(target), Some(engine)) = (target, &self.engine) {
            engine.send(EngineCommand::SelectScreen(target));
        }
        self.sync_guides_surface();
    }
}

fn poll(s: &mut StudioState, _dt: f64, tx: &mut Tx) -> bool {
    let mut changed = false;

    if let Some(started) = s.countdown_started_at {
        tx.wake_after(Duration::from_millis(50));
        let elapsed = started.elapsed().as_secs();
        if elapsed >= 3 {
            s.begin_recording_now();
            changed = true;
        } else {
            let rem = (3 - elapsed) as u8;
            if s.countdown_secs != Some(rem) {
                s.countdown_secs = Some(rem);
                s.sync_status_surfaces();
                changed = true;
            }
        }
    }

    if let Some(r) = s.replay.as_mut() {
        r.sync_duration();
        if r.player.as_ref().is_some_and(rune::Player::is_playing) {
            tx.wake_after(Duration::from_millis(50));
            changed = true;
        }
    }

    let Some(engine) = &s.engine else {
        return changed;
    };
    let next = engine.snapshot();
    // Use a calmer 85 ms UI wake cadence while idle (12 Hz) and snappier 50 ms while recording.
    let wake_ms = if next.is_recording || s.countdown_secs.is_some() {
        50
    } else {
        85
    };
    tx.wake_after(Duration::from_millis(wake_ms));

    if s.selected_camera.is_none()
        && let Some(first) = next.cameras.first()
    {
        s.selected_camera = Some(first.id.clone());
    }
    if s.selected_screen_key == "display:default"
        && let Some(main_disp) = next.displays.iter().find(|d| d.is_main).or(next.displays.first())
    {
        s.selected_screen_key = format!("display:{}", main_disp.id);
    }
    if s.selected_mic.is_none()
        && let Some(mic) = next
            .microphones
            .iter()
            .find(|m| m.is_default)
            .or(next.microphones.first())
    {
        s.selected_mic = Some(mic.id.clone());
    }

    let engine_changed = (next.mic_level - s.snap.mic_level).abs() > 0.025
        || (next.sys_level - s.snap.sys_level).abs() > 0.025
        || (next.phone_level - s.snap.phone_level).abs() > 0.025
        || next.is_recording != s.snap.is_recording
        || next.is_paused != s.snap.is_paused
        || next.recording_elapsed_secs != s.snap.recording_elapsed_secs
        || next.telemetry != s.snap.telemetry
        || next.cameras != s.snap.cameras
        || next.displays != s.snap.displays
        || next.windows != s.snap.windows
        || next.audio_apps != s.snap.audio_apps
        || next.microphones != s.snap.microphones
        || next.last_saved_path != s.snap.last_saved_path
        || next.finished_seq != s.snap.finished_seq
        || next.status_message != s.snap.status_message
        || next.camera_active != s.snap.camera_active
        || next.screen_active != s.snap.screen_active
        || next.screen_permission_missing != s.snap.screen_permission_missing
        || next.camera_is_portrait != s.snap.camera_is_portrait
        || next.phone_status != s.snap.phone_status
        || next.using_phone_camera != s.snap.using_phone_camera;

    let newly_finished = if next.finished_seq != s.last_finished_seq {
        s.last_finished_seq = next.finished_seq;
        next.last_saved_path.clone()
    } else {
        None
    };

    let phone_just_connected = next.phone_status.connected && !s.snap.phone_status.connected;

    let surface_needs_sync = next.is_recording != s.snap.is_recording
        || next.is_paused != s.snap.is_paused
        || next.recording_elapsed_secs != s.snap.recording_elapsed_secs
        || next.displays != s.snap.displays
        || (next.is_recording && (next.mic_level - s.snap.mic_level).abs() > 0.04);

    s.snap = next;
    if phone_just_connected && s.phone_modal_open {
        s.set_use_phone_camera(true);
    }
    if let Some(path) = newly_finished {
        s.open_replay(path);
    }
    if surface_needs_sync {
        s.sync_status_surfaces();
    }
    changed || engine_changed
}

fn on_key(s: &mut StudioState, event: &KeyEvent, _tx: &mut Tx) -> bool {
    if let Some(action) = s.capturing_hotkey {
        if matches!(event.key, Key::Escape) {
            s.capturing_hotkey = None;
            return true;
        }
        if let Some(accel) = key_event_to_accelerator(event) {
            action.set(&mut s.prefs.hotkeys, accel);
            s.capturing_hotkey = None;
            s.rebind_global_shortcuts();
            s.save_preferences();
            return true;
        }
        return false;
    }

    if event.mods.cmd
        && matches!(&event.key, Key::Text(t) if t.eq_ignore_ascii_case("b"))
        && s.renaming_scene_id.is_none()
    {
        s.toggle_dock_collapsed();
        return true;
    }

    if event.mods.cmd
        && matches!(&event.key, Key::Text(t) if t.eq_ignore_ascii_case("g"))
        && s.renaming_scene_id.is_none()
    {
        s.toggle_on_screen_guides();
        return true;
    }

    if matches!(event.key, Key::Escape) {
        if s.countdown_secs.is_some() {
            s.cancel_countdown();
            return true;
        }
        if s.renaming_scene_id.is_some() {
            s.renaming_scene_id = None;
            return true;
        }
        if s.selected_layer.is_some() {
            s.selected_layer = None;
            return true;
        }
    }

    false
}

// ---------------------------------------------------------------------------
// Root Studio Layout: Top Bar -> Full-Width Stage -> 4-Column Dock -> Telemetry Bar
// ---------------------------------------------------------------------------

fn view(s: &StudioState, cx: &mut Cx<StudioState>) -> El {
    let c = studio_colors();
    let mut k = Kit::neutral(true);
    k.c.bg_accent = c.accent;
    k.c.text_accent = c.accent;
    k.c.icon_accent = c.accent;
    k.c.border_focus = c.accent;
    let mut overlays: Vec<El> = Vec::new();

    let top = top_preset_bar(s, cx.chrome_insets(), &k, &c);
    let stage = preview_stage(s, &k, &c);
    let status_bar = telemetry_status_bar(s, &c);

    let mut root_view = col()
        .w_full()
        .h_full()
        .fill(c.bg)
        .child(top)
        .child(Divider::horizontal().build(&k))
        .child(stage);

    if !s.prefs.dock_collapsed {
        let dock = bottom_studio_dock(s, &k, &c, &mut overlays);
        root_view = root_view
            .child(Divider::horizontal().build(&k))
            .child(dock);
    }

    root_view = root_view
        .child(Divider::horizontal().build(&k))
        .child(status_bar);

    if s.hotkeys_open {
        overlays.push(hotkeys_modal(s, &k));
    }
    if s.phone_modal_open {
        overlays.push(phone_qr_modal(s, &k));
    }
    if let Some(replay) = &s.replay {
        overlays.push(replay_trim_modal(s, replay, &k));
    }
    if s.demo_notch_preview {
        let (ear_l, ear_r) = demo_notch_ears();
        let scenes: Vec<(String, String)> = s
            .prefs
            .scenes
            .iter()
            .map(|sc| (sc.id.clone(), sc.name.clone()))
            .collect();
        let expanded_notch = render_notch_shell(
            true,
            false,
            None,
            42,
            &s.prefs.active_scene_id,
            &scenes,
            false,
            0.72,
            "Cutout",
            true,
            true,
            false,
            &s.brand_icon_recording,
            &ear_l,
            &ear_r,
            None,
        );
        let compact_notch = render_notch_shell(
            true,
            false,
            None,
            42,
            &s.prefs.active_scene_id,
            &scenes,
            false,
            0.72,
            "Cutout",
            true,
            false,
            false,
            &s.brand_icon_recording,
            &ear_l,
            &ear_r,
            None,
        );
        overlays.push(
            col()
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .items_center()
                .gap(48.0)
                .fill(oklch(0.28, 0.05, 255.0))
                .child(
                    // Top flush expanded notch drawer preview
                    row()
                        .w_full()
                        .justify_center()
                        .items_start()
                        .child(expanded_notch),
                )
                .child(
                    // Compact idle-recording wings preview right below for comparison
                    col()
                        .items_center()
                        .gap(10.0)
                        .child(
                            text("Compact MacBook Notch Wings (rest state while recording)")
                                .font(TextStyle::new(12.0, 600.0))
                                .color(Color::WHITE),
                        )
                        .child(
                            row()
                                .w(560.0)
                                .h(64.0)
                                .radius(12.0)
                                .justify_center()
                                .items_start()
                                .fill(oklch(0.38, 0.07, 240.0))
                                .child(compact_notch),
                        ),
                ),
        );
    }
    if s.demo_guides_preview {
        let (cw, ch) = s.canvas.output_dimensions();
        let guides_state = ScreenGuidesState {
            is_recording: s.is_recording(),
            is_paused: s.is_paused(),
            countdown_secs: s.countdown_secs,
            preset: s.canvas.preset,
            canvas_w: cw,
            canvas_h: ch,
            screen_region: NormRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            screen_layer: s
                .canvas
                .layers
                .iter()
                .find(|l| l.source == LayerSource::Screen && l.visible)
                .cloned(),
            safe_zone: s.canvas.preset.safe_zone(),
        };
        let (win_w, win_h) = cx.window_size();
        let vw = if win_w > 100.0 { win_w } else { 1280.0 };
        let vh = if win_h > 100.0 { win_h } else { 860.0 };
        overlays.push(
            el().absolute(0.0, 0.0)
                .w(vw)
                .h(vh)
                .fill(oklch(0.24, 0.045, 250.0))
                .child(
                    // Simulated macOS menu bar & desktop window behind the click-through guides
                    el().absolute(0.0, 0.0)
                        .w(vw)
                        .h(26.0)
                        .fill(oklcha(0.08, 0.01, 260.0, 0.85)),
                )
                .child(
                    el().absolute(110.0, 88.0)
                        .w(vw - 220.0)
                        .h(vh - 160.0)
                        .radius(14.0)
                        .fill(oklch(0.18, 0.015, 265.0))
                        .border(1.0, oklcha(1.0, 0.0, 0.0, 0.12)),
                )
                .child(render_monitor_guides_frame(&guides_state, vw, vh)),
        );
    }

    rune_kit::root(root_view, overlays)
}

fn top_preset_bar(
    s: &StudioState,
    insets: rune::ChromeInsets,
    k: &Kit,
    c: &StudioColors,
) -> El {
    let brand_pixels = if s.is_recording() {
        &s.brand_icon_recording
    } else {
        &s.brand_icon_idle
    };
    let brand = row()
        .gap(8.0)
        .items_center()
        .child(
            el().key("brand-lens-icon")
                .size(24.0, 24.0)
                .radius(6.0)
                .clip_rounded(6.0)
                .pixels_fit(brand_pixels, SurfaceFit::Fit),
        )
        .child(
            text("Recordit")
                .font(TextStyle::new(15.0, 700.0))
                .color(c.text),
        );

    let mut presets = row().gap(5.0).items_center();
    for &preset in PresetKind::ALL {
        let active = s.canvas.preset == preset;
        let pill = row()
            .key(format!("preset-{}", preset.file_slug()))
            .role("button")
            .label(preset.full_name())
            .focusable(true)
            .px(9.0)
            .py(5.0)
            .gap(4.0)
            .items_center()
            .radius(7.0)
            .fill(if active { c.card_active } else { c.card })
            .border(1.0, if active { c.border_active } else { c.border })
            .on_press(move |st: &mut StudioState| st.set_preset(preset))
            .child(
                text(preset.label())
                    .font(TextStyle::new(12.0, if active { 600.0 } else { 500.0 }))
                    .color(if active { c.text } else { c.muted }),
            )
            .child(
                text(preset.ratio_badge())
                    .font(TextStyle::new(10.0, 600.0))
                    .color(if active { c.accent } else { c.muted }),
            );
        presets = presets.child(pill);
    }

    let mut custom_quick = row().gap(4.0).items_center();
    if s.canvas.preset == PresetKind::Custom {
        custom_quick = custom_quick
            .child(
                Button::new("Swap W↔H")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(|st: &mut StudioState| {
                        let (w, h) = st.canvas.custom_size;
                        st.canvas.custom_size = (h, w);
                        st.sync_canvas_from_active_scene();
                    })
                    .build(k),
            )
            .child(
                Button::new("4:3")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(|st: &mut StudioState| {
                        st.canvas.custom_size = (1440, 1080);
                        st.sync_canvas_from_active_scene();
                    })
                    .build(k),
            );
    }

    let tier_btn = Button::new(s.canvas.tier.label())
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut StudioState| {
            if !st.is_recording() {
                st.canvas.tier = match st.canvas.tier {
                    ResolutionTier::Hd1080 => ResolutionTier::Uhd4k,
                    ResolutionTier::Uhd4k => ResolutionTier::Hd1080,
                };
                st.sync_canvas();
            }
        })
        .build(k);

    let fps_btn = Button::new(s.canvas.fps.label())
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(|st: &mut StudioState| {
            if !st.is_recording() {
                st.canvas.fps = match st.canvas.fps {
                    FrameRate::Fps30 => FrameRate::Fps60,
                    FrameRate::Fps60 => FrameRate::Fps30,
                };
                st.sync_canvas();
            }
        })
        .build(k);

    let safe_zone_toggle = row()
        .gap(5.0)
        .items_center()
        .child(
            text("Guides")
                .font(TextStyle::new(11.5, 500.0))
                .color(c.muted),
        )
        .child(
            Switch::new(s.canvas.show_safe_zone)
                .label("Platform safe-zone overlay")
                .hide_label()
                .on_toggle(|st: &mut StudioState| {
                    st.canvas.show_safe_zone = !st.canvas.show_safe_zone;
                    st.sync_canvas();
                })
                .build(k),
        );

    let leading = if insets.leading > 0.0 {
        insets.leading + 14.0
    } else {
        16.0
    };
    let trailing = insets.trailing.max(16.0);

    row()
        .w_full()
        .h(52.0)
        .pl(leading)
        .pr(trailing)
        .gap(10.0)
        .items_center()
        .fill(c.panel)
        .window_drag()
        .child(brand)
        .child(presets)
        .child(custom_quick)
        .child(spacer())
        .child(tier_btn)
        .child(fps_btn)
        .child(safe_zone_toggle)
}

fn main() {
    rune::prewarm_gpu();

    let spec = AppSpec::<StudioState> {
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: &[
            ("default", |s| {
                s.demo_telemetry = Some(SystemTelemetry {
                    cpu_percent: 12.4,
                    gpu_percent: Some(28),
                    ram_mb: 248,
                    recording_bytes: 0,
                });
            }),
            ("youtube-selected", |s| {
                s.canvas.preset = PresetKind::YouTubeVideo;
                s.prefs.camera_background = CameraBackground::Remove;
                s.canvas.camera_background = s.prefs.camera_background.clone();
                if let Some(sc) = s.active_scene_mut()
                    && let Some(cam) = sc.landscape_layers.get_mut(1)
                {
                    cam.set_mask_shape(LayerMaskShape::Hexagon);
                    cam.border_width = 3.5;
                    cam.shadow = true;
                }
                s.sync_canvas_from_active_scene();
                s.selected_layer = Some(1);
                s.demo_telemetry = Some(SystemTelemetry {
                    cpu_percent: 5.4,
                    gpu_percent: Some(14),
                    ram_mb: 242,
                    recording_bytes: 0,
                });
            }),
            ("tiktok-guide", |s| {
                s.canvas.preset = PresetKind::TikTok;
                s.sync_canvas_from_active_scene();
                s.demo_telemetry = Some(SystemTelemetry {
                    cpu_percent: 5.1,
                    gpu_percent: Some(13),
                    ram_mb: 240,
                    recording_bytes: 0,
                });
            }),
            ("shorts-guide", |s| {
                s.canvas.preset = PresetKind::YouTubeShorts;
                s.sync_canvas_from_active_scene();
                s.demo_telemetry = Some(SystemTelemetry {
                    cpu_percent: 5.2,
                    gpu_percent: Some(13),
                    ram_mb: 241,
                    recording_bytes: 0,
                });
            }),
            ("collapsed-dock", |s| {
                s.canvas.preset = PresetKind::YouTubeVideo;
                s.prefs.dock_collapsed = true;
                if let Some(sc) = s.active_scene_mut()
                    && let Some(cam) = sc.landscape_layers.get_mut(1)
                {
                    cam.set_mask_shape(LayerMaskShape::Arch);
                    cam.border_width = 3.0;
                }
                s.sync_canvas_from_active_scene();
                s.demo_telemetry = Some(SystemTelemetry {
                    cpu_percent: 4.8,
                    gpu_percent: Some(11),
                    ram_mb: 230,
                    recording_bytes: 0,
                });
            }),
            ("recording", |s| {
                s.demo_recording = true;
                s.demo_telemetry = Some(SystemTelemetry {
                    cpu_percent: 19.6,
                    gpu_percent: Some(52),
                    ram_mb: 438,
                    recording_bytes: 24_800_000,
                });
            }),
            ("off-canvas", |s| {
                s.canvas.preset = PresetKind::YouTubeVideo;
                s.prefs.camera_background = CameraBackground::Remove;
                s.canvas.camera_background = s.prefs.camera_background.clone();
                if let Some(sc) = s.active_scene_mut()
                    && let Some(cam) = sc.landscape_layers.get_mut(1)
                {
                    // Parked half off the right edge of the 16:9 canvas into the pasteboard!
                    cam.x = 0.88;
                    cam.y = 0.56;
                    cam.set_mask_shape(LayerMaskShape::Circle);
                    cam.border_width = 3.0;
                }
                s.sync_canvas_from_active_scene();
                s.selected_layer = Some(1);
                s.demo_telemetry = Some(SystemTelemetry {
                    cpu_percent: 6.2,
                    gpu_percent: Some(15),
                    ram_mb: 244,
                    recording_bytes: 0,
                });
            }),
            ("notch-demo", |s| {
                s.demo_recording = true;
                s.demo_notch_preview = true;
                s.demo_telemetry = Some(SystemTelemetry {
                    cpu_percent: 11.4,
                    gpu_percent: Some(26),
                    ram_mb: 268,
                    recording_bytes: 18_400_000,
                });
            }),
            ("screen-guides-demo", |s| {
                s.canvas.preset = PresetKind::InstagramReels;
                s.sync_canvas_from_active_scene();
                s.demo_recording = true;
                s.demo_guides_preview = true;
            }),
            ("phone-qr", |s| {
                let (qw, qh, qrgba) =
                    recordit_phone::render_qr_rgba("https://192.168.1.42:8443", 6);
                s.phone_qr.set(qw, qh, qrgba);
                s.snap.phone_status.url = "https://192.168.1.42:8443".into();
                s.phone_modal_open = true;
            }),
            ("replay", |s| {
                s.replay = Some(ReplaySession::demo());
            }),
        ],
        ..AppSpec::new("Recordit Studio", (1280.0, 860.0), StudioState::default, view)
    };

    let app = App::new(spec)
        .color_scheme(ColorScheme::Dark)
        .titlebar(Titlebar::new(52.0))
        .chrome(Chrome {
            full_size_content: true,
            traffic_lights: Some((18.0, 19.0)),
            drag_regions: true,
        });

    let handle = app.handle();
    let notch_lens_icon = Pixels::new();
    if let Some((w, h, rgba)) =
        recordit_compositor::decode_image_bytes_rgba(TITLEBAR_ICON_RECORDING_PNG)
    {
        notch_lens_icon.set(w, h, rgba);
    }
    let (pill_spec, pill_state) = build_pill_overlay(handle.clone(), notch_lens_icon);
    let (guides_spec, guides_state) = build_guides_overlay();
    let mut app = app;
    let pill_handle = app.overlay(pill_spec, pill_state);
    let guides_handle = app.overlay(guides_spec, guides_state);

    let ready_handle = handle.clone();
    app.on_ready(move |_| {
        let h = ready_handle.clone();
        let p = pill_handle.clone();
        let g = guides_handle.clone();
        ready_handle.update(move |s, _| s.start_live_services(h, p, g));
    })
    .run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn switching_presets_and_custom_scenarios_works() {
        let mut rt = Runtime::new(
            StudioState::default(),
            view,
            (1280.0, 860.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert_eq!(rt.state.canvas.preset, PresetKind::InstagramReels);
        assert_eq!(rt.state.prefs.scenes.len(), 3);

        let (x, y) = rt.find("preset-YouTube").expect("YouTube preset pill");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.canvas.preset, PresetKind::YouTubeVideo);

        let (sx, sy) = rt.find("scenario-webcam-only").expect("Webcam Only row");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.0);
        assert_eq!(rt.state.prefs.active_scene_id, "webcam-only");

        rt.update(|s, _| s.add_custom_scene());
        rt.frame(0.0);
        assert_eq!(rt.state.prefs.scenes.len(), 4);
    }

    #[test]
    fn countdown_starts_and_cancels_on_escape() {
        let mut rt = Runtime::new(
            StudioState::default(),
            view,
            (1280.0, 860.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.update(|s, _| s.trigger_record_toggle());
        rt.frame(0.0);
        assert_eq!(rt.state.countdown_secs, Some(3));
        assert!(rt.find("countdown-overlay").is_some());

        rt.key(KeyEvent {
            key: Key::Escape,
            mods: rune::Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.countdown_secs, None);
    }
}
