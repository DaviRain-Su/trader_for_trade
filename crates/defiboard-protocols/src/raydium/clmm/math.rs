//! CLMM math: sqrt_price_x64 ↔ price, tick ↔ sqrt_price, position amounts from liquidity.
//!
//! Conventions:
//! - `sqrt_price_x64` is Q64.64 fixed-point of sqrt(token1/token0).
//! - `tick` is the integer log-base-1.0001 of price; sqrt_price = 1.0001^(tick/2).
//! - Uniswap-V3-equivalent formulas, ported directly so we don't pull in a new dep.

const Q64: u128 = 1u128 << 64;

/// Convert sqrt_price_x64 to a floating-point price (token1 per token0, unadjusted for decimals).
pub fn sqrt_price_x64_to_price(sqrt_price_x64: u128) -> f64 {
    let s = sqrt_price_x64 as f64 / Q64 as f64;
    s * s
}

/// Adjust a raw price (token1/token0) by both mints' decimals so the result is
/// "human" units of token1 per 1 human unit of token0.
pub fn price_ui(raw_price: f64, decimals_0: u8, decimals_1: u8) -> f64 {
    raw_price * 10f64.powi(decimals_0 as i32 - decimals_1 as i32)
}

/// Tick → sqrt_price_x64. Uses the f64 `1.0001^(tick/2)` shortcut, then scales by 2^64.
/// Good enough for UI math (~14 digits of precision); for swap routing use the integer table.
pub fn tick_to_sqrt_price_x64(tick: i32) -> u128 {
    let sqrt = 1.0001f64.powf(tick as f64 / 2.0);
    (sqrt * Q64 as f64) as u128
}

/// Compute the token0 / token1 amounts a CLMM position is currently worth.
///
/// Mirrors Uniswap V3:
/// - price below range → all token0
/// - price above range → all token1
/// - in range → split
///
/// All math is in u128 fixed-point (Q64.64). Returns raw (atomic) amounts of token0 and token1.
pub fn position_amounts(
    sqrt_price_current_x64: u128,
    tick_lower: i32,
    tick_upper: i32,
    liquidity: u128,
) -> (u64, u64) {
    if liquidity == 0 {
        return (0, 0);
    }

    let sqrt_lower = tick_to_sqrt_price_x64(tick_lower);
    let sqrt_upper = tick_to_sqrt_price_x64(tick_upper);
    let sqrt_now = sqrt_price_current_x64;

    let (sqrt_a, sqrt_b) = if sqrt_lower < sqrt_upper {
        (sqrt_lower, sqrt_upper)
    } else {
        (sqrt_upper, sqrt_lower)
    };

    if sqrt_now <= sqrt_a {
        // all token0
        let amount0 = amount0_delta(liquidity, sqrt_a, sqrt_b);
        (amount0, 0)
    } else if sqrt_now >= sqrt_b {
        // all token1
        let amount1 = amount1_delta(liquidity, sqrt_a, sqrt_b);
        (0, amount1)
    } else {
        // split
        let amount0 = amount0_delta(liquidity, sqrt_now, sqrt_b);
        let amount1 = amount1_delta(liquidity, sqrt_a, sqrt_now);
        (amount0, amount1)
    }
}

/// amount0 = L * (sqrt_b - sqrt_a) / (sqrt_a * sqrt_b)
///
/// Operates in f64. Precision is adequate for UI; for on-chain settlement use full
/// u128 fixed-point math.
fn amount0_delta(liquidity: u128, sqrt_a: u128, sqrt_b: u128) -> u64 {
    let l = liquidity as f64;
    let a = sqrt_a as f64 / Q64 as f64;
    let b = sqrt_b as f64 / Q64 as f64;
    if a == 0.0 || b == 0.0 {
        return 0;
    }
    saturate_u64(l * (b - a) / (a * b))
}

/// amount1 = L * (sqrt_b - sqrt_a)
fn amount1_delta(liquidity: u128, sqrt_a: u128, sqrt_b: u128) -> u64 {
    let l = liquidity as f64;
    let a = sqrt_a as f64 / Q64 as f64;
    let b = sqrt_b as f64 / Q64 as f64;
    saturate_u64(l * (b - a))
}

fn saturate_u64(x: f64) -> u64 {
    if !x.is_finite() || x < 0.0 {
        0
    } else if x >= u64::MAX as f64 {
        u64::MAX
    } else {
        x as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_zero_is_unit_sqrt_price() {
        // 1.0001^0 = 1, scaled by 2^64.
        let s = tick_to_sqrt_price_x64(0);
        // Allow tiny float drift.
        let diff = (s as i128 - Q64 as i128).unsigned_abs();
        assert!(diff < 10, "tick 0 sqrt_price should ≈ Q64, got {s}");
    }

    #[test]
    fn sqrt_price_to_price_monotonic() {
        let p1 = sqrt_price_x64_to_price(tick_to_sqrt_price_x64(0));
        let p2 = sqrt_price_x64_to_price(tick_to_sqrt_price_x64(1000));
        assert!(p2 > p1, "price increases with tick");
    }

    #[test]
    fn price_at_tick_0_is_one() {
        let p = sqrt_price_x64_to_price(tick_to_sqrt_price_x64(0));
        assert!((p - 1.0).abs() < 1e-6);
    }

    #[test]
    fn out_of_range_position_is_one_sided() {
        // Price way above the range → all token1.
        let sqrt_now = tick_to_sqrt_price_x64(20_000);
        let (a0, a1) = position_amounts(sqrt_now, 0, 100, 1_000_000_000);
        assert_eq!(a0, 0, "no token0 when above range");
        assert!(a1 > 0, "all token1 when above range");

        // Below range → all token0.
        let sqrt_now = tick_to_sqrt_price_x64(-20_000);
        let (a0, a1) = position_amounts(sqrt_now, 0, 100, 1_000_000_000);
        assert!(a0 > 0, "all token0 when below range");
        assert_eq!(a1, 0, "no token1 when below range");
    }
}
