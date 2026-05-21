use crate::model::{TokenBalance, WalletSnapshot};
use crate::Result;
use serde_json::Value;
use solana_account_decoder::UiAccountData;
use solana_rpc_client::nonblocking::rpc_client::RpcClient;
use solana_rpc_client_api::request::TokenAccountsFilter;
use solana_sdk::commitment_config::CommitmentConfig;
use solana_sdk::pubkey::Pubkey;
use std::sync::Arc;

#[derive(Clone)]
pub struct DefiboardRpc {
    inner: Arc<RpcClient>,
}

impl DefiboardRpc {
    pub fn new(url: impl Into<String>) -> Self {
        let inner = RpcClient::new_with_commitment(url.into(), CommitmentConfig::confirmed());
        Self {
            inner: Arc::new(inner),
        }
    }

    pub fn inner(&self) -> &RpcClient {
        &self.inner
    }

    pub async fn get_sol_balance(&self, owner: &Pubkey) -> Result<u64> {
        Ok(self.inner.get_balance(owner).await?)
    }

    pub async fn get_token_accounts(&self, owner: &Pubkey) -> Result<Vec<TokenBalance>> {
        let accounts = self
            .inner
            .get_token_accounts_by_owner(owner, TokenAccountsFilter::ProgramId(spl_token::ID))
            .await?;

        let mut out = Vec::with_capacity(accounts.len());
        for keyed in accounts {
            let parsed = match keyed.account.data {
                UiAccountData::Json(parsed) => parsed,
                _ => continue,
            };
            let info: &Value = match parsed.parsed.get("info") {
                Some(v) => v,
                None => continue,
            };
            let mint = info
                .get("mint")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let token_amount: &Value = match info.get("tokenAmount") {
                Some(v) => v,
                None => continue,
            };
            let ui_amount = token_amount
                .get("uiAmount")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let decimals = token_amount
                .get("decimals")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u8;

            if ui_amount == 0.0 {
                continue;
            }

            out.push(TokenBalance {
                mint,
                ata: keyed.pubkey,
                ui_amount,
                decimals,
                symbol: None,
            });
        }
        Ok(out)
    }

    pub async fn snapshot_wallet(&self, owner: &Pubkey) -> Result<WalletSnapshot> {
        let (sol, tokens) =
            futures::try_join!(self.get_sol_balance(owner), self.get_token_accounts(owner))?;
        Ok(WalletSnapshot {
            owner: owner.to_string(),
            sol_lamports: sol,
            tokens,
        })
    }
}
