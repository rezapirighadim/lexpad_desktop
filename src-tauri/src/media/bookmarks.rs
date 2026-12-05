//! Continue watching after a relaunch in the Mac App Store build (owner-approved 2 Dec 2026).
//!
//! The sandbox lets the app read a film only while the learner's own choice (the Open panel, a drop,
//! Open With) is alive; after a relaunch the path in the history is out of reach, and the film read
//! "moved" although it never moved. So when a film is opened, an app-scoped security bookmark of it is
//! made and kept with its history entry (`resume::Entry::bookmark`, base64). On the next run:
//!
//! - listing Continue watching resolves each bookmark (a moved film is found where it went, and a
//!   stale bookmark is made again), then reads the file inside a short access;
//! - opening the film starts the access (`startAccessingSecurityScopedResource`) and closing it stops
//!   it (`MediaState::add_session` / `close_session`), counted, so two sessions of one film share it;
//! - removing the film from the history deletes its bookmark (`Resume::forget_recent`, `forget`).
//!
//! The dmg and Windows builds keep no bookmarks (`enabled` false): there a granted path is readable.
//! Nothing here asks the learner anything.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::Engine as _;

/// The system's bookmarks: make one for a path the app can read now, resolve one back to a URL and
/// its path (and whether it is stale), and start or stop the access a resolved URL carries.
pub trait System: Send + Sync {
    type Url: Clone + Send + Sync;
    fn create(&self, path: &Path) -> Option<Vec<u8>>;
    fn resolve(&self, data: &[u8]) -> Option<Resolved<Self::Url>>;
    fn start(&self, url: &Self::Url) -> bool;
    fn stop(&self, url: &Self::Url);
}

pub struct Resolved<U> {
    pub url: U,
    pub path: PathBuf,
    pub stale: bool,
}

/// What a kept bookmark says now: where the film is, and a new bookmark when the old one was stale.
#[derive(Debug, PartialEq, Eq)]
pub struct Reached {
    pub path: PathBuf,
    pub refreshed: Option<String>,
}

pub struct Bookmarks<S: System> {
    system: S,
    enabled: bool,
    /// The bookmark of each film this run learnt of, by its path now.
    known: Mutex<HashMap<PathBuf, Vec<u8>>>,
    /// Resolving is the slow part (measured 5 Dec 2026: milliseconds a bookmark, tens of them for a
    /// moved film), so each is resolved once a run: the URL by its path, and the path each kept
    /// bookmark led to. Listing the history again, or opening a film from it, resolves nothing.
    urls: Mutex<HashMap<PathBuf, S::Url>>,
    learned: Mutex<HashMap<String, PathBuf>>,
    /// Films whose access is started, with how many sessions use it.
    open: Mutex<HashMap<PathBuf, (S::Url, usize)>>,
}

fn encode(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn decode(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

impl<S: System> Bookmarks<S> {
    pub fn new(system: S, enabled: bool) -> Self {
        Self {
            system,
            enabled,
            known: Mutex::new(HashMap::new()),
            urls: Mutex::new(HashMap::new()),
            learned: Mutex::new(HashMap::new()),
            open: Mutex::new(HashMap::new()),
        }
    }

    /// A bookmark of a film the app can read now (just chosen, or its access started), to keep with
    /// its history entry. None where bookmarks are not kept.
    pub fn make(&self, path: &Path) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let data = self.system.create(path)?;
        if let Ok(mut known) = self.known.lock() {
            known.insert(path.to_path_buf(), data.clone());
        }
        Some(encode(&data))
    }

    /// A kept bookmark (base64): where its film is now, remembered for `begin`; a stale one is made
    /// again inside a short access (`refreshed`). None when it no longer resolves (deleted).
    /// Resolved once a run: a bookmark learnt before answers from memory (`refreshed` none).
    pub fn learn(&self, kept: &str) -> Option<Reached> {
        if !self.enabled {
            return None;
        }
        let before = self.learned.lock().ok().and_then(|l| l.get(kept).cloned());
        if let Some(path) = before {
            return Some(Reached {
                path,
                refreshed: None,
            });
        }
        self.resolve_kept(kept)
    }

    /// `learn` again from the system, whatever this run learnt: the film may have moved since.
    pub fn relearn(&self, kept: &str) -> Option<Reached> {
        if !self.enabled {
            return None;
        }
        if let Ok(mut l) = self.learned.lock() {
            l.remove(kept);
        }
        self.resolve_kept(kept)
    }

    fn resolve_kept(&self, kept: &str) -> Option<Reached> {
        let data = decode(kept)?;
        let r = self.system.resolve(&data)?;
        let mut refreshed = None;
        let mut keep = data;
        if r.stale {
            let started = self.system.start(&r.url);
            if let Some(fresh) = self.system.create(&r.path) {
                refreshed = Some(encode(&fresh));
                keep = fresh;
            }
            if started {
                self.system.stop(&r.url);
            }
        }
        if let Ok(mut known) = self.known.lock() {
            known.insert(r.path.clone(), keep);
        }
        if let Ok(mut urls) = self.urls.lock() {
            urls.insert(r.path.clone(), r.url);
        }
        if let Ok(mut learned) = self.learned.lock() {
            learned.insert(kept.to_owned(), r.path.clone());
            if let Some(fresh) = &refreshed {
                learned.insert(fresh.clone(), r.path.clone());
            }
        }
        Some(Reached {
            path: r.path,
            refreshed,
        })
    }

    /// A kept bookmark (base64) of a film whose path still answers (the listing's plain stat
    /// passed): remembered for `begin` without resolving it, which is the slow part. A path this run
    /// already knows keeps what it learnt.
    pub fn remember(&self, path: &Path, kept: &str) {
        if !self.enabled {
            return;
        }
        let Ok(mut known) = self.known.lock() else {
            return;
        };
        if !known.contains_key(path) {
            if let Some(data) = decode(kept) {
                known.insert(path.to_path_buf(), data);
            }
        }
    }

    /// Starts the access to a film whose bookmark this run knows (counted; the first start resolves
    /// it). A film with no bookmark (chosen in this run) needs none: nothing happens.
    pub fn begin(&self, path: &Path) {
        if !self.enabled {
            return;
        }
        let Ok(mut open) = self.open.lock() else {
            return;
        };
        if let Some((_, n)) = open.get_mut(path) {
            *n += 1;
            return;
        }
        let url = self.urls.lock().ok().and_then(|u| u.get(path).cloned());
        let url = match url {
            Some(url) => url,
            None => {
                let data = self.known.lock().ok().and_then(|k| k.get(path).cloned());
                let Some(data) = data else { return };
                let Some(r) = self.system.resolve(&data) else {
                    return;
                };
                if let Ok(mut urls) = self.urls.lock() {
                    urls.insert(path.to_path_buf(), r.url.clone());
                }
                r.url
            }
        };
        if self.system.start(&url) {
            open.insert(path.to_path_buf(), (url, 1));
        }
    }

    /// Ends one use of a film's access; the last one stops it.
    pub fn end(&self, path: &Path) {
        let Ok(mut open) = self.open.lock() else {
            return;
        };
        let last = match open.get_mut(path) {
            Some((_, n)) if *n > 1 => {
                *n -= 1;
                false
            }
            Some(_) => true,
            None => false,
        };
        if last {
            if let Some((url, _)) = open.remove(path) {
                self.system.stop(&url);
            }
        }
    }

    /// Runs `read` with the film's access started (listing Continue watching).
    pub fn with_access<T>(&self, path: &Path, read: impl FnOnce() -> T) -> T {
        self.begin(path);
        let out = read();
        self.end(path);
        out
    }

    /// The film left the history: its bookmark is forgotten in this run too.
    pub fn forget(&self, path: &Path) {
        if let Ok(mut known) = self.known.lock() {
            known.remove(path);
        }
        if let Ok(mut urls) = self.urls.lock() {
            urls.remove(path);
        }
        if let Ok(mut learned) = self.learned.lock() {
            learned.retain(|_, p| p != path);
        }
    }

    #[cfg(test)]
    fn started(&self) -> usize {
        self.open.lock().map(|o| o.len()).unwrap_or(0)
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::path::{Path, PathBuf};

    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2_foundation::{
        NSData, NSString, NSURLBookmarkCreationOptions, NSURLBookmarkResolutionOptions, NSURL,
    };

    /// macOS: app-scoped security bookmarks (NSURL).
    pub struct Mac;

    impl super::System for Mac {
        type Url = Retained<NSURL>;

        fn create(&self, path: &Path) -> Option<Vec<u8>> {
            let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
            url.bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
                NSURLBookmarkCreationOptions::WithSecurityScope,
                None,
                None,
            )
            .ok()
            .map(|d| d.to_vec())
        }

        fn resolve(&self, data: &[u8]) -> Option<super::Resolved<Retained<NSURL>>> {
            let data = NSData::with_bytes(data);
            let mut stale = Bool::NO;
            // SAFETY: `stale` is a valid pointer for the call.
            let url = unsafe {
                NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
                    &data,
                    NSURLBookmarkResolutionOptions::WithSecurityScope
                        | NSURLBookmarkResolutionOptions::WithoutUI,
                    None,
                    &mut stale,
                )
            }
            .ok()?;
            let path = PathBuf::from(url.path()?.to_string());
            Some(super::Resolved {
                url,
                path,
                stale: stale.as_bool(),
            })
        }

        fn start(&self, url: &Retained<NSURL>) -> bool {
            // SAFETY: a URL resolved from a security-scoped bookmark; stopped once (`Bookmarks::end`).
            unsafe { url.startAccessingSecurityScopedResource() }
        }

        fn stop(&self, url: &Retained<NSURL>) {
            // SAFETY: paired with a start that returned true.
            unsafe { url.stopAccessingSecurityScopedResource() }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    use std::path::Path;

    /// Elsewhere a granted path stays readable: no bookmarks.
    pub struct Mac;

    impl super::System for Mac {
        type Url = ();
        fn create(&self, _: &Path) -> Option<Vec<u8>> {
            None
        }
        fn resolve(&self, _: &[u8]) -> Option<super::Resolved<()>> {
            None
        }
        fn start(&self, _: &()) -> bool {
            false
        }
        fn stop(&self, _: &()) {}
    }
}

/// The app's bookmarks: kept only in the Mac App Store build (`config::MAS`).
pub type AppBookmarks = Bookmarks<system::Mac>;

pub fn for_this_build() -> AppBookmarks {
    Bookmarks::new(system::Mac, crate::config::MAS)
}

/// The system's real bookmarks, on or off whatever the build (tests: the Mac App Store path headless).
#[cfg(test)]
pub fn real(enabled: bool) -> AppBookmarks {
    Bookmarks::new(system::Mac, enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A bookmark is the path's bytes; `moved` sends it elsewhere, `stale` marks it so.
    #[derive(Default)]
    struct Fake {
        moved: Mutex<HashMap<PathBuf, PathBuf>>,
        stale: Mutex<bool>,
        gone: Mutex<bool>,
        starts: AtomicUsize,
        stops: AtomicUsize,
        creates: AtomicUsize,
    }

    impl System for Fake {
        type Url = PathBuf;
        fn create(&self, path: &Path) -> Option<Vec<u8>> {
            self.creates.fetch_add(1, Ordering::SeqCst);
            Some(path.to_string_lossy().as_bytes().to_vec())
        }
        fn resolve(&self, data: &[u8]) -> Option<Resolved<PathBuf>> {
            if *self.gone.lock().unwrap() {
                return None;
            }
            let p = PathBuf::from(String::from_utf8(data.to_vec()).ok()?);
            let p = self.moved.lock().unwrap().get(&p).cloned().unwrap_or(p);
            Some(Resolved {
                url: p.clone(),
                path: p,
                stale: *self.stale.lock().unwrap(),
            })
        }
        fn start(&self, _: &PathBuf) -> bool {
            self.starts.fetch_add(1, Ordering::SeqCst);
            true
        }
        fn stop(&self, _: &PathBuf) {
            self.stops.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn film() -> PathBuf {
        PathBuf::from("/Users/me/Movies/Film.mkv")
    }

    #[test]
    fn a_build_without_bookmarks_keeps_none_and_starts_nothing() {
        let b = Bookmarks::new(Fake::default(), false);
        assert_eq!(b.make(&film()), None);
        assert_eq!(b.learn("AAAA"), None);
        b.begin(&film());
        assert_eq!(b.system.starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_kept_bookmark_opens_the_film_after_a_relaunch_and_closing_stops_it() {
        let first = Bookmarks::new(Fake::default(), true);
        let kept = first.make(&film()).unwrap();
        // A relaunch: a new run knows only what the history kept.
        let b = Bookmarks::new(Fake::default(), true);
        b.begin(&film());
        assert_eq!(b.started(), 0, "no access before the bookmark is learnt");
        let reached = b.learn(&kept).unwrap();
        assert_eq!(
            reached,
            Reached {
                path: film(),
                refreshed: None
            }
        );
        b.begin(&film());
        b.begin(&film());
        assert_eq!(
            b.system.starts.load(Ordering::SeqCst),
            1,
            "two sessions share one access"
        );
        b.end(&film());
        assert_eq!(b.system.stops.load(Ordering::SeqCst), 0);
        b.end(&film());
        assert_eq!(b.system.stops.load(Ordering::SeqCst), 1);
        assert_eq!(b.started(), 0);
        b.end(&film());
        assert_eq!(
            b.system.stops.load(Ordering::SeqCst),
            1,
            "an extra end stops nothing"
        );
    }

    #[test]
    fn a_stale_bookmark_is_made_again_and_a_moved_film_is_found() {
        let first = Bookmarks::new(Fake::default(), true);
        let kept = first.make(&film()).unwrap();
        let fake = Fake::default();
        let there = PathBuf::from("/Users/me/Films/Film.mkv");
        fake.moved.lock().unwrap().insert(film(), there.clone());
        *fake.stale.lock().unwrap() = true;
        let b = Bookmarks::new(fake, true);
        let r = b.learn(&kept).unwrap();
        assert_eq!(r.path, there);
        assert_eq!(
            r.refreshed,
            Some(encode(there.to_string_lossy().as_bytes()))
        );
        // The refresh ran inside a short access, which it closed.
        assert_eq!(b.system.starts.load(Ordering::SeqCst), 1);
        assert_eq!(b.system.stops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_deleted_film_resolves_to_nothing_and_a_forgotten_one_is_never_opened() {
        let first = Bookmarks::new(Fake::default(), true);
        let kept = first.make(&film()).unwrap();
        let gone = Fake::default();
        *gone.gone.lock().unwrap() = true;
        assert_eq!(Bookmarks::new(gone, true).learn(&kept), None);
        let b = Bookmarks::new(Fake::default(), true);
        b.learn(&kept);
        b.forget(&film());
        b.begin(&film());
        assert_eq!(b.system.starts.load(Ordering::SeqCst), 0);
    }

    /// Counts the system's resolutions (the slow call).
    struct Counting(Fake, AtomicUsize);

    impl System for Counting {
        type Url = PathBuf;
        fn create(&self, path: &Path) -> Option<Vec<u8>> {
            self.0.create(path)
        }
        fn resolve(&self, data: &[u8]) -> Option<Resolved<PathBuf>> {
            self.1.fetch_add(1, Ordering::SeqCst);
            self.0.resolve(data)
        }
        fn start(&self, url: &PathBuf) -> bool {
            self.0.start(url)
        }
        fn stop(&self, url: &PathBuf) {
            self.0.stop(url)
        }
    }

    #[test]
    fn a_bookmark_is_resolved_once_a_run() {
        let kept = Bookmarks::new(Fake::default(), true).make(&film()).unwrap();
        let b = Bookmarks::new(Counting(Fake::default(), AtomicUsize::new(0)), true);
        let resolved = || b.system.1.load(Ordering::SeqCst);
        // Listing, listing again, reading inside an access, opening: one resolution.
        assert_eq!(b.learn(&kept).unwrap().path, film());
        assert_eq!(b.learn(&kept).unwrap().path, film());
        b.with_access(&film(), || ());
        b.begin(&film());
        b.end(&film());
        assert_eq!(resolved(), 1);
        // Asked again from the system (the film may have moved): once more.
        assert_eq!(b.relearn(&kept).unwrap().path, film());
        assert_eq!(resolved(), 2);
        // Forgotten: nothing is left to answer from memory.
        b.forget(&film());
        b.begin(&film());
        assert_eq!(b.started(), 0);
        b.learn(&kept);
        assert_eq!(resolved(), 3);
    }

    #[test]
    fn a_film_whose_path_answers_is_remembered_without_resolving() {
        let first = Bookmarks::new(Fake::default(), true);
        let kept = first.make(&film()).unwrap();
        let b = Bookmarks::new(Fake::default(), true);
        b.remember(&film(), &kept);
        // Opening it still starts its access (resolved only then).
        b.begin(&film());
        assert_eq!(b.started(), 1);
        b.end(&film());
        // Elsewhere nothing is kept.
        let off = Bookmarks::new(Fake::default(), false);
        off.remember(&film(), &kept);
        off.begin(&film());
        assert_eq!(off.system.starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn listing_reads_inside_a_short_access() {
        let first = Bookmarks::new(Fake::default(), true);
        let kept = first.make(&film()).unwrap();
        let b = Bookmarks::new(Fake::default(), true);
        b.learn(&kept);
        let seen = b.with_access(&film(), || b.started());
        assert_eq!(seen, 1);
        assert_eq!(b.started(), 0);
    }

    /// The real macOS bookmarks, headless (no window, no sandbox here): a bookmark made of a film
    /// still finds it after the film is moved, and one of a deleted film resolves to nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_bookmark_follows_a_moved_film_and_drops_a_deleted_one() {
        let dir = std::env::temp_dir().join(format!("lexpad-bookmark-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("Films")).unwrap();
        let film = dir.join("Film.mp4");
        std::fs::write(&film, b"not really a film").unwrap();
        let b = Bookmarks::new(system::Mac, true);
        let kept = b.make(&film).expect("a bookmark of a readable file");
        let moved = dir.join("Films").join("Film.mp4");
        std::fs::rename(&film, &moved).unwrap();
        let again = Bookmarks::new(system::Mac, true);
        let found = again.learn(&kept).expect("the moved film is found");
        assert_eq!(
            found.path.canonicalize().unwrap(),
            moved.canonicalize().unwrap()
        );
        std::fs::remove_file(&moved).unwrap();
        assert_eq!(Bookmarks::new(system::Mac, true).learn(&kept), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
