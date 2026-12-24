//! The API client. The only part of the app that holds tokens or talks to
//! the API: the windows ask through commands (commands.rs) and get cards,
//! notebooks and typed failures back, never a token.
//!
//! It mirrors the browser extension's client (`src/lib/api.ts` in
//! `lexpad_extension`): a bearer token, refreshed before it expires and once
//! more on a 401, one refresh at a time; the API's problem+json turned into
//! failures the popup can phrase.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::store::{Saved, SessionStore, StoreError, User};

/// What can go wrong, in words the popup can say something about. The same
/// vocabulary as the extension's `Failure`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    SignedOut,
    Offline,
    AiUnavailable,
    Duplicate,
    NoNotebook,
    /// The surface's daily number of saved words is used up: nothing was
    /// saved (429 `daily_limit`). Its numbers are `Api::limit_notice`.
    DailyLimit,
    /// The surface's daily AI cards are used up (429 `ai_quota_exceeded`
    /// with `surfaceLimit`): the word can still be saved without a meaning.
    CardsUsedUp,
    Error,
}

impl Failure {
    pub fn as_str(self) -> &'static str {
        match self {
            Failure::SignedOut => "signed_out",
            Failure::Offline => "offline",
            Failure::AiUnavailable => "ai_unavailable",
            Failure::Duplicate => "duplicate",
            Failure::NoNotebook => "no_notebook",
            Failure::DailyLimit => "daily_limit",
            Failure::CardsUsedUp => "cards_used_up",
            Failure::Error => "error",
        }
    }
}

/// A refresh this close to expiry happens before the request rather than
/// after a 401, so a lookup never starts with a token about to lapse.
const EXPIRY_MARGIN: Duration = Duration::from_secs(30);
/// The waits before a session the credential store would not take is written
/// again; the last one repeats until it is taken, replaced or signed out.
/// Timings of this app about its own computer.
const WRITE_RETRY: [Duration; 4] = if cfg!(test) {
    [Duration::from_millis(20); 4]
} else {
    [
        Duration::from_secs(1),
        Duration::from_secs(5),
        Duration::from_secs(30),
        Duration::from_secs(120),
    ]
};
/// The waits before a saved session that could not be read is read again,
/// short because the first window waits for it.
const READ_RETRY: [Duration; 2] = if cfg!(test) {
    [Duration::from_millis(5); 2]
} else {
    [Duration::from_millis(250), Duration::from_secs(1)]
};
/// After those, how long callers hear "error" before the store is asked again.
const READ_REST: Duration = Duration::from_secs(5);
/// The longest a response to the main window may go quiet before it is
/// treated as cut off: longer than the API's own keep-alive on a stream.
const FORWARD_SILENCE: Duration = Duration::from_secs(90);
/// How often a queued AI job is asked about, and how many times.
const POLL_EVERY: Duration = Duration::from_millis(1200);
const POLL_TIMES: usize = 40;
/// How long the server's answer on the activity headers is kept
/// (`activity` in GET /config, reports/specs/2026-10-26-activity-tracking.md
/// §2.1), and how soon a failed read is asked again. Off until it has said.
const ACTIVITY_KEEP: Duration = Duration::from_secs(6 * 60 * 60);
const ACTIVITY_RETRY: Duration = Duration::from_secs(5 * 60);

/// Where in the app a call comes from (§4 of the activity spec), sent as
/// `X-Lexpad-Surface` while the server says it takes it. A fixed name:
/// nothing the person typed or selected ever goes in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// The global shortcut's popup (the selection, or a word typed in it).
    Shortcut,
    /// The macOS Services menu, "Add to Lexpad".
    Services,
    /// The menu-bar / tray panel's "Add a word" box.
    Tray,
    /// The video player: a word picked in the subtitles on the video.
    Player,
    /// The video player's transcript panel.
    PlayerTranscript,
}

impl Surface {
    /// Which of the desktop session's two daily numbers it counts on
    /// (owner N3, 2 Nov 2026): the Player's, or the rest of the app's. The
    /// server tells them apart by the header, so a Player surface is always
    /// sent, whatever the activity answer; it is a fixed name, nothing typed.
    pub fn counter(self) -> &'static str {
        match self {
            Surface::Player | Surface::PlayerTranscript => "player",
            _ => "desktop",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Surface::Shortcut => "desktop.shortcut",
            Surface::Services => "desktop.services",
            Surface::Tray => "desktop.tray",
            Surface::Player => "desktop.player",
            Surface::PlayerTranscript => "desktop.player.transcript",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthSession {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
    user: Option<ApiUser>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiUser {
    id: String,
    email: String,
    display_name: String,
}

impl From<ApiUser> for User {
    fn from(u: ApiUser) -> Self {
        User {
            id: u.id,
            email: u.email,
            display_name: u.display_name,
        }
    }
}

/// The device this app reports when it signs in.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub platform: &'static str,
    pub device_id: String,
    pub device_name: String,
    pub app_version: String,
}

#[derive(Default)]
struct Inner {
    /// None until the store has been read once.
    saved: Option<Option<Saved>>,
    access: Option<(String, Instant)>,
    /// `saved` is newer than what the credential store holds. The server has
    /// already replaced the token there, and answers the old one by ending
    /// the session, so the write is tried again until it lands.
    unsaved: bool,
    /// A task is trying those writes.
    writing: bool,
    /// Until when an unreadable store is not asked again.
    unread_until: Option<Instant>,
    /// Lexpad is quitting: no new refresh.
    closing: bool,
}

impl Inner {
    /// Writes the session if the store does not hold it yet. True when there
    /// is nothing left to write.
    fn write(&mut self, store: &dyn SessionStore) -> bool {
        if !self.unsaved {
            return true;
        }
        if let Some(Some(saved)) = &self.saved {
            match store.save(saved) {
                Ok(()) => {}
                Err(e @ StoreError::Unavailable(_)) => {
                    if !self.writing {
                        log::warn!("could not save the session, trying again: {e}");
                    }
                    return false;
                }
                // Kept for this run; the next start asks to connect again.
                Err(e) => log::warn!("could not save the session: {e}"),
            }
        }
        self.unsaved = false;
        true
    }
}

/// The session as every call shares it: in memory, and in the credential store.
#[derive(Clone)]
struct Session {
    inner: Arc<Mutex<Inner>>,
    store: Arc<dyn SessionStore>,
}

impl Session {
    /// Takes a new session, or a refreshed one, and stores it, however long
    /// the store takes to accept it.
    fn keep(&self, inner: &mut Inner, saved: Saved, access: (String, Instant)) {
        inner.saved = Some(Some(saved));
        inner.access = Some(access);
        inner.unsaved = true;
        if inner.write(self.store.as_ref()) || inner.writing {
            return;
        }
        inner.writing = true;
        let session = self.clone();
        tauri::async_runtime::spawn(async move {
            let last = WRITE_RETRY[WRITE_RETRY.len() - 1];
            for wait in WRITE_RETRY.into_iter().chain(std::iter::repeat(last)) {
                tokio::time::sleep(wait).await;
                let mut inner = session.inner.lock().await;
                if inner.write(session.store.as_ref()) {
                    inner.writing = false;
                    return;
                }
            }
        });
    }

    /// Forgets the session here: a write still waiting is dropped with it.
    fn forget(&self, inner: &mut Inner) {
        self.store.clear();
        inner.saved = Some(None);
        inner.access = None;
        inner.unsaved = false;
    }

    /// The saved session, read once. A store that cannot be read now is not
    /// "signed out": it is an error, and the next call reads again.
    async fn saved(&self, inner: &mut Inner) -> Result<Option<Saved>, Failure> {
        if let Some(saved) = &inner.saved {
            return Ok(saved.clone());
        }
        if inner.unread_until.is_some_and(|t| Instant::now() < t) {
            return Err(Failure::Error);
        }
        let mut waits = READ_RETRY.into_iter();
        let saved = loop {
            match self.store.load() {
                Ok(saved) => break saved,
                Err(e @ StoreError::Refused(_)) => {
                    log::warn!("could not read the saved session: {e}");
                    break None;
                }
                Err(e) => match waits.next() {
                    Some(wait) => tokio::time::sleep(wait).await,
                    None => {
                        log::warn!("could not read the saved session: {e}");
                        inner.unread_until = Some(Instant::now() + READ_REST);
                        return Err(Failure::Error);
                    }
                },
            }
        };
        inner.saved = Some(saved.clone());
        Ok(saved)
    }
}

/// The longest a /config read for the activity answer may take; it runs
/// in the background, so this only bounds a hung one.
const ACTIVITY_TIMEOUT: Duration = Duration::from_secs(15);

/// The server's answer on the activity headers (`activity` in GET /config,
/// reports/specs/2026-10-26-activity-tracking.md §2.1). Per process and per
/// API origin: it says what the server takes, nothing about who is signed
/// in, so it outlives a sign-out.
struct Gate {
    http: reqwest::Client,
    url: String,
    /// The last answer and until when it holds; None until one arrives.
    cache: std::sync::Mutex<Option<(bool, Instant)>>,
    /// The last `limits` the same answer carried (the plan numbers), for a
    /// limit message's "Pro gives you {n} a day here".
    limits: std::sync::Mutex<Option<Value>>,
    /// One read at a time; a caller that waited on it finds the answer fresh.
    flight: Mutex<()>,
    /// A background refresh has been started and not finished.
    kicked: std::sync::atomic::AtomicBool,
}

impl Gate {
    fn limits(&self) -> Option<Value> {
        self.limits.lock().expect("limits lock").clone()
    }

    fn mark_stale(&self) {
        if let Some((_, until)) = self.cache.lock().expect("activity lock").as_mut() {
            *until = Instant::now();
        }
    }

    fn fresh(&self) -> Option<bool> {
        match *self.cache.lock().expect("activity lock") {
            Some((on, until)) if Instant::now() < until => Some(on),
            _ => None,
        }
    }

    async fn refresh(&self) -> bool {
        let _one = self.flight.lock().await;
        if let Some(on) = self.fresh() {
            return on;
        }
        let answer = async {
            let res = self.http.get(&self.url).send().await.ok()?;
            if !res.status().is_success() {
                return None;
            }
            let body: Value = res.json().await.ok()?;
            if let Some(l) = body.get("limits") {
                *self.limits.lock().expect("limits lock") = Some(l.clone());
            }
            Some(body.get("activity").and_then(Value::as_bool) == Some(true))
        }
        .await;
        // A failed read keeps the last answer heard (contract §2.1): one
        // dropped connection does not take the surface off the saves made
        // in the next minutes. Never heard: off.
        let before = self
            .cache
            .lock()
            .expect("activity lock")
            .map(|(on, _)| on)
            .unwrap_or(false);
        let kept = match answer {
            Some(on) => (on, Instant::now() + ACTIVITY_KEEP),
            None => (before, Instant::now() + ACTIVITY_RETRY),
        };
        *self.cache.lock().expect("activity lock") = Some(kept);
        kept.0
    }
}

pub struct Api {
    /// The last refusal by a daily number, per counter ("desktop", "player"),
    /// for the window that asked to say how many, until when and what Pro
    /// gives (`limit_notice`).
    refusals: std::sync::Mutex<std::collections::HashMap<&'static str, LimitNotice>>,
    http: reqwest::Client,
    /// For the main window's calls (`forward`): no limit on the whole
    /// exchange, because Lex's answers stream for as long as they take, but
    /// a limit on connecting and on each silence.
    stream_http: reqwest::Client,
    /// For the window's reads of the podcast audio proxy (`forward_audio`):
    /// as `stream_http`, but a redirect is handed back, never followed, so
    /// the core reaches only the API's own address.
    audio_http: reqwest::Client,
    base: String,
    session: Session,
    /// The server's last answer on the activity headers (see `Gate`).
    activity: Arc<Gate>,
}

impl Api {
    pub fn new(api_origin: &str, store: Arc<dyn SessionStore>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(crate::config::user_agent())
            .build()
            .expect("HTTP client");
        let stream_http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(FORWARD_SILENCE)
            .user_agent(crate::config::user_agent())
            .build()
            .expect("HTTP client");
        let audio_http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(FORWARD_SILENCE)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(crate::config::user_agent())
            .build()
            .expect("HTTP client");
        Self {
            refusals: std::sync::Mutex::new(std::collections::HashMap::new()),
            http,
            stream_http,
            audio_http,
            base: format!("{}/api/v1", api_origin.trim_end_matches('/')),
            session: Session {
                inner: Arc::default(),
                store,
            },
            activity: Arc::new(Gate {
                http: reqwest::Client::builder()
                    .timeout(ACTIVITY_TIMEOUT)
                    .user_agent(crate::config::user_agent())
                    .build()
                    .expect("HTTP client"),
                url: format!("{}/api/v1/config", api_origin.trim_end_matches('/')),
                cache: std::sync::Mutex::new(None),
                limits: std::sync::Mutex::new(None),
                flight: Mutex::new(()),
                kicked: std::sync::atomic::AtomicBool::new(false),
            }),
        }
    }

    /// Who is signed in, from the saved session; no network.
    pub async fn user(&self) -> Option<User> {
        let mut inner = self.session.inner.lock().await;
        let saved = self.session.saved(&mut inner).await.ok()?;
        saved.map(|s| s.user)
    }

    /// Trades the one-time code from the browser, with the PKCE verifier, for
    /// this app's own session, and keeps it.
    pub async fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
        device: &Device,
    ) -> Result<User, Failure> {
        let body = json!({ "code": code, "codeVerifier": verifier, "redirectUri": redirect_uri, "device": device });
        let res = self
            .http
            .post(format!("{}/auth/desktop/token", self.base))
            .json(&body)
            .send()
            .await
            .map_err(|_| Failure::Offline)?;
        if !res.status().is_success() {
            log::warn!("desktop code refused: {}", res.status());
            return Err(Failure::Error);
        }
        let session: AuthSession = res.json().await.map_err(|_| Failure::Error)?;
        self.adopt(session).await
    }

    /// Signs in with Apple's identity token from the Mac App Store copy's own
    /// Sign in with Apple sheet (signin_mas.rs): `POST /auth/apple`, the same
    /// call the iPhone app makes, with this app's device (platform desktop,
    /// which the API treats as delegated whatever the door: it cannot connect
    /// other clients, change the password or allow an assistant). The token
    /// goes straight from Apple to the core to the API; no web page sees it.
    /// `Failure::Error` for any refusal (a bad token, an account in its
    /// deletion grace): the caller then offers the connect page instead.
    #[cfg_attr(not(all(feature = "mas", target_os = "macos")), allow(dead_code))]
    pub async fn sign_in_with_apple(
        &self,
        credential: &crate::auth::AppleCredential,
        nonce: &str,
        device: &Device,
    ) -> Result<User, Failure> {
        let mut body = json!({ "idToken": credential.id_token, "nonce": nonce, "device": device });
        if let Some(code) = &credential.code {
            body["code"] = json!(code);
        }
        if let Some(name) = &credential.display_name {
            // The API keeps at most 120 characters of a name.
            body["displayName"] = json!(name.chars().take(120).collect::<String>());
        }
        let res = self
            .http
            .post(format!("{}/auth/apple", self.base))
            .json(&body)
            .send()
            .await
            .map_err(|_| Failure::Offline)?;
        if !res.status().is_success() {
            log::warn!("Sign in with Apple refused: {}", res.status());
            return Err(Failure::Error);
        }
        let session: AuthSession = res.json().await.map_err(|_| Failure::Error)?;
        self.adopt(session).await
    }

    /// Keeps a session the API just opened for this app (the refresh token
    /// in the credential store, the access token in memory).
    async fn adopt(&self, session: AuthSession) -> Result<User, Failure> {
        let (Some(refresh), Some(user)) = (session.refresh_token, session.user) else {
            return Err(Failure::Error);
        };
        let saved = Saved {
            refresh_token: refresh,
            user: user.into(),
        };
        let user = saved.user.clone();
        let access = (
            session.access_token,
            Instant::now() + Duration::from_secs(session.expires_in),
        );
        let mut inner = self.session.inner.lock().await;
        self.session.keep(&mut inner, saved, access);
        drop(inner);
        // A new sign-in: ask the server again, in the background; the last
        // answer stands until then.
        self.activity.mark_stale();
        self.kick_activity();
        Ok(user)
    }

    /// Signs out: revokes the session on the server, then forgets it here, in
    /// that order. Offline or already gone, forgetting locally is what matters.
    pub async fn sign_out(&self) {
        if let Ok(token) = self.token().await {
            let _ = self
                .http
                .post(format!("{}/auth/logout", self.base))
                .bearer_auth(token)
                .send()
                .await;
        }
        self.forget().await;
    }

    async fn forget(&self) {
        // Behind a refresh in flight, so its answer cannot bring back what
        // this forgets.
        let mut inner = self.session.inner.lock().await;
        self.session.forget(&mut inner);
    }

    /// Lexpad is quitting: waits for a refresh in flight, whose answer holds
    /// the only token the server still takes, and stores what is not stored
    /// yet. The caller bounds the wait.
    pub async fn close(&self) {
        let mut inner = self.session.inner.lock().await;
        inner.closing = true;
        inner.write(self.session.store.as_ref());
    }

    /// A usable access token, refreshed first when it is missing or about to
    /// lapse. The lock makes it one refresh at a time: whoever waits behind a
    /// refresh finds the new token and uses it.
    async fn token(&self) -> Result<String, Failure> {
        let mut inner = self.session.inner.clone().lock_owned().await;
        if self.session.saved(&mut inner).await?.is_none() {
            return Err(Failure::SignedOut);
        }
        if let Some((token, expires)) = &inner.access {
            if *expires > Instant::now() + EXPIRY_MARGIN {
                return Ok(token.clone());
            }
        }
        self.refresh_locked(inner).await
    }

    /// Refreshes after a 401 on `used`, unless somebody else already has.
    async fn token_after_401(&self, used: &str) -> Result<String, Failure> {
        let inner = self.session.inner.clone().lock_owned().await;
        if let Some((token, _)) = &inner.access {
            if token != used {
                return Ok(token.clone());
            }
        }
        self.refresh_locked(inner).await
    }

    /// The refresh, in a task of its own: the server replaces the token as it
    /// answers, so a caller that stops waiting must not take the answer with
    /// it.
    async fn refresh_locked(&self, inner: OwnedMutexGuard<Inner>) -> Result<String, Failure> {
        let session = self.session.clone();
        let call = self.http.post(format!("{}/auth/refresh", self.base));
        tauri::async_runtime::spawn(Self::refresh(session, call, inner))
            .await
            .unwrap_or(Err(Failure::Error))
    }

    async fn refresh(
        session: Session,
        call: reqwest::RequestBuilder,
        mut inner: OwnedMutexGuard<Inner>,
    ) -> Result<String, Failure> {
        let Some(saved) = session.saved(&mut inner).await? else {
            return Err(Failure::SignedOut);
        };
        if inner.closing {
            return Err(Failure::Offline);
        }
        let res = call
            .json(&json!({ "refreshToken": saved.refresh_token }))
            .send()
            .await
            // Offline keeps the session: the next call tries again.
            .map_err(|_| Failure::Offline)?;
        let status = res.status().as_u16();
        if status == 401 || status == 403 {
            // A refused refresh ends the session for good.
            session.forget(&mut inner);
            return Err(Failure::SignedOut);
        }
        if !res.status().is_success() {
            return Err(Failure::Error);
        }
        let next: AuthSession = res.json().await.map_err(|_| Failure::Error)?;
        let renewed = Saved {
            refresh_token: next.refresh_token.unwrap_or(saved.refresh_token),
            user: next.user.map(User::from).unwrap_or(saved.user),
        };
        let access = (
            next.access_token.clone(),
            Instant::now() + Duration::from_secs(next.expires_in),
        );
        session.keep(&mut inner, renewed, access);
        Ok(next.access_token)
    }

    /// Whether the server takes the activity headers, from the last answer
    /// only: never waits for the network, so a lookup or an add is never
    /// slowed by /config. Unknown is "no". A missing or stale answer starts a
    /// refresh in the background (`kick_activity`) for the calls after.
    pub fn activity_now(&self) -> bool {
        let cached = *self.activity.cache.lock().expect("activity lock");
        match cached {
            Some((on, until)) if Instant::now() < until => on,
            Some((on, _)) => {
                self.kick_activity();
                on
            }
            None => {
                self.kick_activity();
                false
            }
        }
    }

    /// Starts a refresh of the activity answer without waiting for it: at
    /// start, after signing in, and when the answer is stale. At most one is
    /// started at a time.
    pub fn kick_activity(&self) {
        use std::sync::atomic::Ordering;
        if self.activity.kicked.swap(true, Ordering::SeqCst) {
            return;
        }
        let gate = self.activity.clone();
        tauri::async_runtime::spawn(async move {
            gate.refresh().await;
            gate.kicked.store(false, Ordering::SeqCst);
        });
    }

    /// Asks GET /config now and keeps the answer; single-flight, so callers
    /// that arrive together share one request. The app only kicks it
    /// (`kick_activity`); tests await it to know the answer has landed.
    #[cfg(test)]
    pub async fn refresh_activity(&self) -> bool {
        self.activity.refresh().await
    }

    /// One request with the bearer token, refreshed once on a 401.
    pub(crate) async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
        idempotent: bool,
    ) -> Result<Value, Failure> {
        self.request_from(method, path, body, idempotent, None)
            .await
    }

    /// The same, saying where in the app the person asked for it, while the
    /// server takes that (`activity_now`, never awaited).
    pub(crate) async fn request_from(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
        idempotent: bool,
        surface: Option<Surface>,
    ) -> Result<Value, Failure> {
        let counter = surface.map_or("desktop", Surface::counter);
        let surface = match surface {
            Some(s) if s.counter() == "player" || self.activity_now() => Some(s),
            _ => None,
        };
        let mut token = self.token().await?;
        let key = idempotent.then(|| uuid::Uuid::new_v4().to_string());
        for attempt in 0..2 {
            let mut req = self
                .http
                .request(method.clone(), format!("{}{}", self.base, path))
                .bearer_auth(&token);
            if let Some(b) = body {
                req = req.json(b);
            }
            if let Some(k) = &key {
                req = req.header("Idempotency-Key", k);
            }
            if let Some(s) = surface {
                req = req.header("X-Lexpad-Surface", s.as_str());
            }
            let res = req.send().await.map_err(|_| Failure::Offline)?;
            let status = res.status().as_u16();
            if status == 401 && attempt == 0 {
                token = self.token_after_401(&token).await?;
                continue;
            }
            if status == 204 {
                return Ok(Value::Null);
            }
            if res.status().is_success() {
                return res.json().await.map_err(|_| Failure::Error);
            }
            let problem: Value = res.json().await.unwrap_or(Value::Null);
            let code = problem.get("code").and_then(Value::as_str).unwrap_or("");
            let limit = problem.get("surfaceLimit");
            let f = failure(status, code, limit.is_some());
            if let (Failure::DailyLimit | Failure::CardsUsedUp, Some(l)) = (f, limit) {
                let config = self.activity.limits();
                if let Some(n) = LimitNotice::from_refusal(f, l, config.as_ref()) {
                    self.refusals
                        .lock()
                        .expect("refusals lock")
                        .insert(counter, n);
                }
            }
            return Err(f);
        }
        Err(Failure::SignedOut)
    }

    /// The numbers of the last refusal by a daily number on this counter
    /// ("desktop" or "player"), for the message.
    pub fn limit_notice(&self, counter: &str) -> Option<LimitNotice> {
        self.refusals
            .lock()
            .expect("refusals lock")
            .get(counter)
            .cloned()
    }

    /// Sends a request from the main window (already checked by `proxy`)
    /// with the session, refreshed once on a 401, and hands back the
    /// response for its body to be streamed. Without a session it goes
    /// without one, as an anonymous call from a browser would. A 401 that
    /// survives a refusal to refresh comes back as it is: the session has
    /// ended, and the caller tells the windows.
    pub async fn forward(&self, req: &crate::proxy::Checked) -> Result<reqwest::Response, Failure> {
        let mut token = match self.token().await {
            Ok(t) => Some(t),
            Err(Failure::SignedOut) => None,
            Err(e) => return Err(e),
        };
        for attempt in 0..2 {
            let mut out = self
                .stream_http
                .request(req.method.clone(), req.url.clone());
            for (name, value) in &req.headers {
                out = out.header(name.as_str(), value.as_str());
            }
            if let Some(t) = &token {
                out = out.bearer_auth(t);
            }
            if let Some(body) = &req.body {
                out = out.body(body.clone());
            }
            let res = out.send().await.map_err(|_| Failure::Offline)?;
            if res.status().as_u16() == 401 && attempt == 0 {
                if let Some(used) = token.clone() {
                    match self.token_after_401(&used).await {
                        Ok(next) => {
                            token = Some(next);
                            continue;
                        }
                        Err(Failure::SignedOut) => return Ok(res),
                        Err(e) => return Err(e),
                    }
                }
            }
            return Ok(res);
        }
        Err(Failure::SignedOut)
    }

    /// A read of the podcast audio proxy from Lexpad's window (`proxy.rs`,
    /// `Kind::PodcastAudio`): the token in the address is the grant, so no
    /// session goes with it, and a redirect (an expired token, the server's
    /// proxy off) comes back as it is for the page to treat as a failure.
    pub async fn forward_audio(
        &self,
        req: &crate::proxy::Checked,
    ) -> Result<reqwest::Response, Failure> {
        let mut out = self.audio_http.get(req.url.clone());
        for (name, value) in &req.headers {
            out = out.header(name.as_str(), value.as_str());
        }
        out.send().await.map_err(|_| Failure::Offline)
    }

    /// Whether this account has ever used a Lexpad phone app (Android or
    /// iOS), from `GET /me/surfaces`: the same rows the web app's Lexpad
    /// everywhere page reads. The server keeps `everUsed` once a phone
    /// session was opened, so it stays true after signing out there.
    pub async fn phone_used(&self) -> Result<bool, Failure> {
        let body = self
            .request(reqwest::Method::GET, "/me/surfaces", None, false)
            .await?;
        Ok(phone_used_in(&body))
    }

    /// The account's notebooks, as the API sends them.
    pub async fn notebooks(&self) -> Result<Vec<Value>, Failure> {
        let body = self
            .request(reqwest::Method::GET, "/notebooks", None, false)
            .await?;
        Ok(match body {
            Value::Array(items) => items,
            Value::Object(mut o) => match o.remove("items") {
                Some(Value::Array(items)) => items,
                _ => vec![],
            },
            _ => vec![],
        })
    }

    /// Asks the model for one card and waits for it. The sentence the word was
    /// met in goes along as the hint, so the meaning fits the context.
    pub async fn lookup(
        &self,
        notebook_id: &str,
        headword: &str,
        hint: Option<&str>,
        surface: Option<Surface>,
    ) -> Result<Value, Failure> {
        let mut body = json!({ "notebookId": notebook_id, "words": [headword] });
        if let Some(h) = hint {
            body["hint"] = json!(h);
        }
        let mut job = self
            .request_from(
                reqwest::Method::POST,
                "/ai/cards",
                Some(&body),
                true,
                surface,
            )
            .await?;
        for _ in 0..POLL_TIMES {
            let status = job.get("status").and_then(Value::as_str).unwrap_or("");
            if status != "queued" && status != "running" {
                break;
            }
            tokio::time::sleep(POLL_EVERY).await;
            let id = job
                .get("id")
                .and_then(Value::as_str)
                .ok_or(Failure::AiUnavailable)?
                .to_owned();
            job = self
                .request(reqwest::Method::GET, &format!("/ai/jobs/{id}"), None, false)
                .await?;
        }
        if job.get("status").and_then(Value::as_str) != Some("done") {
            return Err(Failure::AiUnavailable);
        }
        job.get("cards")
            .and_then(Value::as_array)
            .and_then(|cards| cards.first().cloned())
            .ok_or(Failure::AiUnavailable)
    }

    /// Adds one word to a notebook and returns its id.
    pub async fn add_word(
        &self,
        notebook_id: &str,
        word: &Value,
        surface: Option<Surface>,
    ) -> Result<String, Failure> {
        let body = json!({ "items": [word] });
        let created = self
            .request_from(
                reqwest::Method::POST,
                &format!("/notebooks/{notebook_id}/words"),
                Some(&body),
                true,
                surface,
            )
            .await?;
        created
            .as_array()
            .and_then(|a| a.first())
            .and_then(|w| w.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or(Failure::Error)
    }
}

/// What a window needs to say a daily number refused: the response's own
/// numbers (`surfaceLimit`), the plan they are (Free or Pro, from the plan
/// numbers in GET /config), and Pro's number on that surface for a Free
/// account. Nothing here is typed by hand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitNotice {
    /// "words" (nothing saved) or "cards" (saved without a meaning).
    pub kind: &'static str,
    /// "desktop" or "player".
    pub surface: String,
    pub per_day: u32,
    pub left: u32,
    /// The learner's next midnight, as the server sent it (RFC 3339).
    pub resets_at: String,
    /// "free" or "pro".
    pub plan: &'static str,
    /// Pro's number on this surface, for a Free account; absent on Pro.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pro_per_day: Option<u32>,
}

impl LimitNotice {
    /// Reads a refusal's `surfaceLimit` with the plan numbers of GET /config
    /// `limits` (`free`/`pro` `desktopDaily`, `playerDaily`). A refusal whose
    /// number is Pro's and not Free's is a Pro account's.
    pub fn from_refusal(f: Failure, limit: &Value, config: Option<&Value>) -> Option<Self> {
        let surface = limit.get("surface")?.as_str()?.to_owned();
        let num = |v: Option<&Value>| {
            v.and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };
        let per_day = num(limit.get("perDay"))?;
        let left = num(limit.get("left")).unwrap_or(0);
        let resets_at = limit.get("resetsAt")?.as_str()?.to_owned();
        let field = match surface.as_str() {
            "player" => "playerDaily",
            _ => "desktopDaily",
        };
        let plan_number =
            |plan: &str| num(config.and_then(|c| c.get(plan)).and_then(|p| p.get(field)));
        let (free, pro) = (plan_number("free"), plan_number("pro"));
        let is_pro = pro == Some(per_day) && free != Some(per_day);
        Some(LimitNotice {
            kind: if f == Failure::DailyLimit {
                "words"
            } else {
                "cards"
            },
            surface,
            per_day,
            left,
            resets_at,
            plan: if is_pro { "pro" } else { "free" },
            pro_per_day: if is_pro { None } else { pro },
        })
    }
}

/// The phone apps among the API's surfaces.
const PHONE_SURFACES: [&str; 2] = ["android", "ios"];

/// Whether a `/me/surfaces` answer has a phone app this account has used.
/// Anything not shaped like the contract's `SurfaceList` reads as "not used",
/// which only keeps the tray offering the phone.
pub fn phone_used_in(body: &Value) -> bool {
    body.get("surfaces")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                row.get("surface")
                    .and_then(Value::as_str)
                    .is_some_and(|s| PHONE_SURFACES.contains(&s))
                    && row.get("everUsed").and_then(Value::as_bool) == Some(true)
            })
        })
}

/// The API's refusal, as a failure the popup can phrase. A daily number
/// that refused says so with its numbers (`surfaceLimit`, since the
/// surface-limits release); any other refused AI call is only "not
/// available right now".
fn failure(status: u16, code: &str, surface_limit: bool) -> Failure {
    match (status, code) {
        (409, _) | (_, "duplicate_headword") => Failure::Duplicate,
        (429, "daily_limit") => Failure::DailyLimit,
        (429, "ai_quota_exceeded") if surface_limit => Failure::CardsUsedUp,
        (429 | 503, _) | (_, "email_unverified" | "ai_disabled" | "ai_quota_exceeded") => {
            Failure::AiUnavailable
        }
        (401, _) => Failure::SignedOut,
        (404, "notebook_not_found") => Failure::NoNotebook,
        _ => Failure::Error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Memory;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A tiny HTTP server: `handle(method_and_path, body)` answers (status, json).
    async fn serve<F>(handle: F) -> String
    where
        F: Fn(&str, &str, &str) -> (u16, String) + Send + Sync + 'static,
    {
        serve_head(move |line, head, body| {
            let auth = head
                .lines()
                .find_map(|l| l.strip_prefix("authorization: Bearer "))
                .unwrap_or("");
            handle(line, auth, body)
        })
        .await
    }

    /// The same, handing over the whole request head (lower-case header names).
    async fn serve_head<F>(handle: F) -> String
    where
        F: Fn(&str, &str, &str) -> (u16, String) + Send + Sync + 'static,
    {
        serve_slow(move |line, head, body| {
            let (status, out) = handle(line, head, body);
            (status, out, 0)
        })
        .await
    }

    /// The same, answering after the given milliseconds (a slow or hung server).
    async fn serve_slow<F>(handle: F) -> String
    where
        F: Fn(&str, &str, &str) -> (u16, String, u64) + Send + Sync + 'static,
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = Arc::new(handle);
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let handle = handle.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        let n = s.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&buf).to_string();
                        if let Some(end) = text.find("\r\n\r\n") {
                            let len = text[..end]
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length: ")
                                        .map(|v| v.trim().parse::<usize>().unwrap())
                                })
                                .unwrap_or(0);
                            if buf.len() >= end + 4 + len {
                                let head = &text[..end];
                                let line = head.lines().next().unwrap_or_default();
                                let body = &text[end + 4..end + 4 + len];
                                let (status, out, delay) = handle(line, head, body);
                                if delay > 0 {
                                    tokio::time::sleep(Duration::from_millis(delay)).await;
                                }
                                let resp = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
                                let _ = s.write_all(resp.as_bytes()).await;
                                return;
                            }
                        }
                    }
                });
            }
        });
        format!("http://{addr}")
    }

    fn signed_in() -> Arc<Memory> {
        let store = Arc::new(Memory::default());
        store
            .save(&Saved {
                refresh_token: "rt-1".into(),
                user: User {
                    id: "u".into(),
                    email: "e@example.com".into(),
                    display_name: "E".into(),
                },
            })
            .unwrap();
        store
    }

    const SESSION: &str = r#"{"accessToken":"at-2","expiresIn":900,"refreshToken":"rt-2","user":{"id":"u","email":"e@example.com","displayName":"E"}}"#;

    #[tokio::test]
    async fn refreshes_once_for_many_callers_and_rotates_the_saved_token() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let r = refreshes.clone();
        let base = serve(move |line, auth, _| {
            if line.starts_with("POST /api/v1/auth/refresh") {
                r.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(50));
                return (200, SESSION.into());
            }
            if auth == "at-2" {
                (200, r#"{"items":[{"id":"n1"}]}"#.into())
            } else {
                (401, "{}".into())
            }
        })
        .await;
        let store = signed_in();
        let api = Arc::new(Api::new(&base, store.clone()));
        let calls: Vec<_> = (0..5)
            .map(|_| {
                let a = api.clone();
                tokio::spawn(async move { a.notebooks().await })
            })
            .collect();
        for c in calls {
            assert_eq!(c.await.unwrap().unwrap().len(), 1);
        }
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
        assert_eq!(store.load().unwrap().unwrap().refresh_token, "rt-2");
    }

    #[test]
    fn a_phone_app_counts_only_once_it_was_used() {
        let rows = |android: bool, ios: bool| {
            json!({ "surfaces": [
                { "surface": "web", "release": "live", "everUsed": true, "active": true },
                { "surface": "android", "release": "live", "everUsed": android, "active": false },
                { "surface": "ios", "release": "beta", "everUsed": ios, "active": false },
                { "surface": "desktop", "release": "live", "everUsed": true, "active": true },
            ]})
        };
        assert!(!phone_used_in(&rows(false, false)));
        assert!(phone_used_in(&rows(true, false)));
        assert!(phone_used_in(&rows(false, true)));
        // The computer and the web never count as a phone.
        assert!(!phone_used_in(&json!({ "surfaces": [
            { "surface": "desktop", "everUsed": true },
            { "surface": "extension", "everUsed": true },
        ]})));
        // Not the contract's shape: not used.
        assert!(!phone_used_in(&json!([])));
        assert!(!phone_used_in(
            &json!({ "surfaces": [{ "surface": "android", "everUsed": "yes" }] })
        ));
        assert!(!phone_used_in(&Value::Null));
    }

    #[tokio::test]
    async fn asks_the_surfaces_with_the_session() {
        let base = serve(|line, auth, _| {
            if line.starts_with("POST /api/v1/auth/refresh") {
                return (200, SESSION.into());
            }
            if line.starts_with("GET /api/v1/me/surfaces ") && auth == "at-2" {
                return (
                    200,
                    r#"{"surfaces":[{"surface":"ios","release":"live","everUsed":true,"active":false}]}"#
                        .into(),
                );
            }
            (404, "{}".into())
        })
        .await;
        assert_eq!(Api::new(&base, signed_in()).phone_used().await, Ok(true));
        // Signed out: no request, and the caller knows why.
        let none = Api::new(&base, Arc::new(Memory::default()));
        assert_eq!(none.phone_used().await, Err(Failure::SignedOut));
    }

    #[tokio::test]
    async fn a_refused_refresh_signs_out() {
        let base = serve(|_, _, _| (401, "{}".into())).await;
        let store = signed_in();
        let api = Api::new(&base, store.clone());
        assert_eq!(api.notebooks().await.unwrap_err(), Failure::SignedOut);
        assert!(store.load().unwrap().is_none());
        assert!(api.user().await.is_none());
    }

    /// A server that gives `rt-2` for `rt-1` once and, as the real one, ends
    /// the session when a spent token comes back.
    async fn rotating(slow_ms: u64) -> (String, Arc<AtomicUsize>) {
        let spent = Arc::new(AtomicUsize::new(0));
        let s = spent.clone();
        let base = serve_slow(move |line, _, body| {
            if line.starts_with("POST /api/v1/auth/refresh") {
                if !body.contains("rt-1") || s.fetch_add(1, Ordering::SeqCst) > 0 {
                    return (401, "{}".into(), 0);
                }
                return (200, SESSION.into(), slow_ms);
            }
            (200, "[]".into(), 0)
        })
        .await;
        (base, spent)
    }

    async fn stored(store: &Memory, token: &str) -> bool {
        for _ in 0..100 {
            let held = store.held.lock().unwrap().clone();
            if held.is_some_and(|s| s.refresh_token == token) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    #[tokio::test]
    async fn a_new_token_the_store_would_not_take_is_written_when_it_does() {
        let (base, _) = rotating(0).await;
        let store = signed_in();
        let api = Api::new(&base, store.clone());
        assert!(api.user().await.is_some());
        // Locked for the refresh's own write and the next two tries.
        store.away.store(3, Ordering::SeqCst);
        assert!(api.notebooks().await.unwrap().is_empty());
        assert_eq!(
            store.held.lock().unwrap().clone().unwrap().refresh_token,
            "rt-1"
        );
        assert!(stored(&store, "rt-2").await);
        assert!(!api.session.inner.lock().await.unsaved);
    }

    #[tokio::test]
    async fn a_waiting_write_never_brings_a_signed_out_session_back() {
        let (base, _) = rotating(0).await;
        let store = signed_in();
        let api = Api::new(&base, store.clone());
        assert!(api.user().await.is_some());
        store.away.store(2, Ordering::SeqCst);
        assert!(api.notebooks().await.unwrap().is_empty());
        api.sign_out().await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(store.held.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn a_caller_that_stops_waiting_does_not_lose_the_new_token() {
        let (base, spent) = rotating(100).await;
        let store = signed_in();
        let api = Api::new(&base, store.clone());
        let gone = tokio::time::timeout(Duration::from_millis(30), api.notebooks()).await;
        assert!(gone.is_err());
        assert!(stored(&store, "rt-2").await);
        assert!(api.notebooks().await.unwrap().is_empty());
        assert_eq!(spent.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn quitting_waits_for_the_refresh_in_flight_and_starts_no_other() {
        let (base, spent) = rotating(100).await;
        let store = signed_in();
        let api = Arc::new(Api::new(&base, store.clone()));
        let a = api.clone();
        let call = tokio::spawn(async move { a.notebooks().await });
        tokio::time::sleep(Duration::from_millis(30)).await;
        api.close().await;
        assert_eq!(store.load().unwrap().unwrap().refresh_token, "rt-2");
        assert!(call.await.unwrap().is_ok());
        api.session.inner.lock().await.access = None;
        assert_eq!(api.notebooks().await.unwrap_err(), Failure::Offline);
        assert_eq!(spent.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_store_that_cannot_be_read_yet_is_not_a_sign_out() {
        let (base, _) = rotating(0).await;
        // One failed read is read again at once.
        let store = signed_in();
        store.away.store(1, Ordering::SeqCst);
        let api = Api::new(&base, store.clone());
        assert_eq!(api.user().await.unwrap().id, "u");

        // Longer away: an error for the window, and the session is still there after.
        let store = signed_in();
        store.away.store(3, Ordering::SeqCst);
        let api = Api::new(&base, store.clone());
        assert_eq!(api.notebooks().await.unwrap_err(), Failure::Error);
        api.session.inner.lock().await.unread_until = None;
        assert!(api.notebooks().await.unwrap().is_empty());
        assert_eq!(store.load().unwrap().unwrap().refresh_token, "rt-2");
    }

    #[tokio::test]
    async fn a_401_refreshes_and_retries_once() {
        let seen = Arc::new(AtomicUsize::new(0));
        let s = seen.clone();
        let base = serve(move |line, auth, _| {
            if line.starts_with("POST /api/v1/auth/refresh") {
                return (200, SESSION.into());
            }
            s.fetch_add(1, Ordering::SeqCst);
            if auth == "at-2" {
                (200, "[]".into())
            } else {
                (401, "{}".into())
            }
        })
        .await;
        let api = Api::new(&base, signed_in());
        // An access token the server no longer takes.
        api.session.inner.lock().await.access =
            Some(("stale".into(), Instant::now() + Duration::from_secs(600)));
        assert!(api.notebooks().await.unwrap().is_empty());
        assert_eq!(seen.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn failures_are_phrased_like_the_extension() {
        assert_eq!(failure(409, "", false), Failure::Duplicate);
        assert_eq!(
            failure(429, "ai_quota_exceeded", false),
            Failure::AiUnavailable
        );
        assert_eq!(
            failure(403, "email_unverified", false),
            Failure::AiUnavailable
        );
        assert_eq!(failure(401, "", false), Failure::SignedOut);
        assert_eq!(failure(500, "", false), Failure::Error);
        // The surface-limits release: a daily number says so.
        assert_eq!(failure(429, "daily_limit", true), Failure::DailyLimit);
        assert_eq!(
            failure(429, "ai_quota_exceeded", true),
            Failure::CardsUsedUp
        );
        let api = Api::new("http://127.0.0.1:9", Arc::new(Memory::default()));
        assert_eq!(api.notebooks().await.unwrap_err(), Failure::SignedOut);
    }

    fn checked(base: &str, path: &str) -> crate::proxy::Checked {
        crate::proxy::check(
            base,
            &crate::proxy::Request {
                method: "GET".into(),
                url: format!("{base}/api/v1{path}"),
                headers: vec![("Authorization".into(), "Bearer forged".into())],
                body: None,
            },
        )
        .unwrap()
    }

    #[tokio::test]
    async fn forwarding_adds_the_session_and_never_a_token_from_the_window() {
        let base = serve(|line, auth, _| {
            if line.starts_with("POST /api/v1/auth/refresh") {
                return (200, SESSION.into());
            }
            assert!(line.starts_with("GET /api/v1/me "));
            // The window's own Authorization header was dropped.
            assert_eq!(auth, "at-2");
            (200, r#"{"id":"u"}"#.into())
        })
        .await;
        let api = Api::new(&base, signed_in());
        let res = api.forward(&checked(&base, "/me")).await.unwrap();
        assert_eq!(res.status().as_u16(), 200);
        assert_eq!(res.text().await.unwrap(), r#"{"id":"u"}"#);
    }

    #[tokio::test]
    async fn a_podcast_audio_read_goes_without_the_session_and_never_follows_a_redirect() {
        // A server of its own: it answers a redirect to itself and records every request head.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let heads = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = heads.clone();
        let target = base.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase());
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {target}/followed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let checked = crate::proxy::check(
            &base,
            &crate::proxy::Request {
                method: "GET".into(),
                url: format!("{base}/podcast-audio/ep1/a.mp3?t=tok"),
                headers: vec![
                    ("Range".into(), "bytes=0-99".into()),
                    ("Authorization".into(), "Bearer forged".into()),
                ],
                body: None,
            },
        )
        .unwrap();
        let api = Api::new(&base, signed_in());
        let res = api.forward_audio(&checked).await.unwrap();
        assert_eq!(res.status().as_u16(), 302);
        let heads = heads.lock().unwrap().clone();
        assert_eq!(heads.len(), 1, "the redirect was followed: {heads:?}");
        assert!(heads[0].starts_with("get /podcast-audio/ep1/a.mp3?t=tok "));
        assert!(heads[0].contains("range: bytes=0-99"));
        assert!(!heads[0].contains("authorization"), "{}", heads[0]);
    }

    #[tokio::test]
    async fn forwarding_without_a_session_goes_anonymous_and_a_refused_refresh_ends_it() {
        let base = serve(|_, auth, _| {
            assert_eq!(auth, "");
            (401, "{}".into())
        })
        .await;
        let api = Api::new(&base, Arc::new(Memory::default()));
        let res = api.forward(&checked(&base, "/me")).await.unwrap();
        assert_eq!(res.status().as_u16(), 401);

        let base = serve(|_, _, _| (401, "{}".into())).await;
        let store = signed_in();
        let api = Api::new(&base, store.clone());
        let res = api.forward(&checked(&base, "/words")).await.unwrap();
        assert_eq!(res.status().as_u16(), 401);
        assert!(store.load().unwrap().is_none());
    }

    #[tokio::test]
    async fn the_code_exchange_keeps_the_session() {
        let base = serve(|line, _, body| {
            assert!(line.starts_with("POST /api/v1/auth/desktop/token"));
            let v: Value = serde_json::from_str(body).unwrap();
            assert_eq!(v["device"]["platform"], "desktop");
            assert_eq!(v["codeVerifier"], "verifier");
            (200, SESSION.into())
        })
        .await;
        let store = Arc::new(Memory::default());
        let api = Api::new(&base, store.clone());
        let device = Device {
            platform: "desktop",
            device_id: "d".into(),
            device_name: "macOS".into(),
            app_version: "0.1.0".into(),
        };
        let user = api
            .exchange_code("code", "verifier", "http://127.0.0.1:1/callback", &device)
            .await
            .unwrap();
        assert_eq!(user.email, "e@example.com");
        assert_eq!(store.load().unwrap().unwrap().refresh_token, "rt-2");
    }

    #[tokio::test]
    async fn sign_in_with_apple_keeps_a_desktop_session() {
        let base = serve(|line, _, body| {
            assert!(line.starts_with("POST /api/v1/auth/apple"));
            let v: Value = serde_json::from_str(body).unwrap();
            assert_eq!(v["idToken"], "apple-token");
            assert_eq!(v["nonce"], "the-nonce-value-0123");
            assert_eq!(v["code"], "apple-code");
            assert_eq!(v["displayName"].as_str().unwrap().chars().count(), 120);
            assert_eq!(v["device"]["platform"], "desktop");
            (200, SESSION.into())
        })
        .await;
        let store = Arc::new(Memory::default());
        let api = Api::new(&base, store.clone());
        let device = Device {
            platform: "desktop",
            device_id: "d".into(),
            device_name: "macOS".into(),
            app_version: "0.1.0".into(),
        };
        let credential = crate::auth::AppleCredential {
            id_token: "apple-token".into(),
            code: Some("apple-code".into()),
            display_name: Some("a".repeat(200)),
        };
        let user = api
            .sign_in_with_apple(&credential, "the-nonce-value-0123", &device)
            .await
            .unwrap();
        assert_eq!(user.email, "e@example.com");
        assert_eq!(store.load().unwrap().unwrap().refresh_token, "rt-2");

        // A refusal (a bad token, an account in its deletion grace) keeps nothing.
        let base = serve(|_, _, _| (409, r#"{"code":"account_pending_deletion"}"#.into())).await;
        let store = Arc::new(Memory::default());
        let api = Api::new(&base, store.clone());
        assert_eq!(
            api.sign_in_with_apple(&credential, "the-nonce-value-0123", &device)
                .await
                .err(),
            Some(Failure::Error)
        );
        assert!(store.load().unwrap().is_none());
    }

    #[tokio::test]
    async fn the_surface_goes_only_while_the_server_takes_it() {
        for (config, expect) in [
            (r#"{"activity":true}"#, Some("desktop.shortcut")),
            (r#"{"text":{"read":1,"paste":1}}"#, None),
        ] {
            let seen: Arc<std::sync::Mutex<Vec<Option<String>>>> = Arc::default();
            let s = seen.clone();
            let configs = Arc::new(AtomicUsize::new(0));
            let c = configs.clone();
            let config = config.to_string();
            let base = serve_head(move |line, head, _| {
                if line.starts_with("POST /api/v1/auth/refresh") {
                    return (200, SESSION.into());
                }
                if line.starts_with("GET /api/v1/config") {
                    c.fetch_add(1, Ordering::SeqCst);
                    return (200, config.clone());
                }
                let surface = head
                    .lines()
                    .find_map(|l| l.strip_prefix("x-lexpad-surface: "))
                    .map(str::to_owned);
                s.lock().unwrap().push(surface);
                (200, r#"[{"id":"w1"}]"#.into())
            })
            .await;
            let api = Api::new(&base, signed_in());
            // As at start: the answer is read once, before any word.
            api.refresh_activity().await;
            let word = json!({ "headword": "hello" });
            assert_eq!(
                api.add_word("n1", &word, Some(Surface::Shortcut))
                    .await
                    .unwrap(),
                "w1"
            );
            api.add_word("n1", &word, Some(Surface::Shortcut))
                .await
                .unwrap();
            // Untagged calls never carry it, whatever the server says.
            api.add_word("n1", &word, None).await.unwrap();
            let seen = seen.lock().unwrap().clone();
            assert_eq!(
                seen,
                [expect.map(str::to_owned), expect.map(str::to_owned), None]
            );
            // The answer is kept: one read for all three calls.
            assert_eq!(configs.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn a_failed_read_keeps_the_last_answer_heard() {
        let up = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let flag = up.clone();
        let base = serve(move |_, _, _| {
            if flag.load(Ordering::SeqCst) {
                (200, r#"{"activity":true}"#.into())
            } else {
                (503, "{}".into())
            }
        })
        .await;
        let api = Api::new(&base, Arc::new(Memory::default()));
        assert!(api.refresh_activity().await);
        up.store(false, Ordering::SeqCst);
        assert!(api.refresh_activity().await, "one failed read keeps on");
        assert!(api.activity_now());
    }

    #[tokio::test]
    async fn a_config_that_cannot_be_read_is_off() {
        let base = serve(|_, _, _| (503, "{}".into())).await;
        let api = Api::new(&base, Arc::new(Memory::default()));
        assert!(!api.refresh_activity().await);
        assert!(!api.activity_now());
    }

    /// A server for the §10 gate tests: answers /config with `config` (None =
    /// a 500), a done AI job, and a created word; records every other
    /// request's activity headers, and how often /config was asked.
    async fn gate_server(
        config: Option<&'static str>,
    ) -> (String, Arc<std::sync::Mutex<Vec<String>>>, Arc<AtomicUsize>) {
        let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let configs = Arc::new(AtomicUsize::new(0));
        let (s, c) = (seen.clone(), configs.clone());
        let base = serve_head(move |line, head, _| {
            if line.starts_with("POST /api/v1/auth/refresh") {
                return (200, SESSION.into());
            }
            if line.starts_with("GET /api/v1/config") {
                c.fetch_add(1, Ordering::SeqCst);
                return match config {
                    Some(body) => (200, body.into()),
                    None => (500, "{}".into()),
                };
            }
            let tags: Vec<&str> = head
                .lines()
                .filter(|l| l.starts_with("x-lexpad-"))
                .collect();
            s.lock().unwrap().push(format!(
                "{} {}",
                line.split(' ').take(2).collect::<Vec<_>>().join(" "),
                tags.join(",")
            ));
            if line.starts_with("POST /api/v1/ai/cards") {
                return (
                    200,
                    r#"{"id":"j1","status":"done","cards":[{"headword":"hello"}]}"#.into(),
                );
            }
            (200, r#"[{"id":"w1"}]"#.into())
        })
        .await;
        (base, seen, configs)
    }

    #[tokio::test]
    async fn an_old_server_gets_no_activity_headers_on_lookup_or_add() {
        // No flag at all, and a /config that fails: both are "off".
        for config in [Some(r#"{"text":{"read":1,"paste":1}}"#), None] {
            let (base, seen, _) = gate_server(config).await;
            let api = Api::new(&base, signed_in());
            api.refresh_activity().await;
            api.lookup("n1", "hello", None, Some(Surface::Services))
                .await
                .unwrap();
            api.add_word("n1", &json!({ "headword": "hello" }), Some(Surface::Tray))
                .await
                .unwrap();
            assert_eq!(
                *seen.lock().unwrap(),
                ["POST /api/v1/ai/cards ", "POST /api/v1/notebooks/n1/words "],
                "{config:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_new_server_gets_the_surface_on_lookup_and_add() {
        let (base, seen, configs) = gate_server(Some(r#"{"activity":true}"#)).await;
        let api = Api::new(&base, signed_in());
        api.refresh_activity().await;
        api.lookup("n1", "hello", None, Some(Surface::Services))
            .await
            .unwrap();
        api.add_word("n1", &json!({ "headword": "hello" }), Some(Surface::Tray))
            .await
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            [
                "POST /api/v1/ai/cards x-lexpad-surface: desktop.services",
                "POST /api/v1/notebooks/n1/words x-lexpad-surface: desktop.tray"
            ]
        );
        assert_eq!(configs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_gate_belongs_to_the_server_not_the_account() {
        // Per process, per API origin: signing out and in as someone else
        // keeps the answer, because it says what the server takes, nothing
        // about who is signed in. No account data is kept with it.
        let (base, _seen, configs) = gate_server(Some(r#"{"activity":true}"#)).await;
        let api = Api::new(&base, signed_in());
        assert!(api.refresh_activity().await);
        api.sign_out().await;
        assert!(api.user().await.is_none());
        assert!(api.activity_now());
        assert_eq!(configs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_windows_calls_are_forwarded_as_they_are_whatever_the_gate() {
        // The proxy never asks /config: an old server just gets headers it
        // ignores, and the window's call (here the events batch) arrives
        // whole, body and all.
        let configs = Arc::new(AtomicUsize::new(0));
        let c = configs.clone();
        let base = serve_head(move |line, head, body| {
            if line.starts_with("POST /api/v1/auth/refresh") {
                return (200, SESSION.into());
            }
            if line.starts_with("GET /api/v1/config") {
                c.fetch_add(1, Ordering::SeqCst);
            }
            assert!(line.starts_with("POST /api/v1/events "));
            assert!(head.contains("x-lexpad-surface: desktop.player"));
            assert!(head.contains("x-lexpad-context: mkv"));
            assert_eq!(body, r#"{"events":[{"name":"player.open"}]}"#);
            (202, r#"{"accepted":1,"dropped":0}"#.into())
        })
        .await;
        use base64::Engine as _;
        let checked = crate::proxy::check(
            &base,
            &crate::proxy::Request {
                method: "POST".into(),
                url: format!("{base}/api/v1/events"),
                headers: vec![
                    ("Content-Type".into(), "application/json".into()),
                    ("X-Lexpad-Surface".into(), "desktop.player".into()),
                    ("X-Lexpad-Context".into(), "mkv".into()),
                ],
                body: Some(
                    base64::engine::general_purpose::STANDARD
                        .encode(br#"{"events":[{"name":"player.open"}]}"#),
                ),
            },
        )
        .unwrap();
        let api = Api::new(&base, signed_in());
        let res = api.forward(&checked).await.unwrap();
        assert_eq!(res.status().as_u16(), 202);
        assert_eq!(configs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_queued_player_word_goes_only_to_its_own_account_with_its_surface() {
        use crate::word_queue::{NewWord, PickedIn, WordQueue};
        let (base, seen, _) = gate_server(Some(r#"{"activity":true}"#)).await;
        let api = Api::new(&base, signed_in()); // signed in as "u"
        api.refresh_activity().await;
        let queue = WordQueue::load(None);
        let word = |headword: &str, from| NewWord {
            headword: headword.into(),
            lang: None,
            sentence: None,
            memo: None,
            from,
        };
        // Saved while another account was signed in on this computer: never sent as "u".
        queue
            .push(
                word("theirs", Some(PickedIn::Transcript))
                    .checked(Some("other".into()), 1)
                    .unwrap(),
            )
            .unwrap();
        queue
            .push(
                word("mine", Some(PickedIn::Transcript))
                    .checked(Some("u".into()), 1)
                    .unwrap(),
            )
            .unwrap();
        // Saved signed out a minute ago: goes to whoever signs in (word_queue.rs, within 24 h).
        queue
            .push(word("anyone", None).checked(None, 1).unwrap())
            .unwrap();
        let (sent, waiting) = queue.flush_at(&api, None, 1 + 60_000).await;
        assert_eq!((sent, waiting), (2, 1));
        assert_eq!(queue.list()[0].headword, "theirs");
        let adds: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with("POST "))
            .cloned()
            .collect();
        assert_eq!(
            adds,
            [
                "POST /api/v1/notebooks/w1/words x-lexpad-surface: desktop.player.transcript",
                "POST /api/v1/notebooks/w1/words x-lexpad-surface: desktop.player"
            ]
        );
    }

    #[tokio::test]
    async fn a_word_saved_signed_out_moves_only_within_24_hours_and_older_ones_stay_here() {
        use crate::word_queue::{NewWord, WordQueue, ANONYMOUS_MAX_AGE_MS, TOO_OLD};
        let (base, seen, _) = gate_server(Some(r#"{"activity":true}"#)).await;
        let api = Api::new(&base, signed_in());
        let queue = WordQueue::load(None);
        let now: u64 = 10 * ANONYMOUS_MAX_AGE_MS;
        let minute = 60_000;
        let word = |headword: &str, at: u64| {
            NewWord {
                headword: headword.into(),
                lang: None,
                sentence: None,
                memo: None,
                from: None,
            }
            .checked(None, at)
            .unwrap()
        };
        queue
            .push(word("fresh", now - (ANONYMOUS_MAX_AGE_MS - minute)))
            .unwrap(); // 23:59 ago
        queue
            .push(word("stale", now - (ANONYMOUS_MAX_AGE_MS + minute)))
            .unwrap(); // 24:01 ago
        queue.push(word("future", now + 60 * minute)).unwrap(); // the clock was put back an hour
        let (sent, waiting) = queue.flush_at(&api, None, now).await;
        assert_eq!((sent, waiting), (1, 2));
        let kept = queue.list();
        assert_eq!(
            kept.iter()
                .map(|p| (p.headword.as_str(), p.waiting.as_deref()))
                .collect::<Vec<_>>(),
            [("stale", Some(TOO_OLD)), ("future", Some(TOO_OLD))]
        );
        // Still never sent on a later try, and still on this computer.
        let (sent, waiting) = queue.flush_at(&api, None, now + minute).await;
        assert_eq!((sent, waiting), (0, 2));
        let posts = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with("POST "))
            .count();
        assert_eq!(posts, 1);
    }

    /// A server whose /config answers `{"activity":true}` after `delay_ms`;
    /// records the other requests' surface headers and the /config count.
    async fn slow_config(
        delay_ms: u64,
    ) -> (
        String,
        Arc<std::sync::Mutex<Vec<Option<String>>>>,
        Arc<AtomicUsize>,
    ) {
        let seen: Arc<std::sync::Mutex<Vec<Option<String>>>> = Arc::default();
        let configs = Arc::new(AtomicUsize::new(0));
        let (s, c) = (seen.clone(), configs.clone());
        let base = serve_slow(move |line, head, _| {
            if line.starts_with("POST /api/v1/auth/refresh") {
                return (200, SESSION.into(), 0);
            }
            if line.starts_with("GET /api/v1/config") {
                c.fetch_add(1, Ordering::SeqCst);
                return (200, r#"{"activity":true}"#.into(), delay_ms);
            }
            let surface = head
                .lines()
                .find_map(|l| l.strip_prefix("x-lexpad-surface: "))
                .map(str::to_owned);
            s.lock().unwrap().push(surface);
            if line.starts_with("POST /api/v1/ai/cards") {
                return (
                    200,
                    r#"{"id":"j1","status":"done","cards":[{"headword":"hello"}]}"#.into(),
                    0,
                );
            }
            (200, r#"[{"id":"w1"}]"#.into(), 0)
        })
        .await;
        (base, seen, configs)
    }

    #[tokio::test]
    async fn a_hung_config_never_delays_a_lookup_or_an_add() {
        let (base, seen, configs) = slow_config(60_000).await;
        let api = Api::new(&base, signed_in());
        let started = Instant::now();
        api.lookup("n1", "hello", None, Some(Surface::Shortcut))
            .await
            .unwrap();
        api.add_word(
            "n1",
            &json!({ "headword": "hello" }),
            Some(Surface::Shortcut),
        )
        .await
        .unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        // Unknown is "no": both went without the header.
        assert_eq!(*seen.lock().unwrap(), [None, None]);
        // The read was started in the background, once.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(configs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_slow_config_tags_the_calls_after_its_answer() {
        let (base, seen, configs) = slow_config(300).await;
        let api = Api::new(&base, signed_in());
        let word = json!({ "headword": "hello" });
        api.add_word("n1", &word, Some(Surface::Tray))
            .await
            .unwrap();
        // Joins the read the first call started rather than asking again.
        assert!(api.refresh_activity().await);
        api.add_word("n1", &word, Some(Surface::Tray))
            .await
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            [None, Some("desktop.tray".to_string())]
        );
        assert_eq!(configs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn many_callers_share_one_config_read() {
        let (base, _seen, configs) = slow_config(100).await;
        let api = Arc::new(Api::new(&base, signed_in()));
        let calls: Vec<_> = (0..8)
            .map(|_| {
                let a = api.clone();
                tokio::spawn(async move {
                    let _ = a.activity_now();
                    a.refresh_activity().await
                })
            })
            .collect();
        for c in calls {
            assert!(c.await.unwrap());
        }
        assert_eq!(configs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn one_word_sent_on_a_tap_whatever_its_age_never_to_another_account() {
        use crate::word_queue::{NewWord, PickedIn, Saved, WordQueue, TOO_OLD};
        let (base, seen, _) = gate_server(Some(r#"{"activity":true}"#)).await;
        let api = Api::new(&base, signed_in()); // signed in as "u"
        api.refresh_activity().await;
        let queue = WordQueue::load(None);
        let word = |headword: &str, lang: Option<&str>, account: Option<&str>| {
            NewWord {
                headword: headword.into(),
                lang: lang.map(str::to_owned),
                sentence: None,
                memo: None,
                from: Some(PickedIn::Transcript),
            }
            .checked(account.map(str::to_owned), 1) // saved at the dawn of time
            .unwrap()
        };
        let old = word("old", None, None);
        let theirs = word("theirs", None, Some("other"));
        let german = word("haus", Some("de"), None);
        for p in [&old, &theirs, &german] {
            queue.push(p.clone()).unwrap();
        }
        // The flush keeps the old anonymous ones here, marked too old.
        assert_eq!(queue.flush(&api, None).await, (0, 3));
        assert_eq!(queue.list()[0].waiting.as_deref(), Some(TOO_OLD));

        // A tap sends it anyway, with its own surface.
        match queue.send_one(&api, &old.id, None).await.unwrap() {
            Saved::Added { id, notebook_id } => {
                assert_eq!((id.as_str(), notebook_id.as_str()), ("w1", "w1"))
            }
            other => panic!("{other:?}"),
        }
        // Another account's word: refused, and it stays.
        assert_eq!(
            queue.send_one(&api, &theirs.id, None).await.unwrap_err(),
            "not_this_account"
        );
        // No notebook in its language: stays, with that reason.
        match queue.send_one(&api, &german.id, None).await.unwrap() {
            Saved::Queued {
                pending, reason, ..
            } => {
                assert_eq!((pending, reason.as_str()), (2, "no_notebook_for_language"))
            }
            other => panic!("{other:?}"),
        }
        let kept = queue.list();
        assert_eq!(
            kept.iter()
                .map(|p| (p.headword.as_str(), p.waiting.as_deref()))
                .collect::<Vec<_>>(),
            // Too old before the tap, too old after: the answer above said why it did not go.
            [("theirs", None), ("haus", Some(TOO_OLD))]
        );
        // words_pending's shape carries the mark for the Player to show.
        let shown = serde_json::to_value(&kept[1]).unwrap();
        assert_eq!(shown["waiting"], TOO_OLD);
        assert_eq!(
            queue.send_one(&api, "nope", None).await.unwrap_err(),
            "not_found"
        );
        let posts: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with("POST "))
            .cloned()
            .collect();
        assert_eq!(
            posts,
            ["POST /api/v1/notebooks/w1/words x-lexpad-surface: desktop.player.transcript"]
        );
    }

    #[tokio::test]
    async fn a_too_old_word_stays_too_old_when_a_tap_cannot_send_it() {
        use crate::word_queue::{NewWord, Saved, WordQueue, TOO_OLD};
        let word = |headword: &str, lang: Option<&str>| {
            NewWord {
                headword: headword.into(),
                lang: lang.map(str::to_owned),
                sentence: None,
                memo: None,
                from: None,
            }
            .checked(None, 1)
            .unwrap()
        };
        let reason = |answer: Result<Saved, String>| match answer.unwrap() {
            Saved::Queued { reason, .. } => reason,
            other => panic!("{other:?}"),
        };

        // No notebook in its language.
        let (base, _seen, _) = gate_server(Some(r#"{"activity":true}"#)).await;
        let api = Api::new(&base, signed_in());
        let queue = WordQueue::load(None);
        let haus = word("haus", Some("de"));
        queue.push(haus.clone()).unwrap();
        queue.flush(&api, None).await;
        assert_eq!(queue.list()[0].waiting.as_deref(), Some(TOO_OLD));
        assert_eq!(
            reason(queue.send_one(&api, &haus.id, None).await),
            "no_notebook_for_language"
        );
        assert_eq!(queue.list()[0].waiting.as_deref(), Some(TOO_OLD));
        // And a later flush leaves the mark alone.
        queue.flush(&api, None).await;
        assert_eq!(queue.list()[0].waiting.as_deref(), Some(TOO_OLD));

        // Offline: nothing answers at all.
        let offline = Api::new("http://127.0.0.1:9", signed_in());
        let queue = WordQueue::load(None);
        let mut old = word("old", None);
        old.waiting = Some(TOO_OLD.into());
        queue.push(old.clone()).unwrap();
        assert_eq!(
            reason(queue.send_one(&offline, &old.id, None).await),
            "offline"
        );
        assert_eq!(queue.list()[0].waiting.as_deref(), Some(TOO_OLD));
    }

    /// A server for the daily numbers: /config with the plan numbers and the
    /// activity headers off; the words endpoint refuses with `refuse`
    /// (status, body). Records each POST with its surface header.
    async fn limits_server(
        refuse: (u16, &'static str),
    ) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
        let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let s = seen.clone();
        let base = serve_head(move |line, head, _| {
            if line.starts_with("POST /api/v1/auth/refresh") {
                return (200, SESSION.into());
            }
            if line.starts_with("GET /api/v1/config") {
                return (
                    200,
                    r#"{"activity":false,"limits":{"surfaceLimitsLive":true,
                        "free":{"desktopDaily":5,"playerDaily":5},
                        "pro":{"desktopDaily":200,"playerDaily":200,"unlimited":["appCardsDaily"],"dailyCeiling":1000}}}"#
                        .into(),
                );
            }
            if line.starts_with("GET /api/v1/notebooks") {
                return (200, r#"{"items":[{"id":"w1","targetLang":"en","isDefault":true}]}"#.into());
            }
            let surface = head
                .lines()
                .find_map(|l| l.strip_prefix("x-lexpad-surface: "))
                .unwrap_or("-");
            s.lock().unwrap().push(format!("{} {surface}", line.split(" HTTP").next().unwrap_or(line)));
            (refuse.0, refuse.1.into())
        })
        .await;
        (base, seen)
    }

    const PLAYER_FULL: &str = r#"{"type":"about:blank","title":"x","status":429,"code":"daily_limit",
        "surfaceLimit":{"surface":"player","perDay":5,"unlimited":false,"left":0,"resetsAt":"2026-11-10T21:00:00Z"}}"#;

    #[tokio::test]
    async fn the_players_daily_number_says_what_refused_it() {
        let (base, seen) = limits_server((429, PLAYER_FULL)).await;
        let api = Api::new(&base, signed_in());
        api.refresh_activity().await;
        let got = api
            .add_word("w1", &json!({ "headword": "hello" }), Some(Surface::Player))
            .await;
        assert_eq!(got.unwrap_err(), Failure::DailyLimit);
        // The Player's surface goes even with the activity headers off: it
        // picks the counter.
        assert_eq!(
            *seen.lock().unwrap(),
            ["POST /api/v1/notebooks/w1/words desktop.player"]
        );
        assert_eq!(
            api.limit_notice("player"),
            Some(LimitNotice {
                kind: "words",
                surface: "player".into(),
                per_day: 5,
                left: 0,
                resets_at: "2026-11-10T21:00:00Z".into(),
                plan: "free",
                pro_per_day: Some(200),
            })
        );
        assert_eq!(api.limit_notice("desktop"), None);
    }

    #[tokio::test]
    async fn the_rest_of_the_app_sends_no_surface_while_activity_is_off() {
        let (base, seen) = limits_server((429, PLAYER_FULL)).await;
        let api = Api::new(&base, signed_in());
        api.refresh_activity().await;
        let _ = api
            .add_word(
                "w1",
                &json!({ "headword": "hello" }),
                Some(Surface::Shortcut),
            )
            .await;
        assert_eq!(*seen.lock().unwrap(), ["POST /api/v1/notebooks/w1/words -"]);
        assert_eq!(Surface::Shortcut.counter(), "desktop");
        assert_eq!(Surface::PlayerTranscript.counter(), "player");
    }

    #[test]
    fn a_refusal_at_pros_number_is_a_pro_account() {
        let config = json!({"free":{"desktopDaily":5},"pro":{"desktopDaily":200}});
        let limit = json!({"surface":"desktop","perDay":200,"unlimited":false,"left":0,"resetsAt":"2026-11-10T21:00:00Z"});
        let n = LimitNotice::from_refusal(Failure::DailyLimit, &limit, Some(&config)).unwrap();
        assert_eq!((n.plan, n.pro_per_day), ("pro", None));
        let cards = json!({"surface":"desktop","perDay":5,"unlimited":false,"left":0,"resetsAt":"2026-11-10T21:00:00Z"});
        let n = LimitNotice::from_refusal(Failure::CardsUsedUp, &cards, Some(&config)).unwrap();
        assert_eq!(
            (n.kind, n.plan, n.pro_per_day),
            ("cards", "free", Some(200))
        );
        // Without the plan numbers, nothing is guessed about Pro.
        let n = LimitNotice::from_refusal(Failure::DailyLimit, &cards, None).unwrap();
        assert_eq!((n.plan, n.pro_per_day), ("free", None));
        assert!(LimitNotice::from_refusal(Failure::DailyLimit, &json!({}), None).is_none());
    }

    #[tokio::test]
    async fn used_up_ai_cards_are_told_apart_from_an_ai_outage() {
        let body = r#"{"status":429,"code":"ai_quota_exceeded",
            "surfaceLimit":{"surface":"desktop","perDay":5,"unlimited":false,"left":0,"resetsAt":"2026-11-10T21:00:00Z"}}"#;
        let (base, _) = limits_server((429, body)).await;
        let api = Api::new(&base, signed_in());
        api.refresh_activity().await;
        let got = api
            .lookup("w1", "hello", None, Some(Surface::Shortcut))
            .await;
        assert_eq!(got.unwrap_err(), Failure::CardsUsedUp);
        assert_eq!(api.limit_notice("desktop").map(|n| n.kind), Some("cards"));
        let (base, _) = limits_server((429, r#"{"status":429,"code":"ai_quota_exceeded"}"#)).await;
        let api = Api::new(&base, signed_in());
        let got = api
            .lookup("w1", "hello", None, Some(Surface::Shortcut))
            .await;
        assert_eq!(got.unwrap_err(), Failure::AiUnavailable);
    }

    #[tokio::test]
    async fn a_word_the_daily_number_refused_waits_for_midnight_then_goes() {
        use crate::word_queue::{at_ms, NewWord, PickedIn, WordQueue, DAILY_LIMIT};
        let (base, seen) = limits_server((429, PLAYER_FULL)).await;
        let api = Api::new(&base, signed_in());
        api.refresh_activity().await;
        let queue = WordQueue::load(None);
        let now = at_ms("2026-11-10T20:00:00Z").unwrap();
        let word = NewWord {
            headword: "hello".into(),
            lang: Some("en".into()),
            sentence: None,
            memo: None,
            from: Some(PickedIn::Subtitles),
        }
        .checked(Some("u".into()), now)
        .unwrap();
        queue.push(word).unwrap();
        // Refused: kept, never dropped, held until the learner's midnight.
        assert_eq!(queue.flush_at(&api, None, now).await, (0, 1));
        let kept = &queue.list()[0];
        assert_eq!(kept.waiting.as_deref(), Some(DAILY_LIMIT));
        assert_eq!(kept.not_before, at_ms("2026-11-10T21:00:00Z"));
        let posts = seen.lock().unwrap().len();
        // Before midnight nothing is asked again.
        assert_eq!(queue.flush_at(&api, None, now + 60_000).await, (0, 1));
        assert_eq!(seen.lock().unwrap().len(), posts);
        // After it, it is sent again.
        queue
            .flush_at(&api, None, at_ms("2026-11-10T21:00:01Z").unwrap())
            .await;
        assert_eq!(seen.lock().unwrap().len(), posts + 1);
    }
}
