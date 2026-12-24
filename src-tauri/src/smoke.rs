//! The placement smoke test CI runs on macOS and Windows. Compiled only with
//! `--features smoke-test`, which no shipped build has.
//!
//! `lexpad-desktop --smoke-test` starts the app's real windows and tray, but
//! with no saved session (nothing is read from or written to the credential
//! store, nothing goes over the network), no shortcut, no login item and its
//! settings in a temporary folder. It opens the popup at points all over
//! every monitor (corners, edges, the menu bar or taskbar itself, the
//! middle), makes it grow past the work area as a card with meanings does,
//! opens the panel from an icon on each monitor, and prints every final
//! rectangle. It exits 0 when every one is inside its monitor's work area,
//! and 1 otherwise or when there is no monitor at all.
//!
//! `lexpad-desktop --film-window-test [film]` is the check that the film's
//! window stays on the film: with the film open it opens Lexpad at a page (as
//! a clicked notification and the film's own Open in Lexpad do) and once more
//! as a second launch or the Dock icon does, and reads both windows' addresses.
//! It opens real windows, so it too is for CI's Windows runner, never for the
//! screen of somebody working.

use std::sync::mpsc;
use std::thread::sleep;
use std::time::Duration;

use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize};

use crate::placement::{self, Area, Screen};
use crate::store::{Saved, SessionStore, StoreError};
use crate::{main_window, panel, player_window, popup};

/// How long a window is given to settle after a move, a resize or a show:
/// generous, as CI machines are slow and the result is read back from the
/// window system.
const SETTLE: Duration = Duration::from_millis(400);

const FILM_WINDOW: &str = "--film-window-test";

pub fn requested() -> bool {
    std::env::args().any(|a| a == "--smoke-test" || a == FILM_WINDOW)
}

/// A session store that holds nothing: the smoke test is always signed out.
pub struct Nothing;

impl SessionStore for Nothing {
    fn load(&self) -> Result<Option<Saved>, StoreError> {
        Ok(None)
    }
    fn save(&self, _saved: &Saved) -> Result<(), StoreError> {
        Err(StoreError::Refused("smoke test".into()))
    }
    fn clear(&self) {}
}

/// Runs the checks off the main thread, then exits with their verdict.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let code = if std::env::args().any(|a| a == FILM_WINDOW) {
            film_window(&app)
        } else {
            run(&app)
        };
        println!("SMOKE exit {code}");
        app.exit(code);
    });
}

fn on_main<R: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce(&AppHandle) -> R + Send + 'static,
) -> Option<R> {
    let (tx, rx) = mpsc::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = tx.send(f(&handle));
    })
    .ok()?;
    rx.recv_timeout(Duration::from_secs(20)).ok()
}

fn fmt(a: &Area) -> String {
    format!("{:.0},{:.0} {:.0}x{:.0}", a.x, a.y, a.w, a.h)
}

/// Points all over a screen: its corners, the middle of each edge, the
/// middle, and the corners of its work area.
fn points(s: &Screen) -> Vec<(f64, f64)> {
    let (a, w) = (s.area, s.work);
    let (cx, cy) = a.centre();
    vec![
        (a.x + 1.0, a.y + 1.0),
        (a.right() - 1.0, a.y + 1.0),
        (a.x + 1.0, a.bottom() - 1.0),
        (a.right() - 1.0, a.bottom() - 1.0),
        (cx, a.y + 1.0),
        (cx, a.bottom() - 1.0),
        (a.x + 1.0, cy),
        (a.right() - 1.0, cy),
        (cx, cy),
        (w.x + 1.0, w.bottom() - 1.0),
        (w.right() - 1.0, w.bottom() - 1.0),
    ]
}

/// An icon where the platform puts it: in the menu bar on macOS, in the
/// taskbar on Windows (or, with no taskbar on this monitor, in the corner of
/// its work area, as in the overflow flyout).
fn icon_on(s: &Screen) -> Area {
    let (a, w) = (s.area, s.work);
    let u = s.unit(placement::LOGICAL);
    if placement::LOGICAL {
        Area::new(a.right() - 140.0, a.y, 30.0, (w.y - a.y).max(24.0))
    } else if w.bottom() < a.bottom() {
        Area::new(
            a.right() - 200.0 * u,
            w.bottom(),
            32.0 * u,
            a.bottom() - w.bottom(),
        )
    } else if w.y > a.y {
        Area::new(a.right() - 200.0 * u, a.y, 32.0 * u, w.y - a.y)
    } else {
        Area::new(
            w.right() - 60.0 * u,
            w.bottom() - 60.0 * u,
            32.0 * u,
            32.0 * u,
        )
    }
}

fn check(label: &str, s: &Screen, rect: Option<Area>, failures: &mut u32) {
    match rect {
        Some(r) if s.work.holds(&r) => println!("SMOKE ok   {label} -> {}", fmt(&r)),
        Some(r) => {
            *failures += 1;
            println!(
                "SMOKE FAIL {label} -> {} not inside work {}",
                fmt(&r),
                fmt(&s.work)
            );
        }
        None => {
            *failures += 1;
            println!("SMOKE FAIL {label} -> the window could not be read");
        }
    }
}

fn run(app: &AppHandle) -> i32 {
    // Let the windows and the tray finish starting.
    sleep(Duration::from_secs(3));
    let screens = on_main(app, placement::screens).unwrap_or_default();
    println!("SMOKE monitors {}", screens.len());
    for (i, s) in screens.iter().enumerate() {
        println!(
            "SMOKE monitor {i}: area {} work {} scale {}",
            fmt(&s.area),
            fmt(&s.work),
            s.scale
        );
    }
    if screens.is_empty() {
        println!("SMOKE FAIL no monitor");
        return 1;
    }
    let mut failures = 0;
    for (i, s) in screens.iter().enumerate() {
        for (x, y) in points(s) {
            for height in [popup::MIN_HEIGHT, 420.0, 5000.0] {
                on_main(app, move |a| {
                    if let Some(win) = a.get_webview_window(popup::LABEL) {
                        popup::place_at(a, &win, Area::new(x, y, 0.0, 0.0), true);
                        let _ = win.show();
                    }
                });
                sleep(SETTLE);
                on_main(app, move |a| popup::fit(a, height));
                sleep(SETTLE);
                let rect = on_main(app, |a| {
                    a.get_webview_window(popup::LABEL)
                        .and_then(|w| placement::window_rect(&w))
                })
                .flatten();
                check(
                    &format!("popup monitor {i} pointer {x:.0},{y:.0} grown to {height}"),
                    s,
                    rect,
                    &mut failures,
                );
            }
        }
        on_main(app, |a| {
            if let Some(w) = a.get_webview_window(popup::LABEL) {
                let _ = w.hide();
            }
        });

        // The panel, from an icon on this monitor, as Tauri reports an icon.
        let icon = icon_on(s);
        let raw = icon.scaled(if placement::LOGICAL { s.scale } else { 1.0 });
        let rect = tauri::Rect {
            position: PhysicalPosition::new(raw.x, raw.y).into(),
            size: PhysicalSize::new(raw.w, raw.h).into(),
        };
        for height in [420.0, panel::MAX_HEIGHT] {
            on_main(app, move |a| panel::show(a, rect));
            sleep(SETTLE);
            on_main(app, move |a| panel::fit(a, height));
            sleep(SETTLE);
            let got = on_main(app, |a| {
                a.get_webview_window(panel::LABEL)
                    .and_then(|w| placement::window_rect(&w))
            })
            .flatten();
            check(
                &format!("panel monitor {i} icon {} height {height}", fmt(&icon)),
                s,
                got,
                &mut failures,
            );
            on_main(app, |a| panel::hide(a, false));
            // Past the guard that ignores the click which closed the panel.
            sleep(SETTLE);
        }
    }
    println!("SMOKE failures {failures}");
    i32::from(failures > 0)
}

/// How long a page is given to load, and to follow what it was asked.
const PAGE: Duration = Duration::from_secs(10);

/// The route a window's page is on (the web app keeps it after the `#`).
fn page_of(app: &AppHandle, label: &'static str) -> String {
    on_main(app, move |a| {
        a.get_webview_window(label)
            .and_then(|w| w.url().ok())
            .map(|u| u.fragment().unwrap_or_default().to_owned())
    })
    .flatten()
    .unwrap_or_else(|| "no window".into())
}

fn film_window(app: &AppHandle) -> i32 {
    sleep(Duration::from_secs(3));
    let film = std::env::args()
        .skip_while(|a| a != FILM_WINDOW)
        .nth(1)
        .map(std::path::PathBuf::from);
    on_main(app, |a| main_window::open(a, None));
    sleep(PAGE);
    on_main(app, move |a| match film {
        Some(f) => {
            crate::open_files(a, &[f]);
        }
        None => player_window::open(a, player_window::Opened::App, None),
    });
    sleep(PAGE);
    let mut failures = 0;
    let mut stays = |after: &str| {
        let (film, lexpad) = (
            page_of(app, player_window::LABEL),
            page_of(app, main_window::LABEL),
        );
        let ok = film == "/player" || film.starts_with("/player?");
        failures += u32::from(!ok);
        let word = if ok { "ok  " } else { "FAIL" };
        // Lexpad's own page is only told: signed out it may stay on its first screen.
        println!("SMOKE {word} {after}: film window on {film}, Lexpad on {lexpad}");
    };
    stays("film open");
    on_main(app, |a| main_window::open(a, Some("/settings".into())));
    sleep(PAGE);
    stays("Lexpad opened at a page");
    crate::open_again(app);
    sleep(PAGE);
    stays("Lexpad opened again");
    println!("SMOKE failures {failures}");
    i32::from(failures > 0)
}
