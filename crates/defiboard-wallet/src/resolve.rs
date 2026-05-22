//! Resolve a signing [`Wallet`] from config + environment for the memory and
//! turnkey backends. Shared by the CLI and GUI so the credential-precedence
//! rules live in one place. (Session-backed signing stays in the CLI, which
//! owns the passkey-gateway dependency.)

use crate::{memory, turnkey, Wallet};
use anyhow::{anyhow, Context, Result};
use defiboard_core::config::Config;
use std::path::Path;

/// Memory backend: `override_path` wins, then config `[wallet].keypair_path`,
/// then the Solana CLI default (`~/.config/solana/id.json`).
pub fn memory_wallet(cfg: &Config, override_path: Option<&Path>) -> Result<Wallet> {
    if let Some(p) = override_path {
        return memory::load_from_file(p);
    }
    if let Some(p) = cfg.wallet.keypair_path.as_ref() {
        return memory::load_from_file(p);
    }
    memory::load_default()
}

/// Turnkey backend: `DEFIBOARD_TURNKEY_*` env vars win, else the
/// `[wallet.turnkey]` config block. Env always overrides config.
pub fn turnkey_wallet(cfg: &Config) -> Result<Wallet> {
    if let Some(creds) =
        turnkey::TurnkeyCreds::from_env().context("read DEFIBOARD_TURNKEY_* env")?
    {
        return turnkey::make_wallet(creds);
    }

    let tk = cfg.wallet.turnkey.as_ref().ok_or_else(|| {
        anyhow!(
            "turnkey backend: no [wallet.turnkey] in config and no \
             DEFIBOARD_TURNKEY_* env vars set"
        )
    })?;

    let api_public_key = tk
        .api_public_key
        .clone()
        .ok_or_else(|| anyhow!("[wallet.turnkey].api_public_key required"))?;
    let api_private_key = turnkey::resolve_inline_or_file(
        tk.api_private_key.as_deref(),
        tk.api_private_key_path.as_ref(),
        "[wallet.turnkey].api_private_key{,_path}",
    )?;
    let organization_id = tk
        .organization_id
        .clone()
        .ok_or_else(|| anyhow!("[wallet.turnkey].organization_id required"))?;
    let private_key_id = tk
        .private_key_id
        .clone()
        .ok_or_else(|| anyhow!("[wallet.turnkey].private_key_id required"))?;
    let public_key = tk
        .public_key
        .clone()
        .ok_or_else(|| anyhow!("[wallet.turnkey].public_key required"))?;

    turnkey::make_wallet(turnkey::TurnkeyCreds {
        api_public_key,
        api_private_key,
        organization_id,
        private_key_id,
        public_key,
        api_base_url: tk.api_base_url.clone(),
    })
}
