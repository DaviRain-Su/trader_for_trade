//! defiboard-tui library: the app state machine, data fetchers, events, and
//! rendering. The `defiboard-tui` binary (`main.rs`) is a thin wrapper, and the
//! snapshot tests drive these modules directly.

pub mod app;
pub mod data;
pub mod event;
pub mod ui;
