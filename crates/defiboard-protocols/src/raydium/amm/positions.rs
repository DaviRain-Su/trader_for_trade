//! "What Raydium AMM LP positions does this wallet hold?"
//!
//! Walks the wallet's SPL token accounts, batches their mints to Raydium's
//! API to find which are LP tokens, then computes each holding's share of
//! the underlying pool. All USD math comes from Raydium's API (`lpPrice`,
//! `tvl`) — no Jupiter call needed for the basic view.

use super::api::{default_http_client, lookup_pools_by_lp_mints, ApiPool};
use anyhow::Result;
use defiboard_core::rpc::DefiboardRpc;
use solana_sdk::pubkey::Pubkey;

#[derive(Debug, Clone)]
pub struct AmmPosition {
    pub pool_id: String,
    /// Compact display label, e.g. `"WSOL-USDC"`.
    pub pair_label: String,
    pub lp_mint: String,
    /// User's LP balance (decimals-applied).
    pub user_lp_amount: f64,
    /// Fraction of the pool's total LP supply.
    pub user_share: f64,
    /// User's share of `mintA` reserves (decimals-applied).
    pub user_amount_a: f64,
    /// User's share of `mintB` reserves (decimals-applied).
    pub user_amount_b: f64,
    pub mint_a_symbol: Option<String>,
    pub mint_b_symbol: Option<String>,
    /// USD value of the user's stake, derived from Raydium's `lpPrice * userLp`
    /// (falls back to `share * tvl` if `lpPrice` is missing).
    pub value_usd: f64,
}

#[derive(Debug, Clone, Default)]
pub struct AmmPositionsView {
    pub owner: String,
    pub positions: Vec<AmmPosition>,
    pub total_usd: f64,
}

/// Scan the wallet for Raydium AMM v4 LP holdings and return one row per pool.
pub async fn find_amm_positions(rpc: &DefiboardRpc, owner: &Pubkey) -> Result<AmmPositionsView> {
    // 1. Pull the wallet's SPL token accounts (uses the existing core helper).
    let tokens = rpc.get_token_accounts(owner).await?;
    if tokens.is_empty() {
        return Ok(AmmPositionsView {
            owner: owner.to_string(),
            positions: Vec::new(),
            total_usd: 0.0,
        });
    }

    let mint_list: Vec<String> = tokens.iter().map(|t| t.mint.clone()).collect();

    // 2. Batch-ask Raydium which of these mints are LP tokens.
    let http = default_http_client();
    let pools = lookup_pools_by_lp_mints(&http, &mint_list).await?;
    if pools.is_empty() {
        return Ok(AmmPositionsView {
            owner: owner.to_string(),
            positions: Vec::new(),
            total_usd: 0.0,
        });
    }

    // 3. Index user balances by mint for fast lookup.
    let balance_by_mint: std::collections::HashMap<String, f64> = tokens
        .iter()
        .map(|t| (t.mint.clone(), t.ui_amount))
        .collect();

    // 4. Build one position row per matched pool.
    let mut positions = Vec::with_capacity(pools.len());
    let mut total_usd = 0.0;
    for p in &pools {
        let row = match build_position(p, &balance_by_mint) {
            Some(r) => r,
            None => continue, // user has 0 of this LP — shouldn't happen post-filter, but safe
        };
        total_usd += row.value_usd;
        positions.push(row);
    }

    // 5. Stable order: largest value first.
    positions.sort_by(|a, b| {
        b.value_usd
            .partial_cmp(&a.value_usd)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    Ok(AmmPositionsView {
        owner: owner.to_string(),
        positions,
        total_usd,
    })
}

fn build_position(
    p: &ApiPool,
    balance_by_mint: &std::collections::HashMap<String, f64>,
) -> Option<AmmPosition> {
    let user_lp = balance_by_mint
        .get(&p.lp_mint.address)
        .copied()
        .unwrap_or(0.0);
    if user_lp <= 0.0 {
        return None;
    }
    let lp_supply = p.lp_amount.unwrap_or(0.0);
    let share = if lp_supply > 0.0 {
        user_lp / lp_supply
    } else {
        0.0
    };

    let mint_a_amount = p.mint_amount_a.unwrap_or(0.0);
    let mint_b_amount = p.mint_amount_b.unwrap_or(0.0);

    // USD: prefer the explicit lpPrice * userLp. Falls back to share * tvl if
    // the API didn't fill lpPrice for this pool (rare).
    let value_usd = match (p.lp_price, p.tvl) {
        (Some(lp_price), _) if lp_price > 0.0 => lp_price * user_lp,
        (_, Some(tvl)) if tvl > 0.0 => share * tvl,
        _ => 0.0,
    };

    let sym_a = p.mint_a.symbol.clone();
    let sym_b = p.mint_b.symbol.clone();
    let pair_label = match (&sym_a, &sym_b) {
        (Some(a), Some(b)) => format!("{a}-{b}"),
        _ => "Unknown pair".to_string(),
    };

    Some(AmmPosition {
        pool_id: p.id.clone(),
        pair_label,
        lp_mint: p.lp_mint.address.clone(),
        user_lp_amount: user_lp,
        user_share: share,
        user_amount_a: share * mint_a_amount,
        user_amount_b: share * mint_b_amount,
        mint_a_symbol: sym_a,
        mint_b_symbol: sym_b,
        value_usd,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raydium::amm::api::{ApiMint, ApiPool};

    fn sample_pool(lp_mint: &str, sym_a: &str, sym_b: &str) -> ApiPool {
        ApiPool {
            id: "POOL_ID".to_string(),
            pool_type: "Standard".to_string(),
            program_id: "PROG".to_string(),
            mint_a: ApiMint {
                address: "MINT_A".into(),
                symbol: Some(sym_a.into()),
                name: None,
                decimals: 9,
                logo_uri: None,
            },
            mint_b: ApiMint {
                address: "MINT_B".into(),
                symbol: Some(sym_b.into()),
                name: None,
                decimals: 6,
                logo_uri: None,
            },
            lp_mint: ApiMint {
                address: lp_mint.into(),
                symbol: Some(format!("{sym_a}-{sym_b}")),
                name: None,
                decimals: 9,
                logo_uri: None,
            },
            price: Some(100.0),
            mint_amount_a: Some(1000.0),
            mint_amount_b: Some(100_000.0),
            tvl: Some(200_000.0),
            lp_price: Some(2.0),
            lp_amount: Some(100_000.0),
            fee_rate: Some(0.0025),
        }
    }

    #[test]
    fn builds_share_from_balance() {
        let pool = sample_pool("LP1", "WSOL", "USDC");
        let bal: std::collections::HashMap<String, f64> =
            [("LP1".to_string(), 1000.0)].into_iter().collect();
        let pos = build_position(&pool, &bal).expect("should build");
        assert_eq!(pos.pair_label, "WSOL-USDC");
        assert_eq!(pos.user_lp_amount, 1000.0);
        // 1000 / 100_000 = 1% share
        assert!((pos.user_share - 0.01).abs() < 1e-9);
        // 1% of 1000 mint_a = 10
        assert!((pos.user_amount_a - 10.0).abs() < 1e-9);
        // 1% of 100k mint_b = 1000
        assert!((pos.user_amount_b - 1000.0).abs() < 1e-9);
        // 1000 LP * $2/LP = $2000
        assert!((pos.value_usd - 2000.0).abs() < 1e-6);
    }

    #[test]
    fn zero_balance_yields_no_position() {
        let pool = sample_pool("LP1", "A", "B");
        let bal: std::collections::HashMap<String, f64> =
            [("LP1".to_string(), 0.0)].into_iter().collect();
        assert!(build_position(&pool, &bal).is_none());
    }

    #[test]
    fn falls_back_to_share_times_tvl_when_lp_price_missing() {
        let mut pool = sample_pool("LP1", "A", "B");
        pool.lp_price = None;
        // share = 5000/100_000 = 5%; 5% of $200_000 = $10_000
        let bal: std::collections::HashMap<String, f64> =
            [("LP1".to_string(), 5000.0)].into_iter().collect();
        let pos = build_position(&pool, &bal).unwrap();
        assert!((pos.value_usd - 10_000.0).abs() < 1e-6);
    }
}
