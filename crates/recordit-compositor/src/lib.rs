//! Real-time RGBA frame compositor, Apple Vision AI person segmentation & background blur/swap,
//! custom image/video background decoders, and camera overlay framing (rounded, circle, border, shadow).

use recordit_capture::CapturedVideoFrame;
use recordit_core::{
    CameraBackground, FitMode, LayerConfig, LayerMaskShape, LayerSource, SafeZoneMargins,
    VideoOrientation,
};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// macOS Apple Vision + CoreImage + ImageIO + AVAssetReader FFI
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod macos_ffi {
    use super::*;

    unsafe extern "C" {
        pub fn recordit_vision_create() -> *mut c_void;
        pub fn recordit_vision_destroy(handle: *mut c_void);
        pub fn recordit_vision_blur_rgba(
            handle: *mut c_void,
            in_rgba: *const u8,
            width: u32,
            height: u32,
            blur_radius: f32,
            out_rgba: *mut u8,
        ) -> i32;
        pub fn recordit_vision_replace_bg_rgba(
            handle: *mut c_void,
            cam_rgba: *const u8,
            cam_w: u32,
            cam_h: u32,
            bg_rgba: *const u8,
            bg_w: u32,
            bg_h: u32,
            out_rgba: *mut u8,
        ) -> i32;
        pub fn recordit_vision_remove_bg_rgba(
            handle: *mut c_void,
            in_rgba: *const u8,
            width: u32,
            height: u32,
            out_rgba: *mut u8,
        ) -> i32;

        pub fn recordit_decode_image_rgba(
            path: *const c_char,
            max_edge: u32,
            out_w: *mut u32,
            out_h: *mut u32,
        ) -> *mut u8;
        pub fn recordit_free_buffer(ptr: *mut u8);

        pub fn recordit_videobg_open(path: *const c_char, out_fps: *mut f64) -> *mut c_void;
        pub fn recordit_videobg_next_rgba(
            handle: *mut c_void,
            out_w: *mut u32,
            out_h: *mut u32,
        ) -> *mut u8;
        pub fn recordit_videobg_close(handle: *mut c_void);

        pub fn recordit_pick_media_file(
            is_video: u8,
            out_path: *mut c_char,
            out_cap: usize,
        ) -> i32;
        pub fn recordit_set_dock_icon_png(png_bytes: *const u8, len: usize);
        pub fn recordit_decode_image_bytes_rgba(
            bytes: *const u8,
            len: usize,
            out_w: *mut u32,
            out_h: *mut u32,
        ) -> *mut u8;
    }
}

/// Updates the live macOS Dock / App Switcher icon (`NSApplication.applicationIconImage`).
pub fn set_macos_dock_icon(png_bytes: &[u8]) {
    #[cfg(target_os = "macos")]
    {
        if !png_bytes.is_empty() {
            unsafe {
                macos_ffi::recordit_set_dock_icon_png(png_bytes.as_ptr(), png_bytes.len());
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = png_bytes;
    }
}

/// Decodes in-memory PNG/JPEG bytes into straight RGBA8 pixels `(width, height, rgba)`.
pub fn decode_image_bytes_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    #[cfg(target_os = "macos")]
    {
        if bytes.is_empty() {
            return None;
        }
        let mut w = 0u32;
        let mut h = 0u32;
        let ptr = unsafe {
            macos_ffi::recordit_decode_image_bytes_rgba(bytes.as_ptr(), bytes.len(), &mut w, &mut h)
        };
        if ptr.is_null() || w == 0 || h == 0 {
            return None;
        }
        let len = (w as usize) * (h as usize) * 4;
        let rgba = unsafe { std::slice::from_raw_parts(ptr, len).to_vec() };
        unsafe { macos_ffi::recordit_free_buffer(ptr) };
        Some((w, h, rgba))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = bytes;
        None
    }
}

/// Opens a native macOS `NSOpenPanel` to choose a custom background image or video.
pub fn pick_background_file(is_video: bool) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut buf = vec![0u8; 4096];
        let ok = unsafe {
            macos_ffi::recordit_pick_media_file(
                if is_video { 1 } else { 0 },
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if ok == 1 {
            let path = unsafe { CStr::from_ptr(buf.as_ptr().cast()) }
                .to_string_lossy()
                .into_owned();
            if !path.is_empty() {
                return Some(path);
            }
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = is_video;
        None
    }
}

struct CachedBgImage {
    path: String,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

struct LoopingVideoBg {
    path: String,
    #[cfg(target_os = "macos")]
    handle: *mut c_void,
    frame_interval: Duration,
    last_step: Instant,
    cur_width: u32,
    cur_height: u32,
    cur_rgba: Vec<u8>,
}

unsafe impl Send for LoopingVideoBg {}

impl LoopingVideoBg {
    fn open(path: &str) -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            let c_path = CString::new(path).ok()?;
            let mut fps = 30.0f64;
            let handle = unsafe { macos_ffi::recordit_videobg_open(c_path.as_ptr(), &mut fps) };
            if handle.is_null() {
                return None;
            }
            let interval = Duration::from_secs_f64(1.0 / fps.clamp(5.0, 60.0));
            let mut bg = Self {
                path: path.to_string(),
                handle,
                frame_interval: interval,
                last_step: Instant::now() - interval,
                cur_width: 0,
                cur_height: 0,
                cur_rgba: Vec::new(),
            };
            bg.advance_if_due();
            Some(bg)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = path;
            None
        }
    }

    fn advance_if_due(&mut self) {
        if self.last_step.elapsed() < self.frame_interval && !self.cur_rgba.is_empty() {
            return;
        }
        #[cfg(target_os = "macos")]
        unsafe {
            let mut w = 0u32;
            let mut h = 0u32;
            let ptr = macos_ffi::recordit_videobg_next_rgba(self.handle, &mut w, &mut h);
            if !ptr.is_null() && w > 0 && h > 0 {
                let len = (w as usize) * (h as usize) * 4;
                self.cur_rgba = std::slice::from_raw_parts(ptr, len).to_vec();
                self.cur_width = w;
                self.cur_height = h;
                macos_ffi::recordit_free_buffer(ptr);
                self.last_step = Instant::now();
            }
        }
    }
}

impl Drop for LoopingVideoBg {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            if !self.handle.is_null() {
                macos_ffi::recordit_videobg_close(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

/// Real-time AI camera background processor (blur, solid color, gradient, custom image, looping video).
pub struct CameraEffectsProcessor {
    #[cfg(target_os = "macos")]
    vision: *mut c_void,
    cached_image: Option<CachedBgImage>,
    cached_video: Option<LoopingVideoBg>,
    scratch_out: Vec<u8>,
}

unsafe impl Send for CameraEffectsProcessor {}

impl Default for CameraEffectsProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl CameraEffectsProcessor {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            vision: std::ptr::null_mut(),
            cached_image: None,
            cached_video: None,
            scratch_out: Vec::new(),
        }
    }

    #[cfg(target_os = "macos")]
    fn ensure_vision(&mut self) -> *mut c_void {
        if self.vision.is_null() {
            self.vision = unsafe { macos_ffi::recordit_vision_create() };
        }
        self.vision
    }

    /// Applies the active `CameraBackground` effect to a camera frame using Apple Vision on macOS.
    /// Returns a cloned frame reference unchanged when `CameraBackground::None` is active.
    pub fn process(
        &mut self,
        frame: &CapturedVideoFrame,
        bg: &CameraBackground,
    ) -> CapturedVideoFrame {
        if matches!(bg, CameraBackground::None) || frame.width < 4 || frame.height < 4 {
            return frame.clone();
        }

        #[cfg(target_os = "macos")]
        {
            let vision = self.ensure_vision();
            if vision.is_null() {
                return frame.clone();
            }
            let len = (frame.width as usize) * (frame.height as usize) * 4;
            if self.scratch_out.len() != len {
                self.scratch_out.resize(len, 0);
            }

            let rc = match bg {
                CameraBackground::None => 0,
                CameraBackground::Remove => unsafe {
                    macos_ffi::recordit_vision_remove_bg_rgba(
                        vision,
                        frame.rgba.as_ptr(),
                        frame.width,
                        frame.height,
                        self.scratch_out.as_mut_ptr(),
                    )
                },
                CameraBackground::Blur { strength } => {
                    let radius = 4.0 + strength.clamp(0.0, 1.0) * 28.0;
                    unsafe {
                        macos_ffi::recordit_vision_blur_rgba(
                            vision,
                            frame.rgba.as_ptr(),
                            frame.width,
                            frame.height,
                            radius,
                            self.scratch_out.as_mut_ptr(),
                        )
                    }
                }
                CameraBackground::SolidColor { rgba, .. } => {
                    let solid = generate_solid_rgba(*rgba, 4, 4);
                    unsafe {
                        macos_ffi::recordit_vision_replace_bg_rgba(
                            vision,
                            frame.rgba.as_ptr(),
                            frame.width,
                            frame.height,
                            solid.as_ptr(),
                            4,
                            4,
                            self.scratch_out.as_mut_ptr(),
                        )
                    }
                }
                CameraBackground::Gradient { top, bottom, .. } => {
                    let grad = generate_gradient_rgba(*top, *bottom, 16, 128);
                    unsafe {
                        macos_ffi::recordit_vision_replace_bg_rgba(
                            vision,
                            frame.rgba.as_ptr(),
                            frame.width,
                            frame.height,
                            grad.as_ptr(),
                            16,
                            128,
                            self.scratch_out.as_mut_ptr(),
                        )
                    }
                }
                CameraBackground::Image { path } => {
                    if self.cached_image.as_ref().map(|c| c.path.as_str()) != Some(path.as_str()) {
                        self.cached_image = decode_image_file(path);
                    }
                    if let Some(img) = &self.cached_image {
                        unsafe {
                            macos_ffi::recordit_vision_replace_bg_rgba(
                                vision,
                                frame.rgba.as_ptr(),
                                frame.width,
                                frame.height,
                                img.rgba.as_ptr(),
                                img.width,
                                img.height,
                                self.scratch_out.as_mut_ptr(),
                            )
                        }
                    } else {
                        0
                    }
                }
                CameraBackground::Video { path } => {
                    if self.cached_video.as_ref().map(|v| v.path.as_str()) != Some(path.as_str()) {
                        self.cached_video = LoopingVideoBg::open(path);
                    }
                    if let Some(vid) = self.cached_video.as_mut() {
                        vid.advance_if_due();
                        if !vid.cur_rgba.is_empty() && vid.cur_width > 0 && vid.cur_height > 0 {
                            unsafe {
                                macos_ffi::recordit_vision_replace_bg_rgba(
                                    vision,
                                    frame.rgba.as_ptr(),
                                    frame.width,
                                    frame.height,
                                    vid.cur_rgba.as_ptr(),
                                    vid.cur_width,
                                    vid.cur_height,
                                    self.scratch_out.as_mut_ptr(),
                                )
                            }
                        } else {
                            0
                        }
                    } else {
                        0
                    }
                }
            };

            if rc == 1 {
                return CapturedVideoFrame {
                    width: frame.width,
                    height: frame.height,
                    orientation: frame.orientation,
                    pts_ns: frame.pts_ns,
                    rgba: Arc::from(self.scratch_out.as_slice()),
                };
            }
            frame.clone()
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = bg;
            frame.clone()
        }
    }
}

impl Drop for CameraEffectsProcessor {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            if !self.vision.is_null() {
                macos_ffi::recordit_vision_destroy(self.vision);
                self.vision = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn decode_image_file(path: &str) -> Option<CachedBgImage> {
    let c_path = CString::new(path).ok()?;
    let mut w = 0u32;
    let mut h = 0u32;
    let ptr = unsafe { macos_ffi::recordit_decode_image_rgba(c_path.as_ptr(), 1920, &mut w, &mut h) };
    if ptr.is_null() || w == 0 || h == 0 {
        return None;
    }
    let len = (w as usize) * (h as usize) * 4;
    let rgba = unsafe { std::slice::from_raw_parts(ptr, len).to_vec() };
    unsafe { macos_ffi::recordit_free_buffer(ptr) };
    Some(CachedBgImage {
        path: path.to_string(),
        width: w,
        height: h,
        rgba,
    })
}

pub fn generate_solid_rgba(rgba: [u8; 4], width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
    for px in out.chunks_exact_mut(4) {
        px.copy_from_slice(&rgba);
    }
    out
}

pub fn generate_gradient_rgba(top: [u8; 4], bottom: [u8; 4], width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let t = y as f32 / (h.saturating_sub(1).max(1) as f32);
        let inv = 1.0 - t;
        let r = (top[0] as f32 * inv + bottom[0] as f32 * t) as u8;
        let g = (top[1] as f32 * inv + bottom[1] as f32 * t) as u8;
        let b = (top[2] as f32 * inv + bottom[2] as f32 * t) as u8;
        let row = &mut out[y * w * 4..(y + 1) * w * 4];
        for px in row.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Frame Compositor (Layouts, Orientation, Custom Shape/Image Masks, Alpha Cutout)
// ---------------------------------------------------------------------------

/// Decoded single-channel alpha mask (`0..=255`) loaded from a user-selected image file.
struct CachedAlphaMask {
    width: u32,
    height: u32,
    alpha: Vec<u8>,
}

impl CachedAlphaMask {
    fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Self {
        // If the image carries real alpha transparency (e.g. a PNG shape cutout), use alpha directly;
        // if fully opaque (e.g. a black-and-white JPEG mask), fall back to pixel luminance.
        let has_transparency = rgba.chunks_exact(4).any(|px| px[3] < 250);
        let mut alpha = Vec::with_capacity((width as usize) * (height as usize));
        if has_transparency {
            for px in rgba.chunks_exact(4) {
                alpha.push(px[3]);
            }
        } else {
            for px in rgba.chunks_exact(4) {
                let luma = ((px[0] as u32 * 77 + px[1] as u32 * 150 + px[2] as u32 * 29) >> 8) as u8;
                alpha.push(luma);
            }
        }
        Self {
            width,
            height,
            alpha,
        }
    }

    #[inline]
    fn sample(&self, u: f32, v: f32) -> f32 {
        let x = (u.clamp(0.0, 1.0) * (self.width.saturating_sub(1)) as f32) as usize;
        let y = (v.clamp(0.0, 1.0) * (self.height.saturating_sub(1)) as f32) as usize;
        self.alpha[y * self.width as usize + x] as f32 / 255.0
    }
}

/// Unclipped layer pixel geometry plus its visible intersection with the canvas bounds.
/// Allows layers to slide partially or completely outside the canvas without stretching or panicking.
struct LayerPixelGeom {
    /// True (potentially negative) top-left corner of the layer in canvas pixels.
    origin_x: f32,
    origin_y: f32,
    /// True unclipped layer dimensions in pixels.
    lw: f32,
    lh: f32,
    /// Clipped visible pixel iteration range within `0..canvas_w` × `0..canvas_h`.
    vx0: usize,
    vy0: usize,
    vx1: usize,
    vy1: usize,
}

/// Reusable compositor buffer to avoid per-frame heap allocations.
pub struct Compositor {
    pub width: u32,
    pub height: u32,
    pub buffer: Vec<u8>,
    cached_masks: HashMap<String, Option<CachedAlphaMask>>,
}

impl Compositor {
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.max(2);
        let h = height.max(2);
        Self {
            width: w,
            height: h,
            buffer: vec![0u8; (w as usize) * (h as usize) * 4],
            cached_masks: HashMap::new(),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let w = width.max(2);
        let h = height.max(2);
        if self.width != w || self.height != h {
            self.width = w;
            self.height = h;
            self.buffer.resize((w as usize) * (h as usize) * 4, 0);
        }
    }

    fn ensure_custom_mask(&mut self, path: &str) {
        if self.cached_masks.contains_key(path) {
            return;
        }
        #[cfg(target_os = "macos")]
        let loaded = {
            let c_path = CString::new(path).ok();
            c_path.and_then(|cp| {
                let mut w = 0u32;
                let mut h = 0u32;
                let ptr = unsafe {
                    macos_ffi::recordit_decode_image_rgba(cp.as_ptr(), 512, &mut w, &mut h)
                };
                if ptr.is_null() || w == 0 || h == 0 {
                    return None;
                }
                let len = (w as usize) * (h as usize) * 4;
                let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
                let mask = CachedAlphaMask::from_rgba(w, h, slice);
                unsafe { macos_ffi::recordit_free_buffer(ptr) };
                Some(mask)
            })
        };
        #[cfg(not(target_os = "macos"))]
        let loaded: Option<CachedAlphaMask> = None;

        self.cached_masks.insert(path.to_string(), loaded);
    }

    /// Renders all visible layers onto the internal RGBA8 canvas.
    /// Pass `safe_zone = None` when encoding to MP4 so guides never appear in recordings.
    pub fn composite(
        &mut self,
        layers: &[LayerConfig],
        screen: Option<&CapturedVideoFrame>,
        camera: Option<&CapturedVideoFrame>,
        safe_zone: Option<SafeZoneMargins>,
    ) -> &[u8] {
        // Pre-warm any custom image masks before mutably borrowing `self.buffer`.
        for layer in layers {
            if layer.visible
                && let LayerMaskShape::CustomImage { path } = layer.effective_mask_shape()
            {
                self.ensure_custom_mask(&path);
            }
        }

        // Fast-path: skip clearing the studio backdrop if the first visible layer is a full-bleed
        // opaque rectangle backed by a live screen frame.
        let first_covers_opaque = layers.iter().find(|l| l.visible).is_some_and(|l| {
            l.is_full_bleed()
                && l.source == LayerSource::Screen
                && screen.is_some()
                && l.effective_mask_shape() == LayerMaskShape::Rect
                && l.fit == FitMode::Cover
        });
        if !first_covers_opaque {
            self.clear_studio_backdrop();
        }

        for layer in layers {
            if !layer.visible {
                continue;
            }
            let frame = match layer.source {
                LayerSource::Screen => screen,
                LayerSource::Camera => camera,
            };
            let shape = layer.effective_mask_shape();
            // Detect transparent cutout (CameraBackground::Remove) so we suppress opaque box shadow/border.
            let is_cutout = frame.is_some_and(frame_has_transparency);
            if layer.shadow
                && !layer.is_full_bleed()
                && !is_cutout
                && !matches!(shape, LayerMaskShape::CustomImage { .. })
            {
                self.draw_layer_shadow(layer, &shape);
            }
            if let Some(src) = frame {
                self.blit_layer(layer, &shape, src, is_cutout);
            } else {
                self.draw_missing_source_tile(layer, &shape);
            }
        }

        if let Some(sz) = safe_zone {
            self.draw_safe_zone_overlay(sz);
        }

        &self.buffer
    }

    fn clear_studio_backdrop(&mut self) {
        let w = self.width as usize;
        let h = self.height as usize;
        for y in 0..h {
            let t = y as f32 / (h.max(1) as f32);
            let r = (14.0 + t * 7.0) as u8;
            let g = (16.0 + t * 9.0) as u8;
            let b = (22.0 + t * 14.0) as u8;
            let row = &mut self.buffer[y * w * 4..(y + 1) * w * 4];
            for px in row.chunks_exact_mut(4) {
                px[0] = r;
                px[1] = g;
                px[2] = b;
                px[3] = 255;
            }
        }
    }

    fn layer_pixel_geom(
        &self,
        layer: &LayerConfig,
        shape: &LayerMaskShape,
    ) -> Option<LayerPixelGeom> {
        let cw = self.width as f32;
        let ch = self.height as f32;
        let raw_x0 = (layer.x * cw).round();
        let raw_y0 = (layer.y * ch).round();
        let raw_w = (layer.width * cw).round();
        let raw_h = (layer.height * ch).round();
        if raw_w <= 0.5 || raw_h <= 0.5 {
            return None;
        }

        let (origin_x, origin_y, lw, lh) = if shape.is_square_locked() {
            // Center a crisp 1:1 square inside the layer box for Circle, Hexagon, and Diamond.
            let side = raw_w.min(raw_h);
            let cx = raw_x0 + raw_w * 0.5;
            let cy = raw_y0 + raw_h * 0.5;
            (cx - side * 0.5, cy - side * 0.5, side, side)
        } else {
            (raw_x0, raw_y0, raw_w, raw_h)
        };

        let vx0 = origin_x.floor().max(0.0).min(cw) as usize;
        let vy0 = origin_y.floor().max(0.0).min(ch) as usize;
        let vx1 = (origin_x + lw).ceil().max(0.0).min(cw) as usize;
        let vy1 = (origin_y + lh).ceil().max(0.0).min(ch) as usize;
        if vx1 <= vx0 || vy1 <= vy0 {
            return None;
        }

        Some(LayerPixelGeom {
            origin_x,
            origin_y,
            lw,
            lh,
            vx0,
            vy0,
            vx1,
            vy1,
        })
    }

    fn draw_layer_shadow(&mut self, layer: &LayerConfig, shape: &LayerMaskShape) {
        let Some(g) = self.layer_pixel_geom(layer, shape) else {
            return;
        };
        let scale = (self.width.max(self.height) as f32 / 720.0).max(0.5);
        let spread = (14.0 * scale).round();
        let dy = (6.0 * scale).round();
        let radius = (layer.corner_radius * g.lw.min(g.lh)).min(g.lw.min(g.lh) * 0.5);

        let pad = spread as usize + 2;
        let sx0 = g.vx0.saturating_sub(pad);
        let sy0 = g.vy0.saturating_sub(pad);
        let sx1 = (g.vx1 + pad).min(self.width as usize);
        let sy1 = (g.vy1 + pad + dy as usize).min(self.height as usize);
        let dst_w = self.width as usize;

        for y in sy0..sy1 {
            let ly = (y as f32 - g.origin_y - dy) + 0.5;
            for x in sx0..sx1 {
                let lx = (x as f32 - g.origin_x) + 0.5;
                let dist = shape_sdf(lx, ly, g.lw, g.lh, radius, shape);
                if dist < spread {
                    let t = (1.0 - (dist.max(0.0) / spread)).clamp(0.0, 1.0);
                    let alpha = t * t * 0.45;
                    if alpha > 0.005 {
                        let idx = (y * dst_w + x) * 4;
                        blend_pixel(&mut self.buffer[idx..idx + 4], 4, 6, 12, alpha);
                    }
                }
            }
        }
    }

    fn draw_missing_source_tile(&mut self, layer: &LayerConfig, shape: &LayerMaskShape) {
        let Some(g) = self.layer_pixel_geom(layer, shape) else {
            return;
        };
        let radius = (layer.corner_radius * g.lw.min(g.lh)).min(g.lw.min(g.lh) * 0.5);
        let scale = (self.width.max(self.height) as f32 / 720.0).max(0.5);
        let border_px = (layer.border_width * scale).max(0.0);

        let custom_mask = match shape {
            LayerMaskShape::CustomImage { path } => self.cached_masks.get(path).and_then(|o| o.as_ref()),
            _ => None,
        };

        let fill: [u8; 3] = match layer.source {
            LayerSource::Screen => [22, 26, 36],
            LayerSource::Camera => [29, 25, 42],
        };
        let grid: [u8; 3] = match layer.source {
            LayerSource::Screen => [32, 38, 52],
            LayerSource::Camera => [46, 39, 66],
        };
        let w = self.width as usize;

        for y in g.vy0..g.vy1 {
            let ly = (y as f32 - g.origin_y) + 0.5;
            let mv = ly / g.lh;
            let gy = (ly.max(0.0) as usize) % 32 == 0;
            for x in g.vx0..g.vx1 {
                let lx = (x as f32 - g.origin_x) + 0.5;
                let (dist, cov) = if let Some(cm) = custom_mask {
                    (-100.0, cm.sample(lx / g.lw, mv))
                } else {
                    let d = shape_sdf(lx, ly, g.lw, g.lh, radius, shape);
                    (d, (0.5 - d).clamp(0.0, 1.0))
                };
                if cov <= 0.0 {
                    continue;
                }
                let on_grid = (lx.max(0.0) as usize) % 32 == 0 || gy;
                let c = if on_grid { grid } else { fill };
                let idx = (y * w + x) * 4;
                blend_pixel(&mut self.buffer[idx..idx + 4], c[0], c[1], c[2], cov);

                if custom_mask.is_none() && border_px > 0.25 && dist > -border_px - 0.5 {
                    let ring_cov = ((dist + border_px + 0.5).clamp(0.0, 1.0)) * cov;
                    let b_alpha = (layer.border_color[3] as f32 / 255.0) * ring_cov;
                    if b_alpha > 0.005 {
                        blend_pixel(
                            &mut self.buffer[idx..idx + 4],
                            layer.border_color[0],
                            layer.border_color[1],
                            layer.border_color[2],
                            b_alpha,
                        );
                    }
                }
            }
        }
    }

    fn blit_layer(
        &mut self,
        layer: &LayerConfig,
        shape: &LayerMaskShape,
        src: &CapturedVideoFrame,
        is_cutout: bool,
    ) {
        if src.width == 0 || src.height == 0 {
            return;
        }
        let Some(g) = self.layer_pixel_geom(layer, shape) else {
            return;
        };

        let radius = (layer.corner_radius * g.lw.min(g.lh)).min(g.lw.min(g.lh) * 0.5);
        let scale = (self.width.max(self.height) as f32 / 720.0).max(0.5);
        // Suppress rectangular / rounded box borders when transparent background removal is active
        // so the person floats seamlessly over the scene (still allowing borders on creative shapes like Circle/Hexagon/Arch).
        let border_px = if is_cutout && matches!(shape, LayerMaskShape::Rect | LayerMaskShape::Rounded) {
            0.0
        } else {
            (layer.border_width * scale).max(0.0)
        };

        let (eff_w, eff_h) = src.orientation.effective_dimensions(src.width, src.height);
        let src_aspect = eff_w as f32 / eff_h.max(1) as f32;
        let dst_aspect = g.lw / g.lh.max(1.0);

        let effective_fit = if !matches!(shape, LayerMaskShape::Rect) {
            FitMode::Cover
        } else {
            layer.fit
        };

        let (u_scale, v_scale, u_off, v_off) = match effective_fit {
            FitMode::Cover => {
                if src_aspect > dst_aspect {
                    let frac = dst_aspect / src_aspect;
                    (frac, 1.0, (1.0 - frac) * 0.5, 0.0)
                } else {
                    let frac = src_aspect / dst_aspect;
                    (1.0, frac, 0.0, (1.0 - frac) * 0.5)
                }
            }
            FitMode::Contain => {
                if src_aspect > dst_aspect {
                    let scale_v = src_aspect / dst_aspect;
                    (1.0, scale_v, 0.0, (1.0 - scale_v) * 0.5)
                } else {
                    let scale_u = dst_aspect / src_aspect;
                    (scale_u, 1.0, (1.0 - scale_u) * 0.5, 0.0)
                }
            }
        };

        let dst_w = self.width as usize;
        let src_w = src.width as usize;
        let src_h = src.height as usize;
        let src_bytes = &src.rgba;
        let custom_mask = match shape {
            LayerMaskShape::CustomImage { path } => self.cached_masks.get(path).and_then(|o| o.as_ref()),
            _ => None,
        };
        let need_sdf = custom_mask.is_none()
            && (!matches!(shape, LayerMaskShape::Rect) || border_px > 0.25);

        // Fast path for opaque rectangular layers (e.g. full-bleed Screen capture):
        // smooth bilinear filtering with zero SDF evaluation and zero alpha math.
        if !need_sdf && custom_mask.is_none() && !is_cutout {
            for y in g.vy0..g.vy1 {
                let ly = (y as f32 - g.origin_y) + 0.5;
                let nv = (ly / g.lh) * v_scale + v_off;
                if !(0.0..=1.0).contains(&nv) {
                    continue;
                }
                let row_offset = y * dst_w * 4;
                for x in g.vx0..g.vx1 {
                    let lx = (x as f32 - g.origin_x) + 0.5;
                    let mut nu = (lx / g.lw) * u_scale + u_off;
                    if layer.mirror_x {
                        nu = 1.0 - nu;
                    }
                    if !(0.0..=1.0).contains(&nu) {
                        continue;
                    }
                    let (su, sv) = map_oriented_uv(nu, nv, src.orientation);
                    let [r, g_ch, b] = sample_bilinear_rgb(src_bytes, src_w, src_h, su, sv);
                    let d_idx = row_offset + x * 4;
                    self.buffer[d_idx] = r;
                    self.buffer[d_idx + 1] = g_ch;
                    self.buffer[d_idx + 2] = b;
                    self.buffer[d_idx + 3] = 255;
                }
            }
            return;
        }

        for y in g.vy0..g.vy1 {
            let ly = (y as f32 - g.origin_y) + 0.5;
            let nv = (ly / g.lh) * v_scale + v_off;
            let mv = ly / g.lh;
            let row_offset = y * dst_w * 4;
            for x in g.vx0..g.vx1 {
                let lx = (x as f32 - g.origin_x) + 0.5;
                let (dist, cov) = if let Some(cm) = custom_mask {
                    (-100.0, cm.sample(lx / g.lw, mv))
                } else if need_sdf {
                    let d = shape_sdf(lx, ly, g.lw, g.lh, radius, shape);
                    (d, (0.5 - d).clamp(0.0, 1.0))
                } else {
                    (-100.0, 1.0)
                };
                if cov <= 0.002 {
                    continue;
                }

                let d_idx = row_offset + x * 4;
                let mut nu = (lx / g.lw) * u_scale + u_off;
                if layer.mirror_x {
                    nu = 1.0 - nu;
                }
                if (0.0..=1.0).contains(&nu) && (0.0..=1.0).contains(&nv) {
                    let (su, sv) = map_oriented_uv(nu, nv, src.orientation);
                    let [sr, sg, sb, src_a_u8] =
                        sample_bilinear_rgba(src_bytes, src_w, src_h, su, sv);

                    if src_a_u8 > 1 {
                        if src_a_u8 == 255 && cov >= 0.999 {
                            self.buffer[d_idx] = sr;
                            self.buffer[d_idx + 1] = sg;
                            self.buffer[d_idx + 2] = sb;
                            self.buffer[d_idx + 3] = 255;
                        } else {
                            let eff_alpha = cov * (src_a_u8 as f32 / 255.0);
                            if eff_alpha > 0.004 {
                                blend_pixel(
                                    &mut self.buffer[d_idx..d_idx + 4],
                                    sr,
                                    sg,
                                    sb,
                                    eff_alpha,
                                );
                            }
                        }
                    }
                }

                // Smooth inner border ring along geometric shape perimeter.
                if custom_mask.is_none() && border_px > 0.25 && dist > -border_px - 0.5 {
                    let ring_cov = ((dist + border_px + 0.5).clamp(0.0, 1.0)) * cov;
                    let b_alpha = (layer.border_color[3] as f32 / 255.0) * ring_cov;
                    if b_alpha > 0.005 {
                        blend_pixel(
                            &mut self.buffer[d_idx..d_idx + 4],
                            layer.border_color[0],
                            layer.border_color[1],
                            layer.border_color[2],
                            b_alpha,
                        );
                    }
                }
            }
        }
    }

    fn draw_safe_zone_overlay(&mut self, sz: SafeZoneMargins) {
        let w = self.width as usize;
        let h = self.height as usize;
        let x0 = (sz.left * w as f32).round() as usize;
        let x1 = ((1.0 - sz.right) * w as f32).round() as usize;
        let y0 = (sz.top * h as f32).round() as usize;
        let y1 = ((1.0 - sz.bottom) * h as f32).round() as usize;

        for y in 0..h {
            let outside_y = y < y0 || y >= y1;
            for x in 0..w {
                let outside_x = x < x0 || x >= x1;
                if outside_y || outside_x {
                    let idx = (y * w + x) * 4;
                    blend_pixel(&mut self.buffer[idx..idx + 4], 235, 70, 105, 0.14);
                }
            }
        }

        let draw_border_px = |buf: &mut [u8], x: usize, y: usize| {
            if x < w && y < h && ((x + y) / 6) % 2 == 0 {
                let idx = (y * w + x) * 4;
                blend_pixel(&mut buf[idx..idx + 4], 255, 255, 255, 0.72);
            }
        };
        for x in x0..x1.min(w) {
            draw_border_px(&mut self.buffer, x, y0);
            if y1 > 0 {
                draw_border_px(&mut self.buffer, x, y1 - 1);
            }
        }
        for y in y0..y1.min(h) {
            draw_border_px(&mut self.buffer, x0, y);
            if x1 > 0 {
                draw_border_px(&mut self.buffer, x1 - 1, y);
            }
        }
    }
}

/// Maps normalized `(u, v)` in upright space into raw sensor `(u, v)` according to `orientation`.
fn map_oriented_uv(u: f32, v: f32, orientation: VideoOrientation) -> (f32, f32) {
    match orientation {
        VideoOrientation::Deg0 => (u, v),
        VideoOrientation::Deg90 => (v, 1.0 - u),
        VideoOrientation::Deg180 => (1.0 - u, 1.0 - v),
        VideoOrientation::Deg270 => (1.0 - v, u),
    }
}

/// Fast fixed-point 4-tap bilinear RGB sampler (eliminates nearest-neighbor aliasing on downscale).
#[inline(always)]
fn sample_bilinear_rgb(src: &[u8], src_w: usize, src_h: usize, su: f32, sv: f32) -> [u8; 3] {
    let max_x = src_w - 1;
    let max_y = src_h - 1;
    let fx = (su * max_x as f32).clamp(0.0, max_x as f32);
    let fy = (sv * max_y as f32).clamp(0.0, max_y as f32);
    let x0 = fx as usize;
    let y0 = fy as usize;
    let x1 = (x0 + 1).min(max_x);
    let y1 = (y0 + 1).min(max_y);
    let wx = ((fx - x0 as f32) * 256.0) as u32;
    let wy = ((fy - y0 as f32) * 256.0) as u32;
    let inv_wx = 256 - wx;
    let inv_wy = 256 - wy;

    let w00 = inv_wx * inv_wy;
    let w10 = wx * inv_wy;
    let w01 = inv_wx * wy;
    let w11 = wx * wy;

    let row0 = y0 * src_w * 4;
    let row1 = y1 * src_w * 4;
    let i00 = row0 + x0 * 4;
    let i10 = row0 + x1 * 4;
    let i01 = row1 + x0 * 4;
    let i11 = row1 + x1 * 4;

    let r = (src[i00] as u32 * w00
        + src[i10] as u32 * w10
        + src[i01] as u32 * w01
        + src[i11] as u32 * w11
        + 32768)
        >> 16;
    let g = (src[i00 + 1] as u32 * w00
        + src[i10 + 1] as u32 * w10
        + src[i01 + 1] as u32 * w01
        + src[i11 + 1] as u32 * w11
        + 32768)
        >> 16;
    let b = (src[i00 + 2] as u32 * w00
        + src[i10 + 2] as u32 * w10
        + src[i01 + 2] as u32 * w01
        + src[i11 + 2] as u32 * w11
        + 32768)
        >> 16;
    [r as u8, g as u8, b as u8]
}

/// Fast fixed-point 4-tap bilinear RGBA sampler (smoothly filters camera & cutout alpha edges).
#[inline(always)]
fn sample_bilinear_rgba(src: &[u8], src_w: usize, src_h: usize, su: f32, sv: f32) -> [u8; 4] {
    let max_x = src_w - 1;
    let max_y = src_h - 1;
    let fx = (su * max_x as f32).clamp(0.0, max_x as f32);
    let fy = (sv * max_y as f32).clamp(0.0, max_y as f32);
    let x0 = fx as usize;
    let y0 = fy as usize;
    let x1 = (x0 + 1).min(max_x);
    let y1 = (y0 + 1).min(max_y);
    let wx = ((fx - x0 as f32) * 256.0) as u32;
    let wy = ((fy - y0 as f32) * 256.0) as u32;
    let inv_wx = 256 - wx;
    let inv_wy = 256 - wy;

    let w00 = inv_wx * inv_wy;
    let w10 = wx * inv_wy;
    let w01 = inv_wx * wy;
    let w11 = wx * wy;

    let row0 = y0 * src_w * 4;
    let row1 = y1 * src_w * 4;
    let i00 = row0 + x0 * 4;
    let i10 = row0 + x1 * 4;
    let i01 = row1 + x0 * 4;
    let i11 = row1 + x1 * 4;

    let r = (src[i00] as u32 * w00
        + src[i10] as u32 * w10
        + src[i01] as u32 * w01
        + src[i11] as u32 * w11
        + 32768)
        >> 16;
    let g = (src[i00 + 1] as u32 * w00
        + src[i10 + 1] as u32 * w10
        + src[i01 + 1] as u32 * w01
        + src[i11 + 1] as u32 * w11
        + 32768)
        >> 16;
    let b = (src[i00 + 2] as u32 * w00
        + src[i10 + 2] as u32 * w10
        + src[i01 + 2] as u32 * w01
        + src[i11 + 2] as u32 * w11
        + 32768)
        >> 16;
    let a = (src[i00 + 3] as u32 * w00
        + src[i10 + 3] as u32 * w10
        + src[i01 + 3] as u32 * w01
        + src[i11 + 3] as u32 * w11
        + 32768)
        >> 16;
    [r as u8, g as u8, b as u8, a as u8]
}

/// Quick O(1) check on corners & sample pixels to detect whether a frame carries alpha cutout.
#[inline]
fn frame_has_transparency(frame: &CapturedVideoFrame) -> bool {
    let rgba = &frame.rgba;
    let px = (frame.width as usize) * (frame.height as usize);
    if px == 0 || rgba.len() < 4 {
        return false;
    }
    let probes = [
        0,
        frame.width.saturating_sub(1) as usize,
        px.saturating_sub(frame.width as usize),
        px.saturating_sub(1),
        px / 2,
    ];
    probes
        .into_iter()
        .any(|idx| idx * 4 + 3 < rgba.len() && rgba[idx * 4 + 3] < 250)
}

/// Signed distance to any built-in geometric mask shape (negative inside, positive outside).
#[inline]
fn shape_sdf(lx: f32, ly: f32, w: f32, h: f32, r: f32, shape: &LayerMaskShape) -> f32 {
    let hw = w * 0.5;
    let hh = h * 0.5;
    let px = lx - hw;
    let py = ly - hh;

    match shape {
        LayerMaskShape::Rect | LayerMaskShape::CustomImage { .. } => {
            let dx = px.abs() - hw;
            let dy = py.abs() - hh;
            dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0)
        }
        LayerMaskShape::Rounded => {
            let rr = r.max(2.0).min(hw.min(hh));
            let dx = px.abs() - (hw - rr);
            let dy = py.abs() - (hh - rr);
            dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - rr
        }
        LayerMaskShape::Circle => px.hypot(py) - hw.min(hh),
        LayerMaskShape::Oval => {
            // Smooth signed distance approximation to an axis-aligned ellipse.
            let nx = px / hw.max(1.0);
            let ny = py / hh.max(1.0);
            let k0 = nx.hypot(ny);
            if k0 < 1e-5 {
                return -hw.min(hh);
            }
            let k1 = (nx / hw.max(1.0)).hypot(ny / hh.max(1.0));
            k0 * (k0 - 1.0) / k1.max(1e-5)
        }
        LayerMaskShape::Squircle => {
            // Smooth Apple-style superellipse (n = 4) converted to approximate pixel distance.
            let ax = (px / hw.max(1.0)).abs();
            let ay = (py / hh.max(1.0)).abs();
            let ax2 = ax * ax;
            let ay2 = ay * ay;
            let f = ax2 * ax2 + ay2 * ay2 - 1.0;
            let gx = 4.0 * ax2 * ax / hw.max(1.0);
            let gy = 4.0 * ay2 * ay / hh.max(1.0);
            let grad = gx.hypot(gy);
            if grad < 1e-5 {
                -hw.min(hh)
            } else {
                f / grad
            }
        }
        LayerMaskShape::Hexagon => {
            // Regular flat-top hexagon SDF (Inigo Quilez exact formulation).
            let rad = hw.min(hh) * 0.866_025_4;
            let kx: f32 = -0.866_025_4;
            let ky: f32 = 0.5;
            let kz: f32 = 0.577_350_27;
            let mut qx = px.abs();
            let mut qy = py.abs();
            let dot2 = 2.0 * (kx * qx + ky * qy).min(0.0);
            qx -= dot2 * kx;
            qy -= dot2 * ky;
            let clamped_x = qx.clamp(-kz * rad, kz * rad);
            let dx = qx - clamped_x;
            let dy = qy - rad;
            dx.hypot(dy) * dy.signum()
        }
        LayerMaskShape::Diamond => {
            // 45-degree rotated square (rhombus) SDF.
            let rad = hw.min(hh);
            (px.abs() + py.abs() - rad) * std::f32::consts::FRAC_1_SQRT_2
        }
        LayerMaskShape::Arch => {
            // Pill-top semicircle dome (top half) + flat vertical sides & flat bottom.
            let dome_r = hw.min(h * 0.5);
            if ly < dome_r {
                let d_cx = lx - hw;
                let d_cy = ly - dome_r;
                let dx_box = d_cx.abs() - (hw - dome_r);
                dx_box.max(0.0).hypot(d_cy) - dome_r
            } else {
                let dx = px.abs() - hw;
                let dy = ly - h;
                dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0)
            }
        }
    }
}

#[inline]
fn blend_pixel(dst: &mut [u8], r: u8, g: u8, b: u8, alpha: f32) {
    let inv = 1.0 - alpha;
    dst[0] = (r as f32 * alpha + dst[0] as f32 * inv) as u8;
    dst[1] = (g as f32 * alpha + dst[1] as f32 * inv) as u8;
    dst[2] = (b as f32 * alpha + dst[2] as f32 * inv) as u8;
    dst[3] = 255;
}

/// Compute a fast preview size that preserves the target aspect ratio while capping the long edge.
pub fn preview_dimensions(output_w: u32, output_h: u32, max_long_edge: u32) -> (u32, u32) {
    let long_edge = output_w.max(output_h).max(1);
    if long_edge <= max_long_edge {
        return (output_w & !1, output_h & !1);
    }
    let scale = max_long_edge as f32 / long_edge as f32;
    let pw = ((output_w as f32 * scale).round() as u32).max(2) & !1;
    let ph = ((output_h as f32 * scale).round() as u32).max(2) & !1;
    (pw, ph)
}

#[cfg(test)]
mod tests {
    use super::*;
    use recordit_core::{PresetKind, ScenarioKind};
    use std::sync::Arc;

    #[test]
    fn composites_camera_with_rotation_and_rounded_corners() {
        let mut rgba = vec![0u8; 40 * 20 * 4];
        for px in rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[20, 180, 90, 255]);
        }
        let cam = CapturedVideoFrame {
            width: 40,
            height: 20,
            orientation: VideoOrientation::Deg90,
            pts_ns: 0,
            rgba: Arc::from(rgba),
        };
        let mut comp = Compositor::new(108, 192);
        let layers = ScenarioKind::WebcamOnly.layers_for_canvas(true);
        let out = comp.composite(&layers, None, Some(&cam), PresetKind::InstagramReels.safe_zone());
        assert_eq!(out.len(), 108 * 192 * 4);
        let center = ((96 * 108) + 54) * 4;
        assert_eq!(out[center], 20);
        assert_eq!(out[center + 1], 180);
        assert_eq!(out[center + 2], 90);
    }

    #[test]
    fn circle_bubble_masks_corners_and_draws_border() {
        let mut cam_rgba = vec![0u8; 64 * 64 * 4];
        for px in cam_rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[40, 200, 120, 255]);
        }
        let cam = CapturedVideoFrame {
            width: 64,
            height: 64,
            orientation: VideoOrientation::Deg0,
            pts_ns: 0,
            rgba: Arc::from(cam_rgba),
        };
        let mut layer = LayerConfig::full_bleed(LayerSource::Camera, false);
        layer.x = 0.25;
        layer.y = 0.25;
        layer.width = 0.5;
        layer.height = 0.5;
        layer.is_circle = true;
        layer.border_width = 3.0;
        layer.border_color = [255, 255, 255, 255];
        layer.shadow = true;

        let mut comp = Compositor::new(200, 200);
        let out = comp.composite(&[layer], None, Some(&cam), None);
        // Center of circle should be the green camera pixel.
        let center = (100 * 200 + 100) * 4;
        assert_eq!((out[center], out[center + 1], out[center + 2]), (40, 200, 120));
        // Corner of bounding box (52, 52) is outside circle and must NOT be green.
        let corner = (52 * 200 + 52) * 4;
        assert!(out[corner + 1] < 60, "corner pixel should be masked outside circle");
    }

    #[test]
    fn gradient_generator_interpolates_top_to_bottom() {
        let g = generate_gradient_rgba([200, 0, 0, 255], [0, 0, 200, 255], 4, 10);
        assert_eq!(&g[0..4], &[200, 0, 0, 255]);
        let last = (9 * 4) * 4;
        assert_eq!(&g[last..last + 4], &[0, 0, 200, 255]);
    }

    #[test]
    fn preview_dimensions_preserve_aspect_and_stay_even() {
        assert_eq!(preview_dimensions(1080, 1920, 640), (360, 640));
        assert_eq!(preview_dimensions(1920, 1080, 640), (640, 360));
    }

    #[test]
    fn geometric_masks_keep_center_and_clip_corners() {
        let mut cam_rgba = vec![0u8; 64 * 64 * 4];
        for px in cam_rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[20, 210, 140, 255]);
        }
        let cam = CapturedVideoFrame {
            width: 64,
            height: 64,
            orientation: VideoOrientation::Deg0,
            pts_ns: 0,
            rgba: Arc::from(cam_rgba),
        };
        for shape in [
            LayerMaskShape::Squircle,
            LayerMaskShape::Oval,
            LayerMaskShape::Hexagon,
            LayerMaskShape::Diamond,
            LayerMaskShape::Arch,
        ] {
            let mut layer = LayerConfig::full_bleed(LayerSource::Camera, false);
            layer.x = 0.2;
            layer.y = 0.2;
            layer.width = 0.6;
            layer.height = 0.6;
            layer.set_mask_shape(shape.clone());
            let mut comp = Compositor::new(200, 200);
            let out = comp.composite(&[layer], None, Some(&cam), None);
            let center = (100 * 200 + 100) * 4;
            assert_eq!(
                (out[center], out[center + 1], out[center + 2]),
                (20, 210, 140),
                "{shape:?} center must remain visible"
            );
            // Top-left corner of layer box (41, 41) must be clipped for all 5 curved/angled shapes.
            let corner = (41 * 200 + 41) * 4;
            assert!(
                out[corner + 1] < 80,
                "{shape:?} top-left corner must be masked out"
            );
        }
    }

    #[test]
    fn transparent_camera_cutout_reveals_screen_beneath() {
        let mut scr_rgba = vec![0u8; 32 * 32 * 4];
        for px in scr_rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[220, 40, 40, 255]); // Red screen
        }
        let screen = CapturedVideoFrame {
            width: 32,
            height: 32,
            orientation: VideoOrientation::Deg0,
            pts_ns: 0,
            rgba: Arc::from(scr_rgba),
        };
        // Camera frame: top half fully transparent (removed BG), bottom half opaque blue person.
        let mut cam_rgba = vec![0u8; 32 * 32 * 4];
        for y in 0..32 {
            for x in 0..32 {
                let idx = (y * 32 + x) * 4;
                if y < 16 {
                    cam_rgba[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
                } else {
                    cam_rgba[idx..idx + 4].copy_from_slice(&[40, 80, 240, 255]);
                }
            }
        }
        let cam = CapturedVideoFrame {
            width: 32,
            height: 32,
            orientation: VideoOrientation::Deg0,
            pts_ns: 0,
            rgba: Arc::from(cam_rgba),
        };
        let layers = vec![
            LayerConfig::full_bleed(LayerSource::Screen, false),
            LayerConfig::full_bleed(LayerSource::Camera, false),
        ];
        let mut comp = Compositor::new(64, 64);
        let out = comp.composite(&layers, Some(&screen), Some(&cam), None);
        // Top region (y=8, x=32) should show the red screen through transparent camera background!
        let top_px = (8 * 64 + 32) * 4;
        assert_eq!((out[top_px], out[top_px + 1], out[top_px + 2]), (220, 40, 40));
        // Bottom region (y=48, x=32) should show the opaque blue camera subject!
        let bot_px = (48 * 64 + 32) * 4;
        assert_eq!((out[bot_px], out[bot_px + 1], out[bot_px + 2]), (40, 80, 240));
    }

    #[test]
    fn off_canvas_layers_clip_cleanly_without_stretching() {
        let mut cam_rgba = vec![0u8; 32 * 32 * 4];
        for px in cam_rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[50, 220, 110, 255]);
        }
        let cam = CapturedVideoFrame {
            width: 32,
            height: 32,
            orientation: VideoOrientation::Deg0,
            pts_ns: 0,
            rgba: Arc::from(cam_rgba),
        };
        let mut comp = Compositor::new(100, 100);

        // Half off-left: x = -0.25, width = 0.50 -> visible from x = 0..25
        let mut half = LayerConfig::full_bleed(LayerSource::Camera, false);
        half.x = -0.25;
        half.y = 0.25;
        half.width = 0.50;
        half.height = 0.50;
        let out = comp.composite(&[half], None, Some(&cam), None);
        let inside = (50 * 100 + 10) * 4;
        assert_eq!((out[inside], out[inside + 1], out[inside + 2]), (50, 220, 110));
        let outside = (50 * 100 + 35) * 4;
        assert!(out[outside + 1] < 80, "pixel past clipped right edge should be backdrop");

        // Completely parked off-right: x = 1.20 -> zero pixels drawn, zero panic
        let mut parked = LayerConfig::full_bleed(LayerSource::Camera, false);
        parked.x = 1.20;
        parked.y = 0.20;
        parked.width = 0.40;
        parked.height = 0.40;
        let out2 = comp.composite(&[parked], None, Some(&cam), None);
        let mid = (50 * 100 + 50) * 4;
        assert!(out2[mid + 1] < 80);
    }
}
