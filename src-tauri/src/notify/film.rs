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
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedFilm {
    pub key: String,
    pub at: String,
}

/// The note to hand the system.
#[derive(Clone, Debug, PartialEq)]
pub struct FilmNote {
    pub key: String,
    pub at: DateTime<Utc>,
    pub title: String,
    pub body: String,
    pub path: String,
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

/// The film a click on the note names: the planned one once its time has
/// come, else the last one that fired.
pub fn clicked_key(memory: &FilmMemory, now: DateTime<Utc>) -> Option<String> {
    memory
        .planned
        .as_ref()
        .filter(|p| parse_at(&p.at).is_some_and(|at| at <= now))
        .map(|p| p.key.clone())
        .or_else(|| memory.last_key.clone())
}

/// When the note may fire on `day`: the reminder's time when the desktop's
/// own reminder does not ring that day, else 19:00; a time in the quiet
/// hours falls back to 19:00.
fn time_on(
    day: NaiveDate,
    reminder: Option<NaiveTime>,
    ringing: &BTreeSet<NaiveDate>,
) -> NaiveTime {
    let default = NaiveTime::from_hms_opt(DEFAULT_AT.0, DEFAULT_AT.1, 0).expect("valid time");
    match reminder {
        Some(t) if !ringing.contains(&day) && !super::quiet(t) => t,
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
/// of the 7-day rule, outside the quiet hours and in the future, with the
/// most recently played film that fits it.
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
    for offset in 0..7 {
        let day = today + Duration::days(offset);
        let t = time_on(day, reminder, ringing);
        if super::quiet(t) {
            continue;
        }
        let Some(fire) = local(day.and_time(t)) else {
            continue;
        };
        if fire <= now + Duration::minutes(1) || free_from.is_some_and(|f| fire < f) {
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

/// The note for a film (spec §6.1, final copy).
pub fn note(c: &Candidate, at: DateTime<Utc>) -> FilmNote {
    let name = super::title::short_name(&c.file_name);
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
    }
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
        let n = note(&c, utc("2026-12-04T19:00:00Z"));
        assert_eq!(n.title, "38 minutes left in Dark S1 E4");
        assert_eq!(n.body, "You saved 12 words from it. Pick up at 41:20.");
        assert_eq!(n.path, format!("/player/continue/{KEY_A}"));
        let one = Candidate {
            words: 1,
            ..c.clone()
        };
        assert_eq!(
            note(&one, n.at).body,
            "You saved 1 word from it. Pick up at 41:20."
        );
        let none = Candidate { words: 0, ..c };
        assert_eq!(
            note(&none, n.at).body,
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
        for late in [t(21, 30), t(23, 0), t(6, 0), t(8, 29)] {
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
            Some(t(8, 30)),
            &BTreeSet::new(),
        )
        .unwrap();
        // 08:30 today has passed (09:00 now): tomorrow at 08:30.
        assert_eq!(at, utc("2026-12-04T08:30:00Z"));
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
            }),
            ..FilmMemory::default()
        };
        assert!(settle(&mut mem, now));
        assert_eq!(mem.last_fired.as_deref(), Some("2026-11-30T19:00:00Z"));
        assert_eq!(mem.fired.get(KEY_B), Some(&1));
        assert!(!settle(&mut mem, now), "nothing planned any more");
        assert_eq!(
            clicked_key(&mem, now).as_deref(),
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
            }),
            ..FilmMemory::default()
        };
        assert!(!settle(&mut mem, utc("2026-12-03T09:00:00Z")));
        assert!(mem.planned.is_some());
        // Not fired yet: a click names no film (an older note's would be `last_key`).
        assert_eq!(clicked_key(&mem, utc("2026-12-03T09:00:00Z")), None);
        assert_eq!(
            clicked_key(&mem, utc("2026-12-05T19:00:01Z")).as_deref(),
            Some(KEY_A),
            "fired, not settled yet"
        );
        let mut broken = FilmMemory {
            planned: Some(PlannedFilm {
                key: KEY_A.into(),
                at: "soon".into(),
            }),
            ..FilmMemory::default()
        };
        assert!(settle(&mut broken, utc("2026-12-03T09:00:00Z")));
        assert_eq!(broken, FilmMemory::default());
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
