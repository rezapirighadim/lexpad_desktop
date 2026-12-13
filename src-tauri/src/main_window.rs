//! Lexpad's own window: the whole web app (Today, practice, the notebook,
//! Lex, Progress, Settings), from the build bundled in the app (`web/`),
//! working offline from its own IndexedDB like the phone apps.
//!
//! The page holds no session. The core injects `window.__LEXPAD_CONFIG`
//! (platform `desktop`, the API, this app's version and device id) before
//! the page runs, and the page sends every API call back through the core
//! (`api_fetch`, checked by `proxy.rs`). The window may navigate only within
//! the app's own pages; any other address is opened in the system browser
//! (https and mailto only), never inside it. An export is written to the
//! Downloads folder by the core (`export.rs`, `save_export`); anything else
//! the page downloads goes there too, under a name nothing has yet.
//!
//! The window is made when it is first opened and destroyed when it is
//! closed, so a Lexpad in the menu bar costs nothing while it is shut; its
//! place on screen is remembered and brought back inside the work area of
//! the monitor it was on (or the nearest one, if that is gone).

use std::sync::Mutex;

use serde_json::json;
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{AppHandle, Emitter, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt as _;

use crate::config;
use crate::placement::{self, Area};
use crate::player_window;
use crate::settings::WindowPlace;
use crate::state::AppState;

pub const LABEL: &str = "main";
/// The desktop section of Settings in the web app.
pub const DESKTOP_SETTINGS: &str = "/settings/desktop";
/// The web app's Player tab (its rail's "Player"): where a launch, ⌘2 with no
/// film and a closed film window bring Lexpad's window (one-window model,
/// `uiux/2026-12-05-desktop-one-window/round-2/spec.md` §1). The route's name
/// is the web app's own.
pub const WATCH: &str = "/watch";
/// The window's size the first time, in points: Home's stage is at least
/// 800 wide with the sidebar open, so it takes its two-column layout (owner,
/// 13 Dec 2026). On a work area too small for it, about 90 % of the work area.
const FIRST_SIZE: (f64, f64) = (1280.0, 800.0);
/// The first size up to 0.4.1. A remembered window of exactly this size was
/// never resized, so it opens at today's `FIRST_SIZE` instead; any other
/// size is the learner's own and stays.
const OLD_FIRST_SIZE: (f64, f64) = (1040.0, 760.0);
/// The share of a too-small work area the first window takes.
const SMALL_SCREEN_SHARE: f64 = 0.9;
/// The smallest it may be made: the web app's phone layout.
const MIN_SIZE: (f64, f64) = (360.0, 520.0);
/// How far a new window keeps from the edges of the work area, in points.
const MARGIN: f64 = 24.0;

/// A page the window should open once its page is listening (a word from
/// the panel, opened before the window had loaded).
static PENDING: Mutex<Option<String>> = Mutex::new(None);

/// The event the learning window hears when the Player opened it (uiux
/// 2026-11-16 §4.2 R4): which door, and whether a film is open there.
pub const ARRIVE_EVENT: &str = "lexpad:arrive";

/// The longest door name the core passes on (the web app's are 3–10).
const DOOR_MAX: usize = 32;

/// The Player's door to this window, as the page reads it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Arrival {
    pub from: String,
    pub film: bool,
}

impl Arrival {
    /// A door name from the Player, checked: short, lower-case letters and
    /// `_` only (`topbar`, `home_card`). Anything else is not passed on.
    pub fn new(from: &str, film: bool) -> Option<Self> {
        let ok = !from.is_empty()
            && from.len() <= DOOR_MAX
            && from.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
        ok.then(|| Self {
            from: from.to_owned(),
            film,
        })
    }
}

/// An arrival the page should hear once it is listening (the window was
/// made by this very door, before its page had loaded).
static PENDING_ARRIVAL: Mutex<Option<Arrival>> = Mutex::new(None);

/// Opens the window, or brings it forward, at `path` (an in-app path such
/// as `/words/<id>`) when there is one.
pub fn open(app: &AppHandle, path: Option<String>) {
    open_from(app, path, None);
}

/// The same, from the Player: the page also hears which door it came by
/// (`lexpad:arrive`), at once if it is listening, else when it asks
/// (`take_arrival`).
pub fn open_from(app: &AppHandle, path: Option<String>, arrival: Option<Arrival>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || open_now(&handle, path, arrival));
}

fn open_now(app: &AppHandle, path: Option<String>, arrival: Option<Arrival>) {
    crate::refresh_dock(app, true);
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        if let Some(p) = path {
            let _ = win.emit_to(LABEL, "main:open", p);
        }
        if let Some(a) = arrival {
            let _ = win.emit_to(LABEL, ARRIVE_EVENT, a);
        }
        return;
    }
    if let Ok(mut pending) = PENDING.lock() {
        *pending = path;
    }
    if let Ok(mut pending) = PENDING_ARRIVAL.lock() {
        *pending = arrival;
    }
    if let Err(e) = build(app) {
        log::warn!("could not open Lexpad's window: {e}");
        crate::refresh_dock(app, false);
    }
}

/// The page asks once, when it starts listening, for a page it should open.
pub fn take_pending() -> Option<String> {
    PENDING.lock().ok().and_then(|mut p| p.take())
}

/// The arrival the page missed while it loaded, asked for once as it listens.
pub fn take_arrival() -> Option<Arrival> {
    PENDING_ARRIVAL.lock().ok().and_then(|mut p| p.take())
}

/// Which store sold this copy, for the web app: `mas` for the Mac App Store
/// build (it sells through Apple there, lexpad_front `isMacAppStore`), `msstore`
/// for the Microsoft Store's MSIX (its update line goes to the Store listing,
/// never a second install from lexpad.app), nothing for the dmg and the
/// installer from lexpad.app.
fn distribution() -> Option<&'static str> {
    match crate::config::install_source() {
        Some("appstore") => Some("mas"),
        Some("store") => Some("msstore"),
        _ => None,
    }
}

/// What the page is told before it runs (also the Player's, `player_window`).
pub(crate) fn config_script(device_id: &str) -> String {
    let mut config = json!({
        "platform": "desktop",
        "apiUrl": config::API_ORIGIN,
        "appVersion": config::VERSION,
        "deviceId": device_id,
    });
    if let Some(d) = distribution() {
        config["distribution"] = json!(d);
    }
    // The Reader's photos: this copy reads the words on a picture itself
    // (text_read.rs). Windows has no reader, so its page shows no photos.
    if crate::text_read::AVAILABLE {
        config["textReader"] = json!("system");
    }
    format!("window.__LEXPAD_CONFIG = Object.freeze({config});")
}

/// Whether `url` is one of the app's own pages: the bundled build served by
/// Tauri (`tauri://localhost` on macOS, `http(s)://tauri.localhost` on
/// Windows), or the development server in a debug build.
pub fn is_app_page(url: &Url) -> bool {
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        "http" | "https" => {
            url.host_str() == Some("tauri.localhost")
                || (cfg!(debug_assertions)
                    && url.host_str() == Some("localhost")
                    && url.port() == Some(1420))
        }
        "about" => url.as_str() == "about:blank",
        _ => false,
    }
}

/// What may be opened outside the app from the window: a web page (https)
/// or an e-mail address (mailto). Nothing else, not even plain http.
pub fn may_open_outside(url: &Url) -> bool {
    matches!(url.scheme(), "https" | "mailto")
        && url.username().is_empty()
        && url.password().is_none()
}

fn open_outside(app: &AppHandle, url: &Url) {
    if may_open_outside(url) {
        if let Err(e) = app.opener().open_url(url.as_str(), None::<&str>) {
            log::warn!("could not open a link: {e}");
        }
    }
}

fn build(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<AppState>();
    let (device_id, saved) = {
        let s = state
            .settings
            .lock()
            .map_err(|_| tauri::Error::FailedToReceiveMessage)?;
        (s.device_id.clone(), s.main_window)
    };
    let nav = app.clone();
    let popups = app.clone();
    let downloads = app.path().download_dir().ok();
    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("Lexpad")
        .inner_size(FIRST_SIZE.0, FIRST_SIZE.1)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
        .visible(false)
        .initialization_script(config_script(&device_id))
        .on_navigation(move |url| {
            if is_app_page(url) {
                return true;
            }
            open_outside(&nav, url);
            false
        })
        .on_new_window(move |url, _features| {
            open_outside(&popups, &url);
            NewWindowResponse::Deny
        })
        .on_download(move |_webview, event| {
            if let DownloadEvent::Requested { destination, .. } = event {
                let name = destination
                    .file_name()
                    .map(|n| n.to_owned())
                    .unwrap_or_else(|| "Lexpad export".into());
                if let Some(dir) = &downloads {
                    // Never an existing file: macOS fails such a download.
                    *destination = crate::export::free_path(dir, &name.to_string_lossy());
                }
            }
            true
        })
        // Say it back in Now Playing (Podcasts, 27 Nov 2026) and Lex's voice: the microphone the
        // same way as the Player's window, and nothing else (line_tools.rs).
        .on_permission_request(|_, kind| crate::line_tools::page_permission(kind))
        .build()?;
    restore(app, &win, saved);
    win.show()?;
    win.set_focus()?;
    Ok(())
}

/// The window's frame around its content, in placement units: left, top,
/// and the extra width and height (the title bar; on Windows also the
/// invisible resize borders).
fn frame(win: &WebviewWindow) -> Option<(f64, f64, f64, f64)> {
    let outer = outer_rect(win)?;
    let inner = placement::window_rect(win)?;
    Some((
        inner.x - outer.x,
        inner.y - outer.y,
        outer.w - inner.w,
        outer.h - inner.h,
    ))
}

/// The whole window, frame included, in placement units.
fn outer_rect(win: &WebviewWindow) -> Option<Area> {
    let pos = win.outer_position().ok()?;
    let size = win.outer_size().ok()?;
    let by = if placement::LOGICAL {
        1.0 / win.scale_factor().ok()?
    } else {
        1.0
    };
    Some(
        Area::new(
            pos.x as f64,
            pos.y as f64,
            size.width as f64,
            size.height as f64,
        )
        .scaled(by),
    )
}

/// Where the window goes: where it was, brought inside the work area of the
/// monitor it was on (or the nearest), or, the first time, centred on the
/// monitor under the pointer. The whole frame stays inside, title bar too.
pub fn initial_place(
    screens: &[placement::Screen],
    pointer: Option<(f64, f64)>,
    saved: Option<WindowPlace>,
    logical: bool,
) -> Option<Area> {
    if let Some(p) = saved {
        let rect = Area::new(p.x, p.y, p.w, p.h);
        let screen = placement::screen_at(screens, rect.centre())?;
        if never_resized(rect, screen.unit(logical)) {
            return Some(first_place(screen, logical));
        }
        return Some(placement::clamp(rect, screen.work, 0.0));
    }
    let screen = pointer
        .and_then(|p| placement::screen_at(screens, p))
        .or_else(|| screens.first().copied())?;
    Some(first_place(screen, logical))
}

/// Whether a remembered window still has the old first size (within a unit,
/// for rounding), i.e. the learner never resized it.
fn never_resized(rect: Area, u: f64) -> bool {
    (rect.w - OLD_FIRST_SIZE.0 * u).abs() <= 1.0 && (rect.h - OLD_FIRST_SIZE.1 * u).abs() <= 1.0
}

/// The first window on `screen`: `FIRST_SIZE` centred in the work area, or
/// about 90 % of the work area on a side where that does not fit.
fn first_place(screen: placement::Screen, logical: bool) -> Area {
    let u = screen.unit(logical);
    let inner = screen.work.inset(MARGIN * u);
    let side = |want: f64, room: f64, whole: f64| {
        if want <= room {
            want
        } else {
            whole * SMALL_SCREEN_SHARE
        }
    };
    let w = side(FIRST_SIZE.0 * u, inner.w, screen.work.w);
    let h = side(FIRST_SIZE.1 * u, inner.h, screen.work.h);
    let (cx, cy) = screen.work.centre();
    Area::new(cx - w / 2.0, cy - h / 2.0, w, h)
}

fn restore(app: &AppHandle, win: &WebviewWindow, saved: Option<WindowPlace>) {
    let screens = placement::screens(app);
    let Some(rect) = initial_place(&screens, placement::pointer(app), saved, placement::LOGICAL)
    else {
        let _ = win.center();
        return;
    };
    let Some((left, top, extra_w, extra_h)) = frame(win) else {
        return;
    };
    let content = Area::new(
        rect.x + left,
        rect.y + top,
        (rect.w - extra_w).max(1.0),
        (rect.h - extra_h).max(1.0),
    );
    if let Err(e) = placement::apply(win, content) {
        log::warn!("could not place Lexpad's window: {e}");
    }
    if saved.is_some_and(|p| p.maximized) {
        let _ = win.maximize();
    }
}

/// Remembers where the window is, before it closes or the app quits.
pub fn remember(app: &AppHandle) {
    let Some(win) = app.get_webview_window(LABEL) else {
        return;
    };
    let maximized = win.is_maximized().unwrap_or(false);
    let minimized = win.is_minimized().unwrap_or(false);
    if minimized {
        return;
    }
    let Some(rect) = outer_rect(&win) else {
        return;
    };
    let state = app.state::<AppState>();
    let place = WindowPlace {
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
        maximized,
    };
    // A maximized window keeps the place it had before, to go back to.
    let keep = state
        .settings
        .lock()
        .ok()
        .and_then(|s| s.main_window)
        .filter(|_| maximized);
    let place = match keep {
        Some(before) => WindowPlace {
            maximized: true,
            ..before
        },
        None => place,
    };
    if let Err(e) = state.update_settings(|s| s.main_window = Some(place)) {
        log::warn!("could not remember the window's place: {e}");
    }
}

/* ------------------------------------------------------------ closing */

/// The core's side of closing this window, as for the Player
/// (`player_window::CloseGuard`): a page that listens for the close (to save
/// where a podcast episode was and let its voice fade, uiux
/// 2026-11-29-desktop-next §3.2) finishes it with `destroy()`; if it never
/// does, the core closes the window on a second request at once, or
/// `player_window::CLOSE_FALLBACK` after the first. A page that does not
/// listen is closed by Tauri at once, as before, and the guard's timer then
/// finds nothing to do.
static CLOSING: Mutex<player_window::CloseGuard> = Mutex::new(player_window::CloseGuard::new());

fn destroy_now(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.destroy();
    }
}

/// A close request reached Lexpad's window.
pub fn close_requested(app: &AppHandle) {
    match CLOSING.lock().map(|mut g| g.request()) {
        Ok(player_window::CloseStep::Destroy) => destroy_now(app),
        Ok(player_window::CloseStep::Arm(ticket)) => {
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(player_window::CLOSE_FALLBACK);
                if CLOSING.lock().is_ok_and(|mut g| g.timed_out(ticket)) {
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || destroy_now(&handle));
                }
            });
        }
        Err(_) => destroy_now(app),
    }
}

/// Lexpad's window is gone: no close is pending, and a dropped file waiting
/// for its page is let go.
pub fn destroyed() {
    if let Ok(mut g) = CLOSING.lock() {
        g.closed();
    }
    if let Ok(mut d) = DROPPED.lock() {
        *d = None;
    }
}

/* ------------------------------------------------------- dropped files */

/// The event the page hears when one file that is not a video or a subtitle
/// was dropped on the window: `{id, name, size}`. The page reads it with
/// `main_take_drop(id)` if it wants it (First words' Kindle step: a
/// `vocab.db` or `My Clippings.txt`, uiux 2026-11-29-desktop-next §3.8);
/// Tauri takes every drop on the window, so the page's own `drop` event never
/// carries the file.
pub const FILE_DROPPED_EVENT: &str = "lexpad:file-dropped";

/// The most the core reads into memory for the page. Only a guard for the
/// app's memory: the page applies the server's own import limit (GET /config
/// `importMaxBytes`) to the `size` it is told before it asks for the bytes.
pub const DROP_READ_MAX: u64 = 256 * 1024 * 1024;

/// What the page is told about a dropped file. Never its path.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Dropped {
    pub id: String,
    pub name: String,
    pub size: u64,
}

/// The one file waiting for the page: its id and where it is.
static DROPPED: Mutex<Option<(String, std::path::PathBuf)>> = Mutex::new(None);

/// The file of a drop the page may have: exactly one path (a folder or
/// several files are not for it).
pub fn drop_candidate(paths: &[std::path::PathBuf]) -> Option<&std::path::Path> {
    match paths {
        [one] => Some(one.as_path()),
        _ => None,
    }
}

/// The name the page is told: the file's own name, without control
/// characters, at most 255 characters.
pub fn drop_name(path: &std::path::Path) -> Option<String> {
    let name: String = path
        .file_name()?
        .to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .take(255)
        .collect();
    (!name.is_empty()).then_some(name)
}

/// One file (not a video or subtitle) was dropped on Lexpad's window.
pub fn dropped(app: &AppHandle, paths: &[std::path::PathBuf]) {
    let Some(path) = drop_candidate(paths) else {
        return;
    };
    if let Some(file) = offer(path) {
        let _ = app.emit_to(LABEL, FILE_DROPPED_EVENT, file);
    }
}

/// Puts one file in the slot the page takes it from (`take_drop`), under a
/// new id: what the page is told of it. Nothing when it is not a file.
fn offer(path: &std::path::Path) -> Option<Dropped> {
    let meta = std::fs::metadata(path).ok()?;
    let name = drop_name(path).filter(|_| meta.is_file())?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    if let Ok(mut d) = DROPPED.lock() {
        *d = Some((id.clone(), path.to_owned()));
    }
    Some(Dropped {
        id,
        name,
        size: meta.len(),
    })
}

/// Whether the file `id` still waits for the page (not taken, not replaced
/// by a newer drop, the window not closed).
fn waiting(id: &str) -> bool {
    DROPPED
        .lock()
        .is_ok_and(|d| d.as_ref().is_some_and(|(w, _)| w == id))
}

/* ------------------------------------------- files opened with Lexpad */

/// The PDFs and pictures "Open with Lexpad" hands to Lexpad's window, where
/// the Reader opens them as if they were dropped on it (front
/// `features/reader/open/fileNames.ts`, `readerKindOf`). Kept in step with
/// the PDF and Picture document types (tauri.macos.conf.json,
/// Info.mas.plist; `mas_bundle.rs` checks both).
pub const READER_PDF_EXTS: &[&str] = &["pdf"];
pub const READER_PICTURE_EXTS: &[&str] =
    &["png", "jpg", "jpeg", "heic", "heif", "webp", "gif", "bmp"];

/// Where a file opened with Lexpad (Finder's "Open with", a double-click,
/// a launch with documents, Windows' argv) goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenedFor {
    /// A video or a subtitle file: the Player, as before.
    Player,
    /// A PDF or a picture: the Reader in Lexpad's window.
    Reader,
    /// Anything else: left alone.
    Nothing,
}

/// Where `path` goes, by its extension.
pub fn opened_for(path: &std::path::Path) -> OpenedFor {
    use crate::media::files::{ext_of, kind_of, Kind};
    match kind_of(path) {
        Kind::Video | Kind::Subtitle => OpenedFor::Player,
        _ => {
            let ext = ext_of(path);
            if READER_PDF_EXTS.contains(&ext.as_str())
                || READER_PICTURE_EXTS.contains(&ext.as_str())
            {
                OpenedFor::Reader
            } else {
                OpenedFor::Nothing
            }
        }
    }
}

/// The one file of those opened that goes to the Reader: the first PDF or
/// picture. The window takes one file at a time, as a drop does.
pub fn reader_file(paths: &[std::path::PathBuf]) -> Option<&std::path::Path> {
    paths
        .iter()
        .map(|p| p.as_path())
        .find(|p| opened_for(p) == OpenedFor::Reader)
}

/// How long the core waits for the page to listen for files (a cold launch
/// builds the window and loads the app first), and how often it looks.
const LISTEN_WAIT: std::time::Duration = std::time::Duration::from_secs(60);
const LISTEN_POLL: std::time::Duration = std::time::Duration::from_millis(250);
/// When the page answers that it has no event listeners at all for this
/// long, Tauri's own bookkeeping is not where `LISTENING_JS` looks (a newer
/// Tauri): the file is told at once rather than after `LISTEN_WAIT`.
const NO_LISTENERS_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// Asks the page whether anything listens for `FILE_DROPPED_EVENT`: Tauri 2
/// keeps each `listen` of the page in this object, keyed by event (`tauri`
/// crate, `event::listen_js_script`). "yes", "no", or "none" when the page
/// has no listeners yet (not loaded, or a Tauri that keeps them elsewhere).
const LISTENING_JS: &str = "(function(){var o=window['__internal_unstable_listeners_object_id__'];\
if(!o)return 'none';var e=o['lexpad:file-dropped'];\
return e&&Object.getOwnPropertyNames(e).length>0?'yes':'no';})()";

/// What the page said to `LISTENING_JS` (the value comes back as JSON).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listening {
    Yes,
    No,
    /// No listeners at all, or no answer.
    Unknown,
}

pub fn parse_listening(answer: &str) -> Listening {
    match answer.trim().trim_matches('"') {
        "yes" => Listening::Yes,
        "no" => Listening::No,
        _ => Listening::Unknown,
    }
}

/// A PDF or a picture opened with Lexpad: Lexpad's window comes forward and
/// its page hears of the file exactly as of a drop (`FILE_DROPPED_EVENT`,
/// then `main_take_drop`), so the Reader opens it. At a cold launch the
/// page is not listening yet: the file waits in the drop slot and is told
/// once the page listens (or after `LISTEN_WAIT`, in case it never says).
pub fn opened(app: &AppHandle, path: &std::path::Path) {
    let Some(file) = offer(path) else {
        return;
    };
    open(app, None);
    let app = app.clone();
    std::thread::spawn(move || tell_when_listening(&app, file));
}

fn tell_when_listening(app: &AppHandle, file: Dropped) {
    let started = std::time::Instant::now();
    let mut no_listeners_since: Option<std::time::Instant> = None;
    loop {
        if !waiting(&file.id) {
            return;
        }
        let heard = listening(app);
        if heard == Listening::Yes || started.elapsed() >= LISTEN_WAIT {
            break;
        }
        if heard == Listening::Unknown {
            let since = *no_listeners_since.get_or_insert_with(std::time::Instant::now);
            if since.elapsed() >= NO_LISTENERS_WAIT {
                break;
            }
        } else {
            no_listeners_since = None;
        }
        std::thread::sleep(LISTEN_POLL);
    }
    if waiting(&file.id) {
        let _ = app.emit_to(LABEL, FILE_DROPPED_EVENT, file);
    }
}

/// Whether Lexpad's page listens for dropped files now (`LISTENING_JS`).
fn listening(app: &AppHandle) -> Listening {
    let Some(win) = app.get_webview_window(LABEL) else {
        return Listening::Unknown;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let asked = win.eval_with_callback(LISTENING_JS, move |answer| {
        let _ = tx.send(answer);
    });
    if asked.is_err() {
        return Listening::Unknown;
    }
    rx.recv_timeout(std::time::Duration::from_secs(1))
        .map(|a| parse_listening(&a))
        .unwrap_or(Listening::Unknown)
}

/// The bytes of the dropped file `id`, once: the slot is emptied. Refused when
/// `id` is not the waiting file, it is gone, or it is over `DROP_READ_MAX`.
pub fn take_drop(id: &str) -> Result<Vec<u8>, &'static str> {
    let path = {
        let mut slot = DROPPED.lock().map_err(|_| "busy")?;
        match slot.as_ref() {
            Some((waiting, _)) if waiting == id => slot.take().map(|(_, p)| p),
            _ => None,
        }
    }
    .ok_or("no such file")?;
    let size = std::fs::metadata(&path).map_err(|_| "gone")?.len();
    if size > DROP_READ_MAX {
        return Err("too big");
    }
    std::fs::read(&path).map_err(|_| "unreadable")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that use the one drop slot run one at a time.
    static SLOT: Mutex<()> = Mutex::new(());

    #[test]
    fn only_one_dropped_file_reaches_the_page_by_its_name() {
        use std::path::PathBuf;
        let one = vec![PathBuf::from("/Volumes/Kindle/system/vocabulary/vocab.db")];
        assert_eq!(
            drop_candidate(&one),
            Some(std::path::Path::new(
                "/Volumes/Kindle/system/vocabulary/vocab.db"
            ))
        );
        assert_eq!(drop_candidate(&[]), None);
        let two = vec![
            PathBuf::from("/a/vocab.db"),
            PathBuf::from("/a/My Clippings.txt"),
        ];
        assert_eq!(drop_candidate(&two), None);
        assert_eq!(drop_name(&one[0]).as_deref(), Some("vocab.db"));
        assert_eq!(
            drop_name(std::path::Path::new("/a/My\u{7}Clippings.txt")).as_deref(),
            Some("MyClippings.txt")
        );
        assert_eq!(drop_name(std::path::Path::new("/")), None);
        let long = format!("/a/{}.db", "x".repeat(400));
        assert_eq!(
            drop_name(std::path::Path::new(&long))
                .unwrap()
                .chars()
                .count(),
            255
        );
    }

    #[test]
    fn opened_pdfs_and_pictures_go_to_the_reader_videos_and_subtitles_to_the_player() {
        use std::path::Path;
        for f in [
            "/a/Book.pdf",
            "/a/Book.PDF",
            "/a/page.png",
            "/a/IMG_0001.HEIC",
            "/a/photo.heif",
            "/a/scan.jpg",
            "/a/scan.jpeg",
            "/a/shot.webp",
            "/a/anim.gif",
            "/a/old.bmp",
        ] {
            assert_eq!(opened_for(Path::new(f)), OpenedFor::Reader, "{f}");
        }
        for f in [
            "/a/Film.mp4",
            "/a/Film.mkv",
            "/a/Film.srt",
            "/a/Film.vtt",
            "/a/Film.ass",
        ] {
            assert_eq!(opened_for(Path::new(f)), OpenedFor::Player, "{f}");
        }
        for f in [
            "/a/notes.txt",
            "/a/vocab.db",
            "/a/page.tiff",
            "/a/draw.svg",
            "/a/Film.sub",
            "/a/README",
            "/a/archive.zip",
        ] {
            assert_eq!(opened_for(Path::new(f)), OpenedFor::Nothing, "{f}");
        }
    }

    #[test]
    fn the_first_pdf_or_picture_of_those_opened_goes_to_the_reader() {
        use std::path::{Path, PathBuf};
        let opened = vec![
            PathBuf::from("/a/notes.txt"),
            PathBuf::from("/a/page.png"),
            PathBuf::from("/a/Book.pdf"),
        ];
        assert_eq!(reader_file(&opened), Some(Path::new("/a/page.png")));
        assert_eq!(reader_file(&[PathBuf::from("/a/notes.txt")]), None);
        assert_eq!(reader_file(&[]), None);
    }

    #[test]
    fn what_the_page_says_about_listening_is_read() {
        assert_eq!(parse_listening("\"yes\""), Listening::Yes);
        assert_eq!(parse_listening("yes"), Listening::Yes);
        assert_eq!(parse_listening("\"no\""), Listening::No);
        assert_eq!(parse_listening("\"none\""), Listening::Unknown);
        assert_eq!(parse_listening(""), Listening::Unknown);
        assert_eq!(parse_listening("null"), Listening::Unknown);
        // The script asks for the very event the page hears drops by.
        assert!(LISTENING_JS.contains(&format!("'{FILE_DROPPED_EVENT}'")));
    }

    #[test]
    fn an_opened_file_waits_in_the_drop_slot_until_taken_or_replaced() {
        let dir =
            std::env::temp_dir().join(format!("lexpad-open-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf = dir.join("Book.pdf");
        std::fs::write(&pdf, b"%PDF-1.7").unwrap();
        let _guard = SLOT.lock().unwrap();
        let file = offer(&pdf).unwrap();
        assert_eq!(file.name, "Book.pdf");
        assert_eq!(file.size, 8);
        assert!(waiting(&file.id));
        // A newer drop takes the slot: the opened file is not told any more.
        let newer = offer(&pdf).unwrap();
        assert!(!waiting(&file.id));
        assert_eq!(take_drop(&newer.id).unwrap(), b"%PDF-1.7");
        assert!(!waiting(&newer.id));
        // A folder is no file for the page.
        assert!(offer(&dir).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_dropped_file_is_read_once_and_only_by_its_id() {
        let _guard = SLOT.lock().unwrap();
        let dir =
            std::env::temp_dir().join(format!("lexpad-drop-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("vocab.db");
        std::fs::write(&file, b"SQLite format 3\0").unwrap();
        *DROPPED.lock().unwrap() = Some(("abc".into(), file.clone()));
        assert_eq!(take_drop("other"), Err("no such file"));
        assert_eq!(take_drop("abc").unwrap(), b"SQLite format 3\0");
        // Once: the slot is empty now.
        assert_eq!(take_drop("abc"), Err("no such file"));
        // A file gone before the page asked.
        *DROPPED.lock().unwrap() = Some(("gone".into(), dir.join("missing.db")));
        assert_eq!(take_drop("gone"), Err("gone"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(FILE_DROPPED_EVENT, "lexpad:file-dropped");
        assert_eq!(
            serde_json::to_value(Dropped {
                id: "a".into(),
                name: "vocab.db".into(),
                size: 3
            })
            .unwrap(),
            serde_json::json!({"id": "a", "name": "vocab.db", "size": 3})
        );
    }

    /// Media may start without a click in Lexpad's window and the Player (a
    /// Resume from Home starts the episode in the other window, uiux
    /// 2026-11-29-desktop-next §1.3): wry's default (`autoplay: true`) sets
    /// WKWebView's `mediaTypesRequiringUserActionForPlayback` to none and gives
    /// WebView2 `--autoplay-policy=no-user-gesture-required`, but only while no
    /// window passes its own browser arguments (they replace wry's, and every
    /// WebView2 of the app shares one environment). Keep it that way.
    #[test]
    fn no_window_replaces_the_webviews_browser_arguments() {
        for (name, src) in [
            ("main_window.rs", include_str!("main_window.rs")),
            ("player_window.rs", include_str!("player_window.rs")),
            ("lib.rs", include_str!("lib.rs")),
            ("panel.rs", include_str!("panel.rs")),
            ("popup.rs", include_str!("popup.rs")),
            ("../tauri.conf.json", include_str!("../tauri.conf.json")),
        ] {
            let call = ["additional_browser_args", "("].concat();
            let key = ["additionalBrowser", "Args"].concat();
            assert!(!src.contains(&call) && !src.contains(&key), "{name}");
        }
    }
    use crate::placement::Screen;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    // uiux 2026-11-16 §4.2 R4: the Player's door is passed on only when it is a plain name.
    #[test]
    fn an_arrival_from_the_player_names_its_door_plainly() {
        assert_eq!(
            Arrival::new("home_card", true),
            Some(Arrival {
                from: "home_card".into(),
                film: true
            })
        );
        assert_eq!(Arrival::new("topbar", false).map(|a| a.film), Some(false));
        assert_eq!(Arrival::new("", true), None);
        assert_eq!(Arrival::new("C:/film.mkv", true), None);
        assert_eq!(Arrival::new("Topbar", true), None);
        assert_eq!(Arrival::new(&"a".repeat(DOOR_MAX + 1), true), None);
    }

    #[test]
    fn a_missed_arrival_is_taken_once() {
        *PENDING_ARRIVAL.lock().unwrap() = Arrival::new("key", true);
        assert_eq!(take_arrival().map(|a| a.from), Some("key".to_owned()));
        assert_eq!(take_arrival(), None);
    }

    #[test]
    fn the_window_stays_on_the_apps_own_pages() {
        assert!(is_app_page(&url("tauri://localhost/index.html#/today")));
        assert!(is_app_page(&url("http://tauri.localhost/index.html")));
        assert!(is_app_page(&url("https://tauri.localhost/")));
        assert!(is_app_page(&url("about:blank")));
        assert!(!is_app_page(&url("https://app.lexpad.app/today")));
        assert!(!is_app_page(&url("https://tauri.localhost.evil.example/")));
        assert!(!is_app_page(&url("file:///etc/passwd")));
        assert!(!is_app_page(&url("tauri://evil/")));
    }

    #[test]
    fn only_web_pages_and_mail_leave_for_the_system() {
        assert!(may_open_outside(&url("https://lexpad.app/features")));
        assert!(may_open_outside(&url("mailto:hello@lexpad.app")));
        assert!(!may_open_outside(&url("http://lexpad.app/")));
        assert!(!may_open_outside(&url(
            "file:///Applications/Calculator.app"
        )));
        assert!(!may_open_outside(&url("smb://server/share")));
        assert!(!may_open_outside(&url("https://user:pw@lexpad.app/")));
    }

    #[test]
    fn links_reach_the_webview_not_the_opener_plugins_script() {
        // The opener plugin's default init script turns a click on a
        // target="_blank" link into its `open_url` command, which no window
        // may call: the link did nothing (0.2 to 0.3.15). The click has to
        // reach `on_new_window` / `on_navigation` above.
        let wiring = include_str!("lib.rs");
        assert!(wiring.contains(".open_js_links_on_click(false)"));
        assert!(!wiring.contains("tauri_plugin_opener::init()"));
    }

    #[test]
    fn the_store_that_sold_this_copy_is_named_only_when_there_is_one() {
        // Off Windows and off the Mac App Store (the dmg, CI) there is no
        // distribution key at all; the Store's MSIX says `msstore`.
        let script = config_script("d");
        match distribution() {
            Some(d) => assert!(script.contains(&format!(r#""distribution":"{d}""#))),
            None => assert!(!script.contains("distribution")),
        }
        assert_eq!(distribution() == Some("mas"), config::MAS);
    }

    #[test]
    fn the_page_hears_of_a_text_reader_only_on_the_mac() {
        // Both Mac copies read photos with Vision; Windows has no reader, so the page hides photos.
        let script = config_script("d");
        assert_eq!(
            script.contains(r#""textReader":"system""#),
            cfg!(target_os = "macos")
        );
    }

    #[test]
    fn the_config_is_data_not_code() {
        let script = config_script("d\"; alert(1); \"");
        assert!(script.starts_with("window.__LEXPAD_CONFIG = Object.freeze({"));
        // The id is a JSON string: its quote is escaped.
        assert!(script.contains(r#"d\"; alert(1); \""#));
        assert!(script.contains(r#""platform":"desktop""#));
        assert_eq!(script.contains(r#""distribution":"mas""#), config::MAS);
        assert_eq!(
            script.contains(r#""distribution":"msstore""#),
            distribution() == Some("msstore")
        );
    }

    fn mac() -> Screen {
        Screen {
            area: Area::new(0.0, 0.0, 1512.0, 982.0),
            work: Area::new(0.0, 37.0, 1512.0, 875.0),
            scale: 2.0,
        }
    }

    #[test]
    fn the_first_time_it_is_centred_on_the_monitor_under_the_pointer_and_fits() {
        let small = Screen {
            area: Area::new(1512.0, 0.0, 1280.0, 720.0),
            work: Area::new(1512.0, 25.0, 1280.0, 695.0),
            scale: 1.0,
        };
        let r = initial_place(&[mac(), small], Some((2000.0, 300.0)), None, true).unwrap();
        assert!(small.work.holds(&r));
        // 1280 x 800 does not fit 1280 x 695 with its margins: about 90 % of it, centred.
        assert_eq!(r.w, 1280.0 * 0.9);
        assert_eq!(r.h, 695.0 * 0.9);
        assert_eq!(r.centre(), small.work.centre());
        let r = initial_place(&[mac(), small], Some((100.0, 100.0)), None, true).unwrap();
        assert!(mac().work.holds(&r));
        assert_eq!((r.w, r.h), (1280.0, 800.0));
        assert_eq!(r.centre(), mac().work.centre());
    }

    #[test]
    fn a_window_never_resized_from_the_old_first_size_opens_at_the_new_one() {
        let old = WindowPlace {
            x: 236.0,
            y: 94.0,
            w: 1040.0,
            h: 760.0,
            maximized: false,
        };
        let r = initial_place(&[mac()], None, Some(old), true).unwrap();
        assert_eq!((r.w, r.h), (1280.0, 800.0));
        assert!(mac().work.holds(&r));
        // Windows keeps places in pixels: at 150 % the old size was 1560 x 1140.
        let wide = Screen {
            area: Area::new(0.0, 0.0, 3840.0, 2160.0),
            work: Area::new(0.0, 0.0, 3840.0, 2088.0),
            scale: 1.5,
        };
        let px = WindowPlace {
            x: 100.0,
            y: 100.0,
            w: 1560.0,
            h: 1140.0,
            maximized: false,
        };
        let r = initial_place(&[wide], None, Some(px), false).unwrap();
        assert_eq!((r.w, r.h), (1920.0, 1200.0));
    }

    #[test]
    fn a_size_the_learner_chose_stays() {
        for (w, h) in [
            (1040.0, 700.0),
            (1100.0, 760.0),
            (900.0, 600.0),
            (1280.0, 800.0),
        ] {
            let mine = WindowPlace {
                x: 100.0,
                y: 100.0,
                w,
                h,
                maximized: false,
            };
            let r = initial_place(&[mac()], None, Some(mine), true).unwrap();
            assert_eq!((r.x, r.y, r.w, r.h), (100.0, 100.0, w, h));
        }
    }

    #[test]
    fn a_remembered_place_comes_back_inside_the_work_area() {
        // Saved on a monitor that is now gone, far to the right.
        let gone = WindowPlace {
            x: 4000.0,
            y: 200.0,
            w: 1200.0,
            h: 900.0,
            maximized: false,
        };
        let r = initial_place(&[mac()], None, Some(gone), true).unwrap();
        assert!(mac().work.holds(&r));
        // Saved over the menu bar and the Dock on this one.
        let over = WindowPlace {
            x: 100.0,
            y: 0.0,
            w: 800.0,
            h: 982.0,
            maximized: false,
        };
        let r = initial_place(&[mac()], None, Some(over), true).unwrap();
        assert!(mac().work.holds(&r));
        assert_eq!(r.y, 37.0);
        // Where it was, when that still fits.
        let fine = WindowPlace {
            x: 200.0,
            y: 100.0,
            w: 900.0,
            h: 700.0,
            maximized: false,
        };
        assert_eq!(
            initial_place(&[mac()], None, Some(fine), true),
            Some(Area::new(200.0, 100.0, 900.0, 700.0))
        );
    }

    #[test]
    fn on_windows_at_150_percent_the_first_size_is_in_pixels() {
        let s = Screen {
            area: Area::new(-2880.0, 0.0, 2880.0, 1800.0),
            work: Area::new(-2880.0, 0.0, 2880.0, 1728.0),
            scale: 1.5,
        };
        let r = initial_place(&[s], Some((-100.0, 100.0)), None, false).unwrap();
        assert_eq!((r.w, r.h), (1920.0, 1200.0));
        assert!(s.work.holds(&r));
    }

    /// One content policy serves all four builds (dmg, Windows, Microsoft Store, Mac App Store;
    /// `tauri.mas.conf.json` has no `security`). The windows may fetch nothing on the network:
    /// `connect-src` is IPC and the engine's scheme only. Pictures and media may be shown from
    /// the asset domain (guides, Today box) and from the API (Podcasts, 27 Nov 2026: the audio
    /// proxy and the artwork it stores), nowhere else.
    #[test]
    fn the_content_policy_shows_media_from_our_hosts_and_fetches_only_our_own_files() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let csp = &conf["app"]["security"]["csp"];
        let words = |key: &str| -> Vec<String> {
            csp[key]
                .as_str()
                .unwrap_or_else(|| panic!("{key}"))
                .split_whitespace()
                .map(str::to_owned)
                .collect()
        };
        // 'self' is the app's own bundled files only (tauri://localhost, http://tauri.localhost on
        // Windows): the Reader's PDF engine reads its character maps and fonts from web/pdfjs/ with
        // fetch (13 Dec 2026). Still nothing on the network.
        assert_eq!(
            words("connect-src"),
            [
                "'self'",
                "ipc:",
                "http://ipc.localhost",
                "lexmedia:",
                "http://lexmedia.localhost"
            ]
        );
        for key in ["img-src", "media-src"] {
            assert_eq!(
                words(key),
                [
                    "'self'",
                    "data:",
                    "blob:",
                    "lexmedia:",
                    "http://lexmedia.localhost",
                    "https://assets.lexpad.app",
                    "https://api.lexpad.app",
                ],
                "{key}"
            );
        }
        // No 'wasm-unsafe-eval', no 'unsafe-eval': the Reader's engine runs its plain decoders
        // (lexpad_front `useWasm: false`; the build ships no .wasm).
        for key in ["default-src", "script-src", "style-src", "font-src"] {
            assert_eq!(words(key), ["'self'"], "{key}");
        }
        let mas: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.mas.conf.json")).unwrap();
        assert!(mas["app"]["security"].is_null());
    }

    /// A podcast show's picture, at the address the server sends (`https://assets.lexpad.app/<sha256>.webp`,
    /// lexpad_back `ASSETS_PUBLIC_URL`, or `/assets/<sha256>` on the API), may be shown, and the asset domain
    /// the web app is built with (scripts/build-web.sh `assets_origin`) is the one the policy allows: the web
    /// app draws a picture only from its own hosts, so a build without it drew every show's Studio cover
    /// (Lexpad for Mac 0.4.0, DPOD 13 Dec 2026). A publisher's own address is never allowed.
    #[test]
    fn a_podcast_picture_from_our_asset_store_may_be_shown() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let img: Vec<&str> = conf["app"]["security"]["csp"]["img-src"]
            .as_str()
            .unwrap()
            .split_whitespace()
            .collect();
        let allowed = |url: &str| {
            let parsed = url::Url::parse(url).unwrap();
            let origin = parsed.origin().ascii_serialization();
            img.iter().any(|source| *source == origin)
        };
        let sha = "ab".repeat(32);
        assert!(allowed(&format!("https://assets.lexpad.app/{sha}.webp")));
        assert!(allowed(&format!("https://api.lexpad.app/assets/{sha}")));
        assert!(!allowed("https://megaphone.imgix.net/podcasts/cover.jpg"));
        assert!(!allowed(
            "https://is1-ssl.mzstatic.com/image/thumb/Podcasts/cover.jpg"
        ));

        let script = include_str!("../../scripts/build-web.sh");
        let built = script
            .lines()
            .find_map(|line| line.strip_prefix("assets_origin="))
            .expect("build-web.sh names the asset domain");
        assert!(
            script.contains("VITE_OFFER_ASSETS_ORIGIN=\"$assets_origin\""),
            "build-web.sh builds the web app with it"
        );
        assert!(
            allowed(&format!("{built}/{sha}.webp")),
            "{built} is in img-src"
        );
    }
}
