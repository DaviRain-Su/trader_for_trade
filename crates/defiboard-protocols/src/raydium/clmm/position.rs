//! Raydium CLMM PersonalPositionState layout.
//!
//! Layout source: https://github.com/raydium-io/raydium-clmm/blob/master/programs/amm/src/states/personal_position.rs
//! Account layout: 8-byte Anchor discriminator + 273-byte struct = 281 bytes.
//!
//! Note: PersonalPositionState uses `#[account]` (borsh), not zero-copy.
//! But because every field is a fixed-size primitive (no Vec/Option/String),
//! the borsh encoding and our `#[repr(C, packed)]` layout produce identical bytes.

use anyhow::{anyhow, Result};
use bytemuck::{Pod, Zeroable};
use solana_sdk::pubkey::Pubkey;

use super::state::ANCHOR_DISCRIMINATOR_LEN;

pub const REWARD_NUM: usize = 3;
pub const PERSONAL_POSITION_BODY_LEN: usize = 273;
pub const PERSONAL_POSITION_LEN: usize = ANCHOR_DISCRIMINATOR_LEN + PERSONAL_POSITION_BODY_LEN;

type RawPubkey = [u8; 32];

#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PositionRewardInfo {
    pub growth_inside_last_x64: u128,
    pub reward_amount_owed: u64,
}

#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PersonalPositionState {
    pub bump: [u8; 1],
    pub nft_mint: RawPubkey,
    pub pool_id: RawPubkey,
    pub tick_lower_index: i32,
    pub tick_upper_index: i32,
    pub liquidity: u128,
    pub fee_growth_inside_0_last_x64: u128,
    pub fee_growth_inside_1_last_x64: u128,
    pub token_fees_owed_0: u64,
    pub token_fees_owed_1: u64,
    pub reward_infos: [PositionRewardInfo; REWARD_NUM],
    pub recent_epoch: u64,
    pub padding: [u64; 7],
}

/// Zero-copy decode after stripping the 8-byte Anchor discriminator.
pub fn decode_personal_position(data: &[u8]) -> Result<&PersonalPositionState> {
    if data.len() != PERSONAL_POSITION_LEN {
        return Err(anyhow!(
            "expected {} bytes for PersonalPositionState, got {}",
            PERSONAL_POSITION_LEN,
            data.len()
        ));
    }
    let body = &data[ANCHOR_DISCRIMINATOR_LEN..];
    bytemuck::try_from_bytes(body).map_err(|e| anyhow!("PersonalPositionState cast: {e:?}"))
}

impl PersonalPositionState {
    pub fn nft_mint(&self) -> Pubkey {
        Pubkey::new_from_array(self.nft_mint)
    }
    pub fn pool_id(&self) -> Pubkey {
        Pubkey::new_from_array(self.pool_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn struct_sizes() {
        assert_eq!(size_of::<PositionRewardInfo>(), 24);
        assert_eq!(
            size_of::<PersonalPositionState>(),
            PERSONAL_POSITION_BODY_LEN
        );
    }
}
