//! Async helpers for reading Raydium CLMM pools and per-wallet positions.

use super::math::{position_amounts, price_ui, sqrt_price_x64_to_price};
use super::position::{decode_personal_position, PersonalPositionState};
use super::state::{decode_pool_state, PoolState};
use super::POSITION_SEED;
use crate::raydium::CLMM_PROGRAM_ID;
use anyhow::{anyhow, Context, Result};
use defiboard_core::rpc::DefiboardRpc;
use serde_json::Value;
use solana_account_decoder::UiAccountData;
use solana_rpc_client_api::request::TokenAccountsFilter;
use solana_sdk::pubkey::Pubkey;
use std::str::FromStr;

#[derive(Debug, Clone)]
pub struct ClmmPoolSnapshot {
    pub pool: Pubkey,
    pub token_mint_0: Pubkey,
    pub token_mint_1: Pubkey,
    pub decimals_0: u8,
    pub decimals_1: u8,
    pub liquidity: u128,
    pub sqrt_price_x64: u128,
    pub tick_current: i32,
    pub tick_spacing: u16,
    /// token1 per token0 in HUMAN units (decimals applied).
    pub price_ui: f64,
}

#[derive(Debug, Clone)]
pub struct PositionSnapshot {
    pub position_pda: Pubkey,
    pub nft_mint: Pubkey,
    pub pool_id: Pubkey,
    pub tick_lower: i32,
    pub tick_upper: i32,
    pub liquidity: u128,
    /// Raw (atomic) amounts at the current sqrt_price.
    pub amount_0_raw: u64,
    pub amount_1_raw: u64,
    pub token_fees_owed_0: u64,
    pub token_fees_owed_1: u64,
    pub in_range: bool,
}

pub async fn fetch_pool(rpc: &DefiboardRpc, pool: &Pubkey) -> Result<ClmmPoolSnapshot> {
    let acc = rpc
        .inner()
        .get_account(pool)
        .await
        .with_context(|| format!("fetch CLMM pool {pool}"))?;
    let state = decode_pool_state(&acc.data).map_err(|e| anyhow!("decode {pool}: {e}"))?;
    Ok(snapshot_from_state(*pool, state))
}

fn snapshot_from_state(pool: Pubkey, s: &PoolState) -> ClmmPoolSnapshot {
    let sqrt = s.sqrt_price_x64;
    let liq = s.liquidity;
    let tick = s.tick_current;
    let spacing = s.tick_spacing;
    let dec0 = s.mint_decimals_0;
    let dec1 = s.mint_decimals_1;
    let raw = sqrt_price_x64_to_price(sqrt);
    let price = price_ui(raw, dec0, dec1);
    ClmmPoolSnapshot {
        pool,
        token_mint_0: s.token_mint_0(),
        token_mint_1: s.token_mint_1(),
        decimals_0: dec0,
        decimals_1: dec1,
        liquidity: liq,
        sqrt_price_x64: sqrt,
        tick_current: tick,
        tick_spacing: spacing,
        price_ui: price,
    }
}

/// Derive `find_program_address([POSITION_SEED, nft_mint], CLMM_PROGRAM_ID)`.
pub fn find_position_pda(nft_mint: &Pubkey) -> Pubkey {
    let (pda, _bump) =
        Pubkey::find_program_address(&[POSITION_SEED, nft_mint.as_ref()], &CLMM_PROGRAM_ID);
    pda
}

/// Walk a wallet's SPL token accounts, look for "NFT-shaped" tokens (amount == 1),
/// derive the position PDA for each, batch-fetch them, and return the ones that decode
/// as Raydium CLMM positions. For each, also fetch the pool to compute current amounts.
pub async fn find_positions_for_wallet(
    rpc: &DefiboardRpc,
    owner: &Pubkey,
) -> Result<Vec<PositionSnapshot>> {
    let accounts = rpc
        .inner()
        .get_token_accounts_by_owner(owner, TokenAccountsFilter::ProgramId(spl_token::ID))
        .await
        .context("get_token_accounts_by_owner")?;

    let mut candidate_mints: Vec<Pubkey> = Vec::new();
    for keyed in accounts {
        let parsed = match keyed.account.data {
            UiAccountData::Json(p) => p,
            _ => continue,
        };
        let info: &Value = match parsed.parsed.get("info") {
            Some(v) => v,
            None => continue,
        };
        let mint_str = info.get("mint").and_then(Value::as_str).unwrap_or_default();
        let amount_str = info
            .get("tokenAmount")
            .and_then(|v| v.get("amount"))
            .and_then(Value::as_str)
            .unwrap_or("0");
        if amount_str != "1" {
            continue;
        }
        if let Ok(m) = Pubkey::from_str(mint_str) {
            candidate_mints.push(m);
        }
    }

    if candidate_mints.is_empty() {
        return Ok(Vec::new());
    }

    let pdas: Vec<Pubkey> = candidate_mints.iter().map(find_position_pda).collect();

    // Solana RPC caps get_multiple_accounts at 100 keys.
    let mut positions: Vec<PersonalPositionState> = Vec::new();
    let mut position_pubkeys: Vec<Pubkey> = Vec::new();
    for chunk in pdas.chunks(100) {
        let fetched = rpc
            .inner()
            .get_multiple_accounts(chunk)
            .await
            .context("get_multiple_accounts(position pdas)")?;
        for (acc_opt, pda) in fetched.into_iter().zip(chunk.iter()) {
            let Some(acc) = acc_opt else { continue };
            if acc.owner != CLMM_PROGRAM_ID {
                continue;
            }
            let Ok(p) = decode_personal_position(&acc.data) else {
                continue;
            };
            positions.push(*p);
            position_pubkeys.push(*pda);
        }
    }

    if positions.is_empty() {
        return Ok(Vec::new());
    }

    // Fetch each referenced pool exactly once.
    let mut pool_ids: Vec<Pubkey> = positions.iter().map(|p| p.pool_id()).collect();
    pool_ids.sort();
    pool_ids.dedup();
    let mut pools: std::collections::HashMap<Pubkey, PoolState> = std::collections::HashMap::new();
    for chunk in pool_ids.chunks(100) {
        let fetched = rpc.inner().get_multiple_accounts(chunk).await?;
        for (acc_opt, pool) in fetched.into_iter().zip(chunk.iter()) {
            let Some(acc) = acc_opt else { continue };
            let Ok(p) = decode_pool_state(&acc.data) else {
                continue;
            };
            pools.insert(*pool, *p);
        }
    }

    let mut out = Vec::with_capacity(positions.len());
    for (pos, pda) in positions.iter().zip(position_pubkeys.iter()) {
        let pool = match pools.get(&pos.pool_id()) {
            Some(p) => p,
            None => continue,
        };
        let (a0, a1) = position_amounts(
            pool.sqrt_price_x64,
            pos.tick_lower_index,
            pos.tick_upper_index,
            pos.liquidity,
        );
        let tick_now = pool.tick_current;
        let in_range = tick_now >= pos.tick_lower_index && tick_now < pos.tick_upper_index;
        out.push(PositionSnapshot {
            position_pda: *pda,
            nft_mint: pos.nft_mint(),
            pool_id: pos.pool_id(),
            tick_lower: pos.tick_lower_index,
            tick_upper: pos.tick_upper_index,
            liquidity: pos.liquidity,
            amount_0_raw: a0,
            amount_1_raw: a1,
            token_fees_owed_0: pos.token_fees_owed_0,
            token_fees_owed_1: pos.token_fees_owed_1,
            in_range,
        });
    }
    Ok(out)
}
