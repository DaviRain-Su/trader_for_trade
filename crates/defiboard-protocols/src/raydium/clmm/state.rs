//! Raydium CLMM PoolState layout.
//!
//! Layout source: https://github.com/raydium-io/raydium-clmm/blob/master/programs/amm/src/states/pool.rs
//! Account layout: 8-byte Anchor discriminator + 1536-byte zero-copy packed struct = 1544 bytes.

use anyhow::{anyhow, Result};
use bytemuck::{Pod, Zeroable};
use solana_sdk::pubkey::Pubkey;

pub const ANCHOR_DISCRIMINATOR_LEN: usize = 8;
pub const REWARD_NUM: usize = 3;
pub const POOL_STATE_BODY_LEN: usize = 1536;
pub const POOL_STATE_LEN: usize = ANCHOR_DISCRIMINATOR_LEN + POOL_STATE_BODY_LEN;

type RawPubkey = [u8; 32];

#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct RewardInfo {
    pub reward_state: u8,
    pub open_time: u64,
    pub end_time: u64,
    pub last_update_time: u64,
    pub emissions_per_second_x64: u128,
    pub reward_total_emitted: u64,
    pub reward_claimed: u64,
    pub token_mint: RawPubkey,
    pub token_vault: RawPubkey,
    pub authority: RawPubkey,
    pub reward_growth_global_x64: u128,
}

#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct DynamicFeeInfo {
    pub filter_period: u16,
    pub decay_period: u16,
    pub reduction_factor: u16,
    pub dynamic_fee_control: u32,
    pub max_volatility_accumulator: u32,
    pub tick_spacing_index_reference: i32,
    pub volatility_reference: u32,
    pub volatility_accumulator: u32,
    pub last_update_timestamp: u64,
    pub padding: [u8; 46],
}

#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PoolState {
    pub bump: [u8; 1],
    pub amm_config: RawPubkey,
    pub owner: RawPubkey,
    pub token_mint_0: RawPubkey,
    pub token_mint_1: RawPubkey,
    pub token_vault_0: RawPubkey,
    pub token_vault_1: RawPubkey,
    pub observation_key: RawPubkey,
    pub mint_decimals_0: u8,
    pub mint_decimals_1: u8,
    pub tick_spacing: u16,
    pub liquidity: u128,
    pub sqrt_price_x64: u128,
    pub tick_current: i32,
    pub padding3: u16,
    pub padding4: u16,
    pub fee_growth_global_0_x64: u128,
    pub fee_growth_global_1_x64: u128,
    pub protocol_fees_token_0: u64,
    pub protocol_fees_token_1: u64,
    pub padding5: [u128; 4],
    pub status: u8,
    pub fee_on: u8,
    pub padding: [u8; 6],
    pub reward_infos: [RewardInfo; REWARD_NUM],
    pub tick_array_bitmap: [u64; 16],
    pub padding6: [u64; 4],
    pub fund_fees_token_0: u64,
    pub fund_fees_token_1: u64,
    pub open_time: u64,
    pub recent_epoch: u64,
    pub dynamic_fee_info: DynamicFeeInfo,
    pub padding1: [u64; 14],
    pub padding2: [u64; 32],
}

/// Zero-copy decode after stripping the 8-byte Anchor discriminator.
pub fn decode_pool_state(data: &[u8]) -> Result<&PoolState> {
    if data.len() != POOL_STATE_LEN {
        return Err(anyhow!(
            "expected {} bytes for CLMM PoolState, got {}",
            POOL_STATE_LEN,
            data.len()
        ));
    }
    let body = &data[ANCHOR_DISCRIMINATOR_LEN..];
    bytemuck::try_from_bytes(body).map_err(|e| anyhow!("PoolState cast: {e:?}"))
}

impl PoolState {
    pub fn token_mint_0(&self) -> Pubkey {
        Pubkey::new_from_array(self.token_mint_0)
    }
    pub fn token_mint_1(&self) -> Pubkey {
        Pubkey::new_from_array(self.token_mint_1)
    }
    pub fn token_vault_0(&self) -> Pubkey {
        Pubkey::new_from_array(self.token_vault_0)
    }
    pub fn token_vault_1(&self) -> Pubkey {
        Pubkey::new_from_array(self.token_vault_1)
    }
    pub fn amm_config(&self) -> Pubkey {
        Pubkey::new_from_array(self.amm_config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn struct_sizes() {
        assert_eq!(size_of::<RewardInfo>(), 169);
        assert_eq!(size_of::<DynamicFeeInfo>(), 80);
        assert_eq!(size_of::<PoolState>(), POOL_STATE_BODY_LEN);
    }
}
