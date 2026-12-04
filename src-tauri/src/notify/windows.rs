//! Windows: toasts through the WinRT notification API, filed under the
//! app's AppUserModelID (`app.lexpad.desktop`, the identifier the installer
//! gives the Start menu shortcut; in the Store's MSIX package, the package's
//! own, which Windows supplies). Reminders and the film note are scheduled
//! toasts, so the system delivers them even while Lexpad's window is shut.
//!
//! A click opens the toast's own place. Each toast is a protocol activation
//! (`activationType="protocol"`, `launch="lexpad://notify/?path=…&sid=…"`,
//! `super::click_address`): Windows starts `Lexpad.exe` with that address,
//! and the running copy takes it through the single-instance hand-over
//! (`super::click_in_args` in lib.rs), or a fresh start does at setup. A
//! desktop app without a COM activator gets no launch arguments any other
//! way (up to 0.3.47 every click opened Today). The scheme is registered by
//! the installers (`windows/media-open-with.nsh`, `windows/notify-protocol.wxs`)
//! and declared by the MSIX (`msix/AppxManifest.xml`); a copy where it is not
//! registered (an old install, a development run) keeps the old toast, whose
//! click opens Lexpad on Today, rather than one Windows cannot open.

use windows::core::{HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::DateTime;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_SZ};
use windows::UI::Notifications::{
    NotificationSetting, ScheduledToastNotification, ToastNotification, ToastNotificationManager,
    ToastNotifier,
};

use super::{film, Access, Click, Planned};

/// The app's AppUserModelID: `identifier` in tauri.conf.json.
const AUMID: &str = "app.lexpad.desktop";
/// Seconds from 1601-01-01 (Windows time) to 1970-01-01 (Unix time).
const EPOCH_GAP: i64 = 11_644_473_600;
/// A scheduled toast's id holds at most 16 characters; ours start with this.
const REMINDER_PREFIX: &str = "lexpad-r";
/// The film note's scheduled toast id (`film::KEY` is too long for one).
const FILM_ID: &str = "lexpad-film";

fn notifier() -> Option<ToastNotifier> {
    // The calling thread may not have joined COM yet; joining twice is harmless.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if crate::msix::is_packaged() {
        return ToastNotificationManager::CreateToastNotifier().ok();
    }
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID)).ok()
}

pub fn access() -> Access {
    match notifier().and_then(|n| n.Setting().ok()) {
        Some(NotificationSetting::Enabled) => Access::Granted,
        Some(_) => Access::Denied,
        None => Access::Unsupported,
    }
}

/// Whether Windows can open `lexpad://` here: the Store's package declares
/// it; an installed copy finds it in the registry the installer wrote.
fn protocol_ready() -> bool {
    if crate::msix::is_packaged() {
        return true;
    }
    let key = HSTRING::from(format!("{}\\shell\\open\\command", super::CLICK_SCHEME));
    let mut size = 0u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            PCWSTR(key.as_ptr()),
            PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    rc == ERROR_SUCCESS && size > 2
}

fn toast_xml(title: &str, body: &str, click: &Click) -> Option<XmlDocument> {
    let doc = XmlDocument::new().ok()?;
    let click = protocol_ready().then_some(click);
    doc.LoadXml(&HSTRING::from(super::toast_markup(title, body, click)))
        .ok()?;
    Some(doc)
}

fn today() -> Click {
    Click {
        path: "/".into(),
        sid: None,
    }
}

fn schedule(
    n: &ToastNotifier,
    id: &str,
    title: &str,
    body: &str,
    at: chrono::DateTime<chrono::Utc>,
    click: &Click,
) {
    let Some(xml) = toast_xml(title, body, click) else {
        return;
    };
    let when = DateTime {
        UniversalTime: (at.timestamp() + EPOCH_GAP) * 10_000_000,
    };
    if let Ok(s) = ScheduledToastNotification::CreateScheduledToastNotification(&xml, when) {
        let _ = s.SetId(&HSTRING::from(id));
        if let Err(e) = n.AddToSchedule(&s) {
            log::warn!("could not schedule a notification: {e}");
        }
    }
}

fn unschedule(n: &ToastNotifier, matches: impl Fn(&str) -> bool) {
    if let Ok(scheduled) = n.GetScheduledToastNotifications() {
        for s in scheduled {
            if s.Id().is_ok_and(|id| matches(&id.to_string())) {
                let _ = n.RemoveFromSchedule(&s);
            }
        }
    }
}

pub fn replace_reminders(plan: &[Planned]) {
    let Some(n) = notifier() else {
        return;
    };
    unschedule(&n, |id| id.starts_with(REMINDER_PREFIX));
    for p in plan {
        schedule(
            &n,
            &format!("{REMINDER_PREFIX}{}", p.id),
            &p.title,
            &p.body,
            p.at,
            &today(),
        );
    }
}

pub fn replace_film(note: Option<&film::FilmNote>) {
    let Some(n) = notifier() else {
        return;
    };
    unschedule(&n, |id| id == FILM_ID);
    if let Some(f) = note {
        let click = Click {
            path: f.path.clone(),
            sid: f.sid.clone(),
        };
        schedule(&n, FILM_ID, &f.title, &f.body, f.at, &click);
    }
}

pub fn show_now(_key: &str, title: &str, body: &str, click: &Click) {
    let (Some(n), Some(xml)) = (notifier(), toast_xml(title, body, click)) else {
        return;
    };
    if let Ok(t) = ToastNotification::CreateToastNotification(&xml) {
        if let Err(e) = n.Show(&t) {
            log::warn!("could not show a notification: {e}");
        }
    }
}
