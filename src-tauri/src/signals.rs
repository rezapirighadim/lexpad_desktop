//! What the server says about this account's messages (`GET
//! /me/message-signals`, the notifications contract of 3 Dec 2026 §3–§5):
//! whether a phone already rings the daily reminder, whether this computer
//! is the account's only install, whether a store review may be asked here,
//! and the cards of the surface ladder.
//!
//! The answer is read at start, every [`EVERY`] while the app runs and
//! before a reminder fires (`notify::yield_loop`), and kept for the run. On
//! an error, signed out, or before the first answer, every signal reads as
//! the safe default: the local reminder plan stands (a missing reminder is
//! worse than a double), come-back rows do not pop, and no review is asked.

use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::api::Api;

/// How long an answer is trusted before it is read again (contract §3).
pub const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// How long an answer is used at all while it cannot be read again (offline,
/// the server down): after that every signal is its safe default again, so a
/// phone that stopped ringing long ago never keeps this computer quiet.
pub const TRUST: Duration = Duration::from_secs(24 * 60 * 60);

/// `reviewAsk` (contract §4).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ReviewAsk {
    pub eligible: bool,
    /// `usage`, `cooldown`, `money` or `surface` when not eligible.
    pub reason: Option<String>,
}

/// `ladder` (contract §5); the window's cards read it through
/// `message_signals`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Ladder {
    pub phone_offer: bool,
    pub computer_offer: bool,
    pub extension_hint: bool,
    pub typed_this_week: u32,
    pub player_words: u32,
}

/// One answer, as the API sends it. Absent fields read as their safe default.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Signals {
    /// A phone of this account took the server's reminders and was seen in
    /// the last 3 days: the local daily reminder and streak nudge stay quiet.
    pub phone_takes_reminders: bool,
    /// Desktop apps are the account's only installs seen in 30 days: inbox
    /// rows of kind `comeback` pop up here too.
    pub desktop_only: bool,
    pub review_ask: ReviewAsk,
    pub ladder: Ladder,
}

/// Which build asks: the server keeps a 90-day review cooldown per surface.
pub fn surface() -> &'static str {
    if crate::config::MAS {
        return "mas";
    }
    #[cfg(windows)]
    if crate::msix::is_packaged() {
        return "msstore";
    }
    "desktop"
}

/// The last answer and when it came, for the run.
#[derive(Default)]
pub struct Cache {
    last: Mutex<Option<(Signals, DateTime<Utc>, String)>>,
}

impl Cache {
    /// The last answer for this account while it is younger than [`TRUST`]
    /// (the defaults without one).
    pub fn current(&self, account: &str) -> Signals {
        self.current_at(account, Utc::now())
    }

    pub fn current_at(&self, account: &str, now: DateTime<Utc>) -> Signals {
        self.last
            .lock()
            .ok()
            .and_then(|l| {
                l.as_ref()
                    .filter(|(_, at, who)| {
                        who == account
                            && now.signed_duration_since(*at).to_std().unwrap_or_default() < TRUST
                    })
                    .map(|(s, _, _)| s.clone())
            })
            .unwrap_or_default()
    }

    /// Whether the answer for this account is older than `max` (or missing).
    pub fn stale(&self, account: &str, max: Duration, now: DateTime<Utc>) -> bool {
        self.last
            .lock()
            .ok()
            .and_then(|l| {
                l.as_ref()
                    .filter(|(_, _, who)| who == account)
                    .map(|(_, at, _)| *at)
            })
            .is_none_or(|at| now.signed_duration_since(at).to_std().unwrap_or_default() >= max)
    }

    pub fn store(&self, account: &str, signals: Signals, now: DateTime<Utc>) {
        if let Ok(mut l) = self.last.lock() {
            *l = Some((signals, now, account.to_owned()));
        }
    }

    /// Forgets the answer (sign-out, another account).
    pub fn clear(&self) {
        if let Ok(mut l) = self.last.lock() {
            *l = None;
        }
    }
}

/// Reads the signals now. `None` signed out or on any failure: the caller
/// keeps what it had.
pub async fn fetch(api: &Api) -> Option<Signals> {
    let answer = api
        .request(
            reqwest::Method::GET,
            &format!("/me/message-signals?surface={}", surface()),
            None,
            false,
        )
        .await
        .ok()?;
    parse(answer)
}

/// An answer, or `None` when it is not an object (a 204, an old server).
pub fn parse(answer: serde_json::Value) -> Option<Signals> {
    answer
        .is_object()
        .then(|| serde_json::from_value(answer).ok())
        .flatten()
}

/// The signals for the account signed in now, read again when older than
/// `max`. Signed out: `None`.
pub async fn fresh(state: &crate::state::AppState, max: Duration) -> Option<Signals> {
    let user = state.api.user().await?;
    let now = Utc::now();
    if state.signals.stale(&user.id, max, now) {
        if let Some(s) = fetch(&state.api).await {
            state.signals.store(&user.id, s, now);
        }
    }
    Some(state.signals.current(&user.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn the_contract_answer_reads_in_full() {
        let s = parse(json!({
            "phoneTakesReminders": true,
            "desktopOnly": false,
            "reviewAsk": { "eligible": false, "reason": "cooldown" },
            "ladder": { "phoneOffer": true, "computerOffer": false, "extensionHint": false,
                        "typedThisWeek": 0, "playerWords": 12 }
        }))
        .unwrap();
        assert!(s.phone_takes_reminders);
        assert!(!s.desktop_only);
        assert_eq!(s.review_ask.reason.as_deref(), Some("cooldown"));
        assert!(s.ladder.phone_offer);
        assert_eq!(s.ladder.player_words, 12);
    }

    #[test]
    fn missing_or_strange_answers_read_as_the_safe_defaults() {
        // An older server that knows only part of it.
        let s = parse(json!({ "desktopOnly": true })).unwrap();
        assert!(s.desktop_only);
        assert!(!s.phone_takes_reminders, "the local plan stands");
        assert!(!s.review_ask.eligible, "no review asked");
        // A 204 or something that is not an object.
        assert_eq!(parse(serde_json::Value::Null), None);
        assert_eq!(parse(json!([1, 2])), None);
        // A field of the wrong type: the whole answer is not trusted.
        assert_eq!(parse(json!({ "phoneTakesReminders": "yes" })), None);
    }

    #[test]
    fn the_cache_is_per_account_and_goes_stale() {
        let c = Cache::default();
        let now = at("2026-12-03T10:00:00Z");
        assert!(c.stale("u1", EVERY, now));
        assert_eq!(c.current("u1"), Signals::default());
        let s = Signals {
            phone_takes_reminders: true,
            ..Signals::default()
        };
        c.store("u1", s.clone(), now);
        assert!(!c.stale("u1", EVERY, now + chrono::Duration::hours(5)));
        assert!(c.stale("u1", EVERY, now + chrono::Duration::hours(6)));
        assert_eq!(c.current_at("u1", now), s);
        // Fetches failing for a day: the old answer is no longer used.
        assert_eq!(c.current_at("u1", now + chrono::Duration::hours(23)), s);
        assert_eq!(
            c.current_at("u1", now + chrono::Duration::hours(24)),
            Signals::default(),
            "the local plan comes back"
        );
        // Another account signed in on this computer never reads it.
        assert!(c.stale("u2", EVERY, now));
        assert_eq!(c.current("u2"), Signals::default());
        c.clear();
        assert_eq!(c.current_at("u1", now), Signals::default());
    }

    #[test]
    fn each_build_names_its_own_surface() {
        // The dmg and the test runs here are "desktop"; the MAS build "mas".
        let s = surface();
        assert!(["desktop", "mas", "msstore"].contains(&s));
        if crate::config::MAS {
            assert_eq!(s, "mas");
        }
    }
}
