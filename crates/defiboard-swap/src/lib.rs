//! defiboard-swap
//!
//! Thin Jupiter Swap API client + signing helpers. We delegate transaction
//! construction to Jupiter because (a) it routes across many DEXes including
//! Raydium, and (b) building Raydium V4 swap ix natively requires reading the
//! Serum market account, which is its own rabbit hole.
//!
//! All we contribute is: signing via `solana-keychain` (so the same
//! abstraction handles file keypairs / Turnkey / Privy / etc.) and sending +
//! confirming via our `DefiboardRpc`.

pub mod jupiter;
pub mod sign;

pub use jupiter::{fetch_quote, fetch_swap_tx, Quote, RoutePlanStep, SwapTx};
pub use sign::{send_and_confirm, sign_versioned_transaction, SendStatus};
