//! defiboard-passkey-gateway
//!
//! Browser-mediated passkey login for defiboard signing.
//!
//! ## Architecture
//!
//! This crate ships **two things**:
//!
//! 1. A library (`defiboard_passkey_gateway`) used by the main `defiboard` CLI
//!    to read sessions out of the system keyring and construct signers from
//!    them.
//! 2. A binary (`defiboard-passkey-gateway`) that the main CLI shells out to
//!    when the user wants to log in. The binary spins up a tiny localhost
//!    HTTP server, opens a browser to a provider's hosted login page, waits
//!    for the redirect-back, exchanges the auth code for a session, writes
//!    the session into the keyring, and exits.
//!
//! ## Why split into a separate process
//!
//! - Pulls all the web dependencies (axum, webbrowser) out of the hot
//!   `defiboard` CLI path. Faster startup, smaller core binary.
//! - Lets the gateway swap providers without touching the rest.
//! - Sessions live in the OS keyring, so coordination between the two
//!   processes happens via that, not IPC.
//!
//! ## What this crate is NOT
//!
//! - It does not implement WebAuthn itself. Provider's hosted login pages do
//!   that — they run in the user's browser.
//! - It does not store any Solana private key locally. The key stays in the
//!   provider's HSM. We only store short-lived session credentials.

pub mod auth_state;
pub mod browser;
pub mod provider;
pub mod providers;
pub mod server;
pub mod session;
pub mod signer;
pub mod store;

pub use auth_state::AuthState;
pub use provider::{Provider, ProviderId};
pub use session::Session;
pub use signer::session_wallet;
pub use store::SessionStore;
