//! The library as folders and files, with paths.
//!
//! A path is split on `/`; a name that contains a `/` (the tablet allows one, for example a date `5/7/2023`) is
//! written with `\/`. `.` and `..` move as in a shell. Documents whose parent is missing show at the top level, as on
//! the tablet. Deleted documents are left out. The trash is the folder `trash` at the top.

use std::collections::HashMap;

use serde::Serialize;

use crate::document::{COLLECTION_TYPE, TEMPLATE_TYPE, TRASH_ID};
use crate::error::{Error, Result};
use crate::sync::Tree;

/// What a listing shows of an entry. Serialized with the Go rmapi's field names (`stat`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Document {
    /// The document's id (a UUID; empty for the root).
    #[serde(rename = "ID")]
    pub id: String,
    /// The visible name.
    pub name: String,
    /// The metadata version counter.
    pub version: i64,
    /// `lastModified` as RFC 3339 in UTC, or empty.
    pub modified_client: String,
    /// The document type (`DocumentType`, `CollectionType` or `TemplateType`).
    #[serde(rename = "Type")]
    pub kind: String,
    /// The last opened page, counted from 0.
    pub current_page: i64,
    /// Whether the document is pinned (starred).
    pub starred: bool,
    /// The parent's id, empty for the top level, or the trash id.
    pub parent: String,
    /// The document's tags.
    pub tags: Vec<String>,
}

impl Document {
    /// Whether the entry is a folder (a collection).
    pub fn is_folder(&self) -> bool {
        self.kind == COLLECTION_TYPE
    }
}

/// Index of a node in a [`FileTree`].
pub type NodeId = usize;

/// One entry of a [`FileTree`].
#[derive(Debug, Clone)]
pub struct Node {
    /// What the entry is.
    pub doc: Document,
    /// The containing folder; `None` only for the root.
    pub parent: Option<NodeId>,
    /// The entries directly inside, in no particular order (see [`FileTree::sorted_children`]).
    pub children: Vec<NodeId>,
}

impl Node {
    /// The visible name.
    pub fn name(&self) -> &str {
        &self.doc.name
    }
    /// The document id.
    pub fn id(&self) -> &str {
        &self.doc.id
    }
    /// Whether the entry is a folder.
    pub fn is_folder(&self) -> bool {
        self.doc.is_folder()
    }
}

/// The folder structure of a [`Tree`].
#[derive(Debug, Clone)]
pub struct FileTree {
    nodes: Vec<Node>,
    by_id: HashMap<String, NodeId>,
}

/// The top-level folder `/`.
pub const ROOT: NodeId = 0;
/// The trash folder, a child of [`ROOT`].
pub const TRASH: NodeId = 1;

impl FileTree {
    /// Builds the folder structure of `tree`, leaving out deleted documents and documents that could not be read. A document whose parent is missing or
    /// is not a folder goes to the top level.
    pub fn new(tree: &Tree) -> FileTree {
        let folder = |id: &str, name: &str| Document {
            id: id.into(),
            name: name.into(),
            kind: COLLECTION_TYPE.into(),
            ..Default::default()
        };
        let mut nodes = vec![
            Node { doc: folder("", "/"), parent: None, children: vec![TRASH] },
            Node { doc: folder(TRASH_ID, "trash"), parent: Some(ROOT), children: Vec::new() },
        ];
        let mut by_id = HashMap::from([(TRASH_ID.to_string(), TRASH)]);
        // a document a lenient mirror could not read has no name or place to show
        for d in tree.docs.iter().filter(|d| !d.metadata.deleted() && d.broken.is_none()) {
            let m = &d.metadata;
            let doc = Document {
                id: d.entry.id.clone(),
                name: m.visible_name().to_string(),
                version: m.version(),
                modified_client: m.last_modified_ms().map(rfc3339).unwrap_or_default(),
                kind: m.kind().to_string(),
                current_page: m.last_opened_page(),
                starred: m.pinned(),
                parent: m.parent().to_string(),
                tags: d.content.as_ref().map(|c| c.tags()).unwrap_or_default(),
            };
            by_id.insert(doc.id.clone(), nodes.len());
            nodes.push(Node { doc, parent: None, children: Vec::new() });
        }
        for i in 2..nodes.len() {
            let p = match nodes[i].doc.parent.as_str() {
                "" => ROOT,
                pid => match by_id.get(pid) {
                    Some(&p) if p != i && nodes[p].is_folder() => p,
                    _ => ROOT,
                },
            };
            nodes[i].parent = Some(p);
            nodes[p].children.push(i);
        }
        let mut t = FileTree { nodes, by_id };
        t.break_cycles();
        t
    }

    /// A folder that is its own ancestor would hide from every path; move such folders to the top.
    fn break_cycles(&mut self) {
        for i in 2..self.nodes.len() {
            let mut seen = 0;
            let mut cur = self.nodes[i].parent;
            while let Some(c) = cur {
                if c == ROOT {
                    break;
                }
                seen += 1;
                if c == i || seen > self.nodes.len() {
                    let old = self.nodes[i].parent.expect("has parent");
                    self.nodes[old].children.retain(|&x| x != i);
                    self.nodes[i].parent = Some(ROOT);
                    self.nodes[ROOT].children.push(i);
                    break;
                }
                cur = self.nodes[c].parent;
            }
        }
    }

    /// The node at `id`. Panics if `id` did not come from this tree.
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    /// The node of document `id`; the empty id is the root.
    pub fn by_doc_id(&self, id: &str) -> Option<NodeId> {
        if id.is_empty() {
            return Some(ROOT);
        }
        self.by_id.get(id).copied()
    }

    /// The entries directly inside `id`.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes[id].children.iter().copied()
    }

    /// The number of nodes, including the root and the trash.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the tree holds nothing besides the root and the trash.
    pub fn is_empty(&self) -> bool {
        self.nodes.len() <= 2
    }

    /// The child called `name`. When a folder and a file share the name, a path that goes through it means the
    /// folder, and a path that ends with it means the first one found, the folder too.
    pub fn child_by_name(&self, dir: NodeId, name: &str) -> Option<NodeId> {
        let mut hits = self.children(dir).filter(|&c| self.nodes[c].name() == name);
        let first = hits.next()?;
        if self.nodes[first].is_folder() {
            return Some(first);
        }
        Some(hits.find(|&c| self.nodes[c].is_folder()).unwrap_or(first))
    }

    /// The entry at `path`, relative to `cwd` unless it starts with `/`.
    pub fn resolve(&self, path: &str, cwd: NodeId) -> Result<NodeId> {
        let (mut cur, parts) = self.start(path, cwd);
        for part in parts {
            cur = match part.as_str() {
                "" | "." => cur,
                ".." => self.nodes[cur].parent.unwrap_or(ROOT),
                name => self.child_by_name(cur, name).ok_or_else(|| Error::NotFound(path.to_string()))?,
            };
        }
        Ok(cur)
    }

    /// The entries `path` names, where its last part may be a pattern (`*`, `?`, `[a-z]`, case-insensitive). A
    /// folder named without a pattern lists its children when `list_folder` is set, the way `ls dir` does.
    pub fn resolve_many(&self, path: &str, cwd: NodeId, list_folder: bool) -> Result<Vec<NodeId>> {
        let (mut cur, mut parts) = self.start(path, cwd);
        let Some(last) = parts.pop() else {
            return Ok(if list_folder && self.nodes[cur].is_folder() {
                self.children(cur).collect()
            } else {
                vec![cur]
            });
        };
        for part in parts {
            cur = match part.as_str() {
                "" | "." => cur,
                ".." => self.nodes[cur].parent.unwrap_or(ROOT),
                name => self.child_by_name(cur, name).ok_or_else(|| Error::NotFound(path.to_string()))?,
            };
        }
        let found: Vec<NodeId> = match last.as_str() {
            "." => vec![cur],
            ".." => vec![self.nodes[cur].parent.unwrap_or(ROOT)],
            name => {
                if let Some(exact) = self.child_by_name(cur, name) {
                    vec![exact]
                } else {
                    let pattern = name.to_lowercase();
                    let hits: Vec<NodeId> = self
                        .children(cur)
                        .filter(|&c| glob_match(&pattern, &self.nodes[c].name().to_lowercase()))
                        .collect();
                    if hits.is_empty() {
                        return Err(Error::NotFound(path.to_string()));
                    }
                    return Ok(hits);
                }
            }
        };
        if found.len() == 1 && list_folder && self.nodes[found[0]].is_folder() {
            return Ok(self.children(found[0]).collect());
        }
        Ok(found)
    }

    fn start(&self, path: &str, cwd: NodeId) -> (NodeId, Vec<String>) {
        let parts = split_path(path);
        if path.starts_with('/') { (ROOT, parts) } else { (cwd, parts) }
    }

    /// The absolute path of an entry, with `/` in names escaped.
    pub fn path(&self, id: NodeId) -> String {
        if id == ROOT {
            return "/".into();
        }
        let mut parts = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            if c == ROOT {
                break;
            }
            parts.push(self.nodes[c].name().replace('/', "\\/"));
            cur = self.nodes[c].parent;
        }
        parts.reverse();
        format!("/{}", parts.join("/"))
    }

    /// Every entry under `dir` (not `dir` itself), depth first, with its path relative to `dir`.
    pub fn walk(&self, dir: NodeId) -> Vec<(NodeId, String)> {
        let mut out = Vec::new();
        let mut stack: Vec<(NodeId, String)> =
            self.sorted_children(dir).into_iter().rev().map(|c| (c, self.nodes[c].name().to_string())).collect();
        while let Some((n, p)) = stack.pop() {
            for c in self.sorted_children(n).into_iter().rev() {
                stack.push((c, format!("{p}/{}", self.nodes[c].name())));
            }
            out.push((n, p));
        }
        out
    }

    /// The entries directly inside `dir`, sorted by name, case-insensitive.
    pub fn sorted_children(&self, dir: NodeId) -> Vec<NodeId> {
        let mut c: Vec<NodeId> = self.children(dir).collect();
        c.sort_by(|&a, &b| self.nodes[a].name().to_lowercase().cmp(&self.nodes[b].name().to_lowercase()));
        c
    }

    /// Whether the entry is a template.
    pub fn is_template(&self, id: NodeId) -> bool {
        self.nodes[id].doc.kind == TEMPLATE_TYPE
    }
}

/// Splits a path on `/`, keeping `\/` as a `/` inside a name. Empty parts are dropped.
pub fn split_path(path: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'/') => {
                chars.next();
                cur.push('/');
            }
            '/' => parts.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    parts.push(cur);
    parts.retain(|p| !p.is_empty());
    parts
}

/// Shell-style matching: `*`, `?` and `[...]` (with ranges and `!`/`^` negation).
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ni < n.len() {
        if pi < p.len() {
            match p[pi] {
                '*' => {
                    star = Some(pi);
                    mark = ni;
                    pi += 1;
                    continue;
                }
                '?' => {
                    pi += 1;
                    ni += 1;
                    continue;
                }
                '[' => {
                    if let Some((matched, len)) = class_match(&p[pi..], n[ni]) {
                        if matched {
                            pi += len;
                            ni += 1;
                            continue;
                        }
                    } else if n[ni] == '[' {
                        pi += 1;
                        ni += 1;
                        continue;
                    }
                }
                '\\' if pi + 1 < p.len() && p[pi + 1] == n[ni] => {
                    pi += 2;
                    ni += 1;
                    continue;
                }
                c if c == n[ni] => {
                    pi += 1;
                    ni += 1;
                    continue;
                }
                _ => {}
            }
        }
        match star {
            Some(s) => {
                pi = s + 1;
                mark += 1;
                ni = mark;
            }
            None => return false,
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

fn class_match(p: &[char], c: char) -> Option<(bool, usize)> {
    let mut i = 1;
    let negate = matches!(p.get(i), Some('!') | Some('^'));
    if negate {
        i += 1;
    }
    let mut matched = false;
    let mut first = true;
    while i < p.len() {
        if p[i] == ']' && !first {
            return Some((matched != negate, i + 1));
        }
        first = false;
        if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
            if p[i] <= c && c <= p[i + 2] {
                matched = true;
            }
            i += 3;
        } else {
            if p[i] == c {
                matched = true;
            }
            i += 1;
        }
    }
    None
}

/// Milliseconds since the epoch as RFC 3339 in UTC, to the second (the Go rmapi's `ModifiedClient`).
pub fn rfc3339(ms: i64) -> String {
    match jiff::Timestamp::from_second(ms.div_euclid(1000)) {
        Ok(t) => t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::memory::MemoryRemote;
    use crate::sync::tree::tests::{meta, put_doc, put_root};
    use crate::sync::{Schema, Tree};

    fn sample() -> FileTree {
        let r = MemoryRemote::new();
        let rows = vec![
            put_doc(&r, "f1", &meta("Books", "CollectionType", ""), None),
            put_doc(&r, "f2", &meta("Same", "CollectionType", "f1"), None),
            put_doc(&r, "d1", &meta("Same", "DocumentType", "f1"), None),
            put_doc(&r, "d2", &meta("notebook 5/7/2023", "DocumentType", "f1"), None),
            put_doc(&r, "d3", &meta("inside", "DocumentType", "f2"), None),
            put_doc(&r, "d4", &meta("orphan", "DocumentType", "gone"), None),
            put_doc(&r, "d5", &meta("binned", "DocumentType", "trash"), None),
            put_doc(&r, "d6", &meta("deleted", "DocumentType", ""), None),
        ];
        put_root(&r, Schema::V3, rows);
        let mut t = Tree::default();
        t.mirror(&r, 2).unwrap();
        t.doc_mut("d6").unwrap().metadata.0.set("deleted", true);
        FileTree::new(&t)
    }

    #[test]
    fn splits_paths() {
        assert_eq!(split_path("/a/b"), ["a", "b"]);
        assert_eq!(split_path("a//b/"), ["a", "b"]);
        assert_eq!(split_path("x\\/y/z"), ["x/y", "z"]);
        assert!(split_path("/").is_empty());
    }

    #[test]
    fn resolves_names_with_slashes_and_parents() {
        let t = sample();
        let d2 = t.resolve("/Books/notebook 5\\/7\\/2023", ROOT).unwrap();
        assert_eq!(t.node(d2).id(), "d2");
        assert_eq!(t.path(d2), "/Books/notebook 5\\/7\\/2023");
        let books = t.resolve("Books", ROOT).unwrap();
        assert_eq!(t.resolve("..", books).unwrap(), ROOT);
        assert_eq!(t.resolve("./Same/../Same/inside", books).map(|n| t.node(n).id().to_string()).unwrap(), "d3");
        assert!(t.resolve("/nope", ROOT).is_err());
    }

    #[test]
    fn orphans_trash_and_deleted() {
        let t = sample();
        assert_eq!(t.node(t.resolve("/orphan", ROOT).unwrap()).id(), "d4");
        assert_eq!(t.node(t.resolve("/trash/binned", ROOT).unwrap()).id(), "d5");
        assert!(t.resolve("/deleted", ROOT).is_err());
    }

    #[test]
    fn patterns_and_folder_listing() {
        let t = sample();
        let books = t.resolve("/Books", ROOT).unwrap();
        assert_eq!(t.resolve_many("/Books", ROOT, true).unwrap().len(), 3);
        assert_eq!(t.resolve_many("/Books/", ROOT, true).unwrap().len(), 3);
        assert_eq!(t.resolve_many("/Books", ROOT, false).unwrap(), vec![books]);
        assert!(t.resolve_many("/books/S*", ROOT, false).is_err(), "the folder part is matched exactly");
        let same = t.resolve_many("/Books/s*", ROOT, true).unwrap();
        assert_eq!(same.len(), 2);
        assert_eq!(t.resolve_many("/Books/N?TEBOOK*", ROOT, true).unwrap().len(), 1);
        assert!(t.resolve_many("/Books/zzz*", ROOT, true).is_err());
    }

    #[test]
    fn walk_lists_everything_below() {
        let t = sample();
        let books = t.resolve("/Books", ROOT).unwrap();
        let paths: Vec<String> = t.walk(books).into_iter().map(|(_, p)| p).collect();
        assert_eq!(paths, ["notebook 5/7/2023", "Same", "Same", "Same/inside"]);
    }

    #[test]
    fn globbing() {
        assert!(glob_match("*.pdf", "a.pdf"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "ac"));
        assert!(glob_match("[a-c]x", "bx"));
        assert!(!glob_match("[!a-c]x", "bx"));
        assert!(glob_match("*", ""));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
        assert!(glob_match("[x", "[x"));
    }

    #[test]
    fn timestamps() {
        assert_eq!(rfc3339(1_700_000_000_123), "2023-11-14T22:13:20Z");
    }
}
