//! Global background shortcut manager (macOS Carbon RegisterEventHotKey via Rune)
//! and customizable Hotkeys modal UI.

use recordit_core::{HotkeyConfig, format_hotkey_display};
use rune::{
    AppHandle, Color, El, Key, KeyEvent, Shortcut, ShortcutId, TextStyle, col, el, oklch, oklcha,
    row, spacer, text,
};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Divider, Kit};

use crate::StudioState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyAction {
    RecordToggle,
    PauseToggle,
    MuteMic,
    NextScene,
    Scene1,
    Scene2,
    Scene3,
}

impl HotkeyAction {
    pub const ALL: &'static [HotkeyAction] = &[
        HotkeyAction::RecordToggle,
        HotkeyAction::PauseToggle,
        HotkeyAction::MuteMic,
        HotkeyAction::NextScene,
        HotkeyAction::Scene1,
        HotkeyAction::Scene2,
        HotkeyAction::Scene3,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::RecordToggle => "Start / Stop Recording",
            Self::PauseToggle => "Pause / Resume Recording",
            Self::MuteMic => "Mute / Unmute Microphone",
            Self::NextScene => "Cycle Next Scene",
            Self::Scene1 => "Switch to Scene 1",
            Self::Scene2 => "Switch to Scene 2",
            Self::Scene3 => "Switch to Scene 3",
        }
    }

    pub fn get(self, cfg: &HotkeyConfig) -> &str {
        match self {
            Self::RecordToggle => &cfg.record_toggle,
            Self::PauseToggle => &cfg.pause_toggle,
            Self::MuteMic => &cfg.mute_mic,
            Self::NextScene => &cfg.next_scene,
            Self::Scene1 => &cfg.scene_1,
            Self::Scene2 => &cfg.scene_2,
            Self::Scene3 => &cfg.scene_3,
        }
    }

    pub fn set(self, cfg: &mut HotkeyConfig, value: String) {
        match self {
            Self::RecordToggle => cfg.record_toggle = value,
            Self::PauseToggle => cfg.pause_toggle = value,
            Self::MuteMic => cfg.mute_mic = value,
            Self::NextScene => cfg.next_scene = value,
            Self::Scene1 => cfg.scene_1 = value,
            Self::Scene2 => cfg.scene_2 = value,
            Self::Scene3 => cfg.scene_3 = value,
        }
    }
}

/// Converts a Rune `KeyEvent` captured while recording a new binding into an accelerator string.
/// Returns `None` if no primary modifier (`⌘`, `⌃`, `⌥`) is held or key isn't bindable.
pub fn key_event_to_accelerator(event: &KeyEvent) -> Option<String> {
    if !(event.mods.cmd || event.mods.ctrl || event.mods.alt) {
        return None;
    }
    let key_part = match &event.key {
        Key::Text(s) if s.len() == 1 => {
            let ch = s.chars().next()?;
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase().to_string()
            } else {
                return None;
            }
        }
        _ => return None,
    };

    let mut parts: Vec<&str> = Vec::new();
    if event.mods.ctrl {
        parts.push("ctrl");
    }
    if event.mods.alt {
        parts.push("alt");
    }
    if event.mods.shift {
        parts.push("shift");
    }
    if event.mods.cmd {
        parts.push("cmd");
    }
    let mut out = parts.join("+");
    if !out.is_empty() {
        out.push('+');
    }
    out.push_str(&key_part);
    // Validate with Rune's own Shortcut parser.
    out.parse::<Shortcut>().ok()?;
    Some(out)
}

/// Unregisters previous global shortcuts and registers the current `HotkeyConfig` on the OS.
pub fn sync_global_shortcuts(
    handle: &AppHandle<StudioState>,
    registered: &mut Vec<ShortcutId>,
    cfg: &HotkeyConfig,
) -> Option<String> {
    for id in registered.drain(..) {
        let _ = handle.unregister_shortcut(id);
    }

    let mut first_error: Option<String> = None;

    let bindings: [(HotkeyAction, fn(&mut StudioState, &mut rune::Tx)); 7] = [
        (HotkeyAction::RecordToggle, |s, _| s.trigger_record_toggle()),
        (HotkeyAction::PauseToggle, |s, _| s.toggle_pause()),
        (HotkeyAction::MuteMic, |s, _| s.toggle_mic_mute()),
        (HotkeyAction::NextScene, |s, _| s.cycle_next_scene()),
        (HotkeyAction::Scene1, |s, _| s.select_scene_by_index(0)),
        (HotkeyAction::Scene2, |s, _| s.select_scene_by_index(1)),
        (HotkeyAction::Scene3, |s, _| s.select_scene_by_index(2)),
    ];

    for (action, cb) in bindings {
        let raw = action.get(cfg);
        match raw.parse::<Shortcut>() {
            Ok(shortcut) => match handle.register_shortcut(shortcut, cb) {
                Ok(id) => registered.push(id),
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(format!(
                            "Could not bind {} ({}): {e}",
                            action.label(),
                            format_hotkey_display(raw)
                        ));
                    }
                }
            },
            Err(_) => {
                if first_error.is_none() {
                    first_error = Some(format!("Invalid shortcut for {}", action.label()));
                }
            }
        }
    }

    first_error
}

/// Renders the customizable Global Hotkeys modal sheet.
pub fn hotkeys_modal(s: &StudioState, k: &Kit) -> El {
    let panel = oklch(0.18, 0.014, 260.0);
    let card = oklch(0.22, 0.015, 260.0);
    let border = oklcha(0.95, 0.0, 0.0, 0.12);
    let accent = oklch(0.66, 0.17, 265.0);
    let text_col = oklch(0.95, 0.005, 260.0);
    let muted = oklch(0.67, 0.012, 260.0);
    let amber = oklch(0.78, 0.16, 75.0);

    let mut rows = col().w_full().gap(6.0);
    for &action in HotkeyAction::ALL {
        let capturing = s.capturing_hotkey == Some(action);
        let current = action.get(&s.prefs.hotkeys);
        let display = if capturing {
            "Press chord (⌘/⌥/⌃ + key)…".to_string()
        } else {
            format_hotkey_display(current)
        };

        let item = row()
            .key(format!("hotkey-row-{:?}", action))
            .w_full()
            .px(12.0)
            .py(8.0)
            .items_center()
            .radius(8.0)
            .fill(card)
            .border(1.0, if capturing { accent } else { border })
            .child(
                text(action.label())
                    .font(TextStyle::new(13.0, 500.0))
                    .color(text_col),
            )
            .child(spacer())
            .child(
                el().key(format!("hotkey-bind-{:?}", action))
                    .role("button")
                    .label(format!("Rebind {}", action.label()))
                    .focusable(true)
                    .px(10.0)
                    .py(4.0)
                    .radius(6.0)
                    .fill(if capturing {
                        oklcha(0.66, 0.17, 265.0, 0.25)
                    } else {
                        oklcha(1.0, 0.0, 0.0, 0.06)
                    })
                    .on_press(move |st: &mut StudioState| {
                        st.capturing_hotkey = if st.capturing_hotkey == Some(action) {
                            None
                        } else {
                            Some(action)
                        };
                    })
                    .child(
                        text(display)
                            .font(TextStyle::new(12.0, 600.0))
                            .color(if capturing { accent } else { text_col }),
                    ),
            );
        rows = rows.child(item);
    }

    let mut dialog = col()
        .key("hotkeys-dialog")
        .role("dialog")
        .label("Global Keyboard Shortcuts")
        .modal(true, |st: &mut StudioState| {
            st.capturing_hotkey = None;
            st.hotkeys_open = false;
        })
        .w(460.0)
        .px(20.0)
        .py(18.0)
        .gap(12.0)
        .radius(14.0)
        .fill(panel)
        .border(1.0, border)
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    text("Global Keyboard Shortcuts")
                        .font(TextStyle::new(16.0, 700.0))
                        .color(text_col),
                )
                .child(spacer())
                .child(Badge::new("Works in background").variant(BadgeVariant::Neutral).build(k)),
        )
        .child(
            text("Click any shortcut and press a new chord with ⌘, ⌥, or ⌃. Changes apply system-wide immediately.")
                .font(TextStyle::new(12.0, 400.0))
                .color(muted)
                .wrap(),
        )
        .child(Divider::horizontal().build(k))
        .child(rows);

    if let Some(err) = &s.hotkey_error {
        dialog = dialog.child(
            text(err.as_str())
                .font(TextStyle::new(11.5, 500.0))
                .color(amber)
                .wrap(),
        );
    }

    dialog = dialog.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                Button::new("Reset Defaults")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|st: &mut StudioState| {
                        st.prefs.hotkeys = HotkeyConfig::default();
                        st.capturing_hotkey = None;
                        st.rebind_global_shortcuts();
                        st.save_preferences();
                    })
                    .build(k),
            )
            .child(spacer())
            .child(
                Button::new("Done")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Regular)
                    .on_press(|st: &mut StudioState| {
                        st.capturing_hotkey = None;
                        st.hotkeys_open = false;
                    })
                    .build(k),
            ),
    );

    el().key("hotkeys-backdrop")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(0.55))
        .child(dialog)
}
