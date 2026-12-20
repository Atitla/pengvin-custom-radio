//! Poll on a separate thread so large folders never block a game tick or audio.
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};

use crate::player::Event;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stamp {
    inode: u64,
    size: u64,
    modified: SystemTime,
}

impl Stamp {
    fn from_metadata(meta: &fs::Metadata) -> Option<Self> {
        Some(Self {
            inode: meta.ino(),
            size: meta.len(),
            modified: meta.modified().ok()?,
        })
    }

    #[cfg(test)]
    pub fn fixture(inode: u64) -> Self {
        Self {
            inode,
            size: 1,
            modified: SystemTime::UNIX_EPOCH,
        }
    }
}

pub type Library = BTreeMap<PathBuf, Stamp>;

pub fn retain_unchanged(files: &mut Library, current: &Library) {
    files.retain(|path, stamp| current.get(path) == Some(stamp));
}

// Keep songs outside the replaceable package, visible beside it in the Mods folder.
pub fn music_folder(package: &Path) -> Result<PathBuf, String> {
    let choice = package.join("music-folder.txt");
    match fs::read_to_string(&choice) {
        Ok(value) => {
            let folder = PathBuf::from(value.trim());
            if !folder.is_absolute() || !folder.is_dir() {
                return Err(format!(
                    "Expected an existing absolute directory in {}",
                    choice.display()
                ));
            }
            Ok(folder)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let folder = package
                .parent()
                .ok_or("Missing mod folder")?
                .join("Custom Radio Music");
            fs::create_dir_all(&folder)
                .map_err(|e| format!("Cannot create {}: {e}", folder.display()))?;
            Ok(folder)
        }
        Err(e) => Err(format!("Cannot read {}: {e}", choice.display())),
    }
}

fn supported(path: &Path) -> bool {
    const EXTENSIONS: [&str; 7] = ["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac"];
    path.extension().is_some_and(|ext| {
        EXTENSIONS
            .iter()
            .any(|candidate| ext.eq_ignore_ascii_case(candidate))
    })
}

fn scan(root: &Path) -> std::io::Result<Library> {
    let mut files = Library::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if dir == root => return Err(e),
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            // DirEntry::metadata does not follow symlinks. The root itself can be a link.
            let Ok(meta) = entry.metadata() else { continue };
            let path = entry.path();
            if meta.is_dir() {
                dirs.push(path);
            } else if meta.is_file()
                && meta.len() > 0
                && supported(&path)
                && let Some(stamp) = Stamp::from_metadata(&meta)
            {
                files.insert(path, stamp);
            }
        }
    }
    Ok(files)
}

#[derive(Default)]
struct Watcher {
    previous: Library,
    published: Library,
}

impl Watcher {
    fn update(&mut self, current: Library) -> Option<Library> {
        if current == self.published && current == self.previous {
            return None;
        }
        // Wait for two matching scans before opening a file still being copied.
        retain_unchanged(&mut self.previous, &current);
        let ready = std::mem::replace(&mut self.previous, current);
        if ready == self.published {
            return None;
        }
        self.published.clone_from(&ready);
        Some(ready)
    }
}

pub fn watch(root: PathBuf, events: Sender<Event>, stop: Receiver<()>) {
    let mut watcher = Watcher::default();
    let mut last_scan_failed = false;
    loop {
        let scan_result = scan(&root);
        if let Err(error) = &scan_result
            && !last_scan_failed
        {
            let warning = format!("Cannot read {}: {error}", root.display());
            let _ = events.send(Event::Warning(warning));
        }
        last_scan_failed = scan_result.is_err();
        if let Some(files) = watcher.update(scan_result.unwrap_or_default())
            && events.send(Event::Library(files)).is_err()
        {
            break;
        }
        if stop.recv_timeout(Duration::from_secs(1)) != Err(RecvTimeoutError::Timeout) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_one_file_keeps_other_stable_tracks_playable() {
        let mut watcher = Watcher::default();
        let stable = Library::from([("a".into(), Stamp::fixture(1))]);
        let mut scan = stable.clone();
        scan.insert("b".into(), Stamp::fixture(2));
        assert_eq!(watcher.update(scan.clone()), None);
        assert_eq!(watcher.update(scan.clone()), Some(scan.clone()));
        scan.insert("b".into(), Stamp::fixture(3));
        assert_eq!(watcher.update(scan.clone()), Some(stable));
        assert_eq!(watcher.update(scan.clone()), Some(scan));
    }

    #[test]
    fn watches_copies_replacements_and_removals_without_symlink_loops() {
        let root = std::env::temp_dir().join(format!("custom-radio-watch-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("album")).unwrap();
        std::os::unix::fs::symlink(&root, root.join("album/loop")).unwrap();
        for name in [".hidden.mp3", "notes.txt", "a.mp3.part"] {
            fs::write(root.join(name), b"ignore").unwrap();
        }
        let song = root.join("album/track.FLAC");
        let mut watcher = Watcher::default();
        let mut poll = || watcher.update(scan(&root).unwrap());
        for len in [0, 4, 8] {
            fs::write(&song, vec![0; len]).unwrap();
            assert!(poll().is_none());
        }
        assert_eq!(poll().unwrap().len(), 1);
        assert!(poll().is_none());
        fs::write(&song, b"changed").unwrap();
        assert!(poll().unwrap().is_empty());
        assert!(poll().unwrap().contains_key(&song));
        fs::remove_file(song).unwrap();
        assert!(poll().unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn existing_folder_override_does_not_create_or_modify_music() {
        let root = std::env::temp_dir().join(format!("custom-radio-path-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let package = root.join("custom-radio");
        fs::create_dir(&package).unwrap();
        let choice = package.join("music-folder.txt");
        fs::write(&choice, "relative").unwrap();
        assert!(music_folder(&package).is_err());
        let existing = root.join("My Albums");
        fs::create_dir(&existing).unwrap();
        fs::write(&choice, format!("{}\n", existing.display())).unwrap();
        assert_eq!(music_folder(&package).unwrap(), existing);
        assert!(!root.join("Custom Radio Music").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
