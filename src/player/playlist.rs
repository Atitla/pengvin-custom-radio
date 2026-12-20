//! Path-ordered playback with wraparound and per-file failure tracking.
use std::ops::Bound::{Excluded, Unbounded};
use std::path::{Path, PathBuf};

use crate::library::{Library, Stamp};

#[derive(Default)]
pub(super) struct Playlist {
    files: Library,
    failed: Library,
    cursor: PathBuf,
    pub(super) backwards: bool,
}

impl Playlist {
    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub(super) fn current(&self) -> Option<(&PathBuf, &Stamp)> {
        self.files.get_key_value(&self.cursor)
    }

    pub(super) fn advance(&mut self) -> Option<&Path> {
        let (path, _) = self.next()?;
        self.cursor = path.clone();
        Some(&self.cursor)
    }

    pub(super) fn reject_current(&mut self) -> &Path {
        if let Some(&stamp) = self.files.get(&self.cursor) {
            self.failed.insert(self.cursor.clone(), stamp);
        }
        &self.cursor
    }

    // Keep the cursor even after deletion so the next search starts at its former position.
    pub(super) fn replace(&mut self, files: Library) -> bool {
        let current_changed = files.get(&self.cursor) != self.files.get(&self.cursor);
        self.failed
            .retain(|path, stamp| files.get(path) == Some(stamp));
        self.files = files;
        current_changed
    }

    pub(super) fn next(&self) -> Option<(&PathBuf, &Stamp)> {
        if self.files.len() == self.failed.len() {
            return None;
        }
        if self.backwards {
            return self
                .files
                .range::<PathBuf, _>(..&self.cursor)
                .rev()
                .chain(self.files.iter().rev())
                .find(|(path, _)| !self.failed.contains_key(*path));
        }
        self.files
            .range::<PathBuf, _>((Excluded(&self.cursor), Unbounded))
            .chain(&self.files)
            .find(|(path, _)| !self.failed.contains_key(*path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_directions_wrap_past_failed_tracks() {
        let mut list = Playlist::default();
        list.replace(Library::from([
            ("a".into(), Stamp::fixture(1)),
            ("b".into(), Stamp::fixture(2)),
            ("c".into(), Stamp::fixture(3)),
        ]));
        assert_eq!(list.advance(), Some(Path::new("a")));
        assert_eq!(list.advance(), Some(Path::new("b")));
        list.reject_current();
        assert_eq!(list.advance(), Some(Path::new("c")));
        assert_eq!(list.advance(), Some(Path::new("a")));
        list.backwards = true;
        assert_eq!(list.advance(), Some(Path::new("c")));
        assert_eq!(list.advance(), Some(Path::new("a")));
    }

    #[test]
    fn identical_rescan_keeps_failures_but_replacement_can_play() {
        let mut list = Playlist::default();
        let broken = Library::from([("track".into(), Stamp::fixture(1))]);
        list.replace(broken.clone());
        list.advance().unwrap();
        list.reject_current();
        assert!(!list.replace(broken));
        assert!(list.next().is_none());
        assert!(list.replace(Library::from([("track".into(), Stamp::fixture(2))])));
        assert_eq!(list.next().unwrap().1, &Stamp::fixture(2));
    }

    #[test]
    fn removing_current_track_keeps_its_place_in_path_order() {
        let mut list = Playlist::default();
        list.replace(Library::from([("b".into(), Stamp::fixture(2))]));
        list.advance().unwrap();
        assert!(list.replace(Library::from([
            ("a".into(), Stamp::fixture(1)),
            ("c".into(), Stamp::fixture(3)),
        ])));
        assert_eq!(list.next().unwrap().0, Path::new("c"));
    }
}
