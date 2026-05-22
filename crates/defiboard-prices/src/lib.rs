//! defiboard-prices
//!
//! Jupiter Price API V2 client with a small in-memory cache.

use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

const JUPITER_PRICE_V3: &str = "https://api.jup.ag/price/v3";
const CACHE_TTL: Duration = Duration::from_secs(5);
/// Jupiter v3 returns 414 around ~50 mints in the query string.
const BATCH: usize = 50;

#[derive(Debug, Clone)]
pub struct PriceQuote {
    pub price_usd: f64,
    pub fetched_at: Instant,
}

#[derive(Clone)]
pub struct PriceSource {
    http: reqwest::Client,
    cache: Arc<RwLock<HashMap<String, PriceQuote>>>,
}

impl PriceSource {
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .expect("reqwest client"),
            cache: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Fetch USD prices for a batch of mint addresses. Results are cached for 5s.
    pub async fn prices_usd(&self, mints: &[String]) -> anyhow::Result<HashMap<String, f64>> {
        if mints.is_empty() {
            return Ok(HashMap::new());
        }

        let now = Instant::now();
        let mut out = HashMap::new();
        let mut to_fetch = Vec::new();

        {
            let cache = self.cache.read().await;
            for m in mints {
                match cache.get(m) {
                    Some(q) if now.duration_since(q.fetched_at) < CACHE_TTL => {
                        out.insert(m.clone(), q.price_usd);
                    }
                    _ => to_fetch.push(m.clone()),
                }
            }
        }

        if to_fetch.is_empty() {
            return Ok(out);
        }

        let mut cache = self.cache.write().await;
        let chunks: Vec<_> = to_fetch.chunks(BATCH).collect();
        for (i, chunk) in chunks.iter().enumerate() {
            if i > 0 {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            let url = format!("{}?ids={}", JUPITER_PRICE_V3, chunk.join(","));
            let resp = match self.http.get(&url).send().await {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!(error = %e, "jupiter request failed; skipping chunk");
                    continue;
                }
            };
            let resp = match resp.error_for_status() {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!(error = %e, "jupiter non-2xx; skipping chunk");
                    continue;
                }
            };
            let body = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    tracing::warn!(error = %e, "jupiter read body failed");
                    continue;
                }
            };
            let entries: HashMap<String, Option<JupiterEntry>> = match serde_json::from_str(&body) {
                Ok(j) => j,
                Err(e) => {
                    tracing::warn!(error = %e, body = %&body[..body.len().min(200)], "jupiter decode failed");
                    continue;
                }
            };
            for (mint, entry) in entries {
                let Some(entry) = entry else { continue };
                let Some(price) = entry.usd_price else {
                    continue;
                };
                out.insert(mint.clone(), price);
                cache.insert(
                    mint,
                    PriceQuote {
                        price_usd: price,
                        fetched_at: now,
                    },
                );
            }
        }

        Ok(out)
    }
}

impl Default for PriceSource {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Deserialize)]
struct JupiterEntry {
    #[serde(rename = "usdPrice", default)]
    usd_price: Option<f64>,
}
