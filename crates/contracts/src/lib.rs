//! Original, toolkit-neutral contracts for BurstPeer.
//!
//! An accepted command is pending until a terminal operation event. Values carry
//! units and missing data carries a reason. No engine implementation is implied.
#![forbid(unsafe_code)]

mod command;
mod error;
mod identity;
mod model;
mod port;

pub use command::*;
pub use error::*;
pub use identity::*;
pub use model::*;
pub use port::*;

/// Incompatible wire changes require a new major schema version.
pub const SCHEMA_VERSION: u32 = 1;
