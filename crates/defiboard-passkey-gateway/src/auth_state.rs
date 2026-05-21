//! Tracks an in-flight login attempt — what state nonce we issued, what
//! `LoginRequest` we built, and where the eventual `AuthResult` should be
//! delivered.

use crate::provider::{AuthResult, LoginRequest};
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::sync::Mutex;

/// Shared between the axum server (handlers) and the main task waiting on the
/// callback. The handler fills in the result; `wait_for_callback` reads it.
pub struct AuthState {
    /// State nonce we generated. Must match the callback's `state` query param.
    pub state: String,
    /// The original login request — handlers need `callback_url` and `state`
    /// to validate.
    pub request: LoginRequest,
    /// One-shot delivery from the callback handler to the waiting main task.
    /// Wrapped in Mutex+Option because Sender::send takes self by value.
    sender: Mutex<Option<oneshot::Sender<anyhow::Result<AuthResult>>>>,
}

impl AuthState {
    pub fn new(
        state: String,
        request: LoginRequest,
    ) -> (Arc<Self>, oneshot::Receiver<anyhow::Result<AuthResult>>) {
        let (tx, rx) = oneshot::channel();
        let inner = Arc::new(Self {
            state,
            request,
            sender: Mutex::new(Some(tx)),
        });
        (inner, rx)
    }

    /// Called by the callback handler exactly once. After this, subsequent
    /// callback hits are ignored.
    pub async fn deliver(&self, result: anyhow::Result<AuthResult>) -> bool {
        let mut slot = self.sender.lock().await;
        if let Some(tx) = slot.take() {
            let _ = tx.send(result);
            true
        } else {
            false
        }
    }
}
