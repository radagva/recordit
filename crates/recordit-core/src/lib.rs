#![forbid(unsafe_code)]

//! Pure domain model for Recordit: presets, aspect ratios, platform safe zones,
//! customizable scenes/layers, canvas snap/resize geometry, audio channels, hotkeys, and persistence.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Built-in creator format presets plus custom dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PresetKind {
    InstagramReels,
    TikTok,
    YouTubeShorts,
    YouTubeVideo,
    InstagramPortrait,
    Square,
    Custom,
}

impl PresetKind {
    pub const ALL: &'static [PresetKind] = &[
        PresetKind::InstagramReels,
        PresetKind::TikTok,
        PresetKind::YouTubeShorts,
        PresetKind::YouTubeVideo,
        PresetKind::InstagramPortrait,
        PresetKind::Square,
        PresetKind::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::InstagramReels => "Reels",
            Self::TikTok => "TikTok",
            Self::YouTubeShorts => "Shorts",
            Self::YouTubeVideo => "YouTube",
            Self::InstagramPortrait => "IG Post",
            Self::Square => "Square",
            Self::Custom => "Custom",
        }
    }

    pub fn full_name(self) -> &'static str {
        match self {
            Self::InstagramReels => "Instagram Reels",
            Self::TikTok => "TikTok",
            Self::YouTubeShorts => "YouTube Shorts",
            Self::YouTubeVideo => "YouTube Video",
            Self::InstagramPortrait => "Instagram Portrait",
            Self::Square => "Square",
            Self::Custom => "Custom Aspect Ratio",
        }
    }

    pub fn ratio_badge(self) -> &'static str {
        match self {
            Self::InstagramReels | Self::TikTok | Self::YouTubeShorts => "9:16",
            Self::YouTubeVideo => "16:9",
            Self::InstagramPortrait => "4:5",
            Self::Square => "1:1",
            Self::Custom => "W×H",
        }
    }

    pub fn file_slug(self) -> &'static str {
        match self {
            Self::InstagramReels => "Reels",
            Self::TikTok => "TikTok",
            Self::YouTubeShorts => "Shorts",
            Self::YouTubeVideo => "YouTube",
            Self::InstagramPortrait => "IG_4x5",
            Self::Square => "Square",
            Self::Custom => "Custom",
        }
    }

    /// Output pixel dimensions `(width, height)` for the selected resolution tier.
    /// Always guaranteed to be even numbers for H.264 / HEVC hardware encoding.
    pub fn dimensions(self, tier: ResolutionTier, custom: (u32, u32)) -> (u32, u32) {
        let (w, h) = match (self, tier) {
            (Self::InstagramReels | Self::TikTok | Self::YouTubeShorts, ResolutionTier::Hd1080) => {
                (1080, 1920)
            }
            (Self::InstagramReels | Self::TikTok | Self::YouTubeShorts, ResolutionTier::Uhd4k) => {
                (2160, 3840)
            }
            (Self::YouTubeVideo, ResolutionTier::Hd1080) => (1920, 1080),
            (Self::YouTubeVideo, ResolutionTier::Uhd4k) => (3840, 2160),
            (Self::InstagramPortrait, ResolutionTier::Hd1080) => (1080, 1350),
            (Self::InstagramPortrait, ResolutionTier::Uhd4k) => (2160, 2700),
            (Self::Square, ResolutionTier::Hd1080) => (1080, 1080),
            (Self::Square, ResolutionTier::Uhd4k) => (2160, 2160),
            (Self::Custom, _) => (custom.0.clamp(320, 4096), custom.1.clamp(320, 4096)),
        };
        (w & !1, h & !1)
    }

    pub fn is_portrait(self, custom: (u32, u32)) -> bool {
        let (w, h) = self.dimensions(ResolutionTier::Hd1080, custom);
        h > w
    }

    /// Platform safe-zone margins (normalized 0.0..1.0 from each edge).
    /// Sized so every platform's chrome (top tabs, right action stack, bottom captions,
    /// and YouTube title/watermark/scrubber) sits strictly inside the unsafe margin bands.
    pub fn safe_zone(self) -> Option<SafeZoneMargins> {
        match self {
            Self::InstagramReels => Some(SafeZoneMargins {
                top: 0.10,
                bottom: 0.22,
                left: 0.04,
                right: 0.17,
                label: "Reels Safe Zone",
            }),
            Self::TikTok => Some(SafeZoneMargins {
                top: 0.10,
                bottom: 0.25,
                left: 0.04,
                right: 0.18,
                label: "TikTok Safe Zone",
            }),
            Self::YouTubeShorts => Some(SafeZoneMargins {
                top: 0.10,
                bottom: 0.24,
                left: 0.04,
                right: 0.18,
                label: "Shorts Safe Zone",
            }),
            Self::YouTubeVideo => Some(SafeZoneMargins {
                top: 0.11,
                bottom: 0.18,
                left: 0.05,
                right: 0.08,
                label: "YouTube Safe Zone",
            }),
            Self::InstagramPortrait | Self::Square | Self::Custom => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SafeZoneMargins {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
    pub label: &'static str,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResolutionTier {
    #[default]
    Hd1080,
    Uhd4k,
}

impl ResolutionTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hd1080 => "1080p",
            Self::Uhd4k => "4K",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameRate {
    #[default]
    Fps30,
    Fps60,
}

impl FrameRate {
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Fps30 => 30,
            Self::Fps60 => 60,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Fps30 => "30 fps",
            Self::Fps60 => "60 fps",
        }
    }
}

/// Physical rotation reported by a camera or phone sensor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoOrientation {
    #[default]
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl VideoOrientation {
    pub fn effective_dimensions(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::Deg0 | Self::Deg180 => (width, height),
            Self::Deg90 | Self::Deg270 => (height, width),
        }
    }

    pub fn is_portrait(self, width: u32, height: u32) -> bool {
        let (w, h) = self.effective_dimensions(width, height);
        h > w
    }
}

/// Metadata for an available screen capture target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub is_main: bool,
}

/// Metadata for an available application window capture target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u32,
    pub app_name: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
}

/// Screen capture target selection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ScreenTarget {
    Display(u32),
    Window(u32),
    /// Normalized crop rectangle (0.0..1.0) on a specific display.
    Region {
        display_id: u32,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
}

/// Metadata for an available camera device (webcam, USB cam, Continuity Camera, Android USB).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_phone_or_continuity: bool,
}

/// Metadata for an available audio input device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Metadata for a running macOS application eligible for per-app audio capture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningAppInfo {
    pub pid: i32,
    pub bundle_id: String,
    pub name: String,
}

/// How a source fits inside its layer rectangle on the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FitMode {
    /// Fill the entire layer box, preserving aspect ratio and cropping overflow.
    #[default]
    Cover,
    /// Show the entire source inside the layer box, preserving aspect ratio (letterbox/pillarbox).
    Contain,
}

/// Identifies what feeds a scene layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerSource {
    Screen,
    Camera,
}

impl LayerSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Screen => "Screen",
            Self::Camera => "Camera",
        }
    }
}

/// Geometric or custom image mask applied to a camera/screen layer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerMaskShape {
    /// Sharp rectangular frame (or legacy `corner_radius` if > 0).
    #[default]
    Rect,
    /// Smooth rounded rectangle.
    Rounded,
    /// True 1:1 centered circle bubble.
    Circle,
    /// Apple-style smooth superellipse squircle.
    Squircle,
    /// Smooth ellipse filling the layer bounds.
    Oval,
    /// Crisp 6-sided regular hexagon.
    Hexagon,
    /// 45-degree rotated diamond/rhombus.
    Diamond,
    /// Pill-top arch with flat bottom edge.
    Arch,
    /// Custom alpha/luminance mask loaded from an image file (PNG/JPG/WebP/HEIC).
    CustomImage { path: String },
}

impl LayerMaskShape {
    pub const BUILTIN_PRESETS: &'static [LayerMaskShape] = &[
        LayerMaskShape::Rect,
        LayerMaskShape::Rounded,
        LayerMaskShape::Circle,
        LayerMaskShape::Squircle,
        LayerMaskShape::Oval,
        LayerMaskShape::Hexagon,
        LayerMaskShape::Diamond,
        LayerMaskShape::Arch,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Rect => "Sharp",
            Self::Rounded => "Rounded",
            Self::Circle => "Circle",
            Self::Squircle => "Squircle",
            Self::Oval => "Oval",
            Self::Hexagon => "Hexagon",
            Self::Diamond => "Diamond",
            Self::Arch => "Arch",
            Self::CustomImage { .. } => "Custom PNG",
        }
    }

    pub fn is_square_locked(&self) -> bool {
        matches!(self, Self::Circle | Self::Hexagon | Self::Diamond)
    }

    pub fn next_builtin(&self) -> Self {
        match self {
            Self::Rect => Self::Rounded,
            Self::Rounded => Self::Circle,
            Self::Circle => Self::Squircle,
            Self::Squircle => Self::Oval,
            Self::Oval => Self::Hexagon,
            Self::Hexagon => Self::Diamond,
            Self::Diamond => Self::Arch,
            Self::Arch | Self::CustomImage { .. } => Self::Rect,
        }
    }
}

/// Normalized rectangle and visual styling for one layer on the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerConfig {
    pub source: LayerSource,
    /// Normalized position & size relative to canvas width/height (0.0..1.0).
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub fit: FitMode,
    /// Corner radius in normalized fraction of min(layer_w, layer_h) (0.0..0.5).
    pub corner_radius: f32,
    pub mirror_x: bool,
    pub visible: bool,
    /// Legacy circular bubble flag (kept for JSON compatibility with `mask_shape`).
    #[serde(default)]
    pub is_circle: bool,
    /// Geometric or custom image mask shape applied to this layer.
    #[serde(default)]
    pub mask_shape: LayerMaskShape,
    /// Optional framing border thickness in reference pixels (0.0 = no border, up to 10.0).
    #[serde(default)]
    pub border_width: f32,
    /// Framing border color in RGBA8.
    #[serde(default = "default_border_color")]
    pub border_color: [u8; 4],
    /// Soft drop shadow beneath non-full-bleed overlay layers.
    #[serde(default)]
    pub shadow: bool,
    /// When locked, prevents accidental drag/resize on the canvas.
    #[serde(default)]
    pub locked: bool,
}

fn default_border_color() -> [u8; 4] {
    [255, 255, 255, 220]
}

impl LayerConfig {
    pub fn full_bleed(source: LayerSource, mirror_x: bool) -> Self {
        Self {
            source,
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            fit: FitMode::Cover,
            corner_radius: 0.0,
            mirror_x,
            visible: true,
            is_circle: false,
            mask_shape: LayerMaskShape::Rect,
            border_width: 0.0,
            border_color: default_border_color(),
            shadow: false,
            locked: false,
        }
    }

    pub fn is_full_bleed(&self) -> bool {
        self.x <= 0.005 && self.y <= 0.005 && self.width >= 0.995 && self.height >= 0.995
    }

    /// Resolves the effective mask shape, honoring legacy `is_circle` and `corner_radius` fields.
    pub fn effective_mask_shape(&self) -> LayerMaskShape {
        if self.mask_shape != LayerMaskShape::Rect {
            self.mask_shape.clone()
        } else if self.is_circle {
            LayerMaskShape::Circle
        } else if self.corner_radius > 0.01 {
            LayerMaskShape::Rounded
        } else {
            LayerMaskShape::Rect
        }
    }

    /// Applies a new mask shape and keeps legacy `is_circle` / `corner_radius` fields synchronized.
    pub fn set_mask_shape(&mut self, shape: LayerMaskShape) {
        self.is_circle = matches!(shape, LayerMaskShape::Circle);
        match &shape {
            LayerMaskShape::Rect => self.corner_radius = 0.0,
            LayerMaskShape::Rounded => {
                if self.corner_radius < 0.02 {
                    self.corner_radius = 0.12;
                }
            }
            _ => {}
        }
        self.mask_shape = shape;
    }
}

/// Real-time AI person-segmented camera background mode.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum CameraBackground {
    #[default]
    None,
    /// True transparent cutout removing the background completely behind the segmented person.
    Remove,
    /// Smooth GPU Gaussian blur behind the segmented person (`strength` in 0.0..=1.0).
    Blur { strength: f32 },
    /// Solid color background replacement.
    SolidColor { rgba: [u8; 4], name: String },
    /// Vertical two-stop gradient background replacement.
    Gradient {
        top: [u8; 4],
        bottom: [u8; 4],
        name: String,
    },
    /// Static image file (PNG/JPG/HEIC/WebP).
    Image { path: String },
    /// Looping video file (MP4/MOV/M4V).
    Video { path: String },
}

impl CameraBackground {
    pub const SOLID_SWATCHES: &'static [(&'static str, [u8; 4])] = &[
        ("Slate", [24, 28, 38, 255]),
        ("Studio Blue", [26, 46, 86, 255]),
        ("Warm Sand", [235, 224, 208, 255]),
        ("Violet", [58, 34, 92, 255]),
        ("Chroma Green", [0, 177, 64, 255]),
    ];

    pub const GRADIENT_SWATCHES: &'static [(&'static str, [u8; 4], [u8; 4])] = &[
        ("Indigo Dusk", [34, 42, 92, 255], [16, 18, 32, 255]),
        ("Sunset", [214, 78, 108, 255], [52, 28, 76, 255]),
        ("Ocean", [18, 118, 148, 255], [16, 30, 56, 255]),
        ("Neon Studio", [88, 44, 168, 255], [18, 92, 132, 255]),
        ("Soft Light", [228, 232, 242, 255], [186, 194, 212, 255]),
    ];

    pub const BORDER_SWATCHES: &'static [(&'static str, [u8; 4])] = &[
        ("White", [255, 255, 255, 230]),
        ("Indigo", [120, 132, 255, 245]),
        ("Crimson", [239, 76, 94, 245]),
        ("Gold", [246, 188, 66, 245]),
        ("Mint", [62, 214, 152, 245]),
    ];

    pub fn mode_label(&self) -> &'static str {
        match self {
            Self::None => "Off",
            Self::Remove => "Remove",
            Self::Blur { .. } => "Blur",
            Self::SolidColor { .. } => "Color",
            Self::Gradient { .. } => "Gradient",
            Self::Image { .. } => "Image",
            Self::Video { .. } => "Video",
        }
    }
}

/// Predefined scenario templates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScenarioKind {
    FullScreen,
    WebcamOnly,
    ScreenAndWebcam,
}

impl ScenarioKind {
    pub const DEFAULTS: &'static [ScenarioKind] = &[
        ScenarioKind::FullScreen,
        ScenarioKind::WebcamOnly,
        ScenarioKind::ScreenAndWebcam,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::FullScreen => "full-screen",
            Self::WebcamOnly => "webcam-only",
            Self::ScreenAndWebcam => "screen-and-cam",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::FullScreen => "Full Screen",
            Self::WebcamOnly => "Webcam Only",
            Self::ScreenAndWebcam => "Screen + Cam",
        }
    }

    pub fn subtitle(self, portrait: bool) -> &'static str {
        match self {
            Self::FullScreen => "Display or window only",
            Self::WebcamOnly => "Camera full canvas",
            Self::ScreenAndWebcam => {
                if portrait {
                    "Split top screen + cam"
                } else {
                    "Screen + corner webcam"
                }
            }
        }
    }

    pub fn layers_for_canvas(self, portrait: bool) -> Vec<LayerConfig> {
        match self {
            Self::FullScreen => vec![LayerConfig {
                fit: if portrait { FitMode::Contain } else { FitMode::Cover },
                ..LayerConfig::full_bleed(LayerSource::Screen, false)
            }],
            Self::WebcamOnly => vec![LayerConfig::full_bleed(LayerSource::Camera, true)],
            Self::ScreenAndWebcam => {
                if portrait {
                    vec![
                        LayerConfig {
                            source: LayerSource::Screen,
                            x: 0.0,
                            y: 0.0,
                            width: 1.0,
                            height: 0.52,
                            fit: FitMode::Cover,
                            corner_radius: 0.0,
                            mirror_x: false,
                            visible: true,
                            is_circle: false,
                            mask_shape: LayerMaskShape::Rect,
                            border_width: 0.0,
                            border_color: default_border_color(),
                            shadow: false,
                            locked: false,
                        },
                        LayerConfig {
                            source: LayerSource::Camera,
                            x: 0.0,
                            y: 0.52,
                            width: 1.0,
                            height: 0.48,
                            fit: FitMode::Cover,
                            corner_radius: 0.0,
                            mirror_x: true,
                            visible: true,
                            is_circle: false,
                            mask_shape: LayerMaskShape::Rect,
                            border_width: 0.0,
                            border_color: default_border_color(),
                            shadow: false,
                            locked: false,
                        },
                    ]
                } else {
                    vec![
                        LayerConfig::full_bleed(LayerSource::Screen, false),
                        LayerConfig {
                            source: LayerSource::Camera,
                            x: 0.72,
                            y: 0.64,
                            width: 0.25,
                            height: 0.31,
                            fit: FitMode::Cover,
                            corner_radius: 0.10,
                            mirror_x: true,
                            visible: true,
                            is_circle: false,
                            mask_shape: LayerMaskShape::Rounded,
                            border_width: 2.5,
                            border_color: default_border_color(),
                            shadow: true,
                            locked: false,
                        },
                    ]
                }
            }
        }
    }
}

/// An editable recording scenario with independent portrait and landscape canvas layouts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub builtin: Option<ScenarioKind>,
    pub portrait_layers: Vec<LayerConfig>,
    pub landscape_layers: Vec<LayerConfig>,
}

impl Scene {
    pub fn from_builtin(kind: ScenarioKind) -> Self {
        Self {
            id: kind.id().to_string(),
            name: kind.label().to_string(),
            builtin: Some(kind),
            portrait_layers: kind.layers_for_canvas(true),
            landscape_layers: kind.layers_for_canvas(false),
        }
    }

    pub fn new_custom(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            builtin: None,
            portrait_layers: ScenarioKind::ScreenAndWebcam.layers_for_canvas(true),
            landscape_layers: ScenarioKind::ScreenAndWebcam.layers_for_canvas(false),
        }
    }

    pub fn default_scenes() -> Vec<Self> {
        ScenarioKind::DEFAULTS
            .iter()
            .copied()
            .map(Self::from_builtin)
            .collect()
    }

    pub fn layers(&self, portrait: bool) -> &[LayerConfig] {
        if portrait {
            &self.portrait_layers
        } else {
            &self.landscape_layers
        }
    }

    pub fn layers_mut(&mut self, portrait: bool) -> &mut Vec<LayerConfig> {
        if portrait {
            &mut self.portrait_layers
        } else {
            &mut self.landscape_layers
        }
    }

    pub fn reset_layout(&mut self, portrait: bool) {
        let template = self.builtin.unwrap_or(ScenarioKind::ScreenAndWebcam);
        *self.layers_mut(portrait) = template.layers_for_canvas(portrait);
    }

    pub fn uses_screen(&self, portrait: bool) -> bool {
        self.layers(portrait)
            .iter()
            .any(|l| l.visible && l.source == LayerSource::Screen)
    }

    pub fn uses_camera(&self, portrait: bool) -> bool {
        self.layers(portrait)
            .iter()
            .any(|l| l.visible && l.source == LayerSource::Camera)
    }

    pub fn summary(&self, portrait: bool) -> String {
        if let Some(kind) = self.builtin {
            return kind.subtitle(portrait).to_string();
        }
        let has_s = self.uses_screen(portrait);
        let has_c = self.uses_camera(portrait);
        match (has_s, has_c) {
            (true, true) => "Custom screen + cam".into(),
            (true, false) => "Custom screen layout".into(),
            (false, true) => "Custom camera layout".into(),
            (false, false) => "Empty canvas".into(),
        }
    }
}

/// Interactive canvas snap guides & resize math.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeCorner {
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapGuides {
    pub x: f32,
    pub y: f32,
    /// Normalized vertical snap guide line (0.0..=1.0), if snapped.
    pub vertical: Option<f32>,
    /// Normalized horizontal snap guide line (0.0..=1.0), if snapped.
    pub horizontal: Option<f32>,
}

const SNAP_THRESHOLD: f32 = 0.022;
const MIN_LAYER_FRAC: f32 = 0.10;
const OFF_CANVAS_MARGIN: f32 = 0.85;

/// Moves a layer by `(dx, dy)` in normalized canvas coordinates.
/// Layers can roam freely outside `0.0..1.0` (for off-canvas staging & live slide-in/out effects)
/// while softly snapping to canvas edges (`0.0`, `1.0`), center (`0.5`), and off-edge park lines.
pub fn snap_layer_move(orig: &LayerConfig, dx: f32, dy: f32) -> SnapGuides {
    let min_x = -orig.width - OFF_CANVAS_MARGIN;
    let max_x = 1.0 + OFF_CANVAS_MARGIN;
    let min_y = -orig.height - OFF_CANVAS_MARGIN;
    let max_y = 1.0 + OFF_CANVAS_MARGIN;

    let mut x = (orig.x + dx).clamp(min_x, max_x);
    let mut y = (orig.y + dy).clamp(min_y, max_y);
    let mut vertical = None;
    let mut horizontal = None;

    // Horizontal snap candidates: canvas left (0.0), right (1.0), center (0.5),
    // and just-off-edge park positions (-width, 1.0).
    if x.abs() < SNAP_THRESHOLD {
        x = 0.0;
        vertical = Some(0.0);
    } else if ((x + orig.width) - 1.0).abs() < SNAP_THRESHOLD {
        x = 1.0 - orig.width;
        vertical = Some(1.0);
    } else if ((x + orig.width * 0.5) - 0.5).abs() < SNAP_THRESHOLD {
        x = 0.5 - orig.width * 0.5;
        vertical = Some(0.5);
    } else if (x + orig.width).abs() < SNAP_THRESHOLD {
        x = -orig.width;
        vertical = Some(0.0);
    } else if (x - 1.0).abs() < SNAP_THRESHOLD {
        x = 1.0;
        vertical = Some(1.0);
    }

    // Vertical snap candidates: canvas top (0.0), bottom (1.0), center (0.5),
    // and just-off-edge park positions (-height, 1.0).
    if y.abs() < SNAP_THRESHOLD {
        y = 0.0;
        horizontal = Some(0.0);
    } else if ((y + orig.height) - 1.0).abs() < SNAP_THRESHOLD {
        y = 1.0 - orig.height;
        horizontal = Some(1.0);
    } else if ((y + orig.height * 0.5) - 0.5).abs() < SNAP_THRESHOLD {
        y = 0.5 - orig.height * 0.5;
        horizontal = Some(0.5);
    } else if (y + orig.height).abs() < SNAP_THRESHOLD {
        y = -orig.height;
        horizontal = Some(0.0);
    } else if (y - 1.0).abs() < SNAP_THRESHOLD {
        y = 1.0;
        horizontal = Some(1.0);
    }

    SnapGuides {
        x,
        y,
        vertical,
        horizontal,
    }
}

/// Resizes a layer from one of its four corners in normalized canvas coordinates.
/// Allows overscan/off-canvas bounds (`-1.5..=2.5`) so sources can extend past the frame edge.
pub fn resize_layer_corner(orig: &LayerConfig, corner: ResizeCorner, dx: f32, dy: f32) -> LayerConfig {
    let mut left = orig.x;
    let mut top = orig.y;
    let mut right = orig.x + orig.width;
    let mut bottom = orig.y + orig.height;

    match corner {
        ResizeCorner::NorthWest => {
            left = (orig.x + dx).clamp(-1.5, right - MIN_LAYER_FRAC);
            top = (orig.y + dy).clamp(-1.5, bottom - MIN_LAYER_FRAC);
        }
        ResizeCorner::NorthEast => {
            right = (orig.x + orig.width + dx).clamp(left + MIN_LAYER_FRAC, 2.5);
            top = (orig.y + dy).clamp(-1.5, bottom - MIN_LAYER_FRAC);
        }
        ResizeCorner::SouthWest => {
            left = (orig.x + dx).clamp(-1.5, right - MIN_LAYER_FRAC);
            bottom = (orig.y + orig.height + dy).clamp(top + MIN_LAYER_FRAC, 2.5);
        }
        ResizeCorner::SouthEast => {
            right = (orig.x + orig.width + dx).clamp(left + MIN_LAYER_FRAC, 2.5);
            bottom = (orig.y + orig.height + dy).clamp(top + MIN_LAYER_FRAC, 2.5);
        }
    }

    // Subtle edge snapping during resize near 0.0 and 1.0 (only when close, never trapping off-canvas)
    if left.abs() < SNAP_THRESHOLD {
        left = 0.0;
    }
    if (1.0 - right).abs() < SNAP_THRESHOLD {
        right = 1.0;
    }
    if top.abs() < SNAP_THRESHOLD {
        top = 0.0;
    }
    if (1.0 - bottom).abs() < SNAP_THRESHOLD {
        bottom = 1.0;
    }

    LayerConfig {
        x: left,
        y: top,
        width: (right - left).max(MIN_LAYER_FRAC),
        height: (bottom - top).max(MIN_LAYER_FRAC),
        ..orig.clone()
    }
}

/// Global background hotkey bindings (stored as Rune accelerator strings, e.g. `"cmd+shift+r"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyConfig {
    pub record_toggle: String,
    pub pause_toggle: String,
    pub mute_mic: String,
    pub next_scene: String,
    pub scene_1: String,
    pub scene_2: String,
    pub scene_3: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            record_toggle: "cmd+shift+r".into(),
            pause_toggle: "cmd+shift+p".into(),
            mute_mic: "cmd+shift+m".into(),
            next_scene: "cmd+shift+s".into(),
            scene_1: "cmd+shift+1".into(),
            scene_2: "cmd+shift+2".into(),
            scene_3: "cmd+shift+3".into(),
        }
    }
}

/// Formats an accelerator like `"cmd+shift+r"` as `"⌘⇧R"` for badges and labels.
pub fn format_hotkey_display(accel: &str) -> String {
    let mut out = String::new();
    for part in accel.split('+') {
        match part.trim().to_ascii_lowercase().as_str() {
            "cmd" | "super" | "meta" => out.push('⌘'),
            "shift" => out.push('⇧'),
            "alt" | "opt" | "option" => out.push('⌥'),
            "ctrl" | "control" => out.push('⌃'),
            other => out.push_str(&other.to_ascii_uppercase()),
        }
    }
    out
}

/// Persisted user studio preferences, custom scenarios, camera effects, and hotkeys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudioPreferences {
    pub scenes: Vec<Scene>,
    pub active_scene_id: String,
    pub hotkeys: HotkeyConfig,
    pub countdown_enabled: bool,
    pub floating_pill_enabled: bool,
    #[serde(default)]
    pub camera_background: CameraBackground,
    #[serde(default)]
    pub separate_audio_tracks: bool,
    #[serde(default)]
    pub dock_collapsed: bool,
    #[serde(default)]
    pub on_screen_guides_enabled: bool,
}

impl Default for StudioPreferences {
    fn default() -> Self {
        Self {
            scenes: Scene::default_scenes(),
            active_scene_id: ScenarioKind::ScreenAndWebcam.id().to_string(),
            hotkeys: HotkeyConfig::default(),
            countdown_enabled: true,
            floating_pill_enabled: true,
            camera_background: CameraBackground::None,
            separate_audio_tracks: false,
            dock_collapsed: false,
            on_screen_guides_enabled: false,
        }
    }
}

impl StudioPreferences {
    pub fn default_path() -> PathBuf {
        if let Ok(home) = std::env::var("HOME") {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Recordit")
                .join("studio.json")
        } else {
            PathBuf::from("studio.json")
        }
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(mut prefs) = serde_json::from_str::<Self>(&raw) else {
            return Self::default();
        };
        if prefs.scenes.is_empty() {
            prefs.scenes = Scene::default_scenes();
        }
        prefs
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }
}

/// Kind of audio channel in the studio mixer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioChannelKind {
    Microphone,
    SystemAudio,
    AppAudio,
    PhoneMic,
}

/// State of a single audio channel in the mixer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioChannel {
    pub id: String,
    pub label: String,
    pub kind: AudioChannelKind,
    /// Linear volume gain: 0.0 = silence, 1.0 = 100%, up to 1.5 = +3.5 dB boost.
    pub volume: f32,
    pub muted: bool,
    /// Live smoothed peak/RMS meter in 0.0..=1.0.
    #[serde(skip)]
    pub level: f32,
}

impl AudioChannel {
    pub fn new(id: impl Into<String>, label: impl Into<String>, kind: AudioChannelKind) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind,
            volume: 1.0,
            muted: false,
            level: 0.0,
        }
    }

    pub fn effective_gain(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume.clamp(0.0, 1.5) }
    }
}

/// Resolves the default `~/Movies/Recordit` directory and generates a timestamped MP4 filename.
pub fn default_output_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join("Movies").join("Recordit")
    } else {
        PathBuf::from("recordings")
    }
}

pub fn generate_recording_path(output_dir: &Path, preset: PresetKind) -> PathBuf {
    let ts = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    output_dir.join(format!("{ts}_{}.mp4", preset.file_slug()))
}

/// Format elapsed seconds as `MM:SS` or `HH:MM:SS`.
pub fn format_duration(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Formats a byte count cleanly for status bar disk readouts (`0 KB`, `14.2 MB`, `1.24 GB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.0} KB", (b / KB).max(0.0))
    }
}

/// Formats a linear audio gain (`0.0..=1.5`) as studio decibels (`+0.0 dB`, `-6.0 dB`, `-∞ dB`).
pub fn format_gain_db(gain: f32, muted: bool) -> String {
    if muted || gain <= 0.001 {
        return "-∞ dB".into();
    }
    let db = 20.0 * gain.log10();
    if db >= -0.05 && db <= 0.05 {
        "+0.0 dB".into()
    } else if db > 0.0 {
        format!("+{db:.1} dB")
    } else {
        format!("{db:.1} dB")
    }
}

/// Live system & recording telemetry displayed in the bottom status bar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SystemTelemetry {
    pub cpu_percent: f32,
    pub gpu_percent: Option<u32>,
    pub ram_mb: u64,
    pub recording_bytes: u64,
}

/// Normalized rectangle (`0.0..=1.0`) on a physical monitor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Projected recording area and platform safe area on the physical monitor being recorded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorGuidesGeometry {
    /// Total portion of the physical monitor captured into the recorded video.
    pub recording_area: NormRect,
    /// Inner platform safe area projected onto the physical monitor (if any overlaps the screen layer).
    pub safe_area: Option<NormRect>,
}

/// Projects the active canvas + screen layer + platform safe zone back onto the physical monitor
/// (`disp_w × disp_h`), accounting for `ScreenTarget::Region` crops, `FitMode::Cover/Contain`,
/// and split-screen layouts (e.g., 9:16 Reels `Screen + Cam`).
pub fn compute_monitor_guides(
    disp_w: f32,
    disp_h: f32,
    screen_region: NormRect,
    canvas_w: u32,
    canvas_h: u32,
    screen_layer: Option<&LayerConfig>,
    safe_zone: Option<SafeZoneMargins>,
) -> MonitorGuidesGeometry {
    let default_layer = LayerConfig::full_bleed(LayerSource::Screen, false);
    let layer = screen_layer.unwrap_or(&default_layer);

    let cw = canvas_w.max(2) as f32;
    let ch = canvas_h.max(2) as f32;
    let dw = disp_w.max(1.0);
    let dh = disp_h.max(1.0);

    // Visible intersection of the screen layer with the canvas [0..1, 0..1].
    let vx0 = layer.x.clamp(0.0, 1.0);
    let vy0 = layer.y.clamp(0.0, 1.0);
    let vx1 = (layer.x + layer.width).clamp(0.0, 1.0);
    let vy1 = (layer.y + layer.height).clamp(0.0, 1.0);
    if vx1 <= vx0 + 1e-4 || vy1 <= vy0 + 1e-4 || layer.width <= 1e-4 || layer.height <= 1e-4 {
        return MonitorGuidesGeometry {
            recording_area: screen_region,
            safe_area: None,
        };
    }

    let src_aspect = (screen_region.width * dw) / (screen_region.height * dh).max(1.0);
    let dst_aspect = (layer.width * cw) / (layer.height * ch).max(1.0);

    let (u_scale, v_scale, u_off, v_off) = match layer.fit {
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

    let map_canvas_rect_to_display = |cx0: f32, cy0: f32, cx1: f32, cy1: f32| -> Option<NormRect> {
        if cx1 <= cx0 + 1e-4 || cy1 <= cy0 + 1e-4 {
            return None;
        }
        let lu0 = (cx0 - layer.x) / layer.width;
        let lu1 = (cx1 - layer.x) / layer.width;
        let lv0 = (cy0 - layer.y) / layer.height;
        let lv1 = (cy1 - layer.y) / layer.height;

        let su0 = (lu0 * u_scale + u_off).clamp(0.0, 1.0);
        let su1 = (lu1 * u_scale + u_off).clamp(0.0, 1.0);
        let sv0 = (lv0 * v_scale + v_off).clamp(0.0, 1.0);
        let sv1 = (lv1 * v_scale + v_off).clamp(0.0, 1.0);
        if su1 <= su0 + 1e-4 || sv1 <= sv0 + 1e-4 {
            return None;
        }
        Some(NormRect {
            x: (screen_region.x + su0 * screen_region.width).clamp(0.0, 1.0),
            y: (screen_region.y + sv0 * screen_region.height).clamp(0.0, 1.0),
            width: ((su1 - su0) * screen_region.width).clamp(0.0, 1.0),
            height: ((sv1 - sv0) * screen_region.height).clamp(0.0, 1.0),
        })
    };

    let recording_area = map_canvas_rect_to_display(vx0, vy0, vx1, vy1).unwrap_or(screen_region);

    let safe_area = safe_zone.and_then(|sz| {
        let sx0 = vx0.max(sz.left);
        let sy0 = vy0.max(sz.top);
        let sx1 = vx1.min(1.0 - sz.right);
        let sy1 = vy1.min(1.0 - sz.bottom);
        map_canvas_rect_to_display(sx0, sy0, sx1, sy1)
    });

    MonitorGuidesGeometry {
        recording_area,
        safe_area,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_produce_even_dimensions() {
        for &preset in PresetKind::ALL {
            for tier in [ResolutionTier::Hd1080, ResolutionTier::Uhd4k] {
                let (w, h) = preset.dimensions(tier, (1081, 1351));
                assert_eq!(w % 2, 0, "{preset:?} width {w} must be even");
                assert_eq!(h % 2, 0, "{preset:?} height {h} must be even");
                assert!(w >= 320 && h >= 320);
            }
        }
    }

    #[test]
    fn vertical_presets_have_safe_zones_and_portrait_flag() {
        for preset in [
            PresetKind::InstagramReels,
            PresetKind::TikTok,
            PresetKind::YouTubeShorts,
        ] {
            assert!(preset.is_portrait((1080, 1920)));
            assert!(preset.safe_zone().is_some());
            assert_eq!(preset.dimensions(ResolutionTier::Hd1080, (0, 0)), (1080, 1920));
        }
    }

    #[test]
    fn orientation_swaps_dimensions_for_90_and_270() {
        assert_eq!(VideoOrientation::Deg0.effective_dimensions(1920, 1080), (1920, 1080));
        assert_eq!(VideoOrientation::Deg90.effective_dimensions(1920, 1080), (1080, 1920));
        assert!(VideoOrientation::Deg90.is_portrait(1920, 1080));
        assert!(VideoOrientation::Deg270.is_portrait(1920, 1080));
        assert!(!VideoOrientation::Deg180.is_portrait(1920, 1080));
    }

    #[test]
    fn snap_layer_move_snaps_to_center_and_edges() {
        let layer = LayerConfig {
            source: LayerSource::Camera,
            x: 0.30,
            y: 0.30,
            width: 0.40,
            height: 0.40,
            fit: FitMode::Cover,
            corner_radius: 0.08,
            mirror_x: true,
            visible: true,
            is_circle: false,
            mask_shape: LayerMaskShape::Rounded,
            border_width: 0.0,
            border_color: default_border_color(),
            shadow: false,
            locked: false,
        };
        let snapped = snap_layer_move(&layer, 0.005, -0.29);
        assert_eq!(snapped.x, 0.30);
        assert_eq!(snapped.vertical, Some(0.5));
        assert_eq!(snapped.y, 0.0);
        assert_eq!(snapped.horizontal, Some(0.0));
    }

    #[test]
    fn resize_layer_corner_enforces_minimum_bounds() {
        let layer = LayerConfig {
            source: LayerSource::Camera,
            x: 0.50,
            y: 0.50,
            width: 0.30,
            height: 0.30,
            fit: FitMode::Cover,
            corner_radius: 0.0,
            mirror_x: true,
            visible: true,
            is_circle: false,
            mask_shape: LayerMaskShape::Rect,
            border_width: 0.0,
            border_color: default_border_color(),
            shadow: false,
            locked: false,
        };
        let shrunk = resize_layer_corner(&layer, ResizeCorner::SouthEast, -0.50, -0.50);
        assert!(shrunk.width >= MIN_LAYER_FRAC - 1e-4);
        assert!(shrunk.height >= MIN_LAYER_FRAC - 1e-4);
    }

    #[test]
    fn hotkey_display_formats_mac_glyphs() {
        assert_eq!(format_hotkey_display("cmd+shift+r"), "⌘⇧R");
        assert_eq!(format_hotkey_display("ctrl+alt+1"), "⌃⌥1");
    }

    #[test]
    fn preferences_roundtrip_via_json() {
        let path = PathBuf::from("/tmp/recordit_prefs_test.json");
        let mut prefs = StudioPreferences::default();
        prefs.scenes.push(Scene::new_custom("custom-1", "Podcast Split"));
        prefs.save_to(&path).expect("save prefs");
        let loaded = StudioPreferences::load_from(&path);
        assert_eq!(loaded.scenes.len(), 4);
        assert_eq!(loaded.scenes[3].name, "Podcast Split");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn audio_channel_respects_mute_and_clamps_gain() {
        let mut ch = AudioChannel::new("mic", "Microphone", AudioChannelKind::Microphone);
        ch.volume = 2.0;
        assert_eq!(ch.effective_gain(), 1.5);
        ch.muted = true;
        assert_eq!(ch.effective_gain(), 0.0);
    }

    #[test]
    fn duration_formatting_works() {
        assert_eq!(format_duration(0), "00:00");
        assert_eq!(format_duration(65), "01:05");
        assert_eq!(format_duration(3661), "01:01:01");
    }

    #[test]
    fn bytes_and_db_formatting_work() {
        assert_eq!(format_bytes(512_000), "500 KB");
        assert_eq!(format_bytes(15 * 1024 * 1024), "15.0 MB");
        assert_eq!(format_gain_db(1.0, false), "+0.0 dB");
        assert_eq!(format_gain_db(1.0, true), "-∞ dB");
        assert!(format_gain_db(0.5, false).starts_with('-'));
    }

    #[test]
    fn monitor_guides_project_vertical_reels_onto_widescreen_display() {
        let full = NormRect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let layer = LayerConfig::full_bleed(LayerSource::Screen, false);
        let g = compute_monitor_guides(
            1920.0,
            1080.0,
            full,
            1080,
            1920,
            Some(&layer),
            PresetKind::InstagramReels.safe_zone(),
        );
        // 9:16 inside 16:9 has width = (9/16)/(16/9) = 81/256 ≈ 0.3164, centered horizontally.
        assert!((g.recording_area.width - (81.0 / 256.0)).abs() < 0.01);
        assert!((g.recording_area.x - (1.0 - 81.0 / 256.0) * 0.5).abs() < 0.01);
        assert!((g.recording_area.height - 1.0).abs() < 0.01);
        let safe = g.safe_area.expect("reels safe area projected");
        assert!(safe.x > g.recording_area.x);
        assert!(safe.y > g.recording_area.y);
        assert!(safe.x + safe.width < g.recording_area.x + g.recording_area.width);
        assert!(safe.y + safe.height < g.recording_area.y + g.recording_area.height);
    }
}
