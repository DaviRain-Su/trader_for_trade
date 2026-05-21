//! Background data fetchers. Each spawns a Tokio task that periodically pushes
//! `AppEvent::*Ready` into the shared mpsc channel.

use crate::event::AppEvent;
use anyhow::{Context, Result};
use defiboard_core::model::WalletSnapshot;
use defiboard_core::rpc::DefiboardRpc;
use defiboard_prices::PriceSource;
use defiboard_protocols::raydium::clmm;
use solana_sdk::pubkey::Pubkey;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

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

pub fn spawn_portfolio(
    rpc: Arc<DefiboardRpc>,
    prices: Arc<PriceSource>,
    owner: Pubkey,
    tx: UnboundedSender<AppEvent>,
    interval: Duration,
) {
    tokio::spawn(async move {
        loop {
            let res = fetch_portfolio(&rpc, &prices, &owner).await;
            let _ = tx.send(AppEvent::PortfolioReady(res));
            tokio::time::sleep(interval).await;
        }
    });
}

async fn fetch_portfolio(
    rpc: &DefiboardRpc,
    prices: &PriceSource,
    owner: &Pubkey,
) -> Result<PortfolioView> {
    let snap: WalletSnapshot = rpc.snapshot_wallet(owner).await.context("snapshot")?;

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
            symbol_or_mint: short_mint(&t.mint),
            mint: t.mint.clone(),
            ui_amount: t.ui_amount,
            usd_price: p,
            usd_value: t.ui_amount * p,
        });
    }

    rows.sort_by(|a, b| b.usd_value.partial_cmp(&a.usd_value).unwrap_or(std::cmp::Ordering::Equal));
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
    /// Tick range (lower, upper, in_range). `None` for AMM positions, which
    /// don't have a tick range.
    pub range: Option<(i32, i32, bool)>,
    pub amount_0_ui: f64,
    pub amount_1_ui: f64,
    pub value_usd: f64,
}

#[derive(Debug, Clone)]
pub struct PositionsView {
    pub owner: String,
    pub total_usd: f64,
    pub rows: Vec<PositionRow>,
}

pub fn spawn_positions(
    rpc: Arc<DefiboardRpc>,
    prices: Arc<PriceSource>,
    owner: Pubkey,
    tx: UnboundedSender<AppEvent>,
    interval: Duration,
) {
    tokio::spawn(async move {
        loop {
            let res = fetch_positions(&rpc, &prices, &owner).await;
            let _ = tx.send(AppEvent::PositionsReady(res));
            tokio::time::sleep(interval).await;
        }
    });
}

async fn fetch_positions(
    rpc: &DefiboardRpc,
    prices: &PriceSource,
    owner: &Pubkey,
) -> Result<PositionsView> {
    // Fire CLMM scan and AMM scan concurrently. If either errors we still
    // surface what we got — the TUI is happier showing partial data than
    // pretending the wallet is empty.
    let clmm_fut = clmm::find_positions_for_wallet(rpc, owner);
    let amm_fut = defiboard_protocols::raydium::amm::find_amm_positions(rpc, owner);
    let (clmm_res, amm_res) = tokio::join!(clmm_fut, amm_fut);

    let mut rows: Vec<PositionRow> = Vec::new();
    let mut total = 0.0;

    // ---- CLMM ----
    if let Ok(clmm_positions) = clmm_res {
        if !clmm_positions.is_empty() {
            let mut pools: HashMap<Pubkey, clmm::ClmmPoolSnapshot> = HashMap::new();
            let mut mints: Vec<String> = Vec::new();
            for p in &clmm_positions {
                if !pools.contains_key(&p.pool_id) {
                    if let Ok(snap) = clmm::fetch_pool(rpc, &p.pool_id).await {
                        mints.push(snap.token_mint_0.to_string());
                        mints.push(snap.token_mint_1.to_string());
                        pools.insert(p.pool_id, snap);
                    }
                }
            }
            let usd = prices.prices_usd(&mints).await.unwrap_or_default();
            for p in &clmm_positions {
                let pool = match pools.get(&p.pool_id) {
                    Some(p) => p,
                    None => continue,
                };
                let a0_ui = p.amount_0_raw as f64 / 10f64.powi(pool.decimals_0 as i32);
                let a1_ui = p.amount_1_raw as f64 / 10f64.powi(pool.decimals_1 as i32);
                let p0 = usd.get(&pool.token_mint_0.to_string()).copied().unwrap_or(0.0);
                let p1 = usd.get(&pool.token_mint_1.to_string()).copied().unwrap_or(0.0);
                let v = a0_ui * p0 + a1_ui * p1;
                total += v;
                rows.push(PositionRow {
                    kind: PositionKind::Clmm,
                    pool: short_addr(&p.pool_id.to_string()),
                    pair: format!(
                        "{} / {}",
                        short_mint(&pool.token_mint_0.to_string()),
                        short_mint(&pool.token_mint_1.to_string())
                    ),
                    range: Some((p.tick_lower, p.tick_upper, p.in_range)),
                    amount_0_ui: a0_ui,
                    amount_1_ui: a1_ui,
                    value_usd: v,
                });
            }
        }
    }

    // ---- AMM ----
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
        owner: owner.to_string(),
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
    pub owner: String,
    pub rows: Vec<ActivityRow>,
}

pub fn spawn_activity(
    rpc: Arc<DefiboardRpc>,
    owner: Pubkey,
    tx: UnboundedSender<AppEvent>,
    interval: Duration,
) {
    tokio::spawn(async move {
        loop {
            let res = fetch_activity(&rpc, &owner).await;
            let _ = tx.send(AppEvent::ActivityReady(res));
            tokio::time::sleep(interval).await;
        }
    });
}

async fn fetch_activity(rpc: &DefiboardRpc, owner: &Pubkey) -> Result<ActivityView> {
    use solana_rpc_client::rpc_client::GetConfirmedSignaturesForAddress2Config;
    let cfg = GetConfirmedSignaturesForAddress2Config {
        limit: Some(20),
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

    Ok(ActivityView {
        owner: owner.to_string(),
        rows,
    })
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
    rpc: Arc<DefiboardRpc>,
    prices: Arc<PriceSource>,
    addr: Pubkey,
) -> Result<PoolDetail> {
    // Try AMM v4 first (cheaper), then CLMM.
    use defiboard_protocols::raydium::amm;
    if let Ok(s) = amm::fetch_pool(&rpc, &addr).await {
        let m0 = s.coin_mint.to_string();
        let m1 = s.pc_mint.to_string();
        let usd = prices.prices_usd(&[m0.clone(), m1.clone()]).await.unwrap_or_default();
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
    let s = clmm::fetch_pool(&rpc, &addr).await?;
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

// --------- helpers -----------------------------------------------------------

fn short_mint(mint: &str) -> String {
    short_addr(mint)
}

fn short_addr(s: &str) -> String {
    if s.len() > 12 {
        format!("{}…{}", &s[..6], &s[s.len() - 4..])
    } else {
        s.to_string()
    }
}

