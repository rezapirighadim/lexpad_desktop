//! What the Player's line tools need from the core (spec
//! `uiux/2026-11-09-player-line-tools/spec.md` §6.3, §F): Say it back runs
//! the Web Speech API (`webkitSpeechRecognition`) inside the Player's own
//! webview, WKWebView on macOS and WebView2 on Windows. The core answers the
//! webview's microphone request for the Player window and Lexpad's window (Podcasts' Say it back, 27 Nov 2026), and opens the system's
//! privacy settings when the learner has said no. The Playback menu's line
//! tools are `app_menu`'s.

use serde::Deserialize;
use tauri::webview::{PermissionKind, PermissionResponse};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt as _;

/// The Player window's answer to its page asking for a device or a browser
/// permission (`player_window::build`). The microphone is allowed: the
/// learner chose Say it back, and the system's own prompts and settings
/// (Info.plist's usage strings, Privacy & Security, Windows' microphone
/// setting) still decide. Without this WebKit would draw a second alert of
/// its own after macOS's. Everything else is left to the webview's own rule,
/// as before: the Player asks for nothing else.
pub fn page_permission(kind: PermissionKind) -> PermissionResponse {
    match kind {
        PermissionKind::Microphone => PermissionResponse::Allow,
        _ => PermissionResponse::Default,
    }
}

/// Which privacy setting a Say it back problem row opens (§6.3): the page
/// names one of these, never an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrivacyPane {
    Microphone,
    Speech,
    /// Shadowing's "Dictation off" (uiux 2026-12-13-desktop-player-shadowing §4): WebKit's recogniser on the Mac
    /// is Apple's dictation service, switched on in Keyboard settings.
    Dictation,
}

/// System Settings › Privacy & Security › Microphone.
const MAC_MICROPHONE: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";
/// System Settings › Privacy & Security › Speech Recognition.
const MAC_SPEECH: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_SpeechRecognition";
/// System Settings › Keyboard › Dictation.
const MAC_DICTATION: &str = "x-apple.systempreferences:com.apple.preference.keyboard?Dictation";
/// Settings › Privacy & security › Microphone.
const WINDOWS_MICROPHONE: &str = "ms-settings:privacy-microphone";

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mac_url(pane: PrivacyPane) -> &'static str {
    match pane {
        PrivacyPane::Microphone => MAC_MICROPHONE,
        PrivacyPane::Speech => MAC_SPEECH,
        PrivacyPane::Dictation => MAC_DICTATION,
    }
}

/// Windows has no speech permission of its own for WebView2 (Microsoft's
/// online service does the work); only the microphone can be refused.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_url(pane: PrivacyPane) -> &'static str {
    match pane {
        PrivacyPane::Microphone | PrivacyPane::Speech | PrivacyPane::Dictation => {
            WINDOWS_MICROPHONE
        }
    }
}

/// The settings page for this system, if it has one.
fn privacy_url(pane: PrivacyPane) -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    return Some(mac_url(pane));
    #[cfg(windows)]
    return Some(windows_url(pane));
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = pane;
        None
    }
}

/// Say it back and Shadowing: "Open System Settings" / "Open Settings" (§6.3):
/// `invoke('player_open_privacy', { which: 'microphone' | 'speech' | 'dictation' })`.
#[tauri::command]
pub fn player_open_privacy(app: AppHandle, which: PrivacyPane) -> Result<(), String> {
    let url = privacy_url(which).ok_or("unavailable")?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

/// What the Mac says about speech recognition, for Shadowing's notices
/// (uiux 2026-12-13-desktop-player-shadowing §4): `permission` is Speech
/// Recognition's answer for Lexpad, `service` whether Apple's recogniser can
/// run now (false while Dictation is off). Reading it never asks the learner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SpeechAccess {
    pub permission: &'static str,
    pub service: Option<bool>,
}

/// `SFSpeechRecognizerAuthorizationStatus` as the page names it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn permission_name(status: isize) -> &'static str {
    match status {
        0 => "not-asked",
        1 => "refused",
        2 => "restricted",
        3 => "allowed",
        _ => "unknown",
    }
}

#[cfg(target_os = "macos")]
#[link(name = "Speech", kind = "framework")]
extern "C" {}

#[cfg(target_os = "macos")]
fn read_speech_access() -> Option<SpeechAccess> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    let class = AnyClass::get(c"SFSpeechRecognizer")?;
    // SAFETY: public Speech framework class methods. `authorizationStatus`
    // only reads; a recogniser made with `new` (the system's locale) is
    // released when `Retained` drops. Neither shows a prompt.
    unsafe {
        let status: isize = msg_send![class, authorizationStatus];
        let recogniser: Option<Retained<AnyObject>> = msg_send![class, new];
        let service = recogniser.as_deref().map(|r| {
            let available: Bool = msg_send![r, isAvailable];
            available.as_bool()
        });
        Some(SpeechAccess {
            permission: permission_name(status),
            service,
        })
    }
}

/// Shadowing asks this once a run: `invoke('player_speech_access')`. Null
/// where the system has no such answer (Windows: WebView2's recogniser has
/// no permission of its own).
#[tauri::command]
pub fn player_speech_access() -> Option<SpeechAccess> {
    #[cfg(target_os = "macos")]
    return read_speech_access();
    #[cfg(not(target_os = "macos"))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_microphone_is_allowed() {
        assert_eq!(
            page_permission(PermissionKind::Microphone),
            PermissionResponse::Allow
        );
        for kind in [
            PermissionKind::Camera,
            PermissionKind::DisplayCapture,
            PermissionKind::Geolocation,
            PermissionKind::Notifications,
            PermissionKind::ClipboardRead,
            PermissionKind::Other,
        ] {
            assert_eq!(
                page_permission(kind),
                PermissionResponse::Default,
                "{kind:?}"
            );
        }
    }

    #[test]
    fn the_page_names_a_pane_never_an_address() {
        let parse = |s: &str| serde_json::from_str::<PrivacyPane>(s);
        assert_eq!(parse("\"microphone\"").unwrap(), PrivacyPane::Microphone);
        assert_eq!(parse("\"speech\"").unwrap(), PrivacyPane::Speech);
        assert_eq!(parse("\"dictation\"").unwrap(), PrivacyPane::Dictation);
        for bad in [
            "\"camera\"",
            "\"Microphone\"",
            "\"ms-settings:privacy-microphone\"",
            "\"https://lexpad.app\"",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn each_pane_opens_exactly_its_allow_listed_page() {
        assert_eq!(
            mac_url(PrivacyPane::Microphone),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        );
        assert_eq!(
            mac_url(PrivacyPane::Speech),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_SpeechRecognition"
        );
        assert_eq!(
            windows_url(PrivacyPane::Microphone),
            "ms-settings:privacy-microphone"
        );
        assert_eq!(
            windows_url(PrivacyPane::Speech),
            "ms-settings:privacy-microphone"
        );
        assert_eq!(
            mac_url(PrivacyPane::Dictation),
            "x-apple.systempreferences:com.apple.preference.keyboard?Dictation"
        );
        assert_eq!(
            windows_url(PrivacyPane::Dictation),
            "ms-settings:privacy-microphone"
        );
        #[cfg(any(target_os = "macos", windows))]
        for pane in [
            PrivacyPane::Microphone,
            PrivacyPane::Speech,
            PrivacyPane::Dictation,
        ] {
            assert!(privacy_url(pane).is_some());
        }
    }

    #[test]
    fn speech_access_names_every_status() {
        assert_eq!(permission_name(0), "not-asked");
        assert_eq!(permission_name(1), "refused");
        assert_eq!(permission_name(2), "restricted");
        assert_eq!(permission_name(3), "allowed");
        assert_eq!(permission_name(9), "unknown");
        let json = serde_json::to_string(&SpeechAccess {
            permission: "allowed",
            service: Some(false),
        })
        .unwrap();
        assert_eq!(json, r#"{"permission":"allowed","service":false}"#);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_mac_answers_without_asking() {
        let access = player_speech_access().expect("an answer on the Mac");
        assert!(["not-asked", "refused", "restricted", "allowed", "unknown"]
            .contains(&access.permission));
    }
}
