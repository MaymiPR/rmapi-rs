//! The transport against a local HTTP server: headers, retries and token renewal.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmapi::config::Hosts;
use rmapi::transport::{RetryPolicy, Tokens, Transport, TransportOptions};

struct Seen {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
}

/// A canned reply: status, extra headers, body.
type Reply = (u16, Vec<(&'static str, &'static str)>, &'static str);

/// Serves `replies` in order (status, extra headers, body) and records each request.
fn server(replies: Vec<Reply>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let s = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", s.server_addr().to_ip().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for (status, headers, body) in replies {
            let mut req = match s.recv_timeout(Duration::from_secs(10)) {
                Ok(Some(r)) => r,
                _ => return,
            };
            let mut ignored = Vec::new();
            let _ = req.as_reader().read_to_end(&mut ignored);
            log.lock().unwrap().push(Seen {
                method: req.method().to_string(),
                url: req.url().to_string(),
                headers: req
                    .headers()
                    .iter()
                    .map(|h| (h.field.to_string().to_lowercase(), h.value.to_string()))
                    .collect(),
            });
            let mut resp = tiny_http::Response::from_string(body).with_status_code(status);
            for (k, v) in headers {
                resp.add_header(tiny_http::Header::from_bytes(k, v).unwrap());
            }
            let _ = req.respond(resp);
        }
    });
    (addr, seen)
}

fn transport(addr: &str, on_refresh: Option<rmapi::transport::TokenSink>) -> Arc<Transport> {
    let hosts = Hosts { auth: addr.into(), sync: addr.into(), connect: addr.into() };
    let retry = RetryPolicy { attempts: 4, base: Duration::from_millis(5), max: Duration::from_millis(50) };
    Transport::new(
        hosts,
        Tokens { device: "dev".into(), user: "old".into() },
        TransportOptions { retry, on_refresh, ..Default::default() },
    )
    .unwrap()
}

fn header<'a>(s: &'a Seen, name: &str) -> Option<&'a str> {
    s.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

#[test]
fn blob_upload_headers() {
    let (addr, seen) = server(vec![(200, vec![], "")]);
    let t = transport(&addr, None);
    t.put_blob("abc", "doc", &[0u8; 32]).unwrap();
    let s = &seen.lock().unwrap()[0];
    assert_eq!(s.method, "PUT");
    assert_eq!(s.url, "/sync/v3/files/abc");
    assert_eq!(header(s, "rm-filename"), Some("doc.docSchema"));
    assert_eq!(header(s, "x-goog-hash"), Some("crc32c=ipE2qg=="));
    assert_eq!(header(s, "authorization"), Some("Bearer old"));
}

#[test]
fn retries_429_and_5xx() {
    let (addr, seen) = server(vec![(429, vec![("Retry-After", "0")], ""), (503, vec![], ""), (200, vec![], "data")]);
    let t = transport(&addr, None);
    assert_eq!(t.get_blob("h", "x.content").unwrap(), b"data");
    assert_eq!(seen.lock().unwrap().len(), 3);
}

#[test]
fn gives_up_after_the_last_attempt() {
    let (addr, _) = server(vec![(500, vec![], "a"), (500, vec![], "b"), (500, vec![], "c"), (500, vec![], "d")]);
    let t = transport(&addr, None);
    let e = t.get_blob("h", "x.content").unwrap_err().to_string();
    assert!(e.contains("500"), "{e}");
}

#[test]
fn renews_the_user_token_on_401() {
    let (addr, seen) = server(vec![
        (401, vec![], ""),
        (200, vec![], "new-token"),
        (200, vec![], r#"{"hash":"r","generation":7,"schemaVersion":3}"#),
    ]);
    let saved = Arc::new(Mutex::new(None));
    let sink = saved.clone();
    let t = transport(&addr, Some(Box::new(move |tok: &Tokens| *sink.lock().unwrap() = Some(tok.clone()))));
    let root = t.get_root().unwrap();
    assert_eq!(root.generation, 7);
    assert_eq!(root.schema_version, Some(3));
    let seen = seen.lock().unwrap();
    assert_eq!(seen[1].url, "/token/json/2/user/new");
    assert_eq!(header(&seen[1], "authorization"), Some("Bearer dev"));
    assert_eq!(header(&seen[2], "authorization"), Some("Bearer new-token"));
    assert_eq!(saved.lock().unwrap().as_ref().unwrap().user, "new-token");
}

#[test]
fn root_write_conflict_and_user_token_refusal() {
    let (addr, _) = server(vec![(412, vec![], ""), (400, vec![], "")]);
    let t = transport(&addr, None);
    assert!(matches!(t.put_root("h", 1, false), Err(rmapi::Error::WrongGeneration)));
    assert!(matches!(t.new_user_token(), Err(rmapi::Error::UserTokenRefused { status: 400 })));
}

#[test]
fn an_empty_cloud_has_no_root() {
    let (addr, _) = server(vec![(404, vec![], "")]);
    assert_eq!(transport(&addr, None).get_root().unwrap(), Default::default());
}
