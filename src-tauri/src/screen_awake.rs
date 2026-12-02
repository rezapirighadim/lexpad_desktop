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
//! Asking twice holds once; letting go twice is nothing. Quitting lets go (`release_on_exit`), and the
//! system drops both on exit anyway.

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
}

impl<D: Display> Holder<D> {
    pub fn new(display: D) -> Self {
        Self {
            display,
            held: None,
        }
    }

    /// `on`: hold the display awake (once); off: let go. Returns whether it is held now.
    pub fn set(&mut self, on: bool) -> bool {
        match (on, self.held.is_some()) {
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

    impl Default for Display {
        fn default() -> Self {
            Self { tx: None }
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
            holder.set(false);
        }
    }
}

/// `screen_awake(on)` from a window: the display stays on while `on`; answers whether it is held.
#[tauri::command]
pub fn screen_awake(state: tauri::State<'_, ScreenAwake>, on: bool) -> bool {
    state
        .0
        .lock()
        .map(|mut holder| holder.set(on))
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
        assert!(h.set(true));
        assert!(h.set(true));
        assert_eq!(h.display.taken, 1);
        assert!(!h.set(false));
        assert!(!h.set(false));
        assert_eq!(h.display.given, 1);
        assert!(h.set(true));
        assert_eq!(h.display.taken, 2);
    }

    #[test]
    fn a_refused_hold_says_so_and_asks_again_next_time() {
        let mut h = Holder::new(Fake {
            refuse: true,
            ..Fake::default()
        });
        assert!(!h.set(true));
        h.display.refuse = false;
        assert!(h.set(true));
        assert!(!h.set(false));
        assert_eq!(h.display.given, 1);
    }
}
