use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub rpc: RpcConfig,
    #[serde(default)]
    pub wallet: WalletConfig,
    #[serde(default)]
    pub ui: UiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcConfig {
    pub http_url: String,
    #[serde(default)]
    pub ws_url: Option<String>,
    #[serde(default)]
    pub grpc_url: Option<String>,
    #[serde(default)]
    pub grpc_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletConfig {
    #[serde(default = "default_wallet_kind")]
    pub default: String,
    #[serde(default)]
    pub keypair_path: Option<PathBuf>,
    #[serde(default)]
    pub turnkey: Option<TurnkeyConfig>,
}

impl Default for WalletConfig {
    fn default() -> Self {
        Self {
            default: default_wallet_kind(),
            keypair_path: None,
            turnkey: None,
        }
    }
}

/// Turnkey credentials block. `api_private_key` is sensitive — prefer
/// `api_private_key_path` (file on disk with mode 0600) or the env var
/// `DEFIBOARD_TURNKEY_API_PRIVATE_KEY` over inlining it here.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TurnkeyConfig {
    #[serde(default)]
    pub api_public_key: Option<String>,
    #[serde(default)]
    pub api_private_key: Option<String>,
    #[serde(default)]
    pub api_private_key_path: Option<PathBuf>,
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub private_key_id: Option<String>,
    #[serde(default)]
    pub public_key: Option<String>,
    #[serde(default)]
    pub api_base_url: Option<String>,
}

fn default_wallet_kind() -> String {
    "memory".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    #[serde(default = "default_refresh_ms")]
    pub refresh_ms: u64,
    #[serde(default = "default_theme")]
    pub theme: String,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            refresh_ms: default_refresh_ms(),
            theme: default_theme(),
        }
    }
}

fn default_refresh_ms() -> u64 {
    1000
}

fn default_theme() -> String {
    "dark".to_string()
}

impl Config {
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|p| p.join("defiboard").join("config.toml"))
    }

    /// Layered load:
    ///  1. start from hardcoded fallback (public mainnet, no keypair)
    ///  2. overlay Solana CLI config.yml (RPC + keypair_path)
    ///  3. overlay defiboard config.toml (if it exists)
    ///
    /// The defiboard config "wins" for shared fields — it's the user's
    /// explicit override channel. We still pick up Solana CLI as a strong
    /// default so defiboard works out of the box on any machine where
    /// `solana config get` is already configured.
    pub fn load_or_default(path: Option<&Path>) -> crate::Result<Self> {
        let mut cfg = Self::fallback();

        // Layer 2: Solana CLI config.yml
        if let Some(sol_cli) = crate::solana_cli::SolanaCliConfig::load()? {
            if let Some(url) = sol_cli.json_rpc_url {
                cfg.rpc.http_url = url;
            }
            if let Some(ws) = sol_cli.websocket_url {
                cfg.rpc.ws_url = Some(ws);
            }
            if let Some(kp) = sol_cli.keypair_path {
                cfg.wallet.keypair_path = Some(kp);
            }
        }

        // Layer 3: defiboard config.toml (explicit override)
        let p = match path {
            Some(p) => p.to_path_buf(),
            None => match Self::default_path() {
                Some(p) => p,
                None => return Ok(cfg),
            },
        };
        if p.exists() {
            let raw = std::fs::read_to_string(&p)?;
            let user_cfg: Config = toml::from_str(&raw)
                .map_err(|e| crate::Error::Config(format!("parse {}: {e}", p.display())))?;
            cfg = user_cfg.overlay_onto(cfg);
        }

        Ok(cfg)
    }

    /// Merge `self` on top of `base`. Non-default fields in `self` override
    /// `base`'s. Used to layer the user's `~/.config/defiboard/config.toml`
    /// on top of whatever Solana CLI gave us.
    fn overlay_onto(self, base: Self) -> Self {
        let fallback_http = Self::fallback().rpc.http_url;
        Self {
            rpc: RpcConfig {
                http_url: if self.rpc.http_url == fallback_http {
                    base.rpc.http_url
                } else {
                    self.rpc.http_url
                },
                ws_url: self.rpc.ws_url.or(base.rpc.ws_url),
                grpc_url: self.rpc.grpc_url.or(base.rpc.grpc_url),
                grpc_token: self.rpc.grpc_token.or(base.rpc.grpc_token),
            },
            wallet: WalletConfig {
                default: self.wallet.default,
                keypair_path: self.wallet.keypair_path.or(base.wallet.keypair_path),
                turnkey: self.wallet.turnkey.or(base.wallet.turnkey),
            },
            ui: self.ui,
        }
    }

    /// Public mainnet — no API key, rate-limited. Used as last resort.
    pub fn fallback() -> Self {
        Self {
            rpc: RpcConfig {
                http_url: "https://api.mainnet-beta.solana.com".to_string(),
                ws_url: Some("wss://api.mainnet-beta.solana.com".to_string()),
                grpc_url: None,
                grpc_token: None,
            },
            wallet: WalletConfig::default(),
            ui: UiConfig::default(),
        }
    }
}
