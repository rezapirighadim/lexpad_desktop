//! Whether Lexpad's window and the Player are on screen, for the pages that
//! count time only while they are (Podcasts' live text allowance, uiux
//! 2026-11-29-desktop-next §3.3: "minutes count only while the window is
//! visible and not minimised").
//!
//! What each webview already tells its page (checked 29 Nov 2026):
//! - **macOS (WKWebView)**: `document.visibilityState` follows the window:
//!   `hidden` when it is minimised, hidden (⌘H, `orderOut`), on another Space or
//!   fully covered (WebKit follows the window's occlusion state; a probe with a
//!   window ordered in off screen read `hidden`). The core adds nothing there.
//! - **Windows (WebView2)**: the webview is told it is hidden only when its
//!   controller is (`IsVisible`), and Tauri/wry never does that on a minimise,
//!   so the page may keep reading `visible` while the window sits in the
//!   taskbar. The core sends [`EVENT`] with `{visible}` to that window when it
//!   is minimised and when it comes back. Being covered by another window is
//!   not reported (Tauri has no occlusion event on Windows).
//!
//! The page counts only while `document.visibilityState === 'visible'` and the
//! last [`EVENT`] (if any) said `visible: true`.

// The sending half runs on Windows only; the rest is shared and tested everywhere.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::HashMap;
use std::sync::Mutex;

/// The event a window hears about itself: `{ "visible": bool }`.
pub const EVENT: &str = "lexpad:window-visible";

/// What the page is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Visible {
    pub visible: bool,
}

/// The last state each window was told, so a page hears only changes. A
/// window never told anything is taken as visible (it is shown when made).
#[derive(Debug, Default)]
pub struct Tracker {
    told: HashMap<String, bool>,
}

impl Tracker {
    /// The window `label` is now `visible` (shown and not minimised): what to
    /// send it, if that is news.
    pub fn note(&mut self, label: &str, visible: bool) -> Option<Visible> {
        let before = self.told.get(label).copied().unwrap_or(true);
        self.told.insert(label.to_owned(), visible);
        (before != visible).then_some(Visible { visible })
    }

    /// The window is gone; a new one with the same label starts visible.
    pub fn forget(&mut self, label: &str) {
        self.told.remove(label);
    }
}

static TOLD: Mutex<Option<Tracker>> = Mutex::new(None);

fn with_tracker<T>(f: impl FnOnce(&mut Tracker) -> T) -> Option<T> {
    let mut guard = TOLD.lock().ok()?;
    Some(f(guard.get_or_insert_with(Tracker::default)))
}

/// The windows whose pages hear it: Lexpad's window and the Player.
pub fn is_watched(label: &str) -> bool {
    label == crate::main_window::LABEL || label == crate::player_window::LABEL
}

/// Reads the window's state after one of its events and tells its page if it
/// changed (Windows only; see the module's note for macOS).
#[cfg(windows)]
pub fn check(window: &tauri::Window) {
    use tauri::Emitter as _;
    if !is_watched(window.label()) {
        return;
    }
    let shown = window.is_visible().unwrap_or(true);
    let minimised = window.is_minimized().unwrap_or(false);
    if let Some(news) = with_tracker(|t| t.note(window.label(), shown && !minimised)).flatten() {
        let _ = window.emit_to(window.label(), EVENT, news);
    }
}

/// A watched window was destroyed.
pub fn destroyed(label: &str) {
    with_tracker(|t| t.forget(label));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_hears_only_changes_and_starts_visible() {
        let mut t = Tracker::default();
        // Shown when made: nothing to say.
        assert_eq!(t.note("main", true), None);
        // Minimised: hidden, once.
        assert_eq!(t.note("main", false), Some(Visible { visible: false }));
        assert_eq!(t.note("main", false), None);
        // Restored.
        assert_eq!(t.note("main", true), Some(Visible { visible: true }));
        // Each window on its own.
        assert_eq!(t.note("player", false), Some(Visible { visible: false }));
        assert_eq!(t.note("main", true), None);
        // A window made again with the same label starts visible.
        t.forget("player");
        assert_eq!(t.note("player", true), None);
    }

    #[test]
    fn the_payload_is_one_boolean() {
        assert_eq!(
            serde_json::to_value(Visible { visible: false }).unwrap(),
            serde_json::json!({ "visible": false })
        );
        assert_eq!(EVENT, "lexpad:window-visible");
    }

    #[test]
    fn only_the_two_app_windows_are_watched() {
        assert!(is_watched("main"));
        assert!(is_watched("player"));
        for other in ["popup", "panel", "settings", ""] {
            assert!(!is_watched(other), "{other}");
        }
    }
}
