//! The provider trait — what each passkey provider must implement.

use crate::session::Session;
use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    Privy,
    Turnkey,
    /// Test-only provider that produces canned data without touching the network.
    Mock,
}

impl ProviderId {
    pub fn as_str(self) -> &'static str {
        match self {
            ProviderId::Privy => "privy",
            ProviderId::Turnkey => "turnkey",
            ProviderId::Mock => "mock",
        }
    }
}

impl std::fmt::Display for ProviderId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ProviderId {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "privy" => Ok(Self::Privy),
            "turnkey" => Ok(Self::Turnkey),
            "mock" => Ok(Self::Mock),
            other => Err(anyhow::anyhow!("unknown provider: {other}")),
        }
    }
}

/// Per-provider parameters the user typed at the prompt or read from config.
/// The gateway passes these through `LoginRequest` to the provider's `auth_url`.
#[derive(Debug, Clone, Default)]
pub struct LoginRequest {
    /// Gateway's bound base URL, e.g. `http://127.0.0.1:62912`. Providers
    /// construct their own routes off this (e.g. `<base>/callback`,
    /// `<base>/turnkey-auth`).
    pub base_url: String,
    /// Convenience: the standard GET callback URL (`<base>/callback`).
    /// Providers that only need this can use it directly.
    pub callback_url: String,
    /// Anti-CSRF / replay-attack token. Gateway generates, provider echoes
    /// back. Callback handler MUST verify it matches before accepting the
    /// response.
    pub state: String,
    /// User-visible label for the resulting session ("default", "mainnet"…).
    pub label: String,
}

/// What the provider returns after handling the callback.
#[derive(Debug, Clone)]
pub struct AuthResult {
    pub session: Session,
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn id(&self) -> ProviderId;

    /// The URL we should redirect the user's browser to in order to start the
    /// passkey login flow. The provider builds this with its own app
    /// credentials + the callback URL + state nonce. For providers that need
    /// us to self-host a JS bridge page, return a URL pointing to one of our
    /// own routes (e.g. `<base_url>/turnkey-auth?...`).
    fn auth_url(&self, req: &LoginRequest) -> Result<String>;

    /// Called when the browser hits the standard GET `/callback`. Default
    /// implementation errors — providers that use a different callback shape
    /// (e.g. POST with JSON body) override `handle_post_callback` instead.
    async fn handle_callback(
        &self,
        _req: &LoginRequest,
        _query: &std::collections::HashMap<String, String>,
    ) -> Result<AuthResult> {
        Err(anyhow::anyhow!(
            "this provider doesn't use the GET /callback route"
        ))
    }

    /// Called when the browser POSTs JSON to our provider-specific endpoint
    /// (currently only `/turnkey-callback`). Default errors; only providers
    /// that need POST override.
    async fn handle_post_callback(
        &self,
        _req: &LoginRequest,
        _body: &serde_json::Value,
    ) -> Result<AuthResult> {
        Err(anyhow::anyhow!(
            "this provider doesn't accept POST callbacks"
        ))
    }
}
