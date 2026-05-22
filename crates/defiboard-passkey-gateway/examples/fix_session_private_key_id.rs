//! One-shot fix-up: rewrite the `private_key_id` field of an existing
//! Turnkey session in the macOS Keychain to be the Solana base58 pubkey
//! instead of the wallet container UUID.
//!
//! Background: the first bridge HTML stored `turnkey_private_key_id =
//! walletId` (a UUID). solana-keychain uses that field as Turnkey's
//! `signWith`, which expects the wallet ACCOUNT's address. The newer bridge
//! HTML stores the address; this script patches sessions saved before that
//! fix without forcing the user to redo the passkey ceremony.
//!
//! Usage: cargo run --example fix_session_private_key_id -p defiboard-passkey-gateway

use defiboard_passkey_gateway::{provider::ProviderId, SessionStore};

fn main() -> anyhow::Result<()> {
    let label = "default";
    let mut s = SessionStore::load(ProviderId::Turnkey, label)?;
    println!("Before:");
    println!("  solana_pubkey: {}", s.solana_pubkey);
    println!("  private_key_id (in creds): {}", s.creds["private_key_id"]);

    // Force private_key_id to equal the Solana pubkey.
    s.creds["private_key_id"] = serde_json::Value::String(s.solana_pubkey.clone());

    SessionStore::save(&s)?;

    let reread = SessionStore::load(ProviderId::Turnkey, label)?;
    println!("\nAfter:");
    println!("  solana_pubkey: {}", reread.solana_pubkey);
    println!(
        "  private_key_id (in creds): {}",
        reread.creds["private_key_id"]
    );
    println!("\nFixed. Re-run `defiboard swap --backend session …`.");
    Ok(())
}
