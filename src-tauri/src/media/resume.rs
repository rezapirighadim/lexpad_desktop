//! Where each video was left, on this computer only (`media-resume.json` in
//! the app's data folder): the position, and the learner's choices for that
//! video (audio track, audio delay, each subtitle's offset), so an episode
//! opens where it stopped and as it was set. Keyed by the file's name and
//! size, not its path, so a moved or renamed folder still resumes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The most videos remembered; the oldest go first. Also the most the Player
/// tab asks `media_recent` for (its whole history).
pub const MAX_ENTRIES: usize = 2000;
/// Near the start, a position is not worth keeping.
const MIN_POSITION: f64 = 10.0;
/// This close to the end (or past 95%), the video counts as watched and
/// opens from the start next time.
const END_MARGIN: f64 = 30.0;
const WATCHED_SHARE: f64 = 0.95;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub position: f64,
    pub duration: f64,
    pub watched: bool,
    /// Seconds since 1970, for forgetting the oldest.
    pub updated: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<usize>,
    #[serde(skip_serializing_if = "is_zero")]
    pub audio_delay_ms: i64,
    /// The file's name and where it was, for "Continue watching" (on this
    /// computer only); absent while the learner keeps no recent files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<std::path::PathBuf>,
    /// The Mac App Store build's app-scoped security bookmark of the file (base64), so Continue
    /// watching reaches it after a relaunch (`bookmarks.rs`); gone with the entry's path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bookmark: Option<String>,
    /// Subtitle offsets by the track's key (the page's own key for it).
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub subtitle_offsets: HashMap<String, i64>,
    /// Words saved from the Player on this computer while this video played,
    /// for the "minutes left" note (`notify::film`): "You saved 12 words from it."
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub words: u32,
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

pub fn key_for(path: &Path, size: u64) -> String {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let mut h = Sha256::new();
    h.update(name.as_bytes());
    h.update(size.to_le_bytes());
    h.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A history entry's film found elsewhere (`Resume::moved_quietly_all`), with its bookmark made
/// again when it was stale.
#[derive(Debug, Clone)]
pub struct Moved {
    pub key: String,
    pub path: PathBuf,
    pub bookmark: Option<String>,
}

pub struct Resume {
    file: Option<PathBuf>,
    entries: Mutex<HashMap<String, Entry>>,
}

impl Resume {
    pub fn load(file: Option<PathBuf>) -> Resume {
        let entries = file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Resume {
            file,
            entries: Mutex::new(entries),
        }
    }

    /// The remembered files, newest first.
    pub fn recent(&self, max: usize) -> Vec<(String, Entry)> {
        let Ok(entries) = self.entries.lock() else {
            return Vec::new();
        };
        let mut list: Vec<(String, Entry)> = entries
            .iter()
            .filter(|(_, e)| e.path.is_some())
            .map(|(k, e)| (k.clone(), e.clone()))
            .collect();
        list.sort_by_key(|e| std::cmp::Reverse(e.1.updated));
        list.truncate(max);
        list
    }

    /// Forgets that a file was watched recently (its position stays).
    pub fn forget_recent(&self, key: Option<&str>) {
        let keys: Vec<String> = match key {
            Some(k) => vec![k.to_owned()],
            None => self
                .entries
                .lock()
                .map(|e| e.keys().cloned().collect())
                .unwrap_or_default(),
        };
        for k in keys {
            if self.get(&k).is_some_and(|e| e.path.is_some()) {
                self.update(&k, |e| {
                    e.name = None;
                    e.path = None;
                    e.bookmark = None;
                });
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<Entry> {
        self.entries.lock().ok()?.get(key).cloned()
    }

    /// Changes one video's entry and writes the file.
    pub fn update(&self, key: &str, change: impl FnOnce(&mut Entry)) -> Option<Entry> {
        self.write(key, change, true)
    }

    /// Where films went and their bookmarks made again (`bookmarks.rs`), for every film one listing
    /// found elsewhere: kept without moving them up the list, since the learner did nothing with
    /// them, and written once (a history of 2000 films found elsewhere must not rewrite the file
    /// 2000 times). Answers the entries that were moved (only those the history still keeps).
    pub fn moved_quietly_all(&self, moves: Vec<Moved>) -> Vec<Entry> {
        if moves.is_empty() {
            return Vec::new();
        }
        let (out, bytes) = {
            let Ok(mut entries) = self.entries.lock() else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for m in moves {
                let Some(e) = entries.get_mut(&m.key) else {
                    continue;
                };
                e.name = m
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned);
                e.path = Some(m.path);
                if m.bookmark.is_some() {
                    e.bookmark = m.bookmark;
                }
                out.push(e.clone());
            }
            if out.is_empty() {
                return out;
            }
            (out, serde_json::to_vec(&*entries).ok())
        };
        self.persist(bytes);
        out
    }

    /// "Find the file…" (`media_relink`): the history entry `from` now lives at
    /// `path`, whose resume key is `to` (the same key when the picked file is the
    /// same file: its name and size). Its place, watched mark, audio and subtitle
    /// choices and offsets come along; only the path, the name and the bookmark
    /// change (`bookmark`: the new file's, or none). Under a new key the old one
    /// goes, and an entry the new key had is replaced. The list's order is kept:
    /// the learner found the film, they did not watch it. None when `from` is
    /// not in the history.
    pub fn relink(
        &self,
        from: &str,
        to: &str,
        path: &Path,
        bookmark: Option<String>,
    ) -> Option<Entry> {
        let (out, bytes) = {
            let mut entries = self.entries.lock().ok()?;
            let mut e = entries.get(from).filter(|e| e.path.is_some())?.clone();
            e.name = path.file_name().and_then(|n| n.to_str()).map(str::to_owned);
            e.path = Some(path.to_path_buf());
            e.bookmark = bookmark;
            if from != to {
                entries.remove(from);
            }
            entries.insert(to.to_owned(), e.clone());
            (e, serde_json::to_vec(&*entries).ok())
        };
        self.persist(bytes);
        Some(out)
    }

    fn write(&self, key: &str, change: impl FnOnce(&mut Entry), bump: bool) -> Option<Entry> {
        let snapshot = {
            let mut entries = self.entries.lock().ok()?;
            let e = entries.entry(key.to_owned()).or_default();
            change(e);
            if bump {
                e.updated = chrono::Utc::now().timestamp();
            }
            let out = e.clone();
            if entries.len() > MAX_ENTRIES {
                let mut by_age: Vec<(String, i64)> = entries
                    .iter()
                    .map(|(k, v)| (k.clone(), v.updated))
                    .collect();
                by_age.sort_by_key(|(_, t)| *t);
                for (k, _) in by_age.into_iter().take(entries.len() - MAX_ENTRIES) {
                    entries.remove(&k);
                }
            }
            (out, serde_json::to_vec(&*entries).ok())
        };
        self.persist(snapshot.1);
        Some(snapshot.0)
    }

    /// Writes the whole store to its file.
    fn persist(&self, bytes: Option<Vec<u8>>) {
        if let (Some(file), Some(bytes)) = (&self.file, bytes) {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            // Written whole, then renamed, so a crash never leaves half a file.
            let tmp = file.with_extension("json.tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, file);
            }
        }
    }

    /// A word was saved from the Player while this video played. The history's
    /// order is left as it is: the learner's watching moves it, not a word.
    pub fn count_word(&self, key: &str) -> Option<Entry> {
        self.get(key)?;
        self.write(key, |e| e.words = e.words.saturating_add(1), false)
    }

    /// The player's position, every few seconds and on pause or close; the
    /// file is remembered for "Continue watching" when `recent` is given.
    pub fn save_position(
        &self,
        key: &str,
        position: f64,
        duration: f64,
        recent: Option<&Path>,
    ) -> Option<Entry> {
        self.update(key, |e| {
            e.duration = duration;
            if let Some(p) = recent {
                e.name = p.file_name().and_then(|n| n.to_str()).map(str::to_owned);
                e.path = Some(p.to_path_buf());
            }
            let near_end = duration > 0.0
                && (position >= duration - END_MARGIN || position >= duration * WATCHED_SHARE);
            if near_end {
                e.watched = true;
                e.position = 0.0;
            } else if position >= MIN_POSITION {
                e.position = position;
            } else {
                e.position = 0.0;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_counted_per_video_without_moving_the_history() {
        let r = Resume::load(None);
        assert_eq!(r.count_word("nothing"), None, "only a video it knows");
        r.save_position("a", 300.0, 3000.0, Some(Path::new("/x/A.mkv")));
        let before = r.get("a").unwrap().updated;
        r.count_word("a");
        let e = r.count_word("a").unwrap();
        assert_eq!(e.words, 2);
        assert_eq!(e.updated, before);
        // An entry with no words writes no field (older files read the same).
        r.save_position("b", 300.0, 3000.0, None);
        let json = serde_json::to_value(r.get("b").unwrap()).unwrap();
        assert!(json.get("words").is_none());
    }

    #[test]
    fn positions_watched_and_choices() {
        let file =
            std::env::temp_dir().join(format!("lexpad-resume-{}.json", uuid::Uuid::new_v4()));
        let r = Resume::load(Some(file.clone()));
        let k = key_for(Path::new("/x/Show.S01E01.mkv"), 1000);
        assert_eq!(k, key_for(Path::new("/elsewhere/Show.S01E01.mkv"), 1000));
        assert_ne!(k, key_for(Path::new("/x/Show.S01E01.mkv"), 1001));
        r.save_position(&k, 5.0, 1200.0, None);
        assert_eq!(r.get(&k).unwrap().position, 0.0);
        r.save_position(&k, 600.0, 1200.0, Some(Path::new("/x/Show.S01E01.mkv")));
        assert_eq!(r.recent(8)[0].1.name.as_deref(), Some("Show.S01E01.mkv"));
        assert_eq!(r.get(&k).unwrap().position, 600.0);
        r.update(&k, |e| {
            e.audio = Some(2);
            e.subtitle_offsets.insert("fa".into(), -500);
        });
        // Read back from disk.
        let again = Resume::load(Some(file.clone()));
        let e = again.get(&k).unwrap();
        assert_eq!((e.position, e.audio), (600.0, Some(2)));
        assert_eq!(e.subtitle_offsets["fa"], -500);
        again.save_position(&k, 1190.0, 1200.0, None);
        again.forget_recent(None);
        assert!(again.recent(8).is_empty());
        let e = again.get(&k).unwrap();
        assert!(e.watched);
        assert_eq!(e.position, 0.0);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_relinked_entry_keeps_its_place_choices_and_order() {
        let file =
            std::env::temp_dir().join(format!("lexpad-resume-{}.json", uuid::Uuid::new_v4()));
        let r = Resume::load(Some(file.clone()));
        let old = Path::new("/Volumes/Old/Film.mkv");
        let a = key_for(old, 1000);
        r.save_position(&a, 383.0, 5400.0, Some(old));
        r.update(&a, |e| {
            e.audio = Some(1);
            e.audio_delay_ms = 120;
            e.subtitle_offsets.insert("en".into(), -300);
            e.bookmark = Some("b2xk".into());
        });
        let b_path = Path::new("/x/Other.mkv");
        let b = key_for(b_path, 5);
        r.save_position(&b, 60.0, 600.0, Some(b_path));
        // Two seconds apart, so the order is the list's, not the clock's grain.
        r.entries.lock().unwrap().get_mut(&b).unwrap().updated -= 2;
        let order: Vec<String> = r.recent(8).into_iter().map(|(k, _)| k).collect();

        // The same file somewhere else: same key, new path, nothing else changes.
        let there = Path::new("/Users/me/Films/Film.mkv");
        let same = key_for(there, 1000);
        assert_eq!(same, a);
        let e = r.relink(&a, &same, there, Some("bmV3".into())).unwrap();
        assert_eq!(e.path.as_deref(), Some(there));
        assert_eq!(
            (e.position, e.audio, e.audio_delay_ms),
            (383.0, Some(1), 120)
        );
        assert_eq!(e.subtitle_offsets["en"], -300);
        assert_eq!(e.bookmark.as_deref(), Some("bmV3"));
        let now: Vec<String> = r.recent(8).into_iter().map(|(k, _)| k).collect();
        assert_eq!(now, order, "finding a file does not move it up the list");

        // Another file (a new name or size): the data moves to its key.
        let renamed = Path::new("/Users/me/Films/Film (1080p).mkv");
        let c = key_for(renamed, 2000);
        let e = r.relink(&a, &c, renamed, None).unwrap();
        assert!(r.get(&a).is_none(), "the old key goes");
        assert_eq!(r.get(&c).unwrap(), e);
        assert_eq!(e.name.as_deref(), Some("Film (1080p).mkv"));
        assert_eq!((e.position, e.duration, e.watched), (383.0, 5400.0, false));
        assert_eq!(e.bookmark, None);
        // Kept on disk.
        assert_eq!(
            Resume::load(Some(file.clone())).get(&c).unwrap().position,
            383.0
        );
        // An entry the new key had is replaced by the found one.
        let e = r.relink(&c, &b, b_path, None).unwrap();
        assert_eq!(e.position, 383.0);
        assert_eq!(r.recent(8).len(), 1);
        // Only a history entry can be relinked.
        assert!(r.relink("nothing", &a, there, None).is_none());
        r.forget_recent(Some(&b));
        assert!(r.relink(&b, &a, there, None).is_none());
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_bookmark_lives_and_goes_with_the_history_entry_and_a_move_keeps_the_order() {
        let file =
            std::env::temp_dir().join(format!("lexpad-resume-{}.json", uuid::Uuid::new_v4()));
        let r = Resume::load(Some(file.clone()));
        let a = key_for(Path::new("/x/A.mkv"), 1);
        let b = key_for(Path::new("/x/B.mkv"), 2);
        r.update(&a, |e| e.bookmark = Some("YQ==".into()));
        r.save_position(&a, 600.0, 1200.0, Some(Path::new("/x/A.mkv")));
        r.update(&b, |e| e.updated = 0);
        r.save_position(&b, 600.0, 1200.0, Some(Path::new("/x/B.mkv")));
        // Kept on disk, read back on the next run.
        assert_eq!(
            Resume::load(Some(file.clone()))
                .get(&a)
                .unwrap()
                .bookmark
                .as_deref(),
            Some("YQ==")
        );
        // A film found elsewhere with a fresh bookmark does not jump up the list.
        let first = r.recent(8)[0].0.clone();
        let moved = |key: &str, path: &str, bookmark: Option<&str>| Moved {
            key: key.to_owned(),
            path: PathBuf::from(path),
            bookmark: bookmark.map(str::to_owned),
        };
        r.moved_quietly_all(vec![moved(&a, "/y/A.mkv", Some("Yg=="))]);
        assert_eq!(r.recent(8)[0].0, first);
        assert_eq!(
            r.get(&a).unwrap().path.as_deref(),
            Some(Path::new("/y/A.mkv"))
        );
        assert_eq!(r.get(&a).unwrap().bookmark.as_deref(), Some("Yg=="));
        assert!(r
            .moved_quietly_all(vec![moved("not-kept", "/z", None)])
            .is_empty());
        // Removed from the history: the bookmark goes with it.
        r.forget_recent(Some(&a));
        assert_eq!(r.get(&a).unwrap().bookmark, None);
        let _ = std::fs::remove_file(&file);
    }
}
