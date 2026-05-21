//! Async data fetchers for the GUI. Run on the Tokio runtime; results are
//! handed back to the gpui executor via a oneshot channel (see `app.rs`).

use anyhow::{Context, Result};
use defiboard_core::model::WalletSnapshot;
use defiboard_core::rpc::DefiboardRpc;
use defiboard_prices::PriceSource;
use solana_sdk::pubkey::Pubkey;

const NATIVE_SOL_MINT: &str = "So11111111111111111111111111111111111111112";

#[derive(Debug, Clone)]
pub struct PortfolioRow {
    pub symbol_or_mint: String,
    pub ui_amount: f64,
    pub usd_price: f64,
    pub usd_value: f64,
}

#[derive(Debug, Clone)]
pub struct PortfolioView {
    pub total_usd: f64,
    pub rows: Vec<PortfolioRow>,
}

pub async fn fetch_portfolio(
    rpc: &DefiboardRpc,
    prices: &PriceSource,
    owner: &Pubkey,
) -> Result<PortfolioView> {
    let snap: WalletSnapshot = rpc.snapshot_wallet(owner).await.context("snapshot wallet")?;

    let mut mints: Vec<String> = snap.tokens.iter().map(|t| t.mint.clone()).collect();
    mints.push(NATIVE_SOL_MINT.to_string());
    let usd = prices.prices_usd(&mints).await.unwrap_or_default();

    let sol_price = usd.get(NATIVE_SOL_MINT).copied().unwrap_or(0.0);
    let sol_ui = snap.sol_ui();

    let mut rows: Vec<PortfolioRow> = Vec::with_capacity(snap.tokens.len() + 1);
    rows.push(PortfolioRow {
        symbol_or_mint: "SOL".to_string(),
        ui_amount: sol_ui,
        usd_price: sol_price,
        usd_value: sol_ui * sol_price,
    });

    for t in &snap.tokens {
        let p = usd.get(&t.mint).copied().unwrap_or(0.0);
        rows.push(PortfolioRow {
            symbol_or_mint: short_addr(&t.mint),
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

    Ok(PortfolioView { total_usd: total, rows })
}

pub fn short_addr(s: &str) -> String {
    if s.len() > 12 {
        format!("{}…{}", &s[..6], &s[s.len() - 4..])
    } else {
        s.to_string()
    }
}
