//! The sync 1.5 document store: a content-addressed blob store whose root index lists every document.

pub mod index;
pub mod memory;
pub mod tree;
pub mod write;

pub use index::{Entry, Index, Schema};
pub use tree::{Doc, Tree};

use crate::error::Result;
use crate::transport::{RootInfo, Transport};

/// What the tree needs from a server. [`Transport`] talks to a real one; [`memory::MemoryRemote`] is one in memory
/// for tests.
pub trait Remote: Sync {
    fn get_root(&self) -> Result<RootInfo>;
    /// Returns the new generation, or [`crate::Error::WrongGeneration`] when `generation` is no longer current.
    fn put_root(&self, hash: &str, generation: i64, broadcast: bool) -> Result<i64>;
    fn get_blob(&self, hash: &str, filename: &str) -> Result<Vec<u8>>;
    fn put_blob(&self, hash: &str, filename: &str, data: &[u8]) -> Result<()>;
}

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
