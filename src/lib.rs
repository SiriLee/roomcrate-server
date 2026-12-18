//! RoomCrate server library.

pub mod admin;
pub mod api;
pub mod app;
pub mod auth;
pub mod cli;
pub mod clock;
pub mod config;
pub mod context;
pub mod error;
pub mod http_util;
pub mod logging;
pub mod model;
pub mod net;
pub mod rate_limit;
pub mod state;
pub mod store;
pub mod validation;
pub mod web;

/// Crate version reported by the CLI.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::VERSION;

    #[test]
    fn version_is_not_empty() {
        assert!(!VERSION.is_empty());
    }
}
