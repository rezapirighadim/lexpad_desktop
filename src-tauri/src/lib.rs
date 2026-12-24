//! Lexpad for macOS and Windows: a menu-bar / tray app that adds the word you
//! selected in any app to your Lexpad notebook, with its meaning.
//!
//! - `capture`: reads the selection in the app in front (accessibility API,
//!   then the clipboard, put back exactly).
//! - `popup`: the card near the selection; `panel`: the menu-bar / tray panel;
//!   `tray`: the icon and its fallback menu; `commands`: what the windows may ask.
//! - `api`: the only holder of tokens; `auth`: RFC 8252 sign-in in the browser;
//!   `store`: the session in the system's credential store.
//! - `services_macos`: "Add to Lexpad" in the macOS Services menu.
//! - `main_window`: Lexpad's own window, the whole web app, whose calls go
//!   through the core (`proxy`) so the page never holds a session.
//! - `msix` (Windows): what differs in the Microsoft Store's package.
//! - `media`: the video player's engine (bundled FFmpeg, the `lexmedia`
//!   scheme, subtitles, episodes); `player_dev`: its development page.

mod api;
mod app_menu;
mod appstore;
mod auth;
mod capture;
mod clip;
mod commands;
mod config;
#[cfg(test)]
mod e2e;
#[cfg(test)]
mod e2e_main;
mod everywhere;
mod export;
mod jump_list;
mod launch;
mod line_tools;
#[cfg(all(feature = "mas", target_os = "macos"))]
mod login_item_macos;
mod main_window;
mod mas_bundle;
mod media;
#[cfg(windows)]
mod msix;
mod notify;
mod panel;
mod placement;
#[cfg(feature = "player-dev")]
mod player_dev;
mod player_window;
mod popup;
mod proxy;
mod release;
mod review;
mod screen_awake;
mod services_live;
#[cfg(target_os = "macos")]
mod services_macos;
mod settings;
mod signals;
#[cfg(target_os = "macos")]
mod signin_macos;
#[cfg(all(feature = "mas", target_os = "macos"))]
mod signin_mas;
#[cfg(feature = "smoke-test")]
mod smoke;
mod state;
mod store;
mod text_read;
mod tray;
mod video_hint;
mod window_visible;
mod word_queue;

use std::sync::{Arc, Mutex};

use tauri::{AppHandle, DragDropEvent, Listener as _, Manager, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;
#[cfg(not(all(feature = "mas", target_os = "macos")))]
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_global_shortcut::{GlobalShortcutExt as _, ShortcutState};
use tauri_plugin_opener::OpenerExt as _;

use crate::settings::SettingsFile;
use crate::state::AppState;

pub const SETTINGS: &str = "settings";

/// Opens Settings, with a Dock icon on macOS while it is open.
pub fn show_settings(app: &AppHandle) {
    refresh_dock(app, true);
    if let Some(win) = app.get_webview_window(SETTINGS) {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

/// Settings, from the tray, the panel or the card: the desktop section of
/// Settings in Lexpad's window when the learner is signed in and uses the
/// window, else the small Settings window (which also says hello on the
/// first run and connects a signed-out app).
pub fn open_desktop_settings(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let signed_in = tauri::async_runtime::block_on(state.api.user()).is_some();
    let in_browser = state
        .settings
        .lock()
        .map(|s| s.open_in_browser)
        .unwrap_or(false);
    if signed_in && !in_browser {
        main_window::open(app, Some(main_window::DESKTOP_SETTINGS.into()));
    } else {
        show_settings(app);
    }
}

/// Shows the Dock icon (macOS) while Lexpad's window or Settings is open,
/// or about to open (`opening`), and hides it when neither is: idle, the app
/// lives in the menu bar only.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn refresh_dock(app: &AppHandle, opening: bool) {
    #[cfg(target_os = "macos")]
    {
        let visible = |label: &str| {
            app.get_webview_window(label)
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false)
        };
        let policy = if opening
            || visible(SETTINGS)
            || visible(main_window::LABEL)
            || visible(player_window::LABEL)
        {
            tauri::ActivationPolicy::Regular
        } else {
            tauri::ActivationPolicy::Accessory
        };
        let _ = app.set_activation_policy(policy);
    }
}

/// Registers or removes the app from the login items. A development build
/// (debug, or pointed at a local API) and the player test build never
/// register themselves. The Store's package uses its StartupTask instead (`msix`).
pub fn apply_start_on_login(app: &AppHandle, on: bool) {
    if config::is_development_build() || config::PLAYER_TEST {
        return;
    }
    #[cfg(all(feature = "mas", target_os = "macos"))]
    {
        let _ = app;
        if let Err(e) = login_item_macos::set(on) {
            log::warn!("could not change start on login: {e}");
        }
    }
    #[cfg(not(all(feature = "mas", target_os = "macos")))]
    autolaunch_set(app, on);
}

/// The dmg's and Windows' login item: the Store's StartupTask in the MSIX,
/// else the autostart plugin.
#[cfg(not(all(feature = "mas", target_os = "macos")))]
fn autolaunch_set(app: &AppHandle, on: bool) {
    #[cfg(windows)]
    if msix::is_packaged() {
        match msix::set_startup(on) {
            Ok(now) if now != on => log::warn!(
                "Windows kept start on login {}",
                if now { "on" } else { "off" }
            ),
            Ok(_) => {}
            Err(e) => log::warn!("could not change start on login: {e}"),
        }
        return;
    }
    let launcher = app.autolaunch();
    let result = if on {
        launcher.enable()
    } else {
        launcher.disable()
    };
    if let Err(e) = result {
        log::warn!("could not change start on login: {e}");
    }
}

/// Whether the app starts when the learner logs in, as the system has it.
pub fn start_on_login_enabled(app: &AppHandle) -> bool {
    #[cfg(all(feature = "mas", target_os = "macos"))]
    {
        let _ = app;
        login_item_macos::enabled()
    }
    #[cfg(not(all(feature = "mas", target_os = "macos")))]
    {
        #[cfg(windows)]
        if msix::is_packaged() {
            return msix::startup_enabled().unwrap_or(false);
        }
        app.autolaunch().is_enabled().unwrap_or(false)
    }
}

/// Opens Lexpad: its own window, or the web app in the browser when the
/// learner prefers that (Settings). At its home, or at a word's page when
/// `word_id` is an API id (the command checks it). Every address is built
/// here, from APP_ORIGIN; nothing else is ever opened from the tray or the panel.
pub fn open_web(app: &AppHandle, word_id: Option<&str>) {
    let in_browser = app
        .try_state::<AppState>()
        .and_then(|s| s.settings.lock().ok().map(|s| s.open_in_browser))
        .unwrap_or(false);
    if !in_browser {
        main_window::open(app, word_id.map(|id| format!("/words/{id}")));
        return;
    }
    open_in_browser(app, word_id);
}

/// Opens the web app's report page (`/report-ai`) with what the popup card
/// showed in the fragment, where the learner reports AI-written content (app
/// store rules for generative AI). Lexpad's own window or the browser, as
/// `open_web` decides. The fragment is checked by the command; the address
/// is built here.
pub fn open_report(app: &AppHandle, fragment: &str) {
    let path = format!("/report-ai#r={fragment}");
    let in_browser = app
        .try_state::<AppState>()
        .and_then(|s| s.settings.lock().ok().map(|s| s.open_in_browser))
        .unwrap_or(false);
    if !in_browser {
        main_window::open(app, Some(path));
        return;
    }
    if let Err(e) = app
        .opener()
        .open_url(format!("{}{path}", config::APP_ORIGIN), None::<&str>)
    {
        log::warn!("could not open the report page: {e}");
    }
}

/// The web app in the system browser: its home, or a word's page.
pub fn open_in_browser(app: &AppHandle, word_id: Option<&str>) {
    let url = match word_id {
        Some(id) => format!("{}/words/{id}", config::APP_ORIGIN),
        None => format!("{}/", config::APP_ORIGIN),
    };
    if let Err(e) = app.opener().open_url(url, None::<&str>) {
        log::warn!("could not open the web app: {e}");
    }
}

/// Files opened from the system (Finder's or Explorer's "Open with", a drop
/// on the Dock icon, a second launch with files, the bundled clip): to the
/// Player, which comes forward and plays. Nothing else opens (the launch
/// table's state B).
pub fn open_media(
    app: &AppHandle,
    paths: &[std::path::PathBuf],
    door: player_window::Door,
) -> bool {
    if paths.is_empty() || !media::open_from_system(app, paths) {
        return false;
    }
    MEDIA_OPENED.store(true, std::sync::atomic::Ordering::SeqCst);
    to_film_window(app, door);
    true
}

/// Files opened with Lexpad (Finder's "Open with", a launch with documents,
/// Windows' "Open with"): videos and subtitles go to the Player as before;
/// otherwise a PDF or a picture goes to Lexpad's window, which opens it in
/// the Reader as if it were dropped there (`main_window::opened`). False:
/// nothing here for Lexpad.
pub fn open_files(app: &AppHandle, paths: &[std::path::PathBuf]) -> bool {
    if open_media(app, paths, player_window::Door::File) {
        return true;
    }
    let Some(file) = main_window::reader_file(paths) else {
        return false;
    };
    // The file brings Lexpad's window; the launch table opens nothing more.
    MEDIA_OPENED.store(true, std::sync::atomic::Ordering::SeqCst);
    main_window::opened(app, file);
    true
}

/// Files the learner chose in the core's Open panel (`player_window::pick_in_core`):
/// the film window opens only when a video was chosen, through `door`.
pub fn open_picked(
    app: &AppHandle,
    paths: &[std::path::PathBuf],
    door: Option<player_window::Door>,
) -> bool {
    if !media::open_picked(app, paths) {
        return false;
    }
    note_video_opened(app);
    #[cfg(feature = "player-dev")]
    {
        let _ = door;
        player_dev::open(app);
    }
    #[cfg(not(feature = "player-dev"))]
    player_window::open(app, player_window::Opened::File, door);
    true
}

/// The film window (or the development page) for files just handed over.
fn to_film_window(app: &AppHandle, door: player_window::Door) {
    note_video_opened(app);
    #[cfg(feature = "player-dev")]
    {
        let _ = door;
        player_dev::open(app);
    }
    #[cfg(not(feature = "player-dev"))]
    player_window::open(app, player_window::Opened::File, Some(door));
}

/// A video was opened: `focus` learns of it.
fn note_video_opened(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let _ = state.update_settings(|s| {
        s.played_video = true;
        s.focus = Some(launch::focus_after_video(s.focus));
    });
}

/// Whether a file opened Lexpad (or arrived) since it started: the first
/// window then stays shut (`launch::first_window`, state B).
static MEDIA_OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The argument the login item starts Lexpad with (the launch table's F).
pub const LOGIN_FLAG: &str = "--login";

/// How this process was started, for the first window's decision.
#[derive(Clone, Copy)]
struct Started {
    at_login: bool,
    player_flag: bool,
}
static STARTED: std::sync::OnceLock<Started> = std::sync::OnceLock::new();

/// What the launch table needs to know now (`launch::first_window`).
fn launch_facts(app: &AppHandle, started: Started) -> launch::Launch {
    let signed_in = app
        .try_state::<AppState>()
        .map(|s| tauri::async_runtime::block_on(s.api.user()).is_some())
        .unwrap_or(false);
    let (open_on_launch, open_at) = app
        .try_state::<AppState>()
        .and_then(|s| {
            s.settings
                .lock()
                .ok()
                .map(|s| (s.open_on_launch, s.open_at))
        })
        .unwrap_or_default();
    launch::Launch {
        at_login: started.at_login,
        player_flag: started.player_flag,
        opened_file: MEDIA_OPENED.load(std::sync::atomic::Ordering::SeqCst),
        signed_in,
        open_on_launch,
        open_at,
    }
}

/// Opens what the launch table says.
fn open_first(app: &AppHandle, first: launch::FirstWindow) {
    match first {
        launch::FirstWindow::Nothing => {}
        // Lexpad's own window, also for a learner who prefers the browser:
        // the Player tab plays this computer's files, which a browser cannot.
        launch::FirstWindow::PlayerTab => {
            main_window::open(app, Some(main_window::WATCH.to_owned()))
        }
        launch::FirstWindow::Home => open_web(app, None),
    }
}

/// Lexpad opened again while running (the Dock icon, a second launch, the
/// Start menu): the same table as a launch, as it stands now.
/// The facts are read off the main thread (the session read may wait on a
/// token refresh); the window is opened from there as usual.
/// Quits Lexpad: the tray's "Quit Lexpad" and the taskbar menu's task.
pub fn quit(app: &AppHandle) {
    app.exit(0);
}

pub fn open_again(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let facts = launch_facts(
            &app,
            Started {
                at_login: false,
                player_flag: false,
            },
        );
        // A video opened earlier in this run does not keep Lexpad shut now.
        let facts = launch::Launch {
            opened_file: false,
            ..facts
        };
        open_first(&app, launch::first_window(facts));
    });
}

/// The first window, once the app is ready and the system has had
/// `FIRST_WINDOW_GRACE` to hand over a video that opened Lexpad (macOS sends
/// it as `RunEvent::Opened` after `setup`). Off the main thread: the session
/// is read from the credential store.
fn decide_first_window(app: &AppHandle) {
    let Some(started) = STARTED.get().copied() else {
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(launch::FIRST_WINDOW_GRACE);
        let facts = launch_facts(&app, started);
        let first = launch::first_window(facts);
        // Asked again on the main thread, where a late `RunEvent::Opened`
        // is handled: a video that arrived meanwhile is the only window.
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            // A video, or a clicked notification, opened its own window.
            if !MEDIA_OPENED.load(std::sync::atomic::Ordering::SeqCst)
                && !notify::CLICKED.load(std::sync::atomic::Ordering::SeqCst)
            {
                open_first(&handle, first);
            }
        });
    });
}

/// Files the system handed over before the app had set up (macOS can send
/// `RunEvent::Opened` that early); `setup` plays them.
static EARLY_FILES: Mutex<Vec<std::path::PathBuf>> = Mutex::new(Vec::new());

/// The longest quitting waits for the session to be stored (`Api::close`).
const EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Lexpad is quitting: no hint, no window, from here on.
static EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// One hint at a time: two windows closing together never show it twice.
static HINT_IN_FLIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The first time the last of Lexpad's windows closes, once per install:
/// where Lexpad went (desktop first-run spec §6). A moment later, so a
/// window that replaces another counts.
fn after_window_closed(app: &AppHandle) {
    if EXITING.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let shown = app
        .try_state::<AppState>()
        .and_then(|s| s.settings.lock().ok().map(|s| s.tray_hint_shown))
        .unwrap_or(true);
    if shown {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        let open = [SETTINGS, main_window::LABEL, player_window::LABEL]
            .iter()
            .any(|l| {
                app.get_webview_window(l)
                    .and_then(|w| w.is_visible().ok())
                    .unwrap_or(false)
            });
        if EXITING.load(std::sync::atomic::Ordering::SeqCst)
            || HINT_IN_FLIGHT.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let state = app.state::<AppState>();
        let due = state
            .settings
            .lock()
            .map(|s| {
                settings::tray_hint_due(&s, open, EXITING.load(std::sync::atomic::Ordering::SeqCst))
            })
            .unwrap_or(false);
        // Marked shown only once it really showed (no tray icon yet, or
        // notifications off on Windows: it waits for the next close).
        if due && tray::still_here(&app) {
            let _ = state.update_settings(|s| s.tray_hint_shown = true);
        }
        HINT_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

/// Where the session is kept: the system's credential store, or nothing at
/// all for the CI smoke test.
fn session_store(smoke: bool) -> Arc<dyn store::SessionStore> {
    #[cfg(feature = "smoke-test")]
    if smoke {
        return Arc::new(smoke::Nothing);
    }
    let _ = smoke;
    Arc::new(store::Keyring::new(config::API_ORIGIN))
}

/// Where a Mac copy keeps a sign-in that waits for the browser (auth.rs).
fn pending_store(smoke: bool) -> Box<dyn auth::PendingStore> {
    if smoke || !cfg!(target_os = "macos") {
        return Box::new(store::NoPending);
    }
    Box::new(store::PendingKeyring::new(config::API_ORIGIN))
}

/// A window that is gone no longer keeps the display on.
fn let_display_go(window: &tauri::Window) {
    if let Some(awake) = window.app_handle().try_state::<screen_awake::ScreenAwake>() {
        awake.closed(window.label());
    }
}

/// What the core does with a window's events (besides `window_visible`).
fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    match (window.label(), event) {
        // A click anywhere else puts the popup away, like a menu.
        (popup::LABEL, WindowEvent::Focused(false)) => {
            let _ = window.hide();
        }
        // The panel too; the app clicked into already has the keyboard. Not
        // the shell's hand-back right after it opened (`panel::on_blur`).
        (panel::LABEL, WindowEvent::Focused(false)) => {
            panel::blurred(window.app_handle());
        }
        (SETTINGS, WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            let _ = window.hide();
            refresh_dock(window.app_handle(), false);
            after_window_closed(window.app_handle());
        }
        // Lexpad's window is let go when closed; where it was is kept.
        // A page that listens for the close (Podcasts saving where the episode was) finishes
        // it; if it never does, the core closes it, as for the Player (main_window.rs).
        (main_window::LABEL, WindowEvent::CloseRequested { .. }) => {
            main_window::remember(window.app_handle());
            main_window::close_requested(window.app_handle());
        }
        (main_window::LABEL, WindowEvent::Destroyed) => {
            main_window::destroyed();
            window_visible::destroyed(main_window::LABEL);
            let_display_go(window);
            refresh_dock(window.app_handle(), false);
            after_window_closed(window.app_handle());
        }
        // Which window was last in front: where "Open Lexpad" goes back to.
        (label, WindowEvent::Focused(true)) => app_menu::note_focus(window.app_handle(), label),
        // The Player is let go when closed too; where it was is kept.
        // The page finishes closing it (and destroys it); if it never
        // does, the core closes it after a moment or on a second request.
        (player_window::LABEL, WindowEvent::CloseRequested { .. }) => {
            player_window::remember(window.app_handle());
            player_window::close_requested(window.app_handle());
        }
        // The film window exists only while a film is open: once it is gone,
        // Lexpad's window comes forward on the Player tab (not while quitting).
        (player_window::LABEL, WindowEvent::Destroyed) => {
            player_window::destroyed();
            window_visible::destroyed(player_window::LABEL);
            let_display_go(window);
            app_menu::player_closed(window.app_handle());
            player_window::after_close(
                window.app_handle(),
                EXITING.load(std::sync::atomic::Ordering::SeqCst),
            );
            refresh_dock(window.app_handle(), false);
            after_window_closed(window.app_handle());
        }
        // A video dropped anywhere on Lexpad's window opens the Player
        // with it; nothing plays in the learning window (spec §24.3).
        // Any other one file goes to the page (a Kindle's vocab.db on First
        // words, uiux 2026-11-29-desktop-next §3.8): `lexpad:file-dropped`.
        (main_window::LABEL, WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. })) => {
            if !open_media(window.app_handle(), paths, player_window::Door::Drop) {
                main_window::dropped(window.app_handle(), paths);
            }
        }
        // Videos and subtitles dropped on a player window.
        (label, WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }))
            if media::protocol::PLAYER_WINDOWS.contains(&label) =>
        {
            media::deliver(window.app_handle(), label, paths);
        }
        _ => {}
    }
}

pub fn run() {
    #[cfg(feature = "smoke-test")]
    let smoke = smoke::requested();
    #[cfg(not(feature = "smoke-test"))]
    let smoke = false;

    let mut builder = tauri::Builder::default();
    // First, so a second launch only brings this one forward. The CI smoke
    // test and the player's development page run beside an installed copy,
    // so they are not "a second launch".
    if !smoke && !cfg!(feature = "player-dev") {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // "Quit Lexpad" in the taskbar button's menu (Windows, jump_list.rs).
            if jump_list::wants_quit(&args) {
                quit(app);
                return;
            }
            // A clicked toast (Windows) starts a second Lexpad with its
            // address (`lexpad://notify/…`); it hands it here and quits.
            if let Some(click) = notify::click_in_args(&args) {
                notify::open_click(app, click);
                return;
            }
            // "Open with Lexpad" on Windows starts a second Lexpad with the
            // file; it hands the file here and quits.
            if open_files(app, &media::files_in_args(&args)) {
                return;
            }
            // "Lexpad Player" in the Start menu, or a pinned Player's taskbar
            // button (Windows), starts Lexpad with --player: the Player tab
            // (launch table G), never an empty film window.
            if args.iter().any(|a| a == player_window::PLAYER_FLAG) {
                open_first(app, launch::FirstWindow::PlayerTab);
            } else {
                open_again(app);
            }
        }));
    }
    // The Mac copies' sign-in comes back as lexpad://auth/callback (auth.rs,
    // RFC 8252 §7.1; the scheme is in Info.plist and Info.mas.plist). macOS
    // opens such a URL in the running Lexpad (LaunchServices keeps one copy
    // of an app running) or starts it, and the plugin passes it to
    // `on_open_url` below.
    #[cfg(target_os = "macos")]
    {
        builder = builder.plugin(tauri_plugin_deep_link::init());
    }
    builder
        // Without its link script: the plugin's default script catches every
        // click on a target="_blank" link, cancels it and asks for its own
        // `open_url` command, which no window is granted, so the link went
        // nowhere. The click must reach the webview, whose new-window and
        // navigation handlers (main_window.rs) hand it to the browser, checked.
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        // The media engine's open dialog, called from the core only: no
        // window is granted any of the dialog plugin's own commands.
        .plugin(tauri_plugin_dialog::init())
        // The video player's media, from the core to the page (media/protocol.rs).
        .register_asynchronous_uri_scheme_protocol(
            media::protocol::SCHEME,
            |ctx, request, responder| {
                let app = ctx.app_handle().clone();
                let webview = ctx.webview_label().to_owned();
                tauri::async_runtime::spawn(async move {
                    let response = media::protocol::handle(&app, &webview, request).await;
                    // macOS: answer on the main thread. WebKit cancels a
                    // request (a seek, a closed window) on the main thread, and
                    // wry checks the task is still live before each
                    // didReceiveResponse/Data/Finish; from a worker thread the
                    // cancel can land between that check and the call, WebKit
                    // then throws "This task has already been stopped", and an
                    // Objective-C exception through Rust aborts the app (the
                    // release benchmark's "panic in a function that cannot
                    // unwind", 2026-10-25). On the main thread the check and the
                    // call cannot be split. Windows answers as before.
                    #[cfg(target_os = "macos")]
                    {
                        let main = app.clone();
                        if let Err(e) = main.run_on_main_thread(move || responder.respond(response))
                        {
                            log::warn!("media: could not answer on the main thread: {e}");
                        }
                    }
                    #[cfg(not(target_os = "macos"))]
                    responder.respond(response);
                });
            },
        )
        // The login item starts Lexpad with --login, so a start at login
        // opens no window and a start by hand does (§2, states C and F).
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![LOGIN_FLAG]),
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        popup::trigger(app);
                    }
                })
                .build(),
        )
        .setup(move |app| {
            // `--quit` (the taskbar menu's task, jump_list.rs) with no Lexpad
            // running: the single-instance plugin found no copy to hand it to,
            // so there is nothing to quit and nothing is opened.
            if !smoke && jump_list::wants_quit(std::env::args()) {
                std::process::exit(0);
            }
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            // The menu bar (macOS): Playback, Subtitles, and both windows in Window.
            #[cfg(target_os = "macos")]
            if !smoke {
                let menu = app_menu::build(app.handle())?;
                app.set_menu(menu)?;
            }
            app.on_menu_event(|app, event| app_menu::handle(app, event.id().as_ref()));

            // A smoke-test build run with --smoke-test (CI only) keeps its
            // settings in a temporary folder and never touches the
            // credential store, the shortcut or the login items.
            let dir = if smoke {
                std::env::temp_dir().join("lexpad-desktop-smoke-test")
            } else {
                app.path().app_config_dir()?
            };
            let file = SettingsFile::new(&dir);
            let (settings, first_run) = file.load();
            if first_run {
                file.save(&settings)
                    .map_err(Box::<dyn std::error::Error>::from)?;
            }
            let first_run_here = first_run && !smoke;
            let store = session_store(smoke);
            let shortcut = settings.shortcut.clone();
            let start_on_login = settings.start_on_login;
            let media_state = Arc::new(media::MediaState::new(
                (!smoke).then(|| app.path().app_data_dir().ok()).flatten(),
            ));
            media_state.warm_up();
            app.manage(media_state);
            app.manage(screen_awake::ScreenAwake::default());
            app.manage(word_queue::WordQueue::load(
                (!smoke)
                    .then(|| app.path().app_data_dir().ok())
                    .flatten()
                    .map(|d| d.join("pending-words.json")),
            ));
            app.manage(AppState {
                api: api::Api::new(config::API_ORIGIN, store),
                settings: Mutex::new(settings),
                settings_file: file,
                capture: Mutex::new(None),
                notebooks: Mutex::new(Vec::new()),
                connect_cancel: Mutex::new(None),
                scheme_wait: Arc::new(auth::SchemeWait::new(pending_store(smoke))),
                signals: signals::Cache::default(),
            });
            #[cfg(target_os = "macos")]
            {
                use tauri_plugin_deep_link::DeepLinkExt as _;
                let wait = app.state::<AppState>().scheme_wait.clone();
                let handle = app.handle().clone();
                app.deep_link().on_open_url(move |event| {
                    for url in event.urls() {
                        // Never logged in full: the query holds a one-time code.
                        match wait.deliver(url.as_str()) {
                            auth::Delivered::Resume { code, verifier } => {
                                commands::resume_sign_in(handle.clone(), code, verifier);
                            }
                            auth::Delivered::NotAwaited => {
                                log::info!(
                                    "a sign-in callback came with no sign-in waiting for it"
                                );
                                signin_macos::to_other_copy(url.as_str());
                            }
                            auth::Delivered::Answered | auth::Delivered::NotOurs => {}
                        }
                    }
                });
            }

            let handle = app.handle().clone();
            // Whether the server takes the activity headers, asked once in
            // the background; no word ever waits for it.
            handle.state::<AppState>().api.kick_activity();
            if smoke {
                panel::create(&handle)?;
                tray::build(&handle)?;
                #[cfg(feature = "smoke-test")]
                smoke::start(handle);
                return Ok(());
            }
            // The Mac App Store build has no global shortcut: it may not read
            // other apps, so ⌘⇧L is the Services menu's "Add to Lexpad" key
            // (Info.mas.plist NSKeyEquivalent), which hands it the selection.
            if config::MAS {
                let _ = &shortcut;
            } else if let Err(e) = handle.global_shortcut().register(shortcut.as_str()) {
                log::warn!("shortcut {shortcut} not available: {e}");
            }
            panel::create(&handle)?;
            tray::build(&handle)?;
            #[cfg(windows)]
            jump_list::install();
            // The right-click menu's Lexpad everywhere item: in when signed
            // in, with the words for the account, and again after every
            // sign-in or sign-out.
            tauri::async_runtime::spawn(everywhere::sync_tray(handle.clone()));
            {
                let app = handle.clone();
                handle.listen_any("session:changed", move |_| {
                    tauri::async_runtime::spawn(everywhere::sync_tray(app.clone()));
                    // Another account's signals are never this one's.
                    if let Some(state) = app.try_state::<AppState>() {
                        state.signals.clear();
                    }
                    let again = app.clone();
                    tauri::async_runtime::spawn(async move {
                        // Never the permission prompt: nobody asked for it here.
                        notify::apply_reminders(&again, false).await;
                    });
                    notify::wake_planner();
                });
            }
            // Only when the learner turned it on (never on a first run: no
            // "Background Items Added" before they did anything, §6). Applied
            // again each start, so the item carries --login after an update.
            // Only when the learner asked, or to take away a login item an
            // old install left behind (settings::login_item_action).
            if let Some(on) = settings::login_item_action(start_on_login, first_run_here) {
                apply_start_on_login(&handle, on);
            }
            #[cfg(target_os = "macos")]
            services_macos::register(&handle);
            notify::init(&handle);
            notify::start(&handle);
            // Started by a clicked toast (Windows): its place, and no other
            // first window.
            if let Some(click) = notify::click_in_args(&std::env::args().collect::<Vec<_>>()) {
                notify::open_click(&handle, click);
            }
            // Apple's in-app purchase: renewals and unfinished purchases, from
            // the start (the Mac App Store build; nothing elsewhere).
            appstore::start(&handle);
            // Words saved while signed out or offline, sent when signed in.
            commands::flush_words(&handle);

            // Started by "Open with Lexpad" (Windows passes the file here, a
            // Mac may have handed it over before setup): a video straight
            // into the Player, and nothing else (§2, state B); a PDF or a
            // picture into Lexpad's window, the Reader (`open_files`).
            let mut files = media::files_in_args(&std::env::args().collect::<Vec<_>>());
            files.extend(
                EARLY_FILES
                    .lock()
                    .map(|mut f| std::mem::take(&mut *f))
                    .unwrap_or_default(),
            );
            #[cfg_attr(not(feature = "player-dev"), allow(unused_variables))]
            let opened = open_files(&handle, &files);
            // "Lexpad Player" in the Start menu or a pinned Player's taskbar
            // button (Windows) starts Lexpad with --player: the launch table
            // opens the Player tab for it once the app is ready (state G).
            let player_flag = std::env::args().any(|a| a == player_window::PLAYER_FLAG);
            #[cfg(windows)]
            let store_login = msix::started_at_login();
            #[cfg(not(windows))]
            let store_login = false;
            // Every first window is decided once the app is ready
            // (decide_first_window): Lexpad's window on the Player tab or at
            // Home, or nothing, by the launch table.
            #[cfg(not(feature = "player-dev"))]
            let _ = STARTED.set(Started {
                at_login: store_login || std::env::args().any(|a| a == LOGIN_FLAG),
                player_flag,
            });
            #[cfg(feature = "player-dev")]
            {
                let _ = (store_login, player_flag);
                if !opened {
                    player_dev::open(&handle);
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Windows: a minimised Lexpad window or Player still reads "visible" in its page;
            // tell it (window_visible.rs). macOS's WKWebView says so by itself.
            #[cfg(windows)]
            if matches!(event, WindowEvent::Resized(_) | WindowEvent::Focused(_)) {
                window_visible::check(window);
            }
            on_window_event(window, event);
        })
        .invoke_handler(tauri::generate_handler![
            appstore::store_can_make_payments,
            appstore::store_products,
            appstore::store_purchase,
            appstore::store_finish,
            appstore::store_unfinished,
            appstore::store_current_entitlements,
            appstore::store_sync,
            appstore::store_manage_subscriptions,
            appstore::store_app_transaction_id,
            appstore::store_take_transactions,
            commands::state,
            commands::lookup,
            commands::add_word,
            commands::set_notebook,
            commands::connect,
            commands::cancel_connect,
            commands::disconnect,
            commands::hide_popup,
            commands::fit_popup,
            commands::accessibility,
            commands::open_accessibility_settings,
            commands::get_settings,
            commands::set_shortcut,
            commands::set_start_on_login,
            commands::open_settings,
            commands::app_info,
            commands::recent,
            commands::panel_add,
            commands::hide_panel,
            commands::fit_panel,
            commands::open_web,
            commands::phone_used,
            commands::open_everywhere,
            commands::panel_watch,
            commands::video_hint,
            commands::open_player_pick,
            commands::open_report,
            commands::open_plan,
            commands::quit,
            commands::api_fetch,
            commands::main_signed_in,
            commands::main_take_pending,
            commands::main_take_arrival,
            commands::main_take_drop,
            commands::open_in_browser,
            commands::set_open_on_launch,
            commands::set_open_in_browser,
            commands::desktop_settings,
            commands::set_notifications,
            commands::schedule_reminders,
            commands::message_signals,
            commands::review_request,
            commands::player_take_film_missing,
            commands::open_notification_settings,
            commands::latest_release,
            export::save_export,
            export::show_export,
            media::commands::media_engine,
            media::commands::media_pick,
            media::commands::media_take_pending,
            media::commands::media_probe,
            media::commands::media_open,
            media::commands::media_seek,
            media::commands::media_set_audio,
            media::commands::media_close,
            media::commands::media_subtitles,
            media::commands::media_subtitle_load,
            media::commands::media_subtitle_offset,
            media::commands::media_episodes,
            media::commands::media_resume_save,
            media::commands::media_dev_report,
            media::commands::media_dev_bench_files,
            media::commands::media_default_player_status,
            media::commands::media_default_player_request,
            media::commands::media_default_player_restore,
            media::commands::media_recent,
            media::commands::media_recent_remove,
            media::commands::media_recent_clear,
            media::commands::media_relink,
            media::commands::media_set_remember_recent,
            media::commands::media_prefs,
            commands::words_save,
            commands::words_pending,
            commands::words_flush,
            commands::words_discard,
            commands::words_send_one,
            player_window::open_lexpad,
            player_window::open_player,
            player_window::player_account,
            player_window::player_fullscreen,
            player_window::player_mini_open,
            player_window::player_back_to_big,
            player_window::player_mini_close,
            player_window::player_on_top,
            player_window::player_buttons,
            player_window::player_take_play,
            player_window::player_take_film,
            player_window::player_context_menu,
            player_window::player_copy_text,
            player_window::player_home,
            player_window::player_home_note_seen,
            player_window::player_open_clip,
            line_tools::player_open_privacy,
            line_tools::player_speech_access,
            app_menu::player_menu_state,
            app_menu::set_open_at,
            app_menu::open_at,
            app_menu::open_window,
            screen_awake::screen_awake,
            text_read::text_languages,
            text_read::text_read,
            text_read::text_find_page,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Lexpad")
        .run(|app, event| match event {
            // Closing every window keeps the app in the menu bar / tray.
            tauri::RunEvent::ExitRequested { api, code, .. } => {
                if code.is_none() {
                    api.prevent_exit();
                } else if !EXITING.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    // The display may sleep again (the system also lets go as the app ends).
                    if let Some(awake) = app.try_state::<screen_awake::ScreenAwake>() {
                        awake.release_on_exit();
                    }
                    main_window::remember(app);
                    player_window::remember(app);
                    // The Player's page closes first, so the minutes watched
                    // and its other last counts are kept and sent; the app
                    // quits once it has (a second ExitRequested, let through).
                    // A restart (the updater) cannot be held, so it is not.
                    if code != Some(tauri::RESTART_EXIT_CODE)
                        && player_window::close_before_quit(app, code.unwrap_or(0))
                    {
                        api.prevent_exit();
                    }
                }
            }
            // The process ends right after this: a token the server has just
            // replaced is stored first, or the next start is signed out.
            tauri::RunEvent::Exit => {
                if let Some(state) = app.try_state::<AppState>() {
                    let _ = tauri::async_runtime::block_on(async {
                        tokio::time::timeout(EXIT_WAIT, state.api.close()).await
                    });
                }
            }
            // The first window, by the launch table, after the grace for a
            // video the system is still handing over.
            tauri::RunEvent::Ready => decide_first_window(app),
            // A click on the Dock icon (macOS): as a launch, as things stand.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => open_again(app),
            // Finder's "Open with Lexpad" (macOS sends the files as URLs):
            // videos and subtitles to the Player, a PDF or a picture to the Reader.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Opened { urls } => {
                let paths: Vec<_> = urls.iter().filter_map(|u| u.to_file_path().ok()).collect();
                // Before setup there is no engine yet: setup plays them.
                if app.try_state::<AppState>().is_none() {
                    if let Ok(mut early) = EARLY_FILES.lock() {
                        early.extend(paths);
                    }
                    return;
                }
                open_files(app, &paths);
            }
            _ => {}
        });
}
