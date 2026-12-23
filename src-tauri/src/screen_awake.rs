//! Keeps the display on while a podcast or a film plays in one of Lexpad's windows (uiux
//! 2026-12-02-desktop-and-sidebar §4d, owner-approved 2 Dec 2026). The web layer's keep-awake
//! (lexpad_front `lib/keepAwake.ts`) asks for it with `screen_awake(true)` while its screen needs the
//! display and `screen_awake(false)` when it no longer does (a pause, another view, a hidden window);
//! the Screen Wake Lock it used before cannot be counted on in the macOS web view.
//!
//! - macOS: an IOKit power assertion of type `PreventUserIdleDisplaySleep`, released with
//!   `IOPMAssertionRelease`.
//! - Windows: `SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED)` on one thread of our
//!   own, which keeps the state until it is told to let go (the state belongs to the thread that set
//!   it, so a command's pool thread cannot hold it).
//!
//! Each window has its own say: the display stays on while any of them needs it, so a paused podcast
//! in Lexpad's window never lets go for a film in the Player, and a window that is gone lets go of
//! its own (`closed`). Asking twice holds once; letting go twice is nothing. Quitting lets go (`release_on_exit`), and the
//! system drops both on exit anyway.

use std::collections::BTreeSet;
use std::sync::Mutex;

/// The system's hold on the display: taking it gives a token, giving the token back releases it.
pub trait Display: Send {
    type Token: Send;
    fn take(&mut self) -> Option<Self::Token>;
    fn give(&mut self, token: Self::Token);
}

/// One hold at most, whatever the page asks how often.
pub struct Holder<D: Display> {
    display: D,
    held: Option<D::Token>,
    /// The windows that need the display on now, by label.
    wanted: BTreeSet<String>,
}

impl<D: Display> Holder<D> {
    pub fn new(display: D) -> Self {
        Self {
            display,
            held: None,
            wanted: BTreeSet::new(),
        }
    }

    /// `on`: `window` needs the display awake; off: it no longer does. Returns whether it is held now.
    pub fn set(&mut self, window: &str, on: bool) -> bool {
        if on {
            self.wanted.insert(window.to_owned());
        } else {
            self.wanted.remove(window);
        }
        self.apply()
    }

    /// Lets go for every window.
    pub fn clear(&mut self) {
        self.wanted.clear();
        self.apply();
    }

    /// Takes the hold once while any window needs it, and gives it back after the last.
    fn apply(&mut self) -> bool {
        match (!self.wanted.is_empty(), self.held.is_some()) {
            (true, false) => self.held = self.display.take(),
            (false, true) => {
                if let Some(token) = self.held.take() {
                    self.display.give(token);
                }
            }
            _ => {}
        }
        self.held.is_some()
    }
}

#[cfg(target_os = "macos")]
mod system {
    use core_foundation::base::TCFType;
    use core_foundation::string::{CFString, CFStringRef};

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPMAssertionCreateWithName(
            assertion_type: CFStringRef,
            level: u32,
            name: CFStringRef,
            id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    /// `kIOPMAssertionLevelOn`.
    const LEVEL_ON: u32 = 255;

    pub struct Display;

    impl super::Display for Display {
        type Token = u32;
        fn take(&mut self) -> Option<u32> {
            let kind = CFString::from_static_string("PreventUserIdleDisplaySleep");
            let name = CFString::from_static_string("Lexpad is playing");
            let mut id = 0u32;
            // SAFETY: both strings live through the call; `id` is a valid out pointer.
            let status = unsafe {
                IOPMAssertionCreateWithName(
                    kind.as_concrete_TypeRef(),
                    LEVEL_ON,
                    name.as_concrete_TypeRef(),
                    &mut id,
                )
            };
            (status == 0).then_some(id)
        }
        fn give(&mut self, id: u32) {
            // SAFETY: `id` came from IOPMAssertionCreateWithName and is released once.
            unsafe {
                IOPMAssertionRelease(id);
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::sync::mpsc::{channel, Sender};
    use windows::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED,
    };

    /// The thread that holds the state: `true` holds the display on, `false` lets go.
    #[derive(Default)]
    pub struct Display {
        tx: Option<Sender<bool>>,
    }

    impl Display {
        fn thread(&mut self) -> Option<&Sender<bool>> {
            if self.tx.is_none() {
                let (tx, rx) = channel::<bool>();
                std::thread::Builder::new()
                    .name("screen-awake".into())
                    .spawn(move || {
                        for on in rx {
                            let flags = if on {
                                ES_CONTINUOUS | ES_DISPLAY_REQUIRED
                            } else {
                                ES_CONTINUOUS
                            };
                            // SAFETY: plain flags; the state belongs to this thread.
                            unsafe {
                                SetThreadExecutionState(flags);
                            }
                        }
                    })
                    .ok()?;
                self.tx = Some(tx);
            }
            self.tx.as_ref()
        }
    }

    impl super::Display for Display {
        type Token = ();
        fn take(&mut self) -> Option<()> {
            self.thread()?.send(true).ok()
        }
        fn give(&mut self, _: ()) {
            if let Some(tx) = self.thread() {
                let _ = tx.send(false);
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    /// Elsewhere (Linux CI) there is nothing to hold.
    pub struct Display;

    impl super::Display for Display {
        type Token = ();
        fn take(&mut self) -> Option<()> {
            None
        }
        fn give(&mut self, _: ()) {}
    }
}

fn system_display() -> system::Display {
    #[cfg(windows)]
    {
        system::Display::default()
    }
    #[cfg(not(windows))]
    {
        system::Display
    }
}

/// The app's one holder, kept in Tauri's state.
pub struct ScreenAwake(Mutex<Holder<system::Display>>);

impl Default for ScreenAwake {
    fn default() -> Self {
        Self(Mutex::new(Holder::new(system_display())))
    }
}

impl ScreenAwake {
    /// Lets go as the app quits.
    pub fn release_on_exit(&self) {
        if let Ok(mut holder) = self.0.lock() {
            holder.clear();
        }
    }

    /// A closed window can no longer say it is done.
    pub fn closed(&self, window: &str) {
        if let Ok(mut holder) = self.0.lock() {
            holder.set(window, false);
        }
    }
}

/// `screen_awake(on)` from a window: the display stays on while `on`; answers whether it is held.
#[tauri::command]
pub fn screen_awake(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, ScreenAwake>,
    on: bool,
) -> bool {
    state
        .0
        .lock()
        .map(|mut holder| holder.set(window.label(), on))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        taken: u32,
        given: u32,
        refuse: bool,
    }

    impl Display for Fake {
        type Token = u32;
        fn take(&mut self) -> Option<u32> {
            if self.refuse {
                return None;
            }
            self.taken += 1;
            Some(self.taken)
        }
        fn give(&mut self, _: u32) {
            self.given += 1;
        }
    }

    #[test]
    fn asking_twice_holds_once_and_letting_go_twice_is_nothing() {
        let mut h = Holder::new(Fake::default());
        assert!(h.set("main", true));
        assert!(h.set("main", true));
        assert_eq!(h.display.taken, 1);
        assert!(!h.set("main", false));
        assert!(!h.set("main", false));
        assert_eq!(h.display.given, 1);
        assert!(h.set("main", true));
        assert_eq!(h.display.taken, 2);
    }

    #[test]
    fn a_refused_hold_says_so_and_asks_again_next_time() {
        let mut h = Holder::new(Fake {
            refuse: true,
            ..Fake::default()
        });
        assert!(!h.set("main", true));
        h.display.refuse = false;
        assert!(h.set("main", true));
        assert!(!h.set("main", false));
        assert_eq!(h.display.given, 1);
    }

    #[test]
    fn one_window_letting_go_leaves_the_others_hold() {
        let mut h = Holder::new(Fake::default());
        assert!(h.set("main", true));
        assert!(h.set("player", true));
        assert_eq!(h.display.taken, 1);
        assert!(h.set("main", false), "the film still plays");
        assert_eq!(h.display.given, 0);
        assert!(!h.set("player", false));
        assert_eq!(h.display.given, 1);
        h.set("main", true);
        h.set("player", true);
        h.clear();
        assert_eq!(h.display.given, 2);
    }
}
