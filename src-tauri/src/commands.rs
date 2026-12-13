//! What the windows (popup, panel, Settings) may ask of the core. Each window gets only the
//! commands its capability lists (capabilities/*.json). None of them returns
//! a token, and none of them opens an arbitrary address.

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::GlobalShortcutExt as _;
use tauri_plugin_opener::OpenerExt as _;

use crate::api::{Device, Failure, Surface};
use crate::auth::{self, Answer};
use crate::capture::{self, Capture, Permission, Via};
use crate::config;
use crate::main_window;
use crate::notify;
use crate::panel;
use crate::popup;
use crate::proxy;
use crate::settings::{remember, RecentWord};
use crate::state::AppState;
use crate::store::User;
use crate::word_queue::{NewWord, Pending, PickedIn, Saved, WordQueue};

/// The most a private note may hold, as the API allows.
const MAX_MEMO: usize = 500;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateDto {
    pub(crate) connected: bool,
    user: Option<User>,
    pub(crate) notebooks: Vec<Value>,
    /// Whether `notebooks` is the API's answer of this read. False when it is
    /// the copy kept from an earlier read (offline, a server error, or none
    /// yet after a cold start): an empty copy then says nothing about the
    /// account, so no window offers to set up a first notebook from it.
    pub(crate) notebooks_known: bool,
    pub(crate) notebook_id: Option<String>,
    capture: Option<Capture>,
    shortcut: String,
    permission: Permission,
    /// Accessibility was allowed in an earlier version and macOS dropped it
    /// with the update (see `settings::stale_accessibility`).
    permission_stale: bool,
    version: &'static str,
    /// `services` in the Mac App Store build: ⌘⇧L is the Services key there.
    #[serde(skip_serializing_if = "Option::is_none")]
    shortcut_via: Option<&'static str>,
    /// `app` in the Mac App Store build: signing in happens inside the app
    /// (signin_mas.rs), so the small windows never speak of a browser tab.
    #[serde(skip_serializing_if = "Option::is_none")]
    sign_in_via: Option<&'static str>,
    /// Whether that service is live yet this run (services_live.rs); `live` elsewhere.
    services: crate::services_live::ServiceState,
}

/// Reads the Accessibility permission, remembers the version that last had
/// it, and says whether a missing one was lost to an update.
fn accessibility_now(state: &AppState) -> (Permission, bool) {
    let now = capture::permission();
    let granted_in = state
        .settings
        .lock()
        .ok()
        .and_then(|s| s.accessibility_granted_in.clone());
    if now == Permission::Granted && granted_in.as_deref() != Some(config::VERSION) {
        let _ =
            state.update_settings(|s| s.accessibility_granted_in = Some(config::VERSION.into()));
    }
    (
        now,
        crate::settings::stale_accessibility(now, granted_in.as_deref(), config::VERSION),
    )
}

fn err(f: Failure) -> String {
    f.as_str().to_owned()
}

/// A refusal for a window: the failure word, or, for a daily number that
/// refused (`DailyLimit`, `CardsUsedUp`), a small JSON object with the word
/// and the numbers to say it (`{"failure": …, "notice": {…}}`; the windows'
/// `failureOf` and `noticeOf` read both).
fn refusal(api: &crate::api::Api, f: Failure, surface: Option<Surface>) -> String {
    if !matches!(f, Failure::DailyLimit | Failure::CardsUsedUp) {
        return err(f);
    }
    match api.limit_notice(surface.map_or("desktop", Surface::counter)) {
        Some(notice) => serde_json::json!({ "failure": f.as_str(), "notice": notice }).to_string(),
        None => err(f),
    }
}

/// Whether `id` is an API id (a ULID). A notebook id goes into an address,
/// so anything else from a window is refused before it gets there.
fn is_id(id: &str) -> bool {
    id.len() == 26
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
}

/// The longest headword the card looks up: `MAX_CHARS` in src/lib/text.ts
/// (the extension's rule), room for a seven-word phrase in long-word languages.
const MAX_LOOKUP_CHARS: usize = 90;

/// A headword the card may look up: not blank, not longer than the card allows.
fn lookup_headword_ok(headword: &str) -> bool {
    !headword.trim().is_empty() && headword.chars().count() <= MAX_LOOKUP_CHARS
}

/// Everything a window needs to draw itself. Reads the notebooks again each
/// time, falling back to the last list when offline.
impl StateDto {
    /// The signed-in account's id, when connected.
    pub(crate) fn user_id(&self) -> Option<String> {
        self.user.as_ref().map(|u| u.id.clone())
    }
}

#[tauri::command]
pub async fn state(app: AppHandle, state: State<'_, AppState>) -> Result<StateDto, String> {
    let user = state.api.user().await;
    let mut notebooks = Vec::new();
    let mut notebooks_known = false;
    let mut connected = user.is_some();
    if connected {
        match state.api.notebooks().await {
            Ok(list) => {
                *state.notebooks.lock().map_err(|_| "lock")? = list.clone();
                notebooks = list;
                notebooks_known = true;
            }
            Err(Failure::SignedOut) => {
                connected = false;
                let _ = app.emit("session:changed", ());
            }
            Err(_) => notebooks = state.notebooks.lock().map_err(|_| "lock")?.clone(),
        }
    }
    let settings = state.settings.lock().map_err(|_| "lock")?.clone();
    // The learner's choice, else the account's default notebook, else the first.
    let notebook_id = settings
        .notebook_id
        .filter(|id| notebooks.iter().any(|n| n["id"] == *id.as_str()))
        .or_else(|| {
            notebooks
                .iter()
                .find(|n| n["isDefault"] == true)
                .or_else(|| notebooks.first())
                .and_then(|n| n["id"].as_str().map(str::to_owned))
        });
    let capture = state.capture.lock().map_err(|_| "lock")?.clone();
    let (permission, permission_stale) = accessibility_now(&state);
    Ok(StateDto {
        connected,
        user: if connected { user } else { None },
        notebooks,
        notebooks_known,
        notebook_id,
        capture,
        shortcut: settings.shortcut,
        permission,
        permission_stale,
        version: config::VERSION,
        shortcut_via: config::MAS.then_some("services"),
        sign_in_via: config::MAS.then_some("app"),
        services: services_now(),
    })
}

/// Where the Services entry stands (always live outside the Mac App Store build).
fn services_now() -> crate::services_live::ServiceState {
    #[cfg(target_os = "macos")]
    {
        crate::services_macos::live()
    }
    #[cfg(not(target_os = "macos"))]
    {
        crate::services_live::ServiceState::Live
    }
}

/// Where the popup's word came from, for the activity headers (api.rs
/// `Surface`): the capture that opened it says. A shortcut that found no
/// selection opens the popup with an empty capture (`Via::None`) and the
/// word is typed there, so that is the shortcut too. The clipboard is only
/// the shortcut's second way of reading a selection, never a feature of its
/// own, so it is the shortcut as well. No capture at all: nothing is said.
pub fn surface_of(capture: Option<&Capture>) -> Option<Surface> {
    capture.map(|c| match c.via {
        Via::Accessibility | Via::Clipboard | Via::None => Surface::Shortcut,
        Via::Service => Surface::Services,
        Via::Typed => Surface::Tray,
    })
}

/// The surface of a lookup or an add: the video player says where in it
/// the word was picked (`from`, `subtitles` | `transcript`), and that wins;
/// without it, it is the popup's, from its capture. Any other `from` is
/// refused before the command runs (it does not deserialize), so a window
/// can never name a surface of its own.
pub fn surface_for(from: Option<PickedIn>, capture: Option<&Capture>) -> Option<Surface> {
    match from {
        Some(p) => Some(p.surface()),
        None => surface_of(capture),
    }
}

fn call_surface(state: &AppState, from: Option<PickedIn>) -> Option<Surface> {
    let capture = state.capture.lock().ok().and_then(|c| c.clone());
    surface_for(from, capture.as_ref())
}

#[tauri::command]
pub async fn lookup(
    state: State<'_, AppState>,
    notebook_id: String,
    headword: String,
    hint: Option<String>,
    from: Option<PickedIn>,
) -> Result<Value, String> {
    if !is_id(&notebook_id) || !lookup_headword_ok(&headword) {
        return Err(err(Failure::Error));
    }
    let hint = hint.map(|h| capture::clip(&h, 200));
    let surface = call_surface(&state, from);
    state
        .api
        .lookup(&notebook_id, &headword, hint.as_deref(), surface)
        .await
        .map_err(|f| refusal(&state.api, f, surface))
}

/// Adds one word. The card is the API's own shape (WordCreate); the popup
/// composed it from the meaning card, the sentence and the private note.
#[tauri::command]
pub async fn add_word(
    app: AppHandle,
    state: State<'_, AppState>,
    notebook_id: String,
    word: Value,
    from: Option<PickedIn>,
) -> Result<String, String> {
    let Some(obj) = word.as_object() else {
        return Err(err(Failure::Error));
    };
    let headword_ok = obj
        .get("headword")
        .and_then(Value::as_str)
        .is_some_and(|h| !h.trim().is_empty());
    let memo_ok = obj
        .get("memo")
        .is_none_or(|m| m.as_str().is_some_and(|m| m.chars().count() <= MAX_MEMO));
    if !is_id(&notebook_id) || !headword_ok || !memo_ok {
        return Err(err(Failure::Error));
    }
    let surface = call_surface(&state, from);
    let id = state
        .api
        .add_word(&notebook_id, &word, surface)
        .await
        .map_err(|f| refusal(&state.api, f, surface))?;
    // Remembered for the panel's "Added from this computer" list.
    if let Some(user) = state.api.user().await {
        let added = RecentWord {
            id: id.clone(),
            headword: obj
                .get("headword")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned(),
            notebook_id,
            user_id: user.id,
            added_at: now_ms(),
        };
        if state
            .update_settings(|s| s.recent = remember(&s.recent, added))
            .is_ok()
        {
            let _ = app.emit("recent:changed", ());
        }
    }
    Ok(id)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[tauri::command]
pub fn set_notebook(
    app: AppHandle,
    state: State<'_, AppState>,
    notebook_id: String,
) -> Result<(), String> {
    if !is_id(&notebook_id) {
        return Err(err(Failure::Error));
    }
    state.update_settings(|s| s.notebook_id = Some(notebook_id))?;
    let _ = app.emit("settings:changed", ());
    Ok(())
}

/// Signs in through the browser (auth.rs): opens the connect page, waits for
/// the learner to allow it, trades the code. Ends with who is signed in.
#[tauri::command]
pub async fn connect(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
    provider: Option<String>,
) -> Result<User, String> {
    // The Mac App Store copy signs in inside the app (signin_mas.rs).
    #[cfg(all(feature = "mas", target_os = "macos"))]
    if config::MAS {
        let user = connect_in_app(
            &app,
            &state,
            &window,
            auth::Provider::parse(provider.as_deref()),
        )
        .await?;
        open_setup_if_no_notebook(&app, &state, window.label()).await;
        return Ok(user);
    }
    let pkce = auth::new_pkce();
    let st = auth::new_state();
    // The Mac copies: the browser comes back to the `lexpad` scheme (auth.rs,
    // RFC 8252 §7.1; the Mac App Store copy may not listen on a port). A run
    // without a bundle that registers it (development) and Windows: loopback.
    #[cfg(target_os = "macos")]
    let use_scheme = crate::signin_macos::scheme_registered();
    #[cfg(not(target_os = "macos"))]
    let use_scheme = false;
    let (redirect, wait) = if use_scheme {
        (
            auth::APP_REDIRECT.to_owned(),
            auth::Wait::Scheme(state.scheme_wait.begin(&st, &pkce.verifier)),
        )
    } else {
        let (listener, port) = auth::listen().await.map_err(|_| err(Failure::Error))?;
        (auth::redirect_uri(port), auth::Wait::Loopback(listener))
    };
    let url = auth::connect_url(
        config::APP_ORIGIN,
        &redirect,
        &st,
        &pkce.challenge,
        auth::Provider::parse(provider.as_deref()),
    );

    // A new request replaces any earlier one still waiting.
    let cancel = Arc::new(tokio::sync::Notify::new());
    if let Some(old) = state
        .connect_cancel
        .lock()
        .map_err(|_| "lock")?
        .replace(cancel.clone())
    {
        old.notify_one();
    }
    if app.opener().open_url(url, None::<&str>).is_err() {
        state.scheme_wait.end(&st);
        return Err(err(Failure::Error));
    }

    let answer = tokio::time::timeout(auth::CONNECT_TIMEOUT, auth::wait(wait, &st, &cancel)).await;
    state.scheme_wait.end(&st);
    *state.connect_cancel.lock().map_err(|_| "lock")? = None;
    let code = match answer {
        Ok(Some(Answer::Code(code))) => code,
        Ok(Some(Answer::Denied)) => return Err("cancelled".into()),
        Ok(None) => return Err("cancelled".into()),
        Err(_) => return Err("timeout".into()),
    };
    let user = trade_code(&app, &state, &code, &pkce.verifier, &redirect).await?;
    open_setup_if_no_notebook(&app, &state, window.label()).await;
    Ok(user)
}

/// The Mac App Store copy's sign-in (signin_mas.rs, App Review Guideline 4):
/// Apple's own sheet for Apple, else the connect page in
/// ASWebAuthenticationSession's sheet over the window that asked. Cancel in
/// the window (`cancel_connect`), a newer sign-in and CONNECT_TIMEOUT end the
/// sheet; the learner closing it is "cancelled", as in the browser.
#[cfg(all(feature = "mas", target_os = "macos"))]
async fn connect_in_app(
    app: &AppHandle,
    state: &AppState,
    window: &tauri::Window,
    provider: Option<auth::Provider>,
) -> Result<User, String> {
    use crate::signin_mas;
    let anchor = signin_mas::anchor_of(window);
    let cancel = Arc::new(tokio::sync::Notify::new());
    if let Some(old) = state
        .connect_cancel
        .lock()
        .map_err(|_| "lock")?
        .replace(cancel.clone())
    {
        old.notify_one();
    }
    let result = async {
        if provider == Some(auth::Provider::Apple) {
            match sign_in_with_apple(state, anchor, &cancel).await {
                AppleOutcome::SignedIn(user) => {
                    signed_in(app);
                    return Ok(user);
                }
                AppleOutcome::Ended(word) => return Err(word),
                // Apple's sheet or the API refused: the connect page, with
                // Apple asked for, still inside the app.
                AppleOutcome::Refused => {}
            }
        }
        let pkce = auth::new_pkce();
        let st = auth::new_state();
        let url = auth::connect_url(
            config::APP_ORIGIN,
            auth::APP_REDIRECT,
            &st,
            &pkce.challenge,
            provider,
        );
        let scheme = auth::APP_REDIRECT.split(':').next().unwrap_or_default();
        let end = tokio::select! {
            end = tokio::time::timeout(auth::CONNECT_TIMEOUT, signin_mas::web(&url, scheme, anchor)) => end,
            () = cancel.notified() => {
                signin_mas::cancel_web();
                return Err("cancelled".to_owned());
            }
        };
        let raw = match end {
            Ok(auth::SheetEnd::Done(raw)) => raw,
            Ok(auth::SheetEnd::Cancelled) => return Err("cancelled".to_owned()),
            Ok(auth::SheetEnd::Failed(why)) => {
                log::warn!("the sign-in sheet failed: {why}");
                return Err(err(Failure::Error));
            }
            Err(_) => {
                signin_mas::cancel_web();
                return Err("timeout".to_owned());
            }
        };
        match auth::answer_from_callback(&raw, &st) {
            Some(Answer::Code(code)) => {
                trade_code(app, state, &code, &pkce.verifier, auth::APP_REDIRECT).await
            }
            Some(Answer::Denied) => Err("cancelled".to_owned()),
            None => Err(err(Failure::Error)),
        }
    }
    .await;
    if let Ok(mut c) = state.connect_cancel.lock() {
        if c.as_ref().is_some_and(|c| Arc::ptr_eq(c, &cancel)) {
            *c = None;
        }
    }
    result
}

#[cfg(all(feature = "mas", target_os = "macos"))]
enum AppleOutcome {
    SignedIn(User),
    /// Cancelled, offline or timed out: the window's word for it.
    Ended(String),
    /// Apple's sheet or the API refused; the connect page may still work.
    Refused,
}

/// Apple's own sheet, then `POST /auth/apple` with its identity token and
/// the nonce whose hash Apple signed into it.
#[cfg(all(feature = "mas", target_os = "macos"))]
async fn sign_in_with_apple(
    state: &AppState,
    anchor: usize,
    cancel: &tokio::sync::Notify,
) -> AppleOutcome {
    use crate::signin_mas;
    let nonce = auth::apple_nonce();
    let end = tokio::select! {
        end = tokio::time::timeout(auth::CONNECT_TIMEOUT, signin_mas::apple(&nonce.hash, anchor)) => end,
        () = cancel.notified() => {
            signin_mas::cancel_apple();
            return AppleOutcome::Ended("cancelled".into());
        }
    };
    let text = match end {
        Ok(auth::SheetEnd::Done(text)) => text,
        Ok(auth::SheetEnd::Cancelled) => return AppleOutcome::Ended("cancelled".into()),
        Ok(auth::SheetEnd::Failed(why)) => {
            log::warn!("Sign in with Apple's sheet failed: {why}");
            return AppleOutcome::Refused;
        }
        Err(_) => {
            signin_mas::cancel_apple();
            return AppleOutcome::Ended("timeout".into());
        }
    };
    let Some(credential) = auth::AppleCredential::parse(&text) else {
        return AppleOutcome::Refused;
    };
    let Ok(device) = this_device(state) else {
        return AppleOutcome::Refused;
    };
    match state
        .api
        .sign_in_with_apple(&credential, &nonce.value, &device)
        .await
    {
        Ok(user) => AppleOutcome::SignedIn(user),
        Err(Failure::Offline) => AppleOutcome::Ended(err(Failure::Offline)),
        Err(_) => AppleOutcome::Refused,
    }
}

/// Signed in from the Player, the card, the panel or Settings (or after a
/// restart) with an account that has no notebook yet: Lexpad's window opens
/// on its first run (the two languages and a first word), the only place a
/// notebook is made (`launch::opens_setup_after_sign_in`). Says whether it did.
async fn open_setup_if_no_notebook(app: &AppHandle, state: &AppState, caller: &str) -> bool {
    if !crate::launch::opens_setup_after_sign_in(caller, Some(0)) {
        return false;
    }
    let count = state.api.notebooks().await.ok().map(|list| list.len());
    if !crate::launch::opens_setup_after_sign_in(caller, count) {
        return false;
    }
    popup::hide(app);
    panel::hide(app, false);
    crate::open_web(app, None);
    true
}

/// Trades a one-time code and its verifier for this app's own session, and
/// tells the windows: who signed in, and the words saved before go now.
async fn trade_code(
    app: &AppHandle,
    state: &AppState,
    code: &str,
    verifier: &str,
    redirect: &str,
) -> Result<User, String> {
    let device = this_device(state)?;
    let user = state
        .api
        .exchange_code(code, verifier, redirect, &device)
        .await
        .map_err(err)?;
    signed_in(app);
    Ok(user)
}

/// This computer, as a sign-in names it to the API.
fn this_device(state: &AppState) -> Result<Device, String> {
    let device_id = state.settings.lock().map_err(|_| "lock")?.device_id.clone();
    Ok(Device {
        platform: "desktop",
        device_id,
        device_name: config::device_name().into(),
        app_version: config::VERSION.into(),
    })
}

/// A session was just opened: the windows hear it, and the words saved
/// before signing in go to the account now.
fn signed_in(app: &AppHandle) {
    let _ = app.emit("session:changed", ());
    flush_words(app);
}

/// A Mac copy's sign-in begun before Lexpad was quit, answered by the
/// browser after macOS started Lexpad again for `lexpad://auth/callback`
/// (auth::Delivered::Resume): the code is traded with the verifier kept for
/// it, and Lexpad's window opens signed in.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn resume_sign_in(app: AppHandle, code: String, verifier: String) {
    tauri::async_runtime::spawn(async move {
        let Some(state) = app.try_state::<AppState>() else {
            return;
        };
        match trade_code(&app, &state, &code, &verifier, auth::APP_REDIRECT).await {
            // A new account goes to its first run, as a sign-in that did not
            // need the restart does; any other opens Lexpad's window signed in.
            Ok(_) => {
                if !open_setup_if_no_notebook(&app, &state, crate::launch::RESUMED).await {
                    crate::open_web(&app, None);
                }
            }
            Err(e) => log::warn!("the sign-in begun before Lexpad was quit failed: {e}"),
        }
    });
}

/// Sends the words waiting on this computer (`word_queue`), in the
/// background, and tells the windows how many still wait.
pub fn flush_words(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let (Some(state), Some(queue)) =
            (app.try_state::<AppState>(), app.try_state::<WordQueue>())
        else {
            return;
        };
        let chosen = state
            .settings
            .lock()
            .ok()
            .and_then(|s| s.notebook_id.clone());
        let (sent, waiting) = queue.flush(&state.api, chosen.as_deref()).await;
        if sent > 0 {
            let _ = app.emit("words:pending", waiting);
        }
    });
}

#[tauri::command]
pub fn cancel_connect(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(cancel) = state.connect_cancel.lock().map_err(|_| "lock")?.take() {
        cancel.notify_one();
    }
    Ok(())
}

/// Signs out: the session is revoked on the server and forgotten here.
#[tauri::command]
pub async fn disconnect(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let user = state.api.user().await;
    state.api.sign_out().await;
    state.update_settings(|s| {
        s.notebook_id = None;
        // Signing out forgets what this account added from here.
        if let Some(user) = &user {
            s.recent.retain(|w| w.user_id != user.id);
        }
        // ...and its reminders: their counts and words are this learner's.
        s.reminder_plan.clear();
        s.reminder_plan_account = None;
        // A granted film note goes with them (it needs the account's budget).
        s.film_note.planned = None;
    })?;
    state.signals.clear();
    // The system's copies too: with no plan kept, the planner leaves the
    // system alone (an update from 0.3.x), so the sign-out clears them here.
    tauri::async_runtime::spawn_blocking(notify::silence)
        .await
        .ok();
    state.notebooks.lock().map_err(|_| "lock")?.clear();
    let _ = app.emit("session:changed", ());
    Ok(())
}

#[tauri::command]
pub fn hide_popup(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    *state.capture.lock().map_err(|_| "lock")? = None;
    popup::hide(&app);
    Ok(())
}

/// Sizes the popup to its content, inside the work area.
#[tauri::command]
pub fn fit_popup(app: AppHandle, height: f64) -> Result<(), String> {
    if !height.is_finite() {
        return Err(err(Failure::Error));
    }
    popup::fit(&app, height).map_err(|e| e.to_string())
}

/// Whether the app may read selections; with `request`, also asks macOS to
/// list it under Accessibility (the system shows its own prompt).
#[tauri::command]
pub fn accessibility(state: State<'_, AppState>, request: bool) -> Permission {
    if request && capture::permission() == Permission::Missing {
        capture::request_permission();
    }
    accessibility_now(&state).0
}

#[tauri::command]
pub fn open_accessibility_settings(app: AppHandle) -> Result<(), String> {
    // Make sure the app is in the list before opening it.
    capture::request_permission();
    if let Some(url) = capture::permission_settings_url() {
        app.opener()
            .open_url(url, None::<&str>)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDto {
    shortcut: String,
    start_on_login: bool,
    open_on_launch: bool,
    open_in_browser: bool,
    development_build: bool,
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<SettingsDto, String> {
    let s = state.settings.lock().map_err(|_| "lock")?;
    Ok(SettingsDto {
        shortcut: s.shortcut.clone(),
        start_on_login: s.start_on_login,
        open_on_launch: s.open_on_launch,
        open_in_browser: s.open_in_browser,
        development_build: config::is_development_build(),
    })
}

/// Changes the shortcut. The new one is registered first; if the system
/// refuses it (another app holds it), the old one stays and the window says so.
#[tauri::command]
pub fn set_shortcut(
    app: AppHandle,
    state: State<'_, AppState>,
    shortcut: String,
) -> Result<String, String> {
    let old = state.settings.lock().map_err(|_| "lock")?.shortcut.clone();
    if shortcut == old || config::MAS {
        // The Mac App Store build's key is the Services menu's, set in
        // System Settings, never here.
        return Ok(old);
    }
    let gs = app.global_shortcut();
    gs.register(shortcut.as_str())
        .map_err(|_| "taken".to_owned())?;
    let _ = gs.unregister(old.as_str());
    state.update_settings(|s| s.shortcut = shortcut.clone())?;
    let _ = app.emit("settings:changed", ());
    Ok(shortcut)
}

#[tauri::command]
pub fn set_start_on_login(
    app: AppHandle,
    state: State<'_, AppState>,
    on: bool,
) -> Result<bool, String> {
    state.update_settings(|s| s.start_on_login = on)?;
    crate::apply_start_on_login(&app, on);
    Ok(on)
}

#[tauri::command]
pub fn open_settings(app: AppHandle) {
    popup::hide(&app);
    panel::hide(&app, false);
    crate::open_desktop_settings(&app);
}

/* ------------------------------------------------------------- panel */

/// The words added from this computer to the signed-in account, newest first.
#[tauri::command]
pub async fn recent(state: State<'_, AppState>) -> Result<Vec<RecentWord>, String> {
    let Some(user) = state.api.user().await else {
        return Ok(Vec::new());
    };
    let settings = state.settings.lock().map_err(|_| "lock")?;
    Ok(settings
        .recent
        .iter()
        .filter(|w| w.user_id == user.id)
        .cloned()
        .collect())
}

/// The panel's "Add a word" box: the card opens for the typed text, from
/// where the panel was, exactly as for a selection (a phrase is looked up,
/// a whole sentence offers its words to pick from).
#[tauri::command]
pub fn panel_add(app: AppHandle, text: String) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(err(Failure::Error));
    }
    let mut typed = Capture::empty(capture::permission(), None);
    typed.text = Some(capture::clip(text, capture::MAX_TEXT));
    typed.via = Via::Typed;
    typed.anchor = panel::last_icon();
    panel::hide(&app, false);
    popup::open(&app, typed);
    Ok(())
}

#[tauri::command]
pub fn hide_panel(app: AppHandle) {
    panel::hide(&app, true);
}

/// Sizes the panel to its content.
#[tauri::command]
pub fn fit_panel(app: AppHandle, height: f64) -> Result<(), String> {
    if !height.is_finite() {
        return Err(err(Failure::Error));
    }
    panel::fit(&app, height).map_err(|e| e.to_string())
}

/// Opens the web app in the browser: its home, or one word's page. The
/// address is always built here from APP_ORIGIN; a window passes at most an id.
#[tauri::command]
pub fn open_web(app: AppHandle, word_id: Option<String>) -> Result<(), String> {
    if word_id.as_deref().is_some_and(|id| !is_id(id)) {
        return Err(err(Failure::Error));
    }
    panel::hide(&app, false);
    crate::open_web(&app, word_id.as_deref());
    Ok(())
}

/// Whether the account signed in has ever used a Lexpad phone app, for the
/// panel's "Lexpad on your phone…" / "Lexpad everywhere…" row
/// (`everywhere::phone_used`). False signed out, where the panel has no row.
/// The tray's right-click menu is put in step with the same answer.
#[tauri::command]
pub async fn phone_used(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    let used = crate::everywhere::phone_used(&state).await;
    crate::tray::set_everywhere(&app, used);
    Ok(used.unwrap_or(false))
}

/// The panel's Lexpad everywhere row: puts the panel away and opens Settings
/// → Lexpad everywhere (`everywhere::open`). The address is built in the core.
#[tauri::command]
pub fn open_everywhere(app: AppHandle) -> Result<(), String> {
    panel::hide(&app, false);
    crate::everywhere::open(&app);
    Ok(())
}

/// The panel's "Watch a video…" row (spec A2): puts the panel away and opens
/// the Player through the tray, to play `file_id` (its Continue form, an id
/// from `media_recent`) or to the Open panel (the core's with no film open:
/// the film window only for a chosen film).
#[tauri::command]
pub fn panel_watch(app: AppHandle, file_id: Option<String>) -> Result<(), String> {
    panel::hide(&app, false);
    let pick = file_id.is_none();
    crate::player_window::open_through(&app, pick, file_id, Some(crate::player_window::Door::Tray))
}

/// The shortcut card asks whether its video-app hint is due for the app in
/// front (spec A5). The core decides and records it in one step; the answer
/// is the app's name for the card, or None.
#[tauri::command]
pub async fn video_hint(
    state: State<'_, AppState>,
    app_name: String,
) -> Result<Option<String>, String> {
    let signed_in = state.api.user().await.is_some();
    let mut claimed = None;
    state.update_settings(|s| {
        claimed =
            crate::video_hint::claim(&mut s.video_hint, &app_name, signed_in, chrono::Utc::now());
    })?;
    Ok(claimed.map(str::to_string))
}

/// The hint's "Open…": the card goes, and the Open panel shows (the core's
/// with no film open); the film window opens only for a chosen film.
#[tauri::command]
pub fn open_player_pick(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    *state.capture.lock().map_err(|_| "lock")? = None;
    popup::hide(&app);
    crate::player_window::open_through(
        &app,
        true,
        None,
        Some(crate::player_window::Door::PopupHint),
    )
}

/// The longest report payload the popup may hand over: the card's text,
/// capped there, as base64url. Anything longer is not from the card.
const MAX_REPORT_FRAGMENT: usize = 8192;

/// Whether a report payload is what the popup builds: base64url and nothing
/// else, so it cannot carry a path, a query or another fragment.
fn is_report_fragment(fragment: &str) -> bool {
    !fragment.is_empty()
        && fragment.len() <= MAX_REPORT_FRAGMENT
        && fragment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Report on the card's AI-written meaning: puts the card away and opens the
/// web app's report page with what it showed.
#[tauri::command]
pub fn open_report(
    app: AppHandle,
    state: State<'_, AppState>,
    fragment: String,
) -> Result<(), String> {
    if !is_report_fragment(&fragment) {
        return Err(err(Failure::Error));
    }
    *state.capture.lock().map_err(|_| "lock")? = None;
    popup::hide(&app);
    crate::open_report(&app, &fragment);
    Ok(())
}

/// The limit message's "See Pro": puts the card away and opens Settings →
/// Plan in Lexpad's window. Never a web page: the Plan page sells in the way
/// this copy may (Paddle in the dmg and Windows builds, Apple's in-app
/// purchase in the Mac App Store's, Guideline 3.1.1).
#[tauri::command]
pub fn open_plan(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    *state.capture.lock().map_err(|_| "lock")? = None;
    popup::hide(&app);
    crate::main_window::open(&app, Some(PLAN_PATH.to_owned()));
    Ok(())
}

/// The Plan page of the web app inside Lexpad's window.
pub const PLAN_PATH: &str = "/settings/plan";

#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}

/* ------------------------------------------------------- main window */

/// The answer to a request from Lexpad's window, before its body.
#[derive(Serialize)]
pub struct Head {
    status: u16,
    headers: Vec<(String, String)>,
}

/// One piece of a response body for Lexpad's window, its end, or a failure.
#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BodyEvent {
    Chunk { data: String },
    End,
    Error,
}

/// Response headers the page may read: what the client looks at. Nothing
/// about cookies or the session.
const RESPONSE_HEADERS: &[&str] = &[
    "content-type",
    "etag",
    "retry-after",
    "content-disposition",
    // The podcast audio proxy's byte ranges (`Kind::PodcastAudio`).
    "content-range",
    "accept-ranges",
];

/// Sends one request from Lexpad's window to the API with the session only
/// the core holds (see `proxy.rs` for what the window may send), and
/// streams the body back through `events`. A failure to send is "offline";
/// a refused request is "error": either way the page sees a failed fetch.
#[tauri::command]
pub async fn api_fetch(
    app: AppHandle,
    state: State<'_, AppState>,
    request: proxy::Request,
    events: Channel<BodyEvent>,
) -> Result<Head, String> {
    let checked = proxy::check(config::API_ORIGIN, &request).map_err(|refused| {
        log::warn!("a request from the window was refused: {refused:?}");
        err(Failure::Error)
    })?;
    let had_session = state.api.user().await.is_some();
    let mut res = match checked.kind {
        proxy::Kind::Api => state.api.forward(&checked).await,
        proxy::Kind::PodcastAudio => state.api.forward_audio(&checked).await,
    }
    .map_err(err)?;
    let status = res.status().as_u16();
    // A 401 the core could not refresh away has ended the session: the
    // other windows (the panel, Settings) hear it too.
    if status == 401 && had_session && state.api.user().await.is_none() {
        let _ = app.emit("session:changed", ());
    }
    let headers = res
        .headers()
        .iter()
        .filter(|(name, _)| RESPONSE_HEADERS.contains(&name.as_str()))
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
        .collect();
    tauri::async_runtime::spawn(async move {
        use base64::Engine as _;
        loop {
            match res.chunk().await {
                Ok(Some(bytes)) => {
                    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    if events.send(BodyEvent::Chunk { data }).is_err() {
                        return;
                    }
                }
                Ok(None) => {
                    let _ = events.send(BodyEvent::End);
                    return;
                }
                Err(_) => {
                    let _ = events.send(BodyEvent::Error);
                    return;
                }
            }
        }
    });
    Ok(Head { status, headers })
}

/// Whether the core holds a session, for Lexpad's window.
#[tauri::command]
pub async fn main_signed_in(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.api.user().await.is_some())
}

/// A page Lexpad's window was asked to open before it was listening.
#[tauri::command]
pub fn main_take_pending() -> Option<String> {
    main_window::take_pending()
}

/// The Player's door Lexpad's window was opened by before it was listening
/// (`lexpad:arrive`, uiux 2026-11-16 §4.2 R4).
#[tauri::command]
pub fn main_take_arrival() -> Option<main_window::Arrival> {
    main_window::take_arrival()
}

/// The bytes of the one file dropped on Lexpad's window that the page heard
/// of as `lexpad:file-dropped` (main_window.rs), once. Off the main thread.
#[tauri::command]
pub async fn main_take_drop(id: String) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || main_window::take_drop(&id))
        .await
        .map_err(|_| err(Failure::Error))?
        .map(tauri::ipc::Response::new)
        .map_err(|_| err(Failure::Error))
}

/// Whether `path` is a plain path of the web app: one leading slash, no
/// second one after it, no backslash, no whitespace or control characters,
/// and still the web app's origin once joined to it. The same rule as the
/// web app's `returnPath`.
pub fn app_path(path: &str) -> Option<url::Url> {
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.contains('\\')
        || path.chars().any(|c| c.is_whitespace() || c.is_control())
        || path.len() > 512
    {
        return None;
    }
    let origin = url::Url::parse(config::APP_ORIGIN).ok()?;
    let url = origin.join(path).ok()?;
    (url.origin() == origin.origin() && url.username().is_empty()).then_some(url)
}

/// Opens a page of the web app in the system browser, for what the window's
/// delegated session may not do there (a password). Only a path of the web
/// app is accepted; the address is built here.
#[tauri::command]
pub fn open_in_browser(app: AppHandle, path: String) -> Result<(), String> {
    let url = app_path(&path).ok_or_else(|| err(Failure::Error))?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|_| err(Failure::Error))
}

#[tauri::command]
pub fn set_open_on_launch(state: State<'_, AppState>, on: bool) -> Result<bool, String> {
    state.update_settings(|s| s.open_on_launch = on)?;
    Ok(on)
}

#[tauri::command]
pub fn set_open_in_browser(
    app: AppHandle,
    state: State<'_, AppState>,
    on: bool,
) -> Result<bool, String> {
    state.update_settings(|s| s.open_in_browser = on)?;
    let _ = app.emit("settings:changed", ());
    Ok(on)
}

/* ------------------------------------------- desktop section, window */

/// Everything the desktop section of Settings in Lexpad's window shows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopDto {
    os: &'static str,
    version: &'static str,
    development_build: bool,
    shortcut: String,
    start_on_login: bool,
    open_on_launch: bool,
    open_in_browser: bool,
    /// The notebook the shortcut adds to (None: the account's default).
    notebook_id: Option<String>,
    accessibility: Permission,
    accessibility_stale: bool,
    notifications: bool,
    notification_access: notify::Access,
    /// What the learner came for (`settings::Focus`), for the tips it picks.
    focus: Option<crate::settings::Focus>,
    /// "When I open Lexpad".
    open_at: crate::settings::OpenAt,
    /// `mas` in the Mac App Store build; absent in the dmg and on Windows.
    #[serde(skip_serializing_if = "Option::is_none")]
    distribution: Option<&'static str>,
    /// `services` in the Mac App Store build: the shortcut is the Services
    /// menu's key, shown and changed in System Settings, not in Lexpad.
    #[serde(skip_serializing_if = "Option::is_none")]
    shortcut_via: Option<&'static str>,
}

#[tauri::command]
pub async fn desktop_settings(state: State<'_, AppState>) -> Result<DesktopDto, String> {
    let (accessibility, accessibility_stale) = accessibility_now(&state);
    let notification_access = tauri::async_runtime::spawn_blocking(notify::access)
        .await
        .unwrap_or(notify::Access::Unsupported);
    let s = state.settings.lock().map_err(|_| "lock")?.clone();
    Ok(DesktopDto {
        os: if cfg!(target_os = "macos") {
            "macos"
        } else {
            "windows"
        },
        version: config::VERSION,
        development_build: config::is_development_build(),
        shortcut: s.shortcut,
        start_on_login: s.start_on_login,
        open_on_launch: s.open_on_launch,
        open_in_browser: s.open_in_browser,
        notebook_id: s.notebook_id,
        accessibility,
        accessibility_stale,
        notifications: s.notifications,
        notification_access,
        focus: s.focus,
        open_at: s.open_at,
        distribution: config::MAS.then_some("mas"),
        shortcut_via: config::MAS.then_some("services"),
    })
}

/// Notifications on this computer on or off. Off takes back the reminders
/// the system holds; on asks for permission when it was never asked (macOS
/// shows its own prompt) and reads the inbox's state.
#[tauri::command]
pub async fn set_notifications(
    app: AppHandle,
    state: State<'_, AppState>,
    on: bool,
) -> Result<notify::Access, String> {
    state.update_settings(|s| {
        s.notifications = on;
        // Off takes the film note off the system: it is no longer planned,
        // so turning back on plans it afresh instead of trusting a note the
        // system no longer holds.
        if !on {
            s.film_note.planned = None;
        }
    })?;
    if !on {
        tauri::async_runtime::spawn_blocking(notify::silence)
            .await
            .map_err(|_| err(Failure::Error))?;
        return Ok(notify::Access::Denied);
    }
    let access = tauri::async_runtime::spawn_blocking(notify::request)
        .await
        .unwrap_or(notify::Access::Unsupported);
    if access == notify::Access::Granted {
        // The kept plan goes back to the system, and the film note is planned.
        notify::apply_reminders(&app, false).await;
        notify::wake_planner();
    }
    let _ = app.emit("settings:changed", ());
    Ok(access)
}

/// The reminder plan Lexpad's window worked out (`sync/reminder.ts`), for
/// the system to deliver; null cancels it. The core keeps it, so the daily
/// reminder and the streak nudge can step aside while a phone rings for the
/// account and come back after (`notify::effective`). Answers what the web
/// app's `ReminderStatus` means: scheduled, off, denied or unsupported.
#[tauri::command]
pub async fn schedule_reminders(
    app: AppHandle,
    state: State<'_, AppState>,
    plan: Option<Vec<notify::Notice>>,
) -> Result<&'static str, String> {
    let on = state.settings.lock().map_err(|_| "lock")?.notifications;
    let Some(plan) = plan else {
        state
            .update_settings(|s| {
                s.reminder_plan.clear();
                s.reminder_plan_account = None;
            })
            .map_err(|_| err(Failure::Error))?;
        tauri::async_runtime::spawn_blocking(|| notify::replace_reminders(&[]))
            .await
            .map_err(|_| err(Failure::Error))?;
        return Ok("off");
    };
    // Kept even while silenced: on again, the plan is there.
    let kept: Vec<notify::Notice> = plan
        .into_iter()
        .filter(|n| notify::REMINDER_IDS.contains(&n.id))
        .take(notify::REMINDER_IDS.count())
        .collect();
    // The plan is this account's: it rings only while they are signed in here.
    let account = state.api.user().await.map(|u| u.id);
    state
        .update_settings(|s| {
            s.reminder_plan = kept;
            s.reminder_plan_account = account;
        })
        .map_err(|_| err(Failure::Error))?;
    if !on {
        // Silenced on this computer: nothing is held here.
        tauri::async_runtime::spawn_blocking(notify::silence)
            .await
            .map_err(|_| err(Failure::Error))?;
        return Ok("unsupported");
    }
    // The learner's own reminder, planned by the window: the one place the
    // system's permission prompt may come up (macOS, once), as before.
    let status = notify::apply_reminders(&app, true).await;
    // The planner reads the phone signal again before these fire, and plans
    // the film note around the new reminder days.
    notify::wake_planner();
    Ok(status)
}

/// The server's message signals for this account (`signals.rs`): the
/// ladder's cards and whether a review may be asked, for the window. Read
/// again when older than `max_age_s` (default: the planner's 6 hours).
/// Signed out: null.
#[tauri::command]
pub async fn message_signals(
    state: State<'_, AppState>,
    max_age_s: Option<u64>,
) -> Result<Option<crate::signals::Signals>, String> {
    let max = max_age_s
        .map(std::time::Duration::from_secs)
        .unwrap_or(crate::signals::EVERY);
    Ok(crate::signals::fresh(&state, max).await)
}

/// The store's own rating dialog, when the server allows an ask on this
/// build's surface (`review.rs`). `kind`: the moment (contract §4).
#[tauri::command]
pub async fn review_request(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: String,
) -> Result<crate::review::Answer, String> {
    Ok(crate::review::request(&app, &state, &kind).await)
}

/// The film a clicked "minutes left" note named, when it was not where it
/// was and the Player was not listening yet (`notify::FILM_MISSING_EVENT`).
#[tauri::command]
pub fn player_take_film_missing() -> Option<crate::media::MissingFilm> {
    notify::take_film_missing()
}

/// The system's notification settings for this app.
#[tauri::command]
pub fn open_notification_settings(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(notify::settings_url(), None::<&str>)
        .map_err(|_| err(Failure::Error))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: &'static str,
    api_origin: &'static str,
    app_origin: &'static str,
    autostart_enabled: bool,
}

#[tauri::command]
pub fn app_info(app: AppHandle) -> AppInfo {
    AppInfo {
        version: config::VERSION,
        api_origin: config::API_ORIGIN,
        app_origin: config::APP_ORIGIN,
        autostart_enabled: crate::start_on_login_enabled(&app),
    }
}

/// The newest desktop versions on lexpad.app, for Lexpad's window to say when
/// one is ready (`release.rs`). Fails quietly offline; the window asks again.
#[tauri::command]
pub async fn latest_release() -> Result<crate::release::Release, String> {
    crate::release::latest().await
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_card_looks_up_phrases_of_up_to_seven_words() {
        use super::lookup_headword_ok as ok;
        assert!(ok("once in a blue moon"));
        assert!(ok("don’t count your chickens before they hatch"));
        // 81 characters: a seven-word German phrase, over the old 60.
        assert!(ok(
            "Versicherungen übernehmen grundsätzlich keine Verantwortung für Behandlungskosten"
        ));
        assert!(ok(&"ä".repeat(90)));
        assert!(!ok(&"ä".repeat(91)));
        assert!(!ok("   "));
    }

    #[test]
    fn the_popup_says_where_its_word_came_from() {
        use crate::api::Surface;
        use crate::capture::{Capture, Permission, Via};
        let with = |via| {
            let mut c = Capture::empty(Permission::Granted, None);
            c.via = via;
            super::surface_of(Some(&c))
        };
        assert_eq!(with(Via::Accessibility), Some(Surface::Shortcut));
        assert_eq!(with(Via::Clipboard), Some(Surface::Shortcut));
        assert_eq!(with(Via::None), Some(Surface::Shortcut));
        assert_eq!(with(Via::Service), Some(Surface::Services));
        assert_eq!(with(Via::Typed), Some(Surface::Tray));
        assert_eq!(super::surface_of(None), None);
    }

    #[test]
    fn the_players_from_wins_over_the_popups_capture() {
        use crate::api::Surface;
        use crate::capture::{Capture, Permission, Via};
        use crate::word_queue::PickedIn;
        let mut shortcut = Capture::empty(Permission::Granted, None);
        shortcut.via = Via::Accessibility;
        assert_eq!(
            super::surface_for(Some(PickedIn::Subtitles), Some(&shortcut)),
            Some(Surface::Player)
        );
        assert_eq!(
            super::surface_for(Some(PickedIn::Transcript), None),
            Some(Surface::PlayerTranscript)
        );
        // Without it, the popup is as before.
        assert_eq!(
            super::surface_for(None, Some(&shortcut)),
            Some(Surface::Shortcut)
        );
        assert_eq!(super::surface_for(None, None), None);
        // The command's argument: only the two names; anything else refuses the call.
        let parse = |v: serde_json::Value| serde_json::from_value::<Option<PickedIn>>(v);
        assert_eq!(
            parse(serde_json::json!("transcript")).unwrap(),
            Some(PickedIn::Transcript)
        );
        assert_eq!(parse(serde_json::Value::Null).unwrap(), None);
        for bad in ["desktop.shortcut", "Subtitles", "film.mkv", ""] {
            assert!(parse(serde_json::json!(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_plain_paths_of_the_web_app_open_in_the_browser() {
        let ok = super::app_path("/settings/account").unwrap();
        assert_eq!(
            ok.as_str(),
            format!("{}/settings/account", crate::config::APP_ORIGIN)
        );
        assert!(super::app_path("/words/01M43H5KGS4XJQX824GWWRSRVS?x=1").is_some());
        // "See Pro" opens the Plan page inside Lexpad's window, never a web page.
        assert!(super::app_path(super::PLAN_PATH).is_some());
        // The one-time checkout link (uiux 2026-11-29-desktop-next §4): the token
        // (URL-safe, up to ~64 characters) stays in the query as given.
        let token = "Ab3_-x".repeat(11);
        let checkout = super::app_path(&format!("/pro/checkout?t={token}")).unwrap();
        assert_eq!(
            checkout.as_str(),
            format!("{}/pro/checkout?t={token}", crate::config::APP_ORIGIN)
        );
        assert_eq!(checkout.query(), Some(format!("t={token}").as_str()));
        // Home's Resume of an episode, through open_lexpad (§1.3).
        let resume = super::app_path("/podcasts/e/01JDZ4W5X6Y7Z8A9B0C1D2E3F4?resume=1").unwrap();
        assert_eq!(resume.path(), "/podcasts/e/01JDZ4W5X6Y7Z8A9B0C1D2E3F4");
        assert_eq!(resume.query(), Some("resume=1"));
        for bad in [
            "settings",
            "//evil.example/x",
            "/\\evil.example",
            "https://evil.example/",
            "/ space",
            "/tab\t",
            "/new\nline",
            "",
        ] {
            assert!(super::app_path(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn only_base64url_reaches_the_report_page() {
        assert!(super::is_report_fragment("eyJzdXJmYWNlIjoiY2FyZCJ9"));
        assert!(super::is_report_fragment("abc-_09XYZ"));
        for bad in ["", "a/b", "a#b", "a?b", "a b", "a=b", "a\nb", "../x", "%2F"] {
            assert!(!super::is_report_fragment(bad), "{bad:?}");
        }
        assert!(!super::is_report_fragment(
            &"a".repeat(super::MAX_REPORT_FRAGMENT + 1)
        ));
        assert!(super::is_report_fragment(
            &"a".repeat(super::MAX_REPORT_FRAGMENT)
        ));
    }

    #[test]
    fn only_api_ids_reach_an_address() {
        assert!(super::is_id("01M43H5KGS4XJQX824GWWRSRVS"));
        assert!(!super::is_id("../me/sessions"));
        assert!(!super::is_id("01M43H5KGS4XJQX824GWWRSRV/"));
        assert!(!super::is_id(""));
    }
}

/// Saves a word a window picked (the video player's subtitles): straight to
/// the notebook for its language when signed in and online, else kept on
/// this computer until it can go (`word_queue`). Never into a notebook of
/// another language.
#[tauri::command]
pub async fn words_save(
    app: AppHandle,
    state: State<'_, AppState>,
    queue: State<'_, WordQueue>,
    media: State<'_, std::sync::Arc<crate::media::MediaState>>,
    word: NewWord,
) -> Result<Saved, String> {
    // The film playing now, read before the save: a word kept (sent or
    // waiting) counts for it in the "minutes left" note (`notify::film`).
    let playing = word
        .from
        .is_some()
        .then(|| crate::media::playing_key(&media))
        .flatten();
    let saved = save_word(app, state, queue, word).await;
    if let (Ok(_), Some(key)) = (&saved, playing) {
        media.resume.count_word(&key);
    }
    saved
}

async fn save_word(
    app: AppHandle,
    state: State<'_, AppState>,
    queue: State<'_, WordQueue>,
    word: NewWord,
) -> Result<Saved, String> {
    let account = state.api.user().await.map(|u| u.id);
    let pending = word.checked(account.clone(), now_ms())?;
    let reason = if account.is_none() {
        "signed_out"
    } else {
        let chosen = state
            .settings
            .lock()
            .map_err(|_| "lock")?
            .notebook_id
            .clone();
        match state.api.notebooks().await {
            Ok(list) => match crate::word_queue::pick_notebook(
                &list,
                pending.lang.as_deref(),
                chosen.as_deref(),
            ) {
                Some(nb) => match state
                    .api
                    .add_word(&nb, &pending.body(), Some(pending.surface()))
                    .await
                {
                    Ok(id) => {
                        return Ok(Saved::Added {
                            id,
                            notebook_id: nb,
                        })
                    }
                    Err(Failure::Duplicate) => return Err(err(Failure::Duplicate)),
                    // Its surface's daily number is used up: not saved now.
                    // Kept on this computer and sent after the learner's
                    // midnight; the window says it was not saved.
                    Err(Failure::DailyLimit) => {
                        let notice = state.api.limit_notice(pending.surface().counter());
                        let until = notice
                            .as_ref()
                            .and_then(|n| crate::word_queue::at_ms(&n.resets_at));
                        let mut held = pending;
                        held.waiting = Some(crate::word_queue::DAILY_LIMIT.to_owned());
                        held.not_before = until;
                        let n = queue.push(held)?;
                        let _ = app.emit("words:pending", n);
                        return Ok(Saved::Queued {
                            pending: n,
                            reason: crate::word_queue::DAILY_LIMIT.to_owned(),
                            notice,
                        });
                    }
                    Err(f) => f.as_str(),
                },
                None => "no_notebook_for_language",
            },
            Err(f) => f.as_str(),
        }
    };
    let mut pending = pending;
    pending.waiting = Some(reason.to_owned());
    let n = queue.push(pending)?;
    let _ = app.emit("words:pending", n);
    Ok(Saved::Queued {
        pending: n,
        reason: reason.to_owned(),
        notice: None,
    })
}

/// The words waiting on this computer.
#[tauri::command]
pub fn words_pending(queue: State<'_, WordQueue>) -> Vec<Pending> {
    queue.list()
}

/// Tries to send the waiting words now (back online, a notebook made).
#[tauri::command]
pub async fn words_flush(
    state: State<'_, AppState>,
    queue: State<'_, WordQueue>,
) -> Result<usize, String> {
    let chosen = state
        .settings
        .lock()
        .map_err(|_| "lock")?
        .notebook_id
        .clone();
    Ok(queue.flush(&state.api, chosen.as_deref()).await.1)
}

/// Sends one waiting word now, on the learner's tap (the Player's list of
/// words kept on this computer, e.g. one marked `too_old_to_move`): to the
/// signed-in account whatever its age, refused if another account saved it.
/// Answers as `words_save`: added, or still queued and why.
#[tauri::command]
pub async fn words_send_one(
    app: AppHandle,
    state: State<'_, AppState>,
    queue: State<'_, WordQueue>,
    id: String,
) -> Result<Saved, String> {
    let chosen = state
        .settings
        .lock()
        .map_err(|_| "lock")?
        .notebook_id
        .clone();
    let out = queue.send_one(&state.api, &id, chosen.as_deref()).await;
    let _ = app.emit("words:pending", queue.list().len());
    out
}

/// The learner drops a waiting word.
#[tauri::command]
pub fn words_discard(queue: State<'_, WordQueue>, id: String) -> Result<usize, String> {
    queue.discard(&id)
}
