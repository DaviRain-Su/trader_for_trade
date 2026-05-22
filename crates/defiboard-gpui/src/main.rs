//! defiboard GUI — a gpui desktop dashboard for Solana wallets.

mod app;
mod data;
mod field;

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use app::Dashboard;
use clap::Parser;
use defiboard_core::config::Config;
use gpui::{
    px, size, App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions,
};
use solana_sdk::pubkey::Pubkey;

#[derive(Copy, Clone, Debug, clap::ValueEnum)]
enum Backend {
    /// Local keypair file. Opt-in: only enables signing when --keypair is given.
    Memory,
    /// Turnkey HSM via DEFIBOARD_TURNKEY_* env or the [wallet.turnkey] config.
    Turnkey,
    /// Short-lived passkey session from the system keyring (created by
    /// `defiboard-passkey-gateway login`). Pick it with --session-provider/-label.
    Session,
}

#[derive(Copy, Clone, Debug, clap::ValueEnum)]
enum SessionProvider {
    Privy,
    Turnkey,
    Mock,
}

impl SessionProvider {
    fn to_id(self) -> defiboard_passkey_gateway::ProviderId {
        use defiboard_passkey_gateway::ProviderId;
        match self {
            SessionProvider::Privy => ProviderId::Privy,
            SessionProvider::Turnkey => ProviderId::Turnkey,
            SessionProvider::Mock => ProviderId::Mock,
        }
    }
}

#[derive(Parser)]
#[command(version, about = "defiboard desktop dashboard")]
struct Cli {
    /// Wallet address to display (base58 pubkey).
    #[arg(long)]
    wallet: Option<String>,

    /// RPC HTTP URL. Overrides the config file.
    #[arg(long)]
    rpc: Option<String>,

    /// Path to config file. Defaults to ~/.config/defiboard/config.toml
    #[arg(long)]
    config: Option<PathBuf>,

    /// Signing backend for swap execution. `memory` needs --keypair; `turnkey`
    /// reads DEFIBOARD_TURNKEY_* env or [wallet.turnkey] config; `session` reads
    /// a passkey session from the keyring.
    #[arg(long, value_enum, default_value = "memory")]
    backend: Backend,

    /// Path to a Solana keypair JSON (memory backend). Loading it ENABLES swap
    /// execution (signing + broadcasting). Without it, the Swap tab is quote-only.
    #[arg(long)]
    keypair: Option<PathBuf>,

    /// Session provider (used with --backend session).
    #[arg(long, value_enum, default_value = "turnkey")]
    session_provider: SessionProvider,

    /// Session label (used with --backend session).
    #[arg(long, default_value = "default")]
    session_label: String,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,defiboard=debug".into()),
        )
        .init();

    let cli = Cli::parse();
    let cfg = Config::load_or_default(cli.config.as_deref()).context("loading config")?;

    let rpc_url = cli.rpc.unwrap_or_else(|| cfg.rpc.http_url.clone());
    let wallet = match cli.wallet {
        Some(s) => Some(s.parse::<Pubkey>().context("parse --wallet pubkey")?),
        None => None,
    };

    // Signing is opt-in. memory requires --keypair (so the default launch can't
    // sign); turnkey is itself an explicit choice. A load failure is non-fatal —
    // the app still runs, with swap execution disabled.
    let signing_wallet = match cli.backend {
        Backend::Memory => match cli.keypair {
            Some(path) => match defiboard_wallet::memory::load_from_file(&path) {
                Ok(w) => Some(w),
                Err(e) => {
                    tracing::warn!(error = %format!("{e:#}"), "failed to load --keypair; swap execution disabled");
                    None
                }
            },
            None => None,
        },
        Backend::Turnkey => match defiboard_wallet::resolve::turnkey_wallet(&cfg) {
            Ok(w) => Some(w),
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "failed to load turnkey wallet; swap execution disabled");
                None
            }
        },
        Backend::Session => {
            match defiboard_passkey_gateway::session_wallet(
                cli.session_provider.to_id(),
                &cli.session_label,
            ) {
                Ok(w) => Some(w),
                Err(e) => {
                    tracing::warn!(error = %format!("{e:#}"), "failed to load session wallet; swap execution disabled");
                    None
                }
            }
        }
    };

    // gpui owns the main thread; the data layer needs Tokio. Run a multi-thread
    // Tokio runtime on its own worker threads and hand the gpui side a Handle.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("build tokio runtime")?;
    let handle = rt.handle().clone();

    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(900.0), px(640.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("defiboard".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_window, cx| {
                cx.new(|cx| {
                    Dashboard::new(
                        handle.clone(),
                        rpc_url.clone(),
                        wallet,
                        signing_wallet.clone(),
                        cx,
                    )
                })
            },
        )
        .expect("failed to open window");
        cx.activate(true);
    });

    Ok(())
}
