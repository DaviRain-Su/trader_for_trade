//! Exercises the new `GET /turnkey-auth` + `POST /turnkey-callback` routes
//! with the real `TurnkeyBrowserProvider` impl. No live Turnkey call needed —
//! we drive the POST body ourselves the same way the browser bridge would.

use defiboard_passkey_gateway::auth_state::AuthState;
use defiboard_passkey_gateway::provider::{LoginRequest, Provider};
use defiboard_passkey_gateway::providers::turnkey::TurnkeyBrowserProvider;
use defiboard_passkey_gateway::server;
use std::sync::Arc;
use std::time::Duration;

type Gateway = (
    String, // base_url
    String, // turnkey-auth URL (local served, for legacy test)
    String, // turnkey-callback URL
    String, // state nonce
    tokio::sync::oneshot::Receiver<anyhow::Result<defiboard_passkey_gateway::provider::AuthResult>>,
);

async fn make_gateway() -> anyhow::Result<Gateway> {
    // For unit tests we override the bridge URL to the local gateway so
    // /turnkey-auth still serves the bundled HTML (production flow uses the
    // Cloudflare-hosted bridge instead).
    let provider: Arc<dyn Provider> = Arc::new(
        TurnkeyBrowserProvider::new("PARENT-ORG-ID", "AUTH-PROXY-CFG")
            .with_bridge_base_url("http://placeholder-fixed-in-test"),
    );
    let state = uuid::Uuid::new_v4().to_string();
    let req = LoginRequest {
        base_url: String::new(),
        callback_url: String::new(),
        state: state.clone(),
        label: "default".to_string(),
    };
    let (auth, rx) = AuthState::new(state.clone(), req);
    // Random port for tests so they don't collide with a real running gateway
    // (or with each other).
    let (addr, _h) = server::start(auth.clone(), provider.clone(), None).await?;
    let base_url = format!("http://{addr}");
    let mut req_urls = auth.request.clone();
    req_urls.base_url = base_url.clone();
    req_urls.callback_url = format!("{base_url}/callback");

    // For the legacy localhost-served bridge: hit the local /turnkey-auth
    // route directly, regardless of what the provider's production auth_url
    // returns. (Production flow points the browser at Cloudflare, not at us.)
    let auth_url = format!("{base_url}/turnkey-auth?state={state}");
    let cb_url = format!("{base_url}/turnkey-callback");
    Ok((base_url, auth_url, cb_url, state, rx))
}

fn local_bind_is_forbidden(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied)
    })
}

async fn require_gateway() -> Option<Gateway> {
    match make_gateway().await {
        Ok(gateway) => Some(gateway),
        Err(err) if local_bind_is_forbidden(&err) => {
            eprintln!("skipping localhost bridge test in restricted environment: {err:#}");
            None
        }
        Err(err) => panic!("start: {err:#}"),
    }
}

#[tokio::test]
async fn auth_page_serves_html() {
    let Some((_base, auth_url, _cb, _state, _rx)) = require_gateway().await else {
        return;
    };
    let resp = reqwest::get(&auth_url).await.expect("hit page");
    assert!(resp.status().is_success());
    let ct = resp
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap_or("").to_string())
        .unwrap_or_default();
    assert!(ct.contains("text/html"), "expected HTML, got {ct}");
    let body = resp.text().await.unwrap();
    // Sanity: it's our bridge page.
    assert!(body.contains("defiboard"));
    assert!(body.contains("Turnkey"));
}

#[tokio::test]
async fn post_callback_happy_path() {
    let Some((_base, _auth_url, cb_url, state, rx)) = require_gateway().await else {
        return;
    };
    let body = serde_json::json!({
        "state": state,
        "organization_id": "SUB-ORG-X",
        "session": {
            "api_public_key": "03aabbccdd",
            "api_private_key": "ff00112233",
            "expires_at": 1_900_000_000i64,
        },
        "wallet": {
            "solana_pubkey": "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i",
            "turnkey_private_key_id": "PK-UUID",
        }
    });
    let resp = reqwest::Client::new()
        .post(&cb_url)
        .json(&body)
        .send()
        .await
        .expect("post");
    assert!(resp.status().is_success(), "got {}", resp.status());

    let r = tokio::time::timeout(Duration::from_secs(2), rx)
        .await
        .expect("timeout")
        .expect("dropped")
        .expect("provider err");
    assert_eq!(
        r.session.solana_pubkey,
        "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i"
    );
    // The creds JSON should be ready to feed into solana-keychain's
    // TurnkeySignerConfig.
    let c = &r.session.creds;
    assert_eq!(c["organization_id"], "SUB-ORG-X");
    assert_eq!(
        c["public_key"],
        "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i"
    );
}

#[tokio::test]
async fn post_callback_rejects_state_mismatch() {
    let Some((_base, _auth_url, cb_url, _state, rx)) = require_gateway().await else {
        return;
    };
    let body = serde_json::json!({
        "state": "wrong-nonce",
        "organization_id": "SUB-ORG-X",
        "session": { "api_public_key": "x", "api_private_key": "y", "expires_at": 1i64 },
        "wallet": { "solana_pubkey": "z", "turnkey_private_key_id": "w" }
    });
    let resp = reqwest::Client::new()
        .post(&cb_url)
        .json(&body)
        .send()
        .await
        .expect("post");
    assert_eq!(resp.status(), reqwest::StatusCode::BAD_REQUEST);

    // Oneshot must not be triggered.
    let r = tokio::time::timeout(Duration::from_millis(300), rx).await;
    assert!(r.is_err(), "oneshot must NOT resolve on state mismatch");
}

#[tokio::test]
async fn post_callback_rejects_malformed_body() {
    let Some((_base, _auth_url, cb_url, state, _rx)) = require_gateway().await else {
        return;
    };
    // State valid, but session block missing.
    let body = serde_json::json!({ "state": state });
    let resp = reqwest::Client::new()
        .post(&cb_url)
        .json(&body)
        .send()
        .await
        .expect("post");
    assert_eq!(resp.status(), reqwest::StatusCode::BAD_REQUEST);
}
