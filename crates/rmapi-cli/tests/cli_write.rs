//! Changing the library with the `rmapi` binary against a fake cloud: every write keeps the sizes, the unknown
//! fields and the schema right, and `rm` uses the trash.

mod common;

use std::io::Write;

use common::{FakeCloud, meta};
use serde_json::Value;

/// One document as the fake cloud holds it after a command.
struct Stored {
    id: String,
    row_size: u64,
    files: Vec<(String, String, u64)>,
    metadata: Value,
    content: Value,
}

impl Stored {
    fn name(&self) -> &str {
        self.metadata["visibleName"].as_str().unwrap()
    }
    fn parent(&self) -> &str {
        self.metadata["parent"].as_str().unwrap()
    }
    fn file(&self, suffix: &str) -> Option<&(String, String, u64)> {
        self.files.iter().find(|f| f.0.ends_with(suffix))
    }
}

fn library_of(c: &FakeCloud) -> Vec<Stored> {
    let root = c.root_index();
    let mut lines = root.lines();
    assert_eq!(lines.next(), Some("3"), "the root keeps schema 3");
    let mut out = Vec::new();
    for row in lines {
        let p: Vec<&str> = row.split(':').collect();
        let index = String::from_utf8(c.blob(p[0])).unwrap();
        let mut files = Vec::new();
        for f in index.lines().skip(1) {
            let q: Vec<&str> = f.split(':').collect();
            files.push((q[2].to_string(), q[0].to_string(), q[4].parse().unwrap()));
        }
        let json = |suffix: &str| {
            files
                .iter()
                .find(|f: &&(String, String, u64)| f.0.ends_with(suffix))
                .map(|f| serde_json::from_slice(&c.blob(&f.1)).unwrap())
                .unwrap_or(Value::Null)
        };
        let s = Stored {
            id: p[2].to_string(),
            row_size: p[4].parse().unwrap(),
            metadata: json(".metadata"),
            content: json(".content"),
            files,
        };
        assert_eq!(s.row_size, s.files.iter().map(|f| f.2).sum::<u64>(), "root row size of {} is its files' sum", s.id);
        assert_eq!(p[3].parse::<usize>().unwrap(), s.files.len());
        out.push(s);
    }
    out
}

fn by_name<'a>(l: &'a [Stored], name: &str) -> Vec<&'a Stored> {
    l.iter().filter(|s| s.name() == name).collect()
}

fn one<'a>(l: &'a [Stored], name: &str) -> &'a Stored {
    let v = by_name(l, name);
    assert_eq!(v.len(), 1, "one entry called {name}");
    v[0]
}

fn root_writes(c: &FakeCloud) -> usize {
    c.state.lock().unwrap().requests.iter().filter(|r| r.0 == "PUT" && r.1.ends_with("/root")).count()
}

/// A valid PDF with `n` empty pages.
fn tiny_pdf(n: usize) -> Vec<u8> {
    use lopdf::{Document, Object, Stream, dictionary};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for _ in 0..n {
        let content = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        kids.push(Object::Reference(page));
    }
    doc.objects
        .insert(pages_id, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => n as i64}));
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn library() -> FakeCloud {
    let c = FakeCloud::start();
    let books = c.doc("f1", &[(".metadata", &meta("Books", "CollectionType", "")), (".content", b"{}")]);
    let extra = String::from_utf8(meta("Novel", "DocumentType", "f1"))
        .unwrap()
        .replace("\"new\"", "\"futureField\": 7,\n  \"new\"");
    let novel = c.doc(
        "d1",
        &[
            (".metadata", extra.as_bytes()),
            (".content", br#"{"fileType":"pdf","formatVersion":2,"zoomMode":"fitWidth"}"#),
            (".pdf", b"%PDF-1.4"),
        ],
    );
    let binned = c.doc("d5", &[(".metadata", &meta("Old", "DocumentType", "trash")), (".content", b"{}")]);
    c.set_root(&[books, novel, binned]);
    c
}

fn ok(r: (i32, String, String)) -> String {
    assert_eq!(r.0, 0, "stdout: {}\nstderr: {}", r.1, r.2);
    r.1
}

fn fails(r: (i32, String, String), text: &str) {
    assert_ne!(r.0, 0, "stdout: {}", r.1);
    assert!(r.2.contains(text), "expected '{text}' in: {}", r.2);
}

#[test]
fn mkdir_and_put() {
    let c = library();
    ok(c.rmapi(&["-ni", "mkdir", "/Books/Papers"]));
    assert_eq!(ok(c.rmapi(&["-ni", "mkdir", "/Books/Papers"])), "entry already exists\n");
    fails(c.rmapi(&["-ni", "mkdir", "/Nowhere/x"]), "directory doesn't exist");

    std::fs::write(c.dir.path().join("Report.v2.pdf"), tiny_pdf(3)).unwrap();
    let out = ok(c.rmapi(&[
        "-ni",
        "put",
        "--tag",
        "work,draft",
        "--tag",
        "q3",
        "--currentpage",
        "2",
        "Report.v2.pdf",
        "/Books/Papers",
    ]));
    assert_eq!(out, "uploading: [Report.v2.pdf]...OK\n");

    let l = library_of(&c);
    let papers = one(&l, "Papers");
    assert_eq!(papers.parent(), "f1");
    assert_eq!(papers.metadata["type"], "CollectionType");
    let r = one(&l, "Report.v2");
    assert_eq!(r.parent(), papers.id);
    assert_eq!(r.metadata["lastOpenedPage"], 1);
    assert_eq!(r.content["formatVersion"], 2);
    assert_eq!(r.content["fileType"], "pdf");
    assert_eq!(r.content["pageCount"], 3);
    assert_eq!(r.content["cPages"]["pages"].as_array().unwrap().len(), 3);
    assert_eq!(r.content["cPages"]["pages"][2]["redir"]["value"], 2);
    let tags: Vec<&str> = r.content["tags"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(tags, ["work", "draft", "q3"]);
    assert!(r.file(".pdf").is_some());
    let (_, ls, _) = c.rmapi(&["-ni", "ls", "/Books/Papers"]);
    assert_eq!(ls, "[f]\tReport.v2\n");

    fails(c.rmapi(&["-ni", "put", "Report.v2.pdf", "/Books/Papers"]), "entry already exists");
    std::fs::write(c.dir.path().join("book.epub"), b"PK epub").unwrap();
    fails(c.rmapi(&["-ni", "put", "--currentpage", "1", "book.epub"]), "only supported for PDF");
    fails(c.rmapi(&["-ni", "put", "--force", "--content-only", "Report.v2.pdf"]), "cannot be used with");
    std::fs::write(c.dir.path().join("notes.txt"), b"x").unwrap();
    fails(c.rmapi(&["-ni", "put", "notes.txt"]), "unsupported file extension");
}

#[test]
fn put_replaces_on_request() {
    let c = library();
    std::fs::write(c.dir.path().join("Novel.pdf"), tiny_pdf(2)).unwrap();
    let before = library_of(&c);
    let old = one(&before, "Novel");
    let old_content = old.file(".content").unwrap().1.clone();

    let out = ok(c.rmapi(&["-ni", "put", "--content-only", "Novel.pdf", "/Books"]));
    assert_eq!(out, "replacing PDF content of [Novel] with [Novel.pdf]...OK\n");
    let l = library_of(&c);
    let n = one(&l, "Novel");
    assert_eq!(n.id, "d1", "the document keeps its id");
    assert_eq!(n.file(".content").unwrap().1, old_content, "and its pages");
    assert_eq!(n.file(".pdf").unwrap().1, common::sha(&tiny_pdf(2)));

    let out = ok(c.rmapi(&["-ni", "put", "--force", "Novel.pdf", "/Books"]));
    assert_eq!(out, "replacing: [Novel.pdf]...OK\n");
    let l = library_of(&c);
    let both = by_name(&l, "Novel");
    assert_eq!(both.len(), 2);
    let old = both.iter().find(|s| s.id == "d1").unwrap();
    assert_eq!(old.parent(), "trash", "the replaced document goes to the trash");
    assert_eq!(old.metadata["futureField"], 7);
    assert!(both.iter().any(|s| s.id != "d1" && s.parent() == "f1"));
}

#[test]
fn put_rmdoc_keeps_its_metadata() {
    let c = library();
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let m = String::from_utf8(meta("Sketch", "DocumentType", "elsewhere"))
        .unwrap()
        .replace("\"pinned\": false", "\"pinned\": true,\n  \"lastOpenedPage\": 4");
    for (n, d) in [
        ("abc.metadata", m.as_bytes()),
        ("abc.content", br#"{"fileType":"notebook","formatVersion":2}"#.as_slice()),
        ("abc/p1.rm", b"lines".as_slice()),
    ] {
        w.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(d).unwrap();
    }
    std::fs::write(c.dir.path().join("My Sketch.rmdoc"), w.finish().unwrap().into_inner()).unwrap();

    ok(c.rmapi(&["-ni", "put", "My Sketch.rmdoc", "/Books"]));
    let l = library_of(&c);
    let s = l.iter().find(|s| s.id == "abc").unwrap();
    assert_eq!(s.name(), "My Sketch");
    assert_eq!(s.parent(), "f1");
    assert_eq!(s.metadata["pinned"], true, "fields from the archive survive");
    assert_eq!(s.metadata["lastOpenedPage"], 4);
    assert_eq!(s.metadata["createdTime"], "1");
    assert!(s.file("abc/p1.rm").is_some());

    std::fs::copy(c.dir.path().join("My Sketch.rmdoc"), c.dir.path().join("Again.rmdoc")).unwrap();
    fails(c.rmapi(&["-ni", "put", "Again.rmdoc"]), "already in the library");
}

#[test]
fn mv_moves_and_renames() {
    let c = library();
    ok(c.rmapi(&["-ni", "mkdir", "Shelf"]));
    let before = library_of(&c);
    let content = one(&before, "Novel").file(".content").unwrap().1.clone();

    ok(c.rmapi(&["-ni", "mv", "/Books/Novel", "/Shelf"]));
    let l = library_of(&c);
    let shelf = one(&l, "Shelf");
    let n = one(&l, "Novel");
    assert_eq!(n.parent(), shelf.id);
    assert_eq!(n.metadata["futureField"], 7, "unknown metadata fields survive");
    assert_eq!(n.metadata["version"], 2);
    assert_ne!(n.metadata["lastModified"], "1700000000000");
    assert_eq!(n.file(".content").unwrap().1, content, "the content is not rewritten");

    ok(c.rmapi(&["-ni", "mv", "/Shelf/Novel", "/Books/Novel 2"]));
    let l = library_of(&c);
    let n = l.iter().find(|s| s.id == "d1").unwrap();
    assert_eq!((n.name(), n.parent()), ("Novel 2", "f1"));

    ok(c.rmapi(&["-ni", "mv", "/Shelf", "/Books"]));
    fails(c.rmapi(&["-ni", "mv", "/Books", "/Books/Shelf"]), "in itself");
    fails(c.rmapi(&["-ni", "mv", "/Books", "/Books/Shelf/inner"]), "in itself");
    fails(c.rmapi(&["-ni", "mv", "/Books/Shelf", "/Books/Novel 2"]), "destination entry already exists");
    fails(c.rmapi(&["-ni", "mv", "/Nothing", "/Books"]), "");
}

#[test]
fn rm_uses_the_trash() {
    let c = library();
    fails(c.rmapi(&["-ni", "rm", "/Books"]), "not empty");
    assert_eq!(ok(c.rmapi(&["-ni", "rm", "/Books/Novel"])), "deleting:  Novel\n");
    let l = library_of(&c);
    assert_eq!(one(&l, "Novel").parent(), "trash");

    ok(c.rmapi(&["-ni", "rm", "-r", "/Books"]));
    let l = library_of(&c);
    assert_eq!(one(&l, "Books").parent(), "trash");
    let (_, ls, _) = c.rmapi(&["-ni", "ls", "/trash"]);
    assert_eq!(ls, "[d]\tBooks\n[f]\tNovel\n[f]\tOld\n");

    ok(c.rmapi(&["-ni", "rm", "/trash/Old"]));
    assert!(by_name(&library_of(&c), "Old").is_empty(), "an entry in the trash is deleted for good");

    ok(c.rmapi(&["-ni", "mkdir", "A"]));
    ok(c.rmapi(&["-ni", "mkdir", "A/B"]));
    std::fs::write(c.dir.path().join("x.pdf"), tiny_pdf(1)).unwrap();
    ok(c.rmapi(&["-ni", "put", "x.pdf", "A/B"]));
    ok(c.rmapi(&["-ni", "rm", "-r", "--purge", "A"]));
    let l = library_of(&c);
    assert!(by_name(&l, "A").is_empty() && by_name(&l, "B").is_empty() && by_name(&l, "x").is_empty());
    fails(c.rmapi(&["-ni", "rm", "/trash"]), "trash");
}

#[test]
fn mput_uploads_a_tree_in_one_commit() {
    let c = library();
    let src = c.dir.path().join("src");
    std::fs::create_dir_all(src.join("Books")).unwrap();
    std::fs::create_dir_all(src.join("New/Deep")).unwrap();
    std::fs::create_dir_all(src.join(".git")).unwrap();
    std::fs::write(src.join("Books/Novel.pdf"), tiny_pdf(1)).unwrap();
    std::fs::write(src.join("Books/Second.pdf"), tiny_pdf(1)).unwrap();
    std::fs::write(src.join("New/Deep/Third.pdf"), tiny_pdf(2)).unwrap();
    std::fs::write(src.join("New/skip.txt"), b"x").unwrap();
    std::fs::write(src.join(".hidden.pdf"), tiny_pdf(1)).unwrap();
    let writes = root_writes(&c);

    let out = ok(c.rmapi(&["-ni", "mput", "--src", src.to_str().unwrap(), "/"]));
    assert_eq!(
        out,
        "dest: /\n\n/\n\
         ├── directory [Books] already exists\n\
         │   ├── document [Novel.pdf] already exists\n\
         │   └── uploading: [Second.pdf]... complete\n\
         └── creating directory [New]... complete\n    \
             └── creating directory [Deep]... complete\n        \
                 └── uploading: [Third.pdf]... complete\n\n"
    );
    assert_eq!(root_writes(&c), writes + 1, "one commit");
    let l = library_of(&c);
    assert_eq!(one(&l, "Second").parent(), "f1");
    let deep = one(&l, "Deep");
    assert_eq!(deep.parent(), one(&l, "New").id);
    assert_eq!(one(&l, "Third").parent(), deep.id);
    assert!(by_name(&l, ".hidden").is_empty() && by_name(&l, ".git").is_empty());
}

#[test]
fn nuke_asks_first() {
    let c = library();
    let run = |input: &[u8]| {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_rmapi"))
            .args(["-ni", "nuke"])
            .current_dir(c.dir.path())
            .env("RMAPI_HOST", &c.url)
            .env("RMAPI_CONFIG", c.config())
            .env("RMAPI_CACHE_DIR", c.dir.path().join("cache"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    };
    run(b"no\n");
    assert_eq!(library_of(&c).len(), 3);
    let out = run(b"YES\n");
    assert!(String::from_utf8_lossy(&out.stdout).ends_with("Nuking\n"));
    assert!(library_of(&c).is_empty());
}

#[test]
fn patch_changes_files_inside_a_document() {
    let c = library();
    let dir = tempfile::tempdir().unwrap();
    let content = dir.path().join("c.json");
    std::fs::write(&content, br#"{"fileType":"pdf","formatVersion":2,"cPages":{"pages":[]}}"#).unwrap();
    let page = dir.path().join("p.rm");
    std::fs::write(&page, b"reMarkable .lines file, version=6          ").unwrap();
    let writes = root_writes(&c);

    let out = ok(c.rmapi(&[
        "-ni",
        "patch",
        "/Books/Novel",
        &format!(".content={}", content.display()),
        &format!("page-1.rm={}", page.display()),
        &format!("d1/page-2.rm={}", page.display()),
    ]));
    assert!(out.ends_with("OK\n"), "{out}");
    assert_eq!(root_writes(&c), writes + 1, "one commit");
    let l = library_of(&c);
    let n = one(&l, "Novel");
    assert_eq!(n.id, "d1", "the id stays");
    assert_eq!(n.metadata["futureField"], 7, "the metadata is not rewritten");
    assert!(n.content["cPages"].is_object());
    assert!(n.file("d1/page-1.rm").is_some() && n.file("d1/page-2.rm").is_some() && n.file(".pdf").is_some());

    ok(c.rmapi(&["-ni", "patch", "--id", "d1", "--remove", "page-2.rm"]));
    let l = library_of(&c);
    assert!(one(&l, "Novel").file("d1/page-2.rm").is_none());

    fails(c.rmapi(&["-ni", "patch", "/Books/Novel"]), "nothing to change");
    fails(c.rmapi(&["-ni", "patch", "/Books", &format!(".content={}", content.display())]), "directory");
    fails(c.rmapi(&["-ni", "patch", "/Books/Novel", "--remove", ".metadata"]), "cannot be removed");
    fails(c.rmapi(&["-ni", "patch", "/Books/Novel", "d1/../x.rm=nope"]), "cannot read");
    fails(c.rmapi(&["-ni", "patch", "/Books/Novel", &format!("d1/../x.rm={}", page.display())]), "not a file of");
}
