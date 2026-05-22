use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    // Boxed: `client_error::Error` is large and would otherwise bloat every
    // `Result<_, Error>` in the crate.
    #[error("RPC error: {0}")]
    Rpc(Box<solana_rpc_client_api::client_error::Error>),

    #[error("invalid pubkey: {0}")]
    InvalidPubkey(String),

    #[error("config error: {0}")]
    Config(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("decode error: {0}")]
    Decode(String),

    #[error("other: {0}")]
    Other(#[from] anyhow::Error),
}

impl From<solana_rpc_client_api::client_error::Error> for Error {
    fn from(e: solana_rpc_client_api::client_error::Error) -> Self {
        Error::Rpc(Box::new(e))
    }
}
