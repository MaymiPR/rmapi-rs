//! Changing the library: replacing a document's files, and committing a new root.
//!
//! A commit writes the root index in the schema the server already has (a schema 3 root that the server refuses is
//! written again as schema 4, which the reMarkable cloud requires), with every document's size recomputed as the
//! sum of its file sizes, the way the tablet writes it. When another client moved the root first, the tree is
//! mirrored again and the change applied again; after the last attempt the commit fails instead of reporting
//! success.

use super::Remote;
use super::index::{DOC_TYPE, Entry, Index, Schema};
use super::tree::{Doc, Tree};
use crate::document::{Content, Metadata};
use crate::error::{Error, Result};

/// How often a commit is tried when other clients keep moving the root.
pub const COMMIT_ATTEMPTS: u32 = 10;

impl Doc {
    /// A new document from its files; `<id>.metadata` must be one of them.
    pub fn from_files(remote: &dyn Remote, id: &str, files: Vec<(String, Vec<u8>)>) -> Result<Doc> {
        let mut doc = Doc {
            entry: Entry { hash: String::new(), kind: DOC_TYPE.into(), id: id.into(), subfiles: 0, size: 0 },
            files: Vec::new(),
            metadata: Metadata::default(),
            content: None,
        };
        let mut has_metadata = false;
        for (name, data) in files {
            has_metadata |= name.ends_with(".metadata");
            doc.put_file(remote, &name, &data)?;
        }
        if !has_metadata {
            return Err(Error::Invalid(format!("document {id} has no .metadata")));
        }
        doc.store_index(remote)?;
        Ok(doc)
    }

    /// Uploads `data` as the file `name` of this document, replacing a file of that name. Keeps the parsed
    /// `.metadata` and `.content` in step. Call [`Doc::store_index`] after the last change.
    pub fn put_file(&mut self, remote: &dyn Remote, name: &str, data: &[u8]) -> Result<()> {
        let entry = Entry::for_file(name, data);
        remote.put_blob(&entry.hash, name, data)?;
        if name.ends_with(".metadata") {
            self.metadata = Metadata::parse(data).map_err(|e| Error::Format(format!("{name}: {e}")))?;
        } else if name.ends_with(".content") {
            self.content = Content::parse(data).ok();
        }
        match self.files.iter_mut().find(|f| f.id == name) {
            Some(f) => *f = entry,
            None => self.files.push(entry),
        }
        Ok(())
    }

    /// Changes the `.metadata` with `change`, sets `lastModified` and raises `version`, and uploads it. Every other
    /// field stays as it was.
    pub fn edit_metadata(&mut self, remote: &dyn Remote, change: impl FnOnce(&mut Metadata)) -> Result<()> {
        let mut m = self.metadata.clone();
        change(&mut m);
        m.0.set("lastModified", now_ms().to_string());
        m.0.set("version", m.version() + 1);
        let name = format!("{}.metadata", self.entry.id);
        self.put_file(remote, &name, &m.0.to_bytes())
    }

    /// Uploads the document's index (schema 3, as the tablet writes it) and updates its root row.
    pub fn store_index(&mut self, remote: &dyn Remote) -> Result<()> {
        let (bytes, hash) = Index::serialize(Schema::V3, &mut self.files)?;
        remote.put_blob(&hash, &format!("{}.docSchema", self.entry.id), &bytes)?;
        self.entry.hash = hash;
        self.entry.size = self.files_size();
        self.entry.subfiles = self.files.len() as u32;
        if self.entry.kind.is_empty() {
            self.entry.kind = DOC_TYPE.into();
        }
        Ok(())
    }
}

impl Tree {
    /// Adds a document. A document with the same id is refused: replacing one is a remove and an insert.
    pub fn insert(&mut self, doc: Doc) -> Result<()> {
        match self.docs.binary_search_by(|d| d.id().cmp(doc.id())) {
            Ok(_) => Err(Error::Invalid(format!("a document with id {} already exists", doc.id()))),
            Err(i) => {
                self.docs.insert(i, doc);
                Ok(())
            }
        }
    }

    /// Removes a document from the tree and returns it. Its blobs stay in the store.
    pub fn remove(&mut self, id: &str) -> Option<Doc> {
        self.docs.binary_search_by(|d| d.id().cmp(id)).ok().map(|i| self.docs.remove(i))
    }

    /// The ids of every document whose parent chain reaches `id`, not counting `id`.
    pub fn descendants(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut frontier = vec![id.to_string()];
        while let Some(p) = frontier.pop() {
            for d in &self.docs {
                if d.metadata.parent() == p && !out.contains(&d.entry.id) && d.entry.id != id {
                    out.push(d.entry.id.clone());
                    frontier.push(d.entry.id.clone());
                }
            }
        }
        out
    }

    /// Applies `change` and points the root at the result. `change` runs again on a freshly mirrored tree when
    /// another client wrote first; it uploads whatever blobs it needs.
    pub fn commit(
        &mut self,
        remote: &dyn Remote,
        broadcast: bool,
        concurrency: usize,
        mut change: impl FnMut(&mut Tree, &dyn Remote) -> Result<()>,
    ) -> Result<()> {
        for attempt in 1..=COMMIT_ATTEMPTS {
            change(self, remote)?;
            for d in &mut self.docs {
                d.entry.size = d.files_size();
                d.entry.subfiles = d.files.len() as u32;
            }
            let mut schema = self.schema;
            loop {
                let mut rows: Vec<Entry> = self.docs.iter().map(|d| d.entry.clone()).collect();
                let (bytes, hash) = Index::serialize(schema, &mut rows)?;
                remote.put_blob(&hash, "root.docSchema", &bytes)?;
                match remote.put_root(&hash, self.generation, broadcast) {
                    Ok(generation) => {
                        self.hash = hash;
                        self.generation = generation;
                        self.schema = schema;
                        return Ok(());
                    }
                    Err(Error::Status { status: 400, .. }) if schema == Schema::V3 => {
                        log::warn!("the server refused a schema 3 root; writing schema 4");
                        schema = Schema::V4;
                    }
                    Err(Error::WrongGeneration) => break,
                    Err(e) => return Err(e),
                }
            }
            log::info!("the library changed on the server (attempt {attempt}); reading it again");
            self.hash.clear();
            self.mirror(remote, concurrency)?;
        }
        Err(Error::SyncConflict { attempts: COMMIT_ATTEMPTS })
    }
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::memory::MemoryRemote;
    use crate::sync::tree::tests::{meta, put_doc, put_root};

    fn library(schema: Schema) -> (MemoryRemote, Tree) {
        let r = MemoryRemote::new();
        let a = put_doc(&r, "a", &meta("A", "CollectionType", ""), Some("{}"));
        let b = put_doc(&r, "b", &meta("B", "DocumentType", "a"), Some(r#"{"formatVersion":2,"zoomMode":"bestFit"}"#));
        put_root(&r, schema, vec![a, b]);
        let mut t = Tree::default();
        t.mirror(&r, 2).unwrap();
        (r, t)
    }

    fn root_rows(r: &MemoryRemote) -> (Schema, Vec<Entry>) {
        let i = Index::parse(&r.blob(&r.root().hash).unwrap()).unwrap();
        (i.schema, i.entries)
    }

    #[test]
    fn a_move_keeps_sizes_and_unknown_fields() {
        let (r, mut t) = library(Schema::V3);
        t.commit(&r, true, 2, |t, r| {
            let d = t.doc_mut("b").unwrap();
            d.edit_metadata(r, |m| {
                m.0.set("parent", "");
                m.0.set("visibleName", "B moved");
            })?;
            d.store_index(r)
        })
        .unwrap();
        let (schema, rows) = root_rows(&r);
        assert_eq!(schema, Schema::V3, "the root keeps its schema");
        let mut fresh = Tree::default();
        fresh.mirror(&r, 1).unwrap();
        let b = fresh.doc("b").unwrap();
        assert_eq!(b.metadata.visible_name(), "B moved");
        assert_eq!(b.metadata.0.str("createdTime"), Some("1"), "unknown fields survive");
        assert_eq!(b.metadata.0.bool("new"), Some(false));
        assert_eq!(b.metadata.version(), 1);
        for row in rows {
            let d = fresh.doc(&row.id).unwrap();
            assert_eq!(row.size, d.files_size(), "root row size of {} is the sum of its files", row.id);
            assert_eq!(row.subfiles as usize, d.files.len());
        }
        let content = b.content.as_ref().unwrap();
        assert_eq!(content.0.str("zoomMode"), Some("bestFit"), "the content is not rewritten");
    }

    #[test]
    fn a_stale_size_from_the_server_is_healed() {
        let (r, mut t) = library(Schema::V4);
        t.doc_mut("a").unwrap().entry.size = 1;
        t.commit(&r, false, 1, |_, _| Ok(())).unwrap();
        let (schema, rows) = root_rows(&r);
        assert_eq!(schema, Schema::V4);
        assert!(rows.iter().all(|row| row.size == t.doc(&row.id).unwrap().files_size()));
    }

    #[test]
    fn conflicts_are_retried_then_reported() {
        let (r, mut t) = library(Schema::V3);
        r.state.lock().unwrap().refuse_root_writes = 2;
        let mut runs = 0;
        t.commit(&r, false, 1, |_, _| {
            runs += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(runs, 3);

        r.state.lock().unwrap().refuse_root_writes = 100;
        let e = t.commit(&r, false, 1, |_, _| Ok(())).unwrap_err();
        assert!(matches!(e, Error::SyncConflict { attempts: COMMIT_ATTEMPTS }), "{e}");
    }

    #[test]
    fn a_refused_schema_3_root_is_written_as_schema_4() {
        let (r, mut t) = library(Schema::V3);
        r.state.lock().unwrap().refuse_schema_3_roots = true;
        t.commit(&r, false, 1, |_, _| Ok(())).unwrap();
        assert_eq!(root_rows(&r).0, Schema::V4);
        assert_eq!(t.schema, Schema::V4);
    }

    #[test]
    fn duplicates_are_refused_and_descendants_found() {
        let (r, mut t) = library(Schema::V3);
        let again =
            Doc::from_files(&r, "b", vec![("b.metadata".into(), meta("x", "DocumentType", "").into_bytes())]).unwrap();
        assert!(t.insert(again).is_err());
        assert_eq!(t.descendants("a"), ["b"]);
        assert!(t.descendants("b").is_empty());
        assert!(Doc::from_files(&r, "c", vec![("c.content".into(), b"{}".to_vec())]).is_err());
    }
}
