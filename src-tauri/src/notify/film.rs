//! "38 minutes left in {film}": the desktop's own note about a film the
//! learner stopped part-way (uiux spec 2026-12-03 notifications §6).
//!
//! Planned here, from this computer's Continue watching history
//! (`media/resume.rs`), and handed to the system like the reminders, so it
//! arrives with Lexpad shut. One identifier (`KEY`): a new plan replaces the
//! old one, never a second note.
//!
//! - A video with at least [`MIN_LEFT_S`] left, not watched to the end, at
//!   least [`MIN_IN_S`] in, last played 2 to 14 days before the note fires,
//!   and still on disk when planned. The most recently played one wins.
//! - At most one note every 7 days for all films together; the same film at
//!   most [`MAX_PER_FILM`] times ever.
//! - At the learner's reminder time on a day the desktop's own reminder does
//!   not fire (nothing due, or the phone rings instead), else 19:00. Never in
//!   the quiet hours (21:30–08:30, `super::quiet`).
//! - Shown only when the server grants it a slot in the learner's attention
//!   budget (`POST /me/message-slots`, contract §3.1: the day and week caps,
//!   quiet hours, one per topic, the fatigue stop). The slot is asked for
//!   [`SLOT_LEAD`] before the note fires, so the budget it is counted in is
//!   the one of that moment; only a granted note is handed to the system, and
//!   its send id goes with a click to `POST /push/opened`. Refused, or no
//!   answer: that moment is skipped (the note is never urgent).
//!
//! The words it says are real: the minutes left from the saved position,
//! the words saved on this computer while that film played (`Entry::words`),
//! the cleaned title (`title.rs`). A click opens `/player/continue/{key}`.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};

/// The notification's identifier (macOS) and toast id (Windows, at most 16
/// characters and never starting with the reminders' `lexpad-r`).
pub const KEY: &str = "lexpad.film";
/// The in-app path a click opens, before the film's resume key.
pub const PATH_PREFIX: &str = "/player/continue/";
/// Spec §6.2: worth coming back to only with 10 minutes or more left...
pub const MIN_LEFT_S: f64 = 600.0;
/// ...after at least 3 minutes in (a film opened and closed is not "stopped")...
pub const MIN_IN_S: f64 = 180.0;
/// ...and not watched to the end (the history marks it from here too).
pub const WATCHED_SHARE: f64 = 0.95;
/// Last played at least this long before the note fires...
pub const MIN_AWAY: Duration = Duration::days(2);
/// ...and at most this long.
pub const MAX_AWAY: Duration = Duration::days(14);
/// One note in this long, all films together.
pub const EVERY: Duration = Duration::days(7);
/// The same film is named at most this many times, ever.
pub const MAX_PER_FILM: u32 = 2;
/// The note's hour on a day the learner's reminder rings (or none is set).
pub const DEFAULT_AT: (u32, u32) = (19, 0);
/// The slot is asked for this long before the note fires: close enough that
/// the server's budget is the one of that moment, far enough that the system
/// has it in hand when the time comes.
pub const SLOT_LEAD: Duration = Duration::minutes(2);
/// A moment that passed less than this long ago may still be asked for and
/// shown (a computer that slept through it, a slow answer); an older one is
/// gone for that day.
pub const LATE_GRACE: Duration = Duration::minutes(10);
/// A granted note whose moment is this close (or past) is shown at once: the
/// system would drop or misplace a note scheduled for a time already gone,
/// and the slot the server counted must not be spent on nothing.
pub const FIRE_NOW_WITHIN: Duration = Duration::seconds(30);

/// The message kind the server grants slots for (contract §3.1).
pub const SLOT_KIND: &str = "film_left";

/// One film from the history, as the planner sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// The resume key (`resume::key_for`), the click's `{fileKey}`.
    pub key: String,
    pub file_name: String,
    pub position: f64,
    pub duration: f64,
    pub watched: bool,
    /// Last played, seconds since 1970.
    pub updated: i64,
    /// Words saved on this computer while it played.
    pub words: u32,
    /// Still where it was when this plan is made.
    pub on_disk: bool,
}

/// What this computer remembers about the note (`settings.json`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct FilmMemory {
    /// The note the system holds now: its film and when it fires (RFC 3339).
    pub planned: Option<PlannedFilm>,
    /// When the last note fired (RFC 3339).
    pub last_fired: Option<String>,
    /// How many notes each film has had.
    pub fired: HashMap<String, u32>,
    /// The film of the last note that fired, for a click on it after a restart.
    pub last_key: Option<String>,
    /// The send id of the last note that fired, for that click's beacon.
    pub last_sid: Option<String>,
    /// A moment (RFC 3339) the server did not grant (or did not answer for):
    /// the planner moves on to the next one instead of asking again.
    pub refused: Option<String>,
}

/// A note the server granted and the system holds.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedFilm {
    pub key: String,
    pub at: String,
    /// The slot's send id (contract §3.1).
    #[serde(default)]
    pub sid: Option<String>,
}

/// The note to hand the system.
#[derive(Clone, Debug, PartialEq)]
pub struct FilmNote {
    pub key: String,
    pub at: DateTime<Utc>,
    pub title: String,
    pub body: String,
    pub path: String,
    /// The granted slot's send id, for the click's beacon.
    pub sid: Option<String>,
}

fn parse_at(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

/// A planned note whose time has passed has fired: it moves into the
/// counts. Returns whether the memory changed.
pub fn settle(memory: &mut FilmMemory, now: DateTime<Utc>) -> bool {
    let Some(p) = memory.planned.clone() else {
        return false;
    };
    match parse_at(&p.at) {
        Some(at) if at <= now => {
            memory.planned = None;
            memory.last_fired = Some(p.at);
            memory.last_key = Some(p.key.clone());
            memory.last_sid = p.sid.clone();
            *memory.fired.entry(p.key).or_insert(0) += 1;
            true
        }
        Some(_) => false,
        None => {
            memory.planned = None;
            true
        }
    }
}

/// The film a click on the note names, and its send id: the planned one
/// once its time has come, else the last one that fired.
pub fn clicked(memory: &FilmMemory, now: DateTime<Utc>) -> Option<(String, Option<String>)> {
    memory
        .planned
        .as_ref()
        .filter(|p| parse_at(&p.at).is_some_and(|at| at <= now))
        .map(|p| (p.key.clone(), p.sid.clone()))
        .or_else(|| {
            memory
                .last_key
                .clone()
                .map(|k| (k, memory.last_sid.clone()))
        })
}

/// Whether a time of day may carry the note: outside the quiet hours, and
/// so is the moment its slot is asked for ([`SLOT_LEAD`] before).
fn open_at(t: NaiveTime) -> bool {
    !super::quiet(t) && !super::quiet(t - SLOT_LEAD)
}

/// When the note may fire on `day`: the reminder's time when the desktop's
/// own reminder does not ring that day, else 19:00; a time in the quiet
/// hours (or right at their end, see [`open_at`]) falls back to 19:00.
fn time_on(
    day: NaiveDate,
    reminder: Option<NaiveTime>,
    ringing: &BTreeSet<NaiveDate>,
) -> NaiveTime {
    let default = NaiveTime::from_hms_opt(DEFAULT_AT.0, DEFAULT_AT.1, 0).expect("valid time");
    match reminder {
        Some(t) if !ringing.contains(&day) && open_at(t) => t,
        _ => default,
    }
}

/// Whether a film may be named by a note at `fire`.
fn fits(c: &Candidate, fire: DateTime<Utc>, memory: &FilmMemory) -> bool {
    let left = c.duration - c.position;
    let Some(played) = DateTime::<Utc>::from_timestamp(c.updated, 0) else {
        return false;
    };
    let away = fire - played;
    c.on_disk
        && display_name(&c.file_name).is_some()
        && !c.watched
        && c.duration > 0.0
        && left >= MIN_LEFT_S
        && c.position >= MIN_IN_S
        && c.position / c.duration < WATCHED_SHARE
        && away >= MIN_AWAY
        && away <= MAX_AWAY
        && memory.fired.get(&c.key).copied().unwrap_or(0) < MAX_PER_FILM
}

/// The next note, if any: the first moment in the coming week that is free
/// of the 7-day rule, outside the quiet hours, in the future and not refused
/// by the server, with the most recently played film that fits it.
///
/// `local`: turns a local date and time into an instant (the computer's
/// zone; `None` for a time that does not exist there, a clock change).
/// `reminder`: the learner's reminder time; `ringing`: the local days the
/// desktop's own daily reminder fires.
pub fn plan(
    films: &[Candidate],
    memory: &FilmMemory,
    now: DateTime<Utc>,
    today: NaiveDate,
    local: impl Fn(NaiveDateTime) -> Option<DateTime<Utc>>,
    reminder: Option<NaiveTime>,
    ringing: &BTreeSet<NaiveDate>,
) -> Option<(Candidate, DateTime<Utc>)> {
    let free_from = memory
        .last_fired
        .as_deref()
        .and_then(parse_at)
        .map(|d| d + EVERY);
    let mut by_recent: Vec<&Candidate> = films.iter().collect();
    by_recent.sort_by_key(|c| std::cmp::Reverse(c.updated));
    let refused = memory.refused.as_deref().and_then(parse_at);
    for offset in 0..7 {
        let day = today + Duration::days(offset);
        let t = time_on(day, reminder, ringing);
        if !open_at(t) {
            continue;
        }
        let Some(fire) = local(day.and_time(t)) else {
            continue;
        };
        // A moment still ahead stays today's, however close, and one just
        // missed (the planner woke late, the computer slept) for
        // [`LATE_GRACE`]; one the server refused does not.
        if fire <= now - LATE_GRACE || free_from.is_some_and(|f| fire < f) || refused == Some(fire)
        {
            continue;
        }
        if let Some(c) = by_recent.iter().find(|c| fits(c, fire, memory)) {
            return Some(((*c).clone(), fire));
        }
    }
    None
}

/// "38 minutes left" / "1 h 15 min left": under an hour the exact minutes,
/// above it rounded to the nearest 5 (spec §6.1). The number comes first, so
/// a system that cuts a long title keeps it.
pub fn time_left(seconds: f64) -> String {
    let minutes = (seconds.max(0.0) / 60.0).floor() as u32;
    if minutes < 60 {
        return if minutes == 1 {
            "1 minute left".into()
        } else {
            format!("{minutes} minutes left")
        };
    }
    let rounded = (minutes + 2) / 5 * 5;
    let (h, m) = (rounded / 60, rounded % 60);
    if m == 0 {
        format!("{h} h left")
    } else {
        format!("{h} h {m} min left")
    }
}

/// The resume point as the Player writes it: 41:20 or 1:02:15.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).floor() as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The film's name as the note says it, `None` when nothing of a title is
/// left once the file name is cleaned ("-ep5.mkv", ""): such a film is never
/// named rather than "… left in  E5".
pub fn display_name(file_name: &str) -> Option<String> {
    let t = super::title::parse_title(file_name);
    (!t.title.trim().is_empty())
        .then(|| super::title::short_name(file_name).trim().to_owned())
        .filter(|n| !n.is_empty())
}

/// The note for a film (spec §6.1, final copy), with its granted slot's id.
pub fn note(c: &Candidate, at: DateTime<Utc>, sid: Option<String>) -> FilmNote {
    let name = display_name(&c.file_name).unwrap_or_else(|| c.file_name.trim().to_owned());
    let time = clock(c.position);
    let body = match c.words {
        0 => format!("Pick up at {time}, where you stopped."),
        1 => format!("You saved 1 word from it. Pick up at {time}."),
        n => format!("You saved {n} words from it. Pick up at {time}."),
    };
    FilmNote {
        key: c.key.clone(),
        at,
        title: format!("{} in {name}", time_left(c.duration - c.position)),
        body,
        path: format!("{PATH_PREFIX}{}", c.key),
        sid,
    }
}

/// What the planner does with the next note now.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Nothing to plan.
    Nothing,
    /// Ask the server for the slot now.
    AskNow,
    /// Wake at this moment to ask for it.
    WakeAt(DateTime<Utc>),
}

/// Whether the slot for a note firing at `fire` is asked now or later.
pub fn step(fire: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Step {
    match fire {
        None => Step::Nothing,
        Some(f) if f - SLOT_LEAD <= now => Step::AskNow,
        Some(f) => Step::WakeAt(f - SLOT_LEAD),
    }
}

/// Whether a note granted at `now` for `at` is shown at once rather than
/// handed to the system for later.
pub fn fire_now(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    at - now <= FIRE_NOW_WITHIN
}

/// The server's answer to a slot request: the send id when granted (a
/// granted answer without a well-formed id is granted with none), `None`
/// when refused or not understood.
pub fn granted(answer: &serde_json::Value) -> Option<Option<String>> {
    (answer.get("granted").and_then(serde_json::Value::as_bool) == Some(true)).then(|| {
        answer
            .get("sid")
            .and_then(serde_json::Value::as_str)
            .filter(|s| super::is_sid(s))
            .map(str::to_owned)
    })
}

/// The slot request's body (contract §3.1: topic at most 64 characters).
pub fn slot_request(key: &str) -> serde_json::Value {
    serde_json::json!({ "kind": SLOT_KIND, "topic": format!("film:{key}") })
}

/// The film key a click path names, when it is one (`resume::key_for`: 32
/// lower-case hex characters).
pub fn key_in_path(path: &str) -> Option<&str> {
    path.strip_prefix(PATH_PREFIX).filter(|k| {
        k.len() == 32
            && k.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const KEY_A: &str = "0123456789abcdef0123456789abcdef";
    const KEY_B: &str = "fedcba9876543210fedcba9876543210";

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    /// A computer in UTC, so local and UTC times read the same in the tests.
    fn local(n: NaiveDateTime) -> Option<DateTime<Utc>> {
        Utc.from_local_datetime(&n).single()
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn film(key: &str, played: &str) -> Candidate {
        Candidate {
            key: key.into(),
            file_name: "Dark.S01E04.720p.NF.WEBRip.mkv".into(),
            position: 2480.0,
            duration: 2480.0 + 38.0 * 60.0 + 20.0,
            watched: false,
            updated: utc(played).timestamp(),
            words: 12,
            on_disk: true,
        }
    }

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn the_note_reads_as_the_spec_writes_it() {
        let c = film(KEY_A, "2026-12-01T20:00:00Z");
        let n = note(&c, utc("2026-12-04T19:00:00Z"), None);
        assert_eq!(n.title, "38 minutes left in Dark S1 E4");
        assert_eq!(n.body, "You saved 12 words from it. Pick up at 41:20.");
        assert_eq!(n.path, format!("/player/continue/{KEY_A}"));
        let one = Candidate {
            words: 1,
            ..c.clone()
        };
        assert_eq!(
            note(&one, n.at, None).body,
            "You saved 1 word from it. Pick up at 41:20."
        );
        let none = Candidate { words: 0, ..c };
        assert_eq!(
            note(&none, n.at, None).body,
            "Pick up at 41:20, where you stopped."
        );
    }

    #[test]
    fn long_films_round_to_five_minutes_and_clocks_grow_hours() {
        assert_eq!(time_left(75.0 * 60.0), "1 h 15 min left");
        assert_eq!(time_left(77.0 * 60.0), "1 h 15 min left");
        assert_eq!(time_left(78.0 * 60.0), "1 h 20 min left");
        assert_eq!(time_left(119.0 * 60.0), "2 h left");
        assert_eq!(time_left(59.0 * 60.0 + 59.0), "59 minutes left");
        assert_eq!(time_left(60.0), "1 minute left");
        assert_eq!(clock(3735.4), "1:02:15");
        assert_eq!(clock(2480.0), "41:20");
        assert_eq!(clock(5.0), "0:05");
    }

    #[test]
    fn it_fires_at_the_reminder_time_on_a_quiet_reminder_day_else_at_seven() {
        let now = utc("2026-12-03T09:00:00Z");
        let films = [film(KEY_A, "2026-12-01T20:00:00Z")];
        let mem = FilmMemory::default();
        // Played on the 1st: 2 days away from the 3rd at 20:00.
        let ringing: BTreeSet<_> = [day("2026-12-03")].into();
        let (c, at) = plan(
            &films,
            &mem,
            now,
            day("2026-12-03"),
            local,
            Some(t(20, 0)),
            &ringing,
        )
        .unwrap();
        assert_eq!(c.key, KEY_A);
        // The 3rd: the reminder rings, so 19:00; but 19:00 on the 3rd is under 2 days away.
        assert_eq!(at, utc("2026-12-04T20:00:00Z"));
        // No reminder rings on the 4th either: 19:00 is not used then.
        let ringing: BTreeSet<_> = [day("2026-12-03"), day("2026-12-04")].into();
        let (_, at) = plan(
            &films,
            &mem,
            now,
            day("2026-12-03"),
            local,
            Some(t(20, 0)),
            &ringing,
        )
        .unwrap();
        assert_eq!(at, utc("2026-12-04T19:00:00Z"));
        // No reminder time known: 19:00.
        let (_, at) = plan(
            &films,
            &mem,
            now,
            day("2026-12-03"),
            local,
            None,
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(at, utc("2026-12-04T19:00:00Z"));
    }

    #[test]
    fn it_never_fires_in_the_quiet_hours() {
        let now = utc("2026-12-03T09:00:00Z");
        let films = [film(KEY_A, "2026-11-30T20:00:00Z")];
        let mem = FilmMemory::default();
        // 08:30 itself would ask for its slot at 08:28, still quiet.
        for late in [t(21, 30), t(23, 0), t(6, 0), t(8, 29), t(8, 30)] {
            let (_, at) = plan(
                &films,
                &mem,
                now,
                day("2026-12-03"),
                local,
                Some(late),
                &BTreeSet::new(),
            )
            .unwrap();
            assert_eq!(at, utc("2026-12-03T19:00:00Z"), "{late}");
        }
        let (_, at) = plan(
            &films,
            &mem,
            now,
            day("2026-12-03"),
            local,
            Some(t(8, 32)),
            &BTreeSet::new(),
        )
        .unwrap();
        // 08:32 today has passed (09:00 now): tomorrow at 08:32.
        assert_eq!(at, utc("2026-12-04T08:32:00Z"));
    }

    #[test]
    fn only_a_film_stopped_part_way_two_to_fourteen_days_ago_and_still_there() {
        let now = utc("2026-12-03T09:00:00Z");
        let mem = FilmMemory::default();
        let at = |films: &[Candidate]| {
            plan(
                films,
                &mem,
                now,
                day("2026-12-03"),
                local,
                None,
                &BTreeSet::new(),
            )
            .map(|(c, at)| (c.key, at))
        };
        let base = film(KEY_A, "2026-11-30T20:00:00Z");
        assert!(at(std::slice::from_ref(&base)).is_some());
        assert_eq!(
            at(&[Candidate {
                on_disk: false,
                ..base.clone()
            }]),
            None,
            "moved away"
        );
        assert_eq!(
            at(&[Candidate {
                watched: true,
                ..base.clone()
            }]),
            None,
            "watched"
        );
        assert_eq!(
            at(&[Candidate {
                position: 120.0,
                ..base.clone()
            }]),
            None,
            "barely started"
        );
        assert_eq!(
            at(&[Candidate {
                position: base.duration - 599.0,
                ..base.clone()
            }]),
            None,
            "under ten minutes left"
        );
        assert_eq!(
            at(&[Candidate {
                position: 9600.0,
                duration: 10_000.0,
                ..base.clone()
            }]),
            None,
            "past 95 %"
        );
        assert_eq!(
            at(&[Candidate {
                duration: 0.0,
                ..base.clone()
            }]),
            None
        );
        // Played 15 days ago: too long ago on every day ahead.
        assert_eq!(at(&[film(KEY_A, "2026-11-18T08:00:00Z")]), None);
        // Played 13 days ago: today at 19:00 is 13.5 days.
        assert_eq!(
            at(&[film(KEY_A, "2026-11-20T08:00:00Z")]),
            Some((KEY_A.into(), utc("2026-12-03T19:00:00Z")))
        );
        // Played an hour ago: two days on.
        assert_eq!(
            at(&[film(KEY_A, "2026-12-03T08:00:00Z")]),
            Some((KEY_A.into(), utc("2026-12-05T19:00:00Z")))
        );
    }

    #[test]
    fn the_most_recently_played_film_wins() {
        let now = utc("2026-12-03T09:00:00Z");
        let films = [
            film(KEY_A, "2026-11-25T20:00:00Z"),
            film(KEY_B, "2026-11-29T20:00:00Z"),
        ];
        let (c, _) = plan(
            &films,
            &FilmMemory::default(),
            now,
            day("2026-12-03"),
            local,
            None,
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(c.key, KEY_B);
    }

    #[test]
    fn once_a_week_for_all_films_and_twice_ever_per_film() {
        let now = utc("2026-12-03T09:00:00Z");
        let films = [film(KEY_A, "2026-11-30T20:00:00Z")];
        let mut mem = FilmMemory {
            planned: Some(PlannedFilm {
                key: KEY_B.into(),
                at: "2026-11-30T19:00:00Z".into(),
                sid: None,
            }),
            ..FilmMemory::default()
        };
        assert!(settle(&mut mem, now));
        assert_eq!(mem.last_fired.as_deref(), Some("2026-11-30T19:00:00Z"));
        assert_eq!(mem.fired.get(KEY_B), Some(&1));
        assert!(!settle(&mut mem, now), "nothing planned any more");
        assert_eq!(
            clicked(&mem, now).map(|(k, _)| k).as_deref(),
            Some(KEY_B),
            "a click after it fired"
        );
        // Fired on the 30th: nothing before the 7th at 19:00; the film is 7 days
        // old then, so it still fits.
        let (_, at) = plan(
            &films,
            &mem,
            now,
            day("2026-12-03"),
            local,
            None,
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(at, utc("2026-12-07T19:00:00Z"));
        // A film named twice already is never named again.
        mem.last_fired = None;
        mem.fired.insert(KEY_A.into(), 2);
        assert_eq!(
            plan(
                &films,
                &mem,
                now,
                day("2026-12-03"),
                local,
                None,
                &BTreeSet::new()
            ),
            None
        );
    }

    #[test]
    fn a_note_still_ahead_stays_planned() {
        let mut mem = FilmMemory {
            planned: Some(PlannedFilm {
                key: KEY_A.into(),
                at: "2026-12-05T19:00:00Z".into(),
                sid: None,
            }),
            ..FilmMemory::default()
        };
        assert!(!settle(&mut mem, utc("2026-12-03T09:00:00Z")));
        assert!(mem.planned.is_some());
        // Not fired yet: a click names no film (an older note's would be `last_key`).
        assert_eq!(clicked(&mem, utc("2026-12-03T09:00:00Z")), None);
        assert_eq!(
            clicked(&mem, utc("2026-12-05T19:00:01Z"))
                .map(|(k, _)| k)
                .as_deref(),
            Some(KEY_A),
            "fired, not settled yet"
        );
        let mut broken = FilmMemory {
            planned: Some(PlannedFilm {
                key: KEY_A.into(),
                at: "soon".into(),
                sid: None,
            }),
            ..FilmMemory::default()
        };
        assert!(settle(&mut broken, utc("2026-12-03T09:00:00Z")));
        assert_eq!(broken, FilmMemory::default());
    }

    #[test]
    fn a_moment_the_server_refused_is_skipped_and_the_next_day_taken() {
        let now = utc("2026-12-03T09:00:00Z");
        let films = [film(KEY_A, "2026-11-30T20:00:00Z")];
        let mem = FilmMemory {
            refused: Some("2026-12-03T19:00:00Z".into()),
            ..FilmMemory::default()
        };
        let (_, at) = plan(
            &films,
            &mem,
            now,
            day("2026-12-03"),
            local,
            None,
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(at, utc("2026-12-04T19:00:00Z"));
    }

    #[test]
    fn a_planner_waking_a_little_late_keeps_todays_moment() {
        // Woken 30 s before 19:00 (its slot was due at 18:58): still today.
        let now = utc("2026-12-03T18:59:30Z");
        let films = [film(KEY_A, "2026-11-30T20:00:00Z")];
        let (_, at) = plan(
            &films,
            &FilmMemory::default(),
            now,
            day("2026-12-03"),
            local,
            None,
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(at, utc("2026-12-03T19:00:00Z"));
        assert_eq!(step(Some(at), now), Step::AskNow);
    }

    #[test]
    fn a_moment_missed_by_minutes_is_still_asked_for_and_shown_at_once() {
        let films = [film(KEY_A, "2026-11-30T20:00:00Z")];
        let plan_at = |now| {
            plan(
                &films,
                &FilmMemory::default(),
                now,
                day("2026-12-03"),
                local,
                None,
                &BTreeSet::new(),
            )
            .map(|(_, at)| at)
        };
        // The Mac slept from 18:50 and woke at 19:04: 19:00 is still today's.
        let woke = utc("2026-12-03T19:04:00Z");
        let at = plan_at(woke).unwrap();
        assert_eq!(at, utc("2026-12-03T19:00:00Z"));
        assert_eq!(step(Some(at), woke), Step::AskNow);
        assert!(fire_now(at, woke), "shown now, not scheduled in the past");
        // Woke at 19:10: gone for today.
        assert_eq!(
            plan_at(utc("2026-12-03T19:10:00Z")),
            Some(utc("2026-12-04T19:00:00Z"))
        );
        // Granted two minutes ahead: handed to the system for its moment.
        assert!(!fire_now(at, utc("2026-12-03T18:58:00Z")));
        assert!(fire_now(at, utc("2026-12-03T18:59:40Z")));
    }

    #[test]
    fn a_film_with_no_name_left_is_never_named() {
        let now = utc("2026-12-03T09:00:00Z");
        for bad in ["", "   ", "-ep5.mkv"] {
            assert_eq!(display_name(bad), None, "{bad:?}");
        }
        assert_eq!(
            display_name("Dark.S01E04.720p.mkv").as_deref(),
            Some("Dark S1 E4")
        );
        let nameless = Candidate {
            file_name: "-ep5.mkv".into(),
            ..film(KEY_A, "2026-11-30T20:00:00Z")
        };
        assert_eq!(
            plan(
                &[nameless],
                &FilmMemory::default(),
                now,
                day("2026-12-03"),
                local,
                None,
                &BTreeSet::new()
            ),
            None
        );
    }

    #[test]
    fn the_slot_is_asked_two_minutes_before_and_only_a_grant_shows_the_note() {
        let fire = utc("2026-12-03T19:00:00Z");
        assert_eq!(step(None, fire), Step::Nothing);
        assert_eq!(
            step(Some(fire), utc("2026-12-03T12:00:00Z")),
            Step::WakeAt(utc("2026-12-03T18:58:00Z"))
        );
        assert_eq!(step(Some(fire), utc("2026-12-03T18:58:00Z")), Step::AskNow);
        let sid = "01JEXAMPLE7Q4M2K9D3V8N5B6C";
        assert_eq!(
            granted(&serde_json::json!({"granted": true, "sid": sid})),
            Some(Some(sid.to_owned()))
        );
        assert_eq!(
            granted(&serde_json::json!({"granted": true, "sid": "x"})),
            Some(None)
        );
        for no in [
            serde_json::json!({"granted": false, "reason": "day_cap"}),
            serde_json::json!({}),
            serde_json::Value::Null,
            serde_json::json!({"granted": "yes"}),
        ] {
            assert_eq!(granted(&no), None, "{no}");
        }
        let body = slot_request(KEY_A);
        assert_eq!(
            body,
            serde_json::json!({"kind": "film_left", "topic": format!("film:{KEY_A}")})
        );
        assert!(body["topic"].as_str().unwrap().len() <= 64);
    }

    #[test]
    fn a_fired_notes_click_carries_its_send_id() {
        let sid = "01JEXAMPLE7Q4M2K9D3V8N5B6C";
        let mut mem = FilmMemory {
            planned: Some(PlannedFilm {
                key: KEY_A.into(),
                at: "2026-12-03T19:00:00Z".into(),
                sid: Some(sid.into()),
            }),
            ..FilmMemory::default()
        };
        let after = utc("2026-12-03T19:05:00Z");
        assert_eq!(clicked(&mem, after), Some((KEY_A.into(), Some(sid.into()))));
        settle(&mut mem, after);
        assert_eq!(mem.last_sid.as_deref(), Some(sid));
        assert_eq!(clicked(&mem, after), Some((KEY_A.into(), Some(sid.into()))));
    }

    #[test]
    fn a_click_path_names_a_film_only_by_its_resume_key() {
        assert_eq!(
            key_in_path(&format!("/player/continue/{KEY_A}")),
            Some(KEY_A)
        );
        assert_eq!(key_in_path("/player/continue/"), None);
        assert_eq!(key_in_path("/player/continue/../../etc"), None);
        assert_eq!(
            key_in_path(&format!("/player/continue/{}", KEY_A.to_uppercase())),
            None
        );
        assert_eq!(key_in_path(&format!("/player/continue/{KEY_A}0")), None);
        assert_eq!(key_in_path("/words"), None);
    }
}
