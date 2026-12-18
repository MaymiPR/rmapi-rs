//! Changing the library: folders, uploads, moves and the trash. Every command is one commit.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use clap::Parser;

use super::{Shell, not_found};
use rmapi::filetree::{NodeId, ROOT, TRASH, split_path};
use rmapi::sync::Doc;
use rmapi::upload::{self, ContentOptions, Kind};
use serde_json::json;

#[derive(Parser)]
#[command(name = "mkdir", about = "create a directory", disable_version_flag = true)]
pub struct MkdirArgs {
    dir: String,
}

#[derive(Parser)]
#[command(name = "put", about = "copy a local document to cloud", disable_version_flag = true)]
pub struct PutArgs {
    /// replace an existing document of the same name (the old one moves to the trash)
    #[arg(long, conflicts_with = "content_only")]
    force: bool,
    /// replace only the PDF of an existing document, keeping its pages and annotations
    #[arg(long)]
    content_only: bool,
    /// 1: show the first page as the cover; 0: the last opened page
    #[arg(long, value_parser = ["0", "1"])]
    coverpage: Option<String>,
    /// the page to open at, from 1 (PDF only)
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    currentpage: Option<u32>,
    /// contrast filter (PDF and EPUB only)
    #[arg(long, value_parser = ["fullpage", "off", "adaptive"])]
    contrast: Option<String>,
    /// tag the document (repeat it, or separate tags with commas)
    #[arg(long = "tag", value_delimiter = ',')]
    tags: Vec<String>,
    /// write the formatVersion 1 `.content` of older rmapi versions
    #[arg(long)]
    legacy_content: bool,
    local_file: PathBuf,
    remote_directory: Option<String>,
}

#[derive(Parser)]
#[command(name = "mput", about = "recursively copy local files to remote directory", disable_version_flag = true)]
pub struct MputArgs {
    /// the local folder to copy (default: the current folder)
    #[arg(long, default_value = "./")]
    src: PathBuf,
    remote_dir: String,
}

#[derive(Parser)]
#[command(name = "mv", about = "mv file or directory", disable_version_flag = true)]
pub struct MvArgs {
    source: String,
    destination: String,
}

#[derive(Parser)]
#[command(
    name = "patch",
    about = "replace, add or remove files inside a document, keeping its id",
    long_about = "Replaces, adds or removes files inside a document in one commit, keeping its id and every \
                  other file. A file is named as in the document (<id>.content, <id>/<page id>.rm), or short: \
                  .content, .metadata, .pdf for <id>.<ext>, and <page id>.rm for <id>/<page id>.rm.",
    disable_version_flag = true
)]
pub struct PatchArgs {
    /// the argument is a document id, not a path
    #[arg(long)]
    id: bool,
    /// remove this file from the document (repeat for more)
    #[arg(long, value_name = "NAME")]
    remove: Vec<String>,
    document: String,
    /// NAME=LOCAL_FILE: store the local file as the document's file NAME
    #[arg(value_name = "NAME=LOCAL_FILE")]
    files: Vec<String>,
}

#[derive(Parser)]
#[command(name = "rm", about = "move entries to the trash", disable_version_flag = true)]
pub struct RmArgs {
    /// remove folders that are not empty
    #[arg(short, long)]
    recursive: bool,
    /// delete for good instead of moving to the trash (entries already in the trash are always deleted for good)
    #[arg(long)]
    purge: bool,
    #[arg(required = true)]
    paths: Vec<String>,
}

#[derive(Parser)]
#[command(name = "nuke", about = "deletes everything", disable_version_flag = true)]
pub struct NukeArgs {}

/// The full name of a document's file from the short forms `patch` accepts: `.ext` is `<id>.ext`, a name that does
/// not start with the id is `<id>/<name>`.
fn file_name(id: &str, name: &str) -> String {
    if name.starts_with(id) && name[id.len()..].starts_with(['.', '/']) {
        name.to_string()
    } else if name.starts_with('.') {
        format!("{id}{name}")
    } else {
        format!("{id}/{name}")
    }
}

/// `path` split into its folder and its last name, with `/` in names kept escaped in the folder part.
fn split_last(path: &str) -> Result<(String, String)> {
    let mut parts = split_path(path);
    let name = parts.pop().filter(|n| !n.is_empty() && n != "." && n != "..");
    let name = name.ok_or_else(|| anyhow!("invalid name"))?;
    let joined: Vec<String> = parts.iter().map(|p| p.replace('/', "\\/")).collect();
    let dir = if path.starts_with('/') { format!("/{}", joined.join("/")) } else { joined.join("/") };
    Ok((if dir.is_empty() { ".".into() } else { dir }, name))
}

impl Shell {
    /// The folder at `path`.
    fn folder(&self, path: &str) -> Result<NodeId> {
        let t = &self.session.files;
        t.resolve(path, self.cwd)
            .ok()
            .filter(|&n| t.node(n).is_folder())
            .ok_or_else(|| not_found("directory doesn't exist"))
    }

    /// Runs a change and keeps the current folder, which moves to the top when the change removed it.
    fn change(&mut self, f: impl FnOnce(&mut rmapi::Session) -> rmapi::Result<()>) -> Result<()> {
        let cwd = self.session.files.node(self.cwd).id().to_string();
        let result = f(&mut self.session);
        self.cwd = match cwd.as_str() {
            "" => ROOT,
            id => self.session.files.by_doc_id(id).unwrap_or(ROOT),
        };
        Ok(result?)
    }

    pub(super) fn mkdir(&mut self, a: MkdirArgs) -> Result<()> {
        if let Ok(n) = self.session.files.resolve(&a.dir, self.cwd) {
            self.say("entry already exists\n");
            let id = self.session.files.node(n).id().to_string();
            return self.result(self.entry_json(&id)?);
        }
        let (dir, name) = split_last(&a.dir).map_err(|_| anyhow!("invalid directory name"))?;
        let parent = self.folder(&dir)?;
        let parent_id = self.session.files.node(parent).id().to_string();
        let doc = self.session.prepare_folder(&parent_id, &name)?;
        let id = doc.id().to_string();
        self.change(|s| s.insert(vec![doc]))?;
        self.result(self.entry_json(&id)?)
    }

    pub(super) fn put(&mut self, a: PutArgs) -> Result<()> {
        let (name, kind) = upload::name_and_kind(&a.local_file)?;
        if a.currentpage.is_some() && kind != Kind::Pdf {
            bail!("--currentpage is only supported for PDF files");
        }
        if a.contrast.is_some() && !matches!(kind, Kind::Pdf | Kind::Epub) {
            bail!("--contrast is only supported for PDF and epub files");
        }
        if a.content_only && kind != Kind::Pdf {
            bail!("--content-only can only be used with PDF files");
        }
        let dir = match &a.remote_directory {
            Some(d) => self.folder(d)?,
            None => self.cwd,
        };
        let t = &self.session.files;
        let parent_id = t.node(dir).id().to_string();
        let existing = t.child_by_name(dir, &name).map(|n| (t.node(n).id().to_string(), t.node(n).is_folder()));
        let src = a.local_file.display().to_string();
        if let Some((id, is_folder)) = &existing {
            if *is_folder {
                bail!("cannot replace directory with file");
            }
            if a.content_only {
                self.say(format!("replacing PDF content of [{name}] with [{src}]..."));
                self.change(|s| s.replace_payload(id, &a.local_file))?;
                self.say("OK\n");
                return self.result(self.entry_json(id)?);
            }
            if !a.force {
                bail!("entry already exists (use --force to recreate, --content-only to replace content)");
            }
        }
        let options = ContentOptions {
            cover_first_page: a.coverpage.as_deref() == Some("1"),
            current_page: a.currentpage.map(|p| p as usize - 1),
            contrast: a.contrast.filter(|c| c != "adaptive"),
            tags: a.tags.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
            legacy: a.legacy_content,
        };
        self.say(format!("{} [{src}]...", if existing.is_some() { "replacing:" } else { "uploading:" }));
        let doc = self.session.prepare_upload(&parent_id, &a.local_file, None, &options)?;
        let new_id = doc.id().to_string();
        let same_id = self.session.tree.doc(doc.id()).is_some();
        match (existing, same_id) {
            (_, true) if !a.force => {
                self.say("\n");
                bail!("a document with id {} is already in the library (use --force to replace it)", doc.id())
            }
            (_, true) => {
                let id = doc.id().to_string();
                self.change(|s| s.replace(&id, doc))?
            }
            (Some((old, _)), false) => self.change(|s| s.replace(&old, doc))?,
            (None, false) => self.change(|s| s.insert(vec![doc]))?,
        }
        self.say("OK\n");
        self.result(self.entry_json(&new_id)?)
    }

    pub(super) fn mput(&mut self, a: MputArgs) -> Result<()> {
        println!("dest: {}", a.remote_dir);
        let dir = self.folder(&a.remote_dir)?;
        let hidden = std::env::var("RMAPI_USE_HIDDEN_FILES").is_ok_and(|v| v != "0");
        println!("\n{}", super::shown(&self.session.files.path(dir)));
        let mut docs = Vec::new();
        let start = Parent::Existing(dir);
        self.mput_dir(&a.src, &start, "", hidden, &mut docs)?;
        if !docs.is_empty() {
            self.change(|s| s.insert(docs))?;
        }
        println!();
        Ok(())
    }

    /// Prepares the uploads for the local folder `local` into `parent`, printing a tree as it goes.
    fn mput_dir(&self, local: &Path, parent: &Parent, prefix: &str, hidden: bool, docs: &mut Vec<Doc>) -> Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(local)
            .map_err(|e| anyhow!("could not read the directory: {} ({e})", local.display()))?
            .filter_map(|e| e.ok())
            .filter(|e| hidden || !e.file_name().to_string_lossy().starts_with('.'))
            .filter(|e| {
                let p = e.path();
                p.is_dir() || upload::name_and_kind(&p).is_ok()
            })
            .collect();
        entries.sort_by_key(|e| e.file_name());
        let t = &self.session.files;
        for (i, e) in entries.iter().enumerate() {
            let last = i + 1 == entries.len();
            let file_name = e.file_name().to_string_lossy().into_owned();
            print!("{prefix}{}", if last { "└── " } else { "├── " });
            let inner = format!("{prefix}{}", if last { "    " } else { "│   " });
            let path = e.path();
            if path.is_dir() {
                let found = match parent {
                    Parent::Existing(n) => t.child_by_name(*n, &file_name).filter(|&c| t.node(c).is_folder()),
                    Parent::New(_) => None,
                };
                let next = match found {
                    Some(n) => {
                        println!("directory [{file_name}] already exists");
                        Parent::Existing(n)
                    }
                    None => {
                        print!("creating directory [{file_name}]...");
                        let folder = self.session.prepare_folder(parent.id(t), &file_name)?;
                        println!(" complete");
                        let id = folder.id().to_string();
                        docs.push(folder);
                        Parent::New(id)
                    }
                };
                self.mput_dir(&path, &next, &inner, hidden, docs)?;
                continue;
            }
            let (name, _) = upload::name_and_kind(&path)?;
            if let Parent::Existing(n) = parent
                && t.child_by_name(*n, &name).is_some()
            {
                println!("document [{file_name}] already exists");
                continue;
            }
            print!("uploading: [{file_name}]...");
            match self.session.prepare_upload(parent.id(t), &path, None, &ContentOptions::default()) {
                Ok(d) if self.session.tree.doc(d.id()).is_some() || docs.iter().any(|x| x.id() == d.id()) => {
                    println!(" skipped: document id {} is already in the library", d.id())
                }
                Ok(d) => {
                    println!(" complete");
                    docs.push(d);
                }
                Err(err) => println!(" failed: {err}"),
            }
        }
        Ok(())
    }

    pub(super) fn patch(&mut self, a: PatchArgs) -> Result<()> {
        if a.files.is_empty() && a.remove.is_empty() {
            bail!("nothing to change: give NAME=LOCAL_FILE or --remove NAME");
        }
        let t = &self.session.files;
        let n = if a.id {
            t.by_doc_id(&a.document).ok_or_else(|| not_found("document with given ID doesn't exist"))?
        } else {
            t.resolve(&a.document, self.cwd).map_err(|_| not_found("file doesn't exist"))?
        };
        if t.node(n).is_folder() {
            bail!("cannot patch a directory");
        }
        let id = t.node(n).id().to_string();
        let mut put = Vec::new();
        for arg in &a.files {
            let (name, local) = arg.split_once('=').ok_or_else(|| anyhow!("'{arg}' is not NAME=LOCAL_FILE"))?;
            let data = std::fs::read(local).map_err(|e| anyhow!("cannot read {local}: {e}"))?;
            put.push((file_name(&id, name), data));
        }
        let remove: Vec<String> = a.remove.iter().map(|n| file_name(&id, n)).collect();
        self.say(format!("patching: [{}]...\n", super::shown(t.node(n).name())));
        self.change(|s| s.patch(&id, &put, &remove))?;
        self.say("OK\n");
        self.result(self.entry_json(&id)?)
    }

    pub(super) fn mv(&mut self, a: MvArgs) -> Result<()> {
        let t = &self.session.files;
        let sources = t.resolve_many(&a.source, self.cwd, false)?;
        if sources.is_empty() {
            return Err(not_found("no nodes found"));
        }
        if sources.iter().any(|&n| n == ROOT || n == TRASH) {
            bail!("cannot move the top folder or the trash");
        }
        let dest = t.resolve(&a.destination, self.cwd).ok();
        let moves: Vec<(String, String, Option<String>)> = match dest {
            Some(d) if !t.node(d).is_folder() => bail!("destination entry already exists"),
            Some(d) => {
                let parent = t.node(d).id().to_string();
                for &s in &sources {
                    let mut cur = Some(d);
                    while let Some(c) = cur {
                        if c == s {
                            bail!("cannot move: {} in itself", t.node(s).name());
                        }
                        cur = t.node(c).parent;
                    }
                }
                sources.iter().map(|&s| (t.node(s).id().to_string(), parent.clone(), None)).collect()
            }
            None => {
                if sources.len() > 1 {
                    bail!("cannot rename multiple entries; give a folder as the destination");
                }
                let (dir, name) = split_last(&a.destination)?;
                let parent = self.folder(&dir).map_err(|_| not_found("cannot move, directory doesn't exist"))?;
                let mut cur = Some(parent);
                while let Some(c) = cur {
                    if c == sources[0] {
                        bail!("cannot move: {} in itself", t.node(sources[0]).name());
                    }
                    cur = t.node(c).parent;
                }
                vec![(t.node(sources[0]).id().to_string(), t.node(parent).id().to_string(), Some(name))]
            }
        };
        self.change(|s| s.move_entries(&moves))?;
        let moved = moves.iter().map(|(id, _, _)| self.entry_json(id)).collect::<Result<Vec<_>>>()?;
        self.result(moved.into())
    }

    pub(super) fn rm(&mut self, a: RmArgs) -> Result<()> {
        let t = &self.session.files;
        let mut trash = Vec::new();
        let mut purge = Vec::new();
        let mut removed = Vec::new();
        for p in &a.paths {
            for n in t.resolve_many(p, self.cwd, false)? {
                if n == ROOT || n == TRASH {
                    bail!("cannot remove the top folder or the trash");
                }
                let node = t.node(n);
                if node.is_folder() && t.children(n).next().is_some() && !a.recursive {
                    bail!("directory is not empty: {} (use -r)", node.name());
                }
                let mut in_trash = false;
                let mut cur = node.parent;
                while let Some(c) = cur {
                    in_trash |= c == TRASH;
                    cur = t.node(c).parent;
                }
                self.say(format!("deleting:  {}\n", super::shown(node.name())));
                let id = node.id().to_string();
                let purged = a.purge || in_trash;
                removed.push(json!({"id": id, "name": node.name(), "path": t.path(n), "purged": purged}));
                if purged { purge.push(id) } else { trash.push(id) }
            }
        }
        self.change(|s| {
            if !trash.is_empty() {
                s.trash(&trash)?;
            }
            if !purge.is_empty() {
                s.purge(&purge)?;
            }
            Ok(())
        })?;
        self.result(removed.into())
    }

    pub(super) fn nuke(&mut self, _a: NukeArgs) -> Result<()> {
        use std::io::Write;
        print!("Are you sure, this will DELETE EVERYTHING! type [YES]:");
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        if line.trim() != "YES" {
            return Ok(());
        }
        println!("Nuking");
        self.change(|s| s.nuke())
    }
}

/// Where `mput` puts a file: a folder in the library, or one this `mput` creates.
enum Parent {
    Existing(NodeId),
    New(String),
}

impl Parent {
    fn id<'a>(&'a self, t: &'a rmapi::filetree::FileTree) -> &'a str {
        match self {
            Parent::Existing(n) => t.node(*n).id(),
            Parent::New(id) => id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::split_last;

    #[test]
    fn last_part() {
        assert_eq!(split_last("a").unwrap(), (".".into(), "a".into()));
        assert_eq!(split_last("/a").unwrap(), ("/".into(), "a".into()));
        assert_eq!(split_last("/x/y/a").unwrap(), ("/x/y".into(), "a".into()));
        assert_eq!(split_last("x\\/y/a\\/b").unwrap(), ("x\\/y".into(), "a/b".into()));
        assert!(split_last("/").is_err());
        assert!(split_last("..").is_err());
    }
}
