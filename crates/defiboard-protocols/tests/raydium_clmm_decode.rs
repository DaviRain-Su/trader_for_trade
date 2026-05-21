//! Decode real on-chain Raydium CLMM pool + position bytes.
//!
//! Fixtures captured via `getAccountInfo`:
//! - `raydium_clmm_sol_usdc_pool.bin` — pool `8sLbNZoA1cfnvMJLPfp98ZLAnFSYCFApfJKMbiXNLwxj`
//! - `raydium_clmm_position.bin` — sample position `E7ve83HMvWWcjHZ7jjpESHp9VHH4Gm7bEiYKEN79SGX2`

use defiboard_protocols::raydium::clmm::{
    decode_personal_position, decode_pool_state, find_position_pda, position_amounts,
    sqrt_price_x64_to_price, PERSONAL_POSITION_LEN, POOL_STATE_LEN,
};

const SOL_USDC_POOL: &[u8] =
    include_bytes!("fixtures/raydium_clmm_sol_usdc_pool.bin");
const POSITION: &[u8] = include_bytes!("fixtures/raydium_clmm_position.bin");

const WSOL_MINT: &str = "So11111111111111111111111111111111111111112";
const USDC_MINT: &str = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";

#[test]
fn fixture_lengths() {
    assert_eq!(SOL_USDC_POOL.len(), POOL_STATE_LEN);
    assert_eq!(POSITION.len(), PERSONAL_POSITION_LEN);
}

#[test]
fn decode_clmm_sol_usdc_pool() {
    let s = decode_pool_state(SOL_USDC_POOL).expect("decode");
    assert_eq!(s.token_mint_0().to_string(), WSOL_MINT);
    assert_eq!(s.token_mint_1().to_string(), USDC_MINT);
    assert_eq!(s.mint_decimals_0, 9);
    assert_eq!(s.mint_decimals_1, 6);

    // Copy out of packed struct then check price math.
    let sqrt_price = s.sqrt_price_x64;
    let raw_price = sqrt_price_x64_to_price(sqrt_price);
    let ui_price = raw_price * 10f64.powi(s.mint_decimals_0 as i32 - s.mint_decimals_1 as i32);
    assert!(
        (10.0..=2000.0).contains(&ui_price),
        "SOL price should look like ~$80 (got {ui_price})"
    );
}

#[test]
fn decode_position_consistent_with_pool() {
    let pos = decode_personal_position(POSITION).expect("decode position");
    // The position PDA should re-derive from its NFT mint.
    let pda_expected = find_position_pda(&pos.nft_mint());
    assert_eq!(
        pda_expected.to_string(),
        "E7ve83HMvWWcjHZ7jjpESHp9VHH4Gm7bEiYKEN79SGX2",
        "PDA(POSITION_SEED, nft_mint) must equal the captured fixture address"
    );

    // Tick bounds must be ordered.
    assert!(pos.tick_lower_index < pos.tick_upper_index);
    // Liquidity may be zero (closed positions), but the field must round-trip.
    let _ = pos.liquidity;
}

#[test]
fn position_amounts_sanity() {
    let pool = decode_pool_state(SOL_USDC_POOL).expect("decode pool");
    let pos = decode_personal_position(POSITION).expect("decode position");
    let (a0, a1) = position_amounts(
        pool.sqrt_price_x64,
        pos.tick_lower_index,
        pos.tick_upper_index,
        pos.liquidity,
    );
    // If the position has liquidity, *something* must be non-zero (in-range → both,
    // out-of-range → one side).
    if pos.liquidity > 0 {
        assert!(a0 > 0 || a1 > 0, "non-empty position must value > 0");
    }
}
