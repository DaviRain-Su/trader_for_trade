//! Turnkey signer backend.
//!
//! IMPORTANT — what this is and isn't:
//!
//! - **What it is**: API-key authentication against Turnkey. Your Solana
//!   private key lives inside Turnkey's HSM and never touches this machine.
//!   Each `sign_message` call round-trips to Turnkey's API, where the request
//!   is authenticated with a P-256 "stamper" keypair you generated in
//!   Turnkey's dashboard.
//!
//! - **What it isn't**: A passkey / WebAuthn UX. There's no fingerprint or
//!   browser pop-up. Implementing real passkey-on-tap signing requires a
//!   browser layer (WebAuthn is a browser API) which is a separate project.
//!
//! ## Credentials
//!
//! Five strings, all generated in your Turnkey dashboard:
//!
//! - `api_public_key` — P-256 public key of your "API stamper" (hex)
//! - `api_private_key` — matching P-256 private key (hex). **Sensitive.**
//! - `organization_id` — your Turnkey org UUID
//! - `private_key_id` — UUID of the Solana key inside Turnkey
//! - `public_key` — that Solana key's base58 pubkey (used for tx building)
//!
//! Read in order of priority:
//!  1. CLI flags (not implemented here — caller passes a `TurnkeyCreds`)
//!  2. Environment: `DEFIBOARD_TURNKEY_API_PUBLIC_KEY` etc.
//!  3. Config file `[wallet.turnkey]` section
//!
//! For `api_private_key`, also accepts `api_private_key_path` (a file path
//! containing the hex string) so the secret isn't required to live in your
//! shell history or toml.

use crate::Wallet;
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use solana_keychain::turnkey::{TurnkeySigner, TurnkeySignerConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TurnkeyCreds {
    pub api_public_key: String,
    pub api_private_key: String,
    pub organization_id: String,
    pub private_key_id: String,
    pub public_key: String,
    #[serde(default)]
    pub api_base_url: Option<String>,
}

impl TurnkeyCreds {
    /// Load creds from environment variables. Returns `Ok(None)` if no
    /// `DEFIBOARD_TURNKEY_*` env vars are set at all; returns `Err` if some are
    /// set but the required set is incomplete.
    pub fn from_env() -> Result<Option<Self>> {
        use std::env;
        let any_set = [
            "DEFIBOARD_TURNKEY_API_PUBLIC_KEY",
            "DEFIBOARD_TURNKEY_API_PRIVATE_KEY",
            "DEFIBOARD_TURNKEY_API_PRIVATE_KEY_PATH",
            "DEFIBOARD_TURNKEY_ORGANIZATION_ID",
            "DEFIBOARD_TURNKEY_PRIVATE_KEY_ID",
            "DEFIBOARD_TURNKEY_PUBLIC_KEY",
        ]
        .iter()
        .any(|k| env::var(k).is_ok());

        if !any_set {
            return Ok(None);
        }

        let api_public_key = env::var("DEFIBOARD_TURNKEY_API_PUBLIC_KEY")
            .context("DEFIBOARD_TURNKEY_API_PUBLIC_KEY missing")?;
        let api_private_key = match env::var("DEFIBOARD_TURNKEY_API_PRIVATE_KEY") {
            Ok(v) => v,
            Err(_) => {
                let p = env::var("DEFIBOARD_TURNKEY_API_PRIVATE_KEY_PATH")
                    .context("set DEFIBOARD_TURNKEY_API_PRIVATE_KEY or DEFIBOARD_TURNKEY_API_PRIVATE_KEY_PATH")?;
                read_secret_file(Path::new(&p))?
            }
        };
        let organization_id = env::var("DEFIBOARD_TURNKEY_ORGANIZATION_ID")
            .context("DEFIBOARD_TURNKEY_ORGANIZATION_ID missing")?;
        let private_key_id = env::var("DEFIBOARD_TURNKEY_PRIVATE_KEY_ID")
            .context("DEFIBOARD_TURNKEY_PRIVATE_KEY_ID missing")?;
        let public_key = env::var("DEFIBOARD_TURNKEY_PUBLIC_KEY")
            .context("DEFIBOARD_TURNKEY_PUBLIC_KEY missing")?;
        let api_base_url = env::var("DEFIBOARD_TURNKEY_API_BASE_URL").ok();

        Ok(Some(Self {
            api_public_key,
            api_private_key,
            organization_id,
            private_key_id,
            public_key,
            api_base_url,
        }))
    }

    pub fn validate(&self) -> Result<()> {
        for (name, val) in [
            ("api_public_key", &self.api_public_key),
            ("api_private_key", &self.api_private_key),
            ("organization_id", &self.organization_id),
            ("private_key_id", &self.private_key_id),
            ("public_key", &self.public_key),
        ] {
            if val.trim().is_empty() {
                return Err(anyhow!("turnkey creds: {name} is empty"));
            }
        }
        Ok(())
    }
}

/// Helper for resolving an `api_private_key_path` config option into the actual
/// hex string. Trims trailing whitespace (matches what `solana-keygen` and
/// similar dump).
pub fn read_secret_file(path: &Path) -> Result<String> {
    let s = std::fs::read_to_string(path)
        .with_context(|| format!("read turnkey private key from {}", path.display()))?;
    Ok(s.trim().to_string())
}

/// Resolve an optional inline value with an optional file fallback.
/// Returns `Err` if neither is set.
pub fn resolve_inline_or_file(
    inline: Option<&str>,
    file_path: Option<&PathBuf>,
    label: &str,
) -> Result<String> {
    if let Some(s) = inline {
        if !s.trim().is_empty() {
            return Ok(s.to_string());
        }
    }
    if let Some(p) = file_path {
        return read_secret_file(p);
    }
    Err(anyhow!(
        "{label}: neither inline value nor file path provided"
    ))
}

/// Build a `Wallet` backed by a Turnkey-managed Solana key.
pub fn make_wallet(creds: TurnkeyCreds) -> Result<Wallet> {
    creds.validate()?;
    let config = TurnkeySignerConfig {
        api_public_key: creds.api_public_key,
        api_private_key: creds.api_private_key,
        organization_id: creds.organization_id,
        private_key_id: creds.private_key_id,
        public_key: creds.public_key,
        api_base_url: creds.api_base_url,
        http_client_config: None,
    };
    let signer = TurnkeySigner::from_config(config)
        .map_err(|e| anyhow!("TurnkeySigner::from_config: {e:?}"))?;
    Ok(Wallet::Signing(Arc::new(signer)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::sync::Mutex;

    // Env vars are process-global. Serialize these tests so they don't race.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    // Helper: temporarily clear all DEFIBOARD_TURNKEY_* vars so tests are
    // hermetic regardless of the dev's shell.
    fn clear_env() {
        for k in [
            "DEFIBOARD_TURNKEY_API_PUBLIC_KEY",
            "DEFIBOARD_TURNKEY_API_PRIVATE_KEY",
            "DEFIBOARD_TURNKEY_API_PRIVATE_KEY_PATH",
            "DEFIBOARD_TURNKEY_ORGANIZATION_ID",
            "DEFIBOARD_TURNKEY_PRIVATE_KEY_ID",
            "DEFIBOARD_TURNKEY_PUBLIC_KEY",
            "DEFIBOARD_TURNKEY_API_BASE_URL",
        ] {
            env::remove_var(k);
        }
    }

    #[test]
    fn from_env_returns_none_when_nothing_set() {
        let _g = ENV_LOCK.lock().unwrap();
        clear_env();
        let r = TurnkeyCreds::from_env().expect("no env, no error");
        assert!(r.is_none());
    }

    #[test]
    fn from_env_errors_when_partial() {
        let _g = ENV_LOCK.lock().unwrap();
        clear_env();
        env::set_var("DEFIBOARD_TURNKEY_API_PUBLIC_KEY", "pub");
        // Other 4 missing.
        let r = TurnkeyCreds::from_env();
        assert!(r.is_err(), "partial env should error: {r:?}");
        clear_env();
    }

    #[test]
    fn from_env_succeeds_when_all_set_inline() {
        let _g = ENV_LOCK.lock().unwrap();
        clear_env();
        env::set_var("DEFIBOARD_TURNKEY_API_PUBLIC_KEY", "pub");
        env::set_var("DEFIBOARD_TURNKEY_API_PRIVATE_KEY", "priv");
        env::set_var("DEFIBOARD_TURNKEY_ORGANIZATION_ID", "org");
        env::set_var("DEFIBOARD_TURNKEY_PRIVATE_KEY_ID", "pk_id");
        env::set_var(
            "DEFIBOARD_TURNKEY_PUBLIC_KEY",
            "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i",
        );
        let r = TurnkeyCreds::from_env().expect("ok");
        let c = r.expect("creds present");
        assert_eq!(c.api_public_key, "pub");
        assert_eq!(c.api_private_key, "priv");
        clear_env();
    }

    #[test]
    fn from_env_reads_private_key_from_file() {
        let _g = ENV_LOCK.lock().unwrap();
        clear_env();
        let tmp = std::env::temp_dir().join("dfb_turnkey_test.key");
        std::fs::write(&tmp, "hex_private_value\n").unwrap();
        env::set_var("DEFIBOARD_TURNKEY_API_PUBLIC_KEY", "pub");
        env::set_var(
            "DEFIBOARD_TURNKEY_API_PRIVATE_KEY_PATH",
            tmp.to_str().unwrap(),
        );
        env::set_var("DEFIBOARD_TURNKEY_ORGANIZATION_ID", "org");
        env::set_var("DEFIBOARD_TURNKEY_PRIVATE_KEY_ID", "pk_id");
        env::set_var(
            "DEFIBOARD_TURNKEY_PUBLIC_KEY",
            "8uAPC2UxiBjKmUksVVwUA6q4RctiXkgSAsovBR39cd1i",
        );
        let c = TurnkeyCreds::from_env().expect("ok").expect("creds");
        assert_eq!(c.api_private_key, "hex_private_value");
        let _ = std::fs::remove_file(&tmp);
        clear_env();
    }

    #[test]
    fn validate_rejects_blanks() {
        let c = TurnkeyCreds {
            api_public_key: "pub".into(),
            api_private_key: "".into(),
            organization_id: "org".into(),
            private_key_id: "pk".into(),
            public_key: "wallet".into(),
            api_base_url: None,
        };
        let r = c.validate();
        assert!(r.is_err());
        assert!(r.unwrap_err().to_string().contains("api_private_key"));
    }
}
