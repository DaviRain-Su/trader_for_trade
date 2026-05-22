//! Raydium CLMM (Concentrated Liquidity) adapter.

pub mod client;
pub mod math;
pub mod position;
pub mod state;

pub use client::{
    fetch_pool, find_position_pda, find_positions_for_wallet, ClmmPoolSnapshot, PositionSnapshot,
};
pub use math::{position_amounts, sqrt_price_x64_to_price, tick_to_sqrt_price_x64};
pub use position::{
    decode_personal_position, PersonalPositionState, PositionRewardInfo, PERSONAL_POSITION_LEN,
};
pub use state::{decode_pool_state, DynamicFeeInfo, PoolState, RewardInfo, POOL_STATE_LEN};

/// Seed bytes used for the Personal Position PDA: `[POSITION_SEED, nft_mint]`.
pub const POSITION_SEED: &[u8] = b"position";
