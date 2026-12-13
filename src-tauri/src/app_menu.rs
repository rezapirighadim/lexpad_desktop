//! Lexpad's two windows and how one reaches the other (spec
//! `uiux/specs/2026-10-25-video-player.md` §24.3; one-window model of 5 Dec
//! 2026, `uiux/2026-12-05-desktop-one-window/round-2/spec.md` §1): ⌘1 /
//! Ctrl+1 is Lexpad, ⌘2 / Ctrl+2 the film window while a film is open, else
//! Lexpad's Player tab; Lexpad opens on its Player tab unless the learner
//! chose Today, which means Home (`launch`); and on macOS the menu bar
//! mirrors the Player's keys in a Playback and a Subtitles menu, greyed while
//! no film is open, and the Window menu lists Lexpad ⌘1 and Film ⌘2 (Film
//! only enabled with a film). Playback carries the Player's line tools too
//! (spec `uiux/2026-11-09-player-line-tools/spec.md` §2.4), whose check
//! marks and Say rows the page keeps true (`player_menu_state`).
//!
//! One Dock tile on macOS, for both windows (decision in
//! `docs/player-dock-icon.md`): a tile of its own would need the Player as a
//! helper app inside Lexpad.app, with its own bundle, signing and IPC.

use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::main_window;
use crate::player_window::{self, Door, Opened};
use crate::settings::{OpenAt, Place};
use crate::state::AppState;

/// Remembers which window was last in front.
pub fn note_focus(app: &AppHandle, label: &str) {
    let place = match label {
        main_window::LABEL => Place::Learn,
        player_window::LABEL => Place::Player,
        _ => return,
    };
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let same = state
        .settings
        .lock()
        .map(|s| s.last_place == place)
        .unwrap_or(true);
    if !same {
        let _ = state.update_settings(|s| s.last_place = place);
    }
}

/// Settings → This computer → "When I open Lexpad". The only writer of
/// `open_at_set`: a value set here is the learner's choice.
#[tauri::command]
pub fn set_open_at(app: AppHandle, open_at: String) -> Result<String, String> {
    let value = OpenAt::parse(&open_at).ok_or("not a place")?;
    app.state::<AppState>()
        .update_settings(|s| choose_open_at(s, value))?;
    Ok(value.as_str().into())
}

/// What the Settings control writes: the place, and that it was chosen.
pub fn choose_open_at(s: &mut crate::settings::Settings, value: OpenAt) {
    s.open_at = value;
    s.open_at_set = true;
}

/// What the learning window's Settings shows for it.
#[tauri::command]
pub fn open_at(app: AppHandle) -> String {
    let at = app
        .try_state::<AppState>()
        .and_then(|s| s.settings.lock().ok().map(|s| s.open_at))
        .unwrap_or_default();
    at.as_str().into()
}

/// A menu command for the Player: the film window brought forward, then
/// told. With no film open, Open Video… (⌘O) shows the core's Open panel
/// (the film window opens only for a chosen film); every other command has
/// no film to act on (its menu is greyed then) and does nothing.
fn to_player(app: &AppHandle, command: &str) {
    if app.get_webview_window(player_window::LABEL).is_none() {
        if command == "open" {
            player_window::pick_in_core(app, Some(Door::Menu));
        }
        return;
    }
    player_window::open(app, Opened::App, Some(Door::Menu));
    let _ = app.emit_to(player_window::LABEL, "player:menu", command);
}

/// The menu's ids, and the Player command each sends.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const PLAYER_ITEMS: &[(&str, &str, &str, Option<&str>)] = &[
    // id, title, Player command, accelerator (⌘ ones only: a bare key in a
    // menu would be taken from every text field)
    ("m.open", "Open Video…", "open", Some("CmdOrCtrl+O")),
    ("m.play", "Play or Pause", "playPause", None),
    ("m.back", "Back 5 Seconds", "back5", None),
    ("m.forward", "Forward 5 Seconds", "forward5", None),
    ("m.replay", "Replay the Line", "replayLine", None),
    // The line tools (spec §2.4). No ⌥ accelerators either: in a menu of the
    // whole app ⌥T and ⌥S would take "†" and "ß" from every text field in
    // Lexpad's window; the Player's page answers those keys itself.
    (TYPE_LINE, "Type What You Hear", "typeLine", None),
    (TYPE_EVERY, "Type Every Line", "typeEvery", None),
    // Shadowing (owner, 12 Dec 2026: the name of the mode everywhere; the web app's
    // context menu says "Shadowing" and its keys "Shadow every line").
    (SAY_LINE, "Shadowing", "sayLine", None),
    (SAY_EVERY, "Shadow Every Line", "sayEvery", None),
    ("m.slower", "Slower", "slower", None),
    ("m.faster", "Faster", "faster", None),
    ("m.normal", "Normal Speed", "normalSpeed", None),
    ("m.next", "Next Episode", "nextEpisode", None),
    ("m.previous", "Previous Episode", "previousEpisode", None),
    ("m.mini", "Mini Player", "mini", None),
    ("m.subs", "Show or Hide Subtitles", "toggleSubtitles", None),
    ("m.sub1", "Subtitle 1", "toggleTrack1", None),
    ("m.sub2", "Subtitle 2", "toggleTrack2", None),
    ("m.sub3", "Subtitle 3", "toggleTrack3", None),
    ("m.panel", "Subtitles Panel", "subtitlesPanel", None),
    (
        "m.earlier",
        "Subtitles 0.1 s Earlier",
        "timingEarlier",
        None,
    ),
    ("m.later", "Subtitles 0.1 s Later", "timingLater", None),
    ("m.heard", "I Just Heard This Line…", "heard", None),
    ("m.transcript", "Transcript", "transcript", None),
    ("m.shortcuts", "Keyboard Shortcuts", "shortcuts", None),
];

/// Window → Film ⌘2: the film window, only while a film is open.
const FILM: &str = "m.player";

/// What the menu bar offers for the film, by whether one is open: Playback,
/// Subtitles and Window → Film act on the film window, so they are greyed
/// without it. File → Open Video… (⌘O) stays: it opens one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct FilmMenus {
    pub playback: bool,
    pub subtitles: bool,
    pub film: bool,
    pub open_video: bool,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn film_menus(film_open: bool) -> FilmMenus {
    FilmMenus {
        playback: film_open,
        subtitles: film_open,
        film: film_open,
        open_video: true,
    }
}

/// The menu bar's film items, kept to grey them later (macOS).
#[cfg(target_os = "macos")]
pub struct FilmMenu {
    playback: tauri::menu::Submenu<tauri::Wry>,
    subtitles: tauri::menu::Submenu<tauri::Wry>,
    film: tauri::menu::MenuItem<tauri::Wry>,
}

/// The film window opened (`true`) or closed: Playback, Subtitles and
/// Window → Film follow (`film_menus`). Windows has no menu bar.
pub fn film_state(app: &AppHandle, film_open: bool) {
    #[cfg(target_os = "macos")]
    if let Some(menu) = app.try_state::<FilmMenu>() {
        let want = film_menus(film_open);
        let out = menu
            .playback
            .set_enabled(want.playback)
            .and_then(|_| menu.subtitles.set_enabled(want.subtitles))
            .and_then(|_| menu.film.set_enabled(want.film));
        if let Err(e) = out {
            log::warn!("could not update the film menus: {e}");
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, film_open);
}

/// The line tools' menu ids (spec §2.4).
const TYPE_LINE: &str = "m.typeLine";
const TYPE_EVERY: &str = "m.typeEvery";
const SAY_LINE: &str = "m.sayLine";
const SAY_EVERY: &str = "m.sayEvery";

/// Whether the Player's page offers Shadowing (once Say it back) where it is now (spec §8:
/// not where the speech service is missing, for example). Hidden until the
/// page says otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SayRows {
    Shown,
    #[default]
    Hidden,
}

/// What the Playback menu's line tools show: the two check marks and whether
/// the Say rows are there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct LineTools {
    pub type_every: bool,
    pub say_every: bool,
    pub say: SayRows,
}

impl LineTools {
    /// Shadow Every Line is never shown checked while its row is away.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn say_every_checked(self) -> bool {
        self.say_every && self.say == SayRows::Shown
    }
}

/// The Playback menu's line-tool items, kept to change them later (macOS).
#[cfg(target_os = "macos")]
pub struct LineToolsMenu {
    playback: tauri::menu::Submenu<tauri::Wry>,
    type_every: tauri::menu::CheckMenuItem<tauri::Wry>,
    say_line: tauri::menu::MenuItem<tauri::Wry>,
    say_every: tauri::menu::CheckMenuItem<tauri::Wry>,
    /// What the menu shows now.
    now: std::sync::Mutex<LineTools>,
}

#[cfg(target_os = "macos")]
impl LineToolsMenu {
    fn apply(&self, want: LineTools) -> Result<(), String> {
        let mut now = self.now.lock().map_err(|_| "lock")?;
        let e = |e: tauri::Error| e.to_string();
        if want.say != now.say {
            match want.say {
                SayRows::Shown => {
                    // Right after Type Every Line, wherever that is now.
                    let at = self
                        .playback
                        .items()
                        .map_err(e)?
                        .iter()
                        .position(|i| i.id().as_ref() == TYPE_EVERY)
                        .ok_or("no Type Every Line in Playback")?
                        + 1;
                    self.playback
                        .insert_items(&[&self.say_line, &self.say_every], at)
                        .map_err(e)?;
                }
                SayRows::Hidden => {
                    self.playback.remove(&self.say_line).map_err(e)?;
                    self.playback.remove(&self.say_every).map_err(e)?;
                }
            }
        }
        self.type_every.set_checked(want.type_every).map_err(e)?;
        self.say_every
            .set_checked(want.say_every_checked())
            .map_err(e)?;
        *now = want;
        Ok(())
    }

    /// The marks back as the page last said: muda flips a check item's mark on
    /// a click, but the page may refuse the switch (Free, no subtitles, a
    /// translation, the mini player, the language question). When it accepts,
    /// it sends `player_menu_state` again and the marks follow.
    fn restore_marks(&self) -> Result<(), String> {
        let now = *self.now.lock().map_err(|_| "lock")?;
        let e = |e: tauri::Error| e.to_string();
        let (type_every, say_every) = marks_of(now);
        self.type_every.set_checked(type_every).map_err(e)?;
        self.say_every.set_checked(say_every).map_err(e)
    }
}

/// The two check marks the menu shows for a state.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn marks_of(state: LineTools) -> (bool, bool) {
    (state.type_every, state.say_every_checked())
}

/// Whether a Playback item is one of the two check items, whose mark the page decides.
fn is_line_check(id: &str) -> bool {
    id == TYPE_EVERY || id == SAY_EVERY
}

/// After a click on Type Every Line or Shadow Every Line: the marks as the page last said.
fn restore_line_marks(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    if let Some(menu) = app.try_state::<LineToolsMenu>() {
        if let Err(e) = menu.restore_marks() {
            log::warn!("could not restore the Playback menu's marks: {e}");
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// The Player's page tells the menu bar what its line tools are now
/// (`invoke('player_menu_state', { typeEvery, sayEvery, say })`, `say` being
/// "shown" or "hidden"), whenever one of them changes. Windows has no menu
/// bar, so there it does nothing.
#[tauri::command]
pub fn player_menu_state(
    app: AppHandle,
    type_every: bool,
    say_every: bool,
    say: SayRows,
) -> Result<(), String> {
    set_line_tools(
        &app,
        LineTools {
            type_every,
            say_every,
            say,
        },
    )
}

/// Back to the first state when the Player closes: checks off, Say rows
/// away, and the film's menus greyed.
pub fn player_closed(app: &AppHandle) {
    if let Err(e) = set_line_tools(app, LineTools::default()) {
        log::warn!("could not reset the Playback menu: {e}");
    }
    film_state(app, false);
}

fn set_line_tools(app: &AppHandle, want: LineTools) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if let Some(menu) = app.try_state::<LineToolsMenu>() {
        return menu.apply(want);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, want);
    Ok(())
}

/// The Player's right-click menu tags its items' ids with this, followed by
/// the Player command the item sends (`player_window::player_context_menu`).
pub const CONTEXT_PREFIX: &str = "ctx:";

/// Whether the Player's window is the one in front.
fn player_in_front(app: &AppHandle) -> bool {
    app.get_webview_window(player_window::LABEL)
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false)
}

/// How the menu's "Lexpad" (⌘1) reaches the learning window.
#[derive(Debug, PartialEq, Eq)]
enum LexpadRoute {
    /// The Player's page opens it (`player:menu` "lexpad"): it pauses the film and names the door.
    PlayerDoor,
    /// Straight to the learning window.
    Direct,
}

fn lexpad_route(player_in_front: bool) -> LexpadRoute {
    if player_in_front {
        LexpadRoute::PlayerDoor
    } else {
        LexpadRoute::Direct
    }
}

/// Handles the app menu's own items (ids starting "m.") and the Player's
/// right-click menu ("ctx:"); everything else (the tray's menu) is left to
/// its own handler.
pub fn handle(app: &AppHandle, id: &str) {
    if let Some(command) = id
        .strip_prefix(CONTEXT_PREFIX)
        .and_then(player_window::context_command)
    {
        let _ = app.emit_to(player_window::LABEL, "player:menu", command);
        return;
    }
    match id {
        "m.lexpad" => {
            // ⌘1 with the Player in front goes through the Player's own door, so a playing film
            // pauses first and Lexpad hears where it came from (uiux 2026-11-16 §4, review r1 M2):
            // the menu's accelerator answers before the page's key handler would.
            match lexpad_route(player_in_front(app)) {
                LexpadRoute::PlayerDoor => {
                    let _ = app.emit_to(player_window::LABEL, "player:menu", "lexpad");
                }
                LexpadRoute::Direct => main_window::open(app, None),
            }
        }
        // ⌘2: the film window when a film is open, else Lexpad's Player tab
        // (the item is greyed then; the page's own ⌘2 asks `open_window`).
        FILM => open_film_or_tab(app),
        "m.settings" => {
            if player_in_front(app) {
                let _ = app.emit_to(player_window::LABEL, "player:menu", "settings");
            } else {
                crate::open_desktop_settings(app);
            }
        }
        _ => {
            if let Some((_, _, command, _)) = PLAYER_ITEMS.iter().find(|(i, ..)| *i == id) {
                to_player(app, command);
                if is_line_check(id) {
                    restore_line_marks(app);
                }
            }
        }
    }
}

/// ⌘2 / Ctrl+2: the film window forward, or Lexpad's Player tab with no film.
fn open_film_or_tab(app: &AppHandle) {
    let _ = player_window::open_through(app, false, None, Some(Door::Menu));
}

/// The CC BY 3.0 credit for the bundled film (the one-minute clip and the
/// Player tab's demo), in About.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const FILM_CREDIT: &str = "Tears of Steel (CC BY 3.0), Blender Foundation | mango.blender.org.";

/// The macOS menu bar: Lexpad, File (Open Video… ⌘O), Edit (so text fields
/// copy and paste), Playback, Subtitles and Window (Lexpad ⌘1, Film ⌘2).
/// Playback, Subtitles and Film start greyed: no film is open yet.
#[cfg(target_os = "macos")]
pub fn build(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{AboutMetadata, CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
    let item =
        |id: &str, title: &str, accel: Option<&str>| MenuItem::with_id(app, id, title, true, accel);
    // An item's title and accelerator from PLAYER_ITEMS.
    fn entry(id: &str) -> (&str, Option<&str>) {
        PLAYER_ITEMS
            .iter()
            .find(|(i, ..)| *i == id)
            .map(|(_, title, _, accel)| (*title, *accel))
            .unwrap_or((id, None))
    }
    let player_item = |id: &str| -> tauri::Result<MenuItem<tauri::Wry>> {
        let (title, accel) = entry(id);
        item(id, title, accel)
    };
    let player_check = |id: &str| -> tauri::Result<CheckMenuItem<tauri::Wry>> {
        let (title, accel) = entry(id);
        CheckMenuItem::with_id(app, id, title, true, false, accel)
    };
    // The line tools: the Say rows are made now but join Playback only when
    // the page offers Shadowing (LineToolsMenu::apply).
    let type_every = player_check(TYPE_EVERY)?;
    let say_line = player_item(SAY_LINE)?;
    let say_every = player_check(SAY_EVERY)?;
    let lexpad = Submenu::with_items(
        app,
        "Lexpad",
        true,
        &[
            &PredefinedMenuItem::about(
                app,
                Some("About Lexpad"),
                Some(AboutMetadata {
                    // The bundled clip and the demo: CC BY 3.0 asks for the credit.
                    credits: Some(FILM_CREDIT.into()),
                    ..AboutMetadata::default()
                }),
            )?,
            &PredefinedMenuItem::separator(app)?,
            &item("m.settings", "Settings…", Some("CmdOrCtrl+,"))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, Some("Hide Lexpad"))?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::quit(app, Some("Quit Lexpad"))?,
        ],
    )?;
    let file = Submenu::with_items(app, "File", true, &[&player_item("m.open")?])?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let start = film_menus(false);
    let playback = Submenu::with_items(
        app,
        "Playback",
        start.playback,
        &[
            &player_item("m.play")?,
            &player_item("m.back")?,
            &player_item("m.forward")?,
            &player_item("m.replay")?,
            &player_item(TYPE_LINE)?,
            &type_every,
            &PredefinedMenuItem::separator(app)?,
            &player_item("m.slower")?,
            &player_item("m.faster")?,
            &player_item("m.normal")?,
            &PredefinedMenuItem::separator(app)?,
            &player_item("m.next")?,
            &player_item("m.previous")?,
            &PredefinedMenuItem::separator(app)?,
            &player_item("m.mini")?,
            &player_item("m.shortcuts")?,
        ],
    )?;
    let subtitles = Submenu::with_items(
        app,
        "Subtitles",
        start.subtitles,
        &[
            &player_item("m.subs")?,
            &player_item("m.sub1")?,
            &player_item("m.sub2")?,
            &player_item("m.sub3")?,
            &PredefinedMenuItem::separator(app)?,
            &player_item("m.earlier")?,
            &player_item("m.later")?,
            &player_item("m.heard")?,
            &PredefinedMenuItem::separator(app)?,
            &player_item("m.panel")?,
            &player_item("m.transcript")?,
        ],
    )?;
    let film = MenuItem::with_id(app, FILM, "Film", start.film, Some("CmdOrCtrl+2"))?;
    let window = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::fullscreen(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &item("m.lexpad", "Lexpad", Some("CmdOrCtrl+1"))?,
            &film,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, None)?,
        ],
    )?;
    let menu = Menu::with_items(
        app,
        &[&lexpad, &file, &edit, &playback, &subtitles, &window],
    )?;
    app.manage(FilmMenu {
        playback: playback.clone(),
        subtitles,
        film,
    });
    app.manage(LineToolsMenu {
        playback,
        type_every,
        say_line,
        say_every,
        now: std::sync::Mutex::new(LineTools::default()),
    });
    Ok(menu)
}

/// Windows has no menu bar: Ctrl+1 and Ctrl+2 are answered by each window's
/// page, which asks for the other window through these.
#[tauri::command]
pub fn open_window(app: AppHandle, which: String) -> Result<(), String> {
    match which.as_str() {
        "lexpad" => main_window::open(&app, None),
        "player" => open_film_or_tab(&app),
        _ => return Err("not a window".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_control_marks_its_value_as_chosen() {
        let mut s = crate::settings::Settings::default();
        assert!(!s.open_at_set);
        choose_open_at(&mut s, OpenAt::Today);
        assert_eq!(s.open_at, OpenAt::Today);
        assert!(s.open_at_set);
        // Choosing the default is a choice too: a later default keeps away.
        choose_open_at(&mut s, OpenAt::Player);
        assert_eq!(s.open_at, OpenAt::Player);
        assert!(s.open_at_set);
    }

    #[test]
    fn lexpad_from_the_player_goes_through_its_door() {
        // Review r1 M2: ⌘1 with the Player in front pauses the film and says where it came from.
        assert_eq!(lexpad_route(true), LexpadRoute::PlayerDoor);
        assert_eq!(lexpad_route(false), LexpadRoute::Direct);
    }

    #[test]
    fn every_menu_command_is_one_the_player_knows() {
        // The Player's command names (front: features/player/model/keys.ts).
        let known = [
            "open",
            "playPause",
            "back5",
            "forward5",
            "replayLine",
            "slower",
            "faster",
            "normalSpeed",
            "nextEpisode",
            "previousEpisode",
            "mini",
            "toggleSubtitles",
            "toggleTrack1",
            "toggleTrack2",
            "toggleTrack3",
            "subtitlesPanel",
            "timingEarlier",
            "timingLater",
            "heard",
            "transcript",
            "shortcuts",
            "typeLine",
            "typeEvery",
            "sayLine",
            "sayEvery",
        ];
        for (id, _, command, accel) in PLAYER_ITEMS {
            assert!(id.starts_with("m."));
            assert!(known.contains(command), "{command}");
            // Only modified keys in the menu: a bare key would be taken from text fields.
            assert!(accel.is_none_or(|a| a.contains("Cmd")), "{id}");
        }
    }

    #[test]
    fn the_film_menus_are_greyed_without_a_film() {
        let none = film_menus(false);
        assert!(!none.playback && !none.subtitles && !none.film);
        // ⌘O still opens a film.
        assert!(none.open_video);
        let open = film_menus(true);
        assert!(open.playback && open.subtitles && open.film && open.open_video);
    }

    #[test]
    fn the_window_menu_has_lexpad_and_film_and_no_home() {
        // "Home ⇧⌘H" (Player home) is gone with the film window's home.
        assert!(PLAYER_ITEMS
            .iter()
            .all(|(id, _, command, accel)| *id != "m.home"
                && *command != "home"
                && *accel != Some("CmdOrCtrl+Shift+H")));
        assert_eq!(FILM, "m.player");
        // The menu's ids never collide with a Player command's.
        assert!(PLAYER_ITEMS.iter().all(|(id, ..)| *id != FILM));
    }

    #[test]
    fn the_about_credit_names_the_film_and_never_player_home() {
        assert!(FILM_CREDIT.contains("Tears of Steel"));
        assert!(FILM_CREDIT.contains("CC BY 3.0"));
        assert!(FILM_CREDIT.contains("mango.blender.org"));
        assert!(!FILM_CREDIT.contains("Player home"));
    }

    /// The line tools (spec `uiux/2026-11-09-player-line-tools/spec.md`
    /// §2.4): right after Replay the Line, each sending its Player command,
    /// with no accelerator at all (⌥T and ⌥S would take "†" and "ß" from
    /// every text field).
    #[test]
    fn the_line_tools_follow_replay_with_no_accelerator() {
        let want = [
            ("m.typeLine", "Type What You Hear", "typeLine"),
            ("m.typeEvery", "Type Every Line", "typeEvery"),
            ("m.sayLine", "Shadowing", "sayLine"),
            ("m.sayEvery", "Shadow Every Line", "sayEvery"),
        ];
        let replay = PLAYER_ITEMS
            .iter()
            .position(|(id, ..)| *id == "m.replay")
            .unwrap();
        for (n, (id, title, command)) in want.into_iter().enumerate() {
            let (i, t, c, accel) = PLAYER_ITEMS[replay + 1 + n];
            assert_eq!((i, t, c), (id, title, command));
            assert_eq!(accel, None, "{id}");
        }
        // The two "every line" modes are the check items, the two Say rows
        // the ones that come and go (LineToolsMenu).
        assert_eq!((TYPE_EVERY, SAY_EVERY), ("m.typeEvery", "m.sayEvery"));
        assert_eq!((SAY_LINE, SAY_EVERY), ("m.sayLine", "m.sayEvery"));
    }

    #[test]
    fn a_click_on_a_line_check_puts_the_marks_back_as_the_page_said() {
        assert!(is_line_check(TYPE_EVERY));
        assert!(is_line_check(SAY_EVERY));
        assert!(!is_line_check(SAY_LINE));
        assert!(!is_line_check("m.replay"));
        // The marks follow the last state the page sent, never muda's own flip.
        let free = LineTools {
            type_every: false,
            say_every: false,
            say: SayRows::Shown,
        };
        assert_eq!(marks_of(free), (false, false));
        let typing = LineTools {
            type_every: true,
            say_every: false,
            say: SayRows::Shown,
        };
        assert_eq!(marks_of(typing), (true, false));
        let hidden = LineTools {
            type_every: false,
            say_every: true,
            say: SayRows::Hidden,
        };
        assert_eq!(marks_of(hidden), (false, false));
    }

    #[test]
    fn the_page_names_the_say_rows_shown_or_hidden() {
        let parse = |s: &str| serde_json::from_str::<SayRows>(s);
        assert_eq!(parse("\"shown\"").unwrap(), SayRows::Shown);
        assert_eq!(parse("\"hidden\"").unwrap(), SayRows::Hidden);
        assert!(parse("\"locked\"").is_err());
        assert!(parse("\"Shown\"").is_err());
        // Before the page says anything: no check marks, no Say rows.
        let first = LineTools::default();
        assert_eq!(first.say, SayRows::Hidden);
        assert!(!first.type_every && !first.say_every);
        // Shadow Every Line is not left checked on a row that is away.
        let away = LineTools {
            type_every: true,
            say_every: true,
            say: SayRows::Hidden,
        };
        assert!(!away.say_every_checked());
        assert!(LineTools {
            say: SayRows::Shown,
            ..away
        }
        .say_every_checked());
    }
}
