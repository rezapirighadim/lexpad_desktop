//! Notifications on this computer, shown by the system itself (macOS
//! Notification Center, Windows toasts).
//!
//! Three kinds:
//!
//! - **The daily practice reminder** stays local. Lexpad's window works out
//!   the plan exactly as the phone apps do (`sync/reminder.ts`: the account's
//!   reminder time, the real number of words due, the streak and come-back
//!   nudges, a week ahead) and hands it to the core (`schedule_reminders`),
//!   which keeps it (`Settings::reminder_plan`) and gives it to the system to
//!   deliver at those times, even while the window is shut. Nothing here
//!   invents a count: every word in a reminder is the page's. While a phone
//!   of the account takes the server's reminders (`signals.rs`,
//!   `phoneTakesReminders`), the daily reminder and the streak nudge
//!   ([`YIELD_IDS`]) are left out here, so the computer does not ring next to
//!   the phone; the signal is read again shortly before each of them fires
//!   ([`RECHECK_LEAD`]) while the app runs, and the kept plan comes back
//!   when the phone stops (`effective`, `planner`).
//! - **What the server says** (announcements, gifts, a connected assistant,
//!   come-back notes) reaches phones through Firebase, which does not deliver
//!   to desktop apps. The core reads the account's inbox (`GET
//!   /notifications`, the bell on Today) when it starts and every
//!   `INBOX_EVERY` while it runs, and shows what `pick` lets through: unread,
//!   newer than this computer's first look and than `INBOX_FRESH`, not shown
//!   here before, product news only when the account takes it, a note about
//!   the plan only when the server says it pops up, a come-back note only
//!   when this computer is the account's only install (`desktopOnly`) and
//!   its row says `popUp`, nothing in the quiet hours that is not about the
//!   account itself ([`quiet`]), and nothing the server says was not meant
//!   to pop up or has already popped up on a phone or in a browser (`popUp`,
//!   `poppedAt`). Nothing is marked read: that is the bell's job, as with a
//!   phone's pop-up. A click sends the row's `sid` to `POST /push/opened`.
//! - **"N minutes left in {film}"** (`film.rs`): planned here from this
//!   computer's Continue watching, at most once a week.
//!
//! A click opens the notification's own in-app path (`open_click`): Lexpad's
//! window on Today or the row's path, or the Player on a film. On macOS the
//! click comes back through the notification center's delegate; on Windows
//! the toast is a protocol activation (`lexpad://notify/?path=…`, see
//! `windows.rs`), which starts `Lexpad.exe` with the address and the running
//! copy takes it (single instance, `click_in_args`). The switch
//! "Notifications on this computer" (the desktop section of Settings)
//! silences all of it here without touching the account's reminder on other
//! devices.

pub mod film;
pub mod title;

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::signals::Signals;
use crate::state::AppState;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// How often the inbox is read while the app runs. Announcements and gifts
/// are not urgent; half an hour keeps the API quiet and still feels prompt.
pub const INBOX_EVERY: Duration = Duration::from_secs(30 * 60);
/// The oldest message shown as a pop-up: older news is for the bell.
pub const INBOX_FRESH_HOURS: i64 = 72;
/// At most this many pop-ups from one read, so a computer back from a week
/// away does not shower the screen.
pub const INBOX_MAX_PER_READ: usize = 3;
/// How many shown ids are remembered: well beyond one read's worth.
pub const SHOWN_MAX: usize = 200;
/// The reminder ids the web app uses (`REMINDER_IDS`: 1 to 20).
pub const REMINDER_IDS: std::ops::RangeInclusive<u32> = 1..=20;
/// The web app's daily reminder (1–3: today and the two days after) and
/// its streak nudge (8), `sync/reminder.ts`: what a phone that takes the
/// server's reminders already says (contract 2026-12-03 §3).
pub const YIELD_IDS: [u32; 4] = [1, 2, 3, 8];
/// The web app's own come-back nudges (days 3, 7, 14 and 30).
pub const COMEBACK_IDS: std::ops::RangeInclusive<u32> = 4..=7;
/// The server's come-back note and a local one are the same message: one
/// of them in this long is enough (the contract's topic window).
pub const COMEBACK_WINDOW_HOURS: i64 = 48;
/// The oldest come-back note that pops up: older ones are for the bell (on
/// the first read after this update, rows from before it stay there).
pub const COMEBACK_FRESH_HOURS: i64 = 48;
/// The phone signal is read again this long before a reminder that would
/// yield to it fires, so a phone set up since the last read is heard.
pub const RECHECK_LEAD: Duration = Duration::from_secs(10 * 60);
/// The planner wakes at least this often (the signals' own age).
pub const PLAN_EVERY: Duration = crate::signals::EVERY;
/// Quiet hours for pop-ups that are not the learner's own reminder or about
/// the account itself (contract §7): 21:30 to 08:30 on this computer's clock.
pub const QUIET_FROM: (u32, u32) = (21, 30);
pub const QUIET_UNTIL: (u32, u32) = (8, 30);
/// Bounds on a reminder's text, as the API bounds an inbox message.
const TITLE_MAX: usize = 200;
/// The API's notes about the account's plan (`PushKindKey` in the API
/// contract). Like gifts they are about the account, not product news, so
/// the product-news switch does not hold them back; the row's `popUp` says
/// which of them pop up.
const PLAN_KINDS: [&str; 7] = [
    "pro_started",
    "payment_failed",
    "pro_ending",
    "refund_issued",
    "grant_ending",
    "trial_ending",
    "pro_ended",
];
/// Notes about the account itself (gifts, a connected assistant): they pop
/// up whatever the product-news switch says, at any hour (money and security
/// are outside the attention budget and the quiet hours, contract §7).
const ACCOUNT_KINDS: [&str; 3] = ["gift_ai_cards", "gift_pro", "connection"];
/// The server's come-back note.
const COMEBACK_KIND: &str = "comeback";
const BODY_MAX: usize = 1000;

/// Whether this app may show notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Granted,
    Denied,
    /// Not asked yet (macOS).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    NotDetermined,
    /// The system cannot show them here (a build run outside its bundle).
    Unsupported,
}

/// One reminder as the window plans it (`Notice` in the web app).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Notice {
    pub id: u32,
    pub title: String,
    pub body: String,
    /// When it fires, as the page serialises a Date (ISO 8601, UTC).
    pub at: String,
}

/// A reminder ready for the system.
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    pub id: u32,
    pub title: String,
    pub body: String,
    pub at: DateTime<Utc>,
}

/// The identifier a reminder is filed under, so a new plan replaces it.
// A click comes back with its identifier on macOS; Windows starts the app instead.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn reminder_key(id: u32) -> String {
    format!("lexpad.reminder.{id}")
}

/// The identifier an inbox message is shown under.
pub fn inbox_key(id: &str) -> String {
    format!("lexpad.inbox.{id}")
}

/// Whether a local time of day falls in the quiet hours (21:30–08:30).
pub fn quiet(t: NaiveTime) -> bool {
    let from = NaiveTime::from_hms_opt(QUIET_FROM.0, QUIET_FROM.1, 0).expect("valid time");
    let until = NaiveTime::from_hms_opt(QUIET_UNTIL.0, QUIET_UNTIL.1, 0).expect("valid time");
    t >= from || t < until
}

/// Checks a plan from the window: ids in the web app's block, text within
/// bounds and free of control characters, times that parse and lie ahead.
/// Anything else is dropped, never shown.
pub fn plan(notices: &[Notice], now: DateTime<Utc>) -> Vec<Planned> {
    let mut out: Vec<Planned> = notices
        .iter()
        .filter(|n| REMINDER_IDS.contains(&n.id))
        .filter_map(|n| {
            let at = DateTime::parse_from_rfc3339(&n.at)
                .ok()?
                .with_timezone(&Utc);
            let clean = |s: &str, max: usize| -> Option<String> {
                let s: String = s
                    .chars()
                    .filter(|c| !c.is_control() || *c == '\n')
                    .collect();
                let s = s.trim();
                (!s.is_empty() && s.chars().count() <= max).then(|| s.to_owned())
            };
            (at > now).then_some(Planned {
                id: n.id,
                title: clean(&n.title, TITLE_MAX)?,
                body: clean(&n.body, BODY_MAX)?,
                at,
            })
        })
        .collect();
    out.sort_by_key(|p| p.at);
    out.dedup_by_key(|p| p.id);
    out.truncate(REMINDER_IDS.count());
    out
}

/// What the system should hold of a plan: all of it, except the daily
/// reminder and the streak nudge while a phone rings for the account.
pub fn effective(plan: &[Planned], signals: &Signals) -> Vec<Planned> {
    plan.iter()
        .filter(|p| !(signals.phone_takes_reminders && YIELD_IDS.contains(&p.id)))
        .cloned()
        .collect()
}

/// When to read the phone signal again: [`RECHECK_LEAD`] before the next
/// reminder that would yield to a phone, the first such moment still ahead
/// of `now` (a check already due is [`check_due`]'s, so the one after it,
/// the streak nudge's after the daily reminder's, is never skipped).
pub fn next_check(plan: &[Planned], now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let lead = chrono::Duration::from_std(RECHECK_LEAD).ok()?;
    plan.iter()
        .filter(|p| YIELD_IDS.contains(&p.id))
        .map(|p| p.at - lead)
        .filter(|c| *c > now)
        .min()
}

/// Whether a reminder that would yield to a phone fires within
/// [`RECHECK_LEAD`]: the phone signal is read again now.
pub fn check_due(plan: &[Planned], now: DateTime<Utc>) -> bool {
    let Ok(lead) = chrono::Duration::from_std(RECHECK_LEAD) else {
        return false;
    };
    plan.iter()
        .any(|p| YIELD_IDS.contains(&p.id) && p.at > now && p.at - lead <= now)
}

/// What the system should hold of the reminders.
#[derive(Debug, PartialEq)]
pub enum Held<'a> {
    /// This plan (the signed-in account's own).
    Plan(&'a [Notice]),
    /// None: the plan was another account's, or nobody is signed in.
    Nothing,
    /// Leave the system's reminders as they are: no plan was ever handed to
    /// this build (an update from 0.3.x, whose own reminders the system still
    /// holds, until the window plans again). A sign-out clears them itself.
    Untouched,
}

/// [`Held`] for a kept plan made by `plan_account`, with `account` signed in.
pub fn held<'a>(plan: &'a [Notice], plan_account: Option<&str>, account: Option<&str>) -> Held<'a> {
    match (plan_account, account) {
        (None, _) => Held::Untouched,
        (Some(a), Some(b)) if a == b => Held::Plan(plan),
        _ => Held::Nothing,
    }
}

/// The kept plan when it is the signed-in account's own (`account`), else
/// nothing: one learner's reminders (their count, their words) never ring
/// for another, nor for nobody after a sign-out or an expired session.
pub fn kept_plan<'a>(
    plan: &'a [Notice],
    plan_account: Option<&str>,
    account: Option<&str>,
) -> &'a [Notice] {
    match (plan_account, account) {
        (Some(a), Some(b)) if a == b => plan,
        _ => &[],
    }
}

/// Whether one of the web app's own come-back nudges fired lately, so the
/// server's come-back row would say the same thing again.
pub fn local_comeback_lately(notices: &[Notice], now: DateTime<Utc>) -> bool {
    let from = now - chrono::Duration::hours(COMEBACK_WINDOW_HOURS);
    notices.iter().any(|n| {
        COMEBACK_IDS.contains(&n.id)
            && DateTime::parse_from_rfc3339(&n.at)
                .map(|d| {
                    let d = d.with_timezone(&Utc);
                    d > from && d <= now
                })
                .unwrap_or(false)
    })
}

/// The plan without the web app's come-back nudges due in the next
/// [`COMEBACK_WINDOW_HOURS`]: the server's come-back note has just said it.
pub fn without_coming_comebacks(notices: &[Notice], now: DateTime<Utc>) -> Vec<Notice> {
    let until = now + chrono::Duration::hours(COMEBACK_WINDOW_HOURS);
    notices
        .iter()
        .filter(|n| {
            !COMEBACK_IDS.contains(&n.id)
                || DateTime::parse_from_rfc3339(&n.at)
                    .map(|d| {
                        let d = d.with_timezone(&Utc);
                        d <= now || d > until
                    })
                    .unwrap_or(true)
        })
        .cloned()
        .collect()
}

/// The local days the daily reminder (ids 1–3) rings, and its time of day.
pub fn reminder_days(
    plan: &[Planned],
    zone: &impl TimeZone,
) -> (Option<NaiveTime>, BTreeSet<chrono::NaiveDate>) {
    let daily: Vec<_> = plan
        .iter()
        .filter(|p| (1..=3).contains(&p.id))
        .map(|p| p.at.with_timezone(zone).naive_local())
        .collect();
    (
        daily.first().map(|d| d.time()),
        daily.iter().map(|d| d.date()).collect(),
    )
}

/// One message from the account's inbox, as the API sends it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InboxItem {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub link: Option<String>,
    /// Where a tap opens, as the API works it out (the link, a form's
    /// `/forms/<id>`, or `/notifications/<id>` for a message with an
    /// address); absent before the API sends it.
    #[serde(default)]
    pub tap_path: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub read_at: Option<String>,
    /// Whether the server meant it to pop up at all (absent before the API
    /// sends it: then the account's product-news switch decides).
    #[serde(default)]
    pub pop_up: Option<bool>,
    /// When a phone or a browser already showed it (absent: not known).
    #[serde(default)]
    pub popped_at: Option<String>,
    /// The send's id, for the open beacon (contract §1.3); absent on old rows.
    #[serde(default)]
    pub sid: Option<String>,
}

/// What this computer remembers about the inbox (in `settings.json`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct InboxMemory {
    /// The moment of this computer's first look: nothing older pops up, so
    /// connecting does not replay the past.
    pub since: Option<String>,
    /// Ids already shown here, newest last.
    pub shown: Vec<String>,
    /// The moment this build first read the inbox: a come-back note from
    /// before it (an older build never popped one) stays in the bell, so an
    /// update does not replay the last days' come-back notes.
    pub comeback_since: Option<String>,
}

/// What `pick` needs to know besides the rows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PickContext {
    /// The account takes product news as pop-ups (`pushNews`).
    pub push_news: bool,
    /// This computer is the account's only install (`desktopOnly`).
    pub desktop_only: bool,
    /// It is the quiet hours on this computer now.
    pub quiet_now: bool,
    /// One of the web app's own come-back nudges fired in the last 48 h.
    pub local_comeback_lately: bool,
}

/// Whether a row is about the account itself (outside the quiet hours).
fn about_the_account(kind: &str) -> bool {
    ACCOUNT_KINDS.contains(&kind) || PLAN_KINDS.contains(&kind)
}

/// The messages to show now, oldest first, and the memory after showing them.
pub fn pick(
    items: &[InboxItem],
    memory: &InboxMemory,
    ctx: PickContext,
    now: DateTime<Utc>,
) -> (Vec<InboxItem>, InboxMemory) {
    let since = memory
        .since
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc));
    let Some(since) = since else {
        // The first look: remember when, show nothing.
        return (
            Vec::new(),
            InboxMemory {
                since: Some(now.to_rfc3339()),
                shown: memory.shown.clone(),
                comeback_since: Some(now.to_rfc3339()),
            },
        );
    };
    let fresh_from = now - chrono::Duration::hours(INBOX_FRESH_HOURS);
    // A come-back note pops only when under 48 h old (exactly 48 h is out)
    // and newer than this build's first read; with no such moment yet, this
    // read is that moment and none pops.
    let comeback_since = memory
        .comeback_since
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(now);
    let comeback_from = (now - chrono::Duration::hours(COMEBACK_FRESH_HOURS)).max(comeback_since);
    let candidates: Vec<&InboxItem> = items
        .iter()
        .filter(|n| n.read_at.is_none())
        .filter(|n| n.popped_at.is_none())
        .filter(|n| n.pop_up != Some(false))
        .filter(|n| match n.kind.as_str() {
            // A gift is about the account itself and always pops up, as on
            // the phones; news only for an account that takes it.
            k if ACCOUNT_KINDS.contains(&k) => true,
            // A note about the plan pops up exactly when the server says
            // so (`popUp`): some live only in the bell beside the e-mail.
            k if PLAN_KINDS.contains(&k) => n.pop_up == Some(true),
            // A come-back note only where nothing else reaches the learner,
            // and only when the server let it through its budget.
            COMEBACK_KIND => ctx.desktop_only && n.pop_up == Some(true),
            _ => ctx.push_news,
        })
        .filter(|n| !memory.shown.contains(&n.id))
        .filter(|n| {
            let fresh_from = if n.kind == COMEBACK_KIND {
                comeback_from
            } else {
                fresh_from
            };
            DateTime::parse_from_rfc3339(&n.created_at)
                .map(|d| {
                    let d = d.with_timezone(&Utc);
                    d > since && d > fresh_from && d <= now + chrono::Duration::minutes(5)
                })
                .unwrap_or(false)
        })
        .collect();
    // In the quiet hours only notes about the account pop up; the others
    // wait for the morning (still fresh then: they are not counted as seen).
    let mut chosen: Vec<InboxItem> = candidates
        .into_iter()
        .filter(|n| !ctx.quiet_now || about_the_account(&n.kind))
        .cloned()
        .collect();
    chosen.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    // Every one of them counts as seen here; only the newest few pop up,
    // and the rest wait in the bell rather than trickling out later.
    let mut shown = memory.shown.clone();
    shown.extend(chosen.iter().map(|n| n.id.clone()));
    // A come-back note right after this computer's own come-back nudge says
    // the same thing twice: it stays in the bell.
    if ctx.local_comeback_lately {
        chosen.retain(|n| n.kind != COMEBACK_KIND);
    }
    if chosen.len() > INBOX_MAX_PER_READ {
        chosen.drain(..chosen.len() - INBOX_MAX_PER_READ);
    }
    if shown.len() > SHOWN_MAX {
        shown.drain(..shown.len() - SHOWN_MAX);
    }
    (
        chosen,
        InboxMemory {
            since: memory.since.clone(),
            shown,
            comeback_since: Some(
                memory
                    .comeback_since
                    .clone()
                    .unwrap_or_else(|| now.to_rfc3339()),
            ),
        },
    )
}

/// Where a click on a notification goes: the row's `tapPath` when it is a
/// plain in-app path, else its old `link` when that is one, else Today.
pub fn click_path(tap_path: Option<&str>, link: Option<&str>) -> String {
    [tap_path, link]
        .into_iter()
        .flatten()
        .find(|p| is_in_app_path(p))
        .unwrap_or("/")
        .to_owned()
}

/// The web app's pages a notification may open (the first part of the path;
/// `""` is Today). Sign-in, connect, password, verification, unsubscribe and
/// other one-off flows are not among them, nor `pro` (its checkout carries a
/// token naming an account, and the server never sends it as a tap path;
/// a plan note opens `/settings/plan`): a click (or a `lexpad://` address
/// from anywhere on the computer) can only land on an ordinary page.
pub const CLICK_PAGES: [&str; 26] = [
    "",
    "today",
    "notifications",
    "forms",
    "settings",
    "practice",
    "session",
    "words",
    "notebook",
    "kept-words",
    "add-words",
    "decks",
    "games",
    "play",
    "lex",
    "assistant",
    "ai",
    "podcasts",
    "listen",
    "read",
    "reader",
    "guides",
    "progress",
    "player",
    "player-home",
    "watch",
];

fn is_in_app_path(p: &str) -> bool {
    let plain = p.starts_with('/')
        && !p.starts_with("//")
        && !p.contains('\\')
        && p.len() <= 512
        && !p.chars().any(|c| c.is_whitespace() || c.is_control());
    if !plain {
        return false;
    }
    let route = p.split(['?', '#']).next().unwrap_or("");
    let first = route[1..].split('/').next().unwrap_or("");
    CLICK_PAGES.contains(&first)
        && !route
            .split('/')
            .any(|seg| seg == ".." || seg == "." || seg.contains('%'))
}

/// A send id as the contract shapes it: 26 characters `[0-9A-Za-z]`.
pub fn is_sid(s: &str) -> bool {
    s.len() == 26 && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// What a click carries: the in-app path to open and the send id to report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Click {
    pub path: String,
    pub sid: Option<String>,
}

/// The address a Windows toast starts Lexpad with (protocol activation).
pub const CLICK_SCHEME: &str = "lexpad";
const CLICK_HOST: &str = "notify";

/// `lexpad://notify/?path=…&sid=…`: a toast's activation address.
// Built for Windows toasts; parsed on every platform (tests, the hand-over).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn click_address(click: &Click) -> String {
    let mut url =
        url::Url::parse(&format!("{CLICK_SCHEME}://{CLICK_HOST}/")).expect("valid address");
    url.query_pairs_mut().append_pair("path", &click.path);
    if let Some(sid) = click.sid.as_deref().filter(|s| is_sid(s)) {
        url.query_pairs_mut().append_pair("sid", sid);
    }
    url.to_string()
}

/// The click among a launch's arguments, when Windows started Lexpad (or a
/// second copy) for a toast. Anything that is not exactly our address, or
/// whose path is not a plain in-app path, is ignored.
pub fn click_in_args<S: AsRef<str>>(args: &[S]) -> Option<Click> {
    args.iter().skip(1).find_map(|a| {
        let url = url::Url::parse(a.as_ref()).ok()?;
        if url.scheme() != CLICK_SCHEME || url.host_str() != Some(CLICK_HOST) {
            return None;
        }
        let mut path = None;
        let mut sid = None;
        for (k, v) in url.query_pairs() {
            match k.as_ref() {
                "path" if path.is_none() => path = Some(v.into_owned()),
                "sid" if sid.is_none() => sid = Some(v.into_owned()),
                _ => {}
            }
        }
        let path = path.filter(|p| is_in_app_path(p))?;
        Some(Click {
            path,
            sid: sid.filter(|s| is_sid(s)),
        })
    })
}

#[cfg_attr(not(windows), allow(dead_code))]
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A Windows toast's XML (`windows.rs`): a protocol activation to `click`
/// when Windows can open the scheme, else the plain toast of before.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn toast_markup(title: &str, body: &str, click: Option<&Click>) -> String {
    let launch = click
        .map(|c| {
            format!(
                r#" activationType="protocol" launch="{}""#,
                escape(&click_address(c))
            )
        })
        .unwrap_or_default();
    format!(
        r#"<toast{launch}><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual></toast>"#,
        escape(title),
        escape(body)
    )
}

/* ------------------------------------------------------- the system */

/// What a click on each notification shown this run opens, by identifier.
static CLICKS: Mutex<Option<HashMap<String, Click>>> = Mutex::new(None);

fn remember_click(key: &str, click: Click) {
    if let Ok(mut m) = CLICKS.lock() {
        m.get_or_insert_with(HashMap::new)
            .insert(key.to_owned(), click);
    }
}

/// What a click on the notification filed under `key` opens. The film note
/// may fire after a restart, so its path is read from the kept plan.
// A click comes back with its identifier on macOS; Windows starts the app instead.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn click_for(app: &AppHandle, key: &str) -> Click {
    let known = CLICKS
        .lock()
        .ok()
        .and_then(|m| m.as_ref().and_then(|m| m.get(key).cloned()));
    if let Some(c) = known {
        return c;
    }
    if key == film::KEY {
        let film = app.try_state::<AppState>().and_then(|s| {
            s.settings
                .lock()
                .ok()
                .and_then(|s| film::clicked(&s.film_note, Utc::now()))
        });
        if let Some((k, sid)) = film {
            return Click {
                path: format!("{}{k}", film::PATH_PREFIX),
                sid,
            };
        }
    }
    Click {
        path: "/".into(),
        sid: None,
    }
}

/// A click on one of our notifications, from any platform: the open beacon
/// for a server message, then its place. A film opens in the Player (or
/// Player home, if the file is gone); anything else in Lexpad's window.
pub fn open_click(app: &AppHandle, click: Click) {
    CLICKED.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Some(sid) = click.sid.clone().filter(|s| is_sid(s)) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(state) = app.try_state::<AppState>() {
                // Fire and forget: the API answers 204 whatever the id.
                let _ = state
                    .api
                    .request(
                        reqwest::Method::POST,
                        "/push/opened",
                        Some(&serde_json::json!({ "sid": sid, "platform": "desktop" })),
                        false,
                    )
                    .await;
            }
        });
    }
    match film::key_in_path(&click.path) {
        Some(key) => open_film(app, key),
        None => crate::main_window::open(app, Some(click.path)),
    }
}

/// The event Player home hears when the film a note named is not where it
/// was: `{key, name, position}` (`media::MissingFilm`).
pub const FILM_MISSING_EVENT: &str = "player:film-missing";

/// The missing film for a Player page that was not listening yet.
static FILM_MISSING: Mutex<Option<crate::media::MissingFilm>> = Mutex::new(None);

/// What `player_take_film_missing` answers, once.
pub fn take_film_missing() -> Option<crate::media::MissingFilm> {
    FILM_MISSING.lock().ok().and_then(|mut m| m.take())
}

/// The film opens in the Player where it was left; a film that is gone
/// opens Player home, which shows that tile's missing state and says so
/// (never an error dialog). The main window stays as it was.
fn open_film(app: &AppHandle, key: &str) {
    use tauri::Emitter as _;
    let Err(missing) = crate::media::open_recent(app, key) else {
        return;
    };
    let player = crate::media::player_window();
    let listening = app.get_webview_window(player).is_some();
    crate::player_window::open(
        app,
        crate::player_window::Opened::App,
        Some(crate::player_window::Door::Launch),
    );
    let Some(m) = missing else {
        return;
    };
    if listening {
        let _ = app.emit_to(player, FILM_MISSING_EVENT, m);
    } else if let Ok(mut pending) = FILM_MISSING.lock() {
        *pending = Some(m);
    }
}

/// A notification was clicked in this run: the first window it opened is
/// the only one (`launch::first_window` is not asked again).
pub static CLICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Wires the system's click handler. Call once, on the main thread.
pub fn init(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    macos::init(app);
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// Whether notifications may be shown, without asking.
pub fn access() -> Access {
    #[cfg(target_os = "macos")]
    return macos::access();
    #[cfg(windows)]
    return windows::access();
    #[cfg(not(any(target_os = "macos", windows)))]
    return Access::Unsupported;
}

/// Asks (macOS shows its own prompt once) and says what came of it.
pub fn request() -> Access {
    #[cfg(target_os = "macos")]
    return macos::request();
    #[cfg(not(target_os = "macos"))]
    return access();
}

/// The system's settings page for this app's notifications.
pub fn settings_url() -> &'static str {
    if cfg!(target_os = "macos") {
        if crate::config::PLAYER_TEST {
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=app.lexpad.desktop.playertest"
        } else {
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=app.lexpad.desktop"
        }
    } else {
        "ms-settings:notifications"
    }
}

/// Replaces every reminder the system holds for this app with `plan`.
pub fn replace_reminders(plan: &[Planned]) {
    #[cfg(target_os = "macos")]
    macos::replace_reminders(plan);
    #[cfg(windows)]
    windows::replace_reminders(plan);
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = plan;
}

/// Replaces the film note the system holds (none: takes it back).
pub fn replace_film(note: Option<&film::FilmNote>) {
    if let Some(n) = note {
        remember_click(
            film::KEY,
            Click {
                path: n.path.clone(),
                sid: n.sid.clone(),
            },
        );
    }
    #[cfg(target_os = "macos")]
    macos::replace_film(note);
    #[cfg(windows)]
    windows::replace_film(note);
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = note;
}

/// Shows one message of the app's own now (not from the inbox), unless
/// notifications on this computer are off.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn show_app_message(app: &AppHandle, key: &str, title: &str, body: &str) -> bool {
    let on = enabled(app);
    if on {
        show_now(
            key,
            title,
            body,
            &Click {
                path: "/".into(),
                sid: None,
            },
        );
    }
    on
}

/// Shows one message now; a click opens `click`.
fn show_now(key: &str, title: &str, body: &str, click: &Click) {
    remember_click(key, click.clone());
    #[cfg(target_os = "macos")]
    macos::show_now(key, title, body);
    #[cfg(windows)]
    windows::show_now(key, title, body, click);
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = (key, title, body);
}

/// Whether this computer shows notifications at all (the desktop switch).
fn enabled(app: &AppHandle) -> bool {
    app.try_state::<AppState>()
        .and_then(|s| s.settings.lock().ok().map(|s| s.notifications))
        .unwrap_or(false)
}

/// Reads the inbox once and shows what `pick` lets through.
pub async fn read_inbox(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    if state.api.user().await.is_none() || !enabled(app) || access() != Access::Granted {
        return;
    }
    let Ok(page) = state
        .api
        .request(reqwest::Method::GET, "/notifications?limit=20", None, false)
        .await
    else {
        return;
    };
    let items: Vec<InboxItem> = page
        .get("notifications")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    // The account's product-news switch; unknown counts as off, so news
    // never pops up for somebody who may have said no.
    let push_news = state
        .api
        .request(reqwest::Method::GET, "/settings", None, false)
        .await
        .ok()
        .and_then(|s| s.get("pushNews").and_then(Value::as_bool))
        .unwrap_or(false);
    let signals = crate::signals::fresh(&state, crate::signals::EVERY)
        .await
        .unwrap_or_default();
    let now = Utc::now();
    let account = state.api.user().await.map(|u| u.id);
    let (memory, kept_plan) = state
        .settings
        .lock()
        .map(|s| {
            let kept = kept_plan(
                &s.reminder_plan,
                s.reminder_plan_account.as_deref(),
                account.as_deref(),
            );
            (s.inbox.clone(), kept.to_vec())
        })
        .unwrap_or_default();
    let ctx = PickContext {
        push_news,
        desktop_only: signals.desktop_only,
        quiet_now: quiet(Local::now().time()),
        local_comeback_lately: local_comeback_lately(&kept_plan, now),
    };
    let (show, next) = pick(&items, &memory, ctx, now);
    if next != memory {
        if let Err(e) = state.update_settings(|s| s.inbox = next.clone()) {
            log::warn!("could not remember the inbox: {e}");
            return;
        }
    }
    let comeback_shown = show.iter().any(|n| n.kind == COMEBACK_KIND);
    for n in show {
        let click = Click {
            path: click_path(n.tap_path.as_deref(), n.link.as_deref()),
            sid: n.sid.clone().filter(|s| is_sid(s)),
        };
        show_now(&inbox_key(&n.id), &n.title, &n.body, &click);
    }
    // The server's come-back note said it: this computer's own nudge in the
    // next two days would say it again.
    if comeback_shown {
        let trimmed = without_coming_comebacks(&kept_plan, now);
        if trimmed != kept_plan {
            if let Err(e) = state.update_settings(|s| s.reminder_plan = trimmed) {
                log::warn!("could not keep the reminder plan: {e}");
            }
            apply_reminders(app, false).await;
        }
    }
}

/// Hands the system the kept plan as it stands now: the signed-in account's
/// own ([`kept_plan`]), the yielded reminders left out while the phone
/// rings. The core is the one place that decides the yield: the window hands
/// over its whole plan, and the reminders come back here when the phone
/// stops, with the window shut. Says what the page's `ReminderStatus` means:
/// scheduled, off, denied or unsupported.
///
/// `ask`: the system's permission prompt may be shown (macOS, once), only
/// when the learner's own action led here (`schedule_reminders` from the
/// window); a sign-in, a sign-out, the planner and the inbox never ask.
/// The account whose plan the system was last handed (`None`: nobody's), so
/// the planner notices a session that ended without a sign-out (refused
/// refresh, revoked elsewhere) and takes that learner's reminders back.
static APPLIED_FOR: Mutex<Option<Option<String>>> = Mutex::new(None);

pub async fn apply_reminders(app: &AppHandle, ask: bool) -> &'static str {
    let Some(state) = app.try_state::<AppState>() else {
        return "unsupported";
    };
    let account = state.api.user().await.map(|u| u.id);
    if let Ok(mut a) = APPLIED_FOR.lock() {
        *a = Some(account.clone());
    }
    if !enabled(app) {
        tauri::async_runtime::spawn_blocking(silence).await.ok();
        return "unsupported";
    }
    let kept = match state.settings.lock() {
        Ok(s) => match held(
            &s.reminder_plan,
            s.reminder_plan_account.as_deref(),
            account.as_deref(),
        ) {
            Held::Plan(p) => p.to_vec(),
            Held::Nothing => Vec::new(),
            // Nothing handed over yet: what the system holds stays.
            Held::Untouched => {
                return if access() == Access::Granted {
                    "scheduled"
                } else {
                    "unsupported"
                }
            }
        },
        Err(_) => return "unsupported",
    };
    // Before the first answer (or an old one, `signals::TRUST`): the defaults keep the plan.
    let signals = account
        .as_deref()
        .map(|a| state.signals.current(a))
        .unwrap_or_default();
    let planned = effective(&plan(&kept, Utc::now()), &signals);
    tauri::async_runtime::spawn_blocking(move || match if ask { request() } else { access() } {
        Access::Granted => {
            replace_reminders(&planned);
            "scheduled"
        }
        Access::Denied => "denied",
        _ => "unsupported",
    })
    .await
    .unwrap_or("unsupported")
}

/// The planner's longest single sleep (see `start`).
pub const TICK: Duration = Duration::from_secs(60);

/// How long to sleep next while waiting for `until`: at most [`TICK`];
/// `None` once the wall clock has reached it.
pub fn tick(until: DateTime<Utc>, now: DateTime<Utc>) -> Option<Duration> {
    (until > now).then(|| (until - now).to_std().unwrap_or(TICK).min(TICK))
}

/// Whether the signed-in account is not the one the system was last handed
/// the plan for (a session that expired or was revoked elsewhere).
async fn session_changed(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<AppState>() else {
        return false;
    };
    let account = state.api.user().await.map(|u| u.id);
    APPLIED_FOR
        .lock()
        .map(|a| a.as_ref().is_some_and(|prev| *prev != account))
        .unwrap_or(false)
}

/// Wakes the planner now (a new plan, a sign-in, the switch).
static WAKE: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();

pub fn wake_planner() {
    WAKE.get_or_init(tokio::sync::Notify::new).notify_one();
}

/// One turn of the planner: the phone signal (read again when old, or just
/// before a reminder that would yield to it), the reminders as they stand,
/// the film note. Returns how long to sleep.
async fn plan_once(app: &AppHandle) -> Duration {
    let Some(state) = app.try_state::<AppState>() else {
        return PLAN_EVERY;
    };
    let now = Utc::now();
    let account = state.api.user().await.map(|u| u.id);
    let kept = state
        .settings
        .lock()
        .map(|s| {
            plan(
                kept_plan(
                    &s.reminder_plan,
                    s.reminder_plan_account.as_deref(),
                    account.as_deref(),
                ),
                now,
            )
        })
        .unwrap_or_default();
    let due = check_due(&kept, now);
    let max = if due {
        // Just before it fires: read it again unless it was read a moment ago.
        Duration::from_secs(60)
    } else {
        crate::signals::EVERY
    };
    let before = account.as_deref().map(|a| state.signals.current(a));
    let after = crate::signals::fresh(&state, max).await;
    // A session that changed since the last hand-over, or the first turn
    // after start (a session may have ended while Lexpad was shut). Safe for
    // an update from 0.3.x: with no plan handed to this build the system's
    // reminders are left as they are (`Held::Untouched`).
    let session_moved = APPLIED_FOR
        .lock()
        .map(|a| a.as_ref() != Some(&account))
        .unwrap_or(false);
    if before != after || due || session_moved {
        apply_reminders(app, false).await;
    }
    let film_wake = plan_film(app).await;
    // Wake again for the next check or the film note's slot, else at the
    // signals' own age.
    let next = [next_check(&kept, now), film_wake]
        .into_iter()
        .flatten()
        .filter(|c| *c > now)
        .min()
        .and_then(|c| (c - now).to_std().ok())
        .unwrap_or(PLAN_EVERY);
    next.clamp(Duration::from_secs(30), PLAN_EVERY)
}

/// Asks the server for the film note's slot (contract §3.1): the send id
/// when granted, `None` when refused or unanswered (then it is not shown).
async fn ask_slot(state: &AppState, key: &str) -> Option<Option<String>> {
    let answer = state
        .api
        .request(
            reqwest::Method::POST,
            "/me/message-slots",
            Some(&film::slot_request(key)),
            false,
        )
        .await
        .ok()?;
    film::granted(&answer)
}

/// Plans (or takes back) the "minutes left in {film}" note. A note the
/// server granted stays as the system holds it; the next one is asked for
/// its slot [`film::SLOT_LEAD`] before it fires. Returns when to wake for
/// that ask.
pub async fn plan_film(app: &AppHandle) -> Option<DateTime<Utc>> {
    let state = app.try_state::<AppState>()?;
    let media = app.try_state::<std::sync::Arc<crate::media::MediaState>>()?;
    let now = Utc::now();
    let account = state.api.user().await.map(|u| u.id);
    let (mut memory, kept) = match state.settings.lock() {
        Ok(s) => (
            s.film_note.clone(),
            kept_plan(
                &s.reminder_plan,
                s.reminder_plan_account.as_deref(),
                account.as_deref(),
            )
            .to_vec(),
        ),
        Err(_) => return None,
    };
    let before = memory.clone();
    film::settle(&mut memory, now);
    // Signed out there is no budget to ask, so no note.
    let on = enabled(app) && account.is_some() && access() == Access::Granted;
    let films = if on {
        crate::media::film_candidates(&media)
    } else {
        Vec::new()
    };
    // A granted note stays, while its film is still where it was.
    let keep = memory
        .planned
        .as_ref()
        .is_some_and(|p| films.iter().any(|c| c.key == p.key && c.on_disk));
    let mut wake = None;
    let mut handed: Option<film::FilmNote> = None;
    let mut shown_now: Option<film::FilmNote> = None;
    if !keep {
        memory.planned = None;
    }
    if on && !keep {
        let signals = account
            .as_deref()
            .map(|a| state.signals.current(a))
            .unwrap_or_default();
        let ringing = effective(&plan(&kept, now), &signals);
        let (reminder, days) = reminder_days(&ringing, &Local);
        // The reminder time is the learner's even on days it yields.
        let reminder = reminder.or_else(|| reminder_days(&plan(&kept, now), &Local).0);
        // At most two turns: a refused moment moves the plan to the next one.
        for _ in 0..2 {
            let choice = film::plan(
                &films,
                &memory,
                now,
                Local::now().date_naive(),
                |n| {
                    Local
                        .from_local_datetime(&n)
                        .earliest()
                        .map(|d| d.with_timezone(&Utc))
                },
                reminder,
                &days,
            );
            match film::step(choice.as_ref().map(|(_, at)| *at), now) {
                film::Step::Nothing => break,
                film::Step::WakeAt(at) => {
                    wake = Some(at);
                    break;
                }
                film::Step::AskNow => {
                    let Some((c, at)) = choice else { break };
                    match ask_slot(&state, &c.key).await {
                        Some(sid) => {
                            // The answer may come late (a slow network, a
                            // grace moment): a note whose time is here is
                            // shown now, so the counted slot shows something.
                            let granted_at = Utc::now();
                            let at = if film::fire_now(at, granted_at) {
                                granted_at
                            } else {
                                at
                            };
                            let note = film::note(&c, at, sid.clone());
                            memory.planned = Some(film::PlannedFilm {
                                key: c.key.clone(),
                                at: at.to_rfc3339(),
                                sid,
                            });
                            if at == granted_at {
                                shown_now = Some(note);
                            } else {
                                handed = Some(note);
                            }
                            break;
                        }
                        None => memory.refused = Some(at.to_rfc3339()),
                    }
                }
            }
        }
    }
    if memory != before {
        if let Err(e) = state.update_settings(|s| s.film_note = memory.clone()) {
            log::warn!("could not remember the film note: {e}");
            return wake;
        }
    }
    // The system's copy changes only when the granted note did: a new grant
    // is handed over, a note taken back (film moved, switch off, signed out)
    // is removed.
    let taken_back = before.planned.is_some() && memory.planned.is_none() && !fired(&before, now);
    if handed.is_some() || taken_back {
        tauri::async_runtime::spawn_blocking(move || replace_film(handed.as_ref()))
            .await
            .ok();
    }
    if let Some(n) = shown_now {
        let click = Click {
            path: n.path.clone(),
            sid: n.sid.clone(),
        };
        tauri::async_runtime::spawn_blocking(move || {
            show_now(film::KEY, &n.title, &n.body, &click)
        })
        .await
        .ok();
    }
    wake
}

/// Whether the note `memory` held has fired by `now`.
fn fired(memory: &film::FilmMemory, now: DateTime<Utc>) -> bool {
    memory
        .planned
        .as_ref()
        .and_then(|p| DateTime::parse_from_rfc3339(&p.at).ok())
        .is_some_and(|at| at <= now)
}

/// Reads the inbox now and then every `INBOX_EVERY` while the app runs, and
/// keeps the plan in step with the phone signal.
pub fn start(app: &AppHandle) {
    let inbox = app.clone();
    tauri::async_runtime::spawn(async move {
        // Let the app finish starting first.
        tokio::time::sleep(Duration::from_secs(20)).await;
        loop {
            read_inbox(&inbox).await;
            tokio::time::sleep(INBOX_EVERY).await;
        }
    });
    let planner = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let wake = WAKE.get_or_init(tokio::sync::Notify::new);
        loop {
            let wait = plan_once(&planner).await;
            let until = Utc::now() + chrono::Duration::from_std(wait).unwrap_or_default();
            // Slept in short ticks against the wall clock: a timer does not
            // run while the computer sleeps, so a wake (a film note's slot
            // due, a reminder's check) is noticed within a tick, and so is a
            // session that ended without a sign-out.
            while let Some(left) = tick(until, Utc::now()) {
                tokio::select! {
                    _ = tokio::time::sleep(left) => {}
                    _ = wake.notified() => break,
                }
                if session_changed(&planner).await {
                    break;
                }
            }
        }
    });
}

/// Turns notifications on this computer off: the reminders and the film
/// note the system holds are taken back. (On again, the window hands over a
/// new plan the next time it plans, which it does whenever it opens.)
pub fn silence() {
    replace_reminders(&[]);
    replace_film(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn notice(id: u32, at: &str) -> Notice {
        Notice {
            id,
            title: "Lexpad".into(),
            body: "6 words are waiting".into(),
            at: at.into(),
        }
    }

    #[test]
    fn a_plan_keeps_only_future_well_formed_reminders_in_the_apps_ids() {
        let now = at("2026-10-07T12:00:00Z");
        let p = plan(
            &[
                notice(1, "2026-10-07T18:00:00.000Z"),
                notice(2, "2026-10-08T18:00:00.000Z"),
                notice(3, "2026-10-07T11:00:00.000Z"), // already past
                notice(21, "2026-10-09T18:00:00.000Z"), // not ours
                notice(0, "2026-10-09T18:00:00.000Z"),
                notice(4, "tomorrow"),
                Notice {
                    id: 5,
                    title: "".into(),
                    body: "x".into(),
                    at: "2026-10-10T18:00:00Z".into(),
                },
                Notice {
                    id: 6,
                    title: "T".repeat(201),
                    body: "x".into(),
                    at: "2026-10-10T18:00:00Z".into(),
                },
            ],
            now,
        );
        assert_eq!(p.iter().map(|n| n.id).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(p[0].body, "6 words are waiting");
    }

    #[test]
    fn a_plan_never_holds_more_than_the_app_can_name() {
        let now = at("2026-10-07T00:00:00Z");
        let many: Vec<_> = (1..=20)
            .chain(1..=20)
            .map(|i| notice(i, &format!("2026-10-{:02}T18:00:00Z", 8 + i % 20)))
            .collect();
        let p = plan(&many, now);
        assert!(p.len() <= 20);
        let mut ids: Vec<_> = p.iter().map(|n| n.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), p.len(), "one per id");
    }

    #[test]
    fn control_characters_never_reach_the_system() {
        let now = at("2026-10-07T00:00:00Z");
        let p = plan(
            &[Notice {
                id: 1,
                title: "Lex\u{7}pad".into(),
                body: "a\u{1b}[31mb".into(),
                at: "2026-10-08T00:00:00Z".into(),
            }],
            now,
        );
        assert_eq!(p[0].title, "Lexpad");
        assert_eq!(p[0].body, "a[31mb");
    }

    fn item(id: &str, kind: &str, created: &str) -> InboxItem {
        InboxItem {
            id: id.into(),
            kind: kind.into(),
            title: "t".into(),
            body: "b".into(),
            link: None,
            tap_path: None,
            created_at: created.into(),
            read_at: None,
            pop_up: None,
            popped_at: None,
            sid: None,
        }
    }

    /// The context before this change: product news on or off, nothing else.
    fn news(push_news: bool) -> PickContext {
        PickContext {
            push_news,
            ..PickContext::default()
        }
    }

    #[test]
    fn the_first_look_shows_nothing_and_remembers_when() {
        let now = at("2026-10-07T12:00:00Z");
        let items = [item("a", "gift_pro", "2026-10-07T11:00:00Z")];
        let (show, mem) = pick(&items, &InboxMemory::default(), news(true), now);
        assert!(show.is_empty());
        assert_eq!(mem.since.as_deref(), Some("2026-10-07T12:00:00+00:00"));
    }

    #[test]
    fn new_unread_messages_pop_up_once() {
        let mem = InboxMemory {
            since: Some("2026-10-07T00:00:00Z".into()),
            shown: vec![],
            comeback_since: Some("2026-10-07T00:00:00Z".into()),
        };
        let now = at("2026-10-07T12:00:00Z");
        let items = [
            item("old", "campaign", "2026-10-06T23:00:00Z"), // before the first look
            item("new", "campaign", "2026-10-07T11:00:00Z"),
            item("gift", "gift_ai_cards", "2026-10-07T10:00:00Z"),
        ];
        let (show, mem) = pick(&items, &mem, news(true), now);
        assert_eq!(
            show.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["gift", "new"]
        );
        // The next read shows nothing again.
        let (again, _) = pick(&items, &mem, news(true), now);
        assert!(again.is_empty());
    }

    #[test]
    fn opt_outs_read_messages_come_back_and_what_already_popped_are_left_to_the_bell() {
        let mem = InboxMemory {
            since: Some("2026-10-01T00:00:00Z".into()),
            shown: vec![],
            comeback_since: Some("2026-10-01T00:00:00Z".into()),
        };
        let now = at("2026-10-07T12:00:00Z");
        let mut read = item("read", "gift_pro", "2026-10-07T11:00:00Z");
        read.read_at = Some("2026-10-07T11:30:00Z".into());
        let mut popped = item("popped", "gift_pro", "2026-10-07T11:00:00Z");
        popped.popped_at = Some("2026-10-07T11:00:01Z".into());
        let mut quiet = item("quiet", "campaign", "2026-10-07T11:00:00Z");
        quiet.pop_up = Some(false);
        let items = [
            read,
            popped,
            quiet,
            item("news", "campaign", "2026-10-07T11:00:00Z"),
            item("comeback", "comeback", "2026-10-07T11:00:00Z"),
            item("stale", "gift_pro", "2026-10-03T11:00:00Z"), // older than three days
            item("gift", "gift_pro", "2026-10-07T11:00:00Z"),
        ];
        // Product news off: only the gift.
        let (show, _) = pick(&items, &mem, news(false), now);
        assert_eq!(
            show.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["gift"]
        );
        // On: the news too, never the come-back, the quiet, the read or the popped.
        let (show, _) = pick(&items, &mem, news(true), now);
        let mut ids: Vec<_> = show.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["gift", "news"]);
    }

    #[test]
    fn a_crowd_is_cut_to_the_newest_few_and_the_memory_stays_bounded() {
        let mut mem = InboxMemory {
            since: Some("2026-10-01T00:00:00Z".into()),
            shown: (0..SHOWN_MAX).map(|i| format!("old{i}")).collect(),
            comeback_since: Some("2026-10-01T00:00:00Z".into()),
        };
        let now = at("2026-10-07T12:00:00Z");
        let items: Vec<_> = (0..8)
            .map(|i| {
                item(
                    &format!("n{i}"),
                    "gift_pro",
                    &format!("2026-10-07T0{i}:00:00Z"),
                )
            })
            .collect();
        let (show, next) = pick(&items, &mem, news(true), now);
        assert_eq!(
            show.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["n5", "n6", "n7"]
        );
        assert_eq!(next.shown.len(), SHOWN_MAX);
        assert_eq!(next.shown.last().map(String::as_str), Some("n7"));
        mem = next;
        assert!(pick(&items, &mem, news(true), now).0.is_empty());
    }

    #[test]
    fn a_click_opens_a_plain_in_app_path_or_today() {
        // An old row, with no tapPath, behaves as before.
        assert_eq!(click_path(None, Some("/settings/plan")), "/settings/plan");
        assert_eq!(click_path(None, None), "/");
        assert_eq!(click_path(None, Some("")), "/");
        assert_eq!(click_path(None, Some("https://evil.example/")), "/");
        assert_eq!(click_path(None, Some("//evil.example/")), "/");
        assert_eq!(click_path(None, Some("/a b")), "/");
        assert_eq!(click_path(None, Some("/a\\b")), "/");
    }

    #[test]
    fn a_click_prefers_the_rows_tap_path_with_the_same_check() {
        assert_eq!(click_path(Some("/forms/7"), Some("")), "/forms/7");
        assert_eq!(
            click_path(Some("/notifications/n1"), Some("/settings/plan")),
            "/notifications/n1"
        );
        assert_eq!(click_path(Some("/"), Some("/settings/plan")), "/");
        // A tapPath that is not a plain in-app path is never opened.
        assert_eq!(click_path(Some("https://evil.example/"), None), "/");
        assert_eq!(
            click_path(Some("//evil.example/"), Some("/words")),
            "/words"
        );
        assert_eq!(click_path(Some("/a b"), None), "/");
    }

    #[test]
    fn the_inbox_row_reads_its_tap_path() {
        let row: InboxItem = serde_json::from_value(serde_json::json!({
            "id": "n1", "kind": "campaign", "title": "t", "body": "b",
            "link": "", "tapPath": "/forms/3", "createdAt": "2026-10-07T11:00:00Z",
            "popUp": true
        }))
        .unwrap();
        assert_eq!(row.tap_path.as_deref(), Some("/forms/3"));
        let old: InboxItem = serde_json::from_value(serde_json::json!({
            "id": "n2", "kind": "campaign", "title": "t", "body": "b",
            "link": "/settings/plan", "createdAt": "2026-10-07T11:00:00Z"
        }))
        .unwrap();
        assert_eq!(old.tap_path, None);
        assert_eq!(
            click_path(old.tap_path.as_deref(), old.link.as_deref()),
            "/settings/plan"
        );
    }

    #[test]
    fn plan_notes_pop_up_exactly_when_the_server_says_whatever_the_news_switch() {
        let mem = InboxMemory {
            since: Some("2026-10-01T00:00:00Z".into()),
            shown: vec![],
            comeback_since: Some("2026-10-01T00:00:00Z".into()),
        };
        let now = at("2026-10-07T12:00:00Z");
        for kind in PLAN_KINDS {
            let created = "2026-10-07T11:00:00Z";
            let mut pops = item("pops", kind, created);
            pops.pop_up = Some(true);
            let mut quiet = item("quiet", kind, created);
            quiet.pop_up = Some(false);
            let mut popped = item("popped", kind, created);
            popped.pop_up = Some(true);
            popped.popped_at = Some("2026-10-07T11:00:01Z".into());
            // An API that does not say: left to the bell.
            let unknown = item("unknown", kind, created);
            let items = [pops, quiet, popped, unknown];
            for on in [false, true] {
                let (show, _) = pick(&items, &mem, news(on), now);
                assert_eq!(
                    show.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
                    ["pops"],
                    "{kind}, news {on}"
                );
            }
        }
    }

    /* ---------------------------------------- notifications work, 3 Dec 2026 */

    fn planned(id: u32, at_: &str) -> Planned {
        Planned {
            id,
            title: "Lexpad".into(),
            body: "b".into(),
            at: at(at_),
        }
    }

    fn signals(phone: bool, desktop_only: bool) -> Signals {
        Signals {
            phone_takes_reminders: phone,
            desktop_only,
            ..Signals::default()
        }
    }

    #[test]
    fn the_daily_reminder_and_streak_nudge_step_aside_for_a_phone_and_come_back() {
        let p = [
            planned(1, "2026-12-03T19:00:00Z"),
            planned(2, "2026-12-04T19:00:00Z"),
            planned(3, "2026-12-05T19:00:00Z"),
            planned(4, "2026-12-06T19:00:00Z"),
            planned(8, "2026-12-03T21:30:00Z"),
        ];
        let ids = |v: Vec<Planned>| v.iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(ids(effective(&p, &signals(true, false))), [4]);
        assert_eq!(ids(effective(&p, &signals(false, false))), [1, 2, 3, 4, 8]);
        // No answer (offline, signed out, an old server): the plan stands.
        assert_eq!(ids(effective(&p, &Signals::default())), [1, 2, 3, 4, 8]);
    }

    #[test]
    fn the_phone_signal_is_read_again_ten_minutes_before_a_yielding_reminder() {
        let p = [
            planned(4, "2026-12-03T12:00:00Z"),
            planned(8, "2026-12-03T21:30:00Z"),
            planned(1, "2026-12-03T19:00:00Z"),
        ];
        let now = at("2026-12-03T10:00:00Z");
        assert_eq!(next_check(&p, now), Some(at("2026-12-03T18:50:00Z")));
        // Past the first: the streak nudge's turn.
        assert_eq!(
            next_check(&p, at("2026-12-03T19:00:00Z")),
            Some(at("2026-12-03T21:20:00Z"))
        );
        assert_eq!(next_check(&p, at("2026-12-04T00:00:00Z")), None);
        // A come-back nudge never yields, so it asks for no check.
        assert_eq!(next_check(&p[..1], now), None);
        assert!(!check_due(&p, now));
    }

    #[test]
    fn the_check_before_the_streak_nudge_is_not_skipped_by_the_one_before_it() {
        let p = [
            planned(1, "2026-12-03T19:00:00Z"),
            planned(8, "2026-12-03T21:30:00Z"),
        ];
        // Woken for the daily reminder's check: it is due, and the next wake
        // is the streak nudge's check, not six hours on.
        let wake = at("2026-12-03T18:50:00Z");
        assert!(check_due(&p, wake));
        assert_eq!(next_check(&p, wake), Some(at("2026-12-03T21:20:00Z")));
        let late = at("2026-12-03T18:55:00Z");
        assert!(check_due(&p, late));
        assert_eq!(next_check(&p, late), Some(at("2026-12-03T21:20:00Z")));
        assert!(check_due(&p, at("2026-12-03T21:25:00Z")));
        assert!(!check_due(&p, at("2026-12-03T21:30:00Z")), "fired");
    }

    #[test]
    fn a_kept_plan_rings_only_for_the_account_that_made_it() {
        let plan = [notice_at(1, "2026-12-03T19:00:00Z")];
        assert_eq!(kept_plan(&plan, Some("u1"), Some("u1")).len(), 1);
        assert!(
            kept_plan(&plan, Some("u1"), Some("u2")).is_empty(),
            "another account"
        );
        assert!(kept_plan(&plan, Some("u1"), None).is_empty(), "signed out");
        assert!(kept_plan(&plan, None, Some("u1")).is_empty(), "nobody's");
    }

    #[test]
    fn quiet_hours_run_from_half_past_nine_to_half_past_eight() {
        let t = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        for q in [t(21, 30), t(23, 59), t(0, 0), t(3, 0), t(8, 29)] {
            assert!(quiet(q), "{q}");
        }
        for open in [t(8, 30), t(12, 0), t(19, 0), t(21, 29)] {
            assert!(!quiet(open), "{open}");
        }
    }

    #[test]
    fn the_reminder_days_are_the_local_days_of_the_daily_reminder() {
        let p = [
            planned(1, "2026-12-03T19:00:00Z"),
            planned(2, "2026-12-04T19:00:00Z"),
            planned(8, "2026-12-05T21:30:00Z"),
        ];
        let (time, days) = reminder_days(&p, &Utc);
        assert_eq!(time, NaiveTime::from_hms_opt(19, 0, 0));
        let days: Vec<_> = days.iter().map(|d| d.to_string()).collect();
        assert_eq!(days, ["2026-12-03", "2026-12-04"]);
        let (none, empty) = reminder_days(&p[2..], &Utc);
        assert_eq!(none, None);
        assert!(empty.is_empty());
    }

    fn comeback_row(id: &str, created: &str, pop_up: Option<bool>) -> InboxItem {
        let mut r = item(id, "comeback", created);
        r.pop_up = pop_up;
        r
    }

    #[test]
    fn come_back_notes_pop_only_where_desktop_is_the_only_install_and_the_server_says_so() {
        let mem = InboxMemory {
            since: Some("2026-10-01T00:00:00Z".into()),
            shown: vec![],
            comeback_since: Some("2026-10-01T00:00:00Z".into()),
        };
        let now = at("2026-10-07T12:00:00Z");
        let items = [
            comeback_row("yes", "2026-10-07T11:00:00Z", Some(true)),
            comeback_row("budget", "2026-10-07T11:00:00Z", Some(false)),
            comeback_row("unknown", "2026-10-07T11:00:00Z", None),
        ];
        let only = PickContext {
            desktop_only: true,
            ..PickContext::default()
        };
        let (show, next) = pick(&items, &mem, only, now);
        assert_eq!(
            show.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["yes"]
        );
        assert!(next.shown.contains(&"yes".to_owned()));
        // With a phone, a browser or the extension: never, news switch or not.
        let elsewhere = PickContext {
            push_news: true,
            ..PickContext::default()
        };
        assert!(pick(&items, &mem, elsewhere, now).0.is_empty());
    }

    #[test]
    fn come_back_notes_older_than_two_days_never_pop() {
        // A memory from before this update: its `since` is days old.
        let mem = InboxMemory {
            since: Some("2026-10-01T00:00:00Z".into()),
            shown: vec![],
            comeback_since: Some("2026-10-01T00:00:00Z".into()),
        };
        let now = at("2026-10-07T12:00:00Z");
        let items = [
            comeback_row("old", "2026-10-05T11:00:00Z", Some(true)),
            comeback_row("fresh", "2026-10-05T13:00:00Z", Some(true)),
            item("gift", "gift_pro", "2026-10-05T11:00:00Z"),
        ];
        let ctx = PickContext {
            desktop_only: true,
            ..PickContext::default()
        };
        let (show, _) = pick(&items, &mem, ctx, now);
        let mut ids: Vec<_> = show.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        // Other rows keep the 72 h of before.
        assert_eq!(ids, ["fresh", "gift"]);
    }

    #[test]
    fn after_an_update_no_come_back_note_from_before_pops_and_48_hours_is_out() {
        let now = at("2026-10-07T12:00:00Z");
        // A memory an older build wrote: no `comeback_since`.
        let old = InboxMemory {
            since: Some("2026-10-01T00:00:00Z".into()),
            shown: vec![],
            comeback_since: None,
        };
        let only = PickContext {
            desktop_only: true,
            ..PickContext::default()
        };
        let items = [
            comeback_row("hour", "2026-10-07T11:00:00Z", Some(true)),
            item("gift", "gift_pro", "2026-10-07T11:00:00Z"),
        ];
        let (show, next) = pick(&items, &old, only, now);
        assert_eq!(
            show.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["gift"],
            "the come-back note from before the update stays in the bell"
        );
        assert_eq!(
            next.comeback_since.as_deref(),
            Some("2026-10-07T12:00:00+00:00")
        );
        // One that arrives after it pops.
        let later = [comeback_row("new", "2026-10-07T12:30:00Z", Some(true))];
        let (show, _) = pick(&later, &next, only, at("2026-10-07T13:00:00Z"));
        assert_eq!(show.len(), 1);
        // The boundary: exactly 48 h old is out, a second younger is in.
        let mem = InboxMemory {
            comeback_since: Some("2026-09-01T00:00:00Z".into()),
            ..old
        };
        let edge = [
            comeback_row("48h", "2026-10-05T12:00:00Z", Some(true)),
            comeback_row("47h59", "2026-10-05T12:00:01Z", Some(true)),
        ];
        let (show, _) = pick(&edge, &mem, only, now);
        assert_eq!(
            show.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["47h59"]
        );
    }

    #[test]
    fn an_update_from_0_3_leaves_the_systems_reminders_alone() {
        let plan = [notice_at(1, "2026-12-03T19:00:00Z")];
        // No plan ever handed to this build: whatever 0.3.x scheduled stays.
        assert_eq!(held(&[], None, Some("u1")), Held::Untouched);
        assert_eq!(held(&[], None, None), Held::Untouched);
        assert_eq!(held(&plan, Some("u1"), Some("u1")), Held::Plan(&plan[..]));
        // Another account, or a session that ended: taken back.
        assert_eq!(held(&plan, Some("u1"), Some("u2")), Held::Nothing);
        assert_eq!(held(&plan, Some("u1"), None), Held::Nothing);
    }

    #[test]
    fn the_planner_sleeps_in_short_ticks_against_the_wall_clock() {
        let now = at("2026-12-03T12:00:00Z");
        assert_eq!(tick(now + chrono::Duration::hours(6), now), Some(TICK));
        assert_eq!(
            tick(now + chrono::Duration::seconds(20), now),
            Some(Duration::from_secs(20))
        );
        // The computer slept past it: no more waiting.
        assert_eq!(tick(now, now), None);
        assert_eq!(tick(now - chrono::Duration::hours(1), now), None);
    }

    #[test]
    fn a_come_back_note_right_after_the_local_nudge_stays_in_the_bell() {
        let mem = InboxMemory {
            since: Some("2026-10-01T00:00:00Z".into()),
            shown: vec![],
            comeback_since: Some("2026-10-01T00:00:00Z".into()),
        };
        let now = at("2026-10-07T12:00:00Z");
        let items = [
            comeback_row("cb", "2026-10-07T11:00:00Z", Some(true)),
            item("gift", "gift_pro", "2026-10-07T11:00:00Z"),
        ];
        let ctx = PickContext {
            desktop_only: true,
            local_comeback_lately: true,
            ..PickContext::default()
        };
        let (show, next) = pick(&items, &mem, ctx, now);
        assert_eq!(
            show.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["gift"]
        );
        // Counted as seen: it does not pop up later either.
        assert!(next.shown.contains(&"cb".to_owned()));
    }

    #[test]
    fn in_the_quiet_hours_only_notes_about_the_account_pop_and_the_rest_wait() {
        let mem = InboxMemory {
            since: Some("2026-10-01T00:00:00Z".into()),
            shown: vec![],
            comeback_since: Some("2026-10-01T00:00:00Z".into()),
        };
        let now = at("2026-10-07T23:00:00Z");
        let mut plan_note = item("plan", "payment_failed", "2026-10-07T22:00:00Z");
        plan_note.pop_up = Some(true);
        let items = [
            item("news", "campaign", "2026-10-07T22:00:00Z"),
            comeback_row("cb", "2026-10-07T22:00:00Z", Some(true)),
            item("gift", "gift_pro", "2026-10-07T22:00:00Z"),
            plan_note,
        ];
        let night = PickContext {
            push_news: true,
            desktop_only: true,
            quiet_now: true,
            ..PickContext::default()
        };
        let (show, next) = pick(&items, &mem, night, now);
        let mut ids: Vec<_> = show.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["gift", "plan"]);
        // The morning read shows what waited.
        let morning = PickContext {
            quiet_now: false,
            ..night
        };
        let (show, _) = pick(&items, &next, morning, at("2026-10-08T09:00:00Z"));
        let mut ids: Vec<_> = show.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["cb", "news"]);
    }

    fn notice_at(id: u32, at_: &str) -> Notice {
        Notice {
            id,
            title: "Lexpad".into(),
            body: "b".into(),
            at: at_.into(),
        }
    }

    #[test]
    fn the_local_come_back_nudge_and_the_servers_note_never_both_ring() {
        let now = at("2026-12-03T12:00:00Z");
        let kept = [
            notice_at(1, "2026-12-03T19:00:00Z"),
            notice_at(4, "2026-12-02T19:00:00Z"),
            notice_at(5, "2026-12-04T19:00:00Z"),
            notice_at(6, "2026-12-14T19:00:00Z"),
        ];
        // Day 3's nudge rang yesterday evening.
        assert!(local_comeback_lately(&kept, now));
        assert!(!local_comeback_lately(&kept[2..], now));
        assert!(!local_comeback_lately(&kept, at("2026-12-08T12:00:00Z")));
        // The server's note popped: tomorrow's local one goes, the far one stays.
        let ids: Vec<_> = without_coming_comebacks(&kept, now)
            .iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(ids, [1, 4, 6]);
    }

    #[test]
    fn a_kept_plan_reads_back_as_the_window_sent_it() {
        let n = notice_at(2, "2026-12-04T19:00:00.000Z");
        let json = serde_json::to_value(&n).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"id": 2, "title": "Lexpad", "body": "b", "at": "2026-12-04T19:00:00.000Z"})
        );
        assert_eq!(serde_json::from_value::<Notice>(json).unwrap(), n);
    }

    #[test]
    fn a_click_address_carries_the_path_and_send_id_and_nothing_else_is_taken() {
        let sid = "01JEXAMPLE7Q4M2K9D3V8N5B6C";
        let click = Click {
            path: "/notifications/n1?x=1&y=2".into(),
            sid: Some(sid.into()),
        };
        let address = click_address(&click);
        assert!(address.starts_with("lexpad://notify/?path="));
        let args = ["Lexpad.exe".to_owned(), address];
        assert_eq!(click_in_args(&args), Some(click));
        let film = Click {
            path: format!("/player/continue/{}", "a".repeat(32)),
            sid: None,
        };
        assert_eq!(
            click_in_args(&["Lexpad.exe".to_owned(), click_address(&film)]),
            Some(film)
        );
        // A bad send id is dropped, the path kept.
        let odd = click_in_args(&["x", "lexpad://notify/?path=%2Fwords&sid=short"]).unwrap();
        assert_eq!((odd.path.as_str(), odd.sid), ("/words", None));
        // Not ours, or not a plain in-app path: nothing.
        for bad in [
            "lexpad://auth/callback?code=1&state=2",
            "lexpad://notify/?path=https%3A%2F%2Fevil.example%2F",
            "lexpad://notify/?path=%2F%2Fevil.example",
            "lexpad://notify/",
            "https://notify/?path=%2F",
            "--player",
            "C:\\films\\a.mkv",
        ] {
            assert_eq!(click_in_args(&["Lexpad.exe", bad]), None, "{bad}");
        }
        // Only the app's ordinary pages: no sign-in, connect or password flows.
        for bad in [
            "lexpad://notify/?path=%2Fauth%2Fcallback",
            "lexpad://notify/?path=%2Freset-password%3Ft%3D1",
            "lexpad://notify/?path=%2Fconnect-desktop",
            "lexpad://notify/?path=%2Funsubscribe%2Fx",
            "lexpad://notify/?path=%2Fsettings%2F..%2Fauth",
            "lexpad://notify/?path=%2Fsettings%2F%252e%252e",
            "lexpad://notify/?path=%2Fsettingsx",
        ] {
            assert_eq!(click_in_args(&["Lexpad.exe", bad]), None, "{bad}");
        }
        for good in [
            "/",
            "/?tab=1",
            "/settings/plan",
            "/notifications/n1",
            "/player/continue/x",
            "/reader",
            "/notebook/patterns/p1",
        ] {
            assert!(is_in_app_path(good), "{good}");
        }
        // No checkout (it carries an account's token) from a click or a link.
        for pro in ["/pro", "/pro/checkout?t=abc", "/pro#x"] {
            assert!(!is_in_app_path(pro), "{pro}");
        }
        assert_eq!(
            click_in_args(&[
                "Lexpad.exe",
                "lexpad://notify/?path=%2Fpro%2Fcheckout%3Ft%3Dabc"
            ]),
            None
        );
        // An inbox row pointing elsewhere opens Today.
        assert_eq!(click_path(Some("/auth/callback"), Some("/connect")), "/");
        // The program itself is never read as a click.
        assert_eq!(click_in_args(&["lexpad://notify/?path=%2F"]), None);
    }

    #[test]
    fn a_toast_opens_its_place_only_as_a_protocol_activation() {
        let click = Click {
            path: "/forms/3".into(),
            sid: Some("01JEXAMPLE7Q4M2K9D3V8N5B6C".into()),
        };
        let xml = toast_markup("Tom & \"Jerry\"", "<b>", Some(&click));
        assert!(xml.starts_with(
            r#"<toast activationType="protocol" launch="lexpad://notify/?path=%2Fforms%2F3&amp;sid=01JEXAMPLE7Q4M2K9D3V8N5B6C">"#
        ), "{xml}");
        assert!(xml.contains("<text>Tom &amp; &quot;Jerry&quot;</text><text>&lt;b&gt;</text>"));
        // Where Windows cannot open the scheme, the toast of before.
        assert!(toast_markup("t", "b", None).starts_with("<toast><visual>"));
    }

    #[test]
    fn send_ids_are_the_contracts_shape() {
        assert!(is_sid("01JEXAMPLE7Q4M2K9D3V8N5B6C"));
        assert!(!is_sid("01JEXAMPLE7Q4M2K9D3V8N5B6"));
        assert!(!is_sid("01JEXAMPLE7Q4M2K9D3V8N5B6-"));
        assert!(!is_sid(""));
    }

    #[test]
    fn the_inbox_row_reads_its_send_id() {
        let row: InboxItem = serde_json::from_value(serde_json::json!({
            "id": "n1", "kind": "comeback", "title": "t", "body": "b",
            "createdAt": "2026-10-07T11:00:00Z", "popUp": true,
            "sid": "01JEXAMPLE7Q4M2K9D3V8N5B6C"
        }))
        .unwrap();
        assert_eq!(row.sid.as_deref(), Some("01JEXAMPLE7Q4M2K9D3V8N5B6C"));
    }
}
