//! Events that drive the TUI main loop.

use anyhow::Error;
use crossterm::event::KeyEvent;

#[derive(Debug)]
pub enum AppEvent {
    /// Keyboard input from crossterm.
    Key(KeyEvent),
    /// Periodic tick for time-based UI updates (cursor blink, "x sec ago" labels).
    Tick,
    /// Background fetcher delivered fresh portfolio data.
    PortfolioReady(Result<crate::data::PortfolioView, Error>),
    /// Background fetcher delivered fresh CLMM positions.
    PositionsReady(Result<crate::data::PositionsView, Error>),
    /// Background fetcher delivered fresh activity (recent tx signatures).
    ActivityReady(Result<crate::data::ActivityView, Error>),
    /// A user-typed pool address has been resolved.
    PoolReady(Result<crate::data::PoolDetail, Error>),
}
