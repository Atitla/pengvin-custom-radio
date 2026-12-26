//! Path order or shuffled rounds, with a shared cursor and per-file failure tracking.
use std::collections::VecDeque;
use std::ops::Bound::{Excluded, Unbounded};
use std::path::{Path, PathBuf};

use crate::library::{Library, Stamp, retain_unchanged};

#[derive(Default)]
struct Shuffle {
    history: VecDeque<PathBuf>,
    upcoming: Vec<PathBuf>, // Next track at the end, also used to retrace Previous.
}

impl Shuffle {
    fn refill(&mut self, files: &Library, failed: &Library, cursor: &Path) {
        self.upcoming
            .extend(files.keys().filter(|p| !failed.contains_key(*p)).cloned());
        fastrand::shuffle(&mut self.upcoming);
        // Keep round boundaries from repeating the same song back to back.
        let len = self.upcoming.len();
        if len > 1 && self.upcoming[len - 1] == cursor {
            self.upcoming.swap(len - 1, fastrand::usize(..len - 1));
        }
    }

    fn update(&mut self, old: &Library, files: &Library) {
        let unchanged = |p: &PathBuf| files.get(p).is_some_and(|s| old.get(p) == Some(s));
        self.history.retain(unchanged);
        self.upcoming.retain(unchanged);
        // Insert each new file at a random position in constant time, even
        // when the entire library arrives in one scan at startup.
        for path in files.keys().filter(|p| !unchanged(p)) {
            let end = self.upcoming.len();
            self.upcoming.push(path.clone());
            self.upcoming.swap(end, fastrand::usize(..=end));
        }
    }

    fn step(&mut self, backwards: bool, current: Option<PathBuf>, limit: usize) {
        if backwards {
            if self.history.pop_back().is_none() {
                // No history yet. Use the far end of this round.
                self.upcoming.swap_remove(0);
            }
            if let Some(path) = current {
                self.upcoming.push(path);
            }
        } else {
            self.upcoming.pop();
            if let Some(path) = current {
                self.history.push_back(path);
                if self.history.len() > limit {
                    self.history.pop_front();
                }
            }
        }
    }

    fn remove(&mut self, path: &Path) {
        self.history.retain(|p| p != path);
        self.upcoming.retain(|p| p != path);
    }
}

#[derive(Default)]
pub(super) struct Playlist {
    files: Library,
    failed: Library,
    cursor: PathBuf,
    shuffle: Option<Shuffle>,
    pub(super) backwards: bool,
}

impl Playlist {
    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub(super) fn current(&self) -> Option<(&PathBuf, &Stamp)> {
        self.files.get_key_value(&self.cursor)
    }

    pub(super) fn set_shuffle(&mut self, enabled: bool) {
        self.shuffle = enabled.then(|| {
            let mut queue = Shuffle::default();
            queue.refill(&self.files, &self.failed, &self.cursor);
            queue.remove(&self.cursor);
            queue
        });
    }

    pub(super) fn advance(&mut self) -> Option<&Path> {
        let (path, _) = self.next()?;
        let next = path.clone();
        let old = std::mem::replace(&mut self.cursor, next);
        if let Some(queue) = &mut self.shuffle {
            let playable = self.files.contains_key(&old) && !self.failed.contains_key(&old);
            queue.step(self.backwards, playable.then_some(old), self.files.len());
        }
        Some(&self.cursor)
    }

    pub(super) fn reject_current(&mut self) -> &Path {
        if let Some(&stamp) = self.files.get(&self.cursor) {
            self.failed.insert(self.cursor.clone(), stamp);
            if let Some(queue) = &mut self.shuffle {
                queue.remove(&self.cursor);
            }
        }
        &self.cursor
    }

    // Keep the cursor even after deletion so the next search starts at its former position.
    pub(super) fn replace(&mut self, files: Library) -> bool {
        let current_changed = files.get(&self.cursor) != self.files.get(&self.cursor);
        retain_unchanged(&mut self.failed, &files);
        if let Some(queue) = &mut self.shuffle {
            queue.update(&self.files, &files);
        }
        self.files = files;
        current_changed
    }

    pub(super) fn next(&mut self) -> Option<(&PathBuf, &Stamp)> {
        if self.files.len() == self.failed.len() {
            return None;
        }
        if let Some(queue) = &mut self.shuffle {
            if self.backwards
                && let Some(path) = queue.history.back()
            {
                return self.files.get_key_value(path);
            }
            // Peeking for cover art must give the same answer as advancing.
            if queue.upcoming.is_empty() {
                queue.refill(&self.files, &self.failed, &self.cursor);
            }
            let path = if self.backwards {
                queue.upcoming.first()
            } else {
                queue.upcoming.last()
            };
            return self.files.get_key_value(path?);
        }
        let playable = |&(path, _): &_| !self.failed.contains_key(path);
        if self.backwards {
            let before = self.files.range::<PathBuf, _>(..&self.cursor);
            before.rev().chain(self.files.iter().rev()).find(playable)
        } else {
            let after = self
                .files
                .range::<PathBuf, _>((Excluded(&self.cursor), Unbounded));
            after.chain(&self.files).find(playable)
        }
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

    fn tracks(names: &str) -> Library {
        names
            .chars()
            .map(|name| (name.to_string().into(), Stamp::fixture(name as u64)))
            .collect()
    }

    #[test]
    fn shuffle_peek_matches_playback_and_rounds_have_no_immediate_repeats() {
        let mut list = Playlist::default();
        list.set_shuffle(true);
        list.replace(tracks("abcd"));
        let mut last = PathBuf::new();
        for _ in 0..10 {
            let mut remaining = tracks("abcd");
            for _ in 0..4 {
                let peek = list.next().unwrap().0.clone();
                assert_ne!(peek, last);
                assert!(remaining.remove(&peek).is_some());
                assert_eq!(list.advance(), Some(peek.as_path()));
                last = peek;
            }
        }
    }

    #[test]
    fn shuffle_keeps_current_song_and_previous_retraces_skips_across_rounds() {
        let mut list = Playlist::default();
        list.replace(tracks("abc"));
        list.advance();
        list.set_shuffle(true);
        assert_eq!(list.current().unwrap().0, Path::new("a"));
        let first = list.advance().unwrap().to_owned();
        assert_ne!(first, Path::new("a"));
        let second = list.advance().unwrap().to_owned();
        let third = list.advance().unwrap().to_owned();
        list.backwards = true;
        assert_eq!(list.advance(), Some(second.as_path()));
        assert_eq!(list.advance(), Some(first.as_path()));
        list.backwards = false;
        assert_eq!(list.advance(), Some(second.as_path()));
        assert_eq!(list.advance(), Some(third.as_path()));
        list.set_shuffle(false);
        assert_eq!(list.current().unwrap().0, &third);
        let expected = match third.to_str().unwrap() {
            "a" => "b",
            "b" => "c",
            _ => "a",
        };
        assert_eq!(list.advance(), Some(Path::new(expected)));
    }

    #[test]
    fn shuffle_updates_history_and_remaining_songs_after_changes_and_errors() {
        let mut list = Playlist::default();
        list.replace(tracks("ab"));
        list.advance();
        list.set_shuffle(true);
        assert_eq!(list.advance(), Some(Path::new("b")));
        list.reject_current();
        list.replace(tracks("bc"));
        assert_eq!(list.advance(), Some(Path::new("c")));
        assert_eq!(list.advance(), Some(Path::new("c")));
        list.reject_current();
        assert!(list.next().is_none());
        list.replace(Library::from([("b".into(), Stamp::fixture(8))]));
        assert_eq!(list.advance(), Some(Path::new("b")));
        list.replace(Library::new());
        assert!(list.advance().is_none());
    }
}
