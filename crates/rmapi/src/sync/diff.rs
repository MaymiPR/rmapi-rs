//! What changed between two copies of the library: documents added, changed or removed, and for a changed document
//! the files that changed. A program that mirrors the library can keep the last [`Tree`] it handled, mirror again
//! and act on the difference, for example after the tablet synced.

use std::collections::BTreeMap;

use serde::Serialize;

use super::index::Entry;
use super::tree::{Doc, Tree};

/// The difference between an older and a newer copy of the library, by document id. Each list is sorted by id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Changes {
    /// Documents and folders only in the newer copy.
    pub added: Vec<String>,
    /// Documents and folders in both whose index differs.
    pub changed: Vec<DocChange>,
    /// Documents and folders only in the older copy.
    pub removed: Vec<String>,
}

impl Changes {
    /// True when the two copies hold the same documents with the same files.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }
}

/// How one document's files changed. File names are as in its index (`<id>.content`, `<id>/<page id>.rm`, ...).
/// A move or rename shows as a changed `<id>.metadata`; new handwriting on a page as a changed or added `.rm`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DocChange {
    /// The document id.
    pub id: String,
    /// Files only in the newer copy.
    pub added: Vec<String>,
    /// Files in both with different content.
    pub changed: Vec<String>,
    /// Files only in the older copy.
    pub removed: Vec<String>,
}

/// Compares two copies of the library by the hashes in their indexes; no blob is read.
pub fn diff(old: &Tree, new: &Tree) -> Changes {
    let before: BTreeMap<&str, &Doc> = old.docs.iter().map(|d| (d.id(), d)).collect();
    let after: BTreeMap<&str, &Doc> = new.docs.iter().map(|d| (d.id(), d)).collect();
    let mut c = Changes::default();
    for (id, a) in &after {
        match before.get(id) {
            None => c.added.push(id.to_string()),
            Some(b) if b.entry.hash != a.entry.hash => c.changed.push(doc_change(b, a)),
            Some(_) => {}
        }
    }
    c.removed = before.keys().filter(|id| !after.contains_key(*id)).map(|id| id.to_string()).collect();
    c
}

fn doc_change(old: &Doc, new: &Doc) -> DocChange {
    let files = |d: &Doc| d.files.iter().map(|f: &Entry| (f.id.clone(), f.hash.clone())).collect::<BTreeMap<_, _>>();
    let (before, after) = (files(old), files(new));
    let mut c = DocChange { id: new.id().to_string(), ..DocChange::default() };
    for (name, hash) in &after {
        match before.get(name) {
            None => c.added.push(name.clone()),
            Some(h) if h != hash => c.changed.push(name.clone()),
            Some(_) => {}
        }
    }
    c.removed = before.keys().filter(|n| !after.contains_key(*n)).cloned().collect();
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::index::Schema;
    use crate::sync::memory::MemoryRemote;
    use crate::sync::tree::tests::{meta, put_doc, put_root};

    #[test]
    fn added_changed_and_removed() {
        let r = MemoryRemote::new();
        let a = put_doc(&r, "a", &meta("A", "CollectionType", ""), Some("{}"));
        let b = put_doc(&r, "b", &meta("B", "DocumentType", "a"), Some(r#"{"formatVersion":2}"#));
        put_root(&r, Schema::V3, vec![a, b]);
        let mut old = Tree::default();
        old.mirror(&r, 2).unwrap();
        assert!(diff(&old, &old).is_empty());

        let mut new = old.clone();
        new.commit(&r, false, 2, |t, r| {
            t.remove("a");
            t.patch(r, "b", &[("b.content".into(), b"{}".to_vec()), ("b/p1.rm".into(), b"page".to_vec())], &[])
        })
        .unwrap();
        let c =
            Doc::from_files(&r, "c", vec![("c.metadata".into(), meta("C", "DocumentType", "").into_bytes())]).unwrap();
        new.commit(&r, false, 2, |t, _| t.insert(c.clone())).unwrap();

        let d = diff(&old, &new);
        assert_eq!(d.added, ["c"]);
        assert_eq!(d.removed, ["a"]);
        assert_eq!(
            d.changed,
            [DocChange {
                id: "b".into(),
                added: vec!["b/p1.rm".into()],
                changed: vec!["b.content".into()],
                removed: vec![]
            }]
        );
    }
}
