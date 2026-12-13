//! Bounded local telemetry. Aggregate collection needs no open detail view.
#![forbid(unsafe_code)]

mod hub;
mod registry;
mod trace;
pub use hub::*;
pub use registry::*;
pub use trace::*;
