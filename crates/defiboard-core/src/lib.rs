//! defiboard-core
//!
//! Protocol-agnostic primitives: RPC client, domain models, config loading.

pub mod config;
pub mod error;
pub mod model;
pub mod rpc;
pub mod solana_cli;

pub use error::{Error, Result};
