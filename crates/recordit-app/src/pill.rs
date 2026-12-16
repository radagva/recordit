//! Dynamic MacBook Notch Extension recording toolbar (flush at top edge, excluded from screen capture)
//! and macOS menu-bar Tray (`NSStatusItem`) with classic camera lens icon & glowing red recording dot.

use recordit_core::format_duration;
use rune::{
    Align, AppHandle, Color, Curve, Cx, DisplayTarget, Easing, El, OverlayHandle, OverlayInput,
    OverlayLevel, OverlayOptions, OverlayPlacement, OverlaySpec, Pixels, ScreenEdge, SurfaceFit,
    TextStyle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx, col, el, oklch, oklcha, row,
    spacer, text,
};

use crate::StudioState;

/// State owned by the Dynamic MacBook Notch recording extension (`NSPanel` on macOS).
pub struct PillState {
    pub is_recording: bool,
    pub is_paused: bool,
    pub countdown_secs: Option<u8>,
    pub elapsed_secs: u64,
    pub active_scene_id: String,
    pub scenes: Vec<(String, String)>,
    pub mic_muted: bool,
    pub mic_level: f32,
    pub bg_mode_label: String,
    pub guides_enabled: bool,
    pub expanded: bool,
    pub pinned: bool,
    pub lens_icon: Pixels,
    pub ear_left: Pixels,
    pub ear_right: Pixels,
    pub main_app: AppHandle<StudioState>,
}

/// Generates a crisp 28×28 (2x Retina 14pt) pitch-black concave MacBook notch ear fillet.
/// When `left == true`, the top-right corner of the 14×14 square joins the notch wall and curves
/// smoothly up to the top display bezel at the left edge.
fn build_notch_ear(left: bool) -> Pixels {
    let size = 28usize;
    let r = size as f32;
    let mut rgba = vec![0u8; size * size * 4];
    // Circle center sits at the bottom-left (for left ear) or bottom-right (for right ear).
    let cx = if left { 0.0 } else { r };
    let cy = r;
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dist = (fx - cx).hypot(fy - cy);
            // Pixels OUTSIDE the fillet circle are solid pitch-black #000000; inside are transparent.
            let alpha = (dist - r + 0.5).clamp(0.0, 1.0);
            let idx = (y * size + x) * 4;
            rgba[idx] = 0;
            rgba[idx + 1] = 0;
            rgba[idx + 2] = 0;
            rgba[idx + 3] = (alpha * 255.0) as u8;
        }
    }
    let px = Pixels::new();
    px.set(size as u32, size as u32, rgba);
    px
}

/// Live 5-bar equalizer waveform reacting to microphone input level.
fn live_waveform_bars(mic_level: f32, muted: bool, paused: bool) -> El {
    let weights: [f32; 5] = [0.48, 0.86, 1.0, 0.74, 0.42];
    let col_active = if muted {
        oklch(0.60, 0.22, 25.0)
    } else if paused {
        oklch(0.78, 0.16, 75.0)
    } else {
        oklch(0.68, 0.21, 285.0)
    };
    let mut bars = row().gap(2.5).items_center().h(16.0);
    for (i, w) in weights.iter().enumerate() {
        let h = if muted {
            3.0
        } else {
            let active = (mic_level * 1.45 * w).clamp(0.0, 1.0);
            (3.5 + active * 12.5).clamp(3.5, 16.0)
        };
        bars = bars.child(
            el().key(format!("notch-wf-{i}"))
                .w(2.5)
                .h(h)
                .radius(1.25)
                .fill(col_active),
        );
    }
    bars
}

/// Glowing crimson/amber REC indicator dot with soft ambient bloom.
fn glowing_tally_dot(is_paused: bool, is_countdown: bool) -> El {
    let (core, glow) = if is_paused || is_countdown {
        (oklch(0.80, 0.17, 75.0), oklcha(0.80, 0.17, 75.0, 0.34))
    } else {
        (oklch(0.62, 0.25, 25.0), oklcha(0.62, 0.25, 25.0, 0.38))
    };
    el().size(15.0, 15.0)
        .radius(7.5)
        .fill(glow)
        .center()
        .child(el().size(8.0, 8.0).radius(4.0).fill(core))
}

/// Renders the Dynamic MacBook Notch shell (shared by the real macOS overlay and demo preview).
pub fn render_notch_shell(
    is_recording: bool,
    is_paused: bool,
    countdown_secs: Option<u8>,
    elapsed_secs: u64,
    active_scene_id: &str,
    scenes: &[(String, String)],
    mic_muted: bool,
    mic_level: f32,
    bg_mode_label: &str,
    guides_enabled: bool,
    expanded: bool,
    pinned: bool,
    lens_icon: &Pixels,
    ear_left: &Pixels,
    ear_right: &Pixels,
    interactive_app: Option<AppHandle<StudioState>>,
) -> El {
    let is_open = expanded || pinned || countdown_secs.is_some();
    let body_w: f32 = if is_open { 520.0 } else { 386.0 };
    let body_h: f32 = if is_open { 134.0 } else { 36.0 };
    let bottom_r: f32 = if is_open { 24.0 } else { 15.0 };
    let ear_sz: f32 = 14.0;

    let pitch_black = Color::BLACK;
    let card_bg = oklcha(1.0, 0.0, 0.0, 0.08);
    let card_hover = oklcha(1.0, 0.0, 0.0, 0.14);
    let border_subtle = oklcha(1.0, 0.0, 0.0, 0.10);
    let violet = oklch(0.64, 0.21, 285.0);
    let violet_bg = oklcha(0.64, 0.21, 285.0, 0.26);
    let red = oklch(0.60, 0.24, 25.0);
    let red_soft = oklcha(0.60, 0.24, 25.0, 0.26);
    let amber = oklch(0.79, 0.16, 75.0);
    let text_hi = oklch(0.97, 0.004, 270.0);
    let text_muted = oklch(0.70, 0.01, 270.0);

    let time_str = if let Some(cd) = countdown_secs {
        format!("0{cd}s")
    } else {
        format_duration(elapsed_secs)
    };

    // Top notch row straddling the physical MacBook camera notch (~188px center bridge).
    let left_wing = if is_open {
        row()
            .gap(7.0)
            .items_center()
            .child(
                el().key("notch-lens-icon")
                    .size(20.0, 20.0)
                    .radius(5.0)
                    .clip_rounded(5.0)
                    .pixels_fit(lens_icon, SurfaceFit::Fit),
            )
            .child(
                text(if countdown_secs.is_some() {
                    "GET READY"
                } else if is_paused {
                    "PAUSED"
                } else {
                    "REC"
                })
                .font(TextStyle::new(10.0, 800.0))
                .color(if is_paused || countdown_secs.is_some() {
                    amber
                } else {
                    red
                }),
            )
            .child(
                text(time_str.clone())
                    .font(TextStyle::new(12.5, 700.0))
                    .color(text_hi),
            )
    } else {
        row()
            .gap(5.0)
            .items_center()
            .child(glowing_tally_dot(is_paused, countdown_secs.is_some()))
            .child(
                text(time_str.clone())
                    .font(TextStyle::new(12.0, 700.0))
                    .color(if is_paused || countdown_secs.is_some() {
                        amber
                    } else {
                        text_hi
                    }),
            )
    };

    let right_wing = if is_open {
        let mut rw = row()
            .gap(7.0)
            .items_center()
            .child(live_waveform_bars(mic_level, mic_muted, is_paused));

        if let Some(app_open) = interactive_app.clone() {
            rw = rw
                .child(
                    el().key("notch-pin")
                        .role("button")
                        .label(if pinned { "Unpin notch drawer" } else { "Pin notch drawer" })
                        .px(6.0)
                        .py(3.0)
                        .radius(7.0)
                        .fill(if pinned { violet_bg } else { card_bg })
                        .border(1.0, if pinned { violet } else { border_subtle })
                        .on_press(|st: &mut PillState| {
                            st.pinned = !st.pinned;
                        })
                        .child(
                            text(if pinned { "Pinned" } else { "Pin" })
                                .font(TextStyle::new(10.0, 600.0))
                                .color(if pinned { text_hi } else { text_muted }),
                        ),
                )
                .child(
                    el().key("notch-open-studio")
                        .role("button")
                        .label("Open Recordit Studio")
                        .px(7.0)
                        .py(3.0)
                        .radius(7.0)
                        .fill(card_bg)
                        .hover(card_hover)
                        .on_press(move |_st: &mut PillState| {
                            app_open.open();
                        })
                        .child(
                            text("Studio ↗")
                                .font(TextStyle::new(10.0, 600.0))
                                .color(text_hi),
                        ),
                );
        } else {
            rw = rw
                .child(
                    el().px(6.0)
                        .py(3.0)
                        .radius(7.0)
                        .fill(card_bg)
                        .child(
                            text("Pin")
                                .font(TextStyle::new(10.0, 600.0))
                                .color(text_muted),
                        ),
                )
                .child(
                    el().px(7.0)
                        .py(3.0)
                        .radius(7.0)
                        .fill(card_bg)
                        .child(
                            text("Studio ↗")
                                .font(TextStyle::new(10.0, 600.0))
                                .color(text_hi),
                        ),
                );
        }
        rw
    } else {
        row()
            .gap(6.0)
            .items_center()
            .child(live_waveform_bars(mic_level, mic_muted, is_paused))
            .child(
                text("▾")
                    .font(TextStyle::new(10.0, 600.0))
                    .color(text_muted),
            )
    };

    let top_notch_row = row()
        .w_full()
        .h(36.0)
        .px(16.0)
        .items_center()
        .child(left_wing)
        .child(spacer())
        // Center pitch-black bridge intentionally left empty to fuse cleanly over the MacBook camera notch.
        .child(el().w(168.0).h(1.0))
        .child(spacer())
        .child(right_wing);

    let mut notch_inner = col()
        .w_full()
        .h_full()
        .child(top_notch_row);

    if is_open {
        notch_inner = notch_inner.child(
            el().w_full()
                .h(1.0)
                .fill(border_subtle),
        );

        if let Some(cd) = countdown_secs {
            let mut cd_row = row()
                .w_full()
                .grow(1.0)
                .px(18.0)
                .items_center()
                .gap(12.0)
                .child(
                    text(format!("Recording starts in {cd}…"))
                        .font(TextStyle::new(14.0, 600.0))
                        .color(text_hi),
                )
                .child(spacer());

            let cancel_btn = el()
                .key("notch-cancel-cd")
                .role("button")
                .label("Cancel countdown")
                .px(14.0)
                .py(7.0)
                .radius(10.0)
                .fill(red_soft)
                .border(1.0, red)
                .child(
                    text("Cancel")
                        .font(TextStyle::new(12.0, 700.0))
                        .color(text_hi),
                );
            let cancel_btn = if let Some(app_cancel) = interactive_app.clone() {
                cancel_btn.on_press(move |_st: &mut PillState| {
                    app_cancel.update(|app, _| app.cancel_countdown());
                })
            } else {
                cancel_btn
            };
            cd_row = cd_row.child(cancel_btn);
            notch_inner = notch_inner.child(cd_row);
        } else {
            // Row 1: Instant Scene Switcher + Quick Camera Cutout/Blur toggle
            let mut scene_strip = row().w_full().gap(6.0).items_center();
            for (sc_id, sc_name) in scenes.iter().take(4) {
                let active = sc_id == active_scene_id;
                let pill = el()
                    .key(format!("notch-scene-{sc_id}"))
                    .role("button")
                    .label(format!("Switch to {sc_name}"))
                    .grow(1.0)
                    .px(8.0)
                    .py(6.0)
                    .center()
                    .radius(9.0)
                    .fill(if active { violet_bg } else { card_bg })
                    .border(1.0, if active { violet } else { border_subtle })
                    .hover(if active { violet_bg } else { card_hover })
                    .child(
                        text(sc_name.as_str())
                            .font(TextStyle::new(11.0, if active { 700.0 } else { 500.0 }))
                            .color(if active { text_hi } else { text_muted })
                            .truncate(),
                    );
                let pill = if let Some(app_sc) = interactive_app.clone() {
                    let id_owned = sc_id.clone();
                    pill.on_press(move |_st: &mut PillState| {
                        let id = id_owned.clone();
                        app_sc.update(move |app, _| app.select_scene(&id));
                    })
                } else {
                    pill
                };
                scene_strip = scene_strip.child(pill);
            }

            let bg_active = bg_mode_label != "Off";
            let bg_pill = el()
                .key("notch-bg-cycle")
                .role("button")
                .label("Cycle camera background cutout or blur")
                .px(10.0)
                .py(6.0)
                .radius(9.0)
                .fill(if bg_active { violet_bg } else { card_bg })
                .border(1.0, if bg_active { violet } else { border_subtle })
                .hover(card_hover)
                .child(
                    text(format!("BG: {bg_mode_label}"))
                        .font(TextStyle::new(11.0, 600.0))
                        .color(if bg_active { text_hi } else { text_muted }),
                );
            let bg_pill = if let Some(app_bg) = interactive_app.clone() {
                bg_pill.on_press(move |_st: &mut PillState| {
                    app_bg.update(|app, _| app.cycle_camera_bg_quick());
                })
            } else {
                bg_pill
            };
            scene_strip = scene_strip.child(bg_pill);

            // Row 2: Tactile Transport & Guide Controls (Mic Mute, In-Screen Guides, Pause/Resume, Stop)
            let mute_btn = el()
                .key("notch-mute")
                .role("button")
                .label(if mic_muted { "Unmute mic" } else { "Mute mic" })
                .px(10.0)
                .py(7.0)
                .radius(10.0)
                .fill(if mic_muted { red_soft } else { card_bg })
                .border(1.0, if mic_muted { red } else { border_subtle })
                .hover(card_hover)
                .child(
                    text(if mic_muted { "Muted" } else { "Mic" })
                        .font(TextStyle::new(11.0, 600.0))
                        .color(if mic_muted { text_hi } else { text_muted }),
                );
            let mute_btn = if let Some(app_m) = interactive_app.clone() {
                mute_btn.on_press(move |_st: &mut PillState| {
                    app_m.update(|app, _| app.toggle_mic_mute());
                })
            } else {
                mute_btn
            };

            let emerald = oklch(0.78, 0.17, 155.0);
            let emerald_bg = oklcha(0.78, 0.17, 155.0, 0.22);
            let guides_btn = el()
                .key("notch-guides")
                .role("button")
                .label(if guides_enabled {
                    "Hide in-screen monitor guides"
                } else {
                    "Show in-screen monitor guides"
                })
                .px(10.0)
                .py(7.0)
                .radius(10.0)
                .fill(if guides_enabled { emerald_bg } else { card_bg })
                .border(1.0, if guides_enabled { emerald } else { border_subtle })
                .hover(card_hover)
                .child(
                    text(if guides_enabled { "Guides On" } else { "Guides" })
                        .font(TextStyle::new(11.0, 600.0))
                        .color(if guides_enabled { text_hi } else { text_muted }),
                );
            let guides_btn = if let Some(app_g) = interactive_app.clone() {
                guides_btn.on_press(move |_st: &mut PillState| {
                    app_g.update(|app, _| app.toggle_on_screen_guides());
                })
            } else {
                guides_btn
            };

            let pause_btn = el()
                .key("notch-pause")
                .role("button")
                .label(if is_paused { "Resume recording" } else { "Pause recording" })
                .grow(1.0)
                .py(7.0)
                .center()
                .radius(10.0)
                .fill(if is_paused {
                    oklcha(0.79, 0.16, 75.0, 0.24)
                } else {
                    card_bg
                })
                .border(1.0, if is_paused { amber } else { border_subtle })
                .hover(card_hover)
                .child(
                    text(if is_paused { "▶  Resume" } else { "❚❚  Pause" })
                        .font(TextStyle::new(12.0, 600.0))
                        .color(text_hi),
                );
            let pause_btn = if let Some(app_p) = interactive_app.clone() {
                pause_btn.on_press(move |_st: &mut PillState| {
                    app_p.update(|app, _| app.toggle_pause());
                })
            } else {
                pause_btn
            };

            let stop_btn = el()
                .key("notch-stop")
                .role("button")
                .label(if is_recording { "Stop recording" } else { "Start recording" })
                .grow(1.2)
                .py(7.0)
                .center()
                .radius(10.0)
                .fill(red)
                .child(
                    text(if is_recording {
                        format!("■  Stop  ·  {time_str}")
                    } else {
                        "●  Record".into()
                    })
                    .font(TextStyle::new(12.0, 700.0))
                    .color(Color::WHITE),
                );
            let stop_btn = if let Some(app_s) = interactive_app.clone() {
                stop_btn.on_press(move |_st: &mut PillState| {
                    app_s.update(|app, _| app.stop_recording());
                })
            } else {
                stop_btn
            };

            let controls_deck = col()
                .w_full()
                .grow(1.0)
                .px(16.0)
                .py(10.0)
                .gap(8.0)
                .child(scene_strip)
                .child(
                    row()
                        .w_full()
                        .gap(7.0)
                        .items_center()
                        .child(mute_btn)
                        .child(guides_btn)
                        .child(pause_btn)
                        .child(stop_btn),
                );

            notch_inner = notch_inner.child(controls_deck);
        }
    }

    // Seamless MacBook notch geometry:
    // 1) Rounded-bottom pitch-black body, 2) square pitch-black top cap flush with the display bezel
    // (no top rounding so the concave left/right ears fuse with zero gap!).
    let mut notch_body = el()
        .key("notch-body")
        .w(body_w)
        .h(body_h)
        .animate_layout()
        .frame_motion(Curve::tween(0.22, Easing::EASE_OUT))
        .child(
            el().key("notch-bg-round")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .radius(bottom_r)
                .fill(pitch_black),
        )
        .child(
            el().key("notch-bg-top-cap")
                .absolute(0.0, 0.0)
                .w_full()
                .h(bottom_r.max(16.0))
                .fill(pitch_black),
        )
        .child(notch_inner);

    if interactive_app.is_some() {
        notch_body = notch_body
            .hit()
            .on_hover_change(|st: &mut PillState, hovered: bool, _tx: &mut Tx| {
                st.expanded = hovered;
            })
            .on_press(|st: &mut PillState| {
                st.expanded = !st.expanded;
            });
    }

    row()
        .key("notch-assembly")
        .items_start()
        .child(
            el().key("notch-ear-l")
                .size(ear_sz, ear_sz)
                .pixels_fit(ear_left, SurfaceFit::Fit),
        )
        .child(notch_body)
        .child(
            el().key("notch-ear-r")
                .size(ear_sz, ear_sz)
                .pixels_fit(ear_right, SurfaceFit::Fit),
        )
}

fn pill_view(s: &PillState, _cx: &mut Cx<PillState>) -> El {
    let notch = render_notch_shell(
        s.is_recording,
        s.is_paused,
        s.countdown_secs,
        s.elapsed_secs,
        &s.active_scene_id,
        &s.scenes,
        s.mic_muted,
        s.mic_level,
        &s.bg_mode_label,
        s.guides_enabled,
        s.expanded,
        s.pinned,
        &s.lens_icon,
        &s.ear_left,
        &s.ear_right,
        Some(s.main_app.clone()),
    );

    // Top-centered inside the transparent click-through overlay canvas.
    row().w_full().h_full().justify_center().items_start().child(notch)
}

/// Builds the flush MacBook Notch Extension recording overlay spec (`exclude_from_capture: true`).
pub fn build_pill_overlay(
    main_app: AppHandle<StudioState>,
    lens_icon: Pixels,
) -> (OverlaySpec<PillState>, PillState) {
    let spec = OverlaySpec::new("Recordit Notch", (564.0, 148.0), pill_view).options(
        OverlayOptions {
            display: DisplayTarget::Primary,
            placement: Some(OverlayPlacement::Edge {
                edge: ScreenEdge::Top,
                margin: 0.0,
                align: Align::Center,
                inset: 0.0,
            }),
            level: OverlayLevel::AboveOverlays,
            input: OverlayInput::Regions,
            exclude_from_capture: true,
            ..Default::default()
        },
    );
    let state = PillState {
        is_recording: false,
        is_paused: false,
        countdown_secs: None,
        elapsed_secs: 0,
        active_scene_id: "screen-and-cam".into(),
        scenes: vec![
            ("full-screen".into(), "Full Screen".into()),
            ("webcam-only".into(), "Webcam Only".into()),
            ("screen-and-cam".into(), "Screen + Cam".into()),
        ],
        mic_muted: false,
        mic_level: 0.0,
        bg_mode_label: "Off".into(),
        guides_enabled: false,
        expanded: false,
        pinned: false,
        lens_icon,
        ear_left: build_notch_ear(true),
        ear_right: build_notch_ear(false),
        main_app,
    };
    (spec, state)
}

/// Creates helper concave notch ears for demo/preview rendering.
pub fn demo_notch_ears() -> (Pixels, Pixels) {
    (build_notch_ear(true), build_notch_ear(false))
}

/// Syncs the Dynamic MacBook Notch overlay's contents and visibility with the studio state.
#[allow(clippy::too_many_arguments)]
pub fn sync_pill(
    pill: &OverlayHandle<PillState>,
    enabled: bool,
    is_recording: bool,
    is_paused: bool,
    countdown_secs: Option<u8>,
    elapsed_secs: u64,
    active_scene_id: String,
    scenes: Vec<(String, String)>,
    mic_muted: bool,
    mic_level: f32,
    bg_mode_label: String,
    guides_enabled: bool,
) {
    let should_show = enabled && (is_recording || countdown_secs.is_some());
    pill.update(move |st, _| {
        st.is_recording = is_recording;
        st.is_paused = is_paused;
        st.countdown_secs = countdown_secs;
        st.elapsed_secs = elapsed_secs;
        st.active_scene_id = active_scene_id;
        st.scenes = scenes;
        st.mic_muted = mic_muted;
        st.mic_level = mic_level;
        st.bg_mode_label = bg_mode_label;
        st.guides_enabled = guides_enabled;
        if !should_show {
            st.expanded = false;
            st.pinned = false;
        }
    });
    if should_show {
        pill.show();
    } else {
        pill.hide();
    }
}

/// Creates a crisp 36×36 (Retina 18pt) classic camera lens tray icon, lighting up a
/// glowing red REC tally dot in the top-right corner while recording (amber when paused).
fn build_tray_icon(recording: bool, paused: bool) -> TrayIcon {
    let size = 36usize;
    let mut rgba = vec![0u8; size * size * 4];
    let cx = 17.5f32;
    let cy = 18.0f32;
    let dot_x = 28.5f32;
    let dot_y = 7.5f32;
    let (dot_r, dot_g, dot_b) = if paused {
        (248.0f32, 180.0f32, 48.0f32)
    } else {
        (255.0f32, 42.0f32, 54.0f32)
    };

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32;
            let fy = y as f32;
            let d = (fx - cx).hypot(fy - cy);

            // Classic optical lens: outer barrel ring + inner glass ring + subtle center aperture glint
            let outer_ring =
                ((13.2 - d).clamp(0.0, 1.0) - (10.6 - d).clamp(0.0, 1.0)).clamp(0.0, 1.0);
            let inner_ring =
                ((7.4 - d).clamp(0.0, 1.0) - (5.2 - d).clamp(0.0, 1.0)).clamp(0.0, 1.0);
            let glint = (2.1 - (fx - (cx - 2.3)).hypot(fy - (cy - 2.3))).clamp(0.0, 1.0) * 0.85;
            let mut lens_a = outer_ring.max(inner_ring).max(glint);

            // When recording, carve a small clean halo clearance around the top-right tally dot.
            let dd = (fx - dot_x).hypot(fy - dot_y);
            if recording && dd < 6.4 {
                lens_a *= ((dd - 4.4) / 2.0).clamp(0.0, 1.0);
            }

            let idx = (y * size + x) * 4;
            if !recording {
                rgba[idx] = 255;
                rgba[idx + 1] = 255;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = (lens_a * 255.0) as u8;
            } else {
                // Soft glowing crimson/amber bloom + bright core tally LED
                let glow_a = (1.0 - (dd / 8.8)).clamp(0.0, 1.0).powi(2) * 0.72;
                let core_a = (4.6 - dd).clamp(0.0, 1.0);
                let dot_a = core_a.max(glow_a);

                let out_a = (dot_a + lens_a * (1.0 - dot_a)).clamp(0.0, 1.0);
                if out_a > 0.002 {
                    let lens_col = 232.0f32;
                    let r = (dot_r * dot_a + lens_col * lens_a * (1.0 - dot_a)) / out_a;
                    let g = (dot_g * dot_a + lens_col * lens_a * (1.0 - dot_a)) / out_a;
                    let b = (dot_b * dot_a + lens_col * lens_a * (1.0 - dot_a)) / out_a;
                    rgba[idx] = r.min(255.0) as u8;
                    rgba[idx + 1] = g.min(255.0) as u8;
                    rgba[idx + 2] = b.min(255.0) as u8;
                    rgba[idx + 3] = (out_a * 255.0) as u8;
                }
            }
        }
    }

    let icon = TrayIcon::rgba(size as u32, size as u32, rgba);
    if !recording {
        icon.template(true)
    } else {
        icon
    }
}

/// Spawns the macOS menu-bar status item (`NSStatusItem`) wired to the main `AppHandle`.
pub fn create_tray(handle: AppHandle<StudioState>) -> Option<Tray> {
    let spec = TraySpec::new("com.recordit.studio", "Recordit", build_tray_icon(false, false))
        .tooltip("Recordit Studio")
        .menu(build_tray_menu(false, false, false, "Screen + Cam"));

    Tray::new(spec, move |event| match event {
        TrayEvent::Activate { .. } => {
            handle.open();
        }
        TrayEvent::Menu(id) => match id.as_str() {
            "show" => handle.open(),
            "record" => handle.update(|s, _| s.trigger_record_toggle()),
            "pause" => handle.update(|s, _| s.toggle_pause()),
            "mute" => handle.update(|s, _| s.toggle_mic_mute()),
            "next-scene" => handle.update(|s, _| s.cycle_next_scene()),
            "quit" => handle.quit(),
            _ => {}
        },
        _ => {}
    })
    .ok()
}

pub fn update_tray(
    tray: &Tray,
    is_recording: bool,
    is_paused: bool,
    elapsed_secs: u64,
    mic_muted: bool,
    scene_name: &str,
) {
    let _ = tray.set_icon(build_tray_icon(is_recording, is_paused));
    if is_recording {
        let label = if is_paused {
            format!(" PAUSED {}", format_duration(elapsed_secs))
        } else {
            format!(" {}", format_duration(elapsed_secs))
        };
        tray.set_title(label);
    } else {
        tray.set_title("");
    }
    tray.set_menu(build_tray_menu(is_recording, is_paused, mic_muted, scene_name));
}

fn build_tray_menu(
    is_recording: bool,
    is_paused: bool,
    mic_muted: bool,
    scene_name: &str,
) -> Vec<TrayItem> {
    vec![
        TrayItem::Action {
            id: "show".into(),
            label: "Show Recordit Studio".into(),
            enabled: true,
        },
        TrayItem::Separator,
        TrayItem::Action {
            id: "record".into(),
            label: if is_recording {
                "Stop Recording".into()
            } else {
                "Start Recording".into()
            },
            enabled: true,
        },
        TrayItem::Action {
            id: "pause".into(),
            label: if is_paused {
                "Resume Recording".into()
            } else {
                "Pause Recording".into()
            },
            enabled: is_recording,
        },
        TrayItem::Action {
            id: "next-scene".into(),
            label: format!("Switch Scene (Current: {scene_name})"),
            enabled: true,
        },
        TrayItem::Check {
            id: "mute".into(),
            label: "Mute Microphone".into(),
            enabled: true,
            checked: mic_muted,
        },
        TrayItem::Separator,
        TrayItem::Action {
            id: "quit".into(),
            label: "Quit Recordit".into(),
            enabled: true,
        },
    ]
}
