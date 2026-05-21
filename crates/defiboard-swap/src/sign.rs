//! Sign a Jupiter-built VersionedTransaction with a `solana-keychain`
//! `SolanaSigner` and send/track confirmation via our RPC.

use anyhow::{anyhow, Context, Result};
use base64::Engine;
use defiboard_core::rpc::DefiboardRpc;
use solana_keychain::SolanaSigner;
use solana_sdk::commitment_config::CommitmentConfig;
use solana_sdk::signature::Signature;
use solana_sdk::transaction::VersionedTransaction;
use std::time::{Duration, Instant};

/// Decode the base64 transaction from Jupiter, replace its (placeholder)
/// signatures with one from `signer`, and return the signed `VersionedTransaction`.
///
/// We sign the serialized `VersionedMessage` (`tx.message.serialize()`), which is the
/// canonical message bytes for Solana — `sign_message` on `SolanaSigner` returns an
/// Ed25519 signature over those exact bytes.
pub async fn sign_versioned_transaction(
    swap_tx_b64: &str,
    signer: &(dyn SolanaSigner + Send + Sync),
) -> Result<VersionedTransaction> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(swap_tx_b64)
        .context("base64 decode swap transaction")?;
    let mut tx: VersionedTransaction =
        bincode::deserialize(&raw).context("bincode decode VersionedTransaction")?;

    let signer_pubkey = signer.pubkey();

    // Find the slot that corresponds to our signer's pubkey in the message's
    // static account keys. Jupiter places the user as the first signer (account 0)
    // but we look it up properly.
    let static_keys = tx.message.static_account_keys();
    let signer_index = static_keys
        .iter()
        .position(|k| *k == signer_pubkey)
        .ok_or_else(|| {
            anyhow!(
                "signer {signer_pubkey} not in transaction account list \
                 (Jupiter built this for a different user)"
            )
        })?;
    let num_required_sigs = tx.message.header().num_required_signatures as usize;
    if signer_index >= num_required_sigs {
        return Err(anyhow!(
            "signer slot {signer_index} is beyond required-signatures range \
             (0..{num_required_sigs}); this account isn't a signer"
        ));
    }

    let msg_bytes = tx.message.serialize();
    let sig: Signature = signer
        .sign_message(&msg_bytes)
        .await
        .map_err(|e| anyhow!("signer.sign_message: {e:?}"))?;

    // Ensure signatures vec is sized for the header.
    if tx.signatures.len() < num_required_sigs {
        tx.signatures
            .resize(num_required_sigs, Signature::default());
    }
    tx.signatures[signer_index] = sig;

    Ok(tx)
}

#[derive(Debug, Clone)]
pub enum SendStatus {
    Confirmed {
        signature: Signature,
        slot: u64,
    },
    Failed {
        signature: Signature,
        err: String,
    },
    Expired {
        signature: Signature,
    },
}

/// Send the signed transaction and poll for confirmation until either
/// confirmed/failed or the block height passes `last_valid_block_height`.
pub async fn send_and_confirm(
    rpc: &DefiboardRpc,
    tx: &VersionedTransaction,
    last_valid_block_height: u64,
) -> Result<SendStatus> {
    use solana_rpc_client_api::config::RpcSendTransactionConfig;

    let cfg = RpcSendTransactionConfig {
        skip_preflight: false,
        preflight_commitment: Some(CommitmentConfig::confirmed().commitment),
        max_retries: Some(3),
        ..Default::default()
    };

    let sig = rpc
        .inner()
        .send_transaction_with_config(tx, cfg)
        .await
        .context("send_transaction")?;

    tracing::info!(%sig, "submitted, polling for confirmation");

    let start = Instant::now();
    let timeout = Duration::from_secs(90);
    loop {
        if start.elapsed() > timeout {
            return Ok(SendStatus::Expired { signature: sig });
        }

        // Check signature status.
        let statuses = rpc
            .inner()
            .get_signature_statuses(&[sig])
            .await
            .context("get_signature_statuses")?;
        if let Some(Some(s)) = statuses.value.first() {
            if let Some(err) = &s.err {
                return Ok(SendStatus::Failed {
                    signature: sig,
                    err: format!("{err:?}"),
                });
            }
            if s.confirmation_status.is_some() {
                return Ok(SendStatus::Confirmed {
                    signature: sig,
                    slot: s.slot,
                });
            }
        }

        // Bail out early if the blockhash has expired.
        let current_height = rpc
            .inner()
            .get_block_height()
            .await
            .unwrap_or(u64::MAX);
        if current_height > last_valid_block_height {
            return Ok(SendStatus::Expired { signature: sig });
        }

        tokio::time::sleep(Duration::from_millis(800)).await;
    }
}
