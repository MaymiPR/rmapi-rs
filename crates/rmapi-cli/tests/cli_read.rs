//! The read commands of the `rmapi` binary against a fake cloud.

mod common;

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
    let note = c.doc("d2", &[(".metadata", &meta("Notes", "DocumentType", "")), (".content", b"{}")]);
    let binned = c.doc("d3", &[(".metadata", &meta("Old", "DocumentType", "trash"))]);
    c.set_root(&[books, novel, note, binned]);
    c
}

#[test]
fn ls_lists_a_folder() {
    let c = library();
    let (code, out, err) = c.rmapi(&["-ni", "ls", "/"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "[d]\tBooks\n[f]\tNotes\n[d]\ttrash\n");

    let (_, out, _) = c.rmapi(&["-ni", "ls", "-c", "-d", "/"]);
    assert_eq!(out, "Books/\ntrash/\nNotes\n");

    let (_, out, _) = c.rmapi(&["-ni", "ls", "/trash"]);
    assert_eq!(out, "[f]\tOld\n");
}

#[test]
fn ls_json_and_stat() {
    let c = library();
    let (code, out, err) = c.rmapi(&["-ni", "-json", "ls", "/Books"]);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v[0]["id"], "d1");
    assert_eq!(v[0]["type"], "DocumentType");
    assert_eq!(v[0]["tags"][0], "fiction");
    assert_eq!(v[0]["modifiedClient"], "2023-11-14T22:13:20Z");

    let (code, out, _) = c.rmapi(&["-ni", "stat", "/Books/Novel"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["ID"], "d1");
    assert_eq!(v["Parent"], "f1");
    assert_eq!(v["Version"], 1);

    let (code, _, err) = c.rmapi(&["-ni", "stat", "/Nope"]);
    assert_eq!(code, 3, "not found");
    assert!(err.contains("doesn't exist"), "{err}");
}

#[test]
fn every_request_names_a_file_with_an_extension() {
    let c = library();
    assert_eq!(c.rmapi(&["-ni", "ls"]).0, 0);
    for (m, p, name) in &c.state.lock().unwrap().requests {
        if p.starts_with("/sync/v3/files/") {
            assert!(name.contains('.'), "{m} {p} sent rm-filename '{name}'");
        }
    }
}

#[test]
fn the_cache_avoids_downloads() {
    let c = library();
    assert_eq!(c.rmapi(&["-ni", "ls"]).0, 0);
    let first = c.state.lock().unwrap().requests.len();
    assert_eq!(c.rmapi(&["-ni", "ls"]).0, 0);
    let second = c.state.lock().unwrap().requests.len() - first;
    assert_eq!(second, 1, "only the root is read again");
}

#[test]
fn pairs_with_a_one_time_code() {
    let c = FakeCloud::start();
    let conf = c.dir.path().join("rmapi.conf");
    std::fs::write(&conf, "").unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_rmapi"))
        .args(["ls"])
        .env("RMAPI_HOST", &c.url)
        .env("RMAPI_CONFIG", &conf)
        .env("RMAPI_CACHE_DIR", c.dir.path().join("cache"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child.stdin.take().unwrap().write_all(b"short\nabcdefgh\n")?;
            child.wait_with_output()
        })
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.contains(&format!("{}/device/browser/connect", c.url)), "{err}");
    let saved = std::fs::read_to_string(&conf).unwrap();
    assert!(saved.contains("devicetoken: device"), "{saved}");
    assert!(saved.contains("usertoken: "), "{saved}");
    assert!(saved.contains(&format!("authhost: '{}'", c.url)), "the hosts are saved with the tokens: {saved}");

    // without RMAPI_HOST, the saved host is used
    let ls = std::process::Command::new(env!("CARGO_BIN_EXE_rmapi"))
        .args(["-ni", "ls"])
        .env_remove("RMAPI_HOST")
        .env_remove("RMAPI_AUTH")
        .env("RMAPI_CONFIG", &conf)
        .env("RMAPI_CACHE_DIR", c.dir.path().join("cache"))
        .output()
        .unwrap();
    assert!(ls.status.success(), "{}", String::from_utf8_lossy(&ls.stderr));

    // another host never gets these tokens
    let other = FakeCloud::start();
    let elsewhere = std::process::Command::new(env!("CARGO_BIN_EXE_rmapi"))
        .args(["-ni", "ls"])
        .env("RMAPI_HOST", &other.url)
        .env("RMAPI_CONFIG", &conf)
        .env("RMAPI_CACHE_DIR", c.dir.path().join("cache"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&elsewhere.stderr);
    assert!(!elsewhere.status.success());
    assert!(err.contains("were issued by"), "{err}");
    assert!(other.state.lock().unwrap().requests.is_empty(), "no request reaches the other host");
    assert_eq!(std::fs::read_to_string(&conf).unwrap(), saved, "the tokens are kept");
}

#[test]
fn a_config_without_hosts_sends_nothing_until_its_host_is_named() {
    let c = FakeCloud::start();
    let conf = c.config();
    let before = std::fs::read_to_string(&conf).unwrap();
    let run = |host: Option<&str>| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_rmapi"));
        cmd.args(["-ni", "ls"])
            .env_remove("RMAPI_HOST")
            .env_remove("RMAPI_AUTH")
            .env("RMAPI_CONFIG", &conf)
            .env("RMAPI_CACHE_DIR", c.dir.path().join("cache"));
        if let Some(h) = host {
            cmd.env("RMAPI_HOST", h);
        }
        cmd.output().unwrap()
    };
    let out = run(None);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(err.contains("saved without their host"), "{err}");
    assert_eq!(std::fs::read_to_string(&conf).unwrap(), before, "the tokens are kept");
    assert!(c.state.lock().unwrap().requests.is_empty(), "no request is sent");

    // named once, the host checks the device token and is saved with it
    let out = run(Some(&c.url));
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let saved = std::fs::read_to_string(&conf).unwrap();
    assert!(saved.contains(&format!("authhost: '{}'", c.url)), "{saved}");
    assert!(c.state.lock().unwrap().requests.iter().any(|r| r.1.contains("token")), "a fresh user token is asked for");
    let out = run(None);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn names_are_printed_without_control_characters() {
    let c = FakeCloud::start();
    let doc = c.doc("d1", &[(".metadata", &meta(r"bad\u001b[31mname\nfake", "DocumentType", "")), (".content", b"{}")]);
    c.set_root(&[doc]);
    let (code, out, err) = c.rmapi(&["-ni", "ls"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("bad?[31mname?fake"), "{out}");
    assert!(!out.contains('\u{1b}'));
    let (code, out, _) = c.rmapi(&["-ni", "find", "/"]);
    assert_eq!(code, 0);
    assert!(!out.contains('\u{1b}'), "{out}");
}

#[test]
fn every_command_s_help_and_version_need_no_pairing_and_no_cloud() {
    let c = FakeCloud::start();
    std::fs::write(c.config(), "").unwrap();
    let commands = [
        "account", "refresh", "pwd", "cd", "ls", "stat", "find", "get", "geta", "text", "mget", "mkdir", "put", "mput",
        "mv", "patch", "rm", "nuke", "version", "reset", "help",
    ];
    for cmd in commands {
        for flag in ["--help", "-h"] {
            let (code, out, err) = c.rmapi(&[cmd, flag]);
            assert_eq!(code, 0, "{cmd} {flag}: {err}");
            assert!(out.contains(cmd), "{cmd} {flag} prints its usage: {out}");
            assert!(!err.contains("one-time code"), "{cmd} {flag} does not ask to pair: {err}");
        }
        let (code, out, err) = c.rmapi(&[cmd, "--version"]);
        assert_eq!((code, out.trim()), (0, env!("CARGO_PKG_VERSION")), "{cmd} --version: {err}");
    }
    let (code, _, _) = c.rmapi(&["frobnicate", "--help"]);
    assert_eq!(code, 2);
    for flag in ["--version", "-V"] {
        let (code, out, _) = c.rmapi(&[flag]);
        assert_eq!((code, out.trim()), (0, env!("CARGO_PKG_VERSION")));
    }
    assert!(c.state.lock().unwrap().requests.is_empty(), "nothing reaches the cloud");
    assert_eq!(std::fs::read_to_string(c.config()).unwrap(), "", "the config is untouched");
}

#[test]
fn help_and_version_need_no_cloud() {
    let c = FakeCloud::start();
    let (code, out, _) = c.rmapi(&["version"]);
    assert_eq!((code, out.trim()), (0, env!("CARGO_PKG_VERSION")));
    let (code, out, _) = c.rmapi(&["help"]);
    assert_eq!(code, 0);
    assert!(out.contains("ls"));
    assert!(c.state.lock().unwrap().requests.is_empty());
}
