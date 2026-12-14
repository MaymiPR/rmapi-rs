//! The sync 1.5 document store: a content-addressed blob store whose root index lists every document.

pub mod diff;
pub mod index;
pub mod memory;
pub mod tree;
pub mod write;

pub use diff::{Changes, DocChange, diff};
pub use index::{Entry, Index, Schema};
pub use tree::{Doc, Tree};

use serde::Deserialize;

use crate::error::Result;
#[cfg(feature = "net")]
use crate::transport::Transport;

/// The state of the library root on the server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RootInfo {
    /// The hash of the root index blob; empty when the library is empty.
    #[serde(default)]
    pub hash: String,
    /// The root generation; a write must name the generation it was based on.
    #[serde(default)]
    pub generation: i64,
    /// The index schema the server stores, when it says.
    #[serde(default, rename = "schemaVersion")]
    pub schema_version: Option<i64>,
}

/// A server's blob store and library root: all the [`Tree`] needs from a server.
///
/// The store is content addressed: a blob is a file stored under its hash, and the root is one pointer (a hash and a
/// generation counter) at the root index blob. `transport::Transport` (feature `net`) talks to the reMarkable cloud,
/// [`memory::MemoryRemote`] is one in memory for tests, and another server implements this trait over its own store.
/// Writers go through [`Tree::commit`], which uploads blobs first and moves the root last, so a reader never sees a
/// root whose blobs are missing. Methods take `&self` and may be called from several threads at once.
///
/// Errors: [`crate::Error::Status`] for a refusal or a missing blob (a missing blob is status 404),
/// [`crate::Error::WrongGeneration`] only from `put_root`, and any other variant for a transport failure.
pub trait Remote: Sync {
    /// Reads the current root: its hash, generation and schema.
    fn get_root(&self) -> Result<RootInfo>;
    /// Points the root at the index blob `hash`, which must already be stored, and returns the new generation.
    ///
    /// `generation` is the generation the caller read. When it is no longer current the root stays as it is and the
    /// result is [`crate::Error::WrongGeneration`], so the caller can mirror again and retry; the check and the write
    /// are one atomic step. `broadcast` asks the server to tell the user's other clients that the library changed
    /// (the tablets then sync); a server with no such channel ignores it. A server may refuse a root with
    /// [`crate::Error::Status`] 400; [`Tree::commit`] then writes the root again as schema 4.
    fn put_root(&self, hash: &str, generation: i64, broadcast: bool) -> Result<i64>;
    /// Reads the blob stored under `hash`. `filename` names the file for the server and does not change the content.
    fn get_blob(&self, hash: &str, filename: &str) -> Result<Vec<u8>>;
    /// Stores `data` under `hash` (the SHA-256 or hash of hashes the caller computed). Storing the same blob twice is
    /// not an error.
    fn put_blob(&self, hash: &str, filename: &str, data: &[u8]) -> Result<()>;
}

#[cfg(feature = "net")]
impl Remote for Transport {
    fn get_root(&self) -> Result<RootInfo> {
        Transport::get_root(self)
    }
    fn put_root(&self, hash: &str, generation: i64, broadcast: bool) -> Result<i64> {
        Transport::put_root(self, hash, generation, broadcast)
    }
    fn get_blob(&self, hash: &str, filename: &str) -> Result<Vec<u8>> {
        Transport::get_blob(self, hash, filename)
    }
    fn put_blob(&self, hash: &str, filename: &str, data: &[u8]) -> Result<()> {
        Transport::put_blob(self, hash, filename, data)
    }
}

impl<T: Remote + Send> Remote for std::sync::Arc<T> {
    fn get_root(&self) -> Result<RootInfo> {
        (**self).get_root()
    }
    fn put_root(&self, hash: &str, generation: i64, broadcast: bool) -> Result<i64> {
        (**self).put_root(hash, generation, broadcast)
    }
    fn get_blob(&self, hash: &str, filename: &str) -> Result<Vec<u8>> {
        (**self).get_blob(hash, filename)
    }
    fn put_blob(&self, hash: &str, filename: &str, data: &[u8]) -> Result<()> {
        (**self).put_blob(hash, filename, data)
    }
}
