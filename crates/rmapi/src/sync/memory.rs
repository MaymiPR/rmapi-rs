//! A server in memory, for tests of code that syncs.

use std::collections::HashMap;
use std::sync::Mutex;

use super::Remote;
use crate::error::{Error, Result};
use crate::sync::RootInfo;

/// Blobs and a root, guarded by a mutex. Records every blob upload and root write.
#[derive(Default)]
pub struct MemoryRemote {
    /// The recorded state.
    pub state: Mutex<MemoryState>,
}

/// What a [`MemoryRemote`] holds and records.
#[derive(Default)]
pub struct MemoryState {
    /// Blobs by hash.
    pub blobs: HashMap<String, Vec<u8>>,
    /// The current root.
    pub root: RootInfo,
    /// Every accepted root write as (hash, new generation).
    pub root_writes: Vec<(String, i64)>,
    /// Every blob upload as (hash, filename).
    pub uploads: Vec<(String, String)>,
    /// Root writes to refuse with a wrong generation before accepting one.
    pub refuse_root_writes: u32,
    /// Root writes refused because the body was a schema 3 root (as the reMarkable cloud does).
    pub refuse_schema_3_roots: bool,
}

impl MemoryRemote {
    /// An empty server with an empty root at generation 0.
    pub fn new() -> MemoryRemote {
        MemoryRemote::default()
    }

    /// The blob stored under `hash`, if any.
    pub fn blob(&self, hash: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().blobs.get(hash).cloned()
    }

    /// The current root.
    pub fn root(&self) -> RootInfo {
        self.state.lock().unwrap().root.clone()
    }

    /// Stores a blob directly, as another client would.
    pub fn insert(&self, hash: &str, data: &[u8]) {
        self.state.lock().unwrap().blobs.insert(hash.to_string(), data.to_vec());
    }

    /// Moves the root directly, as another client would.
    pub fn set_root(&self, hash: &str) {
        let mut s = self.state.lock().unwrap();
        s.root.hash = hash.to_string();
        s.root.generation += 1;
    }
}

impl Remote for MemoryRemote {
    fn get_root(&self) -> Result<RootInfo> {
        Ok(self.state.lock().unwrap().root.clone())
    }

    fn put_root(&self, hash: &str, generation: i64, _broadcast: bool) -> Result<i64> {
        let mut s = self.state.lock().unwrap();
        if s.refuse_root_writes > 0 {
            s.refuse_root_writes -= 1;
            s.root.generation += 1;
            return Err(Error::WrongGeneration);
        }
        if generation != s.root.generation {
            return Err(Error::WrongGeneration);
        }
        if s.refuse_schema_3_roots && s.blobs.get(hash).is_some_and(|b| b.starts_with(b"3\n")) {
            return Err(Error::Status {
                method: "PUT".into(),
                url: "root".into(),
                status: 400,
                detail: ": invalid root schema".into(),
            });
        }
        if !s.blobs.contains_key(hash) {
            return Err(Error::Status {
                method: "PUT".into(),
                url: "root".into(),
                status: 400,
                detail: ": missing root blob".into(),
            });
        }
        s.root.hash = hash.to_string();
        s.root.generation += 1;
        let g = s.root.generation;
        s.root_writes.push((hash.to_string(), g));
        Ok(g)
    }

    fn get_blob(&self, hash: &str, filename: &str) -> Result<Vec<u8>> {
        self.state.lock().unwrap().blobs.get(hash).cloned().ok_or_else(|| Error::Status {
            method: "GET".into(),
            url: format!("{hash} ({filename})"),
            status: 404,
            detail: String::new(),
        })
    }

    fn put_blob(&self, hash: &str, filename: &str, data: &[u8]) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.blobs.insert(hash.to_string(), data.to_vec());
        s.uploads.push((hash.to_string(), filename.to_string()));
        Ok(())
    }
}
