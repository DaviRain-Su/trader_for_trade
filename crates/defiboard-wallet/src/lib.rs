//! defiboard-wallet
//!
//! Wallet abstraction built on `solana-keychain`. Provides:
//! - `Wallet::Watch(pubkey)` — read-only address, no signing.
//! - `Wallet::Signing(Box<dyn SolanaSigner>)` — full signing via keychain backend.

use solana_keychain::SolanaSigner;
use solana_sdk::pubkey::Pubkey;
use std::sync::Arc;

pub mod memory;
pub mod resolve;
pub mod turnkey;

#[derive(Clone)]
pub enum Wallet {
    Watch(Pubkey),
    Signing(Arc<dyn SolanaSigner + Send + Sync>),
}

impl Wallet {
    pub fn pubkey(&self) -> Pubkey {
        match self {
            Wallet::Watch(p) => *p,
            Wallet::Signing(s) => s.pubkey(),
        }
    }

    pub fn can_sign(&self) -> bool {
        matches!(self, Wallet::Signing(_))
    }

    pub fn watch(pubkey: Pubkey) -> Self {
        Wallet::Watch(pubkey)
    }
}

impl std::fmt::Debug for Wallet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wallet::Watch(p) => write!(f, "Wallet::Watch({p})"),
            Wallet::Signing(s) => write!(f, "Wallet::Signing({})", s.pubkey()),
        }
    }
}
