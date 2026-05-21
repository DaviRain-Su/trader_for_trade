//! Decode a real on-chain Raydium AMM v4 pool from saved bytes.
//!
//! Fixture is the SOL-USDC pool `58oQChx4yWmvKdwLLZzBi4ChoCc2fqCUWBkwMihLYQo2`
//! captured from mainnet via `getAccountInfo`. Re-fetch with:
//!
//! ```sh
//! curl -s -X POST https://api.mainnet-beta.solana.com \
//!     -H 'Content-Type: application/json' \
//!     -d '{"jsonrpc":"2.0","id":1,"method":"getAccountInfo","params":["58oQChx4yWmvKdwLLZzBi4ChoCc2fqCUWBkwMihLYQo2",{"encoding":"base64"}]}' \
//!   | python3 -c "import sys,json,base64; r=json.load(sys.stdin); sys.stdout.buffer.write(base64.b64decode(r['result']['value']['data'][0]))" \
//!   > crates/defiboard-protocols/tests/fixtures/raydium_sol_usdc_pool.bin
//! ```

use defiboard_protocols::raydium::amm::{decode_amm_info, AMM_INFO_LEN};

const SOL_USDC_POOL_BYTES: &[u8] = include_bytes!("fixtures/raydium_sol_usdc_pool.bin");

const WSOL_MINT: &str = "So11111111111111111111111111111111111111112";
const USDC_MINT: &str = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";

#[test]
fn fixture_is_correct_length() {
    assert_eq!(SOL_USDC_POOL_BYTES.len(), AMM_INFO_LEN);
}

#[test]
fn decode_sol_usdc_pool() {
    let info = decode_amm_info(SOL_USDC_POOL_BYTES).expect("decode");

    assert_eq!(info.coin_mint().to_string(), WSOL_MINT, "coin mint = wSOL");
    assert_eq!(info.pc_mint().to_string(), USDC_MINT, "pc mint = USDC");
    assert_eq!(info.coin_decimals(), 9, "SOL has 9 decimals");
    assert_eq!(info.pc_decimals(), 6, "USDC has 6 decimals");

    // LP mint for the SOL-USDC pool is a well-known address.
    assert_eq!(
        info.lp_mint().to_string(),
        "8HoQnePLqPj4M7PUDzfw8e3Ymdwgc7NLGnaTUapubyvu"
    );
}

#[test]
fn fees_are_sane() {
    let info = decode_amm_info(SOL_USDC_POOL_BYTES).expect("decode");
    let num = info.fees.swap_fee_numerator;
    let den = info.fees.swap_fee_denominator;
    assert!(den > 0, "swap_fee_denominator must be > 0");
    let bps = (num as f64 / den as f64) * 10_000.0;
    // Raydium AMM v4 standard fee is 25 bps. Allow a wide envelope to keep this
    // fixture-stable even if Raydium re-tunes fees.
    assert!(
        (0.0..=100.0).contains(&bps),
        "swap fee should be 0–100 bps, got {bps}"
    );
}
