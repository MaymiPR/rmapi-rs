//! The reMarkable sync 1.5 formats and library model, and a client for the reMarkable cloud and self-hosted clouds
//! such as rmfakecloud. The `rmapi` command line (crate `rmapi-cli`) is built on it.
//!
//! - [`sync`]: index blobs ([`sync::index`]), the mirrored library ([`sync::Tree`]) and committing a new root
//!   ([`sync::Tree::commit`]) through any store that implements [`sync::Remote`].
//! - [`document`]: `.metadata` and `.content` as JSON that keeps the fields it does not know.
//! - [`upload`] and [`download`]: the files of a new document, and `.rmdoc` archives.
//! - [`lines`] and [`export`]: `.rm` pages of versions 3, 5 and 6, and the PDF with what was drawn, with the
//!   [`fonts`] typed text is set in and the page [`templates`] drawn under notebook pages. [`lines::set_markdown`]
//!   writes the typed text of a page from Markdown.
//! - [`ink`]: the strokes of a page read out, moved between the forms of a document, and written into a layer.
//! - [`filetree`]: folders, paths and patterns over the mirrored library.
//!
//! The default `net` feature adds the HTTP client (`transport`), the config file (`config`), sign-in and the
//! cached library (`Session`), and the changes the command line makes (`ops`). Without it, a program brings its own
//! store by implementing [`sync::Remote`], as a self-hosted cloud does over its blob storage.

#![warn(missing_docs)]

#[cfg(feature = "net")]
pub mod config;
pub mod document;
pub mod download;
pub mod error;
pub mod export;
pub mod filetree;
pub mod fonts;
pub mod ink;
pub mod lines;
#[cfg(feature = "net")]
pub mod ops;
#[cfg(feature = "net")]
pub mod session;
pub mod sync;
pub mod templates;
#[cfg(feature = "net")]
pub mod token;
#[cfg(feature = "net")]
pub mod transport;
pub mod upload;

pub use error::{Error, Result};
#[cfg(feature = "net")]
pub use session::{Session, SessionOptions};

/// The version of this crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
