//! What we persist into the keyring after a successful login.

use serde::{Deserialize, Serialize};

use crate::provider::ProviderId;

/// A session record. JSON-serialized into a single keyring entry per (provider, label).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub provider: ProviderId,
    /// User-visible label ("default", "mainnet", etc.).
    pub label: String,
    /// base58 Solana pubkey this session can sign for.
    pub solana_pubkey: String,
    /// Opaque provider-specific session blob (token, sub-org id, encrypted creds, etc.).
    /// JSON-encoded so providers can shape this however they want.
    pub creds: serde_json::Value,
    /// Unix seconds — when this session stops being valid. May need refresh before this.
    pub expires_at: i64,
    /// Unix seconds when we got it.
    pub issued_at: i64,
}

impl Session {
    /// True if the session still has at least `min_remaining_secs` of life left.
    /// Use a buffer (e.g. 60s) so signing doesn't fail mid-flight on expiry.
    pub fn fresh(&self, now_unix: i64, min_remaining_secs: i64) -> bool {
        self.expires_at - now_unix > min_remaining_secs
    }
}
