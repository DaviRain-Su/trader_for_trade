//! Memory-backed signer: loads a keypair from disk (~/.config/solana/id.json by default).

use crate::Wallet;
use anyhow::{Context, Result};
use solana_keychain::Signer;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn default_keypair_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".config").join("solana").join("id.json"))
}

pub fn load_from_file(path: &Path) -> Result<Wallet> {
    let s = path
        .to_str()
        .with_context(|| format!("keypair path is not valid utf-8: {}", path.display()))?;
    let signer = Signer::from_memory_file(s)
        .with_context(|| format!("load keypair from {}", path.display()))?;
    Ok(Wallet::Signing(Arc::new(signer)))
}

pub fn load_default() -> Result<Wallet> {
    let p = default_keypair_path().context("no home dir on this OS")?;
    load_from_file(&p)
}
