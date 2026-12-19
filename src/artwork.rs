//! Read and shrink embedded artwork off the script, overlay and audio threads.
use crate::{decode::probe, station::wheel};
use image::{ImageFormat, ImageReader, imageops::FilterType};
use pengvin_mod::{Host, LogLevel};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::mpsc::Receiver,
};
use symphonia::core::meta::{MetadataRevision, StandardVisualKey};

fn thumbnail(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() > 16 * 1024 * 1024 {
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
    let mut visuals = tags.visuals().iter().collect::<Vec<_>>();
    visuals.sort_by_key(|v| !matches!(v.usage, Some(StandardVisualKey::FrontCover)));
    visuals.into_iter().find_map(|v| thumbnail(&v.data))
}
fn cover(path: &Path) -> Option<Vec<u8>> {
    let mut file = probe(path).ok()?;
    file.metadata
        .get()
        .and_then(|m| m.current().and_then(picture))
        .or_else(|| file.format.metadata().current().and_then(picture))
}
pub fn run(host: Host, requests: Receiver<Option<PathBuf>>) {
    while let Ok(mut path) = requests.recv() {
        // Drop queued intermediate requests on rapid skips.
        for latest in requests.try_iter() {
            path = latest;
        }
        wheel::publish(Vec::new());
        if let Some(path) = path {
            match std::panic::catch_unwind(|| cover(&path)) {
                Ok(Some(bytes)) => {
                    wheel::publish(bytes);
                    host.log(LogLevel::Info, "Embedded cover ready for Custom Radio");
                }
                _ => host.log(LogLevel::Info, "No usable cover, using MOD logo"),
            }
        }
    }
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
