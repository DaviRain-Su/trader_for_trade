//! The GUI data layer lives in the shared `defiboard-data` crate; this module
//! just re-exports it so `crate::data::*` paths keep working.

pub use defiboard_data::*;
