//! The store's own rating dialog, in the two builds a store installed
//! (notifications contract 2026-12-03 §4, uiux spec §4):
//!
//! - the Mac App Store build: StoreKit's `requestReview` (`appstore.rs`,
//!   `LexpadStore.swift`);
//! - the Microsoft Store build: `StoreContext.RequestRateAndReviewAppAsync`
//!   (`windows_store`).
//!
//! The window decides the moment (its review rules: a session, a streak, a
//! film...) and calls `review_request`; the core asks the server whether this
//! account may be asked on this surface at all (`reviewAsk.eligible`: usage
//! only, 90 days per surface, no money event in 7 days, never filtered by
//! mood), records the ask (`POST /me/review-asks`, so the 90 days hold across
//! a reinstall) and only then opens the system's dialog. Nothing of ours is
//! drawn in front of it: no stars, no question first.
//!
//! The site's dmg and exe have no store listing their learners can review;
//! they answer `surface` here, and the window's Google Play card (for
//! learners who also use the Android app) is the web app's.

use serde::Serialize;
use serde_json::json;

use crate::state::AppState;

/// The longest moment name the server records (contract §4: `kind` is free
/// text of at most 16 characters; the list there grows with the clients).
pub const KIND_MAX: usize = 16;

/// Whether `kind` names a moment as the contract shapes it: 1 to
/// [`KIND_MAX`] ASCII letters (`session`, `firstCard`, `purchase`, …).
pub fn is_kind(kind: &str) -> bool {
    (1..=KIND_MAX).contains(&kind.len()) && kind.bytes().all(|b| b.is_ascii_alphabetic())
}

/// What `review_request` answers.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    /// The system's dialog was asked for.
    pub asked: bool,
    /// The surface that asked (`mas`, `msstore`, `desktop`).
    pub surface: &'static str,
    /// Why not (`signed_out`, `surface`, `usage`, `cooldown`, `money`,
    /// `offline`, `kind`), when not asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The store's answer, for the window's `review.result`: `accepted`,
    /// `dismissed` or `failed` from the Microsoft Store; `shown` from Apple,
    /// which never says whether its dialog appeared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<&'static str>,
}

fn not_asked(surface: &'static str, reason: &str) -> Answer {
    Answer {
        asked: false,
        surface,
        reason: Some(reason.to_owned()),
        outcome: None,
    }
}

/// Whether this build has a store dialog to open.
pub fn has_store_dialog(surface: &str) -> bool {
    matches!(surface, "mas" | "msstore")
}

/// Asks, when the server allows it. `kind` is the moment ([`is_kind`]).
pub async fn request(app: &tauri::AppHandle, state: &AppState, kind: &str) -> Answer {
    let surface = crate::signals::surface();
    if !is_kind(kind) {
        return not_asked(surface, "kind");
    }
    if !has_store_dialog(surface) {
        return not_asked(surface, "surface");
    }
    let Some(user) = state.api.user().await else {
        return not_asked(surface, "signed_out");
    };
    // Read now, not from the cache: an ask of a minute ago must count.
    let Some(signals) = crate::signals::fetch(&state.api).await else {
        return not_asked(surface, "offline");
    };
    state
        .signals
        .store(&user.id, signals.clone(), chrono::Utc::now());
    if !signals.review_ask.eligible {
        let reason = signals.review_ask.reason.unwrap_or_else(|| "usage".into());
        return not_asked(surface, &reason);
    }
    // Recorded first, so a crash in the dialog cannot ask again tomorrow.
    if state
        .api
        .request(
            reqwest::Method::POST,
            "/me/review-asks",
            Some(&json!({ "surface": surface, "kind": kind })),
            true,
        )
        .await
        .is_err()
    {
        return not_asked(surface, "offline");
    }
    let outcome = open_dialog(app).await;
    Answer {
        asked: true,
        surface,
        reason: None,
        outcome: Some(outcome),
    }
}

async fn open_dialog(app: &tauri::AppHandle) -> &'static str {
    #[cfg(all(feature = "mas", target_os = "macos"))]
    {
        let _ = app;
        match crate::appstore::request_review().await {
            Ok(()) => "shown",
            Err(_) => "failed",
        }
    }
    #[cfg(windows)]
    {
        windows_store::rate_and_review(app).await
    }
    #[cfg(not(any(all(feature = "mas", target_os = "macos"), windows)))]
    {
        let _ = app;
        "failed"
    }
}

#[cfg(windows)]
mod windows_store {
    use tauri::Manager;
    use windows::core::Interface;
    use windows::Services::Store::{StoreContext, StoreRateAndReviewStatus};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    use windows::Win32::UI::Shell::IInitializeWithWindow;

    /// The window the dialog belongs to: Lexpad's, else the Player.
    fn owner(app: &tauri::AppHandle) -> Option<isize> {
        [crate::main_window::LABEL, crate::player_window::LABEL]
            .iter()
            .find_map(|l| app.get_webview_window(l))
            .and_then(|w| w.hwnd().ok())
            .map(|h| h.0 as isize)
    }

    fn ask(owner: Option<isize>) -> windows::core::Result<StoreRateAndReviewStatus> {
        // The calling thread may not have joined COM yet; joining twice is harmless.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let context = StoreContext::GetDefault()?;
        // A desktop app names the window its Store dialog belongs to.
        if let Some(h) = owner {
            let init: IInitializeWithWindow = context.cast()?;
            unsafe { init.Initialize(HWND(h as *mut _))? };
        }
        let result = context.RequestRateAndReviewAppAsync()?.get()?;
        result.Status()
    }

    pub async fn rate_and_review(app: &tauri::AppHandle) -> &'static str {
        let owner = owner(app);
        match tauri::async_runtime::spawn_blocking(move || ask(owner)).await {
            Ok(Ok(StoreRateAndReviewStatus::Succeeded)) => "accepted",
            Ok(Ok(StoreRateAndReviewStatus::CanceledByUser)) => "dismissed",
            _ => "failed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_store_builds_open_a_store_dialog() {
        assert!(has_store_dialog("mas"));
        assert!(has_store_dialog("msstore"));
        // The site's dmg and exe: no listing their learners can review.
        assert!(!has_store_dialog("desktop"));
        assert!(!has_store_dialog("web"));
    }

    #[test]
    fn the_answer_says_why_not_without_an_outcome() {
        let a = serde_json::to_value(not_asked("desktop", "surface")).unwrap();
        assert_eq!(
            a,
            json!({ "asked": false, "surface": "desktop", "reason": "surface" })
        );
        let shown = serde_json::to_value(Answer {
            asked: true,
            surface: "mas",
            reason: None,
            outcome: Some("shown"),
        })
        .unwrap();
        assert_eq!(
            shown,
            json!({ "asked": true, "surface": "mas", "outcome": "shown" })
        );
    }

    #[test]
    fn every_moment_the_contract_names_is_taken_and_odd_ones_are_not() {
        for k in [
            "session",
            "streak",
            "mastered",
            "words",
            "aiRun",
            "purchase",
            "firstCard",
            "firstReview",
            "player",
            "card",
            "abcdefghijklmnop",
        ] {
            assert!(is_kind(k), "{k}");
        }
        for k in [
            "",
            "abcdefghijklmnopq",
            "first card",
            "a1",
            "a-b",
            "ünï",
            "../x",
        ] {
            assert!(!is_kind(k), "{k:?}");
        }
    }
}
