//! Background studio engine coordinating capture streams (camera, screen, mic, per-app audio,
//! Wi-Fi phone camera & phone mic), real-time AI effects, compositing, Rune `Pixels` preview,
//! pause/resume, WAV stem recording, and hardware MP4 encoding.

use recordit_capture::{
    AppAudioStream, AudioMixer, CameraStream, FrameSlot, MicStream, ScreenStream, TelemetrySampler,
    has_screen_permission, list_audio_apps, list_cameras, list_displays, list_microphones,
    list_windows, request_screen_permission,
};
use recordit_compositor::{CameraEffectsProcessor, Compositor, preview_dimensions};
use recordit_core::{
    AudioDeviceInfo, CameraBackground, CameraDeviceInfo, DisplayInfo, FrameRate, LayerConfig,
    LayerSource, PresetKind, ResolutionTier, RunningAppInfo, ScenarioKind, ScreenTarget,
    SystemTelemetry, WindowInfo,
};
use recordit_encode::{Mp4Recorder, WavStemWriter};
use recordit_phone::{PhoneCameraServer, PhoneStatus};
use rune::Pixels;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct CanvasSettings {
    pub preset: PresetKind,
    pub tier: ResolutionTier,
    pub fps: FrameRate,
    pub custom_size: (u32, u32),
    pub layers: Vec<LayerConfig>,
    pub show_safe_zone: bool,
    pub camera_background: CameraBackground,
}

impl Default for CanvasSettings {
    fn default() -> Self {
        Self {
            preset: PresetKind::InstagramReels,
            tier: ResolutionTier::Hd1080,
            fps: FrameRate::Fps30,
            custom_size: (1080, 1350),
            layers: ScenarioKind::ScreenAndWebcam.layers_for_canvas(true),
            show_safe_zone: true,
            camera_background: CameraBackground::None,
        }
    }
}

impl CanvasSettings {
    pub fn output_dimensions(&self) -> (u32, u32) {
        self.preset.dimensions(self.tier, self.custom_size)
    }

    pub fn is_portrait(&self) -> bool {
        self.preset.is_portrait(self.custom_size)
    }

    pub fn uses_screen(&self) -> bool {
        self.layers
            .iter()
            .any(|l| l.visible && l.source == LayerSource::Screen)
    }

    pub fn uses_camera(&self) -> bool {
        self.layers
            .iter()
            .any(|l| l.visible && l.source == LayerSource::Camera)
    }
}

#[derive(Clone, Debug, Default)]
pub struct EngineSnapshot {
    pub cameras: Vec<CameraDeviceInfo>,
    pub displays: Vec<DisplayInfo>,
    pub windows: Vec<WindowInfo>,
    pub audio_apps: Vec<RunningAppInfo>,
    pub microphones: Vec<AudioDeviceInfo>,
    pub mic_level: f32,
    pub sys_level: f32,
    pub phone_level: f32,
    pub camera_active: bool,
    pub screen_active: bool,
    pub screen_permission_missing: bool,
    pub camera_is_portrait: Option<bool>,
    pub camera_resolution: Option<(u32, u32)>,
    pub phone_status: PhoneStatus,
    pub using_phone_camera: bool,
    pub is_recording: bool,
    pub is_paused: bool,
    pub recording_elapsed_secs: u64,
    pub telemetry: SystemTelemetry,
    pub last_saved_path: Option<PathBuf>,
    pub finished_seq: u64,
    pub status_message: Option<String>,
}

pub enum EngineCommand {
    RefreshDevices,
    UpdateCanvas(CanvasSettings),
    SelectCamera(Option<String>),
    SelectScreen(ScreenTarget),
    SelectMic(Option<String>),
    SetSystemAudioEnabled(bool),
    SelectAudioApp(Option<i32>),
    SetMicAudio { volume: f32, muted: bool },
    SetSystemAudio { volume: f32, muted: bool },
    SetPhoneAudio { volume: f32, muted: bool },
    StartPhoneServer,
    SetUsePhoneCamera(bool),
    SetSeparateAudioTracks(bool),
    StartRecording(PathBuf),
    SetPaused(bool),
    StopRecording,
    Shutdown,
}

pub struct StudioEngineHandle {
    tx: Sender<EngineCommand>,
    snapshot: Arc<Mutex<EngineSnapshot>>,
}

impl StudioEngineHandle {
    pub fn start(preview: Pixels, phone_qr: Pixels, initial_canvas: CanvasSettings) -> Self {
        let (tx, rx) = mpsc::channel();
        let snapshot = Arc::new(Mutex::new(EngineSnapshot::default()));
        let snap_clone = Arc::clone(&snapshot);

        std::thread::Builder::new()
            .name("recordit-engine".into())
            .spawn(move || run_engine_loop(rx, preview, phone_qr, initial_canvas, snap_clone))
            .expect("spawn recordit-engine thread");

        Self { tx, snapshot }
    }

    pub fn send(&self, cmd: EngineCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        self.snapshot
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl Drop for StudioEngineHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(EngineCommand::Shutdown);
    }
}

/// Renders one immediate compact placeholder preview frame (used on frame 1 and in headless `--snap` mode).
pub fn render_placeholder_preview(preview: &Pixels, canvas: &CanvasSettings) {
    let (out_w, out_h) = canvas.output_dimensions();
    let (pw, ph) = preview_dimensions(out_w, out_h, 320);
    let mut comp = Compositor::new(pw, ph);
    // Safe-zone platform UI guides are rendered as crisp vector overlays in the Rune preview stage.
    let rgba = comp.composite(&canvas.layers, None, None, None).to_vec();
    preview.set(pw, ph, rgba);
}

struct StemRecorders {
    mic: Option<WavStemWriter>,
    sys: Option<WavStemWriter>,
    phone: Option<WavStemWriter>,
    paths: Vec<PathBuf>,
}

impl StemRecorders {
    fn open(mp4_path: &Path, include_phone: bool) -> Self {
        let stem_path = |suffix: &str| {
            let stem = mp4_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "recording".into());
            mp4_path.with_file_name(format!("{stem}_{suffix}.wav"))
        };
        let mic_p = stem_path("mic");
        let sys_p = stem_path("system");
        let phone_p = stem_path("phone");
        let mut paths = vec![mic_p.clone(), sys_p.clone()];
        if include_phone {
            paths.push(phone_p.clone());
        }
        Self {
            mic: WavStemWriter::create(mic_p).ok(),
            sys: WavStemWriter::create(sys_p).ok(),
            phone: if include_phone {
                WavStemWriter::create(phone_p).ok()
            } else {
                None
            },
            paths,
        }
    }

    fn finish(self) {
        if let Some(w) = self.mic {
            let _ = w.finish();
        }
        if let Some(w) = self.sys {
            let _ = w.finish();
        }
        if let Some(w) = self.phone {
            let _ = w.finish();
        }
    }
}

fn run_engine_loop(
    rx: Receiver<EngineCommand>,
    preview: Pixels,
    phone_qr: Pixels,
    mut canvas: CanvasSettings,
    snapshot: Arc<Mutex<EngineSnapshot>>,
) {
    let screen_slot = FrameSlot::new();
    let camera_slot = FrameSlot::new();
    let phone_slot = FrameSlot::new();
    let mixer = AudioMixer::new();

    // Cool idle defaults until recording begins:
    // throttle capture callbacks before BGRA->RGBA copy & skip audio ring buffering/tanh.
    const IDLE_PREVIEW_FPS: u32 = 20;
    const IDLE_SCREEN_FPS: u32 = 15;
    mixer.set_recording(false);
    camera_slot.set_max_fps(Some(IDLE_PREVIEW_FPS));
    screen_slot.set_max_fps(Some(IDLE_SCREEN_FPS));

    let mut active_camera: Option<CameraStream> = None;
    let mut active_screen: Option<ScreenStream> = None;
    let mut active_app_audio: Option<AppAudioStream> = None;
    let mut active_mic: Option<MicStream> = None;
    let mut phone_server: Option<PhoneCameraServer> = None;

    let mut selected_camera_id: Option<String> = None;
    let mut selected_screen_target: Option<ScreenTarget> = None;
    let mut selected_mic_id: Option<String> = None;
    let mut system_audio_enabled = true;
    let mut selected_audio_app_pid: Option<i32> = None;
    let mut use_phone_camera = false;
    let mut separate_audio_tracks = false;

    let mut recorder: Option<Mp4Recorder> = None;
    let mut stems: Option<StemRecorders> = None;
    let mut record_start: Option<Instant> = None;
    let mut is_paused = false;
    let mut paused_at: Option<Instant> = None;
    let mut paused_total_ns: u64 = 0;
    let mut audio_drain_buf: Vec<f32> = Vec::with_capacity(4096);
    let mut mic_stem_buf: Vec<f32> = Vec::with_capacity(4096);
    let mut sys_stem_buf: Vec<f32> = Vec::with_capacity(4096);
    let mut phone_stem_buf: Vec<f32> = Vec::with_capacity(4096);

    let (init_w, init_h) = canvas.output_dimensions();
    let (init_pw, init_ph) = preview_dimensions(init_w, init_h, 1080);
    let mut preview_comp = Compositor::new(init_pw, init_ph);
    let mut encode_comp = Compositor::new(init_w, init_h);
    let mut camera_fx = CameraEffectsProcessor::new();
    let mut telemetry_sampler = TelemetrySampler::new();
    let mut last_telemetry_at = Instant::now() - Duration::from_secs(2);

    // Dirty-tracking & Vision AI frame cache to eliminate idle CPU/GPU churn.
    let mut canvas_gen: u64 = 1;
    let mut last_fx_cam_seq: u64 = u64::MAX;
    let mut last_fx_use_phone: bool = false;
    let mut last_fx_bg: CameraBackground = CameraBackground::None;
    let mut cached_fx_camera: Option<recordit_capture::CapturedVideoFrame> = None;

    let mut last_prev_screen_seq: u64 = u64::MAX;
    let mut last_prev_cam_seq: u64 = u64::MAX;
    let mut last_prev_canvas_gen: u64 = 0;
    let mut last_prev_use_phone: bool = false;

    let mut requested_screen_perm_once = false;

    let mut refresh_devices = |snap: &Arc<Mutex<EngineSnapshot>>,
                               sel_cam: &mut Option<String>,
                               sel_scr: &mut Option<ScreenTarget>,
                               sel_mic: &mut Option<String>| {
        let cameras = list_cameras();
        let screen_ok = has_screen_permission();
        if !screen_ok && !requested_screen_perm_once {
            requested_screen_perm_once = true;
            let _ = request_screen_permission();
        }
        let screen_ok = has_screen_permission();
        let displays = if screen_ok { list_displays() } else { Vec::new() };
        let windows = if screen_ok { list_windows() } else { Vec::new() };
        let audio_apps = if screen_ok { list_audio_apps() } else { Vec::new() };
        let microphones = list_microphones();

        if sel_cam.is_none() {
            *sel_cam = cameras.first().map(|c| c.id.clone());
        }
        if sel_scr.is_none() {
            *sel_scr = displays
                .iter()
                .find(|d| d.is_main)
                .or_else(|| displays.first())
                .map(|d| ScreenTarget::Display(d.id));
        }
        if sel_mic.is_none() {
            *sel_mic = microphones
                .iter()
                .find(|m| m.is_default)
                .or_else(|| microphones.first())
                .map(|m| m.id.clone());
        }

        if let Ok(mut g) = snap.lock() {
            g.cameras = cameras;
            g.displays = displays;
            g.windows = windows;
            g.audio_apps = audio_apps;
            g.microphones = microphones;
            g.screen_permission_missing = !screen_ok;
        }
    };

    refresh_devices(
        &snapshot,
        &mut selected_camera_id,
        &mut selected_screen_target,
        &mut selected_mic_id,
    );

    let sync_streams = |canvas: &CanvasSettings,
                        recording: bool,
                        sel_cam: &Option<String>,
                        sel_scr: &Option<ScreenTarget>,
                        sel_mic: &Option<String>,
                        sys_audio: bool,
                        app_audio_pid: Option<i32>,
                        phone_cam_selected: bool,
                        active_camera: &mut Option<CameraStream>,
                        active_screen: &mut Option<ScreenStream>,
                        active_app_audio: &mut Option<AppAudioStream>,
                        active_mic: &mut Option<MicStream>,
                        snap: &Arc<Mutex<EngineSnapshot>>| {
        let mut status: Option<String> = None;

        // Native camera runs whenever camera layer is needed and phone Wi-Fi cam isn't selected.
        let need_native_camera =
            !phone_cam_selected && (canvas.uses_camera() || (recording && active_camera.is_some()));
        if need_native_camera {
            if active_camera.is_none() {
                match CameraStream::start(sel_cam.as_deref(), camera_slot.clone()) {
                    Ok(stream) => *active_camera = Some(stream),
                    Err(e) => status = Some(e),
                }
            }
        } else {
            *active_camera = None;
            camera_slot.clear();
        }

        let capture_all_sys_audio = sys_audio && app_audio_pid.is_none();
        let need_screen = (canvas.uses_screen()
            || capture_all_sys_audio
            || (recording && active_screen.is_some()))
            && has_screen_permission();
        if need_screen {
            if active_screen.is_none()
                && let Some(target) = sel_scr.as_ref()
            {
                let target_fps = if recording {
                    canvas.fps.as_u32()
                } else {
                    IDLE_SCREEN_FPS
                };
                match ScreenStream::start(
                    target,
                    target_fps,
                    capture_all_sys_audio,
                    screen_slot.clone(),
                    mixer.clone(),
                ) {
                    Ok(stream) => *active_screen = Some(stream),
                    Err(e) => {
                        if status.is_none() {
                            status = Some(e);
                        }
                    }
                }
            }
        } else {
            *active_screen = None;
            screen_slot.clear();
        }

        // Dedicated per-app ScreenCaptureKit audio stream when a specific app is chosen.
        if sys_audio && has_screen_permission() {
            if let Some(pid) = app_audio_pid {
                if active_app_audio.is_none() {
                    match AppAudioStream::start(pid, mixer.clone()) {
                        Ok(stream) => *active_app_audio = Some(stream),
                        Err(e) => {
                            if status.is_none() {
                                status = Some(e);
                            }
                        }
                    }
                }
            } else {
                *active_app_audio = None;
            }
        } else {
            *active_app_audio = None;
        }

        if active_mic.is_none()
            && let Ok(stream) = MicStream::start(sel_mic.as_deref(), mixer.clone())
        {
            *active_mic = Some(stream);
        }

        if let Ok(mut g) = snap.lock() {
            g.camera_active = active_camera.is_some() || phone_cam_selected;
            g.screen_active = active_screen.is_some();
            g.using_phone_camera = phone_cam_selected;
            g.status_message = status;
        }
    };

    sync_streams(
        &canvas,
        false,
        &selected_camera_id,
        &selected_screen_target,
        &selected_mic_id,
        system_audio_enabled,
        selected_audio_app_pid,
        use_phone_camera,
        &mut active_camera,
        &mut active_screen,
        &mut active_app_audio,
        &mut active_mic,
        &snapshot,
    );

    let mut next_tick = Instant::now();

    loop {
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                EngineCommand::Shutdown => {
                    if let Some(rec) = recorder.take() {
                        let _ = rec.finish();
                    }
                    if let Some(st) = stems.take() {
                        st.finish();
                    }
                    return;
                }
                EngineCommand::RefreshDevices => {
                    refresh_devices(
                        &snapshot,
                        &mut selected_camera_id,
                        &mut selected_screen_target,
                        &mut selected_mic_id,
                    );
                    sync_streams(
                        &canvas,
                        recorder.is_some(),
                        &selected_camera_id,
                        &selected_screen_target,
                        &selected_mic_id,
                        system_audio_enabled,
                        selected_audio_app_pid,
                        use_phone_camera,
                        &mut active_camera,
                        &mut active_screen,
                        &mut active_app_audio,
                        &mut active_mic,
                        &snapshot,
                    );
                }
                EngineCommand::UpdateCanvas(new_canvas) => {
                    let fps_changed = new_canvas.fps != canvas.fps;
                    let sources_changed = new_canvas.uses_camera() != canvas.uses_camera()
                        || new_canvas.uses_screen() != canvas.uses_screen();
                    canvas = new_canvas;
                    canvas_gen = canvas_gen.wrapping_add(1);
                    if fps_changed && let Some(scr) = &active_screen && recorder.is_some() {
                        scr.set_fps(canvas.fps.as_u32());
                    }
                    if sources_changed {
                        sync_streams(
                            &canvas,
                            recorder.is_some(),
                            &selected_camera_id,
                            &selected_screen_target,
                            &selected_mic_id,
                            system_audio_enabled,
                            selected_audio_app_pid,
                            use_phone_camera,
                            &mut active_camera,
                            &mut active_screen,
                            &mut active_app_audio,
                            &mut active_mic,
                            &snapshot,
                        );
                    }
                }
                EngineCommand::SelectCamera(cam_id) => {
                    use_phone_camera = false;
                    selected_camera_id = cam_id;
                    active_camera = None;
                    camera_slot.clear();
                    sync_streams(
                        &canvas,
                        recorder.is_some(),
                        &selected_camera_id,
                        &selected_screen_target,
                        &selected_mic_id,
                        system_audio_enabled,
                        selected_audio_app_pid,
                        use_phone_camera,
                        &mut active_camera,
                        &mut active_screen,
                        &mut active_app_audio,
                        &mut active_mic,
                        &snapshot,
                    );
                }
                EngineCommand::SelectScreen(target) => {
                    selected_screen_target = Some(target);
                    active_screen = None;
                    screen_slot.clear();
                    sync_streams(
                        &canvas,
                        recorder.is_some(),
                        &selected_camera_id,
                        &selected_screen_target,
                        &selected_mic_id,
                        system_audio_enabled,
                        selected_audio_app_pid,
                        use_phone_camera,
                        &mut active_camera,
                        &mut active_screen,
                        &mut active_app_audio,
                        &mut active_mic,
                        &snapshot,
                    );
                }
                EngineCommand::SelectMic(mic_id) => {
                    selected_mic_id = mic_id;
                    active_mic = None;
                    sync_streams(
                        &canvas,
                        recorder.is_some(),
                        &selected_camera_id,
                        &selected_screen_target,
                        &selected_mic_id,
                        system_audio_enabled,
                        selected_audio_app_pid,
                        use_phone_camera,
                        &mut active_camera,
                        &mut active_screen,
                        &mut active_app_audio,
                        &mut active_mic,
                        &snapshot,
                    );
                }
                EngineCommand::SetSystemAudioEnabled(enabled) => {
                    if system_audio_enabled != enabled {
                        system_audio_enabled = enabled;
                        active_screen = None;
                        active_app_audio = None;
                        sync_streams(
                            &canvas,
                            recorder.is_some(),
                            &selected_camera_id,
                            &selected_screen_target,
                            &selected_mic_id,
                            system_audio_enabled,
                            selected_audio_app_pid,
                            use_phone_camera,
                            &mut active_camera,
                            &mut active_screen,
                            &mut active_app_audio,
                            &mut active_mic,
                            &snapshot,
                        );
                    }
                }
                EngineCommand::SelectAudioApp(pid) => {
                    if selected_audio_app_pid != pid {
                        selected_audio_app_pid = pid;
                        active_screen = None;
                        active_app_audio = None;
                        sync_streams(
                            &canvas,
                            recorder.is_some(),
                            &selected_camera_id,
                            &selected_screen_target,
                            &selected_mic_id,
                            system_audio_enabled,
                            selected_audio_app_pid,
                            use_phone_camera,
                            &mut active_camera,
                            &mut active_screen,
                            &mut active_app_audio,
                            &mut active_mic,
                            &snapshot,
                        );
                    }
                }
                EngineCommand::SetMicAudio { volume, muted } => {
                    mixer.set_mic_params(volume, muted);
                }
                EngineCommand::SetSystemAudio { volume, muted } => {
                    mixer.set_system_params(volume, muted);
                }
                EngineCommand::SetPhoneAudio { volume, muted } => {
                    mixer.set_phone_params(volume, muted);
                }
                EngineCommand::StartPhoneServer => {
                    if phone_server.is_none() {
                        match PhoneCameraServer::start(phone_slot.clone(), mixer.clone()) {
                            Ok(srv) => {
                                let (qw, qh, qrgba) = srv.qr_bitmap();
                                phone_qr.set(qw, qh, qrgba.to_vec());
                                if let Ok(mut g) = snapshot.lock() {
                                    g.phone_status = srv.status();
                                }
                                phone_server = Some(srv);
                            }
                            Err(e) => {
                                if let Ok(mut g) = snapshot.lock() {
                                    g.status_message = Some(e);
                                }
                            }
                        }
                    }
                }
                EngineCommand::SetUsePhoneCamera(enable) => {
                    use_phone_camera = enable;
                    sync_streams(
                        &canvas,
                        recorder.is_some(),
                        &selected_camera_id,
                        &selected_screen_target,
                        &selected_mic_id,
                        system_audio_enabled,
                        selected_audio_app_pid,
                        use_phone_camera,
                        &mut active_camera,
                        &mut active_screen,
                        &mut active_app_audio,
                        &mut active_mic,
                        &snapshot,
                    );
                }
                EngineCommand::SetSeparateAudioTracks(enabled) => {
                    separate_audio_tracks = enabled;
                }
                EngineCommand::StartRecording(path) => {
                    if recorder.is_none() {
                        let (out_w, out_h) = canvas.output_dimensions();
                        let fps = canvas.fps.as_u32();
                        mixer.flush();
                        match Mp4Recorder::start(&path, out_w, out_h, fps) {
                            Ok(enc) => {
                                // Ramp capture streams and audio mixer to full recording performance.
                                mixer.set_recording(true);
                                camera_slot.set_max_fps(None);
                                screen_slot.set_max_fps(None);
                                if let Some(scr) = &active_screen {
                                    scr.set_fps(fps);
                                }
                                if separate_audio_tracks {
                                    let phone_connected = phone_server
                                        .as_ref()
                                        .is_some_and(|s| s.status().connected);
                                    stems = Some(StemRecorders::open(&path, phone_connected));
                                }
                                recorder = Some(enc);
                                record_start = Some(Instant::now());
                                is_paused = false;
                                paused_at = None;
                                paused_total_ns = 0;
                                if let Ok(mut g) = snapshot.lock() {
                                    g.is_recording = true;
                                    g.is_paused = false;
                                    g.recording_elapsed_secs = 0;
                                    g.status_message = None;
                                }
                            }
                            Err(e) => {
                                if let Ok(mut g) = snapshot.lock() {
                                    g.is_recording = false;
                                    g.is_paused = false;
                                    g.status_message = Some(e);
                                }
                            }
                        }
                    }
                }
                EngineCommand::SetPaused(pause) => {
                    if recorder.is_some() && pause != is_paused {
                        if pause {
                            is_paused = true;
                            paused_at = Some(Instant::now());
                        } else {
                            if let Some(since) = paused_at.take() {
                                paused_total_ns = paused_total_ns
                                    .saturating_add(since.elapsed().as_nanos() as u64);
                            }
                            mixer.flush();
                            is_paused = false;
                        }
                        if let Ok(mut g) = snapshot.lock() {
                            g.is_paused = is_paused;
                        }
                    }
                }
                EngineCommand::StopRecording => {
                    if let Some(enc) = recorder.take() {
                        // Drop immediately back into cool low-power idle preview mode.
                        mixer.set_recording(false);
                        camera_slot.set_max_fps(Some(IDLE_PREVIEW_FPS));
                        screen_slot.set_max_fps(Some(IDLE_SCREEN_FPS));
                        if let Some(scr) = &active_screen {
                            scr.set_fps(IDLE_SCREEN_FPS);
                        }
                        record_start = None;
                        is_paused = false;
                        paused_at = None;
                        paused_total_ns = 0;
                        // Mark recording stopped immediately so the Notch Bar and In-Screen Guides
                        // disappear right away without waiting for MP4 finalization.
                        if let Ok(mut g) = snapshot.lock() {
                            g.is_recording = false;
                            g.is_paused = false;
                            g.recording_elapsed_secs = 0;
                        }
                        if let Some(st) = stems.take() {
                            st.finish();
                        }
                        match enc.finish() {
                            Ok(saved) => {
                                if let Ok(mut g) = snapshot.lock() {
                                    g.is_recording = false;
                                    g.is_paused = false;
                                    g.recording_elapsed_secs = 0;
                                    g.last_saved_path = Some(saved);
                                    g.finished_seq = g.finished_seq.wrapping_add(1);
                                    g.status_message = None;
                                }
                            }
                            Err(e) => {
                                if let Ok(mut g) = snapshot.lock() {
                                    g.is_recording = false;
                                    g.is_paused = false;
                                    g.recording_elapsed_secs = 0;
                                    g.status_message = Some(e);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Composite latest frames with sequence dirty-tracking & Vision AI caching.
        let phone_st = phone_server.as_ref().map(PhoneCameraServer::status);
        let screen_seq = screen_slot.sequence();
        let cam_seq = if use_phone_camera {
            phone_slot.sequence()
        } else {
            camera_slot.sequence()
        };

        let is_video_bg = matches!(canvas.camera_background, CameraBackground::Video { .. });
        let need_camera_fx_refresh = canvas.uses_camera()
            && (cam_seq != last_fx_cam_seq
                || use_phone_camera != last_fx_use_phone
                || canvas.camera_background != last_fx_bg
                || is_video_bg);

        if !canvas.uses_camera() {
            cached_fx_camera = None;
            last_fx_cam_seq = u64::MAX;
        } else if need_camera_fx_refresh {
            let raw_camera = if use_phone_camera {
                phone_slot.latest()
            } else {
                camera_slot.latest()
            };
            cached_fx_camera = raw_camera
                .as_ref()
                .map(|raw| camera_fx.process(raw, &canvas.camera_background));
            last_fx_cam_seq = cam_seq;
            last_fx_use_phone = use_phone_camera;
            last_fx_bg = canvas.camera_background.clone();
        }

        let (cam_portrait, cam_res) = cached_fx_camera.as_ref().map_or((None, None), |f| {
            let (ew, eh) = f.orientation.effective_dimensions(f.width, f.height);
            (Some(eh > ew), Some((ew, eh)))
        });

        let preview_dirty = screen_seq != last_prev_screen_seq
            || cam_seq != last_prev_cam_seq
            || canvas_gen != last_prev_canvas_gen
            || use_phone_camera != last_prev_use_phone
            || is_video_bg;

        let screen_frame = if preview_dirty || (recorder.is_some() && !is_paused) {
            screen_slot.latest()
        } else {
            None
        };

        let (out_w, out_h) = canvas.output_dimensions();
        if preview_dirty {
            let (pw, ph) = preview_dimensions(out_w, out_h, 1080);
            preview_comp.resize(pw, ph);
            let preview_rgba = preview_comp
                .composite(
                    &canvas.layers,
                    screen_frame.as_ref(),
                    cached_fx_camera.as_ref(),
                    None,
                )
                .to_vec();
            preview.set(pw, ph, preview_rgba);
            last_prev_screen_seq = screen_seq;
            last_prev_cam_seq = cam_seq;
            last_prev_canvas_gen = canvas_gen;
            last_prev_use_phone = use_phone_camera;
        }

        if let (Some(enc), Some(start)) = (recorder.as_mut(), record_start) {
            if !is_paused {
                let raw_ns = start.elapsed().as_nanos() as u64;
                let pts_ns = raw_ns.saturating_sub(paused_total_ns);
                encode_comp.resize(out_w, out_h);
                let enc_rgba = encode_comp.composite(
                    &canvas.layers,
                    screen_frame.as_ref(),
                    cached_fx_camera.as_ref(),
                    None,
                );
                let _ = enc.append_video_rgba(enc_rgba, pts_ns);

                let drained = if stems.is_some() {
                    mixer.drain_mixed_with_stems(
                        4800,
                        &mut audio_drain_buf,
                        Some((&mut mic_stem_buf, &mut sys_stem_buf, &mut phone_stem_buf)),
                    )
                } else {
                    mixer.drain_mixed_stereo(4800, &mut audio_drain_buf)
                };

                if drained > 0 {
                    let _ = enc.append_audio_stereo_f32(&audio_drain_buf);
                    if let Some(st) = stems.as_mut() {
                        if let Some(w) = st.mic.as_mut() {
                            let _ = w.append_stereo_f32(&mic_stem_buf);
                        }
                        if let Some(w) = st.sys.as_mut() {
                            let _ = w.append_stereo_f32(&sys_stem_buf);
                        }
                        if let Some(w) = st.phone.as_mut() {
                            let _ = w.append_stereo_f32(&phone_stem_buf);
                        }
                    }
                }
            } else {
                let _ = mixer.drain_mixed_stereo(4800, &mut audio_drain_buf);
            }
        }

        let sampled_telemetry = if last_telemetry_at.elapsed() >= Duration::from_secs(1) {
            last_telemetry_at = Instant::now();
            let mut active_files: Vec<&Path> = Vec::new();
            if let Some(rec) = &recorder {
                active_files.push(rec.output_path());
            }
            if let Some(st) = &stems {
                for p in &st.paths {
                    active_files.push(p.as_path());
                }
            }
            Some(telemetry_sampler.sample(&active_files))
        } else {
            None
        };

        let (mic_lvl, sys_lvl, phone_lvl) = mixer.levels_all();
        if let Ok(mut g) = snapshot.lock() {
            g.mic_level = mic_lvl;
            g.sys_level = sys_lvl;
            g.phone_level = phone_lvl;
            g.camera_is_portrait = cam_portrait;
            g.camera_resolution = cam_res;
            if let Some(tel) = sampled_telemetry {
                g.telemetry = tel;
            }
            if let Some(ps) = phone_st {
                g.phone_status = ps;
            }
            if let Some(start) = record_start {
                let extra_pause = paused_at
                    .map(|p| p.elapsed().as_nanos() as u64)
                    .unwrap_or(0);
                let active_ns = (start.elapsed().as_nanos() as u64)
                    .saturating_sub(paused_total_ns.saturating_add(extra_pause));
                g.recording_elapsed_secs = active_ns / 1_000_000_000;
            }
        }

        let tick_fps = if recorder.is_some() {
            canvas.fps.as_u32()
        } else {
            IDLE_PREVIEW_FPS
        };
        let period = Duration::from_secs_f64(1.0 / tick_fps as f64);
        next_tick += period;
        let now = Instant::now();
        if next_tick > now {
            std::thread::sleep(next_tick - now);
        } else {
            next_tick = now;
        }
    }
}
