//! Cleanup zombie Turnkey sub-orgs.
//!
//! Two-phase:
//!
//!   Phase 1 (Rust): use the parent org's API key to discover sub-orgs that
//!   have no wallets, and fetch each zombie's passkey credentialId via
//!   `list_users`. Turnkey REFUSES to let the parent delete sub-orgs directly
//!   (ORGANIZATION_MISMATCH), so we can only PREPARE here.
//!
//!   Phase 2 (Browser): the tool starts a localhost server + opens a page
//!   that, for each zombie, runs `loginWithPasskey({organizationId, allowCredentials})`
//!   then `deleteSubOrganization({deleteWithoutExport: true})`. `allowCredentials`
//!   constrains macOS's passkey picker to the one passkey associated with
//!   that specific zombie sub-org, so no guesswork.
//!
//! Required env vars:
//!   TURNKEY_API_PUBLIC_KEY            hex compressed P-256 pubkey of parent API key
//!   TURNKEY_API_PRIVATE_KEY{,_PATH}   privkey hex (or path to a file containing hex)
//!   PARENT_ORG_ID                     defaults to f42d5685-…
//!   AUTH_PROXY_CONFIG_ID              defaults to d3337af3-…
//!
//! Usage:
//!   export TURNKEY_API_PUBLIC_KEY=03...
//!   export TURNKEY_API_PRIVATE_KEY_PATH=~/turnkey-cleanup.key
//!   cargo run --release --example cleanup_zombie_suborgs -p defiboard-passkey-gateway

use anyhow::{anyhow, Context, Result};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use defiboard_passkey_gateway::{provider::ProviderId, SessionStore};
use p256::ecdsa::signature::Signer;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::env;
use std::io::{self, BufRead, Write};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

const API_BASE: &str = "https://api.turnkey.com";
const DEFAULT_PARENT_ORG: &str = "f42d5685-5e5e-4139-98ad-4208cfb31295";
const DEFAULT_AUTH_PROXY: &str = "d3337af3-c6c2-4f67-86b4-df87b76a4a78";
const BIND_PORT: u16 = 62912;
const DELETE_PAGE_HTML: &str = include_str!("../assets/turnkey_delete.html");

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ZombieInfo {
    org_id: String,
    credential_id: String, // base64url
}

#[derive(Clone, Debug, Serialize)]
struct ZombieJsonResponse {
    parent_org_id: String,
    auth_proxy_config_id: String,
    zombies: Vec<ZombieInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DeleteOutcome {
    Pending,
    Ok,
    Fail,
}

#[derive(Clone)]
struct AppState {
    cfg: ZombieJsonResponse,
    results: Arc<Mutex<HashMap<String, (DeleteOutcome, Option<String>)>>>,
}

#[derive(Debug, Deserialize)]
struct CallbackBody {
    org_id: String,
    success: bool,
    #[serde(default)]
    error: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let api_pub = env::var("TURNKEY_API_PUBLIC_KEY")
        .context("TURNKEY_API_PUBLIC_KEY env var required")?;
    let api_priv = read_priv_key()?;
    let parent_org =
        env::var("PARENT_ORG_ID").unwrap_or_else(|_| DEFAULT_PARENT_ORG.to_string());
    let auth_proxy =
        env::var("AUTH_PROXY_CONFIG_ID").unwrap_or_else(|_| DEFAULT_AUTH_PROXY.to_string());

    eprintln!("Parent org: {parent_org}");
    eprintln!("API pubkey: {}", &api_pub[..16.min(api_pub.len())]);

    // Identify the working sub-org via the Keychain session.
    let working = match SessionStore::load_optional(ProviderId::Turnkey, "default")? {
        Some(s) => {
            let id = s
                .creds
                .get("organization_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow!("session creds missing organization_id"))?
                .to_string();
            eprintln!("Working sub-org (will be preserved): {id}");
            Some(id)
        }
        None => {
            eprintln!("WARN: no Keychain session — can't identify working sub-org");
            None
        }
    };

    let http = reqwest::Client::new();

    // List sub-orgs.
    let suborgs = list_suborgs(&http, &api_pub, &api_priv, &parent_org).await?;
    eprintln!("\nFound {} sub-org(s) under parent.", suborgs.len());

    // Inspect each: how many wallets?
    let mut zombies = Vec::new();
    for so in &suborgs {
        let wallets = list_wallets(&http, &api_pub, &api_priv, so).await?;
        let is_working = working.as_deref() == Some(so);
        let tag = match (is_working, wallets.is_empty()) {
            (true, _) => "WORKING (preserve)",
            (false, true) => "ZOMBIE (will queue for browser-delete)",
            (false, false) => "NON-ZOMBIE (has wallets, leave alone)",
        };
        eprintln!("  {}  wallets={}  {}", so, wallets.len(), tag);
        if !is_working && wallets.is_empty() {
            zombies.push(so.clone());
        }
    }

    if zombies.is_empty() {
        eprintln!("\nNothing to delete. Exiting.");
        return Ok(());
    }

    // Look up each zombie's passkey credentialId.
    eprintln!(
        "\nFetching passkey credentialIds for {} zombie(s)…",
        zombies.len()
    );
    let mut zombie_infos = Vec::new();
    for org in &zombies {
        match fetch_credential_id(&http, &api_pub, &api_priv, org).await {
            Ok(cred_id) => {
                eprintln!("  {org}  credId {}…", &cred_id[..8.min(cred_id.len())]);
                zombie_infos.push(ZombieInfo {
                    org_id: org.clone(),
                    credential_id: cred_id,
                });
            }
            Err(e) => {
                eprintln!(
                    "  {org}  WARN: can't fetch credentialId ({e}). Skipping."
                );
            }
        }
    }

    if zombie_infos.is_empty() {
        eprintln!("\nNo usable zombies (missing credentialIds). Exiting.");
        return Ok(());
    }

    eprintln!(
        "\n{} sub-org(s) queued for browser-deletion:",
        zombie_infos.len()
    );
    for z in &zombie_infos {
        eprintln!("  {}", z.org_id);
    }
    eprint!("\nType 'yes' to open the browser flow: ");
    io::stderr().flush().ok();
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    if line.trim() != "yes" {
        eprintln!("aborted.");
        return Ok(());
    }

    // Spawn server with shared state.
    let cfg = ZombieJsonResponse {
        parent_org_id: parent_org.clone(),
        auth_proxy_config_id: auth_proxy.clone(),
        zombies: zombie_infos.clone(),
    };
    let results: Arc<Mutex<HashMap<String, (DeleteOutcome, Option<String>)>>> =
        Arc::new(Mutex::new(HashMap::new()));
    for z in &zombie_infos {
        results
            .lock()
            .await
            .insert(z.org_id.clone(), (DeleteOutcome::Pending, None));
    }
    let app_state = AppState { cfg, results: results.clone() };

    let listener =
        tokio::net::TcpListener::bind(format!("127.0.0.1:{BIND_PORT}")).await?;
    let addr = listener.local_addr()?;
    eprintln!("Server listening on http://{addr}");
    let app = Router::new()
        .route("/", get(|| async { Redirect::to("/turnkey-delete-page") }))
        .route("/turnkey-delete-page", get(serve_page))
        .route("/zombies.json", get(serve_zombies))
        .route("/turnkey-delete-callback", post(callback))
        .with_state(app_state);
    let server_task = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            eprintln!("axum exit: {e}");
        }
    });

    let url = format!("http://localhost:{BIND_PORT}/turnkey-delete-page");
    eprintln!("Opening browser: {url}");
    if let Err(e) = webbrowser::open(&url) {
        eprintln!("WARN: couldn't open browser automatically ({e}). Open the URL above.");
    }

    // Poll until everything either Ok or Fail (or 10-min timeout).
    let target_count = zombie_infos.len();
    let timeout = Duration::from_secs(600);
    let started = Instant::now();
    let mut last_summary = (0usize, 0usize);
    loop {
        let map = results.lock().await;
        let mut ok = 0usize;
        let mut fail = 0usize;
        let mut pending = 0usize;
        for (_, (o, _)) in map.iter() {
            match o {
                DeleteOutcome::Ok => ok += 1,
                DeleteOutcome::Fail => fail += 1,
                DeleteOutcome::Pending => pending += 1,
            }
        }
        drop(map);
        let summary = (ok, fail);
        if summary != last_summary {
            eprintln!(
                "Progress: ok={ok}/{target_count}  fail={fail}  pending={pending}"
            );
            last_summary = summary;
        }
        if pending == 0 {
            break;
        }
        if started.elapsed() > timeout {
            eprintln!("Timeout waiting for browser. Pending: {pending}");
            break;
        }
        tokio::time::sleep(Duration::from_millis(800)).await;
    }

    // Print summary.
    let map = results.lock().await;
    let mut ok_orgs = Vec::new();
    let mut fail_orgs = Vec::new();
    let mut pending_orgs = Vec::new();
    for z in &zombie_infos {
        match map.get(&z.org_id) {
            Some((DeleteOutcome::Ok, _)) => ok_orgs.push(z.org_id.clone()),
            Some((DeleteOutcome::Fail, e)) => {
                fail_orgs.push((z.org_id.clone(), e.clone().unwrap_or_default()));
            }
            _ => pending_orgs.push(z.org_id.clone()),
        }
    }
    drop(map);

    eprintln!("\n=== Summary ===");
    eprintln!("Deleted ok: {}", ok_orgs.len());
    for o in &ok_orgs {
        eprintln!("  {o}");
    }
    if !fail_orgs.is_empty() {
        eprintln!("Failed: {}", fail_orgs.len());
        for (o, e) in &fail_orgs {
            eprintln!("  {o}: {e}");
        }
    }
    if !pending_orgs.is_empty() {
        eprintln!("Still pending (you didn't finish in browser): {}", pending_orgs.len());
        for o in &pending_orgs {
            eprintln!("  {o}");
        }
    }
    eprintln!(
        "\nReminder: revoke this API key in Turnkey dashboard now that cleanup is done."
    );

    server_task.abort();
    Ok(())
}

async fn serve_page() -> impl IntoResponse {
    (
        StatusCode::OK,
        [("content-type", "text/html; charset=utf-8")],
        Html(DELETE_PAGE_HTML),
    )
}

async fn serve_zombies(State(s): State<AppState>) -> impl IntoResponse {
    Json(s.cfg.clone())
}

async fn callback(
    State(s): State<AppState>,
    Json(body): Json<CallbackBody>,
) -> impl IntoResponse {
    let outcome = if body.success {
        DeleteOutcome::Ok
    } else {
        DeleteOutcome::Fail
    };
    let mut m = s.results.lock().await;
    m.insert(body.org_id.clone(), (outcome, body.error));
    (StatusCode::OK, Json(json!({"status":"ok"})))
}

fn read_priv_key() -> Result<String> {
    let raw = if let Ok(v) = env::var("TURNKEY_API_PRIVATE_KEY") {
        v
    } else if let Ok(p) = env::var("TURNKEY_API_PRIVATE_KEY_PATH") {
        std::fs::read_to_string(&p).with_context(|| format!("read {p}"))?
    } else {
        return Err(anyhow!(
            "Set either TURNKEY_API_PRIVATE_KEY or TURNKEY_API_PRIVATE_KEY_PATH"
        ));
    };
    let clean: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let clean = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
        .unwrap_or(&clean)
        .to_string();
    // Turnkey's API key export uses the format `<hex>:<curve>`; keep only the hex prefix.
    let clean: String = clean.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if clean.len() != 64 {
        return Err(anyhow!(
            "private key must be 64 hex chars; got {}",
            clean.len()
        ));
    }
    Ok(clean)
}

fn now_ms() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

fn make_stamp(api_pub_hex: &str, api_priv_hex: &str, body: &str) -> Result<String> {
    let priv_bytes = hex::decode(api_priv_hex).context("decode privkey hex")?;
    let priv_array: [u8; 32] = priv_bytes
        .try_into()
        .map_err(|_| anyhow!("privkey must be 32 bytes hex (64 chars)"))?;
    let signing_key = p256::ecdsa::SigningKey::from_slice(&priv_array)
        .map_err(|e| anyhow!("p256 signing key: {e}"))?;
    let signature: p256::ecdsa::Signature = signing_key.sign(body.as_bytes());
    let sig_der = signature.to_der().to_bytes();
    let sig_hex = hex::encode(sig_der);
    let stamp = json!({
        "public_key": api_pub_hex,
        "signature": sig_hex,
        "scheme": "SIGNATURE_SCHEME_TK_API_P256",
    });
    let s = serde_json::to_string(&stamp)?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s.as_bytes()))
}

async fn turnkey_call(
    http: &reqwest::Client,
    api_pub: &str,
    api_priv: &str,
    path: &str,
    body: Value,
) -> Result<Value> {
    let body_str = serde_json::to_string(&body)?;
    let stamp = make_stamp(api_pub, api_priv, &body_str)?;
    let url = format!("{API_BASE}{path}");
    let resp = http
        .post(&url)
        .header("Content-Type", "application/json")
        .header("X-Stamp", &stamp)
        .body(body_str)
        .send()
        .await
        .context("post turnkey")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(anyhow!("turnkey {} {}: {}", path, status, text));
    }
    serde_json::from_str(&text).with_context(|| format!("decode response: {text}"))
}

async fn list_suborgs(
    http: &reqwest::Client,
    api_pub: &str,
    api_priv: &str,
    parent_org: &str,
) -> Result<Vec<String>> {
    let v = turnkey_call(
        http,
        api_pub,
        api_priv,
        "/public/v1/query/list_suborgs",
        json!({ "organizationId": parent_org }),
    )
    .await?;
    let ids = v
        .get("organizationIds")
        .and_then(|x| x.as_array())
        .ok_or_else(|| anyhow!("response missing organizationIds: {v}"))?;
    Ok(ids
        .iter()
        .filter_map(|x| x.as_str().map(|s| s.to_string()))
        .collect())
}

async fn list_wallets(
    http: &reqwest::Client,
    api_pub: &str,
    api_priv: &str,
    org: &str,
) -> Result<Vec<Value>> {
    let v = turnkey_call(
        http,
        api_pub,
        api_priv,
        "/public/v1/query/list_wallets",
        json!({ "organizationId": org }),
    )
    .await?;
    Ok(v.get("wallets")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default())
}

/// Pull the FIRST passkey-style authenticator's credentialId from `list_users`.
/// Zombie sub-orgs always have exactly one user (the passkey user from signup_v2)
/// with exactly one WebAuthn authenticator, so we just take [0][0].
async fn fetch_credential_id(
    http: &reqwest::Client,
    api_pub: &str,
    api_priv: &str,
    org: &str,
) -> Result<String> {
    let v = turnkey_call(
        http,
        api_pub,
        api_priv,
        "/public/v1/query/list_users",
        json!({ "organizationId": org }),
    )
    .await?;
    let users = v
        .get("users")
        .and_then(|x| x.as_array())
        .ok_or_else(|| anyhow!("response missing users"))?;
    for u in users {
        if let Some(auths) = u.get("authenticators").and_then(|x| x.as_array()) {
            for a in auths {
                if let Some(cred) = a.get("credentialId").and_then(|x| x.as_str()) {
                    return Ok(cred.to_string());
                }
            }
        }
    }
    Err(anyhow!("no authenticator with credentialId in users"))
}
