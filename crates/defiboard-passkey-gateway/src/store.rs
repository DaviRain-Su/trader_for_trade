//! Keyring-backed session storage.
//!
//! One keyring entry per session, keyed by `(service, account)`:
//!   - service = "defiboard"
//!   - account = "<provider>:<label>"  (e.g. "privy:default")
//!
//! Value is a JSON-encoded `Session`.

use crate::provider::ProviderId;
use crate::session::Session;
use anyhow::{anyhow, Context, Result};

pub const KEYRING_SERVICE: &str = "defiboard";

#[derive(Debug, Clone)]
pub struct SessionStore;

impl SessionStore {
    pub fn account(provider: ProviderId, label: &str) -> String {
        format!("{}:{}", provider.as_str(), label)
    }

    /// Save a session. Overwrites any existing entry at the same key.
    pub fn save(session: &Session) -> Result<()> {
        let account = Self::account(session.provider, &session.label);
        let entry = keyring::Entry::new(KEYRING_SERVICE, &account)
            .with_context(|| format!("keyring entry {account}"))?;
        let json = serde_json::to_string(session).context("serialize session")?;
        entry.set_password(&json).context("write keyring")?;
        Ok(())
    }

    pub fn load(provider: ProviderId, label: &str) -> Result<Session> {
        let account = Self::account(provider, label);
        let entry = keyring::Entry::new(KEYRING_SERVICE, &account)
            .with_context(|| format!("keyring entry {account}"))?;
        let json = entry.get_password().map_err(|e| anyhow!("{e}"))?;
        let s: Session = serde_json::from_str(&json).context("decode session")?;
        Ok(s)
    }

    /// Like `load` but returns `Ok(None)` for the specific "no such entry" case.
    pub fn load_optional(provider: ProviderId, label: &str) -> Result<Option<Session>> {
        let account = Self::account(provider, label);
        let entry = keyring::Entry::new(KEYRING_SERVICE, &account)
            .with_context(|| format!("keyring entry {account}"))?;
        match entry.get_password() {
            Ok(json) => {
                let s: Session = serde_json::from_str(&json).context("decode session")?;
                Ok(Some(s))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(anyhow!("keyring read: {e}")),
        }
    }

    pub fn delete(provider: ProviderId, label: &str) -> Result<()> {
        let account = Self::account(provider, label);
        let entry = keyring::Entry::new(KEYRING_SERVICE, &account)
            .with_context(|| format!("keyring entry {account}"))?;
        entry
            .delete_credential()
            .map_err(|e| anyhow!("delete keyring entry {account}: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fake_session(provider: ProviderId, label: &str) -> Session {
        Session {
            provider,
            label: label.to_string(),
            solana_pubkey: "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i".to_string(),
            creds: json!({ "token": "fake-token-abc" }),
            expires_at: 9_999_999_999,
            issued_at: 1_000_000_000,
        }
    }

    /// Real keyring round-trip. Uses a randomized label so tests don't collide.
    /// Runs only on macOS / Linux / Windows where keyring is present; we use
    /// `#[ignore]` so CI / sandboxes that don't have a keyring don't break.
    #[test]
    #[ignore = "touches real OS keyring — run with `cargo test -- --ignored`"]
    fn round_trip_real_keyring() {
        let label = format!("test-{}", uuid::Uuid::new_v4());
        let s = fake_session(ProviderId::Mock, &label);
        SessionStore::save(&s).expect("save");
        let r = SessionStore::load(ProviderId::Mock, &label).expect("load");
        assert_eq!(r.solana_pubkey, s.solana_pubkey);
        assert_eq!(r.creds, s.creds);
        SessionStore::delete(ProviderId::Mock, &label).expect("delete");
        // Confirm gone.
        let missing = SessionStore::load_optional(ProviderId::Mock, &label).expect("opt");
        assert!(missing.is_none(), "should be gone after delete");
    }
}
