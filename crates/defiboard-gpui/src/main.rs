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

    /// Path to a Solana keypair JSON. Loading it ENABLES swap execution
    /// (signing + broadcasting). Without it, the Swap tab is quote-only.
    #[arg(long)]
    keypair: Option<PathBuf>,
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

    let rpc_url = cli.rpc.unwrap_or(cfg.rpc.http_url);
    let wallet = match cli.wallet {
        Some(s) => Some(s.parse::<Pubkey>().context("parse --wallet pubkey")?),
        None => None,
    };

    // Signing wallet is opt-in via --keypair. A load failure is non-fatal: the
    // app still runs, with swap execution disabled.
    let signing_wallet = match cli.keypair {
        Some(path) => match defiboard_wallet::memory::load_from_file(&path) {
            Ok(w) => Some(w),
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "failed to load --keypair; swap execution disabled");
                None
            }
        },
        None => None,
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
