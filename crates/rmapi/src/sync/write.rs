//! Changing the library: replacing a document's files, and committing a new root.
//!
//! A commit writes the root index in the schema the server already has (a schema 3 root that the server refuses is
//! written again as schema 4, which the reMarkable cloud requires), with every document's size recomputed as the
//! sum of its file sizes, the way the tablet writes it. When another client moved the root first, the tree is
//! mirrored again and the change applied again; after the last attempt the commit fails instead of reporting
//! success.

use super::Remote;
use super::index::{DOC_TYPE, Entry, FILE_TYPE, Index, Schema};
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
            broken: None,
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
            // a readable .metadata mends a document whose files are known
            if !self.files_unknown() {
                self.broken = None;
            }
        } else if name.ends_with(".content") {
            self.content = Content::parse(data).ok();
        }
        match self.files.iter_mut().find(|f| f.id == name) {
            Some(f) => *f = entry,
            None => self.files.push(entry),
        }
        Ok(())
    }

    /// Adds the file `entry` whose blob is already in the store, replacing a file of that name, without sending
    /// its bytes again: for a server that stored an upload itself. Call [`Doc::store_index`] after the last change.
    ///
    /// The row must name a file of this document (`<id>.<ext>` or `<id>/<path>`) with a sha256 hash (64 lowercase
    /// hex digits); its type is set to a file's and its file count to 0. The size is taken as given: it is what the
    /// root's size sums, so it must be the blob's length. `.metadata` and `.content` are refused: they are parsed,
    /// so add them with [`Doc::put_file`].
    pub fn add_stored(&mut self, mut entry: Entry) -> Result<()> {
        check_file_name(&self.entry.id, &entry.id)?;
        if entry.id.ends_with(".metadata") || entry.id.ends_with(".content") {
            return Err(Error::Invalid(format!("{} is parsed; add it with put_file", entry.id)));
        }
        if entry.hash.len() != 64 || !entry.hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(Error::Invalid(format!("'{}' is not a sha256 hash", entry.hash)));
        }
        entry.kind = FILE_TYPE.into();
        entry.subfiles = 0;
        match self.files.iter_mut().find(|f| f.id == entry.id) {
            Some(f) => *f = entry,
            None => self.files.push(entry),
        }
        Ok(())
    }

    /// Drops the file `name` from this document. Its blob stays in the store. Call [`Doc::store_index`] after the
    /// last change. Returns whether the document had the file.
    pub fn remove_file(&mut self, name: &str) -> bool {
        let before = self.files.len();
        self.files.retain(|f| f.id != name);
        if name.ends_with(".content") {
            self.content = None;
        }
        self.files.len() != before
    }

    /// Changes the `.metadata` with `change`, sets `lastModified` and raises `version`, and uploads it. Every other
    /// field stays as it was.
    pub fn edit_metadata(&mut self, remote: &dyn Remote, change: impl FnOnce(&mut Metadata)) -> Result<()> {
        if let Some(why) = &self.broken {
            return Err(Error::Invalid(format!("document {} cannot be read: {why}", self.entry.id)));
        }
        let mut m = self.metadata.clone();
        change(&mut m);
        m.0.set("lastModified", now_ms().to_string());
        m.0.set("version", m.version() + 1);
        let name = format!("{}.metadata", self.entry.id);
        self.put_file(remote, &name, &m.0.to_bytes())
    }

    /// Uploads the document's index (schema 3, as the tablet writes it) and updates its root row.
    pub fn store_index(&mut self, remote: &dyn Remote) -> Result<()> {
        if self.files_unknown() {
            let why = self.broken.as_deref().unwrap_or_default();
            return Err(Error::Invalid(format!("the files of document {} are not known: {why}", self.entry.id)));
        }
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

    /// Replaces or adds the files `put` inside document `id`, removes the files named in `remove`, and uploads the
    /// document's new index; its id, and every file not named, stay as they were. Run it inside [`Tree::commit`].
    ///
    /// Every name is a file of this document: `<id>.<ext>` (such as `<id>.content`, `<id>.metadata`, `<id>.pdf`) or
    /// `<id>/<path>` (such as a page `<id>/<page id>.rm`). The `.metadata` cannot be removed. The `.metadata` and
    /// `.content` are stored as given; a caller that wants the tablet to see a newer version changes them itself,
    /// for example with [`Doc::edit_metadata`]. Fails with [`Error::NotFound`] when the document is not in the tree,
    /// with [`Error::Invalid`] for a name outside it or a file to remove that it does not have.
    pub fn patch(&mut self, remote: &dyn Remote, id: &str, put: &[(String, Vec<u8>)], remove: &[String]) -> Result<()> {
        for name in put.iter().map(|(n, _)| n).chain(remove) {
            check_file_name(id, name)?;
        }
        if remove.iter().any(|n| *n == format!("{id}.metadata")) {
            return Err(Error::Invalid(format!("{id}.metadata cannot be removed")));
        }
        let doc = self.doc_mut(id).ok_or_else(|| Error::NotFound(id.to_string()))?;
        for name in remove {
            if !doc.remove_file(name) {
                return Err(Error::Invalid(format!("document {id} has no file {name}")));
            }
        }
        for (name, data) in put {
            doc.put_file(remote, name, data)?;
        }
        doc.store_index(remote)
    }

    /// Applies `change` and points the root at the result. `change` runs again on a freshly mirrored tree when
    /// another client wrote first; it uploads whatever blobs it needs. When the result is byte for byte the root the
    /// tree already stands on, nothing is written: the server keeps its root and generation, and no tablet is told to sync.
    pub fn commit(
        &mut self,
        remote: &dyn Remote,
        broadcast: bool,
        concurrency: usize,
        mut change: impl FnMut(&mut Tree, &dyn Remote) -> Result<()>,
    ) -> Result<()> {
        for attempt in 1..=COMMIT_ATTEMPTS {
            change(self, remote)?;
            // a broken document keeps its row as the server has it
            for d in self.docs.iter_mut().filter(|d| d.broken.is_none()) {
                d.entry.size = d.files_size();
                d.entry.subfiles = d.files.len() as u32;
            }
            let mut schema = self.schema;
            loop {
                let mut rows: Vec<Entry> = self.docs.iter().map(|d| d.entry.clone()).collect();
                let (bytes, hash) = Index::serialize(schema, &mut rows)?;
                // under schema 3 the root hash leaves sizes out, so the same hash with other bytes (a size
                // corrected) is still written
                if hash == self.hash && remote.get_blob(&hash, "root.docSchema").is_ok_and(|b| b == bytes) {
                    return Ok(());
                }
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

/// Refuses a file name that is not inside document `id`: `<id>.<ext>`, or `<id>/` and a relative path without
/// `..`, empty parts or backslashes.
fn check_file_name(id: &str, name: &str) -> Result<()> {
    let ok = match name.strip_prefix(id) {
        Some(rest) if rest.starts_with('.') => rest.len() > 1 && !rest.contains('/') && !rest.contains('\\'),
        Some(rest) if rest.starts_with('/') => {
            let path = &rest[1..];
            !path.is_empty() && !path.contains('\\') && path.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
        }
        _ => false,
    };
    if ok { Ok(()) } else { Err(Error::Invalid(format!("'{name}' is not a file of document {id}"))) }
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

    /// A change that moves the root: document "b" gets a new name.
    fn rename(t: &mut Tree, r: &dyn Remote) -> Result<()> {
        let d = t.doc_mut("b").unwrap();
        d.edit_metadata(r, |m| m.0.set("visibleName", "B renamed"))?;
        d.store_index(r)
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
    fn a_commit_that_changes_nothing_leaves_the_root() {
        let (r, mut t) = library(Schema::V3);
        let before = r.root();
        // a document index stored again as it was, and no edit at all
        t.commit(&r, true, 2, |t, r| t.doc_mut("b").unwrap().store_index(r)).unwrap();
        t.commit(&r, true, 2, |_, _| Ok(())).unwrap();
        assert_eq!(r.root(), before, "the root and its generation stay");
        assert!(r.state.lock().unwrap().root_writes.is_empty(), "no root was written");
        assert_eq!((t.hash.as_str(), t.generation), (before.hash.as_str(), before.generation));
        // a real change still moves the root
        t.commit(&r, true, 2, |t, r| {
            let d = t.doc_mut("b").unwrap();
            d.edit_metadata(r, |m| m.0.set("visibleName", "B2"))?;
            d.store_index(r)
        })
        .unwrap();
        assert_eq!(r.root().generation, before.generation + 1);
        assert_eq!(t.hash, r.root().hash);
    }

    #[test]
    fn a_commit_that_only_corrects_sizes_is_written() {
        for schema in [Schema::V3, Schema::V4] {
            let r = MemoryRemote::new();
            let a = put_doc(&r, "a", &meta("A", "DocumentType", ""), Some("{}"));
            let right = a.size;
            put_root(&r, schema, vec![Entry { size: right + 7, ..a }]);
            let mut t = Tree::default();
            t.mirror(&r, 1).unwrap();
            let before = r.root();
            t.commit(&r, false, 1, |_, _| Ok(())).unwrap();
            assert_eq!(r.root().generation, before.generation + 1, "{schema:?}: the corrected root is written");
            assert_eq!(root_rows(&r).1[0].size, right, "{schema:?}");
            // and once it is right, the same commit writes nothing
            let after = r.root();
            t.commit(&r, false, 1, |_, _| Ok(())).unwrap();
            assert_eq!(r.root(), after, "{schema:?}: a true no-op writes no root");
        }
    }

    /// A library with a good document "a", "bad" whose .metadata is not JSON, and "gone" whose index blob is missing.
    fn damaged() -> (MemoryRemote, Entry, Entry) {
        let r = MemoryRemote::new();
        let a = put_doc(&r, "a", &meta("A", "DocumentType", ""), Some("{}"));
        let bad = put_doc(&r, "bad", "not json", None);
        let gone = Entry { hash: "f".repeat(64), kind: DOC_TYPE.into(), id: "gone".into(), subfiles: 3, size: 1234 };
        put_root(&r, Schema::V3, vec![a, bad.clone(), gone.clone()]);
        (r, bad, gone)
    }

    #[test]
    fn a_strict_mirror_stops_at_a_broken_document() {
        let (r, _, _) = damaged();
        assert!(Tree::default().mirror(&r, 2).is_err());
    }

    #[test]
    fn a_lenient_mirror_keeps_broken_documents_as_they_are() {
        let (r, bad, gone) = damaged();
        let mut t = Tree { lenient: true, ..Default::default() };
        t.mirror(&r, 2).unwrap();
        let broken: Vec<&str> = t.broken().map(|(id, _)| id).collect();
        assert_eq!(broken, ["bad", "gone"]);
        assert!(crate::filetree::FileTree::new(&t).resolve("/A", crate::filetree::ROOT).is_ok());
        // a write to another document commits, and the broken rows go back unchanged
        t.commit(&r, false, 2, |t, r| {
            let d = t.doc_mut("a").unwrap();
            d.edit_metadata(r, |m| m.0.set("visibleName", "A2"))?;
            d.store_index(r)
        })
        .unwrap();
        let (_, rows) = root_rows(&r);
        assert_eq!(rows.iter().find(|e| e.id == "bad"), Some(&bad));
        assert_eq!(rows.iter().find(|e| e.id == "gone"), Some(&gone));
        // writes that need what is missing refuse
        assert!(t.doc_mut("bad").unwrap().edit_metadata(&r, |_| {}).is_err());
        assert!(matches!(t.doc_mut("gone").unwrap().store_index(&r), Err(Error::Invalid(_))));
        // a readable .metadata mends a document whose files are known
        let good = meta("Bad", "DocumentType", "").into_bytes();
        t.commit(&r, false, 2, |t, r| t.patch(r, "bad", &[("bad.metadata".into(), good.clone())], &[])).unwrap();
        assert!(t.doc("bad").unwrap().broken.is_none());
        // once the blob is there, the next mirror reads the document
        let fixed = put_doc(&r, "gone", &meta("Gone", "DocumentType", ""), None);
        assert_eq!(fixed.hash.len(), 64);
        let mut rows = root_rows(&r).1;
        rows.retain(|e| e.id != "gone");
        rows.push(fixed);
        put_root(&r, Schema::V3, rows);
        t.mirror(&r, 2).unwrap();
        assert_eq!(t.broken().count(), 0);
        assert_eq!(t.doc("gone").unwrap().metadata.visible_name(), "Gone");
    }

    #[test]
    fn a_stored_blob_is_added_without_its_bytes() {
        let (r, mut t) = library(Schema::V3);
        let pdf = b"%PDF-1.4 stored by the server";
        let stored = Entry::for_file("b.pdf", pdf);
        r.insert(&stored.hash, pdf);
        t.commit(&r, false, 1, |t, r| {
            let d = t.doc_mut("b").unwrap();
            d.add_stored(Entry { kind: "x".into(), subfiles: 9, ..stored.clone() })?;
            d.store_index(r)
        })
        .unwrap();
        let b = t.doc("b").unwrap();
        assert_eq!(b.file(".pdf"), Some(&stored), "type and file count set as a file's");
        assert_eq!(root_rows(&r).1.iter().find(|e| e.id == "b").unwrap().size, b.files_size());
        let d = t.doc_mut("b").unwrap();
        for bad in [
            Entry { id: "a.pdf".into(), ..stored.clone() },
            Entry { id: "b/../x.rm".into(), ..stored.clone() },
            Entry { id: "b.metadata".into(), ..stored.clone() },
            Entry { hash: "XYZ".into(), ..stored.clone() },
            Entry { hash: "A".repeat(64), ..stored.clone() },
        ] {
            assert!(matches!(d.add_stored(bad), Err(Error::Invalid(_))));
        }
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
        t.commit(&r, false, 1, |t, r| {
            runs += 1;
            rename(t, r)
        })
        .unwrap();
        assert_eq!(runs, 3);

        r.state.lock().unwrap().refuse_root_writes = 100;
        let e = t.commit(&r, false, 1, rename).unwrap_err();
        assert!(matches!(e, Error::SyncConflict { attempts: COMMIT_ATTEMPTS }), "{e}");
    }

    #[test]
    fn a_refused_schema_3_root_is_written_as_schema_4() {
        let (r, mut t) = library(Schema::V3);
        r.state.lock().unwrap().refuse_schema_3_roots = true;
        t.commit(&r, false, 1, rename).unwrap();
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

    #[test]
    fn patch_replaces_adds_and_removes_files_keeping_the_id() {
        let (r, mut t) = library(Schema::V3);
        let page = b"reMarkable .lines file, version=6          ".to_vec();
        t.commit(&r, true, 2, |t, r| {
            t.patch(r, "b", &[("b/p1.rm".into(), page.clone()), ("b/p2.rm".into(), page.clone())], &[])
        })
        .unwrap();
        t.commit(&r, true, 2, |t, r| {
            t.patch(r, "b", &[("b.content".into(), br#"{"formatVersion":2,"extra":1}"#.to_vec())], &["b/p2.rm".into()])
        })
        .unwrap();
        let d = t.doc("b").unwrap();
        let mut names: Vec<_> = d.files.iter().map(|f| f.id.as_str()).collect();
        names.sort();
        assert_eq!(names, ["b.content", "b.metadata", "b/p1.rm"]);
        assert_eq!(d.content.as_ref().unwrap().0.0.get("extra"), Some(&serde_json::json!(1)));
        let (_, rows) = root_rows(&r);
        let row = rows.iter().find(|e| e.id == "b").unwrap();
        assert_eq!(row.size, d.files_size());
        assert_eq!(row.subfiles, 3);
        let mut fresh = Tree::default();
        fresh.mirror(&r, 2).unwrap();
        assert_eq!(fresh.doc("b").unwrap().files.len(), 3);
    }

    #[test]
    fn patch_refuses_names_outside_the_document() {
        let (r, mut t) = library(Schema::V3);
        for bad in ["a.content", "bb.content", "b", "b.", "b/", "b/../a.content", "b//x.rm", "b\\x.rm"] {
            let e = t.patch(&r, "b", &[(bad.into(), b"x".to_vec())], &[]).unwrap_err();
            assert!(matches!(e, Error::Invalid(_)), "{bad}: {e}");
        }
        assert!(matches!(t.patch(&r, "b", &[], &["b.metadata".into()]), Err(Error::Invalid(_))));
        assert!(matches!(t.patch(&r, "b", &[], &["b/none.rm".into()]), Err(Error::Invalid(_))));
        assert!(matches!(t.patch(&r, "zz", &[("zz.content".into(), b"{}".to_vec())], &[]), Err(Error::NotFound(_))));
    }
}
