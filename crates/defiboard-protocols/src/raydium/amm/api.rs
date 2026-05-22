//! Raydium v3 public API client (read-only).
//!
//! Endpoint we use: `GET https://api-v3.raydium.io/pools/info/lps?lps=<csv>`.
//! Pass a comma-separated list of LP mint addresses, get back the pool that
//! issued each one. The response carries enough metadata (reserves, TVL,
//! total LP supply, price-per-LP) that we don't need to crack open the pool
//! state on-chain for the basic "what's your LP worth" question — saves an
//! RPC round-trip per pool.

use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use std::time::Duration;

const POOLS_INFO_LPS: &str = "https://api-v3.raydium.io/pools/info/lps";
/// API rejects URLs over a few KB. With 44-char mints + `,` separators, ~50
/// mints per request stays well under any cap.
const BATCH: usize = 50;

#[derive(Debug, Clone, Deserialize)]
pub struct ApiPool {
    /// AMM pool account address (e.g. `58oQChx4…` for SOL-USDC).
    pub id: String,
    /// Pool type: `Standard` (= AMM v4), `Concentrated` (= CLMM), etc.
    #[serde(rename = "type")]
    pub pool_type: String,
    #[serde(rename = "programId")]
    pub program_id: String,

    #[serde(rename = "mintA")]
    pub mint_a: ApiMint,
    #[serde(rename = "mintB")]
    pub mint_b: ApiMint,
    #[serde(rename = "lpMint")]
    pub lp_mint: ApiMint,

    /// price = how many `mintB` per 1 `mintA` (e.g. USDC per SOL).
    #[serde(default)]
    pub price: Option<f64>,
    /// Reserves in HUMAN (decimals-applied) units.
    #[serde(rename = "mintAmountA", default)]
    pub mint_amount_a: Option<f64>,
    #[serde(rename = "mintAmountB", default)]
    pub mint_amount_b: Option<f64>,
    /// Whole-pool TVL in USD, per Raydium's own pricing.
    #[serde(default)]
    pub tvl: Option<f64>,
    /// USD price of one (decimals-applied) LP token.
    #[serde(rename = "lpPrice", default)]
    pub lp_price: Option<f64>,
    /// Total LP supply, decimals-applied.
    #[serde(rename = "lpAmount", default)]
    pub lp_amount: Option<f64>,
    /// Fee rate as a fraction (0.0025 = 25 bps).
    #[serde(rename = "feeRate", default)]
    pub fee_rate: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiMint {
    pub address: String,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    pub decimals: u8,
    #[serde(rename = "logoURI", default)]
    pub logo_uri: Option<String>,
}

#[derive(Deserialize)]
struct ApiEnvelope {
    success: bool,
    data: Vec<Option<ApiPool>>,
    #[serde(default)]
    msg: Option<String>,
}

/// Look up which Raydium pools issued the given LP token mints.
///
/// Returns ONLY mints that are real Raydium LP tokens. Unknown mints (user's
/// non-LP holdings) are silently dropped from the response.
pub async fn lookup_pools_by_lp_mints(
    http: &reqwest::Client,
    lp_mints: &[String],
) -> Result<Vec<ApiPool>> {
    let mut out = Vec::new();
    for chunk in lp_mints.chunks(BATCH) {
        let url = format!("{POOLS_INFO_LPS}?lps={}", chunk.join(","));
        let resp = http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("raydium api: GET {url}"))?
            .error_for_status()
            .context("raydium api non-2xx")?;
        let env: ApiEnvelope = resp.json().await.context("decode raydium api body")?;
        if !env.success {
            return Err(anyhow!(
                "raydium api success=false: {}",
                env.msg.unwrap_or_default()
            ));
        }
        for p in env.data.into_iter().flatten() {
            out.push(p);
        }
    }
    Ok(out)
}

/// Default HTTP client tuned for Raydium API calls.
pub fn default_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("reqwest client")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Real-shape sample of the API response, captured 2026-05-18.
    /// Keep in sync with `crates/defiboard-protocols/tests/fixtures/`
    /// only if we need to evolve the schema — for the test below, the inline
    /// fixture is enough.
    fn sample_response() -> serde_json::Value {
        json!({
            "id": "test-req-id",
            "success": true,
            "data": [
                {
                    "type": "Standard",
                    "programId": "675kPX9MHTjS2zt1qfr1NYHuzeLXfQM9H24wFSUt1Mp8",
                    "id": "58oQChx4yWmvKdwLLZzBi4ChoCc2fqCUWBkwMihLYQo2",
                    "mintA": {
                        "chainId": 101,
                        "address": "So11111111111111111111111111111111111111112",
                        "programId": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
                        "symbol": "WSOL",
                        "name": "Wrapped SOL",
                        "decimals": 9,
                    },
                    "mintB": {
                        "chainId": 101,
                        "address": "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
                        "programId": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
                        "symbol": "USDC",
                        "name": "USD Coin",
                        "decimals": 6,
                    },
                    "lpMint": {
                        "chainId": 101,
                        "address": "8HoQnePLqPj4M7PUDzfw8e3Ymdwgc7NLGnaTUapubyvu",
                        "programId": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
                        "symbol": "SOL-USDC",
                        "name": "Raydium LP Token V4 (SOL-USDC)",
                        "decimals": 9,
                    },
                    "price": 84.33,
                    "mintAmountA": 44480.05,
                    "mintAmountB": 3751332.89,
                    "feeRate": 0.0025,
                    "tvl": 7501924.66,
                    "lpPrice": 181.20,
                    "lpAmount": 41399.98,
                },
                null
            ]
        })
    }

    #[test]
    fn decodes_response_drops_nulls() {
        let env: ApiEnvelope = serde_json::from_value(sample_response()).unwrap();
        assert!(env.success);
        let pools: Vec<ApiPool> = env.data.into_iter().flatten().collect();
        assert_eq!(pools.len(), 1);
        let p = &pools[0];
        assert_eq!(p.id, "58oQChx4yWmvKdwLLZzBi4ChoCc2fqCUWBkwMihLYQo2");
        assert_eq!(
            p.lp_mint.address,
            "8HoQnePLqPj4M7PUDzfw8e3Ymdwgc7NLGnaTUapubyvu"
        );
        assert_eq!(p.mint_a.symbol.as_deref(), Some("WSOL"));
        assert_eq!(p.mint_b.symbol.as_deref(), Some("USDC"));
        assert_eq!(p.lp_mint.decimals, 9);
        assert!(p.lp_price.unwrap_or(0.0) > 0.0);
    }

    #[test]
    fn handles_unknown_lp_mint_returning_null() {
        // The API returns `null` in `data` array for unknown mints.
        let env: ApiEnvelope = serde_json::from_value(json!({
            "id": "x", "success": true, "data": [null, null]
        }))
        .unwrap();
        let pools: Vec<ApiPool> = env.data.into_iter().flatten().collect();
        assert_eq!(pools.len(), 0);
    }
}
