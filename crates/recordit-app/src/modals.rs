//! Milestone 4 modal sheets:
//! 1. Phone Camera QR Pairing Modal (iPhone & Android over local Wi-Fi HTTPS/WSS)
//! 2. Instant Replay & Quick Trim Modal (hardware Rune `Player` + lossless macOS MP4 trim)

use recordit_core::format_duration;
use rune::{
    Color, El, MediaSource, Player, SurfaceFit, TextStyle, col, el, oklch, oklcha, row, spacer,
    text,
};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Divider, Kit, Slider};
use std::path::PathBuf;

use crate::StudioState;

/// Active state for the post-recording Instant Replay & Quick Trim sheet.
pub struct ReplaySession {
    pub path: PathBuf,
    pub player: Option<Player>,
    pub trim_in: f64,
    pub trim_out: f64,
    pub duration_hint: f64,
    pub trimming: bool,
    pub trim_status: Option<String>,
}

impl ReplaySession {
    pub fn open_clip(path: PathBuf) -> Self {
        let source = MediaSource::from(path.to_string_lossy().into_owned());
        let player = Player::new(source);
        player.set_looping(true);
        player.play();
        Self {
            path,
            player: Some(player),
            trim_in: 0.0,
            trim_out: 0.0,
            duration_hint: 0.0,
            trimming: false,
            trim_status: None,
        }
    }

    /// Lightweight mock session used only for headless UI snapshot testing (`--snap`).
    pub fn demo() -> Self {
        Self {
            path: PathBuf::from("~/Movies/Recordit/2026-12-15_15-30_Reels.mp4"),
            player: None,
            trim_in: 1.4,
            trim_out: 11.8,
            duration_hint: 14.0,
            trimming: false,
            trim_status: None,
        }
    }

    pub fn duration(&self) -> f64 {
        self.player
            .as_ref()
            .and_then(|p| p.duration())
            .filter(|&d| d > 0.0)
            .unwrap_or(self.duration_hint)
    }

    pub fn current_time(&self) -> f64 {
        self.player.as_ref().map(|p| p.time()).unwrap_or(4.2)
    }

    pub fn sync_duration(&mut self) {
        let dur = self.duration();
        if dur > 0.0 && self.trim_out <= 0.0 {
            self.trim_out = dur;
        }
        if dur > 0.0 {
            self.trim_in = self.trim_in.clamp(0.0, (dur - 0.1).max(0.0));
            self.trim_out = self.trim_out.clamp((self.trim_in + 0.1).min(dur), dur);
        }
    }
}

pub fn phone_qr_modal(s: &StudioState, k: &Kit) -> El {
    let panel = oklch(0.18, 0.014, 260.0);
    let card = oklch(0.22, 0.015, 260.0);
    let border = oklcha(0.95, 0.0, 0.0, 0.12);
    let accent = oklch(0.66, 0.17, 265.0);
    let green = oklch(0.73, 0.17, 150.0);
    let text_col = oklch(0.95, 0.005, 260.0);
    let muted = oklch(0.67, 0.012, 260.0);

    let ps = &s.snap.phone_status;
    let url_display = if ps.url.is_empty() {
        "Starting local Wi-Fi server…".to_string()
    } else {
        ps.url.clone()
    };

    let status_pill = if ps.connected {
        let dev = ps.device_name.as_deref().unwrap_or("Phone");
        let orient = if ps.is_portrait { "Portrait" } else { "Landscape" };
        let dims = if ps.width > 0 {
            format!(" · {}×{}", ps.width, ps.height)
        } else {
            String::new()
        };
        row()
            .px(10.0)
            .py(5.0)
            .gap(6.0)
            .items_center()
            .radius(12.0)
            .fill(oklcha(0.73, 0.17, 150.0, 0.18))
            .child(el().size(8.0, 8.0).radius(4.0).fill(green))
            .child(
                text(format!("Connected: {dev} ({orient}{dims})"))
                    .font(TextStyle::new(12.0, 600.0))
                    .color(green),
            )
    } else {
        row()
            .px(10.0)
            .py(5.0)
            .gap(6.0)
            .items_center()
            .radius(12.0)
            .fill(card)
            .border(1.0, border)
            .child(el().size(8.0, 8.0).radius(4.0).fill(accent))
            .child(
                text("Waiting for iPhone or Android to scan…")
                    .font(TextStyle::new(12.0, 500.0))
                    .color(muted),
            )
    };

    let qr_card = el()
        .key("phone-qr-card")
        .size(204.0, 204.0)
        .px(8.0)
        .py(8.0)
        .radius(12.0)
        .fill(Color::WHITE)
        .center()
        .child(
            el().size(188.0, 188.0)
                .pixels_fit(&s.phone_qr, SurfaceFit::Fit),
        );

    let dialog = col()
        .key("phone-qr-dialog")
        .role("dialog")
        .label("Connect Phone Camera over Wi-Fi")
        .modal(true, |st: &mut StudioState| st.phone_modal_open = false)
        .w(470.0)
        .px(22.0)
        .py(20.0)
        .gap(14.0)
        .radius(14.0)
        .fill(panel)
        .border(1.0, border)
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    text("Phone Wi-Fi Camera")
                        .font(TextStyle::new(16.0, 700.0))
                        .color(text_col),
                )
                .child(spacer())
                .child(Badge::new("Zero app install").variant(BadgeVariant::Neutral).build(k)),
        )
        .child(
            text("Scan this QR code with your iPhone or Android camera on the same Wi-Fi. Accept the one-time local security prompt in Safari/Chrome, then tap Start Camera Stream. Rotating your phone automatically switches between portrait and landscape.")
                .font(TextStyle::new(12.0, 400.0))
                .color(muted)
                .wrap(),
        )
        .child(col().w_full().center().gap(10.0).child(qr_card).child(status_pill))
        .child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .radius(8.0)
                .fill(card)
                .border(1.0, border)
                .items_center()
                .child(
                    text(url_display)
                        .font(TextStyle::new(12.0, 600.0))
                        .color(text_col)
                        .truncate()
                        .grow(1.0),
                ),
        )
        .child(Divider::horizontal().build(k))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    Button::new(if s.use_phone_camera {
                        "✓ Using Phone Camera"
                    } else {
                        "Switch to Phone Camera"
                    })
                    .variant(if s.use_phone_camera {
                        ButtonVariant::Neutral
                    } else {
                        ButtonVariant::Contrast
                    })
                    .control_size(ControlSize::Regular)
                    .on_press(|st: &mut StudioState| {
                        st.set_use_phone_camera(!st.use_phone_camera);
                    })
                    .build(k),
                )
                .child(spacer())
                .child(
                    Button::new("Done")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(|st: &mut StudioState| st.phone_modal_open = false)
                        .build(k),
                ),
        );

    el().key("phone-qr-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(0.58))
        .child(dialog)
}

pub fn replay_trim_modal(s: &StudioState, replay: &ReplaySession, k: &Kit) -> El {
    let panel = oklch(0.18, 0.014, 260.0);
    let card = oklch(0.22, 0.015, 260.0);
    let stage = oklch(0.10, 0.010, 260.0);
    let border = oklcha(0.95, 0.0, 0.0, 0.12);
    let accent = oklch(0.66, 0.17, 265.0);
    let green = oklch(0.73, 0.17, 150.0);
    let text_col = oklch(0.95, 0.005, 260.0);
    let muted = oklch(0.67, 0.012, 260.0);

    let dur = replay.duration().max(0.1);
    let cur = replay.current_time().clamp(0.0, dur);
    let is_playing = replay.player.as_ref().is_some_and(Player::is_playing);
    let filename = replay
        .path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Recording.mp4".into());

    let video_box = if let Some(player) = &replay.player {
        el().key("replay-video")
            .w_full()
            .h(300.0)
            .radius(10.0)
            .fill(stage)
            .clip_rounded(10.0)
            .video(player, SurfaceFit::Fit)
    } else {
        col()
            .key("replay-video-demo")
            .w_full()
            .h(300.0)
            .radius(10.0)
            .fill(stage)
            .border(1.0, border)
            .center()
            .gap(6.0)
            .child(
                text("Hardware Video Replay Ready")
                    .font(TextStyle::new(14.0, 600.0))
                    .color(text_col),
            )
            .child(
                text(filename.as_str())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(muted),
            )
    };

    let keep_len = (replay.trim_out - replay.trim_in).max(0.0);
    let mut dialog = col()
        .key("replay-trim-dialog")
        .role("dialog")
        .label("Recording Replay and Quick Trim")
        .modal(true, |st: &mut StudioState| st.close_replay())
        .w(640.0)
        .px(22.0)
        .py(18.0)
        .gap(12.0)
        .radius(14.0)
        .fill(panel)
        .border(1.0, border)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    text("Recording Saved")
                        .font(TextStyle::new(16.0, 700.0))
                        .color(text_col),
                )
                .child(
                    text(filename)
                        .font(TextStyle::new(12.0, 500.0))
                        .color(muted)
                        .truncate()
                        .grow(1.0),
                )
                .child(
                    Badge::new(format!("{keep_len:.1}s clip"))
                        .variant(BadgeVariant::Neutral)
                        .build(k),
                ),
        )
        .child(video_box)
        // Transport & scrubber
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    Button::new(if is_playing { "Pause" } else { "Play" })
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut StudioState| {
                            if let Some(r) = &st.replay
                                && let Some(p) = &r.player
                            {
                                if p.is_playing() { p.pause(); } else { p.play(); }
                            }
                        })
                        .build(k),
                )
                .child(
                    Slider::new("replay-scrub", cur as f32)
                        .range(0.0..=(dur as f32))
                        .control_size(ControlSize::Small)
                        .fill()
                        .label("Playback scrub position")
                        .hide_label()
                        .value_text(format!("{cur:.1}s"))
                        .on_change(|st: &mut StudioState, val, _| {
                            if let Some(r) = &st.replay
                                && let Some(p) = &r.player
                            {
                                p.seek_fast(f64::from(val));
                            }
                        })
                        .build(k),
                )
                .child(
                    text(format!(
                        "{} / {}",
                        format_duration(cur as u64),
                        format_duration(dur as u64)
                    ))
                    .font(TextStyle::new(11.5, 600.0))
                    .color(muted),
                ),
        )
        // Quick Trim In / Out sliders
        .child(
            col()
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(8.0)
                .radius(10.0)
                .fill(card)
                .border(1.0, border)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(
                            text("Quick Trim (Lossless)")
                                .font(TextStyle::new(12.0, 600.0))
                                .color(accent),
                        )
                        .child(spacer())
                        .child(
                            text(format!(
                                "In {:.1}s  →  Out {:.1}s",
                                replay.trim_in, replay.trim_out
                            ))
                            .font(TextStyle::new(11.5, 600.0))
                            .color(text_col),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .items_center()
                        .child(
                            text("Start")
                                .font(TextStyle::new(11.5, 500.0))
                                .color(muted)
                                .w(36.0),
                        )
                        .child(
                            Slider::new("trim-in", replay.trim_in as f32)
                                .range(0.0..=(dur as f32))
                                .control_size(ControlSize::Small)
                                .fill()
                                .label("Trim start point")
                                .hide_label()
                                .on_change(|st: &mut StudioState, val, _| {
                                    if let Some(r) = st.replay.as_mut() {
                                        let v = f64::from(val);
                                        r.trim_in = v.min((r.trim_out - 0.1).max(0.0));
                                    }
                                })
                                .build(k),
                        )
                        .child(
                            Button::new("Set Here")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(|st: &mut StudioState| {
                                    if let Some(r) = st.replay.as_mut() {
                                        let t = r.current_time();
                                        r.trim_in = t.min((r.trim_out - 0.1).max(0.0));
                                    }
                                })
                                .build(k),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .items_center()
                        .child(
                            text("End")
                                .font(TextStyle::new(11.5, 500.0))
                                .color(muted)
                                .w(36.0),
                        )
                        .child(
                            Slider::new("trim-out", replay.trim_out as f32)
                                .range(0.0..=(dur as f32))
                                .control_size(ControlSize::Small)
                                .fill()
                                .label("Trim end point")
                                .hide_label()
                                .on_change(|st: &mut StudioState, val, _| {
                                    if let Some(r) = st.replay.as_mut() {
                                        let v = f64::from(val);
                                        r.trim_out = v.max(r.trim_in + 0.1);
                                    }
                                })
                                .build(k),
                        )
                        .child(
                            Button::new("Set Here")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(|st: &mut StudioState| {
                                    if let Some(r) = st.replay.as_mut() {
                                        let t = r.current_time();
                                        r.trim_out = t.max(r.trim_in + 0.1);
                                    }
                                })
                                .build(k),
                        ),
                ),
        );

    if let Some(msg) = &replay.trim_status {
        dialog = dialog.child(
            text(msg.as_str())
                .font(TextStyle::new(12.0, 600.0))
                .color(green),
        );
    }

    let _ = s;
    dialog = dialog.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                Button::new("Reveal in Finder")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(|st: &mut StudioState| st.reveal_replay_in_finder())
                    .build(k),
            )
            .child(spacer())
            .child(
                Button::new(if replay.trimming {
                    "Trimming…"
                } else {
                    "Save Trimmed Copy"
                })
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Regular)
                .on_press(|st: &mut StudioState| st.export_trimmed_copy())
                .build(k),
            )
            .child(
                Button::new("Done")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(|st: &mut StudioState| st.close_replay())
                    .build(k),
            ),
    );

    el().key("replay-trim-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(0.62))
        .child(dialog)
}
