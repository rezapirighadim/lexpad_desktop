//! The files the player may read: only those the learner gave it (dropped
//! on a window, chosen in the open dialog, opened with "Open with Lexpad"),
//! and the videos and subtitle files beside a video they gave (its other
//! episodes and their subtitles). A window never passes a path: it gets an
//! opaque id for each file, and every command takes the id.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

/// The extensions the player opens as video. Everything FFmpeg reads that
/// people actually have; the rest are refused before probing.
pub const VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "asf", "flv", "f4v", "ts", "m2ts", "mts",
    "mpg", "mpeg", "vob", "ogv", "3gp", "3g2", "divx", "rm", "rmvb", "mxf",
];
/// Text subtitle files the player reads.
pub const SUBTITLE_EXTS: &[&str] = &["srt", "vtt", "webvtt", "ass", "ssa"];
/// Subtitle files it recognises but cannot show: pictures (VobSub's
/// .idx/.sub, Blu-ray's .sup) and formats not read yet (SAMI, MicroDVD).
pub const UNSUPPORTED_SUBTITLE_EXTS: &[&str] = &["idx", "sub", "sup", "smi", "sami"];
/// What "Add a file…" offers first: the subtitle files a learner may have,
/// including two the player names but cannot read (.sub, .txt), so the
/// dialog shows them and the page can say why one did not load.
pub const PICK_SUBTITLE_EXTS: &[&str] = &["srt", "vtt", "webvtt", "ass", "ssa", "sub", "txt"];

/// One filter of the open dialog: its name and its extensions.
pub type PickFilter = (&'static str, Vec<&'static str>);

/// The open dialog's filters, in order. `what` is the page's ask
/// (`media_pick`'s `filter`): `subtitles` puts Subtitles first and All
/// files second, so a video can still be chosen; anything else, or none
/// (a page from before the ask), keeps the dialog as it always was.
/// macOS has no filter menu and joins every list into one, where "*"
/// would mean nothing: there Subtitles comes with the videos instead.
pub fn pick_filters(what: Option<&str>, macos: bool) -> Vec<PickFilter> {
    match what {
        Some("subtitles") if macos => vec![
            ("Subtitles", PICK_SUBTITLE_EXTS.to_vec()),
            ("Videos", VIDEO_EXTS.to_vec()),
        ],
        Some("subtitles") => vec![
            ("Subtitles", PICK_SUBTITLE_EXTS.to_vec()),
            ("All files", vec!["*"]),
        ],
        _ => {
            let mut both: Vec<&'static str> = VIDEO_EXTS.to_vec();
            both.extend_from_slice(SUBTITLE_EXTS);
            vec![
                ("Videos and subtitles", both),
                ("Videos", VIDEO_EXTS.to_vec()),
                ("Subtitles", SUBTITLE_EXTS.to_vec()),
            ]
        }
    }
}

/// "Find the file…" (`media_relink`): the film's own type first ("MKV files"), then "All files",
/// so a copy saved in another format can still be chosen. macOS has no filter menu and joins every
/// list into one, where "*" would mean nothing: there the videos come second instead. A film with
/// no extension gets the second list alone.
pub fn relink_filters(ext: &str, macos: bool) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    if !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        out.push((
            format!("{} files", ext.to_ascii_uppercase()),
            vec![ext.to_owned()],
        ));
    }
    if macos {
        out.push((
            "Videos".to_owned(),
            VIDEO_EXTS.iter().map(|e| (*e).to_owned()).collect(),
        ));
    } else {
        out.push(("All files".to_owned(), vec!["*".to_owned()]));
    }
    out
}

/// The most files one drop or one folder scan grants.
const MAX_GRANT: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Video,
    Subtitle,
    UnsupportedSubtitle,
    Other,
}

pub fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn kind_of(path: &Path) -> Kind {
    let ext = ext_of(path);
    if VIDEO_EXTS.contains(&ext.as_str()) {
        Kind::Video
    } else if SUBTITLE_EXTS.contains(&ext.as_str()) {
        Kind::Subtitle
    } else if UNSUPPORTED_SUBTITLE_EXTS.contains(&ext.as_str()) {
        Kind::UnsupportedSubtitle
    } else {
        Kind::Other
    }
}

/// A file as a window sees it: an id, its name, what it is.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRef {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub size: u64,
}

/// A drop or an open, sorted: the player plays the first video (a new video
/// replaces the current one) and asks about each subtitle.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dropped {
    pub videos: Vec<FileRef>,
    pub subtitles: Vec<FileRef>,
    /// Names only: what was given and cannot be played or shown.
    pub unsupported: Vec<String>,
    /// How they came, for the activity reports (`player.open` via): `drop`
    /// on the Player, `open_with` from outside it (the system's "Open with",
    /// a second launch, a drop on another Lexpad window). None from the
    /// open dialog, which the page asked for itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<&'static str>,
}

#[derive(Default)]
pub struct Files {
    by_id: Mutex<HashMap<String, PathBuf>>,
    by_path: Mutex<HashMap<PathBuf, String>>,
}

fn new_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Why a file the page knows can no longer be read, as the page's word: `no_access` when the system
/// refuses it (the Mac App Store sandbox after a relaunch, a file in a folder this app was never given),
/// else `file_gone` (deleted or moved). The page draws "isn't allowed to open this file" or "This file
/// was moved or deleted" from it, never "something went wrong" (owner, 2 Dec 2026).
pub fn unreachable(path: &Path) -> &'static str {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => "no_access",
        _ => "file_gone",
    }
}

impl Files {
    /// Grants one file (the same path keeps its id) and describes it.
    pub fn grant(&self, path: &Path) -> Option<FileRef> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let id = {
            let mut by_path = self.by_path.lock().ok()?;
            if let Some(id) = by_path.get(&path) {
                id.clone()
            } else {
                let id = new_id();
                by_path.insert(path.clone(), id.clone());
                self.by_id.lock().ok()?.insert(id.clone(), path.clone());
                id
            }
        };
        Some(FileRef {
            id,
            name: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_owned(),
            kind: kind_of(&path),
            size: meta.len(),
        })
    }

    pub fn path(&self, id: &str) -> Option<PathBuf> {
        self.by_id.lock().ok()?.get(id).cloned()
    }

    /// Sorts and grants what was dropped or opened. A folder dropped
    /// grants the videos and subtitles directly inside it.
    pub fn grant_all(&self, paths: &[PathBuf]) -> Dropped {
        let mut out = Dropped::default();
        let mut list: Vec<PathBuf> = Vec::new();
        for p in paths {
            if p.is_dir() {
                list.extend(media_in(p));
            } else {
                list.push(p.clone());
            }
        }
        list.sort_by(|a, b| {
            crate::media::series::natural_cmp(
                a.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                b.file_name().and_then(|n| n.to_str()).unwrap_or(""),
            )
        });
        for p in list.into_iter().take(MAX_GRANT) {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_owned();
            match kind_of(&p) {
                Kind::Video | Kind::Subtitle => match self.grant(&p) {
                    Some(f) if f.kind == Kind::Video => out.videos.push(f),
                    Some(f) => out.subtitles.push(f),
                    None => out.unsupported.push(name),
                },
                _ => out.unsupported.push(name),
            }
        }
        out
    }

    /// The videos and subtitle files beside `video` (and in its `Subs`
    /// folder), granted: for the episode list and matching subtitles.
    pub fn grant_siblings(&self, video: &Path) -> Vec<(PathBuf, FileRef)> {
        let Some(dir) = video.parent() else {
            return Vec::new();
        };
        // The sandboxed Mac App Store build cannot list a folder it was not
        // given: it may read only the subtitles named like the film
        // (Film.mkv → Film.srt), which macOS hands over as related items.
        if crate::config::MAS && std::fs::read_dir(dir).is_err() {
            return related_subtitles(video)
                .into_iter()
                .filter(|p| related_grant(video, p))
                .filter_map(|p| self.grant(&p).map(|f| (p, f)))
                .collect();
        }
        let mut paths = media_in(dir);
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_lowercase();
                if p.is_dir() && matches!(name.as_str(), "subs" | "sub" | "subtitles" | "subtitle")
                {
                    paths.extend(
                        media_in(&p)
                            .into_iter()
                            .filter(|p| kind_of(p) == Kind::Subtitle),
                    );
                    // Releases put each episode's subtitles in Subs/<episode>/.
                    if let Ok(inner) = std::fs::read_dir(&p) {
                        for d in inner.flatten().filter(|d| d.path().is_dir()) {
                            paths.extend(
                                media_in(&d.path())
                                    .into_iter()
                                    .filter(|p| kind_of(p) == Kind::Subtitle),
                            );
                        }
                    }
                }
            }
        }
        paths
            .into_iter()
            .take(MAX_GRANT)
            .filter_map(|p| self.grant(&p).map(|f| (p, f)))
            .collect()
    }
}

/// The subtitle files a film may have as related items: its own name with
/// each subtitle extension, in lower and upper case (Film.srt, Film.SRT).
pub fn related_subtitles(video: &Path) -> Vec<PathBuf> {
    SUBTITLE_EXTS
        .iter()
        .flat_map(|ext| [ext.to_string(), ext.to_uppercase()])
        .map(|ext| video.with_extension(ext))
        .filter(|p| p != video)
        .collect()
}

/// Asks macOS for a related item (swift/LexpadStore/Sources/LexpadStore/Related.swift).
#[cfg(all(feature = "mas", target_os = "macos"))]
fn related_grant(video: &Path, subtitle: &Path) -> bool {
    use std::ffi::{c_char, CString};
    use std::os::unix::ffi::OsStrExt;
    extern "C" {
        fn lexpad_related_grant(film: *const c_char, subtitle: *const c_char) -> i32;
    }
    let (Ok(f), Ok(s)) = (
        CString::new(video.as_os_str().as_bytes()),
        CString::new(subtitle.as_os_str().as_bytes()),
    ) else {
        return false;
    };
    // SAFETY: two NUL-terminated paths that outlive the call.
    unsafe { lexpad_related_grant(f.as_ptr(), s.as_ptr()) == 1 }
}

#[cfg(not(all(feature = "mas", target_os = "macos")))]
fn related_grant(_video: &Path, subtitle: &Path) -> bool {
    subtitle.is_file()
}

/// Videos and subtitle files directly in `dir`, hidden files left out.
fn media_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && !p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
                && matches!(kind_of(p), Kind::Video | Kind::Subtitle)
        })
        .take(MAX_GRANT)
        .collect()
}

#[cfg(test)]
mod tests {

    #[test]
    fn find_the_file_offers_the_films_own_type_first() {
        let names = |v: Vec<(String, Vec<String>)>| -> Vec<String> {
            v.into_iter().map(|(n, _)| n).collect()
        };
        let win = super::relink_filters("mkv", false);
        assert_eq!(win[0], ("MKV files".to_owned(), vec!["mkv".to_owned()]));
        assert_eq!(win[1], ("All files".to_owned(), vec!["*".to_owned()]));
        // macOS joins the lists: the videos come second, never "*".
        let mac = super::relink_filters("mkv", true);
        assert_eq!(names(mac.clone()), ["MKV files", "Videos"]);
        assert!(mac[1].1.iter().all(|e| e != "*"));
        // No extension (or a strange one): the second list alone.
        assert_eq!(names(super::relink_filters("", false)), ["All files"]);
        assert_eq!(names(super::relink_filters("m;v", true)), ["Videos"]);
    }

    #[test]
    fn a_file_that_went_away_is_gone_not_a_failure() {
        let dir = std::env::temp_dir().join(format!("lexpad-gone-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let film = dir.join("film.mp4");
        std::fs::write(&film, b"x").unwrap();
        std::fs::remove_file(&film).unwrap();
        assert_eq!(unreachable(&film), "file_gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_the_system_refuses_is_no_access() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lexpad-locked-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let film = dir.join("film.mp4");
        std::fs::write(&film, b"x").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads through a closed folder; the rule is only checked where the system refuses.
        if std::fs::metadata(&film).is_err() {
            assert_eq!(unreachable(&film), "no_access");
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn the_open_dialog_puts_subtitles_first_when_asked() {
        let names = |f: &[PickFilter]| f.iter().map(|(n, _)| *n).collect::<Vec<_>>();
        // A page from before the ask, or an ask this core does not know: the dialog as it was.
        let old = pick_filters(None, false);
        assert_eq!(names(&old), ["Videos and subtitles", "Videos", "Subtitles"]);
        assert_eq!(pick_filters(Some("films"), false), old);
        assert_eq!(pick_filters(None, true), old);
        assert!(old[0].1.contains(&"mkv") && old[0].1.contains(&"srt"));
        // "Add a file…": Subtitles, then All files.
        let subs = pick_filters(Some("subtitles"), false);
        assert_eq!(names(&subs), ["Subtitles", "All files"]);
        for ext in ["srt", "vtt", "ass", "ssa", "sub", "txt"] {
            assert!(subs[0].1.contains(&ext), "{ext} is in the Subtitles filter");
        }
        assert!(!subs[0].1.contains(&"mp4"));
        assert_eq!(subs[1].1, ["*"]);
        // macOS joins the lists: the videos stay choosable, and no "*" reaches it.
        let mac = pick_filters(Some("subtitles"), true);
        assert_eq!(names(&mac), ["Subtitles", "Videos"]);
        assert!(mac.iter().all(|(_, e)| !e.contains(&"*")));
        assert!(mac[1].1.contains(&"mp4"));
    }

    #[test]
    fn a_films_related_subtitles_share_its_name() {
        let got = related_subtitles(Path::new("/m/Film.2024.mkv"));
        assert!(got.contains(&PathBuf::from("/m/Film.2024.srt")));
        assert!(got.contains(&PathBuf::from("/m/Film.2024.SRT")));
        assert!(got.contains(&PathBuf::from("/m/Film.2024.ass")));
        assert_eq!(got.len(), SUBTITLE_EXTS.len() * 2);
        assert!(got.iter().all(|p| p.parent() == Some(Path::new("/m"))));
    }

    #[test]
    fn grants_sorts_and_refuses() {
        let dir = std::env::temp_dir().join(format!("lexpad-files-{}", new_id()));
        std::fs::create_dir_all(dir.join("Subs")).unwrap();
        for n in [
            "b.mkv",
            "a.mp4",
            "a.fa.srt",
            "notes.txt",
            "Subs/a.en.srt",
            ".hidden.mkv",
        ] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let files = Files::default();
        let d = files.grant_all(&[
            dir.join("b.mkv"),
            dir.join("a.mp4"),
            dir.join("a.fa.srt"),
            dir.join("notes.txt"),
        ]);
        assert_eq!(
            d.videos.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["a.mp4", "b.mkv"]
        );
        assert_eq!(d.subtitles[0].name, "a.fa.srt");
        assert_eq!(d.unsupported, ["notes.txt"]);
        // The same file keeps its id; an unknown id is nothing.
        let again = files.grant(&dir.join("a.mp4")).unwrap();
        assert_eq!(again.id, d.videos[0].id);
        assert!(files.path("nope").is_none());
        let siblings = files.grant_siblings(&dir.join("a.mp4"));
        let mut names: Vec<_> = siblings.iter().map(|(_, f)| f.name.clone()).collect();
        names.sort();
        assert_eq!(names, ["a.en.srt", "a.fa.srt", "a.mp4", "b.mkv"]);
        // A dropped folder brings its media.
        let d = files.grant_all(std::slice::from_ref(&dir));
        assert_eq!(d.videos.len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
