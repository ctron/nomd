//! Types shared between the nomd server, CLI and (wasm) frontend.

pub mod api;
pub mod desk;
pub mod refs;
pub mod start;
pub mod text;
#[cfg(feature = "config")]
pub mod config;

/// Header that must be present on cookie-authenticated mutating requests (CSRF defense).
pub const CSRF_HEADER: &str = "x-requested-with";
pub const CSRF_VALUE: &str = "nomd";
