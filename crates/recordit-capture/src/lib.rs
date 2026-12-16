//! macOS native video and audio capture (AVFoundation, ScreenCaptureKit, CoreAudio/cpal).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use recordit_core::{
    AudioDeviceInfo, CameraDeviceInfo, DisplayInfo, RunningAppInfo, ScreenTarget, SystemTelemetry,
    VideoOrientation, WindowInfo,
};
use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A captured video frame stored in tightly packed RGBA8 (`width * height * 4` bytes).
#[derive(Clone, Debug)]
pub struct CapturedVideoFrame {
    pub width: u32,
    pub height: u32,
    pub orientation: VideoOrientation,
    pub pts_ns: u64,
    pub rgba: Arc<[u8]>,
}

/// Lock-light latest-frame slot shared between capture callbacks and the compositor.
/// Supports an optional frame-rate throttle (`set_max_fps`) checked *before* BGRA→RGBA
/// conversion so idle preview stays cool without restarting native capture streams.
#[derive(Clone)]
pub struct FrameSlot {
    inner: Arc<Mutex<Option<CapturedVideoFrame>>>,
    seq: Arc<AtomicU64>,
    epoch: Instant,
    min_interval_us: Arc<AtomicU64>,
    last_accept_us: Arc<AtomicU64>,
}

impl Default for FrameSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameSlot {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(None)),
            seq: Arc::new(AtomicU64::new(0)),
            epoch: Instant::now(),
            min_interval_us: Arc::new(AtomicU64::new(0)),
            last_accept_us: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Limits accepted capture frames per second (`None` = uncapped).
    pub fn set_max_fps(&self, fps: Option<u32>) {
        let interval_us = fps
            .filter(|&f| f > 0)
            .map(|f| 1_000_000u64 / u64::from(f))
            .unwrap_or(0);
        self.min_interval_us.store(interval_us, Ordering::Relaxed);
    }

    /// Fast atomic rate-limiter checked before doing expensive BGRA→RGBA conversion.
    pub fn should_accept(&self) -> bool {
        let min_us = self.min_interval_us.load(Ordering::Relaxed);
        if min_us == 0 {
            return true;
        }
        let now_us = self.epoch.elapsed().as_micros() as u64;
        let prev = self.last_accept_us.load(Ordering::Relaxed);
        if prev != 0 && now_us.saturating_sub(prev) < min_us {
            return false;
        }
        self.last_accept_us.store(now_us, Ordering::Relaxed);
        true
    }

    pub fn publish(&self, frame: CapturedVideoFrame) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(frame);
        }
        self.seq.fetch_add(1, Ordering::Release);
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = None;
        }
        self.seq.fetch_add(1, Ordering::Release);
    }

    pub fn latest(&self) -> Option<CapturedVideoFrame> {
        self.inner.lock().ok().and_then(|g| g.clone())
    }

    pub fn sequence(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }
}

/// Thread-safe stereo 48 kHz audio mixer supporting microphone + system audio + future channels.
#[derive(Clone)]
pub struct AudioMixer {
    inner: Arc<Mutex<AudioMixerInner>>,
    recording: Arc<AtomicBool>,
}

struct AudioMixerInner {
    mic_gain: f32,
    mic_muted: bool,
    mic_level: f32,
    mic_buf: VecDeque<f32>,

    sys_gain: f32,
    sys_muted: bool,
    sys_level: f32,
    sys_buf: VecDeque<f32>,

    phone_gain: f32,
    phone_muted: bool,
    phone_level: f32,
    phone_buf: VecDeque<f32>,
}

const MAX_AUDIO_BUFFER_SAMPLES: usize = 48_000 * 2 * 2; // 2 seconds stereo @ 48 kHz

impl Default for AudioMixer {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioMixer {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(AudioMixerInner {
                mic_gain: 1.0,
                mic_muted: false,
                mic_level: 0.0,
                mic_buf: VecDeque::with_capacity(16_384),
                sys_gain: 0.85,
                sys_muted: false,
                sys_level: 0.0,
                sys_buf: VecDeque::with_capacity(16_384),
                phone_gain: 1.0,
                phone_muted: false,
                phone_level: 0.0,
                phone_buf: VecDeque::with_capacity(16_384),
            })),
            recording: Arc::new(AtomicBool::new(true)),
        }
    }

    /// When `false` (idle preview), incoming audio updates live VU meters without
    /// buffering or running per-sample `tanh()` mixing.
    pub fn set_recording(&self, active: bool) {
        self.recording.store(active, Ordering::Relaxed);
        if !active {
            self.flush();
        }
    }

    pub fn set_mic_params(&self, gain: f32, muted: bool) {
        if let Ok(mut m) = self.inner.lock() {
            m.mic_gain = gain.clamp(0.0, 1.5);
            m.mic_muted = muted;
        }
    }

    pub fn set_system_params(&self, gain: f32, muted: bool) {
        if let Ok(mut m) = self.inner.lock() {
            m.sys_gain = gain.clamp(0.0, 1.5);
            m.sys_muted = muted;
        }
    }

    pub fn set_phone_params(&self, gain: f32, muted: bool) {
        if let Ok(mut m) = self.inner.lock() {
            m.phone_gain = gain.clamp(0.0, 1.5);
            m.phone_muted = muted;
        }
    }

    pub fn levels(&self) -> (f32, f32) {
        if let Ok(m) = self.inner.lock() {
            (m.mic_level, m.sys_level)
        } else {
            (0.0, 0.0)
        }
    }

    pub fn levels_all(&self) -> (f32, f32, f32) {
        if let Ok(m) = self.inner.lock() {
            (m.mic_level, m.sys_level, m.phone_level)
        } else {
            (0.0, 0.0, 0.0)
        }
    }

    pub fn push_mic_stereo_48k(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let peak = compute_rms_level(samples);
        let rec = self.recording.load(Ordering::Relaxed);
        if let Ok(mut m) = self.inner.lock() {
            let eff = if m.mic_muted { 0.0 } else { (peak * m.mic_gain).clamp(0.0, 1.0) };
            m.mic_level = m.mic_level * 0.6 + eff * 0.4;
            if rec {
                push_ring(&mut m.mic_buf, samples);
            }
        }
    }

    pub fn push_system_stereo_48k(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let peak = compute_rms_level(samples);
        let rec = self.recording.load(Ordering::Relaxed);
        if let Ok(mut m) = self.inner.lock() {
            let eff = if m.sys_muted { 0.0 } else { (peak * m.sys_gain).clamp(0.0, 1.0) };
            m.sys_level = m.sys_level * 0.6 + eff * 0.4;
            if rec {
                push_ring(&mut m.sys_buf, samples);
            }
        }
    }

    pub fn push_phone_stereo_48k(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let peak = compute_rms_level(samples);
        let rec = self.recording.load(Ordering::Relaxed);
        if let Ok(mut m) = self.inner.lock() {
            let eff = if m.phone_muted { 0.0 } else { (peak * m.phone_gain).clamp(0.0, 1.0) };
            m.phone_level = m.phone_level * 0.6 + eff * 0.4;
            if rec {
                push_ring(&mut m.phone_buf, samples);
            }
        }
    }

    pub fn flush(&self) {
        if let Ok(mut m) = self.inner.lock() {
            m.mic_buf.clear();
            m.sys_buf.clear();
            m.phone_buf.clear();
        }
    }

    /// Mixes up to `frames` stereo frames into `out`, optionally capturing sample-aligned
    /// per-track stems (`mic_out`, `sys_out`, `phone_out`) for multi-track editing.
    pub fn drain_mixed_with_stems(
        &self,
        frames: usize,
        out: &mut Vec<f32>,
        mut stems: Option<(&mut Vec<f32>, &mut Vec<f32>, &mut Vec<f32>)>,
    ) -> usize {
        out.clear();
        if let Some((mic_s, sys_s, ph_s)) = stems.as_mut() {
            mic_s.clear();
            sys_s.clear();
            ph_s.clear();
        }
        let wanted_samples = frames * 2;
        if let Ok(mut m) = self.inner.lock() {
            let avail = m.mic_buf.len().max(m.sys_buf.len()).max(m.phone_buf.len());
            if avail == 0 {
                return 0;
            }
            let count = wanted_samples.min(avail) & !1;
            out.reserve(count);
            let mic_g = if m.mic_muted { 0.0 } else { m.mic_gain };
            let sys_g = if m.sys_muted { 0.0 } else { m.sys_gain };
            let ph_g = if m.phone_muted { 0.0 } else { m.phone_gain };
            for _ in 0..count {
                let ms = m.mic_buf.pop_front().unwrap_or(0.0) * mic_g;
                let ss = m.sys_buf.pop_front().unwrap_or(0.0) * sys_g;
                let ps = m.phone_buf.pop_front().unwrap_or(0.0) * ph_g;
                if let Some((mic_out, sys_out, ph_out)) = stems.as_mut() {
                    mic_out.push(ms.clamp(-1.0, 1.0));
                    sys_out.push(ss.clamp(-1.0, 1.0));
                    ph_out.push(ps.clamp(-1.0, 1.0));
                }
                out.push((ms + ss + ps).tanh());
            }
            count / 2
        } else {
            0
        }
    }

    pub fn drain_mixed_stereo(&self, frames: usize, out: &mut Vec<f32>) -> usize {
        self.drain_mixed_with_stems(frames, out, None)
    }
}

fn push_ring(ring: &mut VecDeque<f32>, samples: &[f32]) {
    ring.extend(samples.iter().copied());
    if ring.len() > MAX_AUDIO_BUFFER_SAMPLES {
        let drop_n = (ring.len() - MAX_AUDIO_BUFFER_SAMPLES) & !1;
        ring.drain(..drop_n);
    }
}

fn compute_rms_level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    let rms = (sum_sq / samples.len() as f32).sqrt();
    // Boost mildly so normal speech sits nicely in the 0.35..0.85 meter band.
    (rms * 3.5).clamp(0.0, 1.0)
}

fn bgra_to_rgba_tight(bgra: &[u8], width: u32, height: u32, stride: u32) -> Arc<[u8]> {
    let w = width as usize;
    let h = height as usize;
    let row_stride = stride as usize;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let src_row = &bgra[y * row_stride..y * row_stride + w * 4];
        let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
        for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
            d[0] = s[2]; // R
            d[1] = s[1]; // G
            d[2] = s[0]; // B
            d[3] = 255;  // Opaque alpha
        }
    }
    Arc::from(out)
}

fn rotation_from_degrees(deg: i32) -> VideoOrientation {
    match ((deg % 360) + 360) % 360 {
        45..=134 => VideoOrientation::Deg90,
        135..=224 => VideoOrientation::Deg180,
        225..=314 => VideoOrientation::Deg270,
        _ => VideoOrientation::Deg0,
    }
}

// ---------------------------------------------------------------------------
// FFI declarations into macOS Objective-C bridge
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod macos_ffi {
    use super::*;

    pub type VideoCb = extern "C" fn(
        user_data: *mut c_void,
        bgra_data: *const u8,
        width: u32,
        height: u32,
        bytes_per_row: u32,
        rotation_deg: i32,
        pts_ns: u64,
    );

    pub type AudioCb = extern "C" fn(
        user_data: *mut c_void,
        interleaved_stereo: *const f32,
        frame_count: u32,
        sample_rate: u32,
        pts_ns: u64,
    );

    pub type CameraEnumCb = extern "C" fn(
        user_data: *mut c_void,
        unique_id: *const c_char,
        name: *const c_char,
        is_phone_or_continuity: u8,
    );

    pub type DisplayEnumCb = extern "C" fn(
        user_data: *mut c_void,
        display_id: u32,
        name: *const c_char,
        width: u32,
        height: u32,
        is_main: u8,
    );

    pub type WindowEnumCb = extern "C" fn(
        user_data: *mut c_void,
        window_id: u32,
        app_name: *const c_char,
        title: *const c_char,
        width: u32,
        height: u32,
    );

    pub type AppEnumCb = extern "C" fn(
        user_data: *mut c_void,
        pid: i32,
        bundle_id: *const c_char,
        app_name: *const c_char,
    );

    unsafe extern "C" {
        pub fn recordit_is_app_bundle() -> u8;
        pub fn recordit_ensure_mic_permission() -> u8;
        pub fn recordit_has_screen_permission() -> u8;
        pub fn recordit_request_screen_permission() -> u8;
        pub fn recordit_enumerate_cameras(cb: CameraEnumCb, user_data: *mut c_void);
        pub fn recordit_camera_start(
            device_id: *const c_char,
            callback: VideoCb,
            user_data: *mut c_void,
        ) -> *mut c_void;
        pub fn recordit_camera_stop(handle: *mut c_void);

        pub fn recordit_enumerate_displays(cb: DisplayEnumCb, user_data: *mut c_void);
        pub fn recordit_enumerate_windows(cb: WindowEnumCb, user_data: *mut c_void);
        pub fn recordit_enumerate_audio_apps(cb: AppEnumCb, user_data: *mut c_void);
        pub fn recordit_screen_start(
            target_kind: u32,
            target_id: u32,
            region_x: f32,
            region_y: f32,
            region_w: f32,
            region_h: f32,
            fps: u32,
            capture_audio: u8,
            video_cb: VideoCb,
            audio_cb: AudioCb,
            user_data: *mut c_void,
        ) -> *mut c_void;
        pub fn recordit_screen_set_fps(handle: *mut c_void, fps: u32);
        pub fn recordit_screen_stop(handle: *mut c_void);
        pub fn recordit_app_audio_start(
            target_pid: i32,
            audio_cb: AudioCb,
            user_data: *mut c_void,
        ) -> *mut c_void;
        pub fn recordit_app_audio_stop(handle: *mut c_void);
        pub fn recordit_read_process_ram_bytes() -> u64;
        pub fn recordit_read_process_cpu_time_us() -> u64;
        pub fn recordit_read_gpu_utilization_pct() -> i32;
    }
}

/// Samples real process CPU %, RAM MB, Apple Silicon GPU %, and active recording disk bytes.
pub struct TelemetrySampler {
    last_wall: std::time::Instant,
    last_cpu_us: u64,
    cpu_cores: f32,
}

impl Default for TelemetrySampler {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetrySampler {
    pub fn new() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get() as f32)
            .unwrap_or(8.0)
            .max(1.0);
        #[cfg(target_os = "macos")]
        let cpu_us = unsafe { macos_ffi::recordit_read_process_cpu_time_us() };
        #[cfg(not(target_os = "macos"))]
        let cpu_us = 0u64;
        Self {
            last_wall: std::time::Instant::now(),
            last_cpu_us: cpu_us,
            cpu_cores: cores,
        }
    }

    pub fn sample(&mut self, active_paths: &[&std::path::Path]) -> SystemTelemetry {
        let now = std::time::Instant::now();
        let wall_us = now.duration_since(self.last_wall).as_micros().max(1) as f64;
        self.last_wall = now;

        #[cfg(target_os = "macos")]
        let (cpu_pct, gpu_pct, ram_mb) = unsafe {
            let cur_cpu_us = macos_ffi::recordit_read_process_cpu_time_us();
            let delta_us = cur_cpu_us.saturating_sub(self.last_cpu_us) as f64;
            self.last_cpu_us = cur_cpu_us;
            // Normalized across total cores so 100% = full machine CPU capacity (matching Activity Monitor % CPU / cores).
            let raw_pct = (delta_us / wall_us) * 100.0;
            let norm_pct = (raw_pct as f32 / self.cpu_cores).clamp(0.0, 100.0);

            let gpu_raw = macos_ffi::recordit_read_gpu_utilization_pct();
            let gpu = if gpu_raw >= 0 {
                Some((gpu_raw as u32).min(100))
            } else {
                None
            };
            let ram = macos_ffi::recordit_read_process_ram_bytes() / (1024 * 1024);
            (norm_pct, gpu, ram)
        };
        #[cfg(not(target_os = "macos"))]
        let (cpu_pct, gpu_pct, ram_mb) = {
            let _ = (wall_us, self.cpu_cores, self.last_cpu_us);
            (0.0, None, 0)
        };

        let mut recording_bytes = 0u64;
        for p in active_paths {
            if let Ok(meta) = std::fs::metadata(p) {
                recording_bytes = recording_bytes.saturating_add(meta.len());
            }
        }

        SystemTelemetry {
            cpu_percent: cpu_pct,
            gpu_percent: gpu_pct,
            ram_mb,
            recording_bytes,
        }
    }
}

// ---------------------------------------------------------------------------
// Public Permission & Enumeration APIs
// ---------------------------------------------------------------------------

pub fn has_screen_permission() -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        macos_ffi::recordit_has_screen_permission() != 0
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn request_screen_permission() -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        macos_ffi::recordit_request_screen_permission() != 0
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn open_screen_recording_settings() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
            .spawn();
    }
}

pub fn list_cameras() -> Vec<CameraDeviceInfo> {
    #[cfg(target_os = "macos")]
    {
        extern "C" fn on_cam(
            user_data: *mut c_void,
            unique_id: *const c_char,
            name: *const c_char,
            is_phone: u8,
        ) {
            unsafe {
                let list = &mut *(user_data as *mut Vec<CameraDeviceInfo>);
                let id = CStr::from_ptr(unique_id).to_string_lossy().into_owned();
                let name = CStr::from_ptr(name).to_string_lossy().into_owned();
                list.push(CameraDeviceInfo {
                    id,
                    name,
                    is_phone_or_continuity: is_phone != 0,
                });
            }
        }
        let mut list: Vec<CameraDeviceInfo> = Vec::new();
        unsafe {
            macos_ffi::recordit_enumerate_cameras(
                on_cam,
                (&mut list as *mut Vec<CameraDeviceInfo>).cast(),
            );
        }
        list
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

pub fn list_displays() -> Vec<DisplayInfo> {
    #[cfg(target_os = "macos")]
    {
        extern "C" fn on_disp(
            user_data: *mut c_void,
            display_id: u32,
            name: *const c_char,
            width: u32,
            height: u32,
            is_main: u8,
        ) {
            unsafe {
                let list = &mut *(user_data as *mut Vec<DisplayInfo>);
                let name = CStr::from_ptr(name).to_string_lossy().into_owned();
                list.push(DisplayInfo {
                    id: display_id,
                    name,
                    width,
                    height,
                    is_main: is_main != 0,
                });
            }
        }
        let mut list: Vec<DisplayInfo> = Vec::new();
        unsafe {
            macos_ffi::recordit_enumerate_displays(
                on_disp,
                (&mut list as *mut Vec<DisplayInfo>).cast(),
            );
        }
        list
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

pub fn list_windows() -> Vec<WindowInfo> {
    #[cfg(target_os = "macos")]
    {
        extern "C" fn on_win(
            user_data: *mut c_void,
            window_id: u32,
            app_name: *const c_char,
            title: *const c_char,
            width: u32,
            height: u32,
        ) {
            unsafe {
                let list = &mut *(user_data as *mut Vec<WindowInfo>);
                let app_name = CStr::from_ptr(app_name).to_string_lossy().into_owned();
                let title = CStr::from_ptr(title).to_string_lossy().into_owned();
                list.push(WindowInfo {
                    id: window_id,
                    app_name,
                    title,
                    width,
                    height,
                });
            }
        }
        let mut list: Vec<WindowInfo> = Vec::new();
        unsafe {
            macos_ffi::recordit_enumerate_windows(
                on_win,
                (&mut list as *mut Vec<WindowInfo>).cast(),
            );
        }
        list
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

pub fn list_audio_apps() -> Vec<RunningAppInfo> {
    #[cfg(target_os = "macos")]
    {
        extern "C" fn on_app(
            user_data: *mut c_void,
            pid: i32,
            bundle_id: *const c_char,
            app_name: *const c_char,
        ) {
            unsafe {
                let list = &mut *(user_data as *mut Vec<RunningAppInfo>);
                let bundle_id = CStr::from_ptr(bundle_id).to_string_lossy().into_owned();
                let name = CStr::from_ptr(app_name).to_string_lossy().into_owned();
                list.push(RunningAppInfo {
                    pid,
                    bundle_id,
                    name,
                });
            }
        }
        let mut list: Vec<RunningAppInfo> = Vec::new();
        unsafe {
            macos_ffi::recordit_enumerate_audio_apps(
                on_app,
                (&mut list as *mut Vec<RunningAppInfo>).cast(),
            );
        }
        list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        list
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

pub fn list_microphones() -> Vec<AudioDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());
    let mut out = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                let is_default = default_name.as_deref() == Some(name.as_str());
                out.push(AudioDeviceInfo {
                    id: name.clone(),
                    name,
                    is_default,
                });
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Active Capture Streams
// ---------------------------------------------------------------------------

struct CameraCallbackCtx {
    slot: FrameSlot,
}

pub struct CameraStream {
    #[cfg(target_os = "macos")]
    handle: *mut c_void,
    #[cfg(target_os = "macos")]
    ctx: *mut CameraCallbackCtx,
}

unsafe impl Send for CameraStream {}

impl CameraStream {
    pub fn start(device_id: Option<&str>, slot: FrameSlot) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            extern "C" fn on_frame(
                user_data: *mut c_void,
                bgra_data: *const u8,
                width: u32,
                height: u32,
                bytes_per_row: u32,
                rotation_deg: i32,
                pts_ns: u64,
            ) {
                if user_data.is_null() || bgra_data.is_null() || width == 0 || height == 0 {
                    return;
                }
                unsafe {
                    let ctx = &*(user_data as *const CameraCallbackCtx);
                    if !ctx.slot.should_accept() {
                        return;
                    }
                    let len = (bytes_per_row as usize) * (height as usize);
                    let slice = std::slice::from_raw_parts(bgra_data, len);
                    let rgba = bgra_to_rgba_tight(slice, width, height, bytes_per_row);
                    ctx.slot.publish(CapturedVideoFrame {
                        width,
                        height,
                        orientation: rotation_from_degrees(rotation_deg),
                        pts_ns,
                        rgba,
                    });
                }
            }

            let c_id = device_id
                .map(|s| CString::new(s).unwrap_or_default())
                .unwrap_or_default();
            let ctx = Box::into_raw(Box::new(CameraCallbackCtx { slot }));
            let handle = unsafe {
                macos_ffi::recordit_camera_start(
                    if device_id.is_some() { c_id.as_ptr() } else { std::ptr::null() },
                    on_frame,
                    ctx.cast(),
                )
            };
            if handle.is_null() {
                unsafe {
                    let _ = Box::from_raw(ctx);
                }
                let in_bundle = unsafe { macos_ffi::recordit_is_app_bundle() != 0 };
                if !in_bundle {
                    return Err(
                        "Launch via `./scripts/dev.sh` (Recordit.app) so macOS can prompt for Camera & Mic access."
                            .into(),
                    );
                }
                return Err("Could not start camera (check macOS Camera permission).".into());
            }
            Ok(Self { handle, ctx })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (device_id, slot);
            Err("Camera capture is supported on macOS.".into())
        }
    }
}

impl Drop for CameraStream {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            if !self.handle.is_null() {
                macos_ffi::recordit_camera_stop(self.handle);
                self.handle = std::ptr::null_mut();
            }
            if !self.ctx.is_null() {
                let _ = Box::from_raw(self.ctx);
                self.ctx = std::ptr::null_mut();
            }
        }
    }
}

struct ScreenCallbackCtx {
    slot: FrameSlot,
    mixer: AudioMixer,
}

pub struct ScreenStream {
    #[cfg(target_os = "macos")]
    handle: *mut c_void,
    #[cfg(target_os = "macos")]
    ctx: *mut ScreenCallbackCtx,
}

unsafe impl Send for ScreenStream {}

impl ScreenStream {
    pub fn start(
        target: &ScreenTarget,
        fps: u32,
        capture_audio: bool,
        slot: FrameSlot,
        mixer: AudioMixer,
    ) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            extern "C" fn on_video(
                user_data: *mut c_void,
                bgra_data: *const u8,
                width: u32,
                height: u32,
                bytes_per_row: u32,
                _rotation_deg: i32,
                pts_ns: u64,
            ) {
                if user_data.is_null() || bgra_data.is_null() || width == 0 || height == 0 {
                    return;
                }
                unsafe {
                    let ctx = &*(user_data as *const ScreenCallbackCtx);
                    if !ctx.slot.should_accept() {
                        return;
                    }
                    let len = (bytes_per_row as usize) * (height as usize);
                    let slice = std::slice::from_raw_parts(bgra_data, len);
                    let rgba = bgra_to_rgba_tight(slice, width, height, bytes_per_row);
                    ctx.slot.publish(CapturedVideoFrame {
                        width,
                        height,
                        orientation: VideoOrientation::Deg0,
                        pts_ns,
                        rgba,
                    });
                }
            }

            extern "C" fn on_audio(
                user_data: *mut c_void,
                interleaved_stereo: *const f32,
                frame_count: u32,
                sample_rate: u32,
                _pts_ns: u64,
            ) {
                if user_data.is_null() || interleaved_stereo.is_null() || frame_count == 0 {
                    return;
                }
                unsafe {
                    let ctx = &*(user_data as *const ScreenCallbackCtx);
                    let slice =
                        std::slice::from_raw_parts(interleaved_stereo, (frame_count as usize) * 2);
                    if sample_rate == 48_000 {
                        ctx.mixer.push_system_stereo_48k(slice);
                    } else {
                        let resampled = resample_stereo_linear(slice, sample_rate, 48_000);
                        ctx.mixer.push_system_stereo_48k(&resampled);
                    }
                }
            }

            let (kind, id, rx, ry, rw, rh) = match target {
                ScreenTarget::Display(d) => (0u32, *d, 0.0f32, 0.0, 1.0, 1.0),
                ScreenTarget::Window(w) => (1u32, *w, 0.0, 0.0, 1.0, 1.0),
                ScreenTarget::Region {
                    display_id,
                    x,
                    y,
                    width,
                    height,
                } => (2u32, *display_id, *x, *y, *width, *height),
            };

            let ctx = Box::into_raw(Box::new(ScreenCallbackCtx { slot, mixer }));
            let handle = unsafe {
                macos_ffi::recordit_screen_start(
                    kind,
                    id,
                    rx,
                    ry,
                    rw,
                    rh,
                    fps,
                    if capture_audio { 1 } else { 0 },
                    on_video,
                    on_audio,
                    ctx.cast(),
                )
            };
            if handle.is_null() {
                unsafe {
                    let _ = Box::from_raw(ctx);
                }
                return Err(
                    "Could not start screen capture (check macOS Screen Recording permission)."
                        .into(),
                );
            }
            Ok(Self { handle, ctx })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (target, fps, capture_audio, slot, mixer);
            Err("Screen capture is supported on macOS.".into())
        }
    }

    /// Dynamically updates ScreenCaptureKit's capture frame rate without restarting the stream.
    pub fn set_fps(&self, fps: u32) {
        #[cfg(target_os = "macos")]
        unsafe {
            if !self.handle.is_null() {
                macos_ffi::recordit_screen_set_fps(self.handle, fps.max(1));
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = fps;
        }
    }
}

impl Drop for ScreenStream {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            if !self.handle.is_null() {
                macos_ffi::recordit_screen_stop(self.handle);
                self.handle = std::ptr::null_mut();
            }
            if !self.ctx.is_null() {
                let _ = Box::from_raw(self.ctx);
                self.ctx = std::ptr::null_mut();
            }
        }
    }
}

/// Dedicated ScreenCaptureKit audio stream capturing sound from a single macOS application.
pub struct AppAudioStream {
    #[cfg(target_os = "macos")]
    handle: *mut c_void,
    #[cfg(target_os = "macos")]
    ctx: *mut AudioMixer,
}

unsafe impl Send for AppAudioStream {}

impl AppAudioStream {
    pub fn start(target_pid: i32, mixer: AudioMixer) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            extern "C" fn on_audio(
                user_data: *mut c_void,
                interleaved_stereo: *const f32,
                frame_count: u32,
                sample_rate: u32,
                _pts_ns: u64,
            ) {
                if user_data.is_null() || interleaved_stereo.is_null() || frame_count == 0 {
                    return;
                }
                unsafe {
                    let mix = &*(user_data as *const AudioMixer);
                    let slice =
                        std::slice::from_raw_parts(interleaved_stereo, (frame_count as usize) * 2);
                    if sample_rate == 48_000 {
                        mix.push_system_stereo_48k(slice);
                    } else {
                        let resampled = resample_stereo_linear(slice, sample_rate, 48_000);
                        mix.push_system_stereo_48k(&resampled);
                    }
                }
            }

            let ctx = Box::into_raw(Box::new(mixer));
            let handle =
                unsafe { macos_ffi::recordit_app_audio_start(target_pid, on_audio, ctx.cast()) };
            if handle.is_null() {
                unsafe {
                    let _ = Box::from_raw(ctx);
                }
                return Err("Could not capture audio for selected app.".into());
            }
            Ok(Self { handle, ctx })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (target_pid, mixer);
            Err("Per-app audio capture is supported on macOS.".into())
        }
    }
}

impl Drop for AppAudioStream {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            if !self.handle.is_null() {
                macos_ffi::recordit_app_audio_stop(self.handle);
                self.handle = std::ptr::null_mut();
            }
            if !self.ctx.is_null() {
                let _ = Box::from_raw(self.ctx);
                self.ctx = std::ptr::null_mut();
            }
        }
    }
}

/// Active microphone input stream feeding the `AudioMixer` at 48 kHz stereo.
pub struct MicStream {
    _stream: cpal::Stream,
}

impl MicStream {
    pub fn start(device_name: Option<&str>, mixer: AudioMixer) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            let perm = unsafe { macos_ffi::recordit_ensure_mic_permission() };
            if perm == 2 {
                return Err(
                    "Launch via `./scripts/dev.sh` (Recordit.app) so macOS can prompt for Microphone access."
                        .into(),
                );
            } else if perm == 0 {
                return Err("Microphone permission denied in macOS System Settings.".into());
            }
        }
        let host = cpal::default_host();
        let device = if let Some(target_name) = device_name {
            host.input_devices()
                .ok()
                .and_then(|mut iter| {
                    iter.find(|d| d.name().ok().as_deref() == Some(target_name))
                })
                .or_else(|| host.default_input_device())
        } else {
            host.default_input_device()
        }
        .ok_or_else(|| "No microphone device found.".to_string())?;

        let cfg = device
            .default_input_config()
            .map_err(|e| format!("Mic config error: {e}"))?;
        let channels = cfg.channels() as usize;
        let sample_rate = cfg.sample_rate().0;

        let err_fn = |err| {
            let _ = err;
        };

        let stream = match cfg.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                &cfg.into(),
                move |data: &[f32], _| {
                    let stereo = to_stereo_48k_f32(data, channels, sample_rate);
                    mixer.push_mic_stereo_48k(&stereo);
                },
                err_fn,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                &cfg.into(),
                move |data: &[i16], _| {
                    let floats: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                    let stereo = to_stereo_48k_f32(&floats, channels, sample_rate);
                    mixer.push_mic_stereo_48k(&stereo);
                },
                err_fn,
                None,
            ),
            cpal::SampleFormat::U16 => device.build_input_stream(
                &cfg.into(),
                move |data: &[u16], _| {
                    let floats: Vec<f32> =
                        data.iter().map(|&s| (s as f32 / 32768.0) - 1.0).collect();
                    let stereo = to_stereo_48k_f32(&floats, channels, sample_rate);
                    mixer.push_mic_stereo_48k(&stereo);
                },
                err_fn,
                None,
            ),
            other => return Err(format!("Unsupported mic sample format: {other:?}")),
        }
        .map_err(|e| format!("Could not open microphone stream: {e}"))?;

        stream
            .play()
            .map_err(|e| format!("Could not start microphone: {e}"))?;
        Ok(Self { _stream: stream })
    }
}

fn to_stereo_48k_f32(input: &[f32], channels: usize, src_rate: u32) -> Vec<f32> {
    if channels == 0 || input.is_empty() {
        return Vec::new();
    }
    let frames = input.len() / channels;
    let mut stereo = Vec::with_capacity(frames * 2);
    for f in 0..frames {
        let base = f * channels;
        let l = input[base];
        let r = if channels > 1 { input[base + 1] } else { l };
        stereo.push(l);
        stereo.push(r);
    }
    if src_rate == 48_000 || src_rate == 0 {
        stereo
    } else {
        resample_stereo_linear(&stereo, src_rate, 48_000)
    }
}

fn resample_stereo_linear(stereo: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    let src_frames = stereo.len() / 2;
    if src_frames == 0 || src_rate == 0 {
        return Vec::new();
    }
    let dst_frames = ((src_frames as u64 * dst_rate as u64) / src_rate as u64).max(1) as usize;
    let mut out = Vec::with_capacity(dst_frames * 2);
    let ratio = src_rate as f64 / dst_rate as f64;
    for i in 0..dst_frames {
        let pos = i as f64 * ratio;
        let idx = (pos as usize).min(src_frames - 1);
        let next = (idx + 1).min(src_frames - 1);
        let frac = (pos - idx as f64) as f32;
        let l = stereo[idx * 2] * (1.0 - frac) + stereo[next * 2] * frac;
        let r = stereo[idx * 2 + 1] * (1.0 - frac) + stereo[next * 2 + 1] * frac;
        out.push(l);
        out.push(r);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_mixer_mixes_and_respects_mute() {
        let mixer = AudioMixer::new();
        mixer.set_mic_params(0.5, false);
        mixer.set_system_params(0.5, false);
        mixer.push_mic_stereo_48k(&[0.4, 0.4, 0.4, 0.4]);
        mixer.push_system_stereo_48k(&[0.2, 0.2, 0.2, 0.2]);

        let mut out = Vec::new();
        let frames = mixer.drain_mixed_stereo(2, &mut out);
        assert_eq!(frames, 2);
        assert_eq!(out.len(), 4);
        assert!((out[0] - 0.3f32.tanh()).abs() < 1e-5);

        mixer.set_mic_params(1.0, true);
        mixer.push_mic_stereo_48k(&[0.8, 0.8]);
        let (mic_lvl, _) = mixer.levels();
        assert!(mic_lvl < 0.2);
    }

    #[test]
    fn resample_doubles_frame_count_24k_to_48k() {
        let input = vec![0.0, 0.0, 1.0, -1.0];
        let out = resample_stereo_linear(&input, 24_000, 48_000);
        assert_eq!(out.len(), 8);
    }
}
