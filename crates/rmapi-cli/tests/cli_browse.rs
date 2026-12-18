//! Browsing and downloading with the `rmapi` binary against a fake cloud.

mod common;

use std::io::{Read, Write};

use common::{FakeCloud, meta};

fn library() -> FakeCloud {
    let c = FakeCloud::start();
    let books = c.doc("f1", &[(".metadata", &meta("Books", "CollectionType", "")), (".content", b"{}")]);
    let novel = c.doc(
        "d1",
        &[
            (".metadata", &meta("Novel", "DocumentType", "f1")),
            (".content", br#"{"fileType":"pdf","tags":[{"name":"fiction","timestamp":1}]}"#),
            (".pdf", b"%PDF-1.4"),
        ],
    );
    let starred =
        String::from_utf8(meta("Star", "DocumentType", "f1")).unwrap().replace("\"pinned\": false", "\"pinned\": true");
    let star = c.doc("d2", &[(".metadata", starred.as_bytes()), (".content", b"{}")]);
    let slash = c.doc("d3", &[(".metadata", &meta("notes 5/7", "DocumentType", "")), (".content", b"{}")]);
    let dots = c.doc("d4", &[(".metadata", &meta("..", "DocumentType", "f1")), (".content", b"{}")]);
    let binned = c.doc("d5", &[(".metadata", &meta("Old", "DocumentType", "trash")), (".content", b"{}")]);
    c.set_root(&[books, novel, star, slash, dots, binned]);
    c
}

#[test]
fn find_filters() {
    let c = library();
    let (code, out, err) = c.rmapi(&["-ni", "find", "/"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "[d] /\n[d] /Books\n[f] /Books/..\n[f] /Books/Novel\n[f] /Books/Star\n[f] /notes 5/7\n[d] /trash\n"
    );

    let (_, out, _) = c.rmapi(&["-ni", "find", "--tag", "fiction", "/"]);
    assert_eq!(out, "[f] /Books/Novel\n");
    let (_, out, _) = c.rmapi(&["-ni", "find", "--starred", "/Books"]);
    assert_eq!(out, "[f] Books/Star\n");
    let (_, out, _) = c.rmapi(&["-ni", "find", "-c", "/Books", "N.v"]);
    assert_eq!(out, "Books/Novel\n");
    let (code, _, err) = c.rmapi(&["-ni", "find", "/", "("]);
    assert_eq!(code, 1);
    assert!(err.contains("regexp"), "{err}");
}

#[test]
fn get_writes_an_rmdoc() {
    let c = library();
    let (code, out, err) = c.rmapi(&["-ni", "get", "/Books/Novel"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("downloading: [Novel]"));
    let f = std::fs::File::open(c.dir.path().join("Novel.rmdoc")).unwrap();
    let mut z = zip::ZipArchive::new(f).unwrap();
    let mut pdf = Vec::new();
    z.by_name("d1.pdf").unwrap().read_to_end(&mut pdf).unwrap();
    assert_eq!(pdf, b"%PDF-1.4");

    let (code, _, _) = c.rmapi(&["-ni", "get", "--id", "d3"]);
    assert_eq!(code, 0);
    assert!(c.dir.path().join("notes 5_7.rmdoc").exists(), "a / in a name does not make a folder");

    let (code, _, err) = c.rmapi(&["-ni", "get", "/Books"]);
    assert_eq!(code, 1);
    assert!(err.contains("cannot download a directory"));
}

#[test]
fn mget_mirrors_a_folder() {
    let c = library();
    let out_dir = c.dir.path().join("out");
    let o = out_dir.to_str().unwrap();
    let (code, _, err) = c.rmapi(&["-ni", "mget", "-o", o, "/"]);
    assert_eq!(code, 0, "{err}");
    assert!(out_dir.join("Books").join("Novel.rmdoc").exists());
    assert!(out_dir.join("Books").join("_.rmdoc").exists(), "a document named .. stays inside");
    assert!(out_dir.join("notes 5_7.rmdoc").exists());
    assert!(!out_dir.join("trash").join("Old.rmdoc").exists(), "the trash is not downloaded");

    // Incremental: nothing changed, nothing is downloaded.
    let (code, out, _) = c.rmapi(&["-ni", "mget", "-i", "-o", o, "/"]);
    assert_eq!(code, 0);
    assert!(!out.contains("downloading"), "{out}");

    // -d removes what is no longer in the library.
    std::fs::write(out_dir.join("Books").join("Gone.rmdoc"), b"x").unwrap();
    let (code, out, _) = c.rmapi(&["-ni", "mget", "-i", "-d", "-o", o, "/"]);
    assert_eq!(code, 0);
    assert!(out.contains("Removing"), "{out}");
    assert!(!out_dir.join("Books").join("Gone.rmdoc").exists());
    assert!(out_dir.join("Books").join("Novel.rmdoc").exists());

    let (code, _, err) = c.rmapi_in(&["-ni", "mget", "-d", "/"], c.dir.path());
    assert_eq!(code, 1);
    assert!(err.contains("not removing"), "{err}");
}

#[test]
fn mget_d_keeps_the_local_copy_when_the_root_is_gone() {
    let c = library();
    let out_dir = c.dir.path().join("out");
    let o = out_dir.to_str().unwrap();
    let (code, _, err) = c.rmapi(&["-ni", "mget", "-o", o, "/"]);
    assert_eq!(code, 0, "{err}");
    c.state.lock().unwrap().root.clear();
    let (code, out, err) = c.rmapi(&["-ni", "mget", "-d", "-o", o, "/"]);
    assert_ne!(code, 0, "{out}");
    assert!(err.contains("no library root"), "{err}");
    assert!(!out.contains("Removing"), "{out}");
    assert!(out_dir.join("Books").join("Novel.rmdoc").exists());
}

#[test]
fn mget_d_does_not_empty_the_local_copy_for_an_empty_folder() {
    let c = library();
    let out_dir = c.dir.path().join("out");
    let o = out_dir.to_str().unwrap();
    let (code, _, err) = c.rmapi(&["-ni", "mget", "-o", o, "/"]);
    assert_eq!(code, 0, "{err}");
    c.set_root(&[]);
    let (code, out, err) = c.rmapi(&["-ni", "mget", "-d", "-o", o, "/"]);
    assert_ne!(code, 0, "{out}");
    assert!(err.contains("not removing anything"), "{err}");
    assert!(out_dir.join("Books").join("Novel.rmdoc").exists());
}

#[test]
fn shell_reads_commands() {
    let c = library();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_rmapi"))
        .args(["-ni"])
        .env("RMAPI_HOST", &c.url)
        .env("RMAPI_CONFIG", c.config())
        .env("RMAPI_CACHE_DIR", c.dir.path().join("cache"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"cd Books\npwd\nls -c\ncd nowhere\nexit\n").unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stdout.contains("ReMarkable Cloud API Shell, User: tester@example.com"), "{stdout}");
    assert!(stdout.contains("/Books\n"), "{stdout}");
    assert!(stdout.contains("Novel\n"), "{stdout}");
    assert!(stderr.contains("directory doesn't exist"), "{stderr}");
}
