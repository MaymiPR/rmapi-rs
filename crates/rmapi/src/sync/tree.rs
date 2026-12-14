//! The local copy of the library: every document's index rows, `.metadata` and `.content`, mirrored from the server
//! and cached on disk so the next run fetches only what changed.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use super::Remote;
use super::index::{Entry, Index, Schema};
use crate::document::{Content, Metadata};
use crate::error::{Error, Result};

/// Bumped when the cache layout changes; an old cache is then ignored.
const CACHE_VERSION: u32 = 1;

/// One document or folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    /// The row in the root index.
    pub entry: Entry,
    /// The rows of the document's own index.
    pub files: Vec<Entry>,
    /// The parsed `.metadata`.
    pub metadata: Metadata,
    /// The parsed `.content`; `None` when the document has none or it cannot be parsed.
    #[serde(default)]
    pub content: Option<Content>,
}

impl Doc {
    /// The document id.
    pub fn id(&self) -> &str {
        &self.entry.id
    }

    /// The file row whose id ends with `suffix` (for example `.metadata`).
    pub fn file(&self, suffix: &str) -> Option<&Entry> {
        self.files.iter().find(|f| f.id.ends_with(suffix))
    }

    /// The sum of the file sizes, which is what the tablet writes in the root row.
    pub fn files_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Fetches a document's index and the `.metadata` and `.content` files that differ from `previous`.
    fn fetch(remote: &dyn Remote, entry: &Entry, previous: Option<&Doc>) -> Result<Doc> {
        let index = Index::parse(&remote.get_blob(&entry.hash, &format!("{}.docSchema", entry.id))?)
            .map_err(|e| Error::Format(format!("document {}: {e}", entry.id)))?;
        let mut doc = Doc {
            entry: entry.clone(),
            files: index.entries,
            metadata: previous.map(|p| p.metadata.clone()).unwrap_or_default(),
            content: previous.and_then(|p| p.content.clone()),
        };
        doc.files.sort_by(|a, b| a.id.cmp(&b.id));
        let unchanged = |f: &Entry| previous.and_then(|p| p.file(&ext_of(&f.id))).is_some_and(|o| o.hash == f.hash);
        let mut has_content = false;
        for f in &doc.files.clone() {
            if f.id.ends_with(".metadata") {
                if !unchanged(f) || previous.is_none() {
                    let data = remote.get_blob(&f.hash, &f.id)?;
                    doc.metadata = Metadata::parse(&data).map_err(|e| Error::Format(format!("{}: {e}", f.id)))?;
                }
            } else if f.id.ends_with(".content") {
                has_content = true;
                if !unchanged(f) || doc.content.is_none() {
                    let data = remote.get_blob(&f.hash, &f.id)?;
                    // A broken .content does not hide the document; it only loses its tags and pages.
                    doc.content = match Content::parse(&data) {
                        Ok(c) => Some(c),
                        Err(e) => {
                            log::warn!("cannot parse {}: {e}", f.id);
                            None
                        }
                    };
                }
            }
        }
        if !has_content {
            doc.content = None;
        }
        Ok(doc)
    }
}

fn ext_of(id: &str) -> String {
    id.rsplit_once('.').map(|(_, e)| format!(".{e}")).unwrap_or_default()
}

/// The whole library as of one root.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Tree {
    /// The cache layout version; set by [`Tree::save`].
    #[serde(default)]
    pub cache_version: u32,
    /// The root hash this copy matches.
    pub hash: String,
    /// The root generation this copy matches.
    pub generation: i64,
    /// The schema of the root index on the server.
    pub schema: Schema,
    /// Sorted by id.
    pub docs: Vec<Doc>,
}

impl Tree {
    /// Loads the cache; a missing, old or broken cache is an empty tree.
    pub fn load(path: &Path) -> Tree {
        let Ok(data) = std::fs::read(path) else { return Tree::default() };
        match serde_json::from_slice::<Tree>(&data) {
            Ok(t) if t.cache_version == CACHE_VERSION => t,
            Ok(_) => {
                log::info!("old tree cache, reading the library again");
                Tree::default()
            }
            Err(e) => {
                log::warn!("broken tree cache ({e}), reading the library again");
                Tree::default()
            }
        }
    }

    /// Saves the cache atomically.
    pub fn save(&mut self, path: &Path) -> Result<()> {
        self.cache_version = CACHE_VERSION;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// The document or folder with this id.
    pub fn doc(&self, id: &str) -> Option<&Doc> {
        self.docs.binary_search_by(|d| d.id().cmp(id)).ok().map(|i| &self.docs[i])
    }

    /// The document or folder with this id, for changing.
    pub fn doc_mut(&mut self, id: &str) -> Option<&mut Doc> {
        self.docs.binary_search_by(|d| d.id().cmp(id)).ok().map(|i| &mut self.docs[i])
    }

    /// Makes this tree match the server. Fetches only documents whose hash changed. Returns true when something did.
    pub fn mirror(&mut self, remote: &dyn Remote, concurrency: usize) -> Result<bool> {
        let root = remote.get_root()?;
        if root.hash.is_empty() {
            let changed = !self.docs.is_empty() || !self.hash.is_empty();
            log::info!("empty cloud");
            self.docs.clear();
            self.hash.clear();
            self.generation = root.generation;
            if let Some(s) = root.schema_version.and_then(|v| Schema::parse(&v.to_string())) {
                self.schema = s;
            }
            return Ok(changed);
        }
        if root.hash == self.hash {
            self.generation = root.generation;
            return Ok(false);
        }
        let index = Index::parse(&remote.get_blob(&root.hash, "root.docSchema")?)
            .map_err(|e| Error::Format(format!("library root: {e}")))?;

        let mut previous: HashMap<String, Doc> = self.docs.drain(..).map(|d| (d.entry.id.clone(), d)).collect();
        let mut docs = Vec::with_capacity(index.entries.len());
        let mut jobs = Vec::new();
        for e in index.entries {
            match previous.remove(&e.id) {
                Some(mut d) if d.entry.hash == e.hash => {
                    d.entry = e;
                    docs.push(d);
                }
                old => jobs.push((e, old)),
            }
        }
        log::info!("{} documents unchanged, {} to fetch", docs.len(), jobs.len());
        docs.extend(fetch_all(remote, jobs, concurrency.max(1))?);
        docs.sort_by(|a, b| a.entry.id.cmp(&b.entry.id));
        self.docs = docs;
        self.hash = root.hash;
        self.generation = root.generation;
        self.schema = index.schema;
        Ok(true)
    }
}

fn fetch_all(remote: &dyn Remote, jobs: Vec<(Entry, Option<Doc>)>, concurrency: usize) -> Result<Vec<Doc>> {
    if jobs.is_empty() {
        return Ok(Vec::new());
    }
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let results: Mutex<Vec<Result<Doc>>> = Mutex::new(Vec::with_capacity(jobs.len()));
    std::thread::scope(|s| {
        for _ in 0..concurrency.min(jobs.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= jobs.len() || failed.load(Ordering::Relaxed) {
                        break;
                    }
                    let (entry, old) = &jobs[i];
                    let r = Doc::fetch(remote, entry, old.as_ref());
                    if r.is_err() {
                        failed.store(true, Ordering::Relaxed);
                    }
                    results.lock().expect("results lock").push(r);
                }
            });
        }
    });
    results.into_inner().expect("results lock").into_iter().collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sync::index::{DOC_TYPE, sha256_hex};
    use crate::sync::memory::MemoryRemote;

    /// Stores a document on `remote` the way the tablet does and returns its root row.
    pub(crate) fn put_doc(remote: &MemoryRemote, id: &str, metadata: &str, content: Option<&str>) -> Entry {
        let mut files = vec![Entry::for_file(&format!("{id}.metadata"), metadata.as_bytes())];
        remote.insert(&files[0].hash, metadata.as_bytes());
        if let Some(c) = content {
            let e = Entry::for_file(&format!("{id}.content"), c.as_bytes());
            remote.insert(&e.hash, c.as_bytes());
            files.push(e);
        }
        let size = files.iter().map(|f| f.size).sum();
        let n = files.len() as u32;
        let (bytes, hash) = Index::serialize(Schema::V3, &mut files).unwrap();
        remote.insert(&hash, &bytes);
        Entry { hash, kind: DOC_TYPE.into(), id: id.into(), subfiles: n, size }
    }

    pub(crate) fn put_root(remote: &MemoryRemote, schema: Schema, mut rows: Vec<Entry>) -> String {
        let (bytes, hash) = Index::serialize(schema, &mut rows).unwrap();
        remote.insert(&hash, &bytes);
        remote.set_root(&hash);
        hash
    }

    pub(crate) fn meta(name: &str, kind: &str, parent: &str) -> String {
        format!(
            r#"{{"visibleName":"{name}","type":"{kind}","parent":"{parent}","lastModified":"1700000000000","createdTime":"1","new":false}}"#
        )
    }

    #[test]
    fn mirrors_and_fetches_only_changes() {
        let r = MemoryRemote::new();
        let a = put_doc(&r, "a", &meta("A", "CollectionType", ""), Some("{}"));
        let b = put_doc(&r, "b", &meta("B", "DocumentType", "a"), Some(r#"{"tags":[{"name":"t"}]}"#));
        put_root(&r, Schema::V3, vec![a.clone(), b]);

        let mut t = Tree::default();
        assert!(t.mirror(&r, 4).unwrap());
        assert_eq!(t.docs.len(), 2);
        assert_eq!(t.schema, Schema::V3);
        assert_eq!(t.doc("b").unwrap().metadata.visible_name(), "B");
        assert_eq!(t.doc("b").unwrap().content.as_ref().unwrap().tags(), ["t"]);
        assert!(!t.mirror(&r, 4).unwrap());

        // b is renamed by someone else: only b is fetched again.
        let b2 = put_doc(&r, "b", &meta("B2", "DocumentType", "a"), Some(r#"{"tags":[{"name":"t"}]}"#));
        put_root(&r, Schema::V4, vec![a, b2]);
        r.state.lock().unwrap().blobs.retain(|_, v| !v.starts_with(br#"{"visibleName":"A""#));
        assert!(t.mirror(&r, 4).unwrap());
        assert_eq!(t.doc("b").unwrap().metadata.visible_name(), "B2");
        assert_eq!(t.doc("a").unwrap().metadata.visible_name(), "A");
        assert_eq!(t.schema, Schema::V4);
    }

    #[test]
    fn empty_cloud() {
        let r = MemoryRemote::new();
        let mut t = Tree::default();
        assert!(!t.mirror(&r, 1).unwrap());
        assert!(t.docs.is_empty());
    }

    #[test]
    fn a_missing_blob_is_an_error() {
        let r = MemoryRemote::new();
        let a = put_doc(&r, "a", &meta("A", "CollectionType", ""), None);
        r.state.lock().unwrap().blobs.remove(&a.hash);
        put_root(&r, Schema::V3, vec![a]);
        assert!(Tree::default().mirror(&r, 2).is_err());
    }

    #[test]
    fn cache_round_trip() {
        let r = MemoryRemote::new();
        let a = put_doc(&r, "a", &meta("A", "CollectionType", ""), Some("{\"x\":1}"));
        put_root(&r, Schema::V3, vec![a]);
        let mut t = Tree::default();
        t.mirror(&r, 1).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("tree.json");
        t.save(&p).unwrap();
        let back = Tree::load(&p);
        assert_eq!(back.hash, t.hash);
        assert_eq!(back.docs, t.docs);
        std::fs::write(&p, b"garbage").unwrap();
        assert!(Tree::load(&p).docs.is_empty());
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }
}
