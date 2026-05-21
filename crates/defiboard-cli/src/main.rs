//! defiboard CLI — one-shot commands for scripting and CI.

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use defiboard_core::{config::Config, model::parse_pubkey, rpc::DefiboardRpc};
use defiboard_prices::PriceSource;
use defiboard_protocols::raydium::{amm, clmm};
use defiboard_swap::{fetch_quote, fetch_swap_tx, send_and_confirm, sign_versioned_transaction, SendStatus};
use defiboard_wallet::{memory, turnkey, Wallet};
use std::path::PathBuf;
use tracing::info;

#[derive(Copy, Clone, Debug, clap::ValueEnum)]
enum Backend {
    /// Local keypair file (default Solana CLI ~/.config/solana/id.json).
    Memory,
    /// Turnkey HSM via long-lived API key auth. Configure via env or [wallet.turnkey].
    Turnkey,
    /// Short-lived session in the system keyring (from `defiboard-passkey-gateway login`).
    /// Use --session-provider + --session-label to pick which entry.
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

#[derive(clap::Subcommand)]
enum SessionCmd {
    /// Show pubkey + expiry of a stored session (credentials NOT printed).
    Status {
        #[arg(long, value_enum)]
        provider: SessionProvider,
        #[arg(long, default_value = "default")]
        label: String,
    },
    /// Delete a stored session.
    Logout {
        #[arg(long, value_enum)]
        provider: SessionProvider,
        #[arg(long, default_value = "default")]
        label: String,
    },
}

#[derive(Parser)]
#[command(version, about = "Terminal DeFi dashboard")]
struct Cli {
    /// Path to config file. Defaults to ~/.config/defiboard/config.toml
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print SOL + SPL token balances for a wallet (USD-valued via Jupiter).
    Balance {
        /// Wallet address (base58 pubkey).
        address: String,
    },
    /// Inspect a Raydium AMM v4 pool: reserves, price, USD TVL.
    Pool {
        /// AMM pool account (base58 pubkey).
        address: String,
    },
    /// Inspect a Raydium CLMM pool: tick, price, liquidity.
    ClmmPool {
        /// CLMM pool account (base58 pubkey).
        address: String,
    },
    /// List Raydium CLMM positions owned by a wallet (via position-NFT scan).
    ClmmPositions {
        /// Wallet address.
        address: String,
    },
    /// List Raydium AMM v4 LP positions owned by a wallet.
    /// Uses Raydium's v3 public API to map LP token mints → pools, so we
    /// don't need to scan on-chain pool state.
    AmmPositions {
        /// Wallet address.
        address: String,
    },
    /// Get a Jupiter swap quote — read-only, no signing required.
    Quote {
        /// Input mint (e.g. So11…1112 for SOL).
        input_mint: String,
        /// Output mint.
        output_mint: String,
        /// Raw input amount in atomic units (1 SOL = 1_000_000_000).
        amount: u64,
        /// Slippage in basis points (50 = 0.5%).
        #[arg(long, default_value_t = 50)]
        slippage_bps: u32,
    },
    /// Build + sign a Jupiter swap (defaults to DRY RUN — pass `--execute` to send).
    Swap {
        input_mint: String,
        output_mint: String,
        amount: u64,
        #[arg(long, default_value_t = 50)]
        slippage_bps: u32,
        /// Signing backend. `memory` reads a local keypair file; `turnkey` calls
        /// Turnkey's HSM via long-lived API key auth; `session` reads a
        /// short-lived passkey-derived session from the system keyring.
        /// See `defiboard wallet-help`.
        #[arg(long, value_enum, default_value_t = Backend::Memory)]
        backend: Backend,
        /// Path to a Solana keypair JSON (memory backend only). Defaults to
        /// ~/.config/solana/id.json
        #[arg(long)]
        keypair: Option<PathBuf>,
        /// Session provider, used when --backend session.
        #[arg(long, value_enum, default_value_t = SessionProvider::Turnkey)]
        session_provider: SessionProvider,
        /// Session label, used when --backend session.
        #[arg(long, default_value = "default")]
        session_label: String,
        /// Actually submit the transaction. Without this flag, only the quote +
        /// signed-bytes preview are printed.
        #[arg(long)]
        execute: bool,
    },
    /// Print a guide on configuring the signing backends.
    WalletHelp,
    /// Inspect or delete a passkey session stored in the system keyring.
    Session {
        #[command(subcommand)]
        sub: SessionCmd,
    },
    /// Print the resolved config to stdout.
    Config,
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
    let cfg = Config::load_or_default(cli.config.as_deref())
        .context("loading config")?;

    match cli.cmd {
        Cmd::Balance { address } => cmd_balance(cfg, &address).await,
        Cmd::Pool { address } => cmd_pool(cfg, &address).await,
        Cmd::ClmmPool { address } => cmd_clmm_pool(cfg, &address).await,
        Cmd::ClmmPositions { address } => cmd_clmm_positions(cfg, &address).await,
        Cmd::AmmPositions { address } => cmd_amm_positions(cfg, &address).await,
        Cmd::Quote {
            input_mint,
            output_mint,
            amount,
            slippage_bps,
        } => cmd_quote(&input_mint, &output_mint, amount, slippage_bps).await,
        Cmd::Swap {
            input_mint,
            output_mint,
            amount,
            slippage_bps,
            backend,
            keypair,
            session_provider,
            session_label,
            execute,
        } => {
            cmd_swap(
                cfg,
                &input_mint,
                &output_mint,
                amount,
                slippage_bps,
                backend,
                keypair.as_deref(),
                session_provider,
                &session_label,
                execute,
            )
            .await
        }
        Cmd::WalletHelp => {
            print_wallet_help();
            Ok(())
        }
        Cmd::Session { sub } => cmd_session(sub),
        Cmd::Config => {
            let s = toml::to_string_pretty(&cfg)?;
            println!("{s}");
            Ok(())
        }
    }
}

async fn cmd_balance(cfg: Config, address: &str) -> Result<()> {
    let owner = parse_pubkey(address)?;
    info!(rpc = %cfg.rpc.http_url, "connecting");
    let rpc = DefiboardRpc::new(cfg.rpc.http_url.clone());
    let snap = rpc.snapshot_wallet(&owner).await?;

    let prices = PriceSource::new();
    let mut mints: Vec<String> = snap.tokens.iter().map(|t| t.mint.clone()).collect();
    // SOL native mint for pricing
    let sol_mint = "So11111111111111111111111111111111111111112";
    mints.push(sol_mint.to_string());
    let usd = match prices.prices_usd(&mints).await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e, "price fetch failed");
            Default::default()
        }
    };

    let sol_price = usd.get(sol_mint).copied().unwrap_or(0.0);
    let sol_value = snap.sol_ui() * sol_price;

    println!("Wallet: {}", snap.owner);
    println!(
        "  SOL: {:>16.6}  ${:>12.2}",
        snap.sol_ui(),
        sol_value
    );

    let mut total = sol_value;
    for t in &snap.tokens {
        let price = usd.get(&t.mint).copied().unwrap_or(0.0);
        let value = t.ui_amount * price;
        total += value;
        let short = if t.mint.len() > 12 {
            format!("{}...{}", &t.mint[..6], &t.mint[t.mint.len() - 4..])
        } else {
            t.mint.clone()
        };
        println!(
            "  {:<16} {:>16.6}  ${:>12.2}",
            short, t.ui_amount, value
        );
    }
    println!("  {:<16} {:>16}  ${:>12.2}", "TOTAL", "", total);

    Ok(())
}

async fn cmd_clmm_pool(cfg: Config, address: &str) -> Result<()> {
    let pool_addr = parse_pubkey(address)?;
    info!(rpc = %cfg.rpc.http_url, "connecting");
    let rpc = DefiboardRpc::new(cfg.rpc.http_url.clone());

    let snap = clmm::fetch_pool(&rpc, &pool_addr)
        .await
        .context("fetch CLMM pool")?;

    let prices = PriceSource::new();
    let m0 = snap.token_mint_0.to_string();
    let m1 = snap.token_mint_1.to_string();
    let usd = prices
        .prices_usd(&[m0.clone(), m1.clone()])
        .await
        .unwrap_or_default();
    let p0 = usd.get(&m0).copied().unwrap_or(0.0);
    let p1 = usd.get(&m1).copied().unwrap_or(0.0);

    println!("Raydium CLMM pool: {}", snap.pool);
    println!(
        "  token_0:   {}  ({} decimals)  ${:.4}",
        snap.token_mint_0, snap.decimals_0, p0
    );
    println!(
        "  token_1:   {}  ({} decimals)  ${:.4}",
        snap.token_mint_1, snap.decimals_1, p1
    );
    println!("  liquidity:    {}", { snap.liquidity });
    println!("  sqrt_price:   {}", { snap.sqrt_price_x64 });
    println!("  tick_current: {}", snap.tick_current);
    println!("  tick_spacing: {}", snap.tick_spacing);
    println!("  price (t1/t0): {:.6}", snap.price_ui);
    Ok(())
}

async fn cmd_amm_positions(cfg: Config, address: &str) -> Result<()> {
    let owner = parse_pubkey(address)?;
    info!(rpc = %cfg.rpc.http_url, "connecting");
    let rpc = DefiboardRpc::new(cfg.rpc.http_url.clone());

    let view = amm::find_amm_positions(&rpc, &owner)
        .await
        .context("find AMM positions")?;

    if view.positions.is_empty() {
        println!("No Raydium AMM positions for {}", view.owner);
        return Ok(());
    }

    println!("Raydium AMM positions for {}", view.owner);
    println!();
    for p in &view.positions {
        let share_pct = p.user_share * 100.0;
        println!(
            "  {:<22}  ${:>12.2}   pool {}",
            p.pair_label,
            p.value_usd,
            short(&p.pool_id)
        );
        println!(
            "    LP:     {:>16.6} ({:.4}% of pool)",
            p.user_lp_amount, share_pct
        );
        println!(
            "    share:  {:>14.4} {:<6}  +  {:>12.4} {}",
            p.user_amount_a,
            p.mint_a_symbol.as_deref().unwrap_or(""),
            p.user_amount_b,
            p.mint_b_symbol.as_deref().unwrap_or(""),
        );
        println!();
    }
    println!("  {:<22}  ${:>12.2}", "TOTAL", view.total_usd);
    Ok(())
}

async fn cmd_clmm_positions(cfg: Config, address: &str) -> Result<()> {
    let owner = parse_pubkey(address)?;
    info!(rpc = %cfg.rpc.http_url, "connecting");
    let rpc = DefiboardRpc::new(cfg.rpc.http_url.clone());

    let positions = clmm::find_positions_for_wallet(&rpc, &owner)
        .await
        .context("find positions")?;

    if positions.is_empty() {
        println!("No Raydium CLMM positions found for {owner}");
        return Ok(());
    }

    let mut mints = Vec::new();
    let mut pool_states = std::collections::HashMap::new();
    for p in &positions {
        if !pool_states.contains_key(&p.pool_id) {
            if let Ok(s) = clmm::fetch_pool(&rpc, &p.pool_id).await {
                mints.push(s.token_mint_0.to_string());
                mints.push(s.token_mint_1.to_string());
                pool_states.insert(p.pool_id, s);
            }
        }
    }
    let prices = PriceSource::new();
    let usd = prices.prices_usd(&mints).await.unwrap_or_default();

    println!("Raydium CLMM positions for {owner} ({} found)", positions.len());
    println!();
    let mut total = 0.0f64;
    for p in &positions {
        let pool = match pool_states.get(&p.pool_id) {
            Some(p) => p,
            None => continue,
        };
        let m0 = pool.token_mint_0.to_string();
        let m1 = pool.token_mint_1.to_string();
        let p0 = usd.get(&m0).copied().unwrap_or(0.0);
        let p1 = usd.get(&m1).copied().unwrap_or(0.0);
        let a0_ui = p.amount_0_raw as f64 / 10f64.powi(pool.decimals_0 as i32);
        let a1_ui = p.amount_1_raw as f64 / 10f64.powi(pool.decimals_1 as i32);
        let v0 = a0_ui * p0;
        let v1 = a1_ui * p1;
        let v = v0 + v1;
        total += v;
        let range_marker = if p.in_range { "✓" } else { "✗" };
        println!(
            "  pool {}  ticks [{}, {}]  in_range={}  ${:.2}",
            short(&p.pool_id.to_string()),
            p.tick_lower,
            p.tick_upper,
            range_marker,
            v
        );
        println!(
            "    token_0: {:>16.6}  ${:>10.2}    token_1: {:>16.6}  ${:>10.2}",
            a0_ui, v0, a1_ui, v1
        );
        if p.token_fees_owed_0 > 0 || p.token_fees_owed_1 > 0 {
            println!(
                "    unclaimed fees: t0 {}  t1 {}",
                p.token_fees_owed_0, p.token_fees_owed_1
            );
        }
    }
    println!();
    println!("  TOTAL: ${:.2}", total);
    Ok(())
}

fn backend_label(b: Backend) -> &'static str {
    match b {
        Backend::Memory => "memory",
        Backend::Turnkey => "turnkey",
        Backend::Session => "session",
    }
}

/// Resolve the signing wallet according to `--backend`.
fn load_wallet(
    cfg: &Config,
    backend: Backend,
    keypair_override: Option<&std::path::Path>,
    session_provider: SessionProvider,
    session_label: &str,
) -> Result<Wallet> {
    match backend {
        Backend::Memory => {
            if let Some(p) = keypair_override {
                return memory::load_from_file(p);
            }
            if let Some(p) = cfg.wallet.keypair_path.as_ref() {
                return memory::load_from_file(p);
            }
            memory::load_default()
        }
        Backend::Turnkey => load_turnkey_wallet(cfg),
        Backend::Session => load_session_wallet(session_provider, session_label),
    }
}

/// Load a passkey-derived session from keyring and turn it into a signing
/// `Wallet`. Today only Turnkey-shaped sessions are supported (Privy would
/// have a different `creds` shape and a different SolanaSigner impl).
fn load_session_wallet(provider: SessionProvider, label: &str) -> Result<Wallet> {
    use defiboard_passkey_gateway::SessionStore;

    let id = provider.to_id();
    let session = SessionStore::load(id, label).with_context(|| {
        format!(
            "no session in keyring for {id}:{label} — run `defiboard-passkey-gateway login \
             --provider {id} --label {label}` first"
        )
    })?;

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if !session.fresh(now, 30) {
        return Err(anyhow::anyhow!(
            "session {id}:{label} expired (or expires within 30s). Run \
             `defiboard-passkey-gateway login --provider {id} --label {label}` again."
        ));
    }

    match provider {
        SessionProvider::Turnkey => {
            // The bridge stored creds in TurnkeySignerConfig shape; reuse the
            // existing Turnkey wallet path verbatim.
            let creds: turnkey::TurnkeyCreds = serde_json::from_value(session.creds.clone())
                .context("session creds don't decode as TurnkeyCreds")?;
            turnkey::make_wallet(creds)
        }
        SessionProvider::Privy => Err(anyhow::anyhow!(
            "Privy session-backed signing isn't implemented (no Privy adapter yet)"
        )),
        SessionProvider::Mock => Err(anyhow::anyhow!(
            "Mock sessions can't sign — they're for gateway tests only"
        )),
    }
}

fn load_turnkey_wallet(cfg: &Config) -> Result<Wallet> {
    // Env wins if any DEFIBOARD_TURNKEY_* var is set.
    if let Some(creds) = turnkey::TurnkeyCreds::from_env().context("read DEFIBOARD_TURNKEY_* env")? {
        return turnkey::make_wallet(creds);
    }

    let tk = cfg
        .wallet
        .turnkey
        .as_ref()
        .ok_or_else(|| {
            anyhow::anyhow!(
                "--backend turnkey: no [wallet.turnkey] in config and no \
                 DEFIBOARD_TURNKEY_* env vars set. Run `defiboard wallet-help`."
            )
        })?;

    let api_public_key = tk
        .api_public_key
        .clone()
        .ok_or_else(|| anyhow::anyhow!("[wallet.turnkey].api_public_key required"))?;
    let api_private_key = turnkey::resolve_inline_or_file(
        tk.api_private_key.as_deref(),
        tk.api_private_key_path.as_ref(),
        "[wallet.turnkey].api_private_key{,_path}",
    )?;
    let organization_id = tk
        .organization_id
        .clone()
        .ok_or_else(|| anyhow::anyhow!("[wallet.turnkey].organization_id required"))?;
    let private_key_id = tk
        .private_key_id
        .clone()
        .ok_or_else(|| anyhow::anyhow!("[wallet.turnkey].private_key_id required"))?;
    let public_key = tk
        .public_key
        .clone()
        .ok_or_else(|| anyhow::anyhow!("[wallet.turnkey].public_key required"))?;

    turnkey::make_wallet(turnkey::TurnkeyCreds {
        api_public_key,
        api_private_key,
        organization_id,
        private_key_id,
        public_key,
        api_base_url: tk.api_base_url.clone(),
    })
}

fn cmd_session(sub: SessionCmd) -> Result<()> {
    use defiboard_passkey_gateway::SessionStore;
    match sub {
        SessionCmd::Status { provider, label } => {
            let id = provider.to_id();
            match SessionStore::load_optional(id, &label)? {
                None => {
                    println!("No session for {id}:{label}");
                    println!("(Run `defiboard-passkey-gateway login --provider {id}` to create one.)");
                }
                Some(s) => {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    println!("provider: {}", s.provider);
                    println!("label:    {}", s.label);
                    println!("pubkey:   {}", s.solana_pubkey);
                    println!("issued:   {}", s.issued_at);
                    println!(
                        "expires:  {} ({}s from now)",
                        s.expires_at,
                        s.expires_at - now
                    );
                    println!("fresh:    {}", s.fresh(now, 60));
                }
            }
            Ok(())
        }
        SessionCmd::Logout { provider, label } => {
            let id = provider.to_id();
            SessionStore::delete(id, &label)?;
            println!("Logged out of {id}:{label}");
            Ok(())
        }
    }
}

fn print_wallet_help() {
    println!(
        "{}",
        r#"defiboard signing backends
==========================

  memory  (default)
    Reads a Solana keypair from a JSON file (default Solana CLI format).
    Default path:   ~/.config/solana/id.json
    Override with:  --keypair PATH    or    [wallet] keypair_path = "..."

  turnkey
    Sends each `sign_message` to Turnkey's HSM via API-key auth. The Solana
    private key never touches this machine.

    This is NOT a passkey/WebAuthn UX — there is no browser pop-up. You're
    using a P-256 API key generated in Turnkey's dashboard to authenticate.

    Required values (all five):
      DEFIBOARD_TURNKEY_API_PUBLIC_KEY        hex, P-256 stamper public key
      DEFIBOARD_TURNKEY_API_PRIVATE_KEY       hex, matching private key
        OR
      DEFIBOARD_TURNKEY_API_PRIVATE_KEY_PATH  file containing the hex
      DEFIBOARD_TURNKEY_ORGANIZATION_ID       Turnkey org UUID
      DEFIBOARD_TURNKEY_PRIVATE_KEY_ID        UUID of the Solana key in TK
      DEFIBOARD_TURNKEY_PUBLIC_KEY            base58 Solana pubkey

    Or place equivalent fields under [wallet.turnkey] in your config.toml.
    Env always wins over config.

  Setup steps (one-time, in Turnkey dashboard):
    1. Create an organization.
    2. Generate an API key (P-256). Save the public + private hex.
    3. Create a Solana private key inside Turnkey. Note its UUID + base58 pk.
    4. Set the five env vars (or [wallet.turnkey] block).
    5. Run:  defiboard swap <IN> <OUT> <AMT> --backend turnkey
"#
    );
}

fn short(s: &str) -> String {
    if s.len() <= 12 {
        s.to_string()
    } else {
        format!("{}…{}", &s[..6], &s[s.len() - 4..])
    }
}

async fn cmd_quote(
    input_mint: &str,
    output_mint: &str,
    amount: u64,
    slippage_bps: u32,
) -> Result<()> {
    let q = fetch_quote(input_mint, output_mint, amount, slippage_bps)
        .await
        .context("fetch jupiter quote")?;
    print_quote(&q);
    Ok(())
}

fn print_quote(q: &defiboard_swap::Quote) {
    println!("Quote ({})", q.swap_mode);
    println!("  in:  {} ({})", q.in_amount, short(&q.input_mint));
    println!("  out: {} ({})", q.out_amount, short(&q.output_mint));
    println!("  worst-case out: {}  (slippage {} bps)", q.other_amount_threshold, q.slippage_bps);
    println!("  price impact: {}%", q.price_impact_pct);
    if let Some(usd) = q.swap_usd_value.as_ref() {
        let usd_short: String = usd.chars().take(12).collect();
        println!("  swap USD value: ~${usd_short}");
    }
    println!("  route: {} hop(s)", q.route_plan.len());
    for (i, step) in q.route_plan.iter().enumerate() {
        let label = step.swap_info.label.as_deref().unwrap_or("?");
        let pct = step.percent.map(|p| format!("{p}%")).unwrap_or_default();
        println!(
            "    {}. {:<14} {} → {}   {} {}",
            i + 1,
            label,
            short(&step.swap_info.input_mint),
            short(&step.swap_info.output_mint),
            step.swap_info.in_amount,
            pct,
        );
    }
}

async fn cmd_swap(
    cfg: Config,
    input_mint: &str,
    output_mint: &str,
    amount: u64,
    slippage_bps: u32,
    backend: Backend,
    keypair: Option<&std::path::Path>,
    session_provider: SessionProvider,
    session_label: &str,
    execute: bool,
) -> Result<()> {
    let wallet = load_wallet(&cfg, backend, keypair, session_provider, session_label)?;
    let signer = match &wallet {
        Wallet::Signing(s) => s.clone(),
        Wallet::Watch(_) => return Err(anyhow::anyhow!("watch-only wallet cannot swap")),
    };
    let user = signer.pubkey().to_string();
    println!("signer: {user}  (backend: {})\n", backend_label(backend));

    let quote = fetch_quote(input_mint, output_mint, amount, slippage_bps)
        .await
        .context("fetch quote")?;
    print_quote(&quote);
    println!();

    let swap = fetch_swap_tx(&quote, &user).await.context("build swap tx")?;
    if let Some(err) = &swap.simulation_error {
        println!("simulation_error: {err}");
    }
    if let Some(fee) = swap.prioritization_fee_lamports {
        println!("priority fee: {fee} lamports");
    }
    if let Some(cu) = swap.compute_unit_limit {
        println!("compute unit limit: {cu}");
    }
    println!("tx size (b64): {} bytes", swap.swap_transaction.len());

    println!("\nsigning…");
    let signed = sign_versioned_transaction(&swap.swap_transaction, signer.as_ref()).await?;
    let sig = signed
        .signatures
        .first()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "<missing>".to_string());
    println!("signature ready: {sig}");

    if !execute {
        println!("\n[dry run] tx signed but NOT broadcast. Pass --execute to send.");
        return Ok(());
    }

    println!("submitting…");
    let rpc = DefiboardRpc::new(cfg.rpc.http_url.clone());
    let status = send_and_confirm(&rpc, &signed, swap.last_valid_block_height).await?;
    match status {
        SendStatus::Confirmed { signature, slot } => {
            println!("CONFIRMED at slot {slot}");
            println!("https://solscan.io/tx/{signature}");
        }
        SendStatus::Failed { signature, err } => {
            println!("FAILED: {err}");
            println!("https://solscan.io/tx/{signature}");
        }
        SendStatus::Expired { signature } => {
            println!("EXPIRED (blockhash window passed): {signature}");
        }
    }
    Ok(())
}

async fn cmd_pool(cfg: Config, address: &str) -> Result<()> {
    let pool_addr = parse_pubkey(address)?;
    info!(rpc = %cfg.rpc.http_url, "connecting");
    let rpc = DefiboardRpc::new(cfg.rpc.http_url.clone());

    let snap = amm::fetch_pool(&rpc, &pool_addr)
        .await
        .context("fetch pool")?;

    let prices = PriceSource::new();
    let coin_mint_s = snap.coin_mint.to_string();
    let pc_mint_s = snap.pc_mint.to_string();
    let usd = prices
        .prices_usd(&[coin_mint_s.clone(), pc_mint_s.clone()])
        .await
        .unwrap_or_default();
    let coin_price = usd.get(&coin_mint_s).copied().unwrap_or(0.0);
    let pc_price = usd.get(&pc_mint_s).copied().unwrap_or(0.0);

    let coin_value = snap.reserves.coin_ui() * coin_price;
    let pc_value = snap.reserves.pc_ui() * pc_price;
    let tvl = coin_value + pc_value;

    println!("Raydium AMM pool: {}", snap.pool);
    println!("  coin mint: {}  ({} decimals)", snap.coin_mint, snap.coin_decimals);
    println!("  pc   mint: {}  ({} decimals)", snap.pc_mint, snap.pc_decimals);
    println!("  lp   mint: {}", snap.lp_mint);
    println!();
    println!(
        "  coin reserve: {:>20.6}  ${:>14.2}",
        snap.reserves.coin_ui(),
        coin_value
    );
    println!(
        "  pc   reserve: {:>20.6}  ${:>14.2}",
        snap.reserves.pc_ui(),
        pc_value
    );
    println!(
        "  price (pc/coin): {:.6}",
        snap.reserves.price_pc_per_coin()
    );
    println!("  TVL: ${:.2}", tvl);

    Ok(())
}
