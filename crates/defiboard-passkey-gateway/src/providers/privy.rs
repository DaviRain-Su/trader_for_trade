//! Privy adapter.
//!
//! **Status**: stub. The structure of the adapter is here; the actual Privy
//! API calls are TODO until we have a real Privy app ID to test against.
//!
//! ## Setup steps (for the user, when we wire this up):
//! 1. Sign up at https://dashboard.privy.io
//! 2. Create a new app, enable Solana wallets + passkey login
//! 3. Add `http://127.0.0.1:*` to the app's allowed redirect URIs
//! 4. Note the App ID; defiboard reads it from `PRIVY_APP_ID` env or
//!    `[passkey.privy].app_id` in defiboard config
//!
//! ## Flow (when implemented):
//! 1. Gateway builds `auth_url` =
//!    `https://auth.privy.io/oauth/authorize?
//!       response_type=code&client_id=<app_id>
//!       &redirect_uri=<our local cb>
//!       &scope=solana_wallets
//!       &state=<nonce>`
//! 2. Browser opens, user does email + passkey
//! 3. Privy redirects to `http://127.0.0.1:<port>/callback?code=...&state=...`
//! 4. `handle_callback` POSTs `{code, client_id, redirect_uri}` to Privy's
//!    `/oauth/token` endpoint → gets back access token + wallet info
//! 5. We build a Session with `creds = {access_token, refresh_token, wallet_id}`
//!
//! ## What's missing (to actually run live):
//! - Real exchange-code-for-token HTTP call
//! - Token refresh logic (Privy access tokens are short-lived)
//! - Mapping Privy "wallet" → Solana pubkey
//! - SolanaSigner wrapper that uses Privy's embedded-wallet sign API

use crate::provider::{AuthResult, LoginRequest, Provider, ProviderId};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::collections::HashMap;

pub struct PrivyProvider {
    pub app_id: String,
    /// Defaults to `https://auth.privy.io`; override for staging if Privy
    /// gives you a non-prod endpoint.
    pub auth_base: String,
}

impl PrivyProvider {
    pub fn new(app_id: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            auth_base: "https://auth.privy.io".to_string(),
        }
    }
}

#[async_trait]
impl Provider for PrivyProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Privy
    }

    fn auth_url(&self, _req: &LoginRequest) -> Result<String> {
        Err(anyhow!(
            "Privy adapter not yet implemented — need an app ID and the live \
             exchange-code-for-token flow. See providers/privy.rs"
        ))
    }

    async fn handle_callback(
        &self,
        _req: &LoginRequest,
        _query: &HashMap<String, String>,
    ) -> Result<AuthResult> {
        Err(anyhow!("Privy adapter not yet implemented"))
    }
}
