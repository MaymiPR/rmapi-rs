//! A small sync server for tests of the command line: the token endpoints, the root and the blob store, in memory.

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use base64::Engine;
use sha2::{Digest, Sha256};

#[derive(Default)]
pub struct CloudState {
    pub blobs: HashMap<String, Vec<u8>>,
    pub root: String,
    pub generation: i64,
    /// (method, path, rm-filename) of every request.
    pub requests: Vec<(String, String, String)>,
}

pub struct FakeCloud {
    pub url: String,
    pub state: Arc<Mutex<CloudState>>,
    pub dir: tempfile::TempDir,
}

pub fn sha(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// A user token that expires in 2100.
pub fn user_token() -> String {
    let e = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    format!(
        "{}.{}.sig",
        e.encode(r#"{"alg":"HS256"}"#),
        e.encode(r#"{"exp":4102444800,"auth0-profile":{"Email":"tester@example.com"}}"#)
    )
}

impl FakeCloud {
    pub fn start() -> FakeCloud {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr().to_ip().unwrap());
        let state = Arc::new(Mutex::new(CloudState::default()));
        let st = state.clone();
        std::thread::spawn(move || {
            for mut req in server.incoming_requests() {
                let mut body = Vec::new();
                let _ = req.as_reader().read_to_end(&mut body);
                let method = req.method().to_string();
                let path = req.url().to_string();
                let name = req
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("rm-filename"))
                    .map(|h| h.value.to_string())
                    .unwrap_or_default();
                let (status, out) = handle(&st, &method, &path, &name, &body);
                let _ = req.respond(tiny_http::Response::from_data(out).with_status_code(status));
            }
        });
        FakeCloud { url, state, dir: tempfile::tempdir().unwrap() }
    }

    /// Writes a config with tokens, so commands run without pairing.
    pub fn config(&self) -> PathBuf {
        let p = self.dir.path().join("rmapi.conf");
        if !p.exists() {
            std::fs::write(&p, format!("devicetoken: device\nusertoken: {}\n", user_token())).unwrap();
        }
        p
    }

    /// Runs the rmapi binary against this cloud; returns (status, stdout, stderr).
    pub fn rmapi(&self, args: &[&str]) -> (i32, String, String) {
        self.rmapi_in(args, self.dir.path())
    }

    pub fn rmapi_in(&self, args: &[&str], cwd: &Path) -> (i32, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_rmapi"))
            .args(args)
            .current_dir(cwd)
            .env("RMAPI_HOST", &self.url)
            .env("RMAPI_CONFIG", self.config())
            .env("RMAPI_CACHE_DIR", self.dir.path().join("cache"))
            .env_remove("RMAPI_AUTH")
            .env_remove("RMAPI_TRACE")
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    pub fn blob(&self, hash: &str) -> Vec<u8> {
        self.state.lock().unwrap().blobs.get(hash).cloned().unwrap_or_default()
    }

    pub fn put(&self, data: &[u8]) -> String {
        let h = sha(data);
        self.state.lock().unwrap().blobs.insert(h.clone(), data.to_vec());
        h
    }

    /// Adds a document the way the tablet stores it, and returns its root row.
    pub fn doc(&self, id: &str, files: &[(&str, &[u8])]) -> String {
        let mut rows: Vec<(String, String, usize)> =
            files.iter().map(|(ext, data)| (format!("{id}{ext}"), self.put(data), data.len())).collect();
        rows.sort();
        let mut index = String::from("3\n");
        let mut hh = Sha256::new();
        for (name, hash, size) in &rows {
            index.push_str(&format!("{hash}:0:{name}:0:{size}\n"));
            hh.update(hex::decode(hash).unwrap());
        }
        let doc_hash = hex::encode(hh.finalize());
        self.state.lock().unwrap().blobs.insert(doc_hash.clone(), index.into_bytes());
        let total: usize = rows.iter().map(|r| r.2).sum();
        format!("{doc_hash}:80000000:{id}:{}:{total}", rows.len())
    }

    /// Makes `rows` the library root (schema 3).
    pub fn set_root(&self, rows: &[String]) {
        let mut rows = rows.to_vec();
        rows.sort_by_key(|r| r.split(':').nth(2).unwrap().to_string());
        let mut index = String::from("3\n");
        let mut hh = Sha256::new();
        for r in &rows {
            index.push_str(r);
            index.push('\n');
            hh.update(hex::decode(r.split(':').next().unwrap()).unwrap());
        }
        let h = hex::encode(hh.finalize());
        let mut s = self.state.lock().unwrap();
        s.blobs.insert(h.clone(), index.into_bytes());
        s.root = h;
        s.generation += 1;
    }

    /// The current root index as text.
    pub fn root_index(&self) -> String {
        let s = self.state.lock().unwrap();
        String::from_utf8(s.blobs.get(&s.root).cloned().unwrap_or_default()).unwrap()
    }
}

pub fn meta(name: &str, kind: &str, parent: &str) -> Vec<u8> {
    format!(
        "{{\n  \"createdTime\": \"1\",\n  \"lastModified\": \"1700000000000\",\n  \"new\": false,\n  \"parent\": \"{parent}\",\n  \"pinned\": false,\n  \"source\": \"\",\n  \"type\": \"{kind}\",\n  \"visibleName\": \"{name}\",\n  \"version\": 1\n}}"
    )
    .into_bytes()
}

fn handle(st: &Mutex<CloudState>, method: &str, path: &str, name: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let mut s = st.lock().unwrap();
    s.requests.push((method.to_string(), path.to_string(), name.to_string()));
    match (method, path) {
        ("POST", "/token/json/2/device/new") => (200, b"device".to_vec()),
        ("POST", "/token/json/2/user/new") => (200, user_token().into_bytes()),
        ("GET", "/sync/v4/root") => {
            let j = if s.root.is_empty() {
                format!(r#"{{"generation":{},"schemaVersion":3}}"#, s.generation)
            } else {
                format!(r#"{{"hash":"{}","generation":{},"schemaVersion":3}}"#, s.root, s.generation)
            };
            (200, j.into_bytes())
        }
        ("PUT", "/sync/v3/root") => {
            let v: serde_json::Value = serde_json::from_slice(body).unwrap();
            let generation = v["generation"].as_i64().unwrap();
            let hash = v["hash"].as_str().unwrap().to_string();
            if generation != s.generation {
                return (412, Vec::new());
            }
            if !s.blobs.contains_key(&hash) {
                return (400, b"missing root blob".to_vec());
            }
            s.root = hash.clone();
            s.generation += 1;
            (200, format!(r#"{{"hash":"{hash}","generation":{}}}"#, s.generation).into_bytes())
        }
        (_, p) if p.starts_with("/sync/v3/files/") => {
            let hash = p.trim_start_matches("/sync/v3/files/").to_string();
            if !name.contains('.') && name != "roothash" {
                return (400, br#"{"message":"unexpected 'rm-filename' http header"}"#.to_vec());
            }
            if method == "PUT" {
                s.blobs.insert(hash, body.to_vec());
                (200, Vec::new())
            } else {
                match s.blobs.get(&hash) {
                    Some(b) => (200, b.clone()),
                    None => (404, Vec::new()),
                }
            }
        }
        _ => (404, Vec::new()),
    }
}
