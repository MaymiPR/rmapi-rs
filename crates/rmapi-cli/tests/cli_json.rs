//! `-json` results of the commands that change or fetch something, and the exit codes.

mod common;

use common::{FakeCloud, meta};
use serde_json::Value;

fn library() -> FakeCloud {
    let c = FakeCloud::start();
    let books = c.doc("f1", &[(".metadata", &meta("Books", "CollectionType", "")), (".content", b"{}")]);
    let novel = c.doc(
        "d1",
        &[
            (".metadata", &meta("Novel", "DocumentType", "f1")),
            (".content", br#"{"fileType":"pdf","formatVersion":2}"#),
            (".pdf", b"%PDF-1.4"),
        ],
    );
    c.set_root(&[books, novel]);
    c
}

/// Runs a command with `-json`; it must succeed and print only JSON.
fn json(c: &FakeCloud, args: &[&str]) -> Value {
    let mut all = vec!["-ni", "-json"];
    all.extend_from_slice(args);
    let (code, out, err) = c.rmapi(&all);
    assert_eq!(code, 0, "{args:?}\nstdout: {out}\nstderr: {err}");
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{args:?} printed more than JSON ({e}): {out}"))
}

#[test]
fn write_commands_print_what_they_did() {
    let c = library();
    let shelf = json(&c, &["mkdir", "/Shelf"]);
    assert_eq!((shelf["name"].as_str(), shelf["type"].as_str()), (Some("Shelf"), Some("CollectionType")));
    assert_eq!(shelf["path"], "/Shelf");
    let id = shelf["id"].as_str().unwrap().to_string();
    assert_eq!(id.len(), 36, "a new uuid");
    assert_eq!(json(&c, &["mkdir", "/Shelf"])["id"], id.as_str(), "an existing folder is returned as it is");

    let pdf = c.dir.path().join("Paper.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();
    let paper = json(&c, &["put", pdf.to_str().unwrap(), "/Shelf"]);
    assert_eq!((paper["path"].as_str(), paper["parent"].as_str()), (Some("/Shelf/Paper"), Some(id.as_str())));
    let paper_id = paper["id"].as_str().unwrap().to_string();

    let moved = json(&c, &["mv", "/Shelf/Paper", "/Books/Renamed"]);
    assert_eq!(moved[0]["id"], paper_id.as_str());
    assert_eq!(moved[0]["path"], "/Books/Renamed");
    assert_eq!(moved[0]["version"], 2);

    let page = c.dir.path().join("p.rm");
    std::fs::write(&page, b"page").unwrap();
    let patched = json(&c, &["patch", "/Books/Renamed", &format!("p1.rm={}", page.display())]);
    assert_eq!(patched["id"], paper_id.as_str());

    let out = c.dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let got = json(&c, &["get", "--extract", "-o", out.to_str().unwrap(), "/Books/Renamed"]);
    assert_eq!(got["id"], paper_id.as_str());
    let folder = out.join("Renamed");
    assert_eq!(got["file"], folder.display().to_string());
    assert_eq!(got["files"].as_array().unwrap().len(), 4, "metadata, content, pdf and the page");
    assert_eq!(std::fs::read(folder.join(&paper_id).join("p1.rm")).unwrap(), b"page");
    assert!(folder.join(format!("{paper_id}.pdf")).exists());

    let got = json(&c, &["get", "-o", out.to_str().unwrap(), "/Books/Novel"]);
    assert_eq!(got["file"], out.join("Novel.rmdoc").display().to_string());

    let removed = json(&c, &["rm", "/Books/Renamed", "/Shelf"]);
    assert_eq!(removed.as_array().unwrap().len(), 2);
    assert_eq!((removed[0]["id"].as_str(), removed[0]["purged"].as_bool()), (Some(paper_id.as_str()), Some(false)));
    assert_eq!(removed[0]["path"], "/Books/Renamed");
    let purged = json(&c, &["rm", "/trash/Renamed"]);
    assert_eq!(purged[0]["purged"], true);
}

#[test]
fn exit_codes_tell_failures_apart() {
    let c = library();
    assert_eq!(c.rmapi(&["-ni", "frobnicate"]).0, 2, "unknown command");
    assert_eq!(c.rmapi(&["-ni", "ls", "--bogus"]).0, 2, "unknown flag");
    assert_eq!(c.rmapi(&["-ni", "--bogus"]).0, 2, "unknown option");
    assert_eq!(c.rmapi(&["-ni", "stat", "/Nope"]).0, 3);
    assert_eq!(c.rmapi(&["-ni", "get", "--id", "nope"]).0, 3);
    assert_eq!(c.rmapi(&["-ni", "rm", "/Nope"]).0, 3);
    assert_eq!(c.rmapi(&["-ni", "get", "/Books"]).0, 1, "other failures");

    std::fs::write(c.config(), "").unwrap();
    let (code, _, err) = c.rmapi(&["-ni", "ls", "/"]);
    assert_eq!(code, 4, "not paired: {err}");
}
