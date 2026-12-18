//! The Rust rmapi next to the Go rmapi it replaces: the same commands against the same fake cloud. Runs only when
//! `RMAPI_GO_BIN` names a Go rmapi binary (v0.0.35):
//!
//! ```text
//! RMAPI_GO_BIN=/path/to/rmapi cargo test --test parity -- --ignored --nocapture
//! ```
//!
//! Outputs that differ on purpose are listed in `DIFFERENT` with the reason.

mod common;

use std::path::Path;
use std::process::Command;

use common::{FakeCloud, meta};

/// Commands whose output may differ, and why.
const DIFFERENT: &[(&str, &str)] = &[
    ("version", "the version number"),
    ("find --tag fiction /", "the Go flag parser needs `--tag=fiction`"),
    ("ls /trash (after writes)", "Go deleted Star; Rust moved it to the trash"),
];

/// `find` output with `/` separators, in sorted order: the Go rmapi on Windows joins paths with `\` and walks in
/// random order.
fn normalized(command: &str, out: &str) -> String {
    if !command.starts_with("find") {
        return out.to_string();
    }
    let mut lines: Vec<String> = out
        .lines()
        .map(|l| {
            let mut l = l.replace('\\', "/");
            while l.contains("//") {
                l = l.replace("//", "/");
            }
            l
        })
        .collect();
    lines.sort();
    lines.join("\n")
}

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
    let top = c.doc("d3", &[(".metadata", &meta("Top note", "DocumentType", "")), (".content", b"{}")]);
    let sub = c.doc("f2", &[(".metadata", &meta("Inner", "CollectionType", "f1")), (".content", b"{}")]);
    let binned = c.doc("d5", &[(".metadata", &meta("Old", "DocumentType", "trash")), (".content", b"{}")]);
    c.set_root(&[books, novel, star, top, sub, binned]);
    c
}

fn run(bin: &Path, c: &FakeCloud, args: &[&str], home: &Path) -> (i32, String, String) {
    std::fs::create_dir_all(home).unwrap();
    let out = Command::new(bin)
        .args(args)
        .current_dir(home)
        .env("RMAPI_HOST", &c.url)
        .env("RMAPI_CONFIG", c.config())
        .env("RMAPI_CACHE_DIR", home.join("cache"))
        .env("LOCALAPPDATA", home)
        .env("XDG_CACHE_HOME", home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("RMAPI_AUTH")
        .env_remove("RMAPI_TRACE")
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
    )
}

#[test]
#[ignore = "needs RMAPI_GO_BIN"]
fn same_output_as_the_go_rmapi() {
    let Ok(go) = std::env::var("RMAPI_GO_BIN") else {
        eprintln!("RMAPI_GO_BIN is not set; nothing compared");
        return;
    };
    let go = Path::new(&go);
    let rust = Path::new(env!("CARGO_BIN_EXE_rmapi"));
    let c = library();
    let commands: &[&[&str]] = &[
        &["ls"],
        &["ls", "/Books"],
        &["ls", "-c", "/Books"],
        &["ls", "-d", "/Books"],
        &["ls", "-r", "/Books"],
        &["ls", "/trash"],
        &["ls", "/Books/N*"],
        &["ls", "/nowhere"],
        &["find", "/"],
        &["find", "-c", "/Books"],
        &["find", "--tag", "fiction", "/"],
        &["find", "--tag=fiction", "/"],
        &["find", "--starred", "/"],
        &["find", "/", "N.v"],
        &["stat", "/Books/Novel"],
        &["account"],
        &["version"],
    ];
    let mut differences = Vec::new();
    for args in commands {
        let line = args.join(" ");
        let mut go_args = vec!["-ni"];
        go_args.extend_from_slice(args);
        let g = run(go, &c, &go_args, &c.dir.path().join("go"));
        let r = run(rust, &c, &go_args, &c.dir.path().join("rust"));
        // The Go rmapi exits 1 on every failure; this one tells failures apart (docs/USAGE.md, "Exit codes").
        let same = (g.0 == 0) == (r.0 == 0) && normalized(&line, &g.1) == normalized(&line, &r.1);
        let expected = DIFFERENT.iter().find(|(cmd, _)| *cmd == line);
        println!(
            "{} {line}",
            if same {
                "same     "
            } else if expected.is_some() {
                "expected "
            } else {
                "DIFFERENT"
            }
        );
        if !same && expected.is_none() {
            differences.push(format!(
                "`{line}`\n  go   ({}): {:?}\n       {:?}\n  rust ({}): {:?}\n       {:?}",
                g.0, g.1, g.2, r.0, r.1, r.2
            ));
        }
    }
    assert!(differences.is_empty(), "outputs differ:\n{}", differences.join("\n"));
}

#[test]
#[ignore = "needs RMAPI_GO_BIN"]
fn same_writes_as_the_go_rmapi() {
    let Ok(go) = std::env::var("RMAPI_GO_BIN") else {
        eprintln!("RMAPI_GO_BIN is not set; nothing compared");
        return;
    };
    let go = Path::new(&go);
    let rust = Path::new(env!("CARGO_BIN_EXE_rmapi"));
    let (cg, cr) = (library(), library());
    for c in [&cg, &cr] {
        std::fs::write(c.dir.path().join("Paper.pdf"), b"%PDF-1.4\n%%EOF\n").unwrap();
    }
    let commands: &[&[&str]] = &[
        &["mkdir", "/Books/New"],
        &["mkdir", "/Books/New"],
        &["mkdir", "/Nowhere/x"],
        &["put", "../Paper.pdf", "/Books/New"],
        &["put", "../Paper.pdf", "/Books/New"],
        &["mv", "/Top note", "/Books"],
        &["mv", "/Books/Novel", "/Books/Renamed"],
        &["mv", "/Books", "/Books/Inner"],
        &["rm", "/Books/Star"],
        &["rm", "/Books/Inner/nothing"],
        &["find", "/"],
        &["ls", "/trash"],
    ];
    let mut differences = Vec::new();
    for (i, args) in commands.iter().enumerate() {
        let mut line = args.join(" ");
        if i + 2 >= commands.len() {
            line.push_str(" (after writes)");
        }
        let mut a = vec!["-ni"];
        a.extend_from_slice(args);
        let g = run(go, &cg, &a, &cg.dir.path().join("go"));
        let r = run(rust, &cr, &a, &cr.dir.path().join("rust"));
        let same = (g.0 == 0) == (r.0 == 0) && normalized(&line, &g.1) == normalized(&line, &r.1);
        let expected = DIFFERENT.iter().find(|(cmd, _)| *cmd == line);
        println!(
            "{} {line}",
            if same {
                "same     "
            } else if expected.is_some() {
                "expected "
            } else {
                "DIFFERENT"
            }
        );
        if !same && expected.is_none() {
            differences.push(format!(
                "`{line}`\n  go   ({}): {:?}\n       {:?}\n  rust ({}): {:?}\n       {:?}",
                g.0, g.1, g.2, r.0, r.1, r.2
            ));
        }
    }
    assert!(differences.is_empty(), "outputs differ:\n{}", differences.join("\n"));
}
