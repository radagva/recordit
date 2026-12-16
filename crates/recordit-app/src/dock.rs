//! 4-column bottom studio dock (SCENES | SOURCES | AUDIO MIXER | CONTROLS)
//! and slim bottom telemetry status bar (recording status, disk usage, FPS, GPU, CPU, RAM).

use recordit_core::{
    CameraBackground, LayerMaskShape, LayerSource, ResolutionTier, format_bytes, format_duration,
    format_gain_db, format_hotkey_display,
};
use rune::{
    Color, El, TextStyle, col, el, oklch, oklcha, row, spacer, text, text_input,
};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Divider, Kit, Select, SelectOption, Slider, Switch,
};

use crate::engine::EngineCommand;
use crate::{OpenMenu, ScreenCropMode, StudioColors, StudioState};

pub fn bottom_studio_dock(
    s: &StudioState,
    k: &Kit,
    c: &StudioColors,
    overlays: &mut Vec<El>,
) -> El {
    row()
        .key("studio-dock")
        .w_full()
        .h(294.0)
        .fill(c.panel)
        .child(scenes_column(s, c))
        .child(el().w(1.0).h_full().fill(c.border))
        .child(sources_column(s, k, c, overlays))
        .child(el().w(1.0).h_full().fill(c.border))
        .child(audio_mixer_column(s, k, c, overlays))
        .child(el().w(1.0).h_full().fill(c.border))
        .child(controls_column(s, k, c))
}

fn dock_header_icon_btn(
    key: &'static str,
    label: &'static str,
    glyph: &'static str,
    c: &StudioColors,
    on_press: impl Fn(&mut StudioState) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .px(5.0)
        .py(2.0)
        .radius(4.0)
        .hover(oklcha(1.0, 0.0, 0.0, 0.08))
        .on_press(on_press)
        .child(
            text(glyph)
                .font(TextStyle::new(12.0, 600.0))
                .color(c.muted),
        )
}

// ---------------------------------------------------------------------------
// Column 1: SCENES
// ---------------------------------------------------------------------------

fn scenes_column(s: &StudioState, c: &StudioColors) -> El {
    let active_id = s.prefs.active_scene_id.clone();
    let can_delete_active = s
        .active_scene()
        .is_some_and(|sc| sc.builtin.is_none())
        && s.prefs.scenes.len() > 1;

    let mut header = row()
        .w_full()
        .items_center()
        .gap(3.0)
        .child(
            text("SCENES")
                .font(TextStyle::new(10.5, 700.0))
                .color(c.muted),
        )
        .child(spacer())
        .child(dock_header_icon_btn(
            "scene-add",
            "New scene",
            "+",
            c,
            |st| st.add_custom_scene(),
        ))
        .child(dock_header_icon_btn(
            "scene-dup",
            "Duplicate active scene",
            "⧉",
            c,
            |st| st.duplicate_active_scene(),
        ))
        .child(dock_header_icon_btn(
            "scene-edit",
            "Rename active scene",
            "✎",
            c,
            move |st| {
                let id = st.prefs.active_scene_id.clone();
                st.start_rename_scene(&id);
            },
        ));

    if can_delete_active {
        let del_id = active_id.clone();
        header = header.child(dock_header_icon_btn(
            "scene-del",
            "Delete custom scene",
            "×",
            c,
            move |st| st.delete_scene(&del_id),
        ));
    }

    let mut list = col().w_full().gap(4.0).grow(1.0).min_h(0.0);
    for (idx, scene) in s.prefs.scenes.iter().enumerate() {
        let active = s.prefs.active_scene_id == scene.id;
        let is_renaming = s.renaming_scene_id.as_deref() == Some(scene.id.as_str());
        let scene_id = scene.id.clone();

        let hk = match idx {
            0 => Some(format_hotkey_display(&s.prefs.hotkeys.scene_1)),
            1 => Some(format_hotkey_display(&s.prefs.hotkeys.scene_2)),
            2 => Some(format_hotkey_display(&s.prefs.hotkeys.scene_3)),
            _ => None,
        };

        let content = if is_renaming {
            text_input(&s.rename_edit, TextStyle::new(12.5, 500.0))
                .key(format!("scene-rename-{}", scene.id))
                .label("Rename scenario")
                .w_full()
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(c.bg)
                .border(1.0, c.accent)
                .on_edit(|st: &mut StudioState| &mut st.rename_edit)
                .on_submit(|st: &mut StudioState, _| st.commit_rename_scene())
        } else {
            text(scene.name.as_str())
                .font(TextStyle::new(12.5, if active { 600.0 } else { 500.0 }))
                .color(if active { c.text } else { c.muted })
                .truncate()
                .grow(1.0)
        };

        let mut item = row()
            .key(format!("scenario-{}", scene.id))
            .role("button")
            .label(scene.name.clone())
            .focusable(true)
            .w_full()
            .px(10.0)
            .py(7.0)
            .gap(8.0)
            .items_center()
            .radius(7.0)
            .fill(if active { c.card_active } else { Color::TRANSPARENT })
            .hover(if active {
                c.card_active
            } else {
                oklcha(1.0, 0.0, 0.0, 0.04)
            })
            .on_press(move |st: &mut StudioState| st.select_scene(&scene_id))
            .child(
                el().size(6.0, 6.0)
                    .radius(3.0)
                    .fill(if active { c.accent } else { oklcha(1.0, 0.0, 0.0, 0.22) }),
            )
            .child(content);

        if !is_renaming
            && let Some(shortcut) = hk
        {
            item = item.child(
                text(shortcut)
                    .font(TextStyle::new(10.0, 500.0))
                    .color(oklcha(1.0, 0.0, 0.0, 0.35)),
            );
        }

        list = list.child(item);
    }

    col()
        .w(204.0)
        .h_full()
        .px(14.0)
        .py(12.0)
        .gap(10.0)
        .child(header)
        .child(list)
}

// ---------------------------------------------------------------------------
// Column 2: SOURCES (Layers with Lock/Visibility + Device Pickers + Camera BG)
// ---------------------------------------------------------------------------

fn sources_column(
    s: &StudioState,
    k: &Kit,
    c: &StudioColors,
    overlays: &mut Vec<El>,
) -> El {
    let active_has_screen = s.canvas.uses_screen();
    let active_has_cam = s.canvas.uses_camera();

    let mut header = row()
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            text("SOURCES")
                .font(TextStyle::new(10.5, 700.0))
                .color(c.muted),
        )
        .child(spacer());

    if !active_has_cam {
        header = header.child(dock_header_icon_btn(
            "src-add-cam",
            "Add Camera layer",
            "+Cam",
            c,
            |st| st.toggle_source_in_active_scene(LayerSource::Camera),
        ));
    }
    if !active_has_screen {
        header = header.child(dock_header_icon_btn(
            "src-add-scr",
            "Add Screen layer",
            "+Scr",
            c,
            |st| st.toggle_source_in_active_scene(LayerSource::Screen),
        ));
    }

    header = header
        .child(dock_header_icon_btn(
            "src-up",
            "Bring selected layer forward",
            "↑",
            c,
            |st| {
                if let Some(i) = st.selected_layer {
                    st.reorder_layer(i);
                }
            },
        ))
        .child(dock_header_icon_btn(
            "src-refresh",
            "Refresh capture devices",
            "↻",
            c,
            |st| {
                if let Some(engine) = &st.engine {
                    engine.send(EngineCommand::RefreshDevices);
                }
            },
        ))
        .child(
            el().key("src-phone-qr")
                .role("button")
                .label("Connect phone camera via QR")
                .focusable(true)
                .px(7.0)
                .py(2.0)
                .radius(5.0)
                .fill(if s.snap.phone_status.connected {
                    oklcha(0.73, 0.17, 150.0, 0.20)
                } else {
                    c.card_active
                })
                .on_press(|st: &mut StudioState| st.open_phone_qr_modal())
                .child(
                    text(if s.snap.phone_status.connected {
                        "● Phone"
                    } else {
                        "Phone QR"
                    })
                    .font(TextStyle::new(10.5, 600.0))
                    .color(if s.snap.phone_status.connected {
                        c.meter_green
                    } else {
                        c.text
                    }),
                ),
        );

    // Layer rows with Lock + Visibility eye toggles (matching reference Sources list).
    let layers = s.active_layers();
    let mut layer_rows = col().w_full().gap(3.0);
    for (idx, layer) in layers.iter().enumerate() {
        let selected = s.selected_layer == Some(idx);
        let glyph = match layer.source {
            LayerSource::Screen => "▢",
            LayerSource::Camera => "◉",
        };
        let detail: String = match layer.source {
            LayerSource::Screen => match s.screen_crop {
                ScreenCropMode::Full => "Display".into(),
                ScreenCropMode::CenterPortrait => "Center crop".into(),
            },
            LayerSource::Camera => {
                let shape = layer.effective_mask_shape();
                let bg_tag = if s.use_phone_camera && s.snap.phone_status.connected {
                    "Phone Wi-Fi"
                } else if matches!(s.prefs.camera_background, CameraBackground::Remove) {
                    "Cutout"
                } else {
                    s.prefs.camera_background.mode_label()
                };
                if shape != LayerMaskShape::Rect {
                    format!("{} · {}", shape.label(), bg_tag)
                } else {
                    bg_tag.into()
                }
            }
        };

        let row_el = row()
            .key(format!("source-row-{idx}"))
            .w_full()
            .px(8.0)
            .py(5.0)
            .gap(7.0)
            .items_center()
            .radius(6.0)
            .fill(if selected { c.card_active } else { Color::TRANSPARENT })
            .hover(if selected {
                c.card_active
            } else {
                oklcha(1.0, 0.0, 0.0, 0.04)
            })
            .on_press(move |st: &mut StudioState| st.selected_layer = Some(idx))
            .child(
                text(glyph)
                    .font(TextStyle::new(11.5, 600.0))
                    .color(if layer.visible { c.accent } else { c.muted }),
            )
            .child(
                text(layer.source.label())
                    .font(TextStyle::new(12.5, 500.0))
                    .color(if layer.visible { c.text } else { c.muted }),
            )
            .child(
                text(detail)
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.muted)
                    .truncate()
                    .grow(1.0),
            )
            .child(
                el().key(format!("src-lock-{idx}"))
                    .role("button")
                    .label(if layer.locked { "Unlock layer" } else { "Lock layer" })
                    .focusable(true)
                    .px(5.0)
                    .py(2.0)
                    .radius(4.0)
                    .hover(oklcha(1.0, 0.0, 0.0, 0.08))
                    .on_press(move |st: &mut StudioState| st.toggle_layer_locked(idx))
                    .child(
                        text(if layer.locked { "Locked" } else { "Lock" })
                            .font(TextStyle::new(10.0, 600.0))
                            .color(if layer.locked { c.meter_amber } else { c.muted }),
                    ),
            )
            .child(
                el().key(format!("src-vis-{idx}"))
                    .role("button")
                    .label(if layer.visible { "Hide layer" } else { "Show layer" })
                    .focusable(true)
                    .px(5.0)
                    .py(2.0)
                    .radius(4.0)
                    .hover(oklcha(1.0, 0.0, 0.0, 0.08))
                    .on_press(move |st: &mut StudioState| st.toggle_layer_visible(idx))
                    .child(
                        text(if layer.visible { "On" } else { "Off" })
                            .font(TextStyle::new(10.0, 600.0))
                            .color(if layer.visible { c.text } else { c.muted }),
                    ),
            );
        layer_rows = layer_rows.child(row_el);
    }

    // Compact device dropdowns right below layers.
    let camera_options: Vec<SelectOption> = if s.snap.cameras.is_empty() {
        vec![SelectOption::new("none", "Default Mac Camera")]
    } else {
        s.snap
            .cameras
            .iter()
            .map(|cam| {
                let label = if cam.is_phone_or_continuity {
                    format!("{} (Phone)", cam.name)
                } else {
                    cam.name.clone()
                };
                SelectOption::new(cam.id.clone(), label)
            })
            .collect()
    };
    let cam_current = s
        .selected_camera
        .clone()
        .or_else(|| camera_options.first().map(|o| o.id().to_string()));

    let camera_select = Select::options("camera-select", camera_options)
        .current(cam_current.as_deref())
        .open(s.open_menu == Some(OpenMenu::Camera))
        .on_toggle(|st: &mut StudioState| {
            st.open_menu = if st.open_menu == Some(OpenMenu::Camera) {
                None
            } else {
                Some(OpenMenu::Camera)
            };
        })
        .on_close(|st: &mut StudioState| st.open_menu = None)
        .on_choose(|st: &mut StudioState, val: &str, _| {
            st.open_menu = None;
            if val != "none" {
                st.use_phone_camera = false;
                st.selected_camera = Some(val.to_string());
                if let Some(engine) = &st.engine {
                    engine.send(EngineCommand::SelectCamera(Some(val.to_string())));
                }
            }
        })
        .build(k, overlays)
        .label("Camera source");

    let mut screen_options: Vec<SelectOption> = Vec::new();
    for disp in &s.snap.displays {
        screen_options.push(SelectOption::new(
            format!("display:{}", disp.id),
            disp.name.clone(),
        ));
    }
    for win in s.snap.windows.iter().take(12) {
        let label = format!("{} — {}", win.app_name, win.title);
        screen_options.push(SelectOption::new(format!("window:{}", win.id), label));
    }
    if screen_options.is_empty() {
        screen_options.push(SelectOption::new("display:default", "Main Display"));
    }

    let screen_select = Select::options("screen-select", screen_options)
        .current(Some(s.selected_screen_key.as_str()))
        .open(s.open_menu == Some(OpenMenu::Screen))
        .on_toggle(|st: &mut StudioState| {
            st.open_menu = if st.open_menu == Some(OpenMenu::Screen) {
                None
            } else {
                Some(OpenMenu::Screen)
            };
        })
        .on_close(|st: &mut StudioState| st.open_menu = None)
        .on_choose(|st: &mut StudioState, val: &str, _| {
            st.open_menu = None;
            st.apply_screen_selection(val.to_string());
        })
        .build(k, overlays)
        .label("Screen or window source");

    let device_rows = col()
        .w_full()
        .gap(4.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    text("Cam")
                        .font(TextStyle::new(10.5, 600.0))
                        .color(c.muted)
                        .w(34.0),
                )
                .child(camera_select),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    text("Scr")
                        .font(TextStyle::new(10.5, 600.0))
                        .color(c.muted)
                        .w(34.0),
                )
                .child(screen_select)
                .child(spacer())
                .child(
                    Button::new(match s.screen_crop {
                        ScreenCropMode::Full => "Full",
                        ScreenCropMode::CenterPortrait => "Crop",
                    })
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Mini)
                    .on_press(|st: &mut StudioState| {
                        st.screen_crop = match st.screen_crop {
                            ScreenCropMode::Full => ScreenCropMode::CenterPortrait,
                            ScreenCropMode::CenterPortrait => ScreenCropMode::Full,
                        };
                        let key = st.selected_screen_key.clone();
                        st.apply_screen_selection(key);
                    })
                    .build(k),
                ),
        );

    // Camera mask shape dropdown + custom PNG mask picker.
    let cam_shape = s.active_camera_mask_shape();
    let mask_options: Vec<SelectOption> = vec![
        SelectOption::new("rect", "Sharp"),
        SelectOption::new("rounded", "Rounded"),
        SelectOption::new("circle", "Circle"),
        SelectOption::new("squircle", "Squircle"),
        SelectOption::new("oval", "Oval"),
        SelectOption::new("hexagon", "Hexagon"),
        SelectOption::new("diamond", "Diamond"),
        SelectOption::new("arch", "Arch"),
        SelectOption::new("custom", "Custom PNG"),
    ];
    let mask_cur = match &cam_shape {
        LayerMaskShape::Rect => "rect",
        LayerMaskShape::Rounded => "rounded",
        LayerMaskShape::Circle => "circle",
        LayerMaskShape::Squircle => "squircle",
        LayerMaskShape::Oval => "oval",
        LayerMaskShape::Hexagon => "hexagon",
        LayerMaskShape::Diamond => "diamond",
        LayerMaskShape::Arch => "arch",
        LayerMaskShape::CustomImage { .. } => "custom",
    };
    let mask_select = Select::options("camera-mask-select", mask_options)
        .current(Some(mask_cur))
        .open(s.open_menu == Some(OpenMenu::CameraMask))
        .on_toggle(|st: &mut StudioState| {
            st.open_menu = if st.open_menu == Some(OpenMenu::CameraMask) {
                None
            } else {
                Some(OpenMenu::CameraMask)
            };
        })
        .on_close(|st: &mut StudioState| st.open_menu = None)
        .on_choose(|st: &mut StudioState, val: &str, _| {
            st.open_menu = None;
            match val {
                "rect" => st.set_camera_mask_shape(LayerMaskShape::Rect),
                "rounded" => st.set_camera_mask_shape(LayerMaskShape::Rounded),
                "circle" => st.set_camera_mask_shape(LayerMaskShape::Circle),
                "squircle" => st.set_camera_mask_shape(LayerMaskShape::Squircle),
                "oval" => st.set_camera_mask_shape(LayerMaskShape::Oval),
                "hexagon" => st.set_camera_mask_shape(LayerMaskShape::Hexagon),
                "diamond" => st.set_camera_mask_shape(LayerMaskShape::Diamond),
                "arch" => st.set_camera_mask_shape(LayerMaskShape::Arch),
                "custom" => st.pick_camera_mask_image(None),
                _ => {}
            }
        })
        .control_size(ControlSize::Mini)
        .build(k, overlays)
        .label("Camera mask shape");

    let mask_row = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text("Mask")
                .font(TextStyle::new(10.5, 600.0))
                .color(c.muted)
                .w(34.0),
        )
        .child(mask_select)
        .child(spacer())
        .child(
            Button::new("PNG…")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .on_press(|st: &mut StudioState| st.pick_camera_mask_image(None))
                .build(k),
        );

    col()
        .w(340.0)
        .h_full()
        .px(14.0)
        .py(11.0)
        .gap(7.0)
        .child(header)
        .child(layer_rows)
        .child(Divider::horizontal().build(k))
        .child(device_rows)
        .child(mask_row)
        .child(compact_camera_bg_strip(s, k, c))
}

fn compact_camera_bg_strip(s: &StudioState, k: &Kit, c: &StudioColors) -> El {
    let modes: [(&str, bool, fn(&mut StudioState)); 7] = [
        ("Off", matches!(s.prefs.camera_background, CameraBackground::None), |st| {
            st.set_camera_background(CameraBackground::None);
        }),
        ("Remove", matches!(s.prefs.camera_background, CameraBackground::Remove), |st| {
            st.set_camera_background(CameraBackground::Remove);
        }),
        ("Blur", matches!(s.prefs.camera_background, CameraBackground::Blur { .. }), |st| {
            let strength = match st.prefs.camera_background {
                CameraBackground::Blur { strength } => strength,
                _ => 0.65,
            };
            st.set_camera_background(CameraBackground::Blur { strength });
        }),
        ("Color", matches!(s.prefs.camera_background, CameraBackground::SolidColor { .. }), |st| {
            let (name, rgba) = CameraBackground::SOLID_SWATCHES[0];
            st.set_camera_background(CameraBackground::SolidColor { rgba, name: name.into() });
        }),
        ("Grad", matches!(s.prefs.camera_background, CameraBackground::Gradient { .. }), |st| {
            let (name, top, bottom) = CameraBackground::GRADIENT_SWATCHES[0];
            st.set_camera_background(CameraBackground::Gradient { top, bottom, name: name.into() });
        }),
        ("Img", matches!(s.prefs.camera_background, CameraBackground::Image { .. }), |st| {
            if !matches!(st.prefs.camera_background, CameraBackground::Image { .. }) {
                st.set_camera_background(CameraBackground::Image { path: String::new() });
            }
            st.pick_custom_background_file(false);
        }),
        ("Vid", matches!(s.prefs.camera_background, CameraBackground::Video { .. }), |st| {
            if !matches!(st.prefs.camera_background, CameraBackground::Video { .. }) {
                st.set_camera_background(CameraBackground::Video { path: String::new() });
            }
            st.pick_custom_background_file(true);
        }),
    ];

    let mut pills = row().w_full().gap(3.0).items_center().child(
        text("BG")
            .font(TextStyle::new(10.0, 700.0))
            .color(c.muted)
            .w(18.0),
    );
    for (label, active, on_tap) in modes {
        pills = pills.child(
            el().key(format!("bg-mode-{label}"))
                .role("button")
                .label(format!("Camera background {label}"))
                .focusable(true)
                .grow(1.0)
                .py(3.0)
                .center()
                .radius(5.0)
                .fill(if active { c.card_active } else { c.card })
                .border(1.0, if active { c.border_active } else { c.border })
                .on_press(on_tap)
                .child(
                    text(label)
                        .font(TextStyle::new(9.5, if active { 700.0 } else { 500.0 }))
                        .color(if active { c.text } else { c.muted }),
                ),
        );
    }

    let detail: Option<El> = match &s.prefs.camera_background {
        CameraBackground::None => None,
        CameraBackground::Remove => Some(
            text("AI transparent cutout active — person floats over scene")
                .font(TextStyle::new(10.0, 500.0))
                .color(c.accent),
        ),
        CameraBackground::Blur { strength } => {
            let pct = (*strength * 100.0).round() as u32;
            Some(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        Slider::new("bg-blur-strength", *strength)
                            .range(0.05..=1.0)
                            .control_size(ControlSize::Mini)
                            .fill()
                            .label("Camera background blur strength")
                            .hide_label()
                            .value_text(format!("{pct}%"))
                            .on_change(|st: &mut StudioState, val, _| {
                                st.set_camera_background(CameraBackground::Blur { strength: val });
                            })
                            .build(k),
                    )
                    .child(
                        text(format!("{pct}%"))
                            .font(TextStyle::new(10.5, 600.0))
                            .color(c.muted)
                            .w(30.0),
                    ),
            )
        }
        CameraBackground::SolidColor { rgba: cur, .. } => {
            let mut swatches = row().w_full().gap(6.0).items_center();
            for &(name, rgba) in CameraBackground::SOLID_SWATCHES {
                let active = *cur == rgba;
                swatches = swatches.child(
                    el().key(format!("bg-solid-{name}"))
                        .role("button")
                        .label(format!("Background color {name}"))
                        .focusable(true)
                        .size(18.0, 18.0)
                        .radius(9.0)
                        .fill(Color::srgb_u8(rgba[0], rgba[1], rgba[2]))
                        .border(if active { 2.0 } else { 1.0 }, if active { c.accent } else { c.border })
                        .on_press(move |st: &mut StudioState| {
                            st.set_camera_background(CameraBackground::SolidColor {
                                rgba,
                                name: name.into(),
                            });
                        }),
                );
            }
            Some(swatches)
        }
        CameraBackground::Gradient { top: cur_top, bottom: cur_bot, .. } => {
            let mut swatches = row().w_full().gap(6.0).items_center();
            for &(name, top, bottom) in CameraBackground::GRADIENT_SWATCHES {
                let active = *cur_top == top && *cur_bot == bottom;
                swatches = swatches.child(
                    el().key(format!("bg-grad-{name}"))
                        .role("button")
                        .label(format!("Gradient background {name}"))
                        .focusable(true)
                        .size(22.0, 18.0)
                        .radius(5.0)
                        .gradient(
                            Color::srgb_u8(top[0], top[1], top[2]),
                            Color::srgb_u8(bottom[0], bottom[1], bottom[2]),
                        )
                        .border(if active { 2.0 } else { 1.0 }, if active { c.accent } else { c.border })
                        .on_press(move |st: &mut StudioState| {
                            st.set_camera_background(CameraBackground::Gradient {
                                top,
                                bottom,
                                name: name.into(),
                            });
                        }),
                );
            }
            Some(swatches)
        }
        CameraBackground::Image { path } | CameraBackground::Video { path } => {
            let is_vid = matches!(s.prefs.camera_background, CameraBackground::Video { .. });
            let name = std::path::Path::new(path)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_else(|| if is_vid { "Choose video…" } else { "Choose image…" }.into());
            Some(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(
                        text(name)
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.muted)
                            .truncate()
                            .grow(1.0),
                    )
                    .child(
                        Button::new("Browse")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Mini)
                            .on_press(move |st: &mut StudioState| {
                                st.pick_custom_background_file(is_vid);
                            })
                            .build(k),
                    ),
            )
        }
    };

    let mut box_col = col().w_full().gap(5.0).child(pills);
    if let Some(d) = detail {
        box_col = box_col.child(d);
    }
    box_col
}

// ---------------------------------------------------------------------------
// Column 3: AUDIO MIXER (Pro dB Readouts + Stereo L/R Gradient Meters)
// ---------------------------------------------------------------------------

fn stereo_gradient_meter(level: f32, c: &StudioColors) -> El {
    let l = level.clamp(0.0, 1.0);
    let r = (level * 0.94).clamp(0.0, 1.0);

    let bar = |lvl: f32| {
        let idle_green = oklcha(0.36, 0.07, 145.0, 0.34);
        let idle_amber = oklcha(0.38, 0.07, 82.0, 0.34);
        let idle_red = oklcha(0.34, 0.08, 25.0, 0.34);
        let fill_col = if lvl > 0.85 {
            c.record_red
        } else if lvl > 0.65 {
            c.meter_amber
        } else {
            c.meter_green
        };
        let clamped = lvl.clamp(0.0, 1.0);
        let bg_zones = row()
            .w_full()
            .h(3.5)
            .child(el().grow(0.65).h(3.5).fill(idle_green))
            .child(el().grow(0.20).h(3.5).fill(idle_amber))
            .child(el().grow(0.15).h(3.5).fill(idle_red));

        let mut fg = row().w_full().h(3.5).absolute(0.0, 0.0);
        if clamped > 0.005 {
            fg = fg.child(
                el().grow(clamped)
                    .h(3.5)
                    .radius(2.0)
                    .fill(fill_col),
            );
        }
        let rem = (1.0 - clamped).max(0.0);
        if rem > 0.005 {
            fg = fg.child(el().grow(rem).h(3.5));
        }

        el().w_full()
            .h(3.5)
            .radius(2.0)
            .clip_rounded(2.0)
            .child(bg_zones)
            .child(fg)
    };

    col().w_full().gap(2.5).child(bar(l)).child(bar(r))
}

fn audio_mixer_column(
    s: &StudioState,
    k: &Kit,
    c: &StudioColors,
    overlays: &mut Vec<El>,
) -> El {
    let mic_options: Vec<SelectOption> = if s.snap.microphones.is_empty() {
        vec![SelectOption::new("default", "System default")]
    } else {
        s.snap
            .microphones
            .iter()
            .map(|m| SelectOption::new(m.id.clone(), m.name.clone()))
            .collect()
    };
    let mic_cur = s
        .selected_mic
        .clone()
        .or_else(|| mic_options.first().map(|o| o.id().to_string()));

    let mic_select = Select::options("mic-select", mic_options)
        .current(mic_cur.as_deref())
        .open(s.open_menu == Some(OpenMenu::Mic))
        .on_toggle(|st: &mut StudioState| {
            st.open_menu = if st.open_menu == Some(OpenMenu::Mic) {
                None
            } else {
                Some(OpenMenu::Mic)
            };
        })
        .on_close(|st: &mut StudioState| st.open_menu = None)
        .on_choose(|st: &mut StudioState, val: &str, _| {
            st.open_menu = None;
            st.selected_mic = Some(val.to_string());
            if let Some(engine) = &st.engine {
                engine.send(EngineCommand::SelectMic(Some(val.to_string())));
            }
        })
        .build(k, overlays)
        .label("Microphone source");

    let mut app_audio_options = vec![SelectOption::new("all", "Everything playing on the Mac")];
    for app in s.snap.audio_apps.iter().take(18) {
        app_audio_options.push(SelectOption::new(format!("pid:{}", app.pid), app.name.clone()));
    }
    let app_audio_select = Select::options("app-audio-select", app_audio_options)
        .current(Some(s.selected_audio_app_key.as_str()))
        .open(s.open_menu == Some(OpenMenu::AppAudio))
        .on_toggle(|st: &mut StudioState| {
            st.open_menu = if st.open_menu == Some(OpenMenu::AppAudio) {
                None
            } else {
                Some(OpenMenu::AppAudio)
            };
        })
        .on_close(|st: &mut StudioState| st.open_menu = None)
        .on_choose(|st: &mut StudioState, val: &str, _| {
            st.open_menu = None;
            st.selected_audio_app_key = val.to_string();
            let pid = val.strip_prefix("pid:").and_then(|p| p.parse::<i32>().ok());
            if let Some(engine) = &st.engine {
                engine.send(EngineCommand::SelectAudioApp(pid));
            }
        })
        .build(k, overlays)
        .label("Mac or single-app audio source");

    let mic_level = if s.demo_recording {
        0.64
    } else if s.mic_muted {
        0.0
    } else {
        s.snap.mic_level
    };
    let sys_level = if s.demo_recording {
        0.42
    } else if s.sys_muted || !s.sys_audio_enabled {
        0.0
    } else {
        s.snap.sys_level
    };

    let mic_block = col()
        .w_full()
        .gap(5.0)
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    text("Microphone")
                        .font(TextStyle::new(13.0, 600.0))
                        .color(c.text),
                )
                .child(spacer())
                .child(
                    text(format_gain_db(s.mic_volume, s.mic_muted))
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.muted),
                ),
        )
        .child(mic_select)
        .child(stereo_gradient_meter(mic_level, c))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    Button::new(if s.mic_muted { "Muted" } else { "Mute" })
                        .variant(if s.mic_muted {
                            ButtonVariant::Danger
                        } else {
                            ButtonVariant::Ghost
                        })
                        .control_size(ControlSize::Mini)
                        .on_press(|st: &mut StudioState| st.toggle_mic_mute())
                        .build(k),
                )
                .child(
                    Slider::new("mic-volume", s.mic_volume)
                        .range(0.0..=1.5)
                        .control_size(ControlSize::Small)
                        .fill()
                        .label("Microphone volume")
                        .hide_label()
                        .value_text(format_gain_db(s.mic_volume, s.mic_muted))
                        .on_change(|st: &mut StudioState, val, _| {
                            st.mic_volume = val;
                            st.sync_mic_audio();
                        })
                        .build(k),
                ),
        );

    let sys_block = col()
        .w_full()
        .gap(5.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    text("System audio")
                        .font(TextStyle::new(13.0, 600.0))
                        .color(c.text),
                )
                .child(
                    Switch::new(s.sys_audio_enabled)
                        .label("Capture Mac system audio")
                        .hide_label()
                        .on_toggle(|st: &mut StudioState| {
                            st.sys_audio_enabled = !st.sys_audio_enabled;
                            if let Some(engine) = &st.engine {
                                engine.send(EngineCommand::SetSystemAudioEnabled(
                                    st.sys_audio_enabled,
                                ));
                            }
                            st.sync_sys_audio();
                        })
                        .build(k),
                )
                .child(spacer())
                .child(
                    text(if !s.sys_audio_enabled {
                        "Off".into()
                    } else {
                        format_gain_db(s.sys_volume, s.sys_muted)
                    })
                    .font(TextStyle::new(11.5, 500.0))
                    .color(c.muted),
                ),
        )
        .child(app_audio_select)
        .child(stereo_gradient_meter(sys_level, c))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    Button::new(if s.sys_muted { "Muted" } else { "Mute" })
                        .variant(if s.sys_muted {
                            ButtonVariant::Danger
                        } else {
                            ButtonVariant::Ghost
                        })
                        .control_size(ControlSize::Mini)
                        .on_press(|st: &mut StudioState| {
                            st.sys_muted = !st.sys_muted;
                            st.sync_sys_audio();
                        })
                        .build(k),
                )
                .child(
                    Slider::new("sys-volume", s.sys_volume)
                        .range(0.0..=1.5)
                        .control_size(ControlSize::Small)
                        .fill()
                        .label("System audio volume")
                        .hide_label()
                        .value_text(format_gain_db(s.sys_volume, s.sys_muted))
                        .on_change(|st: &mut StudioState, val, _| {
                            st.sys_volume = val;
                            st.sync_sys_audio();
                        })
                        .build(k),
                ),
        );

    let mut channels = col()
        .w_full()
        .gap(12.0)
        .grow(1.0)
        .min_h(0.0)
        .child(mic_block)
        .child(Divider::horizontal().build(k))
        .child(sys_block);

    if s.snap.phone_status.connected {
        let phone_level = if s.phone_muted {
            0.0
        } else {
            s.snap.phone_level
        };
        let phone_block = col()
            .w_full()
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .child(
                        text("Phone mic")
                            .font(TextStyle::new(12.5, 600.0))
                            .color(c.text),
                    )
                    .child(spacer())
                    .child(
                        text(format_gain_db(s.phone_volume, s.phone_muted))
                            .font(TextStyle::new(11.0, 500.0))
                            .color(c.muted),
                    ),
            )
            .child(stereo_gradient_meter(phone_level, c))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        Button::new(if s.phone_muted { "Muted" } else { "Mute" })
                            .variant(if s.phone_muted {
                                ButtonVariant::Danger
                            } else {
                                ButtonVariant::Ghost
                            })
                            .control_size(ControlSize::Mini)
                            .on_press(|st: &mut StudioState| {
                                st.phone_muted = !st.phone_muted;
                                st.sync_phone_audio();
                            })
                            .build(k),
                    )
                    .child(
                        Slider::new("phone-volume", s.phone_volume)
                            .range(0.0..=1.5)
                            .control_size(ControlSize::Small)
                            .fill()
                            .label("Phone microphone volume")
                            .hide_label()
                            .value_text(format_gain_db(s.phone_volume, s.phone_muted))
                            .on_change(|st: &mut StudioState, val, _| {
                                st.phone_volume = val;
                                st.sync_phone_audio();
                            })
                            .build(k),
                    ),
            );
        channels = channels
            .child(Divider::horizontal().build(k))
            .child(phone_block);
    }

    let header = row()
        .w_full()
        .items_center()
        .child(
            text("AUDIO MIXER")
                .font(TextStyle::new(10.5, 700.0))
                .color(c.muted),
        )
        .child(spacer())
        .child(
            row()
                .gap(5.0)
                .items_center()
                .child(
                    text("WAV Stems")
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.muted),
                )
                .child(
                    Switch::new(s.prefs.separate_audio_tracks)
                        .label("Save separate WAV audio tracks alongside MP4")
                        .hide_label()
                        .on_toggle(|st: &mut StudioState| {
                            st.prefs.separate_audio_tracks = !st.prefs.separate_audio_tracks;
                            if let Some(engine) = &st.engine {
                                engine.send(EngineCommand::SetSeparateAudioTracks(
                                    st.prefs.separate_audio_tracks,
                                ));
                            }
                            st.save_preferences();
                        })
                        .build(k),
                ),
        );

    col()
        .grow(1.0)
        .h_full()
        .px(18.0)
        .py(12.0)
        .gap(10.0)
        .min_w(280.0)
        .child(header)
        .child(channels)
}

// ---------------------------------------------------------------------------
// Column 4: CONTROLS (Primary Record CTA, Pause, Replay, Options, Tech Summary)
// ---------------------------------------------------------------------------

fn controls_column(s: &StudioState, k: &Kit, c: &StudioColors) -> El {
    let is_rec = s.is_recording();
    let is_cd = s.countdown_secs.is_some();

    let primary_btn = row()
        .key("record-toggle")
        .role("button")
        .label(if is_rec {
            "Stop recording"
        } else if is_cd {
            "Cancel countdown"
        } else {
            "Start recording"
        })
        .focusable(true)
        .w_full()
        .h(40.0)
        .center()
        .gap(9.0)
        .radius(8.0)
        .fill(if is_rec {
            c.record_red
        } else {
            oklch(0.24, 0.085, 285.0)
        })
        .border(
            1.0,
            if is_rec {
                oklcha(1.0, 0.0, 0.0, 0.22)
            } else {
                c.border_active
            },
        )
        .on_press(|st: &mut StudioState| st.trigger_record_toggle())
        .child(
            el().size(11.0, 11.0)
                .radius(if is_rec { 2.0 } else { 5.5 })
                .fill(Color::WHITE),
        )
        .child(
            text(if is_rec {
                format!("Stop recording · {}", format_duration(s.elapsed_secs()))
            } else if let Some(cd) = s.countdown_secs {
                format!("Cancel ({cd}s)")
            } else {
                "Start recording".to_string()
            })
            .font(TextStyle::new(13.5, 600.0))
            .color(Color::WHITE),
        );

    let secondary_area = if is_rec {
        row()
            .key("pause-toggle")
            .role("button")
            .label(if s.is_paused() { "Resume recording" } else { "Pause recording" })
            .focusable(true)
            .w_full()
            .h(36.0)
            .center()
            .gap(8.0)
            .radius(8.0)
            .fill(c.card)
            .border(1.0, c.border)
            .on_press(|st: &mut StudioState| st.toggle_pause())
            .child(
                text(if s.is_paused() {
                    "▶  Resume recording"
                } else {
                    "❚❚  Pause recording"
                })
                .font(TextStyle::new(12.5, 600.0))
                .color(c.text),
            )
    } else if let Some(last_path) = s.snap.last_saved_path.clone() {
        row()
            .key("replay-last")
            .role("button")
            .label("Replay and trim last recording")
            .focusable(true)
            .w_full()
            .h(36.0)
            .center()
            .gap(6.0)
            .radius(8.0)
            .fill(c.card)
            .border(1.0, c.border)
            .on_press(move |st: &mut StudioState| st.open_replay(last_path.clone()))
            .child(
                text("▶  Replay & Quick Trim")
                    .font(TextStyle::new(12.5, 600.0))
                    .color(c.text),
            )
    } else {
        row()
            .w_full()
            .h(26.0)
            .center()
            .child(
                text(format!(
                    "Shortcut: {} · ~/Movies/Recordit",
                    format_hotkey_display(&s.prefs.hotkeys.record_toggle)
                ))
                .font(TextStyle::new(11.0, 400.0))
                .color(c.muted),
            )
    };

    let options_rows = col()
        .w_full()
        .gap(5.0)
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    text("3s Countdown")
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.muted),
                )
                .child(spacer())
                .child(
                    Switch::new(s.prefs.countdown_enabled)
                        .label("Toggle 3-second countdown")
                        .hide_label()
                        .on_toggle(|st: &mut StudioState| {
                            st.prefs.countdown_enabled = !st.prefs.countdown_enabled;
                            st.save_preferences();
                        })
                        .build(k),
                ),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    text("Notch Recording Bar")
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.muted),
                )
                .child(spacer())
                .child(
                    Switch::new(s.prefs.floating_pill_enabled)
                        .label("Show MacBook notch recording bar")
                        .hide_label()
                        .on_toggle(|st: &mut StudioState| {
                            st.prefs.floating_pill_enabled = !st.prefs.floating_pill_enabled;
                            st.save_preferences();
                            st.sync_status_surfaces();
                        })
                        .build(k),
                ),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    text("In-Screen Guides")
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.muted),
                )
                .child(spacer())
                .child(
                    Switch::new(s.prefs.on_screen_guides_enabled)
                        .label("Show click-through recording and safe area guides on monitor")
                        .hide_label()
                        .on_toggle(|st: &mut StudioState| st.toggle_on_screen_guides())
                        .build(k),
                ),
        );

    let bitrate_kbps = match (s.canvas.tier, s.canvas.fps.as_u32()) {
        (ResolutionTier::Uhd4k, 60) => 33600,
        (ResolutionTier::Uhd4k, _) => 24000,
        (ResolutionTier::Hd1080, 60) => 14000,
        (ResolutionTier::Hd1080, _) => 10000,
    };

    let footer = col()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            text(format!("H.264 · {bitrate_kbps} kbps · AAC 192 kbps"))
                .font(TextStyle::new(10.5, 500.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.42)),
        )
        .child(
            row()
                .key("controls-shortcuts")
                .role("button")
                .label("Open global keyboard shortcuts")
                .focusable(true)
                .px(12.0)
                .py(5.0)
                .radius(6.0)
                .hover(oklcha(1.0, 0.0, 0.0, 0.06))
                .on_press(|st: &mut StudioState| {
                    st.hotkeys_open = true;
                    st.capturing_hotkey = None;
                })
                .child(
                    text("⚙  Shortcuts & Hotkeys")
                        .font(TextStyle::new(12.0, 600.0))
                        .color(c.text),
                ),
        );

    col()
        .w(260.0)
        .h_full()
        .px(16.0)
        .py(12.0)
        .gap(10.0)
        .child(
            text("CONTROLS")
                .font(TextStyle::new(10.5, 700.0))
                .color(c.muted),
        )
        .child(primary_btn)
        .child(secondary_area)
        .child(options_rows)
        .child(spacer())
        .child(footer)
}

// ---------------------------------------------------------------------------
// Slim Bottom Telemetry Status Bar (Recording Status, Disk Size, FPS, GPU, CPU, RAM)
// ---------------------------------------------------------------------------

pub fn telemetry_status_bar(s: &StudioState, c: &StudioColors) -> El {
    let tel = s.effective_telemetry();

    let (status_dot, status_text, status_color) = if let Some(cd) = s.countdown_secs {
        (c.meter_amber, format!("Starting in {cd}s…"), c.meter_amber)
    } else if s.is_recording() && s.is_paused() {
        (
            c.meter_amber,
            format!("Paused · {}", format_duration(s.elapsed_secs())),
            c.meter_amber,
        )
    } else if s.is_recording() {
        (
            c.record_red,
            format!("Recording · {}", format_duration(s.elapsed_secs())),
            c.text,
        )
    } else {
        (oklcha(1.0, 0.0, 0.0, 0.28), "Not recording".into(), c.muted)
    };

    let dock_toggle_label = if s.prefs.dock_collapsed {
        "▴ Show Dock"
    } else {
        "▾ Hide Dock"
    };

    let mut left = row()
        .gap(8.0)
        .items_center()
        .child(
            el().key("toggle-dock-collapse")
                .role("button")
                .label(if s.prefs.dock_collapsed {
                    "Expand studio dock"
                } else {
                    "Collapse studio dock"
                })
                .focusable(true)
                .px(8.0)
                .py(3.0)
                .radius(5.0)
                .fill(c.card)
                .border(1.0, c.border)
                .hover(oklcha(1.0, 0.0, 0.0, 0.08))
                .on_press(|st: &mut StudioState| st.toggle_dock_collapsed())
                .child(
                    text(dock_toggle_label)
                        .font(TextStyle::new(10.5, 600.0))
                        .color(c.text),
                ),
        );

    // Inline quick Record/Stop button when the bottom dock is collapsed so controls stay 1 click away.
    if s.prefs.dock_collapsed {
        let is_rec = s.is_recording();
        let is_cd = s.countdown_secs.is_some();
        let rec_label = if is_cd {
            "Cancel"
        } else if is_rec {
            "■ Stop"
        } else {
            "● Record"
        };
        left = left.child(
            el().key("collapsed-rec-btn")
                .role("button")
                .label(if is_rec { "Stop recording" } else { "Start recording" })
                .focusable(true)
                .px(9.0)
                .py(3.0)
                .radius(5.0)
                .fill(if is_rec { c.record_red } else { c.card_active })
                .border(1.0, if is_rec { c.record_red } else { c.border_active })
                .on_press(|st: &mut StudioState| {
                    if st.countdown_secs.is_some() {
                        st.cancel_countdown();
                    } else {
                        st.trigger_record_toggle();
                    }
                })
                .child(
                    text(rec_label)
                        .font(TextStyle::new(10.5, 700.0))
                        .color(Color::WHITE),
                ),
        );
    }

    left = left
        .child(el().size(7.0, 7.0).radius(3.5).fill(status_dot))
        .child(
            text(status_text)
                .font(TextStyle::new(11.5, 500.0))
                .color(status_color),
        );

    if s.is_recording() || tel.recording_bytes > 0 {
        left = left
            .child(
                text("·")
                    .font(TextStyle::new(11.5, 500.0))
                    .color(oklcha(1.0, 0.0, 0.0, 0.25)),
            )
            .child(
                text(format!("Disk {}", format_bytes(tel.recording_bytes)))
                    .font(TextStyle::new(11.5, 600.0))
                    .color(if s.is_recording() { c.text } else { c.muted }),
            );
    }

    let gpu_dot = match tel.gpu_percent {
        Some(pct) if pct >= 85 => c.record_red,
        Some(pct) if pct >= 60 => c.meter_amber,
        _ => c.meter_green,
    };
    let gpu_text = match tel.gpu_percent {
        Some(pct) => format!("GPU {pct}%"),
        None => "GPU --".into(),
    };

    let right = row()
        .gap(14.0)
        .items_center()
        .child(
            text(s.canvas.fps.label())
                .font(TextStyle::new(11.5, 500.0))
                .color(c.muted),
        )
        .child(
            row()
                .gap(5.0)
                .items_center()
                .child(el().size(6.0, 6.0).radius(3.0).fill(gpu_dot))
                .child(
                    text(gpu_text)
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.muted),
                ),
        )
        .child(
            text(format!("CPU {:.1}%", tel.cpu_percent))
                .font(TextStyle::new(11.5, 500.0))
                .color(c.muted),
        )
        .child(
            text(format!("RAM {} MB", tel.ram_mb))
                .font(TextStyle::new(11.5, 500.0))
                .color(c.muted),
        );

    row()
        .key("telemetry-status-bar")
        .w_full()
        .h(30.0)
        .px(16.0)
        .items_center()
        .fill(c.bg)
        .child(left)
        .child(spacer())
        .child(right)
}
