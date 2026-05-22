//! defiboard-data
//!
//! Framework-agnostic data layer shared by the TUI and GUI: domain "view"
//! structs plus async fetchers built on `defiboard-core`/`-prices`/`-protocols`
//! /`-swap`. No UI types, no event channels, no runtime-loop coupling — front
//! ends wrap these in their own task/refresh machinery.

use anyhow::{Context, Result};
use defiboard_core::model::WalletSnapshot;
use defiboard_core::rpc::DefiboardRpc;
use defiboard_prices::PriceSource;
use defiboard_protocols::raydium::{amm, clmm};
use defiboard_swap::{
    fetch_swap_tx, send_and_confirm, sign_versioned_transaction, Quote, SendStatus,
};
use defiboard_wallet::Wallet;
use solana_sdk::pubkey::Pubkey;
use std::collections::HashMap;

const NATIVE_SOL_MINT: &str = "So11111111111111111111111111111111111111112";

// --------- Portfolio ---------------------------------------------------------

#[derive(Debug, Clone)]
pub struct PortfolioRow {
    pub symbol_or_mint: String,
    pub mint: String,
    pub ui_amount: f64,
    pub usd_price: f64,
    pub usd_value: f64,
}

#[derive(Debug, Clone)]
pub struct PortfolioView {
    pub owner: String,
    pub sol_ui: f64,
    pub total_usd: f64,
    pub rows: Vec<PortfolioRow>,
}

pub async fn fetch_portfolio(
    rpc: &DefiboardRpc,
    prices: &PriceSource,
    owner: &Pubkey,
) -> Result<PortfolioView> {
    let snap: WalletSnapshot = rpc
        .snapshot_wallet(owner)
        .await
        .context("snapshot wallet")?;

    let mut mints: Vec<String> = snap.tokens.iter().map(|t| t.mint.clone()).collect();
    mints.push(NATIVE_SOL_MINT.to_string());
    let usd = prices.prices_usd(&mints).await.unwrap_or_default();

    let sol_price = usd.get(NATIVE_SOL_MINT).copied().unwrap_or(0.0);
    let sol_ui = snap.sol_ui();
    let owner = snap.owner.clone();

    let mut rows: Vec<PortfolioRow> = Vec::with_capacity(snap.tokens.len() + 1);
    rows.push(PortfolioRow {
        symbol_or_mint: "SOL".to_string(),
        mint: NATIVE_SOL_MINT.to_string(),
        ui_amount: sol_ui,
        usd_price: sol_price,
        usd_value: sol_ui * sol_price,
    });

    for t in &snap.tokens {
        let p = usd.get(&t.mint).copied().unwrap_or(0.0);
        rows.push(PortfolioRow {
            symbol_or_mint: short_addr(&t.mint),
            mint: t.mint.clone(),
            ui_amount: t.ui_amount,
            usd_price: p,
            usd_value: t.ui_amount * p,
        });
    }

    rows.sort_by(|a, b| {
        b.usd_value
            .partial_cmp(&a.usd_value)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let total = rows.iter().map(|r| r.usd_value).sum();

    Ok(PortfolioView {
        owner,
        sol_ui,
        total_usd: total,
        rows,
    })
}

// --------- Positions ---------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionKind {
    Amm,
    Clmm,
}

impl PositionKind {
    pub fn label(self) -> &'static str {
        match self {
            PositionKind::Amm => "AMM",
            PositionKind::Clmm => "CLMM",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PositionRow {
    pub kind: PositionKind,
    pub pool: String,
    pub pair: String,
    /// Tick range (lower, upper, in_range). `None` for AMM positions.
    pub range: Option<(i32, i32, bool)>,
    pub amount_0_ui: f64,
    pub amount_1_ui: f64,
    pub value_usd: f64,
}

#[derive(Debug, Clone)]
pub struct PositionsView {
    pub total_usd: f64,
    pub rows: Vec<PositionRow>,
}

pub async fn fetch_positions(
    rpc: &DefiboardRpc,
    prices: &PriceSource,
    owner: &Pubkey,
) -> Result<PositionsView> {
    // Fire CLMM and AMM scans concurrently; surface partial data if one fails.
    let clmm_fut = clmm::find_positions_for_wallet(rpc, owner);
    let amm_fut = amm::find_amm_positions(rpc, owner);
    let (clmm_res, amm_res) = tokio::join!(clmm_fut, amm_fut);

    let mut rows: Vec<PositionRow> = Vec::new();
    let mut total = 0.0;

    if let Ok(clmm_positions) = clmm_res {
        if !clmm_positions.is_empty() {
            let mut pools: HashMap<Pubkey, clmm::ClmmPoolSnapshot> = HashMap::new();
            let mut mints: Vec<String> = Vec::new();
            for p in &clmm_positions {
                if let std::collections::hash_map::Entry::Vacant(slot) = pools.entry(p.pool_id) {
                    if let Ok(snap) = clmm::fetch_pool(rpc, &p.pool_id).await {
                        mints.push(snap.token_mint_0.to_string());
                        mints.push(snap.token_mint_1.to_string());
                        slot.insert(snap);
                    }
                }
            }
            let usd = prices.prices_usd(&mints).await.unwrap_or_default();
            for p in &clmm_positions {
                let Some(pool) = pools.get(&p.pool_id) else {
                    continue;
                };
                let a0_ui = p.amount_0_raw as f64 / 10f64.powi(pool.decimals_0 as i32);
                let a1_ui = p.amount_1_raw as f64 / 10f64.powi(pool.decimals_1 as i32);
                let p0 = usd
                    .get(&pool.token_mint_0.to_string())
                    .copied()
                    .unwrap_or(0.0);
                let p1 = usd
                    .get(&pool.token_mint_1.to_string())
                    .copied()
                    .unwrap_or(0.0);
                let v = a0_ui * p0 + a1_ui * p1;
                total += v;
                rows.push(PositionRow {
                    kind: PositionKind::Clmm,
                    pool: short_addr(&p.pool_id.to_string()),
                    pair: format!(
                        "{} / {}",
                        short_addr(&pool.token_mint_0.to_string()),
                        short_addr(&pool.token_mint_1.to_string())
                    ),
                    range: Some((p.tick_lower, p.tick_upper, p.in_range)),
                    amount_0_ui: a0_ui,
                    amount_1_ui: a1_ui,
                    value_usd: v,
                });
            }
        }
    }

    if let Ok(amm_view) = amm_res {
        for p in &amm_view.positions {
            total += p.value_usd;
            rows.push(PositionRow {
                kind: PositionKind::Amm,
                pool: short_addr(&p.pool_id),
                pair: p.pair_label.clone(),
                range: None,
                amount_0_ui: p.user_amount_a,
                amount_1_ui: p.user_amount_b,
                value_usd: p.value_usd,
            });
        }
    }

    rows.sort_by(|a, b| {
        b.value_usd
            .partial_cmp(&a.value_usd)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    Ok(PositionsView {
        total_usd: total,
        rows,
    })
}

// --------- Activity ----------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ActivityRow {
    pub signature: String,
    pub slot: u64,
    pub block_time: Option<i64>,
    pub err: bool,
}

#[derive(Debug, Clone)]
pub struct ActivityView {
    pub rows: Vec<ActivityRow>,
}

pub async fn fetch_activity(rpc: &DefiboardRpc, owner: &Pubkey) -> Result<ActivityView> {
    use solana_rpc_client::rpc_client::GetConfirmedSignaturesForAddress2Config;
    let cfg = GetConfirmedSignaturesForAddress2Config {
        limit: Some(25),
        ..Default::default()
    };
    let sigs = rpc
        .inner()
        .get_signatures_for_address_with_config(owner, cfg)
        .await
        .context("get_signatures_for_address")?;

    let rows = sigs
        .into_iter()
        .map(|s| ActivityRow {
            signature: s.signature,
            slot: s.slot,
            block_time: s.block_time,
            err: s.err.is_some(),
        })
        .collect();

    Ok(ActivityView { rows })
}

// --------- Pool detail (on-demand) -------------------------------------------

#[derive(Debug, Clone)]
pub enum PoolDetail {
    Amm {
        pool: String,
        coin_mint: String,
        pc_mint: String,
        coin_ui: f64,
        pc_ui: f64,
        price: f64,
        tvl_usd: f64,
    },
    Clmm {
        pool: String,
        token_0: String,
        token_1: String,
        liquidity: u128,
        tick_current: i32,
        tick_spacing: u16,
        price_ui: f64,
    },
}

pub async fn fetch_pool_detail(
    rpc: &DefiboardRpc,
    prices: &PriceSource,
    addr: &Pubkey,
) -> Result<PoolDetail> {
    // Try AMM v4 first (cheaper), then fall back to CLMM.
    if let Ok(s) = amm::fetch_pool(rpc, addr).await {
        let m0 = s.coin_mint.to_string();
        let m1 = s.pc_mint.to_string();
        let usd = prices
            .prices_usd(&[m0.clone(), m1.clone()])
            .await
            .unwrap_or_default();
        let p0 = usd.get(&m0).copied().unwrap_or(0.0);
        let p1 = usd.get(&m1).copied().unwrap_or(0.0);
        let v0 = s.reserves.coin_ui() * p0;
        let v1 = s.reserves.pc_ui() * p1;
        return Ok(PoolDetail::Amm {
            pool: addr.to_string(),
            coin_mint: m0,
            pc_mint: m1,
            coin_ui: s.reserves.coin_ui(),
            pc_ui: s.reserves.pc_ui(),
            price: s.reserves.price_pc_per_coin(),
            tvl_usd: v0 + v1,
        });
    }
    let s = clmm::fetch_pool(rpc, addr)
        .await
        .context("not a Raydium AMM or CLMM pool")?;
    Ok(PoolDetail::Clmm {
        pool: addr.to_string(),
        token_0: s.token_mint_0.to_string(),
        token_1: s.token_mint_1.to_string(),
        liquidity: s.liquidity,
        tick_current: s.tick_current,
        tick_spacing: s.tick_spacing,
        price_ui: s.price_ui,
    })
}

// --------- Swap execution ----------------------------------------------------

#[derive(Debug, Clone)]
pub enum SwapOutcome {
    Confirmed { signature: String, slot: u64 },
    Failed { signature: String, err: String },
    Expired { signature: String },
}

/// Build the swap tx for `quote`, sign it with `wallet`, broadcast, and wait
/// for confirmation. This MOVES FUNDS — callers must gate it behind explicit
/// user confirmation.
pub async fn execute_swap(
    rpc: &DefiboardRpc,
    wallet: &Wallet,
    quote: &Quote,
) -> Result<SwapOutcome> {
    let signer = match wallet {
        Wallet::Signing(s) => s.clone(),
        Wallet::Watch(_) => anyhow::bail!("watch-only wallet cannot sign"),
    };
    let user = signer.pubkey().to_string();

    let swap = fetch_swap_tx(quote, &user).await.context("build swap tx")?;
    if let Some(err) = &swap.simulation_error {
        anyhow::bail!("Jupiter simulation failed: {err}");
    }

    let signed = sign_versioned_transaction(&swap.swap_transaction, signer.as_ref())
        .await
        .context("sign transaction")?;

    let status = send_and_confirm(rpc, &signed, swap.last_valid_block_height)
        .await
        .context("send and confirm")?;

    Ok(match status {
        SendStatus::Confirmed { signature, slot } => SwapOutcome::Confirmed {
            signature: signature.to_string(),
            slot,
        },
        SendStatus::Failed { signature, err } => SwapOutcome::Failed {
            signature: signature.to_string(),
            err,
        },
        SendStatus::Expired { signature } => SwapOutcome::Expired {
            signature: signature.to_string(),
        },
    })
}

// --------- helpers -----------------------------------------------------------

/// Abbreviate a long base58 address as `aaaaaa…zzzz`.
pub fn short_addr(s: &str) -> String {
    if s.len() > 12 {
        format!("{}…{}", &s[..6], &s[s.len() - 4..])
    } else {
        s.to_string()
    }
}
