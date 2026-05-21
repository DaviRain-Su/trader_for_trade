//! Jupiter Swap API v1 client.

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const QUOTE_URL: &str = "https://api.jup.ag/swap/v1/quote";
const SWAP_URL: &str = "https://api.jup.ag/swap/v1/swap";

/// Subset of Jupiter's quote response. We carry the full JSON as `raw` because
/// the `/swap` endpoint wants the full object echoed back.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Quote {
    #[serde(rename = "inputMint")]
    pub input_mint: String,
    #[serde(rename = "outputMint")]
    pub output_mint: String,
    #[serde(rename = "inAmount")]
    pub in_amount: String,
    #[serde(rename = "outAmount")]
    pub out_amount: String,
    #[serde(rename = "otherAmountThreshold")]
    pub other_amount_threshold: String,
    #[serde(rename = "swapMode")]
    pub swap_mode: String,
    #[serde(rename = "slippageBps")]
    pub slippage_bps: u32,
    #[serde(rename = "priceImpactPct")]
    pub price_impact_pct: String,
    #[serde(rename = "routePlan", default)]
    pub route_plan: Vec<RoutePlanStep>,
    #[serde(rename = "swapUsdValue", default)]
    pub swap_usd_value: Option<String>,
    /// Everything Jupiter returned, preserved so we can echo it to `/swap`.
    #[serde(flatten)]
    pub _extra: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RoutePlanStep {
    #[serde(rename = "swapInfo")]
    pub swap_info: SwapInfo,
    #[serde(default)]
    pub percent: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SwapInfo {
    #[serde(rename = "ammKey")]
    pub amm_key: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(rename = "inputMint")]
    pub input_mint: String,
    #[serde(rename = "outputMint")]
    pub output_mint: String,
    #[serde(rename = "inAmount")]
    pub in_amount: String,
    #[serde(rename = "outAmount")]
    pub out_amount: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SwapTx {
    /// base64-encoded VersionedTransaction.
    #[serde(rename = "swapTransaction")]
    pub swap_transaction: String,
    #[serde(rename = "lastValidBlockHeight")]
    pub last_valid_block_height: u64,
    #[serde(rename = "prioritizationFeeLamports", default)]
    pub prioritization_fee_lamports: Option<u64>,
    #[serde(rename = "computeUnitLimit", default)]
    pub compute_unit_limit: Option<u32>,
    #[serde(rename = "simulationError", default)]
    pub simulation_error: Option<serde_json::Value>,
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .expect("reqwest client")
}

/// `amount` is in raw atomic units of `input_mint`.
pub async fn fetch_quote(
    input_mint: &str,
    output_mint: &str,
    amount: u64,
    slippage_bps: u32,
) -> Result<Quote> {
    let url = format!(
        "{QUOTE_URL}?inputMint={input_mint}&outputMint={output_mint}&amount={amount}&slippageBps={slippage_bps}"
    );
    let resp = http()
        .get(&url)
        .send()
        .await
        .context("jupiter quote request")?;
    let status = resp.status();
    let body = resp.text().await.context("read quote body")?;
    if !status.is_success() {
        return Err(anyhow!("jupiter quote {}: {}", status, body));
    }
    let q: Quote = serde_json::from_str(&body)
        .with_context(|| format!("decode quote body: {}", &body[..body.len().min(500)]))?;
    Ok(q)
}

/// Get a fully-built (but unsigned) versioned transaction from Jupiter.
/// `user_public_key` is the wallet that will pay + receive.
pub async fn fetch_swap_tx(quote: &Quote, user_public_key: &str) -> Result<SwapTx> {
    let body = serde_json::json!({
        "quoteResponse": quote,
        "userPublicKey": user_public_key,
        "wrapAndUnwrapSol": true,
        "dynamicComputeUnitLimit": true,
        "prioritizationFeeLamports": "auto",
    });
    let resp = http()
        .post(SWAP_URL)
        .json(&body)
        .send()
        .await
        .context("jupiter swap request")?;
    let status = resp.status();
    let body = resp.text().await.context("read swap body")?;
    if !status.is_success() {
        return Err(anyhow!("jupiter swap {}: {}", status, body));
    }
    let s: SwapTx = serde_json::from_str(&body)
        .with_context(|| format!("decode swap body: {}", &body[..body.len().min(500)]))?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_round_trips_unknown_fields() {
        // Make sure unknown fields don't break deserialization (Jupiter adds new
        // fields all the time).
        let json = r#"{
          "inputMint":"So11111111111111111111111111111111111111112",
          "outputMint":"EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
          "inAmount":"1000000000","outAmount":"85000000",
          "otherAmountThreshold":"84000000","swapMode":"ExactIn",
          "slippageBps":50,"priceImpactPct":"0",
          "routePlan":[{"swapInfo":{
            "ammKey":"AvGeFw71N5sNfV97mZ1uNrHg4yfufRicCJUrS9j2ehTX",
            "label":"Raydium",
            "inputMint":"So11111111111111111111111111111111111111112",
            "outputMint":"EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
            "inAmount":"1000000000","outAmount":"85000000"
          },"percent":100}],
          "fieldThatDoesNotExistYet":true
        }"#;
        let q: Quote = serde_json::from_str(json).expect("decode");
        assert_eq!(q.in_amount, "1000000000");
        assert_eq!(q.slippage_bps, 50);
        assert_eq!(q.route_plan.len(), 1);
        assert_eq!(q.route_plan[0].swap_info.label.as_deref(), Some("Raydium"));
    }
}
