//! Turnkey browser-flow adapter.
//!
//! Flow:
//!   1. `auth_url` → `<gateway>/turnkey-auth?...` (our own self-hosted bridge page).
//!   2. Bridge page runs `@turnkey/sdk-browser`, the user does WebAuthn, a P-256
//!      "session keypair" is created bound to a `createReadWriteSession` activity.
//!   3. Bridge POSTs `{state, session, wallet, organization_id}` to
//!      `/turnkey-callback`.
//!   4. We unpack that into a [`Session`] whose `creds` JSON is shaped so the
//!      main `defiboard` CLI can construct a `solana_keychain::TurnkeySigner`
//!      from it (same struct fields, no new SDK needed downstream).
//!
//! **Live-test status**: the gateway-side Rust is real; the browser-side JS in
//! `assets/turnkey_bridge.html` is a sketch with explicit `LIVE TEST REQUIRED`
//! markers. To go live you need to:
//!   - Create a Turnkey parent organization
//!   - Replace the SDK pseudo-code in the bridge with real calls
//!   - Test in an actual browser against your org

use crate::provider::{AuthResult, LoginRequest, Provider, ProviderId};
use crate::session::Session;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub struct TurnkeyBrowserProvider {
    /// Turnkey parent organization ID (defiboard's, not the end user's).
    pub organization_id: String,
    /// Auth Proxy config ID — the bridge JS uses this to talk to Turnkey's
    /// hosted auth backend (https://authproxy.turnkey.com) without needing a
    /// parent-org API key on the user's machine.
    pub auth_proxy_config_id: String,
    /// Session TTL in seconds. Turnkey default 1800 (30 min); honor whatever
    /// the user set in the dashboard.
    pub expires_in_secs: u32,
    /// Where the bridge HTML is hosted. Default = the production
    /// Cloudflare-Pages-backed `https://defiboard.davirain.xyz/`. WebAuthn's
    /// rpId is derived from this host, so changing this strands all existing
    /// passkeys (they were registered against the old host).
    pub bridge_base_url: String,
}

/// Default production bridge host. Cloudflare Pages serves the same HTML the
/// gateway used to serve at `localhost:62912/turnkey-auth`. Changing this in
/// the binary effectively forces all users to re-enroll their passkeys.
pub const DEFAULT_BRIDGE_BASE_URL: &str = "https://defiboard.davirain.xyz";

impl TurnkeyBrowserProvider {
    pub fn new(
        organization_id: impl Into<String>,
        auth_proxy_config_id: impl Into<String>,
    ) -> Self {
        Self {
            organization_id: organization_id.into(),
            auth_proxy_config_id: auth_proxy_config_id.into(),
            expires_in_secs: 1800,
            bridge_base_url: DEFAULT_BRIDGE_BASE_URL.to_string(),
        }
    }

    /// Override the bridge host (e.g. for local-dev where you want to test
    /// against `http://localhost:62912` instead of the production domain).
    pub fn with_bridge_base_url(mut self, url: impl Into<String>) -> Self {
        self.bridge_base_url = url.into();
        self
    }
}

/// The expected shape of the JSON the bridge POSTs back to `/turnkey-callback`.
/// Keep this in sync with the `body` object in `assets/turnkey_bridge.html`.
#[derive(Debug, Deserialize)]
struct TurnkeyCallbackBody {
    #[allow(dead_code)] // state was already validated in the server handler.
    state: String,
    /// Sub-org that owns the user's wallets.
    organization_id: String,
    session: TurnkeySessionBlob,
    wallet: TurnkeyWalletBlob,
}

#[derive(Debug, Deserialize, Serialize)]
struct TurnkeySessionBlob {
    api_public_key: String,
    api_private_key: String,
    expires_at: i64,
}

#[derive(Debug, Deserialize, Serialize)]
struct TurnkeyWalletBlob {
    solana_pubkey: String,
    /// UUID of the Solana private key inside Turnkey. Needed for
    /// `TurnkeySignerConfig::private_key_id`.
    turnkey_private_key_id: String,
}

#[async_trait]
impl Provider for TurnkeyBrowserProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Turnkey
    }

    fn auth_url(&self, req: &LoginRequest) -> Result<String> {
        // Browser opens the bridge HTML at our production host. The callback
        // URL points back to the local gateway server. WebAuthn's rpId is
        // derived from the bridge's hostname — that's the whole point of
        // hosting it on a real domain.
        let callback = format!("{}/turnkey-callback", req.base_url);
        let u = format!(
            "{bridge}/?state={state}&callback={cb}&org_id={org}\
             &auth_proxy_config_id={apc}&expires_in={exp}",
            bridge = self.bridge_base_url.trim_end_matches('/'),
            state = url_encode(&req.state),
            cb = url_encode(&callback),
            org = url_encode(&self.organization_id),
            apc = url_encode(&self.auth_proxy_config_id),
            exp = self.expires_in_secs,
        );
        Ok(u)
    }

    async fn handle_post_callback(&self, req: &LoginRequest, body: &Value) -> Result<AuthResult> {
        let parsed: TurnkeyCallbackBody =
            serde_json::from_value(body.clone()).context("decode turnkey callback body")?;

        if parsed.session.api_public_key.trim().is_empty()
            || parsed.session.api_private_key.trim().is_empty()
        {
            return Err(anyhow!("session creds missing api keypair"));
        }
        if parsed.wallet.solana_pubkey.trim().is_empty()
            || parsed.wallet.turnkey_private_key_id.trim().is_empty()
        {
            return Err(anyhow!("wallet info missing pubkey or private_key_id"));
        }

        let now = current_unix();
        // The `creds` JSON is shaped to be a one-to-one map to
        // `solana_keychain::turnkey::TurnkeySignerConfig` minus the parent-org
        // fields (parent_org_id, etc. — those live in defiboard config).
        let creds = serde_json::json!({
            "api_public_key": parsed.session.api_public_key,
            "api_private_key": parsed.session.api_private_key,
            "organization_id": parsed.organization_id,
            "private_key_id": parsed.wallet.turnkey_private_key_id,
            "public_key": parsed.wallet.solana_pubkey,
        });

        Ok(AuthResult {
            session: Session {
                provider: ProviderId::Turnkey,
                label: req.label.clone(),
                solana_pubkey: parsed.wallet.solana_pubkey,
                creds,
                expires_at: parsed.session.expires_at,
                issued_at: now,
            },
        })
    }
}

fn current_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Minimal URL encoder for the chars we actually emit (alphanumeric, `-`, `_`,
/// `.`, `~` are safe; everything else gets percent-encoded). Avoids pulling
/// `urlencoding` for this one use site.
fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> LoginRequest {
        LoginRequest {
            base_url: "http://127.0.0.1:62912".to_string(),
            callback_url: "http://127.0.0.1:62912/callback".to_string(),
            state: "abc-state-nonce".to_string(),
            label: "default".to_string(),
        }
    }

    #[test]
    fn auth_url_includes_state_org_and_proxy() {
        let p = TurnkeyBrowserProvider::new("ORG-UUID", "APC-UUID");
        let u = p.auth_url(&req()).unwrap();
        // Production bridge URL — page served from real domain.
        assert!(u.starts_with("https://defiboard.davirain.xyz/"), "got: {u}");
        assert!(u.contains("state=abc-state-nonce"));
        assert!(u.contains("org_id=ORG-UUID"), "got: {u}");
        assert!(u.contains("auth_proxy_config_id=APC-UUID"), "got: {u}");
        assert!(u.contains("expires_in=1800"));
        // Callback URL points back at the local gateway.
        assert!(
            u.contains("callback=http%3A%2F%2F127.0.0.1%3A62912%2Fturnkey-callback"),
            "got: {u}"
        );
    }

    #[test]
    fn auth_url_respects_bridge_override() {
        // For local-dev: serve bridge on localhost too.
        let p = TurnkeyBrowserProvider::new("ORG", "APC")
            .with_bridge_base_url("http://localhost:62912");
        let u = p.auth_url(&req()).unwrap();
        assert!(u.starts_with("http://localhost:62912/"));
    }

    #[test]
    fn url_encode_escapes_unsafe_chars() {
        // Spaces / slashes / colons in base_url should percent-encode.
        let s = url_encode("http://x.y:1234/path?a=b c");
        // `:`, `/`, `?`, `=`, space are all NOT in the unreserved set.
        assert!(!s.contains("://"));
        assert!(s.contains("%3A"));
        assert!(s.contains("%2F"));
        assert!(s.contains("%20"));
    }

    #[tokio::test]
    async fn handle_post_callback_builds_keychain_compatible_creds() {
        let p = TurnkeyBrowserProvider::new("ORG-UUID", "APC-UUID");
        let body = serde_json::json!({
            "state": "abc-state-nonce",
            "organization_id": "SUB-ORG-X",
            "session": {
                "api_public_key": "03aabb",
                "api_private_key": "ffeedd",
                "expires_at": 1_900_000_000i64,
            },
            "wallet": {
                "solana_pubkey": "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i",
                "turnkey_private_key_id": "PK-UUID",
            }
        });
        let r = p.handle_post_callback(&req(), &body).await.expect("ok");
        assert_eq!(
            r.session.solana_pubkey,
            "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i"
        );
        let c = &r.session.creds;
        assert_eq!(c["organization_id"], "SUB-ORG-X");
        assert_eq!(c["private_key_id"], "PK-UUID");
        assert_eq!(c["api_public_key"], "03aabb");
        // The keys here MUST stay in lockstep with TurnkeySignerConfig.
        for k in [
            "api_public_key",
            "api_private_key",
            "organization_id",
            "private_key_id",
            "public_key",
        ] {
            assert!(c.get(k).is_some(), "missing keychain field: {k}");
        }
    }

    #[tokio::test]
    async fn handle_post_callback_rejects_empty_creds() {
        let p = TurnkeyBrowserProvider::new("ORG-UUID", "APC-UUID");
        let body = serde_json::json!({
            "state": "abc-state-nonce",
            "organization_id": "SUB-ORG-X",
            "session": {
                "api_public_key": "",
                "api_private_key": "ffeedd",
                "expires_at": 1_900_000_000i64,
            },
            "wallet": {
                "solana_pubkey": "8u",
                "turnkey_private_key_id": "PK",
            }
        });
        let err = p.handle_post_callback(&req(), &body).await.unwrap_err();
        assert!(err.to_string().contains("session creds"));
    }
}
