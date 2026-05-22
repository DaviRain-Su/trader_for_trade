//! defiboard-passkey-gateway entry.
//!
//! Usage:
//!   defiboard-passkey-gateway login --provider privy [--label default]
//!
//! Spins up a local HTTP server, opens the browser to the provider's auth
//! page, waits for the callback, persists the session to the system keyring,
//! and exits.

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use defiboard_passkey_gateway::auth_state::AuthState;
use defiboard_passkey_gateway::browser;
use defiboard_passkey_gateway::provider::{LoginRequest, Provider, ProviderId};
use defiboard_passkey_gateway::providers;
use defiboard_passkey_gateway::server;
use defiboard_passkey_gateway::store::SessionStore;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

#[derive(Parser)]
#[command(version, about = "defiboard passkey login gateway")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start the browser login flow.
    Login {
        #[arg(long, value_enum, default_value_t = ProviderArg::Mock)]
        provider: ProviderArg,
        /// User-visible label for the session.
        #[arg(long, default_value = "default")]
        label: String,
        /// Skip launching a real browser (testing — auth URL printed to stdout).
        #[arg(long)]
        no_browser: bool,
        /// How long to wait for the user to finish (seconds). Default 300.
        #[arg(long, default_value_t = 300)]
        timeout_secs: u64,
        /// Privy app ID. Required if --provider privy.
        #[arg(long, env = "PRIVY_APP_ID")]
        privy_app_id: Option<String>,
        /// Turnkey parent organization id. Required if --provider turnkey.
        #[arg(long, env = "TURNKEY_ORGANIZATION_ID")]
        turnkey_org_id: Option<String>,
        /// Turnkey Auth Proxy config ID (from your dashboard). Required if --provider turnkey.
        #[arg(long, env = "TURNKEY_AUTH_PROXY_CONFIG_ID")]
        turnkey_auth_proxy_config_id: Option<String>,
    },
    /// Delete a stored session.
    Logout {
        #[arg(long, value_enum)]
        provider: ProviderArg,
        #[arg(long, default_value = "default")]
        label: String,
    },
    /// Print info about a stored session (does NOT print credentials).
    Status {
        #[arg(long, value_enum)]
        provider: ProviderArg,
        #[arg(long, default_value = "default")]
        label: String,
    },
}

#[derive(Copy, Clone, Debug, clap::ValueEnum)]
enum ProviderArg {
    Privy,
    Turnkey,
    Mock,
}

impl From<ProviderArg> for ProviderId {
    fn from(a: ProviderArg) -> Self {
        match a {
            ProviderArg::Privy => Self::Privy,
            ProviderArg::Turnkey => Self::Turnkey,
            ProviderArg::Mock => Self::Mock,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,defiboard=debug".into()),
        )
        .init();
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Login {
            provider,
            label,
            no_browser,
            timeout_secs,
            privy_app_id,
            turnkey_org_id,
            turnkey_auth_proxy_config_id,
        } => {
            cmd_login(
                provider.into(),
                label,
                no_browser,
                timeout_secs,
                privy_app_id,
                turnkey_org_id,
                turnkey_auth_proxy_config_id,
            )
            .await
        }
        Cmd::Logout { provider, label } => cmd_logout(provider.into(), &label),
        Cmd::Status { provider, label } => cmd_status(provider.into(), &label),
    }
}

async fn cmd_login(
    provider_id: ProviderId,
    label: String,
    no_browser: bool,
    timeout_secs: u64,
    privy_app_id: Option<String>,
    turnkey_org_id: Option<String>,
    turnkey_auth_proxy_config_id: Option<String>,
) -> Result<()> {
    let provider: Arc<dyn Provider> = match provider_id {
        ProviderId::Privy => {
            let id = privy_app_id
                .ok_or_else(|| anyhow::anyhow!("--privy-app-id or PRIVY_APP_ID required"))?;
            Arc::new(providers::privy::PrivyProvider::new(id))
        }
        ProviderId::Turnkey => {
            let org = turnkey_org_id.ok_or_else(|| {
                anyhow::anyhow!("--turnkey-org-id or TURNKEY_ORGANIZATION_ID required")
            })?;
            let apc = turnkey_auth_proxy_config_id.ok_or_else(|| {
                anyhow::anyhow!(
                    "--turnkey-auth-proxy-config-id or TURNKEY_AUTH_PROXY_CONFIG_ID required \
                     (get it from Turnkey dashboard → AUTH → Auth Proxy)"
                )
            })?;
            Arc::new(providers::turnkey::TurnkeyBrowserProvider::new(org, apc))
        }
        ProviderId::Mock => Arc::new(providers::MockProvider::new(
            "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i",
        )),
    };

    // Build a state nonce + login request first; server needs the URLs,
    // but those depend on the bound port — we fill them after binding.
    let state_nonce = Uuid::new_v4().to_string();
    let request = LoginRequest {
        base_url: String::new(),
        callback_url: String::new(),
        state: state_nonce.clone(),
        label: label.clone(),
    };
    let (auth, rx) = AuthState::new(state_nonce, request);

    // Bind server. Turnkey requires a pinned port (its allowed-origins list
    // can't use wildcards); others get a random port.
    let preferred_port = match provider_id {
        ProviderId::Turnkey => Some(server::TURNKEY_PINNED_PORT),
        _ => None,
    };
    let (addr, _handle) = server::start(auth.clone(), provider.clone(), preferred_port).await?;
    // WebAuthn forbids IP-address rpIds (spec: rpId must be a "valid domain").
    // `localhost` is special-cased as valid; `127.0.0.1` is not. So for the
    // Turnkey passkey flow we MUST address the browser via `localhost`, even
    // though the listener is bound to `127.0.0.1`. They resolve to the same
    // socket, but the browser tracks the origin hostname.
    let host_for_browser = match provider_id {
        ProviderId::Turnkey => "localhost".to_string(),
        _ => addr.ip().to_string(),
    };
    let base_url = format!("http://{}:{}", host_for_browser, addr.port());
    let callback_url = format!("{base_url}/callback");
    tracing::info!(%addr, browser_host = %host_for_browser, "callback server listening");

    let mut req_with_urls = auth.request.clone();
    req_with_urls.base_url = base_url;
    req_with_urls.callback_url = callback_url.clone();
    let auth_url = provider
        .auth_url(&req_with_urls)
        .context("build auth_url")?;

    if no_browser {
        println!("auth URL (open manually):\n  {auth_url}");
    } else {
        println!("Opening browser to provider login…");
        browser::open(&auth_url).context("open browser")?;
    }
    println!("Waiting for callback (timeout {timeout_secs}s). Press Ctrl-C to abort.");

    let result = tokio::time::timeout(Duration::from_secs(timeout_secs), rx)
        .await
        .map_err(|_| anyhow::anyhow!("timed out waiting for browser callback"))?
        .map_err(|e| anyhow::anyhow!("callback channel closed: {e}"))?
        .context("provider callback")?;

    SessionStore::save(&result.session).context("save to keyring")?;

    println!("Logged in: {} as {}", result.session.solana_pubkey, label);
    println!(
        "Session stored in keyring under \"defiboard:{}:{}\".",
        provider_id, label
    );
    Ok(())
}

fn cmd_logout(provider_id: ProviderId, label: &str) -> Result<()> {
    SessionStore::delete(provider_id, label)?;
    println!("Logged out of {provider_id}:{label}");
    Ok(())
}

fn cmd_status(provider_id: ProviderId, label: &str) -> Result<()> {
    match SessionStore::load_optional(provider_id, label)? {
        Some(s) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let remaining = s.expires_at - now;
            println!("provider: {}", s.provider);
            println!("label:    {}", s.label);
            println!("pubkey:   {}", s.solana_pubkey);
            println!("issued:   {}", s.issued_at);
            println!("expires:  {} ({}s from now)", s.expires_at, remaining);
            println!("fresh:    {}", s.fresh(now, 60));
        }
        None => {
            println!("No session for {provider_id}:{label}");
        }
    }
    Ok(())
}
