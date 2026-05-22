//! Local HTTP callback server.
//!
//! Binds to `127.0.0.1` on an OS-assigned port. The actual address is returned
//! to the caller so it can be plugged into the `redirect_uri` we hand to the
//! provider.
//!
//! Endpoints:
//!   - `GET /healthz`            — sanity
//!   - `GET /callback?...`       — provider redirects here after passkey
//!
//! The callback returns a small HTML page to the browser saying "you can close
//! this window" — the actual `AuthResult` is delivered through the shared
//! `AuthState`'s oneshot channel back to the main task.

use crate::auth_state::AuthState;
use crate::provider::Provider;
use anyhow::{anyhow, Result};
use axum::extract::{Json, Query, State};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use axum::Router;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tower_http::cors::CorsLayer;

/// Bundled HTML page that runs `@turnkey/sdk-browser` to drive the passkey flow.
const TURNKEY_BRIDGE_HTML: &str = include_str!("../assets/turnkey_bridge.html");

#[derive(Clone)]
struct ServerCtx {
    auth: Arc<AuthState>,
    provider: Arc<dyn Provider>,
}

/// Start the local server. If `preferred_port` is `Some(p)`, bind to
/// `127.0.0.1:p` exactly — needed for providers (like Turnkey Auth Proxy) that
/// require an `allowed origin` registered in their dashboard, which can only
/// list exact URLs. If `None`, pick a random port via `127.0.0.1:0`.
///
/// Fails with a clear error if the preferred port is already in use, so the
/// user can kill whatever else is squatting on it.
pub async fn start(
    auth: Arc<AuthState>,
    provider: Arc<dyn Provider>,
    preferred_port: Option<u16>,
) -> Result<(SocketAddr, JoinHandle<()>)> {
    let ctx = ServerCtx { auth, provider };

    // CORS: when the bridge is hosted at https://defiboard.davirain.xyz,
    // POSTs to /turnkey-callback are cross-origin and require a matching
    // Access-Control-Allow-Origin reply for the preflight.
    let cors = CorsLayer::new()
        .allow_origin(
            "https://defiboard.davirain.xyz"
                .parse::<HeaderValue>()
                .expect("static origin"),
        )
        .allow_methods([Method::POST, Method::OPTIONS])
        .allow_headers([axum::http::header::CONTENT_TYPE]);

    let app = Router::new()
        .route("/healthz", get(healthz))
        .route("/callback", get(callback))
        // Legacy localhost-served bridge (still useful for the cleanup tool's
        // existing zombies that have rpId=localhost). New flows use the
        // Cloudflare-hosted bridge at https://defiboard.davirain.xyz.
        .route("/turnkey-auth", get(turnkey_auth_page))
        .route("/turnkey-callback", post(turnkey_callback))
        .with_state(ctx)
        .layer(cors);

    let bind_addr = match preferred_port {
        Some(p) => format!("127.0.0.1:{p}"),
        None => "127.0.0.1:0".to_string(),
    };
    let listener = match TcpListener::bind(&bind_addr).await {
        Ok(listener) => listener,
        Err(e) => {
            if let Some(port) = preferred_port {
                return Err(anyhow::Error::new(e).context(format!(
                    "bind {bind_addr} — that port is in use. \
                     Free it (e.g. `lsof -i :{port}`), or pass --random-port \
                     to use any port (but Turnkey will reject because its \
                     allowed-origins must list exact URLs)."
                )));
            }
            return Err(anyhow::Error::new(e).context(format!("bind {bind_addr}")));
        }
    };
    let addr = listener
        .local_addr()
        .map_err(|e| anyhow!("local_addr: {e}"))?;

    let handle = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::warn!("axum server exit: {e}");
        }
    });

    Ok((addr, handle))
}

/// Port that Turnkey Auth Proxy's `allowed_origins` must whitelist. Pinned
/// because Turnkey doesn't allow wildcard origins.
pub const TURNKEY_PINNED_PORT: u16 = 62912;

async fn healthz() -> &'static str {
    "ok"
}

async fn callback(
    State(ctx): State<ServerCtx>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    // Validate state nonce before doing anything else.
    match params.get("state") {
        Some(s) if s == &ctx.auth.state => {}
        _ => {
            tracing::warn!("callback: missing or mismatched state");
            return (
                StatusCode::BAD_REQUEST,
                Html("<h1>Login failed</h1><p>state mismatch (possible CSRF)</p>"),
            );
        }
    }

    // Hand off to the provider.
    let res = ctx
        .provider
        .handle_callback(&ctx.auth.request, &params)
        .await;
    let delivered = ctx.auth.deliver(res).await;
    if !delivered {
        return (
            StatusCode::OK,
            Html("<h1>Already received</h1><p>You can close this tab.</p>"),
        );
    }

    (
        StatusCode::OK,
        Html(
            r#"<!doctype html>
<html><head><meta charset="utf-8"><title>defiboard</title></head>
<body style="font-family:-apple-system,sans-serif;padding:2em;max-width:32em">
<h1 style="color:#0a0">Login complete</h1>
<p>You can close this tab and return to your terminal.</p>
</body></html>"#,
        ),
    )
}

/// Serve the static HTML page that loads @turnkey/sdk-browser. The page reads
/// `state` and `base_url` from URL params, drives WebAuthn, then POSTs results
/// to `/turnkey-callback`.
async fn turnkey_auth_page() -> impl IntoResponse {
    (
        StatusCode::OK,
        [("content-type", "text/html; charset=utf-8")],
        Html(TURNKEY_BRIDGE_HTML),
    )
}

/// Receives the session credentials from the JS bridge after a successful
/// passkey ceremony. Body shape is provider-defined; we forward verbatim.
async fn turnkey_callback(
    State(ctx): State<ServerCtx>,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    // State nonce arrives inside the JSON body (the bridge reads it from its
    // URL params then includes it in the POST).
    let state_ok = body
        .get("state")
        .and_then(|v| v.as_str())
        .map(|s| s == ctx.auth.state)
        .unwrap_or(false);
    if !state_ok {
        tracing::warn!("turnkey-callback: state mismatch");
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"state mismatch"})),
        );
    }

    let res = ctx
        .provider
        .handle_post_callback(&ctx.auth.request, &body)
        .await;
    let ok = res.is_ok();
    let delivered = ctx.auth.deliver(res).await;

    if !ok {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"provider rejected callback"})),
        );
    }
    if !delivered {
        return (
            StatusCode::OK,
            Json(serde_json::json!({"status":"already_received"})),
        );
    }
    (StatusCode::OK, Json(serde_json::json!({"status":"ok"})))
}
