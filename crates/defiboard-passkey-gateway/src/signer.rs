//! Turn a stored keyring session into a signing [`Wallet`].
//!
//! Lives here (not in `defiboard-wallet`) because it needs the keyring
//! [`SessionStore`]; keeping the dependency edge gateway → wallet (not the
//! reverse) avoids dragging axum/keyring into every wallet consumer.

use crate::{ProviderId, SessionStore};
use anyhow::{anyhow, Context, Result};
use defiboard_wallet::{turnkey::TurnkeyCreds, Wallet};

/// Load a fresh session for `(provider, label)` and build a signing wallet from
/// it. Errors if the session is missing, expired (or within 30s of expiry), or
/// the provider can't sign.
pub fn session_wallet(provider: ProviderId, label: &str) -> Result<Wallet> {
    let session = SessionStore::load(provider, label).with_context(|| {
        format!(
            "no session in keyring for {provider}:{label} — run \
             `defiboard-passkey-gateway login --provider {provider} --label {label}` first"
        )
    })?;

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if !session.fresh(now, 30) {
        return Err(anyhow!(
            "session {provider}:{label} expired (or expires within 30s). Run \
             `defiboard-passkey-gateway login --provider {provider} --label {label}` again."
        ));
    }

    match provider {
        ProviderId::Turnkey => {
            // The bridge stores creds in TurnkeySignerConfig shape; reuse the
            // existing Turnkey wallet path verbatim.
            let creds: TurnkeyCreds = serde_json::from_value(session.creds.clone())
                .context("session creds don't decode as TurnkeyCreds")?;
            defiboard_wallet::turnkey::make_wallet(creds)
        }
        ProviderId::Privy => Err(anyhow!(
            "Privy session-backed signing isn't implemented (no Privy adapter yet)"
        )),
        ProviderId::Mock => Err(anyhow!(
            "Mock sessions can't sign — they're for gateway tests only"
        )),
    }
}
