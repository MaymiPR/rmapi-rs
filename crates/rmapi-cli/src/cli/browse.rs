//! Moving around the library and downloading from it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use clap::Parser;

use super::read::{NodeJson, node_json};
use super::{Shell, not_found, shown, shown_text};
use rmapi::document::TRASH_ID;
use rmapi::download::{fetch_files, safe_file_name, write_atomic, write_extracted, write_rmdoc};
use rmapi::export::{Archive, Options};
use rmapi::filetree::{NodeId, ROOT};
use rmapi::templates::Templates;

#[derive(Parser)]
#[command(name = "cd", about = "change directory", disable_version_flag = true)]
pub struct CdArgs {
    directory: Option<String>,
}

#[derive(Parser)]
#[command(name = "find", about = "find files recursively", disable_version_flag = true)]
pub struct FindArgs {
    /// compact format
    #[arg(short, long)]
    compact: bool,
    /// filter by tag (repeat it: a file with any of the tags matches)
    #[arg(long = "tag")]
    tags: Vec<String>,
    /// only starred files (`--starred=false`: only files that are not starred)
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
    starred: Option<bool>,
    /// where to start (default: the current folder)
    dir: Option<String>,
    /// a regular expression the listed entry must match
    pattern: Option<String>,
}

#[derive(Parser)]
#[command(name = "get", about = "copy remote file to local", disable_version_flag = true)]
pub struct GetArgs {
    /// the argument is a document id, not a path
    #[arg(long)]
    id: bool,
    /// the folder to write to (default: the current folder)
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// write the document's files into a folder of its name instead of an .rmdoc
    #[arg(long)]
    extract: bool,
    source: String,
}

#[derive(Parser)]
#[command(
    name = "geta",
    about = "copy remote file to local and generate a PDF with its annotations",
    disable_version_flag = true
)]
pub struct GetaArgs {
    /// add page numbers
    #[arg(short)]
    p: bool,
    /// all pages: keep notebook pages without annotations, and the PDF's outline
    #[arg(short)]
    a: bool,
    /// annotations only, without the PDF
    #[arg(short)]
    n: bool,
    /// the folder to write to (default: the current folder)
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// a folder of the tablet's .template files, drawn under notebook pages
    #[arg(long, value_name = "DIR")]
    templates: Option<PathBuf>,
    /// a folder of your own copies of reMarkable Sans and reMarkable Serif Small, to set typed text in
    #[arg(long, value_name = "DIR")]
    fonts: Option<PathBuf>,
    source: String,
}

#[derive(Parser)]
#[command(name = "text", about = "print the typed text of a document as Markdown", disable_version_flag = true)]
pub struct TextArgs {
    /// write the Markdown to this file instead of printing it
    #[arg(short, long)]
    output: Option<PathBuf>,
    source: String,
}

#[derive(Parser)]
#[command(name = "mget", about = "recursively copy remote directory to local", disable_version_flag = true)]
pub struct MgetArgs {
    /// incremental: skip files that did not change since the last download
    #[arg(short)]
    i: bool,
    /// output folder
    #[arg(short, default_value = ".")]
    o: PathBuf,
    /// remove local files that were deleted or moved in the library
    #[arg(short)]
    d: bool,
    remote_dir: String,
}

impl Shell {
    pub(super) fn cd(&mut self, a: CdArgs) -> Result<()> {
        let Some(target) = a.directory else {
            return Ok(());
        };
        let t = &self.session.files;
        let n = t.resolve(&target, self.cwd).ok().filter(|&n| t.node(n).is_folder());
        self.cwd = n.ok_or_else(|| not_found("directory doesn't exist"))?;
        Ok(())
    }

    pub(super) fn pwd(&self) -> Result<()> {
        println!("{}", shown(&self.session.files.path(self.cwd)));
        Ok(())
    }

    pub(super) fn find(&mut self, a: FindArgs) -> Result<()> {
        let t = &self.session.files;
        let start = match &a.dir {
            Some(d) => t.resolve(d, self.cwd).map_err(|_| not_found("start directory doesn't exist"))?,
            None => self.cwd,
        };
        let re = a.pattern.as_deref().map(regex::Regex::new).transpose().context("failed to compile regexp")?;
        // Paths as the Go rmapi prints them: from the top they start with `/`, from a folder with its name.
        let base = if start == ROOT { "/".to_string() } else { t.node(start).name().to_string() };
        let mut entries = vec![(start, base.clone())];
        entries.extend(t.walk(start).into_iter().map(|(n, p)| {
            let full = if start == ROOT { format!("/{p}") } else { format!("{base}/{p}") };
            (n, full)
        }));
        let mut hits: Vec<(NodeId, String)> = Vec::new();
        for (n, path) in entries {
            let node = t.node(n);
            if node.parent.is_some_and(|p| in_trash(t, p)) {
                continue;
            }
            if a.starred.is_some_and(|s| node.doc.starred != s) {
                continue;
            }
            if !a.tags.is_empty() && !node.doc.tags.iter().any(|tag| a.tags.contains(tag)) {
                continue;
            }
            let line = format_entry(a.compact, &path, node.is_folder());
            if re.as_ref().is_some_and(|re| !re.is_match(&line)) {
                continue;
            }
            hits.push((n, line));
        }
        if self.json {
            let list: Vec<NodeJson> = hits.iter().map(|&(n, _)| node_json(t, n)).collect();
            println!("{}", serde_json::to_string_pretty(&list)?);
        } else {
            for (_, line) in hits {
                println!("{line}");
            }
        }
        Ok(())
    }

    pub(super) fn get(&mut self, a: GetArgs) -> Result<()> {
        let t = &self.session.files;
        let n = if a.id {
            t.by_doc_id(&a.source).ok_or_else(|| not_found("document with given ID doesn't exist"))?
        } else {
            t.resolve(&a.source, self.cwd).map_err(|_| not_found("file doesn't exist"))?
        };
        let node = t.node(n);
        if node.is_folder() {
            bail!("cannot download a directory");
        }
        let dir = a.output.unwrap_or_else(|| PathBuf::from("."));
        self.say(format!("downloading: [{}]...\n", shown(node.name())));
        let doc = self.session.tree.doc(node.id()).ok_or_else(|| anyhow!("document is not in the tree"))?;
        let remote = self.session.transport.as_ref();
        let (dest, files) = if a.extract {
            let dest = dir.join(safe_file_name(node.name()));
            let written = write_extracted(remote, doc, &dest)
                .with_context(|| format!("failed to download file {}", shown(node.name())))?;
            (dest, written)
        } else {
            let dest = dir.join(format!("{}.rmdoc", safe_file_name(node.name())));
            write_rmdoc(remote, doc, &dest)
                .with_context(|| format!("failed to download file {}", shown(node.name())))?;
            (dest.clone(), vec![dest])
        };
        self.say("OK\n");
        let mut v = self.entry_json(node.id())?;
        v["file"] = dest.display().to_string().into();
        v["files"] = files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().into();
        self.result(v)
    }

    pub(super) fn text(&mut self, a: TextArgs) -> Result<()> {
        let t = &self.session.files;
        let n = t.resolve(&a.source, self.cwd).ok().filter(|&n| !t.node(n).is_folder());
        let node = t.node(n.ok_or_else(|| not_found("file doesn't exist"))?);
        let doc = self.session.tree.doc(node.id()).ok_or_else(|| anyhow!("document is not in the tree"))?;
        let files = fetch_files(self.session.transport.as_ref(), doc)
            .with_context(|| format!("Failed to download file {}", a.source))?;
        let archive = Archive::from_files(&files);
        // every page with typed text, in the order of the document
        let mut pages = Vec::new();
        for (id, _) in &archive.pages {
            let Some(data) = archive.rm.get(id) else { continue };
            match rmapi::lines::markdown(data) {
                Ok(Some(md)) if !md.is_empty() => pages.push((id.clone(), md)),
                Ok(_) => {}
                Err(e) => eprintln!("page {}: {}", shown(id), shown(&e.to_string())),
            }
        }
        let markdown = pages.iter().map(|(_, md)| md.as_str()).collect::<Vec<_>>().join("\n\n");
        match &a.output {
            Some(path) => {
                write_atomic(path, format!("{markdown}\n").as_bytes())?;
                self.say(format!("Text written to: {}\n", path.display()));
            }
            None if !self.json && !markdown.is_empty() => println!("{}", shown_text(&markdown)),
            None => {}
        }
        let mut v = self.entry_json(node.id())?;
        v["markdown"] = markdown.into();
        v["pages"] = pages.iter().map(|(id, md)| serde_json::json!({"id": id, "markdown": md})).collect();
        if let Some(path) = &a.output {
            v["file"] = path.display().to_string().into();
        }
        self.result(v)
    }

    pub(super) fn geta(&mut self, a: GetaArgs) -> Result<()> {
        let t = &self.session.files;
        let n = t.resolve(&a.source, self.cwd).ok().filter(|&n| !t.node(n).is_folder());
        let node = t.node(n.ok_or_else(|| not_found("file doesn't exist"))?);
        self.say(format!("downloading: [{}]...\n", a.source));
        let doc = self.session.tree.doc(node.id()).ok_or_else(|| anyhow!("document is not in the tree"))?;
        let files = fetch_files(self.session.transport.as_ref(), doc)
            .with_context(|| format!("Failed to download file {}", a.source))?;
        let options = Options { page_numbers: a.p, all_pages: a.a, annotations_only: a.n, paper: None };
        let templates = a.templates.map(Templates::from_dir).unwrap_or_default();
        let fonts = a.fonts.map(rmapi::fonts::Fonts::from_dir);
        let fonts = fonts.as_ref().unwrap_or_else(|| rmapi::fonts::Fonts::free());
        let pdf = rmapi::export::render_with(&Archive::from_files(&files), &templates, fonts, &options)
            .with_context(|| format!("Failed to generate annotations for {}", a.source))?;
        let dir = a.output.unwrap_or_else(|| PathBuf::from("."));
        let dest = dir.join(format!("{}-annotations.pdf", safe_file_name(node.name())));
        write_atomic(&dest, &pdf)?;
        self.say(format!("Annotations generated in: {}\n", dest.display()));
        let mut v = self.entry_json(node.id())?;
        v["file"] = dest.display().to_string().into();
        self.result(v)
    }

    pub(super) fn mget(&mut self, a: MgetArgs) -> Result<()> {
        let t = &self.session.files;
        let target = a.o;
        if a.d && (target == Path::new(".") || target.as_os_str().is_empty()) {
            bail!("not removing deleted files when the output folder is '.'");
        }
        let start = t.resolve(&a.remote_dir, self.cwd).ok().filter(|&n| t.node(n).is_folder());
        let start = start.ok_or_else(|| not_found("directory doesn't exist"))?;
        let mut keep: HashSet<PathBuf> = HashSet::from([target.clone()]);
        let mut failed = 0;
        std::fs::create_dir_all(&target)?;
        for (n, _) in t.walk(start) {
            if in_trash(t, n) && !in_trash(t, start) {
                continue;
            }
            let node = t.node(n);
            let mut rel = PathBuf::new();
            let mut cur = t.node(n).parent;
            let mut parts = Vec::new();
            while let Some(c) = cur {
                if c == start {
                    break;
                }
                parts.push(safe_file_name(t.node(c).name()));
                cur = t.node(c).parent;
            }
            for p in parts.iter().rev() {
                rel.push(p);
            }
            let dir = target.join(&rel);
            keep.insert(dir.clone());
            if node.is_folder() {
                let own = dir.join(safe_file_name(node.name()));
                std::fs::create_dir_all(&own)?;
                keep.insert(own);
                continue;
            }
            std::fs::create_dir_all(&dir)?;
            let dest = dir.join(format!("{}.rmdoc", safe_file_name(node.name())));
            keep.insert(dest.clone());
            let modified = node.doc.modified_client.parse::<jiff::Timestamp>().ok();
            if a.i
                && let (Some(m), Ok(meta)) = (modified, std::fs::metadata(&dest))
                && let Ok(local) = meta.modified()
                && jiff::Timestamp::try_from(local).is_ok_and(|l| m <= l)
            {
                continue;
            }
            print!("downloading [{}]...", dest.display());
            let Some(doc) = self.session.tree.doc(node.id()) else { continue };
            match write_rmdoc(self.session.transport.as_ref(), doc, &dest) {
                Ok(()) => {
                    println!(" OK");
                    if let Some(m) = modified {
                        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(m.as_second().max(0) as u64);
                        if let Ok(f) = std::fs::File::options().write(true).open(&dest) {
                            let _ = f.set_modified(when);
                        }
                    }
                }
                Err(e) => {
                    println!(" failed");
                    eprintln!("Error: failed to download {}: {e}", shown(node.name()));
                    failed += 1;
                }
            }
        }
        if a.d {
            // an empty folder in the library never empties a local copy that has files: that is a mistake to stop at
            if keep.len() == 1 && std::fs::read_dir(&target)?.next().is_some() {
                bail!(
                    "not removing anything: the library folder is empty, so -d would remove everything in '{}'",
                    target.display()
                );
            }
            remove_unlisted(&target, &keep)?;
        }
        if failed > 0 {
            bail!("{failed} downloads failed");
        }
        Ok(())
    }
}

fn in_trash(t: &rmapi::filetree::FileTree, n: NodeId) -> bool {
    let mut cur = Some(n);
    while let Some(c) = cur {
        if t.node(c).id() == TRASH_ID {
            return true;
        }
        cur = t.node(c).parent;
    }
    false
}

fn format_entry(compact: bool, path: &str, folder: bool) -> String {
    let path = shown(path);
    match (compact, folder) {
        (true, true) => format!("{path}/"),
        (true, false) => path.to_string(),
        (false, true) => format!("[d] {path}"),
        (false, false) => format!("[f] {path}"),
    }
}

/// Removes files and folders under `root` that are not in `keep`.
fn remove_unlisted(root: &Path, keep: &HashSet<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if keep.contains(&path) {
            if path.is_dir() {
                remove_unlisted(&path, keep)?;
            }
            continue;
        }
        if path.is_dir() {
            println!("Removing folder {}", path.display());
            std::fs::remove_dir_all(&path)?;
        } else {
            println!("Removing {}", path.display());
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}
