//! The Player tab's covers (uiux `2026-12-05-desktop-player-tab-v3` §3.1–3.3): a still of each film
//! in the history at the place it stopped, up to `WIDTH` px wide, for the big Continue hero and the
//! History shelf (the page scales it down).
//!
//! A cover is made by FFmpeg while the film can be read (`protocol`'s `/c/<key>/<ms>.jpg`, and once
//! more as a film window's session closes) and **kept on disk** by the history entry's resume key
//! (`media-covers/<key>/<ms>.jpg` in the app's data folder), so a film that was moved or deleted
//! still shows its real frame (spec 3.3: "moved file: the real frame, grayscale"). One frame per
//! entry: a newer stop replaces the older. Removing an entry from the history, or clearing it,
//! deletes its frame; a relinked entry takes its frame to its new key; at most `KEPT_MAX` frames
//! are kept (the newest entries'), so the folder never grows with the 2000-entry history.

use std::path::{Path, PathBuf};

use super::protocol;

/// A cover's widest: the hero spans a 1920-px window at most; a narrower film keeps its own width.
pub const WIDTH: u32 = 1920;
/// The most frames kept on disk (about 150–300 KB each at `WIDTH`): far more than the shelf
/// shows at once, and a bound on the folder's size (under 100 MB) whatever the history holds.
pub const KEPT_MAX: usize = 300;
/// The folder in the app's data folder.
pub const DIR: &str = "media-covers";

/// A resume key as `resume::key_for` makes it: 32 lower-case hex digits. Anything else is never
/// a path on disk.
pub fn is_key(key: &str) -> bool {
    key.len() == 32
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The cover's address: the frame of history entry `key` at `ms` (already snapped).
pub fn url(key: &str, ms: u64) -> String {
    format!("{}/c/{key}/{ms}.jpg", protocol::base_url())
}

/// The frames kept on disk, by resume key. `None` folder: nothing is kept (tests, the smoke test).
pub struct Covers {
    dir: Option<PathBuf>,
}

impl Covers {
    pub fn new(dir: Option<PathBuf>) -> Covers {
        Covers { dir }
    }

    fn entry_dir(&self, key: &str) -> Option<PathBuf> {
        if !is_key(key) {
            return None;
        }
        self.dir.as_ref().map(|d| d.join(key))
    }

    /// The kept frame of `key` at exactly `ms`.
    pub fn get(&self, key: &str, ms: u64) -> Option<Vec<u8>> {
        std::fs::read(self.entry_dir(key)?.join(format!("{ms}.jpg"))).ok()
    }

    /// Which frame `key` keeps (its `ms`), if any: one small folder read, done only for an entry
    /// whose film is gone.
    pub fn kept(&self, key: &str) -> Option<u64> {
        std::fs::read_dir(self.entry_dir(key)?)
            .ok()?
            .flatten()
            .filter_map(|e| {
                e.file_name()
                    .to_str()?
                    .strip_suffix(".jpg")?
                    .parse::<u64>()
                    .ok()
            })
            .max()
    }

    /// Keeps `jpeg` as the frame of `key` at `ms`, in place of any older one (written whole, then
    /// renamed, so a crash never leaves half a picture).
    pub fn put(&self, key: &str, ms: u64, jpeg: &[u8]) {
        let Some(dir) = self.entry_dir(key) else {
            return;
        };
        if jpeg.is_empty() || std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let name = format!("{ms}.jpg");
        let tmp = dir.join(format!("{ms}.jpg.tmp"));
        if std::fs::write(&tmp, jpeg).is_err() || std::fs::rename(&tmp, dir.join(&name)).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                if e.file_name().to_str() != Some(name.as_str()) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }

    /// The entry left the history: its frame goes.
    pub fn remove(&self, key: &str) {
        if let Some(dir) = self.entry_dir(key) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// The entry moved to a new key (`media_relink`): its frame goes with it, in place of any the
    /// new key had.
    pub fn rename(&self, from: &str, to: &str) {
        let (Some(a), Some(b)) = (self.entry_dir(from), self.entry_dir(to)) else {
            return;
        };
        if a == b || !a.is_dir() {
            return;
        }
        let _ = std::fs::remove_dir_all(&b);
        if std::fs::rename(&a, &b).is_err() {
            let _ = std::fs::remove_dir_all(&a);
        }
    }

    /// Keeps only the frames of `keys` (the history's newest `KEPT_MAX`, or all its entries):
    /// everything else in the folder goes, a stray file included.
    pub fn retain(&self, keys: &[String]) {
        let Some(dir) = &self.dir else { return };
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let name = e.file_name();
            let keep = name
                .to_str()
                .is_some_and(|n| is_key(n) && keys.iter().any(|k| k == n));
            if !keep {
                remove_any(&e.path());
            }
        }
    }

    /// Every frame goes (the history was cleared).
    pub fn clear(&self) {
        self.retain(&[]);
    }
}

fn remove_any(path: &Path) {
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        std::env::temp_dir().join(format!("lexpad-covers-{}", uuid::Uuid::new_v4()))
    }

    const A: &str = "0123456789abcdef0123456789abcdef";
    const B: &str = "fedcba9876543210fedcba9876543210";

    #[test]
    fn only_a_resume_key_names_a_folder() {
        assert!(is_key(A));
        assert!(!is_key("../../etc"));
        assert!(!is_key(&A.to_uppercase()));
        assert!(!is_key(&A[..31]));
        assert!(url(A, 120_000).ends_with(&format!("/c/{A}/120000.jpg")));
        let c = Covers::new(Some(temp()));
        c.put("../x", 0, b"j");
        assert_eq!(c.get("../x", 0), None);
    }

    #[test]
    fn a_kept_frame_lives_until_its_entry_goes() {
        let dir = temp();
        let c = Covers::new(Some(dir.clone()));
        assert_eq!(c.kept(A), None);
        c.put(A, 10_000, b"first");
        assert_eq!(c.kept(A), Some(10_000));
        // A newer stop replaces the older frame.
        c.put(A, 380_000, b"second");
        assert_eq!(c.kept(A), Some(380_000));
        assert_eq!(c.get(A, 10_000), None);
        assert_eq!(c.get(A, 380_000).as_deref(), Some(&b"second"[..]));
        // Survives a restart (it is on disk).
        assert_eq!(Covers::new(Some(dir.clone())).kept(A), Some(380_000));
        // Removed from the history: gone.
        c.remove(A);
        assert_eq!(c.kept(A), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_relinked_entry_takes_its_frame_and_clearing_takes_all() {
        let dir = temp();
        let c = Covers::new(Some(dir.clone()));
        c.put(A, 5_000, b"a");
        c.put(B, 7_000, b"old b");
        c.rename(A, B);
        assert_eq!(c.kept(A), None);
        assert_eq!(c.get(B, 5_000).as_deref(), Some(&b"a"[..]));
        assert_eq!(c.get(B, 7_000), None);
        // Renaming onto itself or from nothing changes nothing.
        c.rename(B, B);
        c.rename(A, B);
        assert_eq!(c.kept(B), Some(5_000));
        // Only the history's keys are kept; a stray file goes too.
        c.put(A, 1_000, b"a again");
        std::fs::write(dir.join("stray.txt"), b"x").unwrap();
        c.retain(&[B.to_owned()]);
        assert_eq!((c.kept(A), c.kept(B)), (None, Some(5_000)));
        assert!(!dir.join("stray.txt").exists());
        c.clear();
        assert_eq!(c.kept(B), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn without_a_folder_nothing_is_kept() {
        let c = Covers::new(None);
        c.put(A, 0, b"j");
        assert_eq!(c.kept(A), None);
        c.remove(A);
        c.clear();
    }
}
