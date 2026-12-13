//! Changes to the library, as one commit each: folders, uploads, moves, the trash.

use std::path::Path;

use crate::document::{COLLECTION_TYPE, DOCUMENT_TYPE, TRASH_ID};
use crate::error::{Error, Result};
use crate::filetree::FileTree;
use crate::session::Session;
use crate::sync::{Doc, Remote, Tree};
use crate::upload::{self, ContentOptions, Kind};

impl Session {
    /// Runs `change` as one commit, then rebuilds the folder tree and saves the cache.
    pub fn commit(&mut self, change: impl FnMut(&mut Tree, &dyn Remote) -> Result<()>) -> Result<()> {
        let result = self.tree.commit(self.transport.as_ref(), true, self.concurrency, change);
        self.save_cache();
        self.files = FileTree::new(&self.tree);
        result
    }

    /// Uploads the files of a new folder and returns it, not yet in the library (see [`Session::insert`]).
    pub fn prepare_folder(&self, parent_id: &str, name: &str) -> Result<Doc> {
        let id = uuid::Uuid::new_v4().to_string();
        let meta = upload::new_metadata(name, COLLECTION_TYPE, parent_id, 0);
        let files = vec![(format!("{id}.metadata"), meta.to_bytes()), (format!("{id}.content"), b"{}".to_vec())];
        Doc::from_files(self.transport.as_ref(), &id, files)
    }

    /// Uploads the files of a document made from the local file at `path` and returns it, not yet in the library.
    /// An `.rmdoc` keeps its id and every field of its `.metadata` except the parent, the name and `lastModified`;
    /// `name` overrides the file name.
    pub fn prepare_upload(&self, parent_id: &str, path: &Path, name: Option<&str>, o: &ContentOptions) -> Result<Doc> {
        let (file_name, kind) = upload::name_and_kind(path)?;
        let name = name.unwrap_or(&file_name);
        let data = std::fs::read(path)?;
        let remote = self.transport.as_ref();
        if kind == Kind::Rmdoc {
            let (id, mut files) = upload::read_rmdoc(&data)?;
            let meta_name = format!("{id}.metadata");
            let mut meta = match files.iter().find(|(n, _)| *n == meta_name) {
                Some((_, m)) => crate::document::JsonObject::parse(m)?,
                None => upload::new_metadata(name, DOCUMENT_TYPE, parent_id, 0),
            };
            meta.set("parent", parent_id);
            meta.set("visibleName", name);
            meta.set("lastModified", crate::sync::write::now_ms().to_string());
            files.retain(|(n, _)| *n != meta_name);
            files.push((meta_name, meta.to_bytes()));
            return Doc::from_files(remote, &id, files);
        }
        let id = uuid::Uuid::new_v4().to_string();
        let (file_type, payload_name, pages) = match kind {
            Kind::Pdf => {
                let n = upload::pdf_page_count(&data).unwrap_or_else(|| {
                    log::warn!("cannot read the page count of {}; the tablet counts the pages", path.display());
                    0
                });
                ("pdf", format!("{id}.pdf"), (0..n).map(|_| uuid::Uuid::new_v4().to_string()).collect())
            }
            Kind::Epub => ("epub", format!("{id}.epub"), Vec::new()),
            Kind::Rm => {
                let page = uuid::Uuid::new_v4().to_string();
                ("notebook", format!("{id}/{page}.rm"), vec![page])
            }
            Kind::Rmdoc => unreachable!("handled above"),
        };
        if let Some(p) = o.current_page
            && p >= pages.len().max(1)
        {
            return Err(Error::Invalid(format!("page {} is past the last page ({})", p + 1, pages.len())));
        }
        let pages: Vec<String> = pages;
        let content = upload::new_content(file_type, &pages, data.len(), o);
        let meta = upload::new_metadata(name, DOCUMENT_TYPE, parent_id, o.current_page.unwrap_or(0));
        let files = vec![
            (payload_name, data),
            (format!("{id}.metadata"), meta.to_bytes()),
            (format!("{id}.content"), content.to_bytes()),
        ];
        Doc::from_files(remote, &id, files)
    }

    /// Adds prepared documents to the library in one commit. A document whose id is already there is refused.
    pub fn insert(&mut self, docs: Vec<Doc>) -> Result<()> {
        self.commit(|t, _| {
            for d in &docs {
                t.insert(d.clone())?;
            }
            Ok(())
        })
    }

    /// Adds `doc` in one commit, after moving entry `old` to the trash, or removing it when it has the same id.
    pub fn replace(&mut self, old: &str, doc: Doc) -> Result<()> {
        self.commit(|t, r| {
            if old == doc.id() {
                t.remove(old);
            } else {
                let d = t.doc_mut(old).ok_or_else(|| Error::NotFound(old.to_string()))?;
                d.edit_metadata(r, |m| m.0.set("parent", TRASH_ID))?;
                d.store_index(r)?;
            }
            t.insert(doc.clone())
        })
    }

    /// Replaces the PDF of document `id` with the local file at `path`, keeping its pages, annotations and
    /// metadata.
    pub fn replace_payload(&mut self, id: &str, path: &Path) -> Result<()> {
        let data = std::fs::read(path)?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        self.commit(|t, r| {
            let d = t.doc_mut(id).ok_or_else(|| Error::NotFound(id.to_string()))?;
            let name = d
                .files
                .iter()
                .find(|f| f.id.ends_with(&format!(".{ext}")))
                .map(|f| f.id.clone())
                .ok_or_else(|| Error::Invalid(format!("document does not contain a .{ext}")))?;
            d.put_file(r, &name, &data)?;
            d.store_index(r)
        })
    }

    /// Moves entries, each `(id, new parent, new name)` (`""` is the top, `trash` the trash), in one commit. Only
    /// the `.metadata` changes.
    pub fn move_entries(&mut self, moves: &[(String, String, Option<String>)]) -> Result<()> {
        for (id, parent, _) in moves {
            if parent == id || self.tree.descendants(id).iter().any(|d| d == parent) {
                return Err(Error::Invalid("cannot move a folder into itself".into()));
            }
        }
        self.commit(|t, r| {
            for (id, parent, name) in moves {
                let d = t.doc_mut(id).ok_or_else(|| Error::NotFound(id.clone()))?;
                d.edit_metadata(r, |m| {
                    m.0.set("parent", parent.as_str());
                    if let Some(n) = name {
                        m.0.set("visibleName", n.as_str());
                    }
                })?;
                d.store_index(r)?;
            }
            Ok(())
        })
    }

    /// Moves entries to the trash, as the tablet does; a folder takes its contents with it.
    pub fn trash(&mut self, ids: &[String]) -> Result<()> {
        self.commit(|t, r| {
            for id in ids {
                let d = t.doc_mut(id).ok_or_else(|| Error::NotFound(id.clone()))?;
                d.edit_metadata(r, |m| m.0.set("parent", TRASH_ID))?;
                d.store_index(r)?;
            }
            Ok(())
        })
    }

    /// Removes entries and everything inside them from the library for good.
    pub fn purge(&mut self, ids: &[String]) -> Result<()> {
        let mut all: Vec<String> = Vec::new();
        for id in ids {
            all.push(id.clone());
            all.extend(self.tree.descendants(id));
        }
        self.commit(|t, _| {
            for id in &all {
                t.remove(id);
            }
            Ok(())
        })
    }

    /// Removes every document from the library.
    pub fn nuke(&mut self) -> Result<()> {
        self.commit(|t, _| {
            t.docs.clear();
            Ok(())
        })
    }
}
