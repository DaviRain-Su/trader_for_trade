use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenBalance {
    pub mint: String,
    pub ata: String,
    pub ui_amount: f64,
    pub decimals: u8,
    pub symbol: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletSnapshot {
    pub owner: String,
    pub sol_lamports: u64,
    pub tokens: Vec<TokenBalance>,
}

impl WalletSnapshot {
    pub fn sol_ui(&self) -> f64 {
        self.sol_lamports as f64 / 1_000_000_000.0
    }
}

pub fn parse_pubkey(s: &str) -> crate::Result<Pubkey> {
    s.parse::<Pubkey>()
        .map_err(|e| crate::Error::InvalidPubkey(e.to_string()))
}
