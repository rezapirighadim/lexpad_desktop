//! Where the session lives between runs: the operating system's credential
//! store (the macOS Keychain, the Windows Credential Manager), through the
//! keyring crate. Only the refresh token and who it belongs to are kept
//! there; the access token lives in memory and is refreshed at start.

use serde::{Deserialize, Serialize};

/// The service name the credential is filed under.
const SERVICE: &str = crate::config::BUNDLE_ID;

/// What the credential store holds.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub refresh_token: String,
    pub user: User,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    pub email: String,
    pub display_name: String,
}

/// Why the credential store did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// Not now: the Keychain is locked, the store's service is not up yet.
    /// Asked again later it may answer, so nothing is concluded from it.
    Unavailable(String),
    /// Asking again changes nothing, and on the Mac it would put the same
    /// Keychain question on the screen once more: the person said no to it,
    /// or the entry cannot be held.
    Refused(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Unavailable(e) => write!(f, "unavailable: {e}"),
            StoreError::Refused(e) => write!(f, "refused: {e}"),
        }
    }
}

impl From<keyring::Error> for StoreError {
    fn from(e: keyring::Error) -> Self {
        let text = e.to_string();
        let refused = match &e {
            keyring::Error::PlatformFailure(cause) | keyring::Error::NoStorageAccess(cause) => {
                said_no(cause.as_ref())
            }
            _ => true,
        };
        if refused {
            StoreError::Refused(text)
        } else {
            StoreError::Unavailable(text)
        }
    }
}

/// Whether macOS answers that the person turned the Keychain's question down
/// (errSecUserCanceled, errSecAuthFailed).
#[cfg(target_os = "macos")]
fn said_no(cause: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    cause
        .downcast_ref::<security_framework::base::Error>()
        .is_some_and(|e| matches!(e.code(), -128 | -25293))
}

/// Windows asks nobody before it reads or writes a credential.
#[cfg(not(target_os = "macos"))]
fn said_no(_cause: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    false
}

/// Reads and writes the saved session. A trait so tests can keep it in memory.
pub trait SessionStore: Send + Sync {
    /// The saved session; `Ok(None)` only when there is none.
    fn load(&self) -> Result<Option<Saved>, StoreError>;
    fn save(&self, saved: &Saved) -> Result<(), StoreError>;
    fn clear(&self);
}

/// The real store: one generic credential per API, so a development build
/// against a local API never reads or overwrites the production session.
pub struct Keyring {
    account: String,
}

impl Keyring {
    pub fn new(api_origin: &str) -> Self {
        Self {
            account: format!("session {api_origin}"),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, StoreError> {
        Ok(keyring::Entry::new(SERVICE, &self.account)?)
    }
}

impl SessionStore for Keyring {
    fn load(&self) -> Result<Option<Saved>, StoreError> {
        match self.entry()?.get_password() {
            // An entry that is not ours to read is no session.
            Ok(secret) => Ok(serde_json::from_str(&secret).ok()),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, saved: &Saved) -> Result<(), StoreError> {
        let json = serde_json::to_string(saved).map_err(|e| StoreError::Refused(e.to_string()))?;
        Ok(self.entry()?.set_password(&json)?)
    }

    fn clear(&self) {
        let cleared = self
            .entry()
            .and_then(|entry| match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(e.into()),
            });
        if let Err(e) = cleared {
            log::warn!("could not remove the saved session: {e}");
        }
    }
}

/// The sign-in a Mac copy waits for through `lexpad://auth/callback`
/// (auth::Pending), kept next to the session so a Lexpad quit meanwhile can
/// finish it when macOS starts it for the callback. One entry per API, like
/// the session; removed when answered, cancelled, timed out or expired.
pub struct PendingKeyring {
    account: String,
}

impl PendingKeyring {
    pub fn new(api_origin: &str) -> Self {
        Self {
            account: format!("pending sign-in {api_origin}"),
        }
    }

    fn entry(&self) -> Option<keyring::Entry> {
        keyring::Entry::new(SERVICE, &self.account)
            .map_err(|e| log::warn!("credential store unavailable: {e}"))
            .ok()
    }
}

impl crate::auth::PendingStore for PendingKeyring {
    fn load(&self) -> Option<crate::auth::Pending> {
        let secret = self.entry()?.get_password().ok()?;
        serde_json::from_str(&secret).ok()
    }

    fn save(&self, pending: &crate::auth::Pending) {
        let Some(entry) = self.entry() else {
            return;
        };
        if let Ok(json) = serde_json::to_string(pending) {
            if let Err(e) = entry.set_password(&json) {
                log::warn!("could not keep the waiting sign-in: {e}");
            }
        }
    }

    fn clear(&self) {
        if let Some(entry) = self.entry() {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(e) => log::warn!("could not remove the waiting sign-in: {e}"),
            }
        }
    }
}

/// Keeps nothing: the smoke test and the platforms whose sign-in is the
/// loopback (Windows), where a quit Lexpad cannot be reached anyway.
pub struct NoPending;

impl crate::auth::PendingStore for NoPending {
    fn load(&self) -> Option<crate::auth::Pending> {
        None
    }
    fn save(&self, _pending: &crate::auth::Pending) {}
    fn clear(&self) {}
}

/// An in-memory store for tests. `away` counts the calls it still fails, as
/// a locked Keychain does.
#[cfg(test)]
#[derive(Default)]
pub struct Memory {
    pub held: std::sync::Mutex<Option<Saved>>,
    pub away: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
impl Memory {
    fn answers(&self) -> Result<(), StoreError> {
        use std::sync::atomic::Ordering::SeqCst;
        if self.away.load(SeqCst) == 0 {
            return Ok(());
        }
        self.away.fetch_sub(1, SeqCst);
        Err(StoreError::Unavailable("locked".into()))
    }
}

#[cfg(test)]
impl SessionStore for Memory {
    fn load(&self) -> Result<Option<Saved>, StoreError> {
        self.answers()?;
        Ok(self.held.lock().unwrap().clone())
    }
    fn save(&self, saved: &Saved) -> Result<(), StoreError> {
        self.answers()?;
        *self.held.lock().unwrap() = Some(saved.clone());
        Ok(())
    }
    fn clear(&self) {
        *self.held.lock().unwrap() = None;
    }
}

// The keychain's own answers exist on the Mac only.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn a_no_to_the_keychain_question_is_final_and_a_locked_keychain_is_not() {
        let e = |code| {
            StoreError::from(keyring::Error::PlatformFailure(Box::new(
                security_framework::base::Error::from_code(code),
            )))
        };
        assert!(matches!(e(-128), StoreError::Refused(_)));
        assert!(matches!(e(-25293), StoreError::Refused(_)));
        assert!(matches!(e(-25308), StoreError::Unavailable(_)));
        assert!(matches!(
            StoreError::from(keyring::Error::TooLong("password".into(), 2560)),
            StoreError::Refused(_)
        ));
    }
}
