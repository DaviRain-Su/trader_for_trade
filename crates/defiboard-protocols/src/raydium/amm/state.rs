//! Raydium AMM v4 — account layout + decoders.
//!
//! Layout source: https://github.com/raydium-io/raydium-amm/blob/master/program/src/state.rs
//! Size: 752 bytes. Pubkeys are stored as raw `[u8; 32]` to keep the struct `bytemuck::Pod`
//! without depending on `solana_sdk::Pubkey` implementing `Pod` itself.

use anyhow::{anyhow, Result};
use bytemuck::{Pod, Zeroable};
use solana_sdk::pubkey::Pubkey;

pub const AMM_INFO_LEN: usize = 752;

type RawPubkey = [u8; 32];

#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Fees {
    pub min_separate_numerator: u64,
    pub min_separate_denominator: u64,
    pub trade_fee_numerator: u64,
    pub trade_fee_denominator: u64,
    pub pnl_numerator: u64,
    pub pnl_denominator: u64,
    pub swap_fee_numerator: u64,
    pub swap_fee_denominator: u64,
}

#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct StateData {
    pub need_take_pnl_coin: u64,
    pub need_take_pnl_pc: u64,
    pub total_pnl_pc: u64,
    pub total_pnl_coin: u64,
    pub pool_open_time: u64,
    pub padding: [u64; 2],
    pub orderbook_to_init_time: u64,
    pub swap_coin_in_amount: u128,
    pub swap_pc_out_amount: u128,
    pub swap_acc_pc_fee: u64,
    pub swap_pc_in_amount: u128,
    pub swap_coin_out_amount: u128,
    pub swap_acc_coin_fee: u64,
}

#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct AmmInfo {
    pub status: u64,
    pub nonce: u64,
    pub order_num: u64,
    pub depth: u64,
    pub coin_decimals: u64,
    pub pc_decimals: u64,
    pub state: u64,
    pub reset_flag: u64,
    pub min_size: u64,
    pub vol_max_cut_ratio: u64,
    pub amount_wave: u64,
    pub coin_lot_size: u64,
    pub pc_lot_size: u64,
    pub min_price_multiplier: u64,
    pub max_price_multiplier: u64,
    pub sys_decimal_value: u64,
    pub fees: Fees,
    pub state_data: StateData,

    pub coin_vault: RawPubkey,
    pub pc_vault: RawPubkey,
    pub coin_vault_mint: RawPubkey,
    pub pc_vault_mint: RawPubkey,
    pub lp_mint: RawPubkey,
    pub open_orders: RawPubkey,
    pub market: RawPubkey,
    pub market_program: RawPubkey,
    pub target_orders: RawPubkey,

    pub padding1: [u64; 8],

    pub amm_owner: RawPubkey,
    pub lp_amount: u64,
    pub client_order_id: u64,
    pub recent_epoch: u64,
    pub padding2: u64,
}

/// Zero-copy decode. Returns an error if `data.len()` is not exactly the expected size.
pub fn decode_amm_info(data: &[u8]) -> Result<&AmmInfo> {
    if data.len() != AMM_INFO_LEN {
        return Err(anyhow!(
            "expected {} bytes for AmmInfo, got {}",
            AMM_INFO_LEN,
            data.len()
        ));
    }
    bytemuck::try_from_bytes(data).map_err(|e| anyhow!("AmmInfo cast: {e:?}"))
}

// Pubkey accessors — copying out of the packed struct, never taking a reference.
impl AmmInfo {
    pub fn coin_vault(&self) -> Pubkey {
        Pubkey::new_from_array(self.coin_vault)
    }
    pub fn pc_vault(&self) -> Pubkey {
        Pubkey::new_from_array(self.pc_vault)
    }
    pub fn coin_mint(&self) -> Pubkey {
        Pubkey::new_from_array(self.coin_vault_mint)
    }
    pub fn pc_mint(&self) -> Pubkey {
        Pubkey::new_from_array(self.pc_vault_mint)
    }
    pub fn lp_mint(&self) -> Pubkey {
        Pubkey::new_from_array(self.lp_mint)
    }
    pub fn open_orders(&self) -> Pubkey {
        Pubkey::new_from_array(self.open_orders)
    }
    pub fn market(&self) -> Pubkey {
        Pubkey::new_from_array(self.market)
    }
    pub fn target_orders(&self) -> Pubkey {
        Pubkey::new_from_array(self.target_orders)
    }

    pub fn coin_decimals(&self) -> u8 {
        self.coin_decimals as u8
    }
    pub fn pc_decimals(&self) -> u8 {
        self.pc_decimals as u8
    }
    pub fn lp_amount(&self) -> u64 {
        self.lp_amount
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn struct_sizes() {
        assert_eq!(size_of::<Fees>(), 64);
        assert_eq!(size_of::<StateData>(), 144);
        assert_eq!(size_of::<AmmInfo>(), AMM_INFO_LEN);
    }
}
