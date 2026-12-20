//! Read and shrink embedded artwork off the script, overlay and audio threads.
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::mpsc::Receiver,
};

use image::{ImageFormat, ImageReader, imageops::FilterType};
use pengvin_mod::{Host, LogLevel};
use symphonia::core::meta::{MetadataRevision, StandardVisualKey, Visual};

use crate::{
    decode::{MAX_COVER_BYTES, probe},
    station::wheel,
};

fn thumbnail(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() > MAX_COVER_BYTES {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let mut png = Cursor::new(Vec::new());
    picture
        .resize_to_fill(256, 256, FilterType::Triangle)
        .write_to(&mut png, ImageFormat::Png)
        .ok()?;
    Some(png.into_inner())
}

fn picture(tags: &MetadataRevision) -> Option<Vec<u8>> {
    // Preserve tag order within each group and fall back if the front cover is broken.
    let visuals = tags.visuals();
    let front_cover = |visual: &Visual| matches!(visual.usage, Some(StandardVisualKey::FrontCover));
    visuals
        .iter()
        .filter(|v| front_cover(v))
        .chain(visuals.iter().filter(|v| !front_cover(v)))
        .find_map(|visual| thumbnail(&visual.data))
}

fn cover(path: &Path) -> Option<Vec<u8>> {
    let mut file = probe(path).ok()?;
    file.metadata
        .get()
        .and_then(|m| m.current().and_then(picture))
        .or_else(|| file.format.metadata().current().and_then(picture))
}

pub fn run(host: Host, requests: Receiver<Option<PathBuf>>) {
    while let Ok(path) = requests.recv() {
        // Leave the previous cover on screen until the replacement is ready.
        let bytes = latest_cover(path, &requests, cover);
        let message = if bytes.is_empty() {
            "No usable cover, using MOD logo"
        } else {
            "Embedded cover ready for Custom Radio"
        };
        wheel::publish(bytes);
        host.log(LogLevel::Info, message);
    }
}

fn latest_cover(
    mut path: Option<PathBuf>,
    requests: &Receiver<Option<PathBuf>>,
    load: impl Fn(&Path) -> Option<Vec<u8>> + std::panic::RefUnwindSafe,
) -> Vec<u8> {
    loop {
        for latest in requests.try_iter() {
            path = latest;
        }
        let bytes = path
            .as_deref()
            .and_then(|path| std::panic::catch_unwind(|| load(path)).ok().flatten());
        // A skip during decoding supersedes even a failed or missing cover.
        match requests.try_recv() {
            Ok(newer) => path = newer,
            Err(_) => return bytes.unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::meta::MetadataBuilder;

    #[test]
    fn skip_during_decode_discards_intermediate_results() {
        let (send, requests) = std::sync::mpsc::channel();
        let bytes = latest_cover(Some("first".into()), &requests, |path| {
            if path == Path::new("first") {
                send.send(Some("skipped".into())).unwrap();
                return Some(vec![1]);
            }
            if path == Path::new("skipped") {
                send.send(Some("latest".into())).unwrap();
                return None;
            }
            Some(vec![2])
        });
        assert_eq!(bytes, [2]);
    }

    #[test]
    fn missing_cover_or_empty_playlist_clears_previous_art() {
        let (_send, requests) = std::sync::mpsc::channel();
        assert!(latest_cover(Some("no-art".into()), &requests, |_| None).is_empty());
        assert!(latest_cover(None, &requests, |_| Some(vec![1])).is_empty());
    }

    #[test]
    #[ignore = "set RADIO_TEST_FILE to a track with a JPEG or PNG cover"]
    fn local_file_cover() {
        let data = cover(Path::new(&std::env::var_os("RADIO_TEST_FILE").unwrap())).unwrap();
        let image = image::load_from_memory(&data).unwrap();
        assert_eq!((image.width(), image.height()), (256, 256));
        println!("Embedded artwork decoded to {} PNG bytes", data.len());
    }

    #[test]
    fn broken_art_is_ignored() {
        assert!(thumbnail(b"not an image").is_none());
    }

    fn visual(usage: Option<StandardVisualKey>, data: Vec<u8>) -> Visual {
        Visual {
            usage,
            data: data.into_boxed_slice(),
            media_type: "image/png".into(),
            dimensions: None,
            bits_per_pixel: None,
            color_mode: None,
            tags: Vec::new(),
        }
    }

    fn png(color: u8) -> Vec<u8> {
        let image = image::GrayImage::from_pixel(1, 1, image::Luma([color]));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn front_cover_takes_priority_over_earlier_visuals() {
        let mut tags = MetadataBuilder::new();
        tags.add_visual(visual(None, png(0)));
        tags.add_visual(visual(Some(StandardVisualKey::FrontCover), png(255)));
        let cover = picture(&tags.metadata()).unwrap();
        let pixels = image::load_from_memory(&cover).unwrap().to_luma8();
        assert_eq!(pixels[(0, 0)][0], 255);
    }

    #[test]
    fn broken_front_cover_falls_back_to_first_usable_visual() {
        let mut tags = MetadataBuilder::new();
        tags.add_visual(visual(None, png(64)));
        tags.add_visual(visual(Some(StandardVisualKey::FrontCover), vec![0]));
        tags.add_visual(visual(None, png(128)));
        let cover = picture(&tags.metadata()).unwrap();
        let pixels = image::load_from_memory(&cover).unwrap().to_luma8();
        assert_eq!(pixels[(0, 0)][0], 64);
    }
}
