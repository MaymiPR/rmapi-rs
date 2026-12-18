//! HTTP to the auth and sync hosts.
//!
//! Every blob upload carries `x-goog-hash: crc32c=<base64>` and an `rm-filename` header with an extension (the
//! cloud rejects bare names). 429, 5xx and network errors are retried with exponential backoff and jitter, honoring
//! `Retry-After`; a 401 on a sync request renews the user token once and retries.

use std::io::Read;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use base64::Engine;
use serde::Serialize;

use crate::config::Hosts;
use crate::error::{Error, Result};

/// The tokens a client holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tokens {
    /// The device token, from pairing.
    pub device: String,
    /// The user token, renewed from the device token.
    pub user: String,
}

/// Called with the new tokens after a refresh, so they can be saved.
pub type TokenSink = Box<dyn Fn(&Tokens) + Send + Sync>;

/// How often and how long to retry.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// How many tries a request gets, the first one included.
    pub attempts: u32,
    /// The wait before the first retry; it doubles each time.
    pub base: Duration,
    /// The longest wait between two tries.
    pub max: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        RetryPolicy { attempts: 6, base: Duration::from_millis(500), max: Duration::from_secs(30) }
    }
}

/// Settings for [`Transport::new`].
#[derive(Default)]
pub struct TransportOptions {
    /// How requests are retried.
    pub retry: RetryPolicy,
    /// PEM file with the CA certificates to trust instead of the built-in roots.
    pub ca_file: Option<std::path::PathBuf>,
    /// Called with the new tokens after a refresh.
    pub on_refresh: Option<TokenSink>,
}

pub use crate::sync::RootInfo;

#[derive(Serialize)]
struct RootPut<'a> {
    broadcast: bool,
    hash: &'a str,
    generation: i64,
}

#[derive(Serialize)]
struct DeviceTokenRequest<'a> {
    code: &'a str,
    #[serde(rename = "deviceDesc")]
    device_desc: &'a str,
    #[serde(rename = "deviceID")]
    device_id: &'a str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Auth {
    Empty,
    Device,
    User,
}

struct Reply {
    status: u16,
    body: Vec<u8>,
}

/// A client for one cloud.
pub struct Transport {
    agent: ureq::Agent,
    /// The hosts this client talks to.
    pub hosts: Hosts,
    tokens: RwLock<Tokens>,
    refresh_lock: Mutex<()>,
    on_refresh: Option<TokenSink>,
    retry: RetryPolicy,
}

/// The device description the cloud stores for a paired rmapi.
pub const DEVICE_DESC: &str = "desktop-linux";
const USER_AGENT: &str = concat!("rmapi/", env!("CARGO_PKG_VERSION"));
/// The largest reply read from a server, 1 GiB: a larger one is an error, not an allocation.
pub const MAX_REPLY: u64 = 1 << 30;

impl Transport {
    /// Builds a client; fails when `ca_file` cannot be read or holds no PEM certificate.
    pub fn new(hosts: Hosts, tokens: Tokens, options: TransportOptions) -> Result<Arc<Transport>> {
        let mut cfg = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(300)))
            .timeout_connect(Some(Duration::from_secs(30)))
            .user_agent(USER_AGENT);
        if let Some(path) = &options.ca_file {
            let pem = std::fs::read(path)?;
            let mut certs = Vec::new();
            for item in ureq::tls::parse_pem(&pem) {
                if let Ok(ureq::tls::PemItem::Certificate(c)) = item {
                    certs.push(c);
                }
            }
            if certs.is_empty() {
                return Err(Error::Invalid(format!("{} holds no PEM certificate", path.display())));
            }
            let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::new_with_certs(&certs)).build();
            cfg = cfg.tls_config(tls);
        }
        Ok(Arc::new(Transport {
            agent: cfg.build().into(),
            hosts,
            tokens: RwLock::new(tokens),
            refresh_lock: Mutex::new(()),
            on_refresh: options.on_refresh,
            retry: options.retry,
        }))
    }

    /// The tokens in use now.
    pub fn tokens(&self) -> Tokens {
        self.tokens.read().expect("token lock").clone()
    }

    /// Replaces the tokens in use.
    pub fn set_tokens(&self, t: Tokens) {
        *self.tokens.write().expect("token lock") = t;
    }

    // ---- auth -------------------------------------------------------------------------------------------------

    /// Pairs with a one-time code and returns the device token.
    pub fn new_device_token(&self, code: &str) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        let body = serde_json::to_vec(&DeviceTokenRequest { code, device_desc: DEVICE_DESC, device_id: &id })?;
        let url = format!("{}/token/json/2/device/new", self.hosts.auth);
        let r = self.request("POST", &url, Auth::Empty, &[("content-type", "application/json".into())], Some(&body))?;
        match r.status {
            200..=299 => Ok(String::from_utf8_lossy(&r.body).trim().to_string()),
            s => Err(status_error("POST", &url, s, &r.body)),
        }
    }

    /// Mints a user token from the device token.
    pub fn new_user_token(&self) -> Result<String> {
        let url = format!("{}/token/json/2/user/new", self.hosts.auth);
        let r = self.request("POST", &url, Auth::Device, &[], Some(&[]))?;
        match r.status {
            200..=299 => Ok(String::from_utf8_lossy(&r.body).trim().to_string()),
            401 => Err(Error::Unauthorized),
            400 | 403 => Err(Error::UserTokenRefused { status: r.status }),
            s => Err(status_error("POST", &url, s, &r.body)),
        }
    }

    /// Renews the user token after `stale` was refused, unless another thread already did.
    fn refresh_user_token(&self, stale: &str) -> Result<()> {
        let _guard = self.refresh_lock.lock().expect("refresh lock");
        if self.tokens.read().expect("token lock").user != stale {
            return Ok(());
        }
        log::info!("user token refused, renewing it");
        let user = self.new_user_token()?;
        let tokens = {
            let mut t = self.tokens.write().expect("token lock");
            t.user = user;
            t.clone()
        };
        if let Some(sink) = &self.on_refresh {
            sink(&tokens);
        }
        Ok(())
    }

    // ---- sync -------------------------------------------------------------------------------------------------

    /// Reads the library root. An empty cloud has an empty hash and generation 0.
    pub fn get_root(&self) -> Result<RootInfo> {
        let url = format!("{}/sync/v4/root", self.hosts.sync);
        let r = self.sync_request("GET", &url, &[], None)?;
        match r.status {
            200..=299 => Ok(serde_json::from_slice(&r.body)?),
            404 => Ok(RootInfo::default()),
            s => Err(status_error("GET", &url, s, &r.body)),
        }
    }

    /// Points the library root at `hash`, if the server is still at `generation`. Returns the new generation.
    pub fn put_root(&self, hash: &str, generation: i64, broadcast: bool) -> Result<i64> {
        let url = format!("{}/sync/v3/root", self.hosts.sync);
        let body = serde_json::to_vec(&RootPut { broadcast, hash, generation })?;
        let headers = [("rm-filename", "roothash".to_string()), ("content-type", "application/json".to_string())];
        let r = self.sync_request("PUT", &url, &headers, Some(&body))?;
        match r.status {
            200..=299 => {
                let info: RootInfo = serde_json::from_slice(&r.body)?;
                if !info.hash.is_empty() && info.hash != hash {
                    return Err(Error::Format(format!("the server stored root {} instead of {hash}", info.hash)));
                }
                Ok(info.generation)
            }
            409 | 412 => Err(Error::WrongGeneration),
            s => Err(status_error("PUT", &url, s, &r.body)),
        }
    }

    /// Downloads a blob.
    pub fn get_blob(&self, hash: &str, filename: &str) -> Result<Vec<u8>> {
        let url = format!("{}/sync/v3/files/{hash}", self.hosts.sync);
        let headers = [("rm-filename", with_extension(filename))];
        // A blob the root names can lag behind on a replicated store; a 404 is retried like a 5xx.
        let mut tries = 0;
        loop {
            let r = self.sync_request("GET", &url, &headers, None)?;
            match r.status {
                200..=299 => return Ok(r.body),
                404 if tries < 2 => {
                    tries += 1;
                    std::thread::sleep(self.retry.base * tries);
                }
                s => return Err(status_error("GET", &url, s, &r.body)),
            }
        }
    }

    /// Uploads a blob under its SHA-256 `hash`.
    pub fn put_blob(&self, hash: &str, filename: &str, data: &[u8]) -> Result<()> {
        let url = format!("{}/sync/v3/files/{hash}", self.hosts.sync);
        let name = with_extension(filename);
        let content_type =
            if name == "root.docSchema" { "text/plain; charset=UTF-8" } else { "application/octet-stream" };
        let headers = [
            ("rm-filename", name.clone()),
            ("x-goog-hash", format!("crc32c={}", crc32c_base64(data))),
            ("content-type", content_type.to_string()),
        ];
        let r = self.sync_request("PUT", &url, &headers, Some(data))?;
        match r.status {
            200..=299 => Ok(()),
            s => Err(status_error("PUT", &url, s, &r.body)),
        }
    }

    // ---- plumbing ---------------------------------------------------------------------------------------------

    fn sync_request(&self, method: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<Reply> {
        let token = self.tokens.read().expect("token lock").user.clone();
        let r = self.request(method, url, Auth::User, headers, body)?;
        if r.status != 401 {
            return Ok(r);
        }
        self.refresh_user_token(&token)?;
        let r = self.request(method, url, Auth::User, headers, body)?;
        if r.status == 401 {
            return Err(Error::Unauthorized);
        }
        Ok(r)
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        auth: Auth,
        headers: &[(&str, String)],
        body: Option<&[u8]>,
    ) -> Result<Reply> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let last = attempt >= self.retry.attempts;
            match self.request_once(method, url, auth, headers, body) {
                Ok((reply, retry_after)) => {
                    let retryable = reply.status == 429 || (500..=599).contains(&reply.status);
                    if !retryable || last {
                        return Ok(reply);
                    }
                    let wait = retry_after.unwrap_or_else(|| self.backoff(attempt)).min(self.retry.max);
                    log::warn!("{method} {url}: status {}, retrying in {:.1}s", reply.status, wait.as_secs_f32());
                    std::thread::sleep(wait);
                }
                Err(e) => {
                    let transient = matches!(
                        e,
                        ureq::Error::Io(_)
                            | ureq::Error::Timeout(_)
                            | ureq::Error::ConnectionFailed
                            | ureq::Error::HostNotFound
                    );
                    if !transient || last {
                        return Err(Error::Http { method: method.into(), url: url.into(), source: Box::new(e) });
                    }
                    let wait = self.backoff(attempt);
                    log::warn!("{method} {url}: {e}, retrying in {:.1}s", wait.as_secs_f32());
                    std::thread::sleep(wait);
                }
            }
        }
    }

    fn backoff(&self, attempt: u32) -> Duration {
        let exp = self.retry.base.saturating_mul(1 << (attempt - 1).min(16));
        let capped = exp.min(self.retry.max);
        // Full jitter between half and all of the delay.
        let half = capped / 2;
        half + half.mul_f64(jitter())
    }

    fn request_once(
        &self,
        method: &str,
        url: &str,
        auth: Auth,
        headers: &[(&str, String)],
        body: Option<&[u8]>,
    ) -> std::result::Result<(Reply, Option<Duration>), ureq::Error> {
        let bearer = match auth {
            Auth::Empty => "Bearer".to_string(),
            Auth::Device => format!("Bearer {}", self.tokens.read().expect("token lock").device),
            Auth::User => format!("Bearer {}", self.tokens.read().expect("token lock").user),
        };
        let mut b = ureq::http::Request::builder().method(method).uri(url).header("authorization", bearer);
        for (k, v) in headers {
            b = b.header(*k, v.as_str());
        }
        log::debug!("{method} {url}");
        let req = b.body(body.unwrap_or(&[]).to_vec()).map_err(ureq::Error::from)?;
        let mut resp = self.agent.run(req)?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let mut data = Vec::new();
        resp.body_mut().as_reader().take(MAX_REPLY + 1).read_to_end(&mut data).map_err(ureq::Error::Io)?;
        if data.len() as u64 > MAX_REPLY {
            return Err(ureq::Error::BodyExceedsLimit(MAX_REPLY));
        }
        log::debug!("{method} {url} -> {status} ({} bytes)", data.len());
        Ok((Reply { status, body: data }, retry_after))
    }
}

fn status_error(method: &str, url: &str, status: u16, body: &[u8]) -> Error {
    if status == 401 {
        return Error::Unauthorized;
    }
    let text = String::from_utf8_lossy(body);
    let text = text.trim();
    let detail =
        if text.is_empty() { String::new() } else { format!(": {}", text.chars().take(200).collect::<String>()) };
    Error::Status { method: method.into(), url: url.into(), status, detail }
}

/// The cloud rejects `rm-filename` values without an extension; a bare document id is a document index.
pub fn with_extension(name: &str) -> String {
    if name == "roothash" || name.contains('.') { name.to_string() } else { format!("{name}.docSchema") }
}

/// The CRC32C of `data`, big-endian and base64, as Google Cloud Storage expects it.
pub fn crc32c_base64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(crc32c::crc32c(data).to_be_bytes())
}

fn jitter() -> f64 {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let mixed = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 11;
    mixed as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_matches_the_cloud() {
        // The reference value from RFC 3720 (iSCSI): 32 bytes of zeros.
        assert_eq!(crc32c::crc32c(&[0u8; 32]), 0x8A91_36AA);
        assert_eq!(crc32c_base64(&[0u8; 32]), "ipE2qg==");
    }

    #[test]
    fn filenames_get_an_extension() {
        assert_eq!(with_extension("abc"), "abc.docSchema");
        assert_eq!(with_extension("abc.metadata"), "abc.metadata");
        assert_eq!(with_extension("root.docSchema"), "root.docSchema");
        assert_eq!(with_extension("roothash"), "roothash");
    }

    #[test]
    fn backoff_grows_and_is_capped() {
        let t = Transport::new(Hosts::default(), Tokens::default(), TransportOptions::default()).unwrap();
        for attempt in 1..20 {
            let d = t.backoff(attempt);
            assert!(d <= t.retry.max);
            assert!(d >= (t.retry.base.saturating_mul(1 << (attempt - 1).min(16))).min(t.retry.max) / 2);
        }
    }
}
