// SPDX-License-Identifier: GPL-3.0-or-later
//! Draw a measured tile and its playback bar on the overlay thread.
use std::sync::{Mutex, atomic::Ordering};

use pengvin_mod::overlay::Overlay;

use super::{COVER_DRAWN, LOGO_DRAWN, Rect, Tile};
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

static PROGRESS: Mutex<Option<Progress>> = Mutex::new(None);

pub fn set_progress(progress: Option<Progress>) {
    if let Ok(mut current) = PROGRESS.lock() {
        *current = progress;
    }
}

pub(super) fn draw(overlay: &Overlay, tile: Tile) {
    let (rect, clip) = (tile.rect, tile.clip);
    if tile.offset().abs() < 0.025 {
        let current = PROGRESS.lock().ok().and_then(|p| *p);
        if let Some(progress) = current {
            playback_bar(overlay, clip, progress);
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
    if !art.uploaded || !overlay.image_draw_memory(COVER_KEY, x, y, w, h, [1.; 4], false) {
        logo(overlay, x, y, w, h);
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

fn playback_bar(overlay: &Overlay, clip: Rect, progress: Progress) {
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
    overlay.rect(
        x + pad,
        bar_y,
        track,
        4. * scale,
        [1., 1., 1., 0.32],
        2. * scale,
    );
    if let Some(duration) = progress.duration {
        let fill = (progress.elapsed / duration).min(1.) as f32 * track;
        if fill > 0. {
            overlay.rect(
                x + pad,
                bar_y,
                fill,
                4. * scale,
                [1., 0.78, 0.29, 1.],
                2. * scale,
            );
        }
    }
    overlay.text(x + width - pad, y + 5. * scale, &label, scale, [1.; 4], 2);
}

// Original pixel lettering and sunset stripes, scalable even without textures.
fn logo(overlay: &Overlay, x: f32, y: f32, w: f32, h: f32) {
    let ink = [0.06, 0.04, 0.16, 1.];
    let gold = [1., 0.78, 0.29, 1.];
    let pink = [1., 0.17, 0.5, 1.];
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
                        [1., 0.98, 0.91, 1.],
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
