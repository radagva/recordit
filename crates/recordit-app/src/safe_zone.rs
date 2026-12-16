//! Realistic preview-only platform UI safe-zone overlays (Instagram Reels, TikTok,
//! YouTube Shorts, YouTube Video player, Instagram 4:5 / 1:1 feed, and Custom rule-of-thirds).
//!
//! Rendered strictly in the Rune preview UI (never passed to the compositor or MP4 encoder),
//! so creators can frame faces, subtitles, and overlays around real platform chrome with
//! zero compositor CPU cost and zero chance of appearing in recorded videos.

use recordit_core::{PresetKind, SafeZoneMargins};
use rune::{Color, El, TextStyle, col, el, oklch, oklcha, row, spacer, text};

/// Label shown in the stage badge when platform safe-zone guides are enabled.
pub fn safe_zone_badge_label(preset: PresetKind) -> &'static str {
    match preset {
        PresetKind::InstagramReels => "Reels UI guide (preview only)",
        PresetKind::TikTok => "TikTok UI guide (preview only)",
        PresetKind::YouTubeShorts => "Shorts UI guide (preview only)",
        PresetKind::YouTubeVideo => "YouTube player guide (preview only)",
        PresetKind::InstagramPortrait => "IG Post UI guide (preview only)",
        PresetKind::Square => "Square feed guide (preview only)",
        PresetKind::Custom => "Title-safe & thirds guide (preview only)",
    }
}

/// Builds a non-interactive, proportionally scaled translucent platform UI overlay
/// sized to match `frame_w × frame_h` inside the preview canvas.
pub fn platform_safe_zone_overlay(preset: PresetKind, frame_w: f32, frame_h: f32) -> El {
    let mut root = el()
        .key("platform-safe-zone-overlay")
        .absolute(0.0, 0.0)
        .w(frame_w)
        .h(frame_h);

    // Subtle shaded margin bands + crisp safe-area outline so the unobstructed zone is clear.
    if let Some(sz) = preset.safe_zone() {
        root = root.child(safe_zone_bands(sz, frame_w, frame_h));
    }

    let chrome = match preset {
        PresetKind::InstagramReels => instagram_reels_chrome(frame_w, frame_h),
        PresetKind::TikTok => tiktok_chrome(frame_w, frame_h),
        PresetKind::YouTubeShorts => youtube_shorts_chrome(frame_w, frame_h),
        PresetKind::YouTubeVideo => youtube_video_chrome(frame_w, frame_h),
        PresetKind::InstagramPortrait | PresetKind::Square => ig_feed_chrome(frame_w, frame_h),
        PresetKind::Custom => custom_thirds_guide(frame_w, frame_h),
    };

    root.child(chrome)
}

/// Draws subtle shaded bands over the blocked margin zones + a clean inner safe-area frame.
fn safe_zone_bands(sz: SafeZoneMargins, w: f32, h: f32) -> El {
    let tint = oklcha(0.04, 0.01, 270.0, 0.24);
    let top_h = (sz.top * h).round();
    let bot_h = (sz.bottom * h).round();
    let left_w = (sz.left * w).round();
    let right_w = (sz.right * w).round();
    let mid_h = (h - top_h - bot_h).max(0.0);
    let safe_w = (w - left_w - right_w).max(0.0);

    el().absolute(0.0, 0.0)
        .w(w)
        .h(h)
        // Top unsafe band
        .child(el().absolute(0.0, 0.0).w(w).h(top_h).fill(tint))
        // Bottom unsafe band
        .child(el().absolute(0.0, h - bot_h).w(w).h(bot_h).fill(tint))
        // Left unsafe band (between top and bottom)
        .child(el().absolute(0.0, top_h).w(left_w).h(mid_h).fill(tint))
        // Right unsafe band (between top and bottom)
        .child(
            el().absolute(w - right_w, top_h)
                .w(right_w)
                .h(mid_h)
                .fill(tint),
        )
        // Clean translucent hairline bounding the safe content box
        .child(
            el().absolute(left_w, top_h)
                .w(safe_w)
                .h(mid_h)
                .radius(4.0)
                .border(1.0, oklcha(1.0, 0.0, 0.0, 0.22)),
        )
}

/// Compact vertical action button (icon circle + count label) used in Reels / TikTok / Shorts.
fn vertical_action_item(glyph: &'static str, count: &'static str, s: f32) -> El {
    let circle_sz = (20.0 * s).round();
    let icon_px = (10.5 * s).clamp(8.5, 16.0);
    let count_px = (7.5 * s).clamp(6.5, 11.5);
    col()
        .items_center()
        .gap((2.0 * s).max(1.0))
        .child(
            el().size(circle_sz, circle_sz)
                .radius(circle_sz * 0.5)
                .fill(oklcha(0.08, 0.01, 270.0, 0.42))
                .border(0.75, oklcha(1.0, 0.0, 0.0, 0.16))
                .center()
                .child(
                    text(glyph)
                        .font(TextStyle::new(icon_px, 600.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.86)),
                ),
        )
        .child(
            text(count)
                .font(TextStyle::new(count_px, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.78)),
        )
}

// ---------------------------------------------------------------------------
// 1. Instagram Reels (9:16) — updated 2026 UI:
//    Top: `+   Reels  Friends [avatars]`
//    Right: Heart, Comment, Repost, Share, Bookmark, `=` menu
//    Bottom-left: Avatar + @creator + Follow pill, caption/audio, `See more`
// ---------------------------------------------------------------------------

fn instagram_reels_chrome(w: f32, h: f32) -> El {
    let s = (h / 380.0).clamp(0.74, 1.45);
    let pad = (9.0 * s).round();
    let right_col_w = (w * 0.165).max(30.0);
    let caption_max_w = (w - right_col_w - pad * 1.8).max(60.0);
    let avatar_sz = (17.0 * s).round();
    let friend_sz = (11.0 * s).round();

    let top_bar = row()
        .absolute(0.0, 0.0)
        .w(w)
        .h((h * 0.095).round())
        .px(pad)
        .items_center()
        .child(
            text("+")
                .font(TextStyle::new(15.0 * s, 400.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.85)),
        )
        .child(spacer())
        .child(
            row()
                .gap((7.0 * s).round())
                .items_center()
                .child(
                    text("Reels")
                        .font(TextStyle::new(11.0 * s, 700.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.90)),
                )
                .child(
                    text("Friends")
                        .font(TextStyle::new(11.0 * s, 500.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.56)),
                )
                .child(
                    row()
                        .items_center()
                        .gap(1.5)
                        .child(
                            el().size(friend_sz, friend_sz)
                                .radius(friend_sz * 0.5)
                                .fill(oklcha(0.60, 0.14, 240.0, 0.78))
                                .border(0.8, oklcha(1.0, 0.0, 0.0, 0.65)),
                        )
                        .child(
                            el().size(friend_sz, friend_sz)
                                .radius(friend_sz * 0.5)
                                .fill(oklcha(0.65, 0.16, 330.0, 0.78))
                                .border(0.8, oklcha(1.0, 0.0, 0.0, 0.65)),
                        ),
                ),
        )
        .child(spacer())
        .child(el().w((12.0 * s).round()).h(1.0));

    // Updated Reels right action stack (Heart, Comment, Repost, Share, Bookmark, `=`)
    let action_stack = col()
        .absolute(w - right_col_w, h * 0.48)
        .w(right_col_w)
        .h(h * 0.49)
        .items_center()
        .justify_end()
        .gap((5.0 * s).round())
        .child(vertical_action_item("♡", "17.1K", s))
        .child(vertical_action_item("◯", "376", s))
        .child(vertical_action_item("↻", "851", s))
        .child(vertical_action_item("➤", "7.9K", s))
        .child(vertical_action_item("⚑", "1.9K", s))
        .child(
            text("=")
                .font(TextStyle::new(11.0 * s, 700.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.78)),
        );

    // Strictly inside bottom 22% unsafe band (safe box ends at 0.78 * h)
    let bottom_left = col()
        .absolute(pad, h * 0.805)
        .w(caption_max_w)
        .gap((3.5 * s).round())
        .child(
            row()
                .gap((5.0 * s).round())
                .items_center()
                .child(
                    el().size(avatar_sz, avatar_sz)
                        .radius(avatar_sz * 0.5)
                        .gradient(
                            oklcha(0.68, 0.18, 340.0, 0.80),
                            oklcha(0.75, 0.17, 55.0, 0.80),
                        )
                        .border(1.1, oklcha(1.0, 0.0, 0.0, 0.82)),
                )
                .child(
                    text("@creator")
                        .font(TextStyle::new(8.5 * s, 700.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.88)),
                )
                .child(
                    el().px((5.5 * s).round())
                        .py((1.5 * s).max(1.0))
                        .radius(4.0 * s)
                        .border(0.9, oklcha(1.0, 0.0, 0.0, 0.72))
                        .child(
                            text("Follow")
                                .font(TextStyle::new(7.2 * s, 600.0))
                                .color(oklcha(1.0, 0.0, 0.0, 0.86)),
                        ),
                ),
        )
        .child(
            row()
                .gap((3.5 * s).round())
                .items_center()
                .child(
                    text("♫")
                        .font(TextStyle::new(7.5 * s, 700.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.80)),
                )
                .child(
                    text("Original audio · creator")
                        .font(TextStyle::new(7.2 * s, 500.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.76))
                        .truncate(),
                ),
        )
        .child(
            text("See more")
                .font(TextStyle::new(7.2 * s, 500.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.58)),
        );

    let progress_bar = row()
        .absolute(0.0, h - 2.5)
        .w(w)
        .h(2.0)
        .fill(oklcha(1.0, 0.0, 0.0, 0.16))
        .child(el().w(w * 0.30).h(2.0).fill(oklcha(1.0, 0.0, 0.0, 0.65)));

    el().absolute(0.0, 0.0)
        .w(w)
        .h(h)
        .child(top_bar)
        .child(action_stack)
        .child(bottom_left)
        .child(progress_bar)
}

// ---------------------------------------------------------------------------
// 2. TikTok (9:16) — updated 2026 UI:
//    Top: `Community  Following  For You  ⌕`
//    Right: Creator `+` avatar, Heart, Comment, Bookmark, Share, Audio disc
//    Bottom-left: Badge pill, `@creator`, caption + hashtags, `⌕ Search · topic ›` bar
// ---------------------------------------------------------------------------

fn tiktok_chrome(w: f32, h: f32) -> El {
    let s = (h / 380.0).clamp(0.74, 1.45);
    let pad = (8.5 * s).round();
    let right_col_w = (w * 0.175).max(32.0);
    let caption_max_w = (w - right_col_w - pad * 1.8).max(60.0);
    let avatar_sz = (20.0 * s).round();
    let disc_sz = (18.0 * s).round();

    let top_tabs = row()
        .absolute(0.0, 0.0)
        .w(w)
        .h((h * 0.095).round())
        .px(pad)
        .items_center()
        .child(spacer())
        .child(
            row()
                .gap((6.5 * s).round())
                .items_center()
                .child(
                    text("Community")
                        .font(TextStyle::new(8.2 * s, 500.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.50)),
                )
                .child(
                    text("Following")
                        .font(TextStyle::new(8.2 * s, 500.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.56)),
                )
                .child(
                    col()
                        .items_center()
                        .gap(1.5)
                        .child(
                            text("For You")
                                .font(TextStyle::new(8.6 * s, 700.0))
                                .color(oklcha(1.0, 0.0, 0.0, 0.92)),
                        )
                        .child(
                            el().w((14.0 * s).round())
                                .h(1.8)
                                .radius(1.0)
                                .fill(oklcha(1.0, 0.0, 0.0, 0.88)),
                        ),
                ),
        )
        .child(spacer())
        .child(
            text("⌕")
                .font(TextStyle::new(12.0 * s, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.84)),
        );

    let profile_badge = col()
        .items_center()
        .child(
            el().size(avatar_sz, avatar_sz)
                .radius(avatar_sz * 0.5)
                .gradient(
                    oklcha(0.65, 0.16, 200.0, 0.80),
                    oklcha(0.55, 0.20, 355.0, 0.80),
                )
                .border(1.2, oklcha(1.0, 0.0, 0.0, 0.85)),
        )
        .child(
            el().size((8.5 * s).round(), (8.5 * s).round())
                .radius(4.25 * s)
                .fill(oklcha(0.62, 0.24, 18.0, 0.94))
                .center()
                .child(
                    text("+")
                        .font(TextStyle::new(7.0 * s, 800.0))
                        .color(Color::WHITE),
                ),
        );

    let vinyl_disc = el()
        .size(disc_sz, disc_sz)
        .radius(disc_sz * 0.5)
        .fill(oklcha(0.14, 0.01, 260.0, 0.85))
        .border(2.0, oklcha(0.32, 0.02, 260.0, 0.85))
        .center()
        .child(
            el().size((6.5 * s).round(), (6.5 * s).round())
                .radius(3.25 * s)
                .fill(oklcha(0.64, 0.21, 285.0, 0.85)),
        );

    let action_stack = col()
        .absolute(w - right_col_w, h * 0.42)
        .w(right_col_w)
        .h(h * 0.49)
        .items_center()
        .justify_end()
        .gap((4.5 * s).round())
        .child(profile_badge)
        .child(vertical_action_item("♥", "154K", s))
        .child(vertical_action_item("●", "15.6K", s))
        .child(vertical_action_item("⚑", "19.6K", s))
        .child(vertical_action_item("↪", "17.5K", s))
        .child(vinyl_disc);

    // Strictly inside bottom 25% unsafe band (safe box ends at 0.75 * h)
    let bottom_left = col()
        .absolute(pad, h * 0.77)
        .w(caption_max_w)
        .gap((3.0 * s).round())
        .child(
            row()
                .px((5.0 * s).round())
                .py((1.5 * s).max(1.0))
                .radius(4.0 * s)
                .fill(oklcha(0.06, 0.0, 0.0, 0.46))
                .gap((3.5 * s).round())
                .items_center()
                .child(
                    text("✦")
                        .font(TextStyle::new(7.0 * s, 700.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.82)),
                )
                .child(
                    text("Template / effect tag")
                        .font(TextStyle::new(6.8 * s, 500.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.76))
                        .truncate(),
                ),
        )
        .child(
            text("@creator")
                .font(TextStyle::new(9.0 * s, 700.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.90)),
        )
        .child(
            text("Caption text #foryou #tiktok")
                .font(TextStyle::new(7.6 * s, 500.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.80))
                .truncate(),
        );

    // Bottom related-search strip introduced in current TikTok UI
    let search_strip = row()
        .absolute(0.0, h - (22.0 * s).round())
        .w(w)
        .h((22.0 * s).round())
        .px(pad)
        .gap((4.0 * s).round())
        .items_center()
        .fill(oklcha(0.06, 0.0, 0.0, 0.62))
        .child(
            text("⌕")
                .font(TextStyle::new(8.5 * s, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.82)),
        )
        .child(
            text("Search · related topic")
                .font(TextStyle::new(7.4 * s, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.80))
                .truncate()
                .grow(1.0),
        )
        .child(
            text("›")
                .font(TextStyle::new(9.0 * s, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.65)),
        );

    el().absolute(0.0, 0.0)
        .w(w)
        .h(h)
        .child(top_tabs)
        .child(action_stack)
        .child(bottom_left)
        .child(search_strip)
}

// ---------------------------------------------------------------------------
// 3. YouTube Shorts (9:16) — updated 2026 UI:
//    Top: `←        ⌕   •••`
//    Right: Heart, Comment, Bookmark, Share, Remix, Sound square thumbnail
//    Bottom-left: Avatar + @channel + white Subscribe pill, title + #shorts, `▶ Audio pill`
//    Bottom edge: Red Shorts progress scrubber
// ---------------------------------------------------------------------------

fn youtube_shorts_chrome(w: f32, h: f32) -> El {
    let s = (h / 380.0).clamp(0.74, 1.45);
    let pad = (9.0 * s).round();
    let right_col_w = (w * 0.175).max(32.0);
    let caption_max_w = (w - right_col_w - pad * 1.8).max(60.0);
    let avatar_sz = (17.0 * s).round();
    let thumb_sz = (17.0 * s).round();

    let top_bar = row()
        .absolute(0.0, 0.0)
        .w(w)
        .h((h * 0.095).round())
        .px(pad)
        .items_center()
        .child(
            text("←")
                .font(TextStyle::new(13.0 * s, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.86)),
        )
        .child(spacer())
        .child(
            row()
                .gap((9.0 * s).round())
                .items_center()
                .child(
                    text("⌕")
                        .font(TextStyle::new(12.0 * s, 600.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.84)),
                )
                .child(
                    text("•••")
                        .font(TextStyle::new(10.0 * s, 700.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.84)),
                ),
        );

    // Updated Shorts right stack: Heart, Comment, Bookmark, Share, Remix, Sound thumbnail
    let action_stack = col()
        .absolute(w - right_col_w, h * 0.43)
        .w(right_col_w)
        .h(h * 0.53)
        .items_center()
        .justify_end()
        .gap((5.0 * s).round())
        .child(vertical_action_item("♡", "29K", s))
        .child(vertical_action_item("◯", "769", s))
        .child(vertical_action_item("⚑", "4.0K", s))
        .child(vertical_action_item("↪", "Share", s))
        .child(vertical_action_item("↻", "Remix", s))
        .child(
            el().size(thumb_sz, thumb_sz)
                .radius(4.0 * s)
                .fill(oklcha(0.55, 0.20, 25.0, 0.80))
                .border(1.2, oklcha(1.0, 0.0, 0.0, 0.80)),
        );

    // Strictly inside bottom 24% unsafe band (safe box ends at 0.76 * h)
    let bottom_left = col()
        .absolute(pad, h * 0.785)
        .w(caption_max_w)
        .gap((3.5 * s).round())
        .child(
            row()
                .gap((4.5 * s).round())
                .items_center()
                .child(
                    el().size(avatar_sz, avatar_sz)
                        .radius(avatar_sz * 0.5)
                        .fill(oklcha(0.58, 0.22, 25.0, 0.85))
                        .border(1.0, oklcha(1.0, 0.0, 0.0, 0.78)),
                )
                .child(
                    text("@channel")
                        .font(TextStyle::new(8.2 * s, 700.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.90)),
                )
                .child(
                    el().px((6.0 * s).round())
                        .py((1.8 * s).max(1.2))
                        .radius(10.0 * s)
                        .fill(oklcha(1.0, 0.0, 0.0, 0.90))
                        .child(
                            text("Subscribe")
                                .font(TextStyle::new(7.0 * s, 700.0))
                                .color(oklch(0.10, 0.0, 0.0)),
                        ),
                ),
        )
        .child(
            text("Short title & hashtags #shorts")
                .font(TextStyle::new(7.8 * s, 500.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.84))
                .truncate(),
        )
        .child(
            row()
                .px((6.0 * s).round())
                .py((2.0 * s).max(1.2))
                .radius(8.0 * s)
                .fill(oklcha(0.05, 0.0, 0.0, 0.56))
                .gap((4.0 * s).round())
                .items_center()
                .child(
                    text("▶")
                        .font(TextStyle::new(6.8 * s, 700.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.84)),
                )
                .child(
                    text("Related video / audio track…")
                        .font(TextStyle::new(6.8 * s, 500.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.80))
                        .truncate(),
                ),
        );

    let red_progress = row()
        .absolute(0.0, h - 2.5)
        .w(w)
        .h(2.5)
        .fill(oklcha(1.0, 0.0, 0.0, 0.22))
        .child(
            el().w(w * 0.36)
                .h(2.5)
                .fill(oklcha(0.60, 0.25, 25.0, 0.92)),
        );

    el().absolute(0.0, 0.0)
        .w(w)
        .h(h)
        .child(top_bar)
        .child(action_stack)
        .child(bottom_left)
        .child(red_progress)
}

// ---------------------------------------------------------------------------
// 4. YouTube Video Player (16:9)
// ---------------------------------------------------------------------------

fn youtube_video_chrome(w: f32, h: f32) -> El {
    let s = (h / 380.0).clamp(0.78, 1.45);
    let pad = (14.0 * s).round();
    let yt_red = oklcha(0.58, 0.25, 25.0, 0.90);

    // Subtle top title bar sitting strictly inside the top 11% unsafe band
    let top_bar = row()
        .absolute(0.0, 0.0)
        .w(w)
        .h((h * 0.105).round())
        .px(pad)
        .items_center()
        .child(
            text("Video Title — Channel Name")
                .font(TextStyle::new(11.0 * s, 500.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.56)),
        )
        .child(spacer())
        .child(
            row()
                .gap((10.0 * s).round())
                .items_center()
                .child(
                    text("◷  Watch later")
                        .font(TextStyle::new(9.0 * s, 500.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.50)),
                )
                .child(
                    text("↪  Share")
                        .font(TextStyle::new(9.0 * s, 500.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.50)),
                ),
        );

    // Channel subscribe watermark sitting strictly inside the bottom 18% & right 8% unsafe corner
    let wm_sz = (24.0 * s).round();
    let bar_h = (36.0 * s).round();
    let watermark = el()
        .absolute(w - pad - wm_sz, (h - bar_h - wm_sz - (5.0 * s).round()).max(h * 0.825))
        .size(wm_sz, wm_sz)
        .radius(4.5 * s)
        .fill(oklcha(0.10, 0.01, 270.0, 0.44))
        .border(1.0, oklcha(1.0, 0.0, 0.0, 0.30))
        .center()
        .child(
            text("SUB")
                .font(TextStyle::new(6.2 * s, 700.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.72)),
        );

    // Bottom YouTube player bar: scrubber timeline + transport/settings icons
    let thumb_sz = (8.5 * s).round();
    let track_w = (w - pad * 2.0).max(40.0);
    let watched_w = track_w * 0.36;

    let scrubber = el()
        .w(track_w)
        .h(thumb_sz)
        .child(
            row()
                .absolute(0.0, (thumb_sz - 3.0) * 0.5)
                .w(track_w)
                .h(3.0)
                .radius(1.5)
                .fill(oklcha(1.0, 0.0, 0.0, 0.24))
                .child(el().w(watched_w).h(3.0).radius(1.5).fill(yt_red)),
        )
        .child(
            el().absolute((watched_w - thumb_sz * 0.5).max(0.0), 0.0)
                .size(thumb_sz, thumb_sz)
                .radius(thumb_sz * 0.5)
                .fill(yt_red),
        );

    let controls = row()
        .w_full()
        .items_center()
        .gap((11.0 * s).round())
        .child(
            text("▶")
                .font(TextStyle::new(11.0 * s, 700.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.84)),
        )
        .child(
            text("⏭")
                .font(TextStyle::new(10.5 * s, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.74)),
        )
        .child(
            row()
                .gap((4.0 * s).round())
                .items_center()
                .child(
                    text("♪")
                        .font(TextStyle::new(10.5 * s, 600.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.76)),
                )
                .child(
                    el().w((26.0 * s).round())
                        .h(2.5)
                        .radius(1.5)
                        .fill(oklcha(1.0, 0.0, 0.0, 0.26))
                        .child(
                            el().w((18.0 * s).round())
                                .h(2.5)
                                .radius(1.5)
                                .fill(oklcha(1.0, 0.0, 0.0, 0.78)),
                        ),
                ),
        )
        .child(
            text("03:42 / 10:18")
                .font(TextStyle::new(9.5 * s, 500.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.74)),
        )
        .child(spacer())
        .child(
            el().px((4.0 * s).round())
                .py(1.0)
                .radius(2.5)
                .border(0.9, oklcha(1.0, 0.0, 0.0, 0.70))
                .child(
                    text("CC")
                        .font(TextStyle::new(7.5 * s, 700.0))
                        .color(oklcha(1.0, 0.0, 0.0, 0.78)),
                ),
        )
        .child(
            text("⚙")
                .font(TextStyle::new(11.0 * s, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.74)),
        )
        .child(
            el().size((13.0 * s).round(), (9.0 * s).round())
                .radius(1.5)
                .border(1.1, oklcha(1.0, 0.0, 0.0, 0.72)),
        )
        .child(
            text("⛶")
                .font(TextStyle::new(11.0 * s, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.78)),
        );

    let bottom_player = col()
        .absolute(0.0, h - bar_h)
        .w(w)
        .h(bar_h)
        .px(pad)
        .py((4.0 * s).round())
        .justify_end()
        .gap((4.0 * s).round())
        .child(scrubber)
        .child(controls);

    el().absolute(0.0, 0.0)
        .w(w)
        .h(h)
        .child(top_bar)
        .child(watermark)
        .child(bottom_player)
}

// ---------------------------------------------------------------------------
// 5. Instagram Post (4:5) & Square Feed (1:1)
// ---------------------------------------------------------------------------

fn ig_feed_chrome(w: f32, h: f32) -> El {
    let s = (h / 370.0).clamp(0.80, 1.50);
    let pad = (12.0 * s).round();
    let badge_sz = (22.0 * s).round();

    let safe_inset_x = (w * 0.05).round();
    let safe_inset_y = (h * 0.05).round();

    // Top-right carousel counter pill ("1/3")
    let carousel_pill = el()
        .absolute(w - pad - (30.0 * s).round(), pad)
        .px((7.0 * s).round())
        .py((3.0 * s).round())
        .radius(10.0 * s)
        .fill(oklcha(0.06, 0.0, 0.0, 0.56))
        .child(
            text("1/3")
                .font(TextStyle::new(8.5 * s, 600.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.85)),
        );

    // Bottom-left people-tag badge
    let tag_badge = el()
        .absolute(pad, h - pad - badge_sz)
        .size(badge_sz, badge_sz)
        .radius(badge_sz * 0.5)
        .fill(oklcha(0.06, 0.0, 0.0, 0.56))
        .center()
        .child(
            text("@")
                .font(TextStyle::new(9.5 * s, 700.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.84)),
        );

    // Bottom-right audio mute/unmute badge
    let audio_badge = el()
        .absolute(w - pad - badge_sz, h - pad - badge_sz)
        .size(badge_sz, badge_sz)
        .radius(badge_sz * 0.5)
        .fill(oklcha(0.06, 0.0, 0.0, 0.56))
        .center()
        .child(
            text("♪")
                .font(TextStyle::new(10.0 * s, 700.0))
                .color(oklcha(1.0, 0.0, 0.0, 0.84)),
        );

    el().absolute(0.0, 0.0)
        .w(w)
        .h(h)
        // Subtle 5% inner framing guide
        .child(
            el().absolute(safe_inset_x, safe_inset_y)
                .w((w - safe_inset_x * 2.0).max(0.0))
                .h((h - safe_inset_y * 2.0).max(0.0))
                .radius(4.0)
                .border(1.0, oklcha(1.0, 0.0, 0.0, 0.18)),
        )
        .child(carousel_pill)
        .child(tag_badge)
        .child(audio_badge)
}

// ---------------------------------------------------------------------------
// 6. Custom Aspect Ratio (Rule-of-Thirds + 5% Title-Safe Frame)
// ---------------------------------------------------------------------------

fn custom_thirds_guide(w: f32, h: f32) -> El {
    let line_col = oklcha(1.0, 0.0, 0.0, 0.16);
    let safe_x = (w * 0.05).round();
    let safe_y = (h * 0.05).round();

    el().absolute(0.0, 0.0)
        .w(w)
        .h(h)
        // Rule-of-thirds vertical lines
        .child(el().absolute((w / 3.0).round(), 0.0).w(1.0).h(h).fill(line_col))
        .child(el().absolute((w * 2.0 / 3.0).round(), 0.0).w(1.0).h(h).fill(line_col))
        // Rule-of-thirds horizontal lines
        .child(el().absolute(0.0, (h / 3.0).round()).w(w).h(1.0).fill(line_col))
        .child(el().absolute(0.0, (h * 2.0 / 3.0).round()).w(w).h(1.0).fill(line_col))
        // 5% title-safe inner boundary
        .child(
            el().absolute(safe_x, safe_y)
                .w((w - safe_x * 2.0).max(0.0))
                .h((h - safe_y * 2.0).max(0.0))
                .border(1.0, oklcha(1.0, 0.0, 0.0, 0.24)),
        )
}
