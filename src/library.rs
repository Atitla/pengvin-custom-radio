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
pub type Library = BTreeMap<PathBuf, Stamp>;

fn supported(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "m4a" | "aac"
    )
}

fn scan(root: &Path) -> std::io::Result<Library> {
    let mut files = Library::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        let dir = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if dir == root => return Err(e),
            Err(_) => continue,
        };
        for entry in dir.flatten() {
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            // DirEntry::metadata does not follow symlinks. The root itself can be a link.
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                dirs.push(entry.path());
            } else if meta.is_file()
                && meta.len() > 0
                && supported(&entry.path())
                && let Ok(modified) = meta.modified()
            {
                files.insert(
                    entry.path(),
                    Stamp {
                        inode: meta.ino(),
                        size: meta.len(),
                        modified,
                    },
                );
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
        let ready: Library = current
            .iter()
            .filter(|(path, stamp)| self.previous.get(*path) == Some(*stamp))
            .map(|(path, stamp)| (path.clone(), *stamp))
            .collect();
        self.previous = current;
        if ready == self.published {
            return None;
        }
        self.published.clone_from(&ready);
        Some(ready)
    }
}

pub fn watch(root: PathBuf, events: Sender<Event>, stop: Receiver<()>) {
    let mut watcher = Watcher::default();
    let mut failed = false;
    loop {
        let files = match scan(&root) {
            Ok(files) => {
                failed = false;
                files
            }
            Err(err) => {
                if !failed {
                    let _ = events.send(Event::Warning(format!(
                        "Cannot read {}: {err}",
                        root.display()
                    )));
                }
                failed = true;
                Library::new()
            }
        };
        if let Some(files) = watcher.update(files)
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
}
