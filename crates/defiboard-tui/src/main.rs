//! defiboard TUI entry — terminal setup + CLI flags.

mod app;
mod data;
mod event;
mod ui;

use anyhow::{Context, Result};
use clap::Parser;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::ExecutableCommand;
use defiboard_core::config::Config;
use defiboard_core::model::parse_pubkey;
use app::Tui;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io;
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "defiboard — terminal DeFi dashboard")]
struct Cli {
    /// Watch-only wallet address. Required for Portfolio / Positions tabs.
    #[arg(long, short)]
    wallet: Option<String>,

    /// Path to config file. Defaults to ~/.config/defiboard/config.toml
    #[arg(long)]
    config: Option<PathBuf>,
}

fn init_tui() -> Result<Tui> {
    enable_raw_mode().context("enable raw mode")?;
    let mut stdout = io::stdout();
    stdout.execute(EnterAlternateScreen)?;
    Ok(Terminal::new(CrosstermBackend::new(stdout))?)
}

fn restore_tui() -> Result<()> {
    disable_raw_mode().ok();
    io::stdout().execute(LeaveAlternateScreen).ok();
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    // Logs go to stderr so they don't clobber the TUI.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,defiboard=info".into()),
        )
        .init();

    let cli = Cli::parse();
    let cfg = Config::load_or_default(cli.config.as_deref())?;
    let wallet = match cli.wallet.as_deref() {
        Some(s) => Some(parse_pubkey(s).context("--wallet must be a base58 pubkey")?),
        None => None,
    };

    let mut term = init_tui()?;
    let mut app = app::App::new(cfg, wallet);
    let result = app.run(&mut term).await;
    restore_tui().ok();

    if let Err(e) = &result {
        eprintln!("defiboard exited with error: {e:#}");
    }
    result
}
