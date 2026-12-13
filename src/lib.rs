//! A client for the reMarkable cloud and for self-hosted clouds such as rmfakecloud.
//!
//! [`Session`] signs in and mirrors the library; [`filetree::FileTree`] gives it paths. The `rmapi` binary is a
//! command line and shell on top of this library.

pub mod annotate;
pub mod config;
pub mod document;
pub mod download;
pub mod error;
pub mod filetree;
pub mod lines;
pub mod ops;
pub mod session;
pub mod sync;
pub mod token;
pub mod transport;
pub mod upload;

pub use error::{Error, Result};
pub use session::{Session, SessionOptions};

/// The version of this crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
