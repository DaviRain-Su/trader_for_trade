//! Mock provider for tests. Skips the network and returns a canned session.

use crate::provider::{AuthResult, LoginRequest, Provider, ProviderId};
use crate::session::Session;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::json;
use std::collections::HashMap;

pub struct MockProvider {
    /// Pubkey to return. Lets tests assert the session matches.
    pub pubkey: String,
}

impl MockProvider {
    pub fn new(pubkey: impl Into<String>) -> Self {
        Self {
            pubkey: pubkey.into(),
        }
    }
}

#[async_trait]
impl Provider for MockProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Mock
    }

    fn auth_url(&self, req: &LoginRequest) -> Result<String> {
        // The "auth URL" for the mock just immediately redirects back to the
        // callback URL with a synthetic code, so an in-test browser stub can
        // hit it and complete the flow.
        Ok(format!(
            "{}?code=mock-code-abc&state={}",
            req.callback_url, req.state
        ))
    }

    async fn handle_callback(
        &self,
        req: &LoginRequest,
        query: &HashMap<String, String>,
    ) -> Result<AuthResult> {
        let code = query
            .get("code")
            .ok_or_else(|| anyhow!("mock: no code in callback"))?;
        if code != "mock-code-abc" {
            return Err(anyhow!("mock: unexpected code"));
        }
        let now = current_unix();
        Ok(AuthResult {
            session: Session {
                provider: ProviderId::Mock,
                label: req.label.clone(),
                solana_pubkey: self.pubkey.clone(),
                creds: json!({ "mock_token": "fake-jwt" }),
                expires_at: now + 3600,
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
