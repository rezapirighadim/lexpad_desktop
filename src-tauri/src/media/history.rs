//! The history of films watched on this computer, as the windows see it: "Continue watching" in
//! the menu-bar panel (8 entries) and the Player tab's hero and History shelf (the whole history,
//! uiux `2026-12-05-desktop-player-tab-v3` §3), with "Find the file…" for a film that moved
//! (`relink`) and removing or clearing entries (`forget`).
//!
//! Listing stays cheap however long the history is: per entry one `stat` of its path (through
//! `Files::grant`); never the file's contents. The Mac App Store build resolves an entry's
//! security-scoped bookmark only when that stat fails (after a relaunch the sandbox refuses the
//! plain path; a moved film is found where it went); an entry whose path answers only has its
//! bookmark remembered for opening it (`Bookmarks::remember`). A film that is gone shows the frame
//! kept for it (`covers`), if one was made while it could be read.

use std::path::Path;

use serde::Serialize;

use super::bookmarks::{self, AppBookmarks};
use super::covers::{self, Covers};
use super::files::{self, FileRef, Files, Kind};
use super::resume::{self, Entry, Resume};
use super::series;
use super::thumbs;

/// An entry's file now (`None`: gone) and where it went, if it moved; `None` outside the history.
type Reach = Option<(Option<FileRef>, Option<resume::Moved>)>;

/// What `media_recent` lists when the caller names no `limit`: the panel's Continue watching row
/// and pages from before the Player tab.
pub const RECENT_DEFAULT: usize = 8;

/// The entries a caller's `limit` asks for: absent is `RECENT_DEFAULT`, and never more than the
/// store holds (`resume::MAX_ENTRIES`, what the Player tab asks for).
pub fn limit(asked: Option<u32>) -> usize {
    asked.map_or(RECENT_DEFAULT, |n| {
        usize::try_from(n).map_or(resume::MAX_ENTRIES, |n| n.min(resume::MAX_ENTRIES))
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentDto {
    /// The resume store's key, for `media_recent_remove` and `media_relink`.
    pub key: String,
    /// The file, granted again, when it is still where it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    pub name: String,
    pub position: f64,
    pub duration: f64,
    pub watched: bool,
    /// Seconds since 1970.
    pub updated: i64,
    /// The one "is the file still there" flag: true when it was moved or deleted (or, in the Mac
    /// App Store build, its bookmark no longer finds it).
    pub missing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode: Option<u32>,
    /// A small frame at `position` (320 px, JPEG over the lexmedia scheme), when the file is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
    /// The Player tab's still at the stop, up to `covers::WIDTH` wide (lexmedia): made while the
    /// file is there, and the kept one for a film that is gone (absent when none was ever made).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
}

/// A relinked entry, for the page: the entry as it now lists, and whether the picked file is the
/// very file the entry was (the same resume key: its name and size).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelinkDto {
    pub entry: RecentDto,
    pub same: bool,
}

/// The parts of the engine the history reads.
pub struct Library<'a> {
    pub resume: &'a Resume,
    pub files: &'a Files,
    pub bookmarks: &'a AppBookmarks,
    pub covers: &'a Covers,
}

impl Library<'_> {
    /// The history, newest first, at most `limit` entries.
    pub fn recent(&self, limit: usize) -> Vec<RecentDto> {
        let entries = self.resume.recent(limit);
        let reached: Vec<Reach> = entries.iter().map(|(k, e)| self.reach(k, e)).collect();
        let mut moves = Vec::new();
        let list = entries
            .into_iter()
            .zip(reached)
            .filter_map(|((key, mut e), reached)| {
                let (file, moved) = reached?;
                if let Some(m) = moved {
                    e.name = m
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(str::to_owned);
                    moves.push(m);
                }
                Some(self.dto(key, &e, file))
            })
            .collect();
        // Every film found elsewhere, written in one go.
        self.resume.moved_quietly_all(moves);
        list
    }

    /// One history entry and its file now (`None`: gone), reached as the listing reaches it: a
    /// film found elsewhere is remembered where it went. `None` for a key outside the history.
    pub fn find(&self, key: &str) -> Option<(Entry, Option<FileRef>)> {
        let e = self.resume.get(key)?;
        let (file, moved) = self.reach(key, &e)?;
        let e = match moved {
            Some(m) => self.resume.moved_quietly_all(vec![m]).pop().unwrap_or(e),
            None => e,
        };
        Some((e, file))
    }

    /// The entry's file now: its plain path first (one stat); the bookmark only when that fails,
    /// with where the film went when it moved. None for an entry outside the history (no path); a
    /// `None` file when it is gone.
    fn reach(&self, key: &str, e: &Entry) -> Reach {
        let path = e.path.as_deref()?;
        if let Some(f) = self.files.grant(path) {
            if let Some(kept) = e.bookmark.as_deref() {
                self.bookmarks.remember(path, kept);
            }
            return Some((Some(f), None));
        }
        // The Mac App Store build: the film is reached through its bookmark (found where it went,
        // a stale one made again; resolved once a run) and read inside a short access.
        let Some(kept) = e.bookmark.as_deref() else {
            return Some((None, None));
        };
        let read = |found: &bookmarks::Reached| {
            self.bookmarks
                .with_access(&found.path, || self.files.grant(&found.path))
        };
        let mut found = self.bookmarks.learn(kept);
        let mut file = found.as_ref().and_then(read);
        if file.is_none() && found.is_some() {
            // What this run learnt may be out of date: the film moved again since.
            found = self.bookmarks.relearn(kept);
            file = found.as_ref().and_then(read);
        }
        let reached = file.is_some();
        let moved = found
            .filter(|f| reached && (f.path != path || f.refreshed.is_some()))
            .map(|f| resume::Moved {
                key: key.to_owned(),
                path: f.path,
                bookmark: f.refreshed,
            });
        Some((file, moved))
    }

    /// How an entry lists, with its file (`None`: gone).
    pub fn dto(&self, key: String, e: &Entry, file: Option<FileRef>) -> RecentDto {
        let name = e.name.clone().unwrap_or_default();
        let parsed = series::parse(&name);
        let file_id = file.map(|f| f.id);
        let cover = match &file_id {
            Some(_) => Some(covers::url(&key, thumbs::snap(e.position) * 1000)),
            None => self.covers.kept(&key).map(|ms| covers::url(&key, ms)),
        };
        RecentDto {
            thumb: file_id.as_ref().map(|id| thumbs::url(id, e.position)),
            cover,
            missing: file_id.is_none(),
            file_id,
            season: parsed.as_ref().and_then(|p| p.ep.season),
            episode: parsed.as_ref().map(|p| p.ep.episode),
            name,
            position: e.position,
            duration: e.duration,
            watched: e.watched,
            updated: e.updated,
            key,
        }
    }

    /// "Find the file…": the history entry `key` now plays `picked`, which the learner chose in the
    /// Open panel. Its place, watched mark, subtitle choices and offsets and its kept frame come
    /// along (under the new file's key when it is another file); `remember` (the learner keeps
    /// recent files) makes the new file's bookmark in the Mac App Store build.
    pub fn relink(&self, key: &str, picked: &Path, remember: bool) -> Result<RelinkDto, String> {
        let old = self
            .resume
            .get(key)
            .filter(|e| e.path.is_some())
            .ok_or("unknown_entry")?;
        let file = self
            .files
            .grant(picked)
            .ok_or_else(|| files::unreachable(picked).to_string())?;
        if file.kind != Kind::Video {
            return Err("no_video".into());
        }
        let path = self.files.path(&file.id).ok_or("unknown_file")?;
        let to = resume::key_for(&path, file.size);
        if let Some(p) = old.path.as_deref() {
            self.bookmarks.forget(p);
        }
        let bookmark = if remember {
            self.bookmarks.make(&path)
        } else {
            None
        };
        let entry = self
            .resume
            .relink(key, &to, &path, bookmark)
            .ok_or("unknown_entry")?;
        self.covers.rename(key, &to);
        Ok(RelinkDto {
            same: to == key,
            entry: self.dto(to, &entry, Some(file)),
        })
    }

    /// Removes one entry from the history (`key`), or all of them: their bookmarks and kept frames
    /// go too; positions stay, so a film opened again still resumes.
    pub fn forget(&self, key: Option<&str>) {
        match key {
            Some(k) => {
                if let Some(path) = self.resume.get(k).and_then(|e| e.path) {
                    self.bookmarks.forget(&path);
                }
                self.covers.remove(k);
            }
            None => {
                for (_, e) in self.resume.recent(usize::MAX) {
                    if let Some(path) = e.path {
                        self.bookmarks.forget(&path);
                    }
                }
                self.covers.clear();
            }
        }
        self.resume.forget_recent(key);
    }

    /// The keys whose frames are kept: the history's newest `covers::KEPT_MAX`.
    pub fn kept_keys(&self) -> Vec<String> {
        self.resume
            .recent(covers::KEPT_MAX)
            .into_iter()
            .map(|(k, _)| k)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Instant;

    struct Fixture {
        dir: PathBuf,
        resume: Resume,
        files: Files,
        bookmarks: AppBookmarks,
        covers: Covers,
    }

    impl Fixture {
        fn new(bookmarks: bool) -> Fixture {
            let dir = std::env::temp_dir().join(format!("lexpad-history-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(dir.join("films")).unwrap();
            Fixture {
                resume: Resume::load(Some(dir.join("media-resume.json"))),
                files: Files::default(),
                bookmarks: super::super::bookmarks::real(bookmarks),
                covers: Covers::new(Some(dir.join(covers::DIR))),
                dir,
            }
        }

        fn lib(&self) -> Library<'_> {
            Library {
                resume: &self.resume,
                files: &self.files,
                bookmarks: &self.bookmarks,
                covers: &self.covers,
            }
        }

        /// A film in the history, watched to `at` seconds.
        fn watched(&self, name: &str, bytes: &[u8], at: f64) -> (String, PathBuf) {
            let path = self.dir.join("films").join(name);
            std::fs::write(&path, bytes).unwrap();
            let key = resume::key_for(&path, bytes.len() as u64);
            self.resume.save_position(&key, at, 5400.0, Some(&path));
            (key, path)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn the_limit_is_eight_by_default_and_never_past_the_store() {
        assert_eq!(limit(None), 8);
        assert_eq!(limit(Some(40)), 40);
        assert_eq!(limit(Some(2000)), resume::MAX_ENTRIES);
        assert_eq!(limit(Some(u32::MAX)), resume::MAX_ENTRIES);
        assert_eq!(limit(Some(0)), 0);
    }

    #[test]
    fn a_film_that_is_there_has_an_id_a_thumb_and_a_cover() {
        let f = Fixture::new(false);
        let (key, _) = f.watched("Film.mkv", b"film", 383.0);
        let list = f.lib().recent(limit(None));
        assert_eq!(list.len(), 1);
        let e = &list[0];
        assert!(!e.missing && e.file_id.is_some());
        assert!(e.thumb.as_deref().unwrap().ends_with("/380000.jpg"));
        assert_eq!(
            e.cover.as_deref(),
            Some(covers::url(&key, 380_000).as_str())
        );
        // The page reads the field names it was promised.
        let v = serde_json::to_value(e).unwrap();
        for field in [
            "key", "fileId", "name", "position", "missing", "thumb", "cover",
        ] {
            assert!(v.get(field).is_some(), "{field}");
        }
        assert!(v.get("present").is_none(), "missing is the one flag");
    }

    #[test]
    fn a_gone_film_shows_its_kept_frame_or_none() {
        let f = Fixture::new(false);
        let (key, path) = f.watched("Gone.mkv", b"gone", 383.0);
        std::fs::remove_file(&path).unwrap();
        let e = &f.lib().recent(8)[0];
        assert!(e.missing && e.file_id.is_none() && e.thumb.is_none());
        assert_eq!(
            e.cover, None,
            "no frame was ever made: nothing is shown as one"
        );
        f.covers.put(&key, 380_000, b"jpeg");
        let e = &f.lib().recent(8)[0];
        assert_eq!(
            e.cover.as_deref(),
            Some(covers::url(&key, 380_000).as_str())
        );
        // Removed from the history: its frame goes with it.
        f.lib().forget(Some(&key));
        assert!(f.lib().recent(8).is_empty());
        assert_eq!(f.covers.kept(&key), None);
    }

    #[test]
    fn clearing_the_history_deletes_every_kept_frame() {
        let f = Fixture::new(false);
        let (a, _) = f.watched("A.mkv", b"a", 100.0);
        let (b, _) = f.watched("B.mkv", b"bb", 100.0);
        f.covers.put(&a, 100_000, b"a");
        f.covers.put(&b, 100_000, b"b");
        f.lib().forget(None);
        assert!(f.lib().recent(8).is_empty());
        assert_eq!((f.covers.kept(&a), f.covers.kept(&b)), (None, None));
        // Positions stay: the film still resumes.
        assert_eq!(f.resume.get(&a).unwrap().position, 100.0);
    }

    #[test]
    fn relinking_the_same_file_keeps_the_key_and_everything_else() {
        let f = Fixture::new(false);
        let (key, path) = f.watched("Film.mkv", b"the film", 383.0);
        f.resume.update(&key, |e| {
            e.subtitle_offsets.insert("en".into(), -250);
            e.audio = Some(1);
        });
        f.covers.put(&key, 380_000, b"frame");
        std::fs::create_dir_all(f.dir.join("moved")).unwrap();
        let there = f.dir.join("moved").join("Film.mkv");
        std::fs::rename(&path, &there).unwrap();
        assert!(f.lib().recent(8)[0].missing);
        let r = f.lib().relink(&key, &there, true).unwrap();
        assert!(r.same);
        assert_eq!(r.entry.key, key);
        assert!(!r.entry.missing && r.entry.file_id.is_some());
        assert_eq!(r.entry.position, 383.0);
        assert_eq!(
            r.entry.cover.as_deref(),
            Some(covers::url(&key, 380_000).as_str())
        );
        let e = f.resume.get(&key).unwrap();
        assert_eq!((e.audio, e.subtitle_offsets["en"]), (Some(1), -250));
        assert_eq!(f.covers.kept(&key), Some(380_000));
        // It lists as found.
        assert!(!f.lib().recent(8)[0].missing);
    }

    #[test]
    fn relinking_another_file_moves_the_data_and_the_frame_to_its_key() {
        let f = Fixture::new(false);
        let (key, path) = f.watched("Film.mkv", b"the film", 383.0);
        f.resume.update(&key, |e| e.watched = false);
        f.covers.put(&key, 380_000, b"frame");
        std::fs::remove_file(&path).unwrap();
        let other = f.dir.join("films").join("Film.1080p.mp4");
        std::fs::write(&other, b"a bigger copy of the film").unwrap();
        let r = f.lib().relink(&key, &other, true).unwrap();
        assert!(!r.same);
        assert_ne!(r.entry.key, key);
        assert!(f.resume.get(&key).is_none());
        assert_eq!(r.entry.name, "Film.1080p.mp4");
        assert_eq!(r.entry.position, 383.0);
        assert_eq!(f.covers.kept(&key), None);
        assert_eq!(f.covers.kept(&r.entry.key), Some(380_000));
        // Only one entry: the found film, not a second one.
        assert_eq!(f.lib().recent(8).len(), 1);
    }

    #[test]
    fn relink_refuses_what_is_not_a_film_or_not_in_the_history() {
        let f = Fixture::new(false);
        let (key, _) = f.watched("Film.mkv", b"film", 383.0);
        let notes = f.dir.join("films").join("notes.txt");
        std::fs::write(&notes, b"x").unwrap();
        assert_eq!(f.lib().relink(&key, &notes, true).unwrap_err(), "no_video");
        assert_eq!(
            f.lib()
                .relink(&key, &f.dir.join("nothing.mkv"), true)
                .unwrap_err(),
            "file_gone"
        );
        let film = f.dir.join("films").join("Film.mkv");
        assert_eq!(
            f.lib().relink("0123", &film, true).unwrap_err(),
            "unknown_entry"
        );
    }

    /// The measurement asked for the Player tab (5 Dec 2026): a listing of 40 and of 2000 entries
    /// on a temporary folder, the plain path (dmg, Windows) and, on macOS, the Mac App Store path
    /// at its worst (every film moved since its bookmark was made, so each listing resolves every
    /// bookmark and reads inside its access). Prints the times; asserts only a generous bound.
    #[test]
    fn listing_the_whole_history_is_cheap() {
        for n in [40usize, 2000] {
            let f = Fixture::new(false);
            for i in 0..n {
                f.watched(
                    &format!("Show.S01E{i:04}.mkv"),
                    format!("{i}").as_bytes(),
                    600.0,
                );
            }
            // The first listing grants every file; the second is what a page sees after that.
            let t = Instant::now();
            assert_eq!(f.lib().recent(limit(Some(2000))).len(), n);
            let first = t.elapsed();
            let t = Instant::now();
            let list = f.lib().recent(limit(Some(2000)));
            let again = t.elapsed();
            assert!(list.iter().all(|e| !e.missing));
            println!(
                "media_recent plain path, {n} entries: first {:.2} ms, again {:.2} ms",
                first.as_secs_f64() * 1e3,
                again.as_secs_f64() * 1e3
            );
            assert!(again.as_millis() < 1_000, "{n}: {again:?}");
        }
    }

    /// The Mac App Store build's listing, measured headless on the real NSURL bookmarks (no sandbox
    /// here, so the sandbox's refusal of a plain path is played by a path that no longer answers).
    /// `moved`: every film really moved since its bookmark was made (the worst case: the system
    /// searches for each), else each is where its bookmark says (a relaunch).
    #[cfg(target_os = "macos")]
    fn measure_bookmarks(n: usize, moved: bool) {
        let mut f = Fixture::new(true);
        std::fs::create_dir_all(f.dir.join("moved")).unwrap();
        let mut keys = Vec::new();
        for i in 0..n {
            let (key, path) = f.watched(
                &format!("Show.S01E{i:04}.mkv"),
                format!("{i}").as_bytes(),
                600.0,
            );
            let b = f.bookmarks.make(&path).expect("a bookmark");
            f.resume.update(&key, |e| e.bookmark = Some(b));
            keys.push((key, path));
        }
        // A fresh run: nothing learnt yet.
        f.bookmarks = super::super::bookmarks::real(true);
        // The history's paths no longer answer: the films moved, or (a relaunch) the sandbox
        // refuses them, played here by a path under a folder that is not there.
        let refuse = |f: &Fixture| {
            let moves = keys
                .iter()
                .map(|(key, path)| resume::Moved {
                    key: key.clone(),
                    path: f.dir.join("refused").join(path.file_name().unwrap()),
                    bookmark: None,
                })
                .collect();
            f.resume.moved_quietly_all(moves);
        };
        if moved {
            for (_, path) in &keys {
                std::fs::rename(path, f.dir.join("moved").join(path.file_name().unwrap())).unwrap();
            }
        } else {
            refuse(&f);
        }
        let t = Instant::now();
        let list = f.lib().recent(limit(Some(2000)));
        let first = t.elapsed();
        assert_eq!(list.len(), n);
        assert!(list.iter().all(|e| !e.missing), "every film is reached");
        // The next listing in the same run: the sandbox refuses the plain paths again, and every
        // bookmark answers from memory (no resolution), read inside its access.
        refuse(&f);
        let t = Instant::now();
        let list = f.lib().recent(limit(Some(2000)));
        let again = t.elapsed();
        assert!(list.iter().all(|e| !e.missing));
        println!(
            "media_recent bookmark path ({}), {n} entries: first listing {:.1} ms, again {:.1} ms",
            if moved {
                "every film moved"
            } else {
                "relaunch"
            },
            first.as_secs_f64() * 1e3,
            again.as_secs_f64() * 1e3
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn listing_with_bookmarks_after_a_relaunch_is_measured() {
        measure_bookmarks(40, false);
        measure_bookmarks(2000, false);
        measure_bookmarks(40, true);
    }

    /// Every one of 2000 films moved: minutes of the system's searching; run by hand
    /// (`cargo test --lib listing_2000_moved -- --ignored --nocapture`).
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn listing_2000_moved_films_is_measured() {
        measure_bookmarks(2000, true);
    }
}
