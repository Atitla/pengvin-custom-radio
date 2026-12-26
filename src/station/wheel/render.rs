// SPDX-License-Identifier: GPL-3.0-or-later
//! Draw a measured tile and its playback bar on the overlay thread.
use std::borrow::Cow;
use std::sync::{Arc, Mutex, atomic::Ordering};

use pengvin_mod::overlay::Overlay;

use super::{COVER_DRAWN, LOGO_DRAWN, Rect, SLOT_TOLERANCE, Tile};
use crate::decode::Progress;

const COVER_KEY: u64 = 0x4d4f4446434f5652;

struct Art {
    pending: Option<Vec<u8>>,
    uploaded: bool,
}

static ART: Mutex<Art> = Mutex::new(Art {
    pending: None,
    uploaded: false,
});

/// Queue a thumbnail for the overlay. An empty buffer releases the previous cover.
pub fn publish(bytes: Vec<u8>) {
    if let Ok(mut art) = ART.lock() {
        art.pending = Some(bytes);
    }
}

// A single snapshot keeps the title in sync with the clock during skips and pauses.
type NowPlaying = (Progress, Arc<str>);
static PROGRESS: Mutex<Option<NowPlaying>> = Mutex::new(None);

pub fn set_progress(progress: Option<NowPlaying>) {
    if let Ok(mut current) = PROGRESS.lock() {
        *current = progress;
    }
}

pub struct Hints {
    pub volume: i64,
    pub shuffle: bool,
}

pub(super) fn draw(
    overlay: &Overlay,
    tile: Tile,
    powered: bool,
    hints: impl FnOnce() -> Option<Hints>,
) {
    let (rect, clip) = (tile.rect, tile.clip);
    let alpha = if powered { 1. } else { 0.5 };
    if tile.offset().abs() < SLOT_TOLERANCE {
        let current = PROGRESS.lock().ok().and_then(|p| p.clone());
        if powered && let Some((progress, title)) = current {
            playback_bar(overlay, clip, progress, &title);
        }
        if let Some(hints) = hints() {
            shortcut_bar(overlay, clip, hints, powered);
        }
    }
    let Ok(mut art) = ART.try_lock() else { return };
    if let Some(bytes) = art.pending.take() {
        if art.uploaded {
            overlay.image_release_memory(COVER_KEY);
        }
        art.uploaded = !bytes.is_empty() && overlay.image_load_memory(COVER_KEY, &bytes).is_some();
    }
    let (x, y, w, h) = (
        rect.x * overlay.width,
        rect.y * overlay.height,
        rect.w * overlay.width,
        rect.h * overlay.height,
    );
    overlay.push_clip(
        clip.x * overlay.width,
        clip.y * overlay.height,
        clip.w * overlay.width,
        clip.h * overlay.height,
    );
    if !art.uploaded
        || !overlay.image_draw_memory(COVER_KEY, x, y, w, h, [1., 1., 1., alpha], false)
    {
        logo(overlay, x, y, w, h, alpha);
        LOGO_DRAWN.store(true, Ordering::Release);
    } else {
        COVER_DRAWN.store(true, Ordering::Release);
    }
    overlay.pop_clip();
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn time_label(progress: Progress) -> String {
    let elapsed = clock(progress.elapsed as u64);
    let total = progress
        .duration
        .map_or_else(|| "--:--".to_owned(), |d| clock(d.round() as u64));
    format!("{elapsed} / {total}")
}

fn fit_title(title: &str, width: f32, measure: impl Fn(&str) -> f32) -> Cow<'_, str> {
    if measure(title) <= width {
        return Cow::Borrowed(title);
    }

    // Find the longest UTF-8 prefix that leaves room for the ellipsis.
    let available = width - measure("...");
    if available < 0. {
        return Cow::Borrowed("");
    }
    let (mut start, mut end) = (0, title.len());
    while start < end {
        let mid = (start + end).div_ceil(2);
        let boundary = title.ceil_char_boundary(mid);
        if measure(&title[..boundary]) <= available {
            start = boundary;
        } else {
            end = mid - 1;
        }
    }
    Cow::Owned(format!("{}...", title[..start].trim_end()))
}

// Keep the shortcut row below the clock and title, including between tracks.
fn shortcut_bar(overlay: &Overlay, clip: Rect, hints: Hints, powered: bool) {
    let scale = clip.w * overlay.width / 612.;
    let (_, line) = overlay.measure("0:00 / 0:00", scale);
    let top = (clip.y + clip.h) * overlay.height + 83. * scale + 2. * line;
    let volume = format!("Volume {}%", hints.volume);
    // Keep the labels legible against bright scenery when the radio is off.
    let (text, background) = if powered { (1., 0.88) } else { (0.8, 0.5) };
    let gold = [1., 0.78, 0.29, text];
    let white = [1., 1., 1., text];
    let labels = [
        ("D-pad Left", gold, 0.),
        ("+ Up/Down", gold, 20.),
        (volume.as_str(), white, 7.),
        ("+ Menu", gold, 20.),
        (
            if hints.shuffle {
                "Shuffle ON"
            } else {
                "Shuffle OFF"
            },
            white,
            7.,
        ),
    ];
    let pad = 14. * scale;
    let available = (clip.w * overlay.width).min(overlay.width);
    let mut font = scale;
    for _ in 0..3 {
        let sizes = labels.map(|(label, _, _)| overlay.measure(label, font));
        let height = sizes.iter().map(|s| s.1).fold(0., f32::max) + 10. * scale;
        let width = labels
            .iter()
            .zip(sizes)
            .fold(2. * pad, |w, ((_, _, gap), (text, _))| {
                w + gap * scale + text
            });
        if width > available {
            font *= 0.98 * available / width;
            continue;
        }
        let x = (clip.x + clip.w * 0.5) * overlay.width - width * 0.5;
        if x < 0. || x + width > overlay.width || top + height > overlay.height {
            return;
        }
        overlay.rect(
            x,
            top,
            width,
            height,
            [0.04, 0.03, 0.09, background],
            height * 0.5,
        );
        let mut left = x + pad;
        for ((label, color, gap), (w, h)) in labels.into_iter().zip(sizes) {
            left += gap * scale;
            overlay.text(left, top + (height - h) * 0.5, label, font, color, 0);
            left += w;
        }
        break;
    }
}

fn playback_bar(overlay: &Overlay, clip: Rect, progress: Progress, title: &str) {
    let label = time_label(progress);
    let scale = clip.w * overlay.width / 612.;
    let (text_w, text_h) = overlay.measure(&label, scale);
    let width = 300. * scale;
    let height = text_h + 10. * scale;
    let x = (clip.x + clip.w * 0.5) * overlay.width - width * 0.5;
    // Leave room for the native radio controls below the carousel.
    let y = (clip.y + clip.h) * overlay.height + 58. * scale;
    let pad = 12. * scale;
    let track = width - 3. * pad - text_w;
    if track <= 0. || y + height > overlay.height {
        return;
    }
    let bar_y = y + height * 0.5 - 2. * scale;
    overlay.rect(x, y, width, height, [0.04, 0.03, 0.09, 0.82], height * 0.5);
    let draw_bar = |length, color| {
        overlay.rect(x + pad, bar_y, length, 4. * scale, color, 2. * scale);
    };
    draw_bar(track, [1., 1., 1., 0.32]);
    if let Some(duration) = progress.duration {
        let fill = (progress.elapsed / duration).min(1.) as f32 * track;
        if fill > 0. {
            draw_bar(fill, [1., 0.78, 0.29, 1.]);
        }
    }
    overlay.text(x + width - pad, y + 5. * scale, &label, scale, [1.; 4], 2);

    let center = x + width * 0.5;
    let top = y + height + 5. * scale;
    let shadow = 1.5 * scale;
    if top + text_h + shadow <= overlay.height {
        let title = fit_title(title, width, |s| overlay.measure(s, scale).0);
        overlay.text(center, top + shadow, &title, scale, [0., 0., 0., 0.85], 1);
        overlay.text(center, top, &title, scale, [1.; 4], 1);
    }
}

// Original pixel lettering and sunset stripes, scalable even without textures.
fn logo(overlay: &Overlay, x: f32, y: f32, w: f32, h: f32, alpha: f32) {
    let ink = [0.06, 0.04, 0.16, alpha];
    let gold = [1., 0.78, 0.29, alpha];
    let pink = [1., 0.17, 0.5, alpha];
    overlay.rect(x, y, w, h, ink, w * 0.12);
    let unit = w / 21.;
    for (i, len) in [7., 13., 17., 17., 13., 7.].into_iter().enumerate() {
        let top = [2., 3.5, 5., 15., 16.5, 18.][i];
        overlay.rect(
            x + (21. - len) * unit * 0.5,
            y + h * top / 21.,
            len * unit,
            h / 22.,
            if i < 3 { gold } else { pink },
            unit / 2.,
        );
    }
    let letters = [
        [17, 27, 31, 21, 17, 17, 17], // M
        [14, 17, 17, 17, 17, 17, 14], // O
        [30, 17, 17, 17, 17, 17, 30], // D
    ];
    for (letter, rows) in letters.iter().enumerate() {
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..5 {
                if bits & (16 >> col) != 0 {
                    overlay.rect(
                        x + (2 + letter * 6 + col) as f32 * unit,
                        y + (7 + row) as f32 * h / 21.,
                        unit + 0.25,
                        h / 21. + 0.25,
                        [1., 0.98, 0.91, alpha],
                        0.,
                    );
                }
            }
        }
    }
}

#[test]
fn time_without_duration() {
    assert_eq!(
        time_label(Progress {
            elapsed: 125.7,
            duration: None
        }),
        "2:05 / --:--"
    );
}

#[test]
fn title_uses_measured_width_and_preserves_utf8() {
    let measure = |s: &str| s.chars().map(|c| if c.is_ascii() { 1. } else { 2. }).sum();
    assert_eq!(fit_title("Café", 5., measure), "Café");
    assert_eq!(fit_title("Café Radio", 8., measure), "Café...");
    assert_eq!(fit_title("Café Radio", 7., measure), "Caf...");
    assert_eq!(fit_title("山の音楽", 5., measure), "山...");
    assert_eq!(fit_title("山の音楽", 2., measure), "");
}
