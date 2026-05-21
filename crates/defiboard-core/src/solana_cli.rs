//! Read Solana CLI's `~/.config/solana/cli/config.yml`.
//!
//! Why: Solana CLI users already have RPC endpoint + keypair_path configured
//! there. Honoring that file means defiboard works "for free" on any machine
//! where `solana config get` already works. Saves users from re-configuring
//! the same things in `defiboard`'s own config.
//!
//! Precedence layering (caller's responsibility):
//!   1. CLI flag explicit override (e.g. `--keypair`)
//!   2. ~/.config/defiboard/config.toml — defiboard-specific overrides
//!   3. ~/.config/solana/cli/config.yml — source of truth for shared fields
//!   4. Hardcoded defaults
//!
//! We deliberately do NOT use a full YAML library. Solana CLI's config is a
//! flat key:value document with no nesting we care about (the `address_labels`
//! block is the only nested part, and we ignore it). A tiny line-by-line
//! parser avoids dragging serde_yaml (which is unmaintained) or its forks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct SolanaCliConfig {
    pub json_rpc_url: Option<String>,
    pub websocket_url: Option<String>,
    pub keypair_path: Option<PathBuf>,
    pub commitment: Option<String>,
}

impl SolanaCliConfig {
    /// `~/.config/solana/cli/config.yml`, matching `solana config get`.
    pub fn default_path() -> Option<PathBuf> {
        dirs::home_dir().map(|h| {
            h.join(".config")
                .join("solana")
                .join("cli")
                .join("config.yml")
        })
    }

    /// Loads from default path. Returns `Ok(None)` if the file doesn't exist
    /// (not an error — most CI machines lack it). Returns `Err` only on
    /// permission/IO failures we can't recover from.
    pub fn load() -> crate::Result<Option<Self>> {
        let Some(path) = Self::default_path() else {
            return Ok(None);
        };
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> crate::Result<Option<Self>> {
        if !path.exists() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(path)?;
        Ok(Some(Self::parse(&raw)))
    }

    /// Parse a minimal flat YAML. Handles:
    ///   - `key: value` pairs
    ///   - quoted values (`'...'` and `"..."`)
    ///   - the empty-string idiom `''` and `""`
    ///   - leading `---` and blank lines and `#` comments
    ///   - top-level only — keys with leading indentation are treated as
    ///     belonging to a nested block (e.g. `address_labels:`) and skipped.
    pub fn parse(raw: &str) -> Self {
        let mut kv: HashMap<String, String> = HashMap::new();

        for line in raw.lines() {
            // Indented lines are children of a nested block (e.g. address_labels) — skip.
            if line.starts_with(' ') || line.starts_with('\t') {
                continue;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" {
                continue;
            }
            let Some((k, v)) = trimmed.split_once(':') else {
                continue;
            };
            let key = k.trim().to_string();
            let val = strip_quotes(v.trim());
            if val.is_empty() {
                // `address_labels:` (open block, no value) lands here; we just drop it.
                continue;
            }
            kv.insert(key, val.to_string());
        }

        Self {
            json_rpc_url: kv.remove("json_rpc_url"),
            websocket_url: kv.remove("websocket_url"),
            keypair_path: kv.remove("keypair_path").map(PathBuf::from),
            commitment: kv.remove("commitment"),
        }
    }
}

fn strip_quotes(s: &str) -> &str {
    let s = s.trim();
    if (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
        || (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_solana_cli_config() {
        let raw = "---
json_rpc_url: https://davirai-mainnet-e3c9.mainnet.rpcpool.com/abc-def
websocket_url: ''
keypair_path: /Users/x/.config/solana/id.json
address_labels:
  '11111111111111111111111111111111': System Program
commitment: confirmed
";
        let cfg = SolanaCliConfig::parse(raw);
        assert_eq!(
            cfg.json_rpc_url.as_deref(),
            Some("https://davirai-mainnet-e3c9.mainnet.rpcpool.com/abc-def")
        );
        // Empty quoted string is treated as None — that's what we want.
        assert!(cfg.websocket_url.is_none());
        assert_eq!(
            cfg.keypair_path.as_deref().and_then(|p| p.to_str()),
            Some("/Users/x/.config/solana/id.json")
        );
        assert_eq!(cfg.commitment.as_deref(), Some("confirmed"));
    }

    #[test]
    fn ignores_nested_block_keys() {
        let raw = "---
keypair_path: /a/b.json
address_labels:
  '11111111111111111111111111111111': System Program
  'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA': SPL Token
commitment: confirmed
";
        let cfg = SolanaCliConfig::parse(raw);
        assert_eq!(
            cfg.keypair_path.as_deref().and_then(|p| p.to_str()),
            Some("/a/b.json")
        );
        assert_eq!(cfg.commitment.as_deref(), Some("confirmed"));
    }

    #[test]
    fn handles_comments_and_blanks() {
        let raw = "
# a comment
keypair_path: /foo

# another comment
json_rpc_url: https://example.com
";
        let cfg = SolanaCliConfig::parse(raw);
        assert_eq!(cfg.json_rpc_url.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn double_quoted_values() {
        let raw = "keypair_path: \"/foo bar/id.json\"
json_rpc_url: \"https://example.com\"
";
        let cfg = SolanaCliConfig::parse(raw);
        assert_eq!(
            cfg.keypair_path.as_deref().and_then(|p| p.to_str()),
            Some("/foo bar/id.json")
        );
        assert_eq!(cfg.json_rpc_url.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn missing_file_is_not_an_error() {
        let p = std::path::PathBuf::from("/no/such/file/anywhere/config.yml");
        let r = SolanaCliConfig::load_from(&p).expect("missing → Ok(None)");
        assert!(r.is_none());
    }
}
