//! Fullscreen, 100% click-through, capture-excluded in-screen monitor guides overlay.
//!
//! Renders directly on whichever physical monitor is being captured (`DisplayTarget::Native`),
//! showing both the **Total Recording Area** (outer violet/red frame) and the **Platform Safe Area**
//! (inner emerald frame) while you work or record. Guaranteed never to appear in the final MP4 via
//! both `exclude_from_capture: true` (`NSWindowSharingNone`) and Recordit's `SCContentFilter` PID exclusion.

use recordit_core::{
    LayerConfig, NormRect, PresetKind, SafeZoneMargins, compute_monitor_guides,
};
use rune::{
    Color, Cx, DisplayTarget, El, NativeDisplayId, OverlayHandle, OverlayInput, OverlayLevel,
    OverlayOptions, OverlayPlacement, OverlaySpec, TextStyle, el, oklch, oklcha, row, text,
};

/// Live state for the fullscreen in-screen monitor guides overlay.
#[derive(Clone)]
pub struct ScreenGuidesState {
    pub is_recording: bool,
    pub is_paused: bool,
    pub countdown_secs: Option<u8>,
    pub preset: PresetKind,
    pub canvas_w: u32,
    pub canvas_h: u32,
    pub screen_region: NormRect,
    pub screen_layer: Option<LayerConfig>,
    pub safe_zone: Option<SafeZoneMargins>,
}

impl Default for ScreenGuidesState {
    fn default() -> Self {
        Self {
            is_recording: false,
            is_paused: false,
            countdown_secs: None,
            preset: PresetKind::InstagramReels,
            canvas_w: 1080,
            canvas_h: 1920,
            screen_region: NormRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            screen_layer: None,
            safe_zone: PresetKind::InstagramReels.safe_zone(),
        }
    }
}

/// Draws 4 crisp L-shaped viewfinder corner brackets around `(x, y, w, h)`.
fn corner_brackets(x: f32, y: f32, w: f32, h: f32, arm: f32, thick: f32, col: Color) -> El {
    let a = arm.min(w * 0.35).min(h * 0.35).max(6.0);
    el().absolute(x, y)
        .w(w)
        .h(h)
        // Top-left
        .child(el().absolute(0.0, 0.0).w(a).h(thick).fill(col))
        .child(el().absolute(0.0, 0.0).w(thick).h(a).fill(col))
        // Top-right
        .child(el().absolute(w - a, 0.0).w(a).h(thick).fill(col))
        .child(el().absolute(w - thick, 0.0).w(thick).h(a).fill(col))
        // Bottom-left
        .child(el().absolute(0.0, h - thick).w(a).h(thick).fill(col))
        .child(el().absolute(0.0, h - a).w(thick).h(a).fill(col))
        // Bottom-right
        .child(el().absolute(w - a, h - thick).w(a).h(thick).fill(col))
        .child(el().absolute(w - thick, h - a).w(thick).h(a).fill(col))
}

/// Renders the projected Total Recording Area + Platform Safe Area inside a `disp_w × disp_h` viewport.
/// Shared by the live fullscreen macOS overlay and our headless visual verification scene.
pub fn render_monitor_guides_frame(s: &ScreenGuidesState, disp_w: f32, disp_h: f32) -> El {
    let w = disp_w.max(320.0);
    let h = disp_h.max(240.0);

    let geom = compute_monitor_guides(
        w,
        h,
        s.screen_region,
        s.canvas_w,
        s.canvas_h,
        s.screen_layer.as_ref(),
        s.safe_zone,
    );

    let rec = geom.recording_area;
    let rx = (rec.x * w).round();
    let ry = (rec.y * h).round();
    let rw = (rec.width * w).round().max(16.0);
    let rh = (rec.height * h).round().max(16.0);

    let (rec_accent, rec_border) = if s.is_recording && !s.is_paused {
        (oklch(0.62, 0.24, 25.0), oklcha(0.62, 0.24, 25.0, 0.88))
    } else if s.is_paused || s.countdown_secs.is_some() {
        (oklch(0.79, 0.17, 75.0), oklcha(0.79, 0.17, 75.0, 0.88))
    } else {
        (oklch(0.66, 0.21, 285.0), oklcha(0.66, 0.21, 285.0, 0.88))
    };
    let safe_accent = oklch(0.78, 0.17, 155.0);
    let safe_border = oklcha(0.78, 0.17, 155.0, 0.85);
    let outside_scrim = oklcha(0.03, 0.01, 270.0, 0.24);
    let unsafe_band_tint = oklcha(0.04, 0.01, 270.0, 0.11);
    let pill_bg = oklcha(0.10, 0.012, 270.0, 0.82);

    let mut root = el().key("monitor-guides-root").w(w).h(h);

    // 1. Subtle dim scrim outside the Total Recording Area when cropped smaller than the full display.
    if ry > 2.0 {
        root = root.child(el().absolute(0.0, 0.0).w(w).h(ry).fill(outside_scrim));
    }
    let bot_out = (h - (ry + rh)).max(0.0);
    if bot_out > 2.0 {
        root = root.child(el().absolute(0.0, ry + rh).w(w).h(bot_out).fill(outside_scrim));
    }
    if rx > 2.0 {
        root = root.child(el().absolute(0.0, ry).w(rx).h(rh).fill(outside_scrim));
    }
    let right_out = (w - (rx + rw)).max(0.0);
    if right_out > 2.0 {
        root = root.child(el().absolute(rx + rw, ry).w(right_out).h(rh).fill(outside_scrim));
    }

    // 2. Inner Platform Safe Area (subtle tint in blocked UI margin bands + crisp emerald frame).
    if let Some(safe) = geom.safe_area {
        let sx = (safe.x * w).round();
        let sy = (safe.y * h).round();
        let sw = (safe.width * w).round().max(12.0);
        let sh = (safe.height * h).round().max(12.0);

        let top_band = (sy - ry).max(0.0);
        let bot_band = ((ry + rh) - (sy + sh)).max(0.0);
        let left_band = (sx - rx).max(0.0);
        let right_band = ((rx + rw) - (sx + sw)).max(0.0);

        if top_band > 1.0 {
            root = root.child(el().absolute(rx, ry).w(rw).h(top_band).fill(unsafe_band_tint));
        }
        if bot_band > 1.0 {
            root = root.child(
                el().absolute(rx, sy + sh)
                    .w(rw)
                    .h(bot_band)
                    .fill(unsafe_band_tint),
            );
        }
        if left_band > 1.0 {
            root = root.child(el().absolute(rx, sy).w(left_band).h(sh).fill(unsafe_band_tint));
        }
        if right_band > 1.0 {
            root = root.child(
                el().absolute(sx + sw, sy)
                    .w(right_band)
                    .h(sh)
                    .fill(unsafe_band_tint),
            );
        }

        // Crisp emerald Safe Area frame & corner brackets
        root = root
            .child(
                el().key("guide-safe-frame")
                    .absolute(sx, sy)
                    .w(sw)
                    .h(sh)
                    .border(1.5, safe_border),
            )
            .child(corner_brackets(sx, sy, sw, sh, 16.0, 2.5, safe_accent));

        // Compact "SAFE AREA" badge tucked neatly at top-right inside the safe frame
        let safe_badge_w = 104.0f32;
        if sw > safe_badge_w + 16.0 && sh > 44.0 {
            root = root.child(
                row()
                    .key("guide-safe-badge")
                    .absolute((sx + sw - safe_badge_w - 8.0).max(sx + 6.0), sy + 8.0)
                    .px(8.0)
                    .py(3.5)
                    .gap(5.0)
                    .items_center()
                    .radius(6.0)
                    .fill(pill_bg)
                    .border(1.0, safe_border)
                    .child(el().size(6.0, 6.0).radius(3.0).fill(safe_accent))
                    .child(
                        text("SAFE AREA")
                            .font(TextStyle::new(10.0, 700.0))
                            .color(Color::WHITE),
                    ),
            );
        }
    }

    // 3. Outer Total Recording Area frame, corner brackets, and compact live label chip.
    root = root
        .child(
            el().key("guide-rec-frame")
                .absolute(rx, ry)
                .w(rw)
                .h(rh)
                .border(2.0, rec_border),
        )
        .child(corner_brackets(rx, ry, rw, rh, 22.0, 3.0, rec_accent));

    // Keep the top-left badge clear of the macOS menu bar when recording area reaches y = 0.
    let badge_y = if ry < 32.0 { 36.0 } else { ry + 10.0 };
    let badge_label = if s.is_recording && !s.is_paused {
        format!("REC AREA · {} {}", s.preset.label(), s.preset.ratio_badge())
    } else if s.is_paused {
        format!("PAUSED · {} {}", s.preset.label(), s.preset.ratio_badge())
    } else {
        format!(
            "RECORDING AREA · {} {}",
            s.preset.label(),
            s.preset.ratio_badge()
        )
    };

    root = root.child(
        row()
            .key("guide-rec-badge")
            .absolute(rx + 10.0, badge_y)
            .px(9.0)
            .py(4.0)
            .gap(6.0)
            .items_center()
            .radius(6.0)
            .fill(pill_bg)
            .border(1.0, rec_border)
            .child(el().size(7.0, 7.0).radius(3.5).fill(rec_accent))
            .child(
                text(badge_label)
                    .font(TextStyle::new(10.5, 700.0))
                    .color(Color::WHITE),
            )
            .child(
                text("· not recorded")
                    .font(TextStyle::new(10.0, 500.0))
                    .color(oklcha(1.0, 0.0, 0.0, 0.58)),
            ),
    );

    root
}

fn guides_overlay_view(s: &ScreenGuidesState, cx: &mut Cx<ScreenGuidesState>) -> El {
    let (disp_w, disp_h) = cx.window_size();
    render_monitor_guides_frame(s, disp_w, disp_h)
}

/// Builds the fullscreen, 100% click-through, capture-excluded monitor guides overlay.
pub fn build_guides_overlay() -> (OverlaySpec<ScreenGuidesState>, ScreenGuidesState) {
    let spec = OverlaySpec::new("Recordit In-Screen Guides", (1440.0, 900.0), guides_overlay_view)
        .options(OverlayOptions {
            display: DisplayTarget::Primary,
            placement: Some(OverlayPlacement::FullScreen),
            level: OverlayLevel::AboveOverlays,
            input: OverlayInput::None,
            exclude_from_capture: true,
            ..Default::default()
        });
    (spec, ScreenGuidesState::default())
}

/// Syncs the fullscreen in-screen monitor guides overlay with the active display, canvas, and toggle state.
#[allow(clippy::too_many_arguments)]
pub fn sync_guides_overlay(
    guides: &OverlayHandle<ScreenGuidesState>,
    enabled: bool,
    display_id: Option<u32>,
    next_state: ScreenGuidesState,
    last_display: &mut Option<Option<u32>>,
) {
    let should_show = enabled && (next_state.is_recording || next_state.countdown_secs.is_some());
    let target = match display_id {
        Some(id) => DisplayTarget::Native(NativeDisplayId::MacOS(id)),
        None => DisplayTarget::Primary,
    };
    if *last_display != Some(display_id) {
        guides.set_display(target);
        *last_display = Some(display_id);
    }

    guides.update(move |st, _| {
        *st = next_state;
    });

    if should_show {
        guides.show();
    } else {
        guides.hide();
    }
}
