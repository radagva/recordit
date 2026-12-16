//! Interactive visual canvas with layer selection, drag-to-move with smart edge/center snapping,
//! 4-corner resize handles, layer quick-actions bar, and 3-2-1 countdown overlay.

use recordit_core::{
    CameraBackground, FitMode, LayerConfig, LayerSource, ResizeCorner, format_duration,
    resize_layer_corner, snap_layer_move,
};
use rune::{
    Color, Drag, El, Phase, SurfaceFit, TextStyle, Tx, col, el, oklch, oklcha, row, spacer, text,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use crate::safe_zone::{platform_safe_zone_overlay, safe_zone_badge_label};
use crate::{StudioColors, StudioState};

pub fn preview_stage(s: &StudioState, k: &Kit, c: &StudioColors) -> El {
    let (out_w, out_h) = s.canvas.output_dimensions();
    let aspect = out_w as f32 / out_h.max(1) as f32;

    // Fit the canvas inside the full-width top stage while leaving off-canvas pasteboard wings
    // on the left/right/top/bottom so users can drag sources outside the canvas for live effects.
    let (max_w, max_h, pad_x, pad_y): (f32, f32, f32, f32) = if s.prefs.dock_collapsed {
        (940.0, 620.0, 150.0, 26.0)
    } else {
        (860.0, 368.0, 150.0, 18.0)
    };
    let (frame_w, frame_h) = if max_w / max_h > aspect {
        (max_h * aspect, max_h)
    } else {
        (max_w, max_w / aspect)
    };

    let active_scene_name = s
        .active_scene()
        .map(|sc| sc.name.as_str())
        .unwrap_or("Scene");

    let mut top_badges = row().w_full().items_center().gap(8.0).child(
        row()
            .px(10.0)
            .py(4.0)
            .radius(6.0)
            .fill(c.card)
            .border(1.0, c.border)
            .gap(6.0)
            .items_center()
            .child(
                text(s.canvas.preset.full_name())
                    .font(TextStyle::new(12.0, 600.0))
                    .color(c.text),
            )
            .child(
                text(format!("{out_w}×{out_h}"))
                    .font(TextStyle::new(11.5, 500.0))
                    .color(c.muted),
            )
            .child(
                text("·")
                    .font(TextStyle::new(11.5, 500.0))
                    .color(c.muted),
            )
            .child(
                text(active_scene_name)
                    .font(TextStyle::new(11.5, 600.0))
                    .color(c.accent),
            ),
    );

    if s.canvas.show_safe_zone {
        top_badges = top_badges.child(
            el().px(8.0)
                .py(4.0)
                .radius(6.0)
                .fill(c.record_red_dim)
                .child(
                    text(safe_zone_badge_label(s.canvas.preset))
                        .font(TextStyle::new(11.0, 500.0))
                        .color(c.text),
                ),
        );
    }

    // One-click "Snap Canvas to Phone" when phone/camera orientation differs from chosen canvas before recording.
    if !s.is_recording()
        && s.countdown_secs.is_none()
        && let Some(cam_portrait) = s.snap.camera_is_portrait
        && cam_portrait != s.canvas.is_portrait()
    {
        let snap_label = if cam_portrait {
            "↻ Snap Canvas to Phone (9:16)"
        } else {
            "↻ Snap Canvas to Phone (16:9)"
        };
        top_badges = top_badges.child(
            Button::new(snap_label)
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Mini)
                .on_press(move |st: &mut StudioState| {
                    st.snap_canvas_to_orientation(cam_portrait);
                })
                .build(k),
        );
    }

    top_badges = top_badges.child(spacer());

    if let Some(cd) = s.countdown_secs {
        top_badges = top_badges.child(
            row()
                .key("countdown-badge")
                .px(10.0)
                .py(4.0)
                .gap(6.0)
                .items_center()
                .radius(12.0)
                .fill(c.meter_amber)
                .child(
                    text(format!("STARTING IN {cd}…"))
                        .font(TextStyle::new(12.0, 700.0))
                        .color(oklch(0.14, 0.01, 260.0)),
                ),
        );
    } else if s.is_recording() {
        let badge_fill = if s.is_paused() {
            c.meter_amber
        } else {
            c.record_red
        };
        let badge_text_col = if s.is_paused() {
            oklch(0.14, 0.01, 260.0)
        } else {
            Color::WHITE
        };
        let label = if s.is_paused() {
            format!("PAUSED  {}", format_duration(s.elapsed_secs()))
        } else {
            format!("REC  {}", format_duration(s.elapsed_secs()))
        };
        top_badges = top_badges.child(
            row()
                .key("live-rec-badge")
                .px(10.0)
                .py(4.0)
                .gap(6.0)
                .items_center()
                .radius(12.0)
                .fill(badge_fill)
                .child(el().size(7.0, 7.0).radius(3.5).fill(badge_text_col))
                .child(
                    text(label)
                        .font(TextStyle::new(12.0, 700.0))
                        .color(badge_text_col),
                ),
        );
    }

    // Video canvas container with interactive drag/resize overlays.
    let border_col = if s.is_recording() && !s.is_paused() {
        c.record_red
    } else if s.is_paused() || s.countdown_secs.is_some() {
        c.meter_amber
    } else {
        c.border
    };

    let mut canvas_frame = el()
        .key("preview-canvas")
        .absolute(pad_x, pad_y)
        .w(frame_w)
        .h(frame_h)
        .radius(10.0)
        .border(if s.is_recording() { 2.0 } else { 1.0 }, border_col)
        .clip_rounded(10.0)
        .child(
            el().key("preview-pixels")
                .w_full()
                .h_full()
                .pixels_fit(&s.preview, SurfaceFit::Fit)
                .on_press(|st: &mut StudioState| {
                    st.selected_layer = None;
                }),
        );

    // Realistic platform UI safe-zone mockup (preview-only, never encoded into MP4).
    if s.canvas.show_safe_zone {
        canvas_frame = canvas_frame.child(platform_safe_zone_overlay(
            s.canvas.preset,
            frame_w,
            frame_h,
        ));
    }

    // Crisp alignment snap guide hairlines while dragging.
    let snap_color = oklch(0.78, 0.16, 200.0);
    if let Some(vx) = s.active_snap.0 {
        let px = (vx * frame_w).clamp(1.0, (frame_w - 2.0).max(1.0));
        canvas_frame = canvas_frame.child(
            el().key("snap-guide-v")
                .absolute(px, 0.0)
                .w(1.5)
                .h(frame_h)
                .fill(snap_color),
        );
    }
    if let Some(hy) = s.active_snap.1 {
        let py = (hy * frame_h).clamp(1.0, (frame_h - 2.0).max(1.0));
        canvas_frame = canvas_frame.child(
            el().key("snap-guide-h")
                .absolute(0.0, py)
                .w(frame_w)
                .h(1.5)
                .fill(snap_color),
        );
    }

    // 3-2-1 Countdown overlay on top of the preview canvas.
    if let Some(cd) = s.countdown_secs {
        canvas_frame = canvas_frame.child(
            col()
                .key("countdown-overlay")
                .absolute(0.0, 0.0)
                .w(frame_w)
                .h(frame_h)
                .center()
                .gap(12.0)
                .fill(oklcha(0.08, 0.01, 260.0, 0.72))
                .on_escape(|st: &mut StudioState, _| st.cancel_countdown())
                .child(
                    text(format!("{cd}"))
                        .font(TextStyle::new(84.0, 800.0))
                        .color(Color::WHITE),
                )
                .child(
                    text("Get ready…")
                        .font(TextStyle::new(14.0, 600.0))
                        .color(c.muted),
                )
                .child(
                    Button::new("Cancel (Esc)")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut StudioState| st.cancel_countdown())
                        .build(k),
                ),
        );
    }

    // Pasteboard workspace surrounding the active video canvas so layers dragged outside
    // the frame remain visible as interactive outlines and can slide back in smoothly.
    let board_w = frame_w + pad_x * 2.0;
    let board_h = frame_h + pad_y * 2.0;
    let mut pasteboard = el()
        .key("preview-pasteboard")
        .w(board_w)
        .h(board_h)
        .on_press(|st: &mut StudioState| {
            st.selected_layer = None;
        })
        .child(canvas_frame);

    // Mount draggable layer boxes & corner resize handles on the pasteboard (unclipped by canvas frame).
    let layers = s.active_layers();
    for (idx, layer) in layers.iter().enumerate() {
        if !layer.visible {
            continue;
        }
        let selected = s.selected_layer == Some(idx);
        let is_off_canvas = layer.x < -0.005
            || layer.y < -0.005
            || layer.x + layer.width > 1.005
            || layer.y + layer.height > 1.005;
        let is_fully_outside = layer.x + layer.width <= 0.005
            || layer.x >= 0.995
            || layer.y + layer.height <= 0.005
            || layer.y >= 0.995;

        let lx = pad_x + layer.x * frame_w;
        let ly = pad_y + layer.y * frame_h;
        let lw = (layer.width * frame_w).max(16.0);
        let lh = (layer.height * frame_h).max(16.0);

        let mut layer_el = el()
            .key(format!("canvas-layer-{idx}"))
            .absolute(lx, ly)
            .w(lw)
            .h(lh)
            .fill(if is_fully_outside {
                oklcha(0.24, 0.06, 285.0, 0.24)
            } else if is_off_canvas && selected {
                oklcha(0.24, 0.06, 285.0, 0.08)
            } else {
                Color::TRANSPARENT
            })
            .border(
                if selected {
                    2.0
                } else if is_off_canvas {
                    1.0
                } else {
                    0.0
                },
                if selected {
                    c.accent
                } else if is_off_canvas {
                    oklcha(0.64, 0.21, 285.0, 0.55)
                } else {
                    oklcha(1.0, 0.0, 0.0, 0.0)
                },
            )
            .on_drag(move |st: &mut StudioState, d: &mut Drag, tx: &mut Tx| {
                let locked = st
                    .active_layers()
                    .get(idx)
                    .is_some_and(|l| l.locked);
                match d.phase {
                    Phase::Down => {
                        st.selected_layer = Some(idx);
                        if !locked
                            && let Some(orig) = st.active_layers().get(idx).cloned()
                        {
                            st.drag_origin = Some((idx, orig));
                        }
                    }
                    Phase::Move => {
                        if !locked
                            && let Some((drag_idx, orig)) = st.drag_origin.clone()
                            && drag_idx == idx
                        {
                            let snapped =
                                snap_layer_move(&orig, d.dx / frame_w, d.dy / frame_h);
                            st.active_snap = (snapped.vertical, snapped.horizontal);
                            st.update_layer(idx, |l| {
                                l.x = snapped.x;
                                l.y = snapped.y;
                            });
                            tx.instant();
                        }
                    }
                    Phase::Up => {
                        if d.cancelled()
                            && let Some((drag_idx, orig)) = st.drag_origin.clone()
                            && drag_idx == idx
                        {
                            st.update_layer(idx, |l| *l = orig);
                        }
                        st.drag_origin = None;
                        st.active_snap = (None, None);
                        if !locked {
                            st.save_preferences();
                        }
                    }
                }
            });

        if (selected || is_fully_outside) && s.countdown_secs.is_none() {
            // Source label chip (also stays visible when a layer is parked completely off-canvas).
            let chip_text = if layer.locked {
                format!("{} (Locked)", layer.source.label())
            } else if is_fully_outside {
                format!("{} · Off-Canvas", layer.source.label())
            } else {
                layer.source.label().to_string()
            };
            layer_el = layer_el.child(
                el().key(format!("layer-chip-{idx}"))
                    .absolute(6.0, 6.0)
                    .px(7.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(oklcha(0.14, 0.02, 265.0, 0.88))
                    .border(1.0, if layer.locked { c.meter_amber } else { c.accent })
                    .child(
                        text(chip_text)
                            .font(TextStyle::new(10.5, 600.0))
                            .color(c.text),
                    ),
            );
        }

        if selected && s.countdown_secs.is_none() {
            // Four corner resize handles (hidden while layer is locked).
            if !layer.locked {
                let handle_size = 12.0f32;
                let half = handle_size * 0.5;
                let corners = [
                    ("nw", ResizeCorner::NorthWest, -half, -half),
                    ("ne", ResizeCorner::NorthEast, lw - half, -half),
                    ("sw", ResizeCorner::SouthWest, -half, lh - half),
                    ("se", ResizeCorner::SouthEast, lw - half, lh - half),
                ];
                for (tag, corner, hx, hy) in corners {
                    let handle = el()
                        .key(format!("resize-{idx}-{tag}"))
                        .absolute(
                            hx.clamp(0.0, (lw - handle_size).max(0.0)),
                            hy.clamp(0.0, (lh - handle_size).max(0.0)),
                        )
                        .size(handle_size, handle_size)
                        .radius(handle_size * 0.5)
                        .fill(Color::WHITE)
                        .border(2.0, c.accent)
                        .on_drag(move |st: &mut StudioState, d: &mut Drag, tx: &mut Tx| {
                            match d.phase {
                                Phase::Down => {
                                    st.selected_layer = Some(idx);
                                    if let Some(orig) = st.active_layers().get(idx).cloned() {
                                        st.drag_origin = Some((idx, orig));
                                    }
                                }
                                Phase::Move => {
                                    if let Some((drag_idx, orig)) = st.drag_origin.clone()
                                        && drag_idx == idx
                                    {
                                        let next = resize_layer_corner(
                                            &orig,
                                            corner,
                                            d.dx / frame_w,
                                            d.dy / frame_h,
                                        );
                                        st.update_layer(idx, |l| *l = next);
                                        tx.instant();
                                    }
                                }
                                Phase::Up => {
                                    if d.cancelled()
                                        && let Some((drag_idx, orig)) = st.drag_origin.clone()
                                        && drag_idx == idx
                                    {
                                        st.update_layer(idx, |l| *l = orig);
                                    }
                                    st.drag_origin = None;
                                    st.save_preferences();
                                }
                            }
                        });
                    layer_el = layer_el.child(handle);
                }
            }
        }

        pasteboard = pasteboard.child(layer_el);
    }

    let inspector = layer_inspector_bar(s, k, c);

    let mut stage = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(16.0)
        .py(10.0)
        .gap(8.0)
        .fill(c.stage)
        .child(top_badges)
        .child(col().w_full().grow(1.0).min_h(0.0).center().child(pasteboard))
        .child(inspector);

    if s.snap.screen_permission_missing {
        stage = stage.child(
            row()
                .w_full()
                .px(12.0)
                .py(7.0)
                .gap(10.0)
                .items_center()
                .radius(8.0)
                .fill(c.card)
                .border(1.0, c.meter_amber)
                .child(
                    text("Screen Recording permission not active for this build. Remove any old Recordit entry in System Settings (-), re-add Recordit.app, then Quit & Reopen.")
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.meter_amber)
                        .wrap()
                        .grow(1.0),
                )
                .child(
                    Button::new("Open Settings")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|_: &mut StudioState| {
                            recordit_capture::open_screen_recording_settings();
                        })
                        .build(k),
                )
                .child(
                    Button::new("Retry")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut StudioState| {
                            if let Some(engine) = &st.engine {
                                engine.send(crate::engine::EngineCommand::RefreshDevices);
                            }
                        })
                        .build(k),
                ),
        );
    } else if let Some(msg) = &s.snap.status_message {
        stage = stage.child(
            row()
                .w_full()
                .px(12.0)
                .py(7.0)
                .radius(8.0)
                .fill(c.card)
                .border(1.0, c.border)
                .child(
                    text(msg.as_str())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(c.meter_amber),
                ),
        );
    }

    stage
}

fn layer_inspector_bar(s: &StudioState, k: &Kit, c: &StudioColors) -> El {
    let layers = s.active_layers();
    let Some(idx) = s.selected_layer.filter(|&i| i < layers.len()) else {
        return row()
            .w_full()
            .h(34.0)
            .px(12.0)
            .gap(10.0)
            .items_center()
            .radius(8.0)
            .fill(c.card)
            .border(1.0, c.border)
            .child(
                text("Tip: Click any layer on the canvas to drag, snap, or resize its corners.")
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.muted),
            )
            .child(spacer())
            .child(
                Button::new("Reset Layout")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(|st: &mut StudioState| st.reset_active_scene_layout())
                    .build(k),
            );
    };

    let layer: LayerConfig = layers[idx].clone();
    let layer_count = layers.len();

    let mut bar = row()
        .key("layer-inspector")
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .radius(8.0)
        .fill(c.card)
        .border(1.0, c.border_active)
        .child(
            text(format!("{} Layer", layer.source.label()))
                .font(TextStyle::new(12.0, 600.0))
                .color(c.accent),
        )
        .child(
            Button::new(match layer.fit {
                FitMode::Cover => "Fit: Cover",
                FitMode::Contain => "Fit: Contain",
            })
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Mini)
            .on_press(move |st: &mut StudioState| {
                st.update_layer(idx, |l| {
                    l.fit = match l.fit {
                        FitMode::Cover => FitMode::Contain,
                        FitMode::Contain => FitMode::Cover,
                    };
                });
                st.save_preferences();
            })
            .build(k),
        )
        .child(
            Button::new("Center")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .on_press(move |st: &mut StudioState| {
                    st.update_layer(idx, |l| {
                        l.x = (0.5 - l.width * 0.5).clamp(0.0, 1.0 - l.width);
                        l.y = (0.5 - l.height * 0.5).clamp(0.0, 1.0 - l.height);
                    });
                    st.save_preferences();
                })
                .build(k),
        )
        .child(
            Button::new("Fill Canvas")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .on_press(move |st: &mut StudioState| {
                    st.update_layer(idx, |l| {
                        l.x = 0.0;
                        l.y = 0.0;
                        l.width = 1.0;
                        l.height = 1.0;
                    });
                    st.save_preferences();
                })
                .build(k),
        );

    if layer.source == LayerSource::Camera {
        let cur_shape = layer.effective_mask_shape();
        let shape_label = format!("Mask: {}", cur_shape.label());
        let border_label = if layer.border_width <= 0.1 {
            "Border: Off"
        } else if layer.border_width <= 3.0 {
            "Border: Thin"
        } else {
            "Border: Bold"
        };
        let bcol = Color::srgb_u8(
            layer.border_color[0],
            layer.border_color[1],
            layer.border_color[2],
        );

        bar = bar
            .child(
                Button::new(shape_label)
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(move |st: &mut StudioState| {
                        st.update_layer(idx, |l| {
                            let next = l.effective_mask_shape().next_builtin();
                            l.set_mask_shape(next);
                        });
                        st.save_preferences();
                    })
                    .build(k),
            )
            .child(
                Button::new("PNG Mask…")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(move |st: &mut StudioState| {
                        st.pick_camera_mask_image(Some(idx));
                    })
                    .build(k),
            )
            .child(
                Button::new(border_label)
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(move |st: &mut StudioState| {
                        st.update_layer(idx, |l| {
                            l.border_width = if l.border_width <= 0.1 {
                                2.5
                            } else if l.border_width <= 3.0 {
                                5.5
                            } else {
                                0.0
                            };
                        });
                        st.save_preferences();
                    })
                    .build(k),
            )
            .child(
                el().key("border-color-cycle")
                    .role("button")
                    .label("Cycle camera border color")
                    .focusable(true)
                    .size(16.0, 16.0)
                    .radius(8.0)
                    .fill(bcol)
                    .border(1.5, c.border)
                    .on_press(move |st: &mut StudioState| {
                        st.update_layer(idx, |l| {
                            let cur = CameraBackground::BORDER_SWATCHES
                                .iter()
                                .position(|(_, rgba)| *rgba == l.border_color)
                                .unwrap_or(0);
                            let next = (cur + 1) % CameraBackground::BORDER_SWATCHES.len();
                            l.border_color = CameraBackground::BORDER_SWATCHES[next].1;
                            if l.border_width <= 0.1 {
                                l.border_width = 2.5;
                            }
                        });
                        st.save_preferences();
                    }),
            )
            .child(
                Button::new(if layer.shadow { "Shadow: On" } else { "Shadow: Off" })
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(move |st: &mut StudioState| {
                        st.update_layer(idx, |l| l.shadow = !l.shadow);
                        st.save_preferences();
                    })
                    .build(k),
            )
            .child(
                Button::new(if layer.mirror_x { "Mirror: On" } else { "Mirror: Off" })
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(move |st: &mut StudioState| {
                        st.update_layer(idx, |l| l.mirror_x = !l.mirror_x);
                        st.save_preferences();
                    })
                    .build(k),
            );
    }

    if layer_count > 1 {
        bar = bar.child(
            Button::new(if idx + 1 < layer_count {
                "Bring Front"
            } else {
                "Send Back"
            })
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Mini)
            .on_press(move |st: &mut StudioState| {
                st.reorder_layer(idx);
            })
            .build(k),
        );
    }

    bar.child(spacer()).child(
        Button::new("Reset Layout")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Mini)
            .on_press(|st: &mut StudioState| st.reset_active_scene_layout())
            .build(k),
    )
}
