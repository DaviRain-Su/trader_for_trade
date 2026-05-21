//! Async helpers for reading Raydium AMM v4 pools from RPC.

use super::state::{decode_amm_info, AmmInfo};
use anyhow::{anyhow, Context, Result};
use defiboard_core::rpc::DefiboardRpc;
use solana_sdk::pubkey::Pubkey;

/// Wallet- / UI-facing view of a pool: identity + live reserves.
#[derive(Debug, Clone)]
pub struct PoolSnapshot {
    pub pool: Pubkey,
    pub coin_mint: Pubkey,
    pub pc_mint: Pubkey,
    pub lp_mint: Pubkey,
    pub coin_decimals: u8,
    pub pc_decimals: u8,
    pub reserves: PoolReserves,
}

#[derive(Debug, Clone, Copy)]
pub struct PoolReserves {
    /// Raw coin vault balance (atomic units, i.e. lamports for the coin side).
    pub coin_raw: u64,
    /// Raw pc vault balance.
    pub pc_raw: u64,
    pub coin_decimals: u8,
    pub pc_decimals: u8,
}

impl PoolReserves {
    pub fn coin_ui(&self) -> f64 {
        self.coin_raw as f64 / 10f64.powi(self.coin_decimals as i32)
    }
    pub fn pc_ui(&self) -> f64 {
        self.pc_raw as f64 / 10f64.powi(self.pc_decimals as i32)
    }
    /// pc per coin (e.g. USDC per SOL).
    pub fn price_pc_per_coin(&self) -> f64 {
        let c = self.coin_ui();
        if c == 0.0 {
            0.0
        } else {
            self.pc_ui() / c
        }
    }
}

/// Fetch + decode an AMM pool by its pool account address.
pub async fn fetch_pool_info(rpc: &DefiboardRpc, pool: &Pubkey) -> Result<AmmInfo> {
    let acc = rpc
        .inner()
        .get_account(pool)
        .await
        .with_context(|| format!("fetch account {pool}"))?;
    let info = decode_amm_info(&acc.data).map_err(|e| anyhow!("decode {pool}: {e}"))?;
    Ok(*info)
}

/// Read the coin + pc vault SPL token balances using `getMultipleAccounts` (one RPC call).
pub async fn fetch_pool_reserves(
    rpc: &DefiboardRpc,
    info: &AmmInfo,
) -> Result<PoolReserves> {
    use solana_sdk::program_pack::Pack;
    use spl_token::state::Account as TokenAccount;

    let coin_vault = info.coin_vault();
    let pc_vault = info.pc_vault();
    let accounts = rpc
        .inner()
        .get_multiple_accounts(&[coin_vault, pc_vault])
        .await
        .context("get_multiple_accounts(coin_vault, pc_vault)")?;

    let coin_acc = accounts
        .first()
        .and_then(|o| o.as_ref())
        .ok_or_else(|| anyhow!("coin_vault {coin_vault} missing"))?;
    let pc_acc = accounts
        .get(1)
        .and_then(|o| o.as_ref())
        .ok_or_else(|| anyhow!("pc_vault {pc_vault} missing"))?;

    let coin = TokenAccount::unpack(&coin_acc.data)
        .with_context(|| format!("unpack coin_vault {coin_vault}"))?;
    let pc = TokenAccount::unpack(&pc_acc.data)
        .with_context(|| format!("unpack pc_vault {pc_vault}"))?;

    Ok(PoolReserves {
        coin_raw: coin.amount,
        pc_raw: pc.amount,
        coin_decimals: info.coin_decimals(),
        pc_decimals: info.pc_decimals(),
    })
}

/// One-shot: decode the pool + fetch reserves and return a UI-friendly snapshot.
pub async fn fetch_pool(rpc: &DefiboardRpc, pool: &Pubkey) -> Result<PoolSnapshot> {
    let info = fetch_pool_info(rpc, pool).await?;
    let reserves = fetch_pool_reserves(rpc, &info).await?;
    Ok(PoolSnapshot {
        pool: *pool,
        coin_mint: info.coin_mint(),
        pc_mint: info.pc_mint(),
        lp_mint: info.lp_mint(),
        coin_decimals: info.coin_decimals(),
        pc_decimals: info.pc_decimals(),
        reserves,
    })
}

/// Given a user's LP token balance, compute their share of the underlying coin/pc reserves.
/// Subtracts unbooked PnL (`need_take_pnl_*`) from the vault balances first, matching
/// what Raydium's UI shows.
pub fn lp_share_of(
    info: &AmmInfo,
    reserves: &PoolReserves,
    lp_total_supply: u64,
    user_lp: u64,
) -> (u64, u64) {
    if lp_total_supply == 0 || user_lp == 0 {
        return (0, 0);
    }
    let pnl_coin = info.state_data.need_take_pnl_coin;
    let pnl_pc = info.state_data.need_take_pnl_pc;
    let coin_pool = reserves.coin_raw.saturating_sub(pnl_coin) as u128;
    let pc_pool = reserves.pc_raw.saturating_sub(pnl_pc) as u128;
    let user = user_lp as u128;
    let total = lp_total_supply as u128;
    let coin = (coin_pool * user / total) as u64;
    let pc = (pc_pool * user / total) as u64;
    (coin, pc)
}
