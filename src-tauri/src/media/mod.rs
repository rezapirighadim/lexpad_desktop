//! The video player's media engine. The player's UI is a page (Lexpad's
//! window, written by us); this is what it plays through:
//!
//! - `files`: the files the learner gave (drop, open dialog, "Open with
//!   Lexpad"), by opaque id. Nothing else on disk is ever read.
//! - `tools`: the bundled LGPL FFmpeg and ffprobe, and what they can do here.
//! - `probe`: what is in a file. `plan`: how it reaches the webview, the
//!   same on macOS and Windows (direct, remux, audio or video transcode).
//! - `stream` and `protocol`: the stream itself, over the `lexmedia` scheme.
//! - `subs`: subtitles (embedded and beside the file; encodings; language).
//! - `series`: episodes in a folder, next and previous, matched subtitles.
//! - `resume`: where each video stopped, and its choices.
//! - `history`: the films watched here as the windows list them, relinking a
//!   moved one; `covers`: their stills, kept on disk for a film that is gone.
//! - `default_player`: "Use Lexpad for video files", only when asked.
//! - `commands`: what a window may ask (typed in `src/lib/media/api.ts`).

pub mod bookmarks;
pub mod commands;
pub mod covers;
pub mod default_player;
pub mod extract;
pub mod files;
pub mod history;
pub mod plan;
pub mod prefs;
pub mod probe;
pub mod protocol;
pub mod resume;
pub mod series;
pub mod stream;
pub mod subs;
pub mod thumbs;
pub mod tools;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};

use files::{Dropped, Files};
use probe::MediaInfo;
use resume::Resume;
use stream::Session;
use subs::{decode, lang, Format, Parsed};
use tools::Tools;

/// The event a player window gets when files are dropped on it or opened
/// with Lexpad, with a `Dropped`.
pub const FILES_EVENT: &str = "media:files";
/// `Dropped::via` for a drop on a player window.
pub const VIA_DROP: &str = "drop";
/// `Dropped::via` for files handed over from outside the Player.
pub const VIA_OPEN_WITH: &str = "open_with";
/// Extracting embedded subtitles walks the whole file: on a slow or
/// sleeping drive that can take minutes, so it is stopped only when FFmpeg
/// says nothing for this long (it reports twice a second while it reads)...
const EXTRACT_STALL: Duration = Duration::from_secs(60);
/// ...or runs past this, whatever the drive.
const EXTRACT_LIMIT: Duration = Duration::from_secs(30 * 60);
/// The biggest subtitle file read: real ones are well under 1 MB.
const MAX_SUBTITLE_BYTES: u64 = 20 * 1024 * 1024;
/// At most this many sessions at once (one per player; a few for overlap).
const MAX_SESSIONS: usize = 4;

pub struct MediaState {
    pub files: Files,
    pub resume: Resume,
    pub prefs: prefs::PrefsFile,
    pub thumbs: thumbs::Thumbs,
    /// The Player tab's stills of the films in the history, kept on disk.
    pub covers: covers::Covers,
    /// The Mac App Store build's security-scoped bookmarks of the films in the history.
    pub bookmarks: bookmarks::AppBookmarks,
    tools: Mutex<Option<Tools>>,
    probes: Mutex<HashMap<String, Arc<MediaInfo>>>,
    sessions: Mutex<Vec<Arc<Session>>>,
    /// Files opened before a player page was listening.
    pending: Mutex<Option<Dropped>>,
    /// One history listing at a time (`recent`): the start's warm-up and a page's first ask never
    /// resolve the same bookmarks twice.
    listing: Mutex<()>,
    /// Embedded tracks already extracted, by file contents and stream.
    extracted: Mutex<extract::Cache>,
    /// One extraction at a time per file: a second ask waits for it.
    extracting: Mutex<HashMap<extract::FileKey, Arc<tokio::sync::Mutex<()>>>>,
}

impl MediaState {
    /// `data_dir`: the app's data folder (`None`: nothing kept, as in tests).
    pub fn new(data_dir: Option<PathBuf>) -> MediaState {
        let state = MediaState {
            files: Files::default(),
            resume: Resume::load(data_dir.as_ref().map(|d| d.join("media-resume.json"))),
            prefs: prefs::PrefsFile::load(data_dir.as_ref().map(|d| d.join("media-settings.json"))),
            thumbs: thumbs::Thumbs::default(),
            covers: covers::Covers::new(data_dir.as_ref().map(|d| d.join(covers::DIR))),
            bookmarks: bookmarks::for_this_build(),
            tools: Mutex::new(None),
            probes: Mutex::new(HashMap::new()),
            sessions: Mutex::new(Vec::new()),
            pending: Mutex::new(None),
            listing: Mutex::new(()),
            extracted: Mutex::new(extract::Cache::default()),
            extracting: Mutex::new(HashMap::new()),
        };
        // Frames of entries the history no longer keeps (pushed out past its 2000, or past
        // `covers::KEPT_MAX`) go, off the start's path.
        if let Some(dir) = data_dir {
            let keep = state.library().kept_keys();
            std::thread::spawn(move || {
                covers::Covers::new(Some(dir.join(covers::DIR))).retain(&keep)
            });
        }
        state
    }

    /// The history as the windows see it (`history.rs`).
    pub fn library(&self) -> history::Library<'_> {
        history::Library {
            resume: &self.resume,
            files: &self.files,
            bookmarks: &self.bookmarks,
            covers: &self.covers,
        }
    }

    /// The history as `media_recent` lists it (`history::Library::recent`), one listing at a time.
    pub fn recent(&self, limit: usize) -> Vec<history::RecentDto> {
        let _one = self.listing.lock();
        self.library().recent(limit)
    }

    /// The Mac App Store build, at start: the history is listed once in the background, so each
    /// film's bookmark is resolved before the Player tab first asks (`bookmarks.rs` keeps them for
    /// the run). Elsewhere nothing needs it.
    pub fn warm_up(self: &Arc<Self>) {
        if !crate::config::MAS {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            me.recent(resume::MAX_ENTRIES);
        });
    }

    /// The cover of history entry `key` at `ms` (`covers.rs`): the kept frame when it is the one
    /// asked for, else made now while the film can be read (and kept), else the kept frame of
    /// whatever stop it has (the film went since the page listed it).
    pub async fn cover(&self, key: &str, ms: u64) -> Result<Vec<u8>, String> {
        if !covers::is_key(key) {
            return Err("unknown_entry".into());
        }
        let ms = thumbs::snap(ms as f64 / 1000.0) * 1000;
        if let Some(jpeg) = self.covers.get(key, ms) {
            return Ok(jpeg);
        }
        match self.make_cover(key, ms).await {
            Ok(jpeg) => Ok(jpeg),
            Err(e) => self
                .covers
                .kept(key)
                .and_then(|kept| self.covers.get(key, kept))
                .ok_or(e),
        }
    }

    async fn make_cover(&self, key: &str, ms: u64) -> Result<Vec<u8>, String> {
        let path = self
            .resume
            .get(key)
            .and_then(|e| e.path)
            .ok_or("unknown_entry")?;
        // The Mac App Store build: the film's bookmark access while it is read.
        self.bookmarks.begin(&path);
        let out = self.make_cover_of(key, &path, ms).await;
        self.bookmarks.end(&path);
        out
    }

    async fn make_cover_of(&self, key: &str, path: &Path, ms: u64) -> Result<Vec<u8>, String> {
        let f = self
            .files
            .grant(path)
            .ok_or_else(|| files::unreachable(path).to_string())?;
        // Another film now at that path is not this entry's frame.
        if resume::key_for(path, f.size) != key {
            return Err("file_gone".into());
        }
        let (real, info) = self.probe(&f.id).await?;
        let tools = self.tools()?;
        let jpeg = self.thumbs.cover(&tools, &real, &info, ms / 1000).await?;
        self.covers.put(key, ms, &jpeg);
        self.covers.retain(&self.library().kept_keys());
        Ok(jpeg)
    }

    /// A film window's session closed: its stop frame is kept now, while the film can still be
    /// read, so the Player tab shows it even if the film is moved or deleted before the tab is
    /// next drawn. Only for a film in the history (the learner keeps recent files).
    pub async fn keep_stop_frame(&self, path: &Path) {
        self.bookmarks.begin(path);
        let size = std::fs::metadata(path).ok().map(|m| m.len());
        self.bookmarks.end(path);
        let Some(key) = size.map(|n| resume::key_for(path, n)) else {
            return;
        };
        let Some(e) = self.resume.get(&key).filter(|e| e.path.is_some()) else {
            return;
        };
        let ms = thumbs::snap(e.position) * 1000;
        if self.covers.get(&key, ms).is_none() {
            if let Err(e) = self.make_cover(&key, ms).await {
                log::warn!("media: no stop frame kept ({e})");
            }
        }
    }

    pub fn tools(&self) -> Result<Tools, String> {
        let mut t = self.tools.lock().map_err(|_| "lock")?;
        if let Some(t) = t.as_ref() {
            return Ok(t.clone());
        }
        let found = Tools::locate()?;
        *t = Some(found.clone());
        Ok(found)
    }

    pub fn session(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions
            .lock()
            .ok()?
            .iter()
            .find(|s| s.id == id)
            .cloned()
    }

    pub fn add_session(&self, s: Arc<Session>) {
        if let Ok(mut list) = self.sessions.lock() {
            while list.len() >= MAX_SESSIONS {
                let old = list.remove(0);
                old.stop();
                self.bookmarks.end(&old.path);
            }
            list.push(s);
        }
    }

    pub fn close_session(&self, id: &str) {
        if let Ok(mut list) = self.sessions.lock() {
            if let Some(i) = list.iter().position(|s| s.id == id) {
                let s = list.remove(i);
                s.stop();
                // The film's sandbox access (a bookmark's) ends with its session.
                self.bookmarks.end(&s.path);
            }
        }
    }

    pub async fn probe(&self, file_id: &str) -> Result<(PathBuf, Arc<MediaInfo>), String> {
        let path = self.files.path(file_id).ok_or("unknown_file")?;
        // A file deleted, moved or out of reach since it was granted is said as such, not as FFmpeg's
        // failure to read it (the page drew "Something went wrong while preparing this video").
        if !path.is_file() {
            return Err(files::unreachable(&path).into());
        }
        if let Some(info) = self.probes.lock().map_err(|_| "lock")?.get(file_id) {
            return Ok((path, info.clone()));
        }
        let tools = self.tools()?;
        let json = tools::probe_json(&tools, &path).await?;
        let info = Arc::new(probe::parse(&json).ok_or("unreadable")?);
        self.probes
            .lock()
            .map_err(|_| "lock")?
            .insert(file_id.to_owned(), info.clone());
        Ok((path, info))
    }

    pub fn take_pending(&self) -> Option<Dropped> {
        self.pending.lock().ok()?.take()
    }

    /// The bytes of an embedded text track, as the container holds them
    /// (copied, so an old encoding reaches the detector untouched), or
    /// converted to SubRip for codecs that are not a file format of their
    /// own (mov_text). The first ask for a file extracts all its text
    /// tracks in one pass (`extract`), reporting how far it is (0..1) to
    /// `on_progress`; later asks are answered from memory.
    pub async fn extract(
        &self,
        path: &Path,
        info: &MediaInfo,
        stream: &probe::SubtitleStream,
        on_progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<Arc<Vec<u8>>, String> {
        if extract::output_for(stream).is_none() {
            return Err("unsupported_subtitle".into());
        }
        let key = extract::FileKey::of(path)?;
        if let Some(b) = self.cached(&key, stream.index)? {
            return Ok(b);
        }
        let job = self
            .extracting
            .lock()
            .map_err(|_| "lock")?
            .entry(key.clone())
            .or_default()
            .clone();
        let _one_at_a_time = job.lock().await;
        // Another ask may have extracted it while this one waited.
        if let Some(b) = self.cached(&key, stream.index)? {
            return Ok(b);
        }
        let tools = self.tools()?;
        let input = path.to_str().ok_or("path")?;
        let report = |t: f64| {
            if let Some(f) = extract::fraction(t, info.duration) {
                on_progress(f);
            }
        };
        // Every text track in one walk of the file.
        let all = extract::text_tracks(info);
        let scratch = extract::Scratch::new()?;
        let pass = tools::run_with_progress(
            &tools.ffmpeg,
            &as_strs(&extract::args(input, info, &all, &scratch.0)),
            EXTRACT_STALL,
            EXTRACT_LIMIT,
            &report,
        )
        .await;
        if pass.is_ok() {
            for st in &all {
                if let Some(bytes) =
                    extract::out_path(&scratch.0, st).and_then(|p| read_extracted(&p))
                {
                    self.extracted
                        .lock()
                        .map_err(|_| "lock")?
                        .put(&key, st.index, Arc::new(bytes));
                }
            }
        }
        if let Some(b) = self.cached(&key, stream.index)? {
            return Ok(b);
        }
        // The pass failed (one broken track stops the muxer for all): the
        // track asked for, alone; what it gave is kept even if FFmpeg
        // stopped partway, when it holds anything.
        let alone = extract::Scratch::new()?;
        let one = tools::run_with_progress(
            &tools.ffmpeg,
            &as_strs(&extract::args(input, info, &[stream], &alone.0)),
            EXTRACT_STALL,
            EXTRACT_LIMIT,
            &report,
        )
        .await;
        match extract::out_path(&alone.0, stream).and_then(|p| read_extracted(&p)) {
            Some(bytes) => {
                let bytes = Arc::new(bytes);
                self.extracted
                    .lock()
                    .map_err(|_| "lock")?
                    .put(&key, stream.index, bytes.clone());
                Ok(bytes)
            }
            None => Err(match one.or(pass) {
                Err(e) if e == "timeout" => e,
                _ => "unreadable_subtitle".into(),
            }),
        }
    }

    fn cached(&self, key: &extract::FileKey, index: usize) -> Result<Option<Arc<Vec<u8>>>, String> {
        Ok(self.extracted.lock().map_err(|_| "lock")?.get(key, index))
    }
}

fn as_strs(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

/// An extracted track's file: `None` when FFmpeg wrote nothing (or too much
/// to be a subtitle).
fn read_extracted(path: &Path) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    if len == 0 || len > MAX_SUBTITLE_BYTES {
        return None;
    }
    std::fs::read(path).ok()
}

/// A subtitle track ready for the player.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    /// The page's key for this track (for offsets and choices).
    pub key: String,
    #[serde(flatten)]
    pub parsed: Parsed,
    pub encoding: decode::Decoded,
    pub language: lang::Detection,
    /// Arabic yeh and kaf were written as Persian (an old Windows-1256 file).
    pub persian_letters_fixed: bool,
    /// Punctuation typed at the start of right-to-left lines (for players
    /// that showed them left to right) was put back at their end.
    pub punctuation_moved: bool,
}

/// Bytes of a subtitle (a file or an extracted track) to a `Track`.
pub fn load_track(
    key: String,
    bytes: &[u8],
    format: Option<Format>,
    name_lang: Option<&'static str>,
    track_lang: Option<&'static str>,
) -> Result<Track, String> {
    let decoded = decode::decode(bytes, name_lang.or(track_lang));
    let mut parsed = subs::parse(&decoded.text, format).ok_or("unreadable_subtitle")?;
    if parsed.cues.is_empty() {
        return Err("empty_subtitle".into());
    }
    let sample: String = parsed
        .cues
        .iter()
        .map(|c| c.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let language = lang::detect(&sample, name_lang, track_lang);
    let mut fixed = false;
    if language.best.as_ref().is_some_and(|g| g.code == "fa") {
        for cue in &mut parsed.cues {
            let (t, changed) = decode::persian_letters(&cue.text);
            if changed {
                fixed = true;
                cue.text = t;
                for span in &mut cue.spans {
                    span.text = decode::persian_letters(&span.text).0;
                }
            }
        }
    }
    let rtl = language
        .best
        .as_ref()
        .is_some_and(|g| matches!(g.code, "fa" | "ar" | "he" | "ur" | "ps" | "ku"));
    let mut punctuation_moved = false;
    if rtl {
        for cue in &mut parsed.cues {
            let fixed = subs::rtl_punctuation(&cue.text);
            if fixed != cue.text {
                punctuation_moved = true;
                cue.text = fixed;
                // Only a cue in one style is rewritten span by span; a
                // styled one keeps its spans (its text is fixed above).
                if cue.spans.len() == 1 {
                    cue.spans[0].text = subs::rtl_punctuation(&cue.spans[0].text);
                }
            }
        }
    }
    Ok(Track {
        key,
        parsed,
        punctuation_moved,
        encoding: decoded,
        language,
        persian_letters_fixed: fixed,
    })
}

/// Reads a subtitle file the learner gave.
pub fn read_subtitle_file(path: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|_| "file_gone")?;
    if meta.len() > MAX_SUBTITLE_BYTES {
        return Err("too_big".into());
    }
    std::fs::read(path).map_err(|_| "file_gone".into())
}

/// Files dropped on a player window: granted, sorted, and sent to it.
/// Lexpad's window does not play: what is dropped on it goes to the Player.
pub fn deliver<R: Runtime>(app: &AppHandle<R>, window: &str, paths: &[PathBuf]) {
    if window == crate::main_window::LABEL {
        open_from_system(app, paths);
        return;
    }
    let Some(state) = app.try_state::<Arc<MediaState>>() else {
        return;
    };
    let mut dropped = state.files.grant_all(paths);
    if dropped.videos.is_empty() && dropped.subtitles.is_empty() && dropped.unsupported.is_empty() {
        return;
    }
    dropped.via = Some(VIA_DROP);
    let _ = app.emit_to(window, FILES_EVENT, dropped);
}

/// Files opened from the system ("Open with Lexpad", a double-click when
/// the learner chose Lexpad, a second launch with files): granted, kept
/// until the player page asks (`media_take_pending`, at its start), and
/// sent to it if it is already open.
pub fn open_from_system<R: Runtime>(app: &AppHandle<R>, paths: &[PathBuf]) -> bool {
    let Some(state) = app.try_state::<Arc<MediaState>>() else {
        return false;
    };
    let mut dropped = state.files.grant_all(paths);
    if dropped.videos.is_empty() && dropped.subtitles.is_empty() {
        return false;
    }
    dropped.via = Some(VIA_OPEN_WITH);
    hand_over(app, &state, dropped);
    true
}

/// Files the learner chose in the core's Open panel with no film open (the
/// Player tab's, the tray's or ⌘O's Open a video…): handed over like the
/// open dialog's (no `via`), and only when a video is among them, since the
/// film window opens only for a film. False: nothing to open.
pub fn open_picked<R: Runtime>(app: &AppHandle<R>, paths: &[PathBuf]) -> bool {
    let Some(state) = app.try_state::<Arc<MediaState>>() else {
        return false;
    };
    let dropped = state.files.grant_all(paths);
    if dropped.videos.is_empty() {
        return false;
    }
    hand_over(app, &state, dropped);
    true
}

/// To the player window if it is open, else kept until its page asks.
fn hand_over<R: Runtime>(app: &AppHandle<R>, state: &MediaState, dropped: Dropped) {
    let window = player_window();
    if app.get_webview_window(window).is_some() {
        let _ = app.emit_to(window, FILES_EVENT, dropped);
    } else if let Ok(mut p) = state.pending.lock() {
        *p = Some(dropped);
    }
}

/// Where a remembered film is now: its path from the history, found again
/// through its bookmark in the Mac App Store build (a moved film is
/// remembered where it went, as Continue watching does).
fn recent_path(state: &MediaState, key: &str, entry: &resume::Entry) -> Option<PathBuf> {
    let mut path = entry.path.clone()?;
    if let Some(kept) = entry.bookmark.as_deref() {
        if let Some(found) = state.bookmarks.learn(kept) {
            if found.path != path || found.refreshed.is_some() {
                state
                    .resume
                    .moved_quietly(key, &found.path, found.refreshed.clone());
            }
            path = found.path;
        }
    }
    Some(path)
}

/// Continue watching as the "minutes left" note sees it (`notify::film`):
/// the same films, each said to be on disk only when it is there now.
pub fn film_candidates(state: &MediaState) -> Vec<crate::notify::film::Candidate> {
    state
        .resume
        .recent(commands::RECENT_MAX)
        .into_iter()
        .filter_map(|(key, e)| {
            let path = recent_path(state, &key, &e)?;
            let on_disk = state.bookmarks.with_access(&path, || path.is_file());
            Some(crate::notify::film::Candidate {
                file_name: e.name.clone().unwrap_or_default(),
                position: e.position,
                duration: e.duration,
                watched: e.watched,
                updated: e.updated,
                words: e.words,
                on_disk,
                key,
            })
        })
        .collect()
}

/// A remembered film that is not where it was, for Player home's message.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MissingFilm {
    /// The resume key: Continue watching's tile with the missing state.
    pub key: String,
    /// The file's name (the page cleans it as it does the tile's).
    pub name: String,
    /// Where it was left, in seconds.
    pub position: f64,
}

/// Opens a film from the history in the Player, where it was left (a click
/// on the "minutes left" note). `Err` when the file is no longer there, or
/// the history no longer knows it (then without a name).
pub fn open_recent(app: &AppHandle, key: &str) -> Result<(), Option<MissingFilm>> {
    let state = app.try_state::<Arc<MediaState>>().ok_or(None)?;
    let entry = state.resume.get(key).ok_or(None)?;
    let missing = || {
        Some(MissingFilm {
            key: key.to_owned(),
            name: entry.name.clone().unwrap_or_default(),
            position: entry.position,
        })
    };
    let path = recent_path(&state, key, &entry).ok_or_else(missing)?;
    let opened = state.bookmarks.with_access(&path, || {
        path.is_file()
            && crate::open_media(
                app,
                std::slice::from_ref(&path),
                crate::player_window::Door::File,
            )
    });
    if opened {
        Ok(())
    } else {
        Err(missing())
    }
}

/// How lately a film's position must have been saved for a word to count
/// for it: the Player saves it every few seconds while playing and on pause,
/// so a film paused this long ago while the learner reads its subtitles
/// still counts, and a session left open behind another film does not.
pub const PLAYING_FRESH_S: i64 = 30 * 60;

/// The history key of the film being watched now (a word saved from the
/// Player is counted for it): of the films still open, the one whose
/// position was saved last, within [`PLAYING_FRESH_S`].
pub fn playing_key(state: &MediaState) -> Option<String> {
    let sessions = state.sessions.lock().ok()?.clone();
    let open: Vec<(String, Option<i64>)> = sessions
        .iter()
        .filter_map(|s| {
            let size = std::fs::metadata(&s.path).ok()?.len();
            let key = resume::key_for(&s.path, size);
            let updated = state.resume.get(&key).map(|e| e.updated);
            Some((key, updated))
        })
        .collect();
    watching(&open, chrono::Utc::now().timestamp())
}

/// [`playing_key`]'s rule over the open films' keys and when each one's
/// position was last saved (`None`: never).
pub fn watching(open: &[(String, Option<i64>)], now: i64) -> Option<String> {
    open.iter()
        .filter_map(|(k, t)| t.map(|t| (k, t)))
        .filter(|(_, t)| now - t <= PLAYING_FRESH_S && *t <= now + 60)
        .max_by_key(|(_, t)| *t)
        .map(|(k, _)| k.clone())
}

/// The Player's window (the desktop glue makes it: the web app at `#/player`).
pub const PLAYER_LABEL: &str = "player";

/// The window that plays files opened from the system: the development
/// page when this build has it, else the Player.
pub fn player_window() -> &'static str {
    if cfg!(feature = "player-dev") {
        "player-dev"
    } else {
        PLAYER_LABEL
    }
}

/// Paths on a command line that are files to open: everything after the
/// program that is an existing file, not a flag (Windows "Open with").
pub fn files_in_args(args: &[String]) -> Vec<PathBuf> {
    args.iter()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_1256_persian_track_is_decoded_detected_and_fixed() {
        let srt = "1\r\n00:00:01,000 --> 00:00:02,000\r\nكليدهايم را روي ميز آشپزخانه گذاشتم.\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nقطار شهر ساعت نه حركت مي‌كند. چطور است؟\r\n";
        let (bytes, _, _) = encoding_rs::WINDOWS_1256.encode(srt);
        let t = load_track("fa".into(), &bytes, Some(Format::Srt), None, Some("fa")).unwrap();
        assert_eq!(t.encoding.encoding, "windows-1256");
        assert_eq!(t.language.best.as_ref().unwrap().code, "fa");
        assert!(t.persian_letters_fixed);
        assert_eq!(
            t.parsed.cues[0].text,
            "کلیدهایم را روی میز آشپزخانه گذاشتم."
        );
    }

    #[test]
    fn args_with_files() {
        let me = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let found = files_in_args(&[
            "app".into(),
            "--flag".into(),
            me.clone(),
            "/no/such/file.mkv".into(),
        ]);
        assert_eq!(found, vec![PathBuf::from(me)]);
    }

    #[test]
    fn a_word_counts_for_the_film_watched_now_not_one_left_open() {
        let now = 1_000_000;
        let open = |v: &[(&str, Option<i64>)]| -> Vec<(String, Option<i64>)> {
            v.iter().map(|(k, t)| ((*k).to_owned(), *t)).collect()
        };
        // An older session still open behind the film playing now.
        assert_eq!(
            watching(
                &open(&[("new", Some(now - 5)), ("old", Some(now - 600))]),
                now
            )
            .as_deref(),
            Some("new")
        );
        // The order sessions were opened in does not decide it.
        assert_eq!(
            watching(
                &open(&[("old", Some(now - 600)), ("new", Some(now - 5))]),
                now
            )
            .as_deref(),
            Some("new")
        );
        // Paused a while ago (reading the subtitles): still that film.
        assert_eq!(
            watching(&open(&[("a", Some(now - PLAYING_FRESH_S))]), now).as_deref(),
            Some("a")
        );
        // Nothing saved lately, or never: no film.
        assert_eq!(
            watching(
                &open(&[("a", Some(now - PLAYING_FRESH_S - 1)), ("b", None)]),
                now
            ),
            None
        );
        assert_eq!(watching(&[], now), None);
    }
}

#[cfg(test)]
mod engine_tests;
