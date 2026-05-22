//! End-to-end test of the gateway server + Mock provider.
//!
//! - Starts the axum server on a random localhost port
//! - Mock provider's `auth_url` is itself a `/callback?...` URL
//! - We `reqwest::get(auth_url)` to simulate the browser
//! - Asserts that the session is delivered through the oneshot channel
//! - Asserts state-nonce mismatch is rejected

use defiboard_passkey_gateway::auth_state::AuthState;
use defiboard_passkey_gateway::provider::{LoginRequest, Provider};
use defiboard_passkey_gateway::providers::MockProvider;
use defiboard_passkey_gateway::server;
use std::sync::Arc;
use std::time::Duration;

const TEST_PUBKEY: &str = "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i";

async fn make_gateway() -> anyhow::Result<(
    String, // callback URL
    String, // auth URL (browser would navigate here)
    tokio::sync::oneshot::Receiver<anyhow::Result<defiboard_passkey_gateway::provider::AuthResult>>,
)> {
    let provider: Arc<dyn Provider> = Arc::new(MockProvider::new(TEST_PUBKEY));
    let state = uuid::Uuid::new_v4().to_string();
    let req = LoginRequest {
        base_url: String::new(),
        callback_url: String::new(),
        state: state.clone(),
        label: "test".to_string(),
    };
    let (auth, rx) = AuthState::new(state, req);
    let (addr, _h) = server::start(auth.clone(), provider.clone(), None).await?;
    let base_url = format!("http://{addr}");
    let callback_url = format!("{base_url}/callback");

    let mut req_with_urls = auth.request.clone();
    req_with_urls.base_url = base_url;
    req_with_urls.callback_url = callback_url.clone();
    let auth_url = provider.auth_url(&req_with_urls).expect("auth url");

    Ok((callback_url, auth_url, rx))
}

fn local_bind_is_forbidden(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied)
    })
}

async fn require_gateway() -> Option<(
    String,
    String,
    tokio::sync::oneshot::Receiver<anyhow::Result<defiboard_passkey_gateway::provider::AuthResult>>,
)> {
    match make_gateway().await {
        Ok(gateway) => Some(gateway),
        Err(err) if local_bind_is_forbidden(&err) => {
            eprintln!("skipping localhost callback test in restricted environment: {err:#}");
            None
        }
        Err(err) => panic!("start server: {err:#}"),
    }
}

#[tokio::test]
async fn happy_path_round_trip() {
    let Some((_cb, auth_url, rx)) = require_gateway().await else {
        return;
    };
    // Simulate the browser hitting the auth URL → which (for Mock) redirects
    // straight to the callback with code+state.
    let resp = reqwest::get(&auth_url).await.expect("hit auth_url");
    assert!(resp.status().is_success(), "callback returned non-2xx");

    let auth_result = tokio::time::timeout(Duration::from_secs(2), rx)
        .await
        .expect("oneshot timeout")
        .expect("oneshot dropped")
        .expect("provider error");

    let s = auth_result.session;
    assert_eq!(s.solana_pubkey, TEST_PUBKEY);
    assert_eq!(s.label, "test");
    assert_eq!(s.provider.as_str(), "mock");
    assert!(s.expires_at > s.issued_at);
}

#[tokio::test]
async fn state_mismatch_rejected() {
    let Some((callback_url, _auth_url, rx)) = require_gateway().await else {
        return;
    };
    // Wrong state nonce → handler should return 400, and the oneshot should
    // never resolve.
    let bad_url = format!("{callback_url}?code=mock-code-abc&state=wrong-nonce");
    let resp = reqwest::get(&bad_url).await.expect("hit bad url");
    assert_eq!(resp.status(), reqwest::StatusCode::BAD_REQUEST);

    let r = tokio::time::timeout(Duration::from_millis(300), rx).await;
    assert!(r.is_err(), "oneshot must NOT resolve on state mismatch");
}

#[tokio::test]
async fn callback_idempotent_after_first_delivery() {
    let Some((_cb, auth_url, rx)) = require_gateway().await else {
        return;
    };
    // First hit completes the flow.
    let resp1 = reqwest::get(&auth_url).await.expect("first cb");
    assert!(resp1.status().is_success());
    let _ = tokio::time::timeout(Duration::from_secs(2), rx)
        .await
        .expect("oneshot timeout")
        .expect("oneshot dropped");

    // Second hit should still return 200 (so browser shows a page) but NOT
    // double-deliver.
    let resp2 = reqwest::get(&auth_url).await.expect("second cb");
    assert!(resp2.status().is_success());
    let body = resp2.text().await.unwrap_or_default();
    assert!(
        body.contains("Already received") || body.contains("Login complete"),
        "expected idempotency page; got: {body}"
    );
}
