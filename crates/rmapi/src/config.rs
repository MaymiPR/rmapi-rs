//! The config file (tokens and hosts) and where it lives.
//!
//! The file keeps the Go rmapi's YAML keys `devicetoken` and `usertoken`, so an existing config keeps working, and
//! adds `authhost`, `synchost` and `connecthost` for a self-hosted cloud. Only flat `key: value` lines are used; any
//! other key is kept as it was when the file is written back.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// The reMarkable cloud's default host for tokens.
pub const DEFAULT_AUTH_HOST: &str = "https://webapp-prod.cloud.remarkable.engineering";
/// The default host for the document store.
pub const DEFAULT_SYNC_HOST: &str = "https://internal.cloud.remarkable.com";
/// The default host for the one-time code page.
pub const DEFAULT_CONNECT_HOST: &str = "https://my.remarkable.com";

const ENV_CONFIG: &str = "RMAPI_CONFIG";
const ENV_HOST: &str = "RMAPI_HOST";
const ENV_AUTH: &str = "RMAPI_AUTH";
const ENV_CACHE_DIR: &str = "RMAPI_CACHE_DIR";
const ENV_CA_FILE: &str = "RMAPI_CA_FILE";

/// Whether `RMAPI_HOST` or `RMAPI_AUTH` names a host: the user said where the tokens go.
pub fn host_named() -> bool {
    [ENV_HOST, ENV_AUTH].iter().any(|k| env::var(k).is_ok_and(|v| !v.is_empty()))
}

/// The three hosts a client talks to: tokens, the document store, and the page that shows the one-time code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hosts {
    /// Host that issues device and user tokens.
    pub auth: String,
    /// Host for the document store.
    pub sync: String,
    /// Host of the page that shows the one-time code.
    pub connect: String,
}

impl Default for Hosts {
    fn default() -> Self {
        Hosts { auth: DEFAULT_AUTH_HOST.into(), sync: DEFAULT_SYNC_HOST.into(), connect: DEFAULT_CONNECT_HOST.into() }
    }
}

impl Hosts {
    /// Hosts from the config file, then `RMAPI_AUTH` (auth only), then `RMAPI_HOST` (all three).
    pub fn resolve(config: &Config) -> Hosts {
        Self::resolve_with(config, |k| env::var(k).ok())
    }

    fn resolve_with(config: &Config, var: impl Fn(&str) -> Option<String>) -> Hosts {
        let mut h = Hosts::default();
        if let Some(v) = config.get("authhost") {
            h.auth = v.to_string();
        }
        if let Some(v) = config.get("synchost") {
            h.sync = v.to_string();
        }
        if let Some(v) = config.get("connecthost") {
            h.connect = v.to_string();
        }
        if let Some(v) = var(ENV_AUTH).filter(|v| !v.is_empty()) {
            h.auth = v;
        }
        if let Some(v) = var(ENV_HOST).filter(|v| !v.is_empty()) {
            h.auth.clone_from(&v);
            h.sync.clone_from(&v);
            h.connect = v;
        }
        for s in [&mut h.auth, &mut h.sync, &mut h.connect] {
            while s.ends_with('/') {
                s.pop();
            }
        }
        h
    }

    /// The hosts the config file names, without the environment: the hosts its tokens were issued by when it was
    /// paired by this rmapi. None when the file names no auth host (a file the Go rmapi paired).
    pub fn saved(config: &Config) -> Option<Hosts> {
        config.get("authhost")?;
        Some(Self::resolve_with(config, |_| None))
    }

    /// Records these hosts in `config`, so later runs use them without `RMAPI_HOST`.
    pub fn save_to(&self, config: &mut Config) {
        config.set("authhost", &self.auth);
        config.set("synchost", &self.sync);
        config.set("connecthost", &self.connect);
    }

    /// The page where a user gets a one-time code for pairing.
    pub fn connect_url(&self) -> String {
        format!("{}/device/browser/connect", self.connect)
    }
}

/// The contents of the config file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    entries: Vec<(String, String)>,
}

impl Config {
    /// The value for `key`, or `None` when it is missing or empty.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
    }

    /// Sets `key` to `value`, replacing an existing entry or adding a new one at the end.
    pub fn set(&mut self, key: &str, value: &str) {
        match self.entries.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value.to_string(),
            None => self.entries.push((key.to_string(), value.to_string())),
        }
    }

    /// The `devicetoken` entry.
    pub fn device_token(&self) -> Option<&str> {
        self.get("devicetoken")
    }

    /// The `usertoken` entry.
    pub fn user_token(&self) -> Option<&str> {
        self.get("usertoken")
    }

    /// Sets the `devicetoken` entry.
    pub fn set_device_token(&mut self, t: &str) {
        self.set("devicetoken", t);
    }

    /// Sets the `usertoken` entry.
    pub fn set_user_token(&mut self, t: &str) {
        self.set("usertoken", t);
    }

    /// Parses the flat YAML the Go rmapi writes.
    pub fn parse(text: &str) -> std::result::Result<Config, String> {
        let mut entries = Vec::new();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim_end();
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" {
                continue;
            }
            let Some((k, v)) = line.split_once(':') else {
                return Err(format!("line {} is not `key: value`", n + 1));
            };
            let key = k.trim();
            if key.is_empty() || key.contains(char::is_whitespace) || k.starts_with(char::is_whitespace) {
                return Err(format!("line {} is not `key: value`", n + 1));
            }
            entries.push((key.to_string(), unquote(v.trim())));
        }
        Ok(Config { entries })
    }

    /// The config as `key: value` lines, in the order of the entries.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        for (k, v) in &self.entries {
            s.push_str(k);
            s.push_str(": ");
            s.push_str(&quote(v));
            s.push('\n');
        }
        s
    }

    /// Reads the config at `path`; a missing file is an empty config.
    pub fn load(path: &Path) -> Result<Config> {
        match fs::read_to_string(path) {
            Ok(text) => Config::parse(&text).map_err(|reason| Error::Config { path: path.to_path_buf(), reason }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Writes the config readable by its owner only.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        write_private(path, self.to_text().as_bytes())?;
        Ok(())
    }
}

fn unquote(v: &str) -> String {
    let b = v.as_bytes();
    if b.len() >= 2 && ((b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\'')) {
        return v[1..v.len() - 1].to_string();
    }
    v.to_string()
}

fn quote(v: &str) -> String {
    if v.is_empty() || v.contains([':', '#', '\'', '"']) || v.starts_with(' ') || v.ends_with(' ') {
        format!("'{}'", v.replace('\'', "''"))
    } else {
        v.to_string()
    }
}

#[cfg(unix)]
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::fs::PermissionsExt;
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    // a file that was already there keeps its old mode on open: set it on every write
    f.set_permissions(fs::Permissions::from_mode(0o600))?;
    f.write_all(data)
}

#[cfg(not(unix))]
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    fs::write(path, data)
}

/// Where the config file is.
///
/// `RMAPI_CONFIG` wins. Otherwise `~/.rmapi` is used when it exists and is an rmapi config; a file there that is
/// not one (other tools write a raw token to that name) is skipped with a warning instead of stopping every command.
/// Otherwise the platform's config folder: `rmapi/rmapi.conf` under `%APPDATA%`, `~/.config` or
/// `~/Library/Application Support`.
pub fn config_path() -> Result<PathBuf> {
    if let Some(p) = env::var_os(ENV_CONFIG).filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let home = dirs::home_dir();
    if let Some(home) = &home {
        let legacy = home.join(".rmapi");
        if legacy.is_file() {
            match Config::load(&legacy) {
                Ok(_) => return Ok(legacy),
                Err(e) => log::warn!("ignoring {}: {e}", legacy.display()),
            }
        }
    }
    match dirs::config_dir() {
        Some(dir) => Ok(dir.join("rmapi").join("rmapi.conf")),
        None => home
            .map(|h| h.join(".rmapi"))
            .ok_or_else(|| Error::Invalid("cannot find a home or config folder; set RMAPI_CONFIG".into())),
    }
}

/// Where the tree cache is: `RMAPI_CACHE_DIR`, else the platform's cache folder.
pub fn cache_dir() -> Result<PathBuf> {
    if let Some(p) = env::var_os(ENV_CACHE_DIR).filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    dirs::cache_dir()
        .map(|d| d.join("rmapi"))
        .ok_or_else(|| Error::Invalid("cannot find a cache folder; set RMAPI_CACHE_DIR".into()))
}

/// An extra CA bundle (PEM) to trust, from `RMAPI_CA_FILE` or the config's `cafile`.
pub fn ca_file(config: &Config) -> Option<PathBuf> {
    env::var_os(ENV_CA_FILE)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| config.get("cafile").map(PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn every_save_leaves_the_file_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rmapi.conf");
        fs::write(&path, "devicetoken: x\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        Config::load(&path).unwrap().save(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn saved_hosts_come_from_the_file_only() {
        let mut c = Config::default();
        assert_eq!(Hosts::saved(&c), None);
        let h =
            Hosts { auth: "https://a.example.com".into(), sync: "https://s.example.com".into(), connect: "c".into() };
        h.save_to(&mut c);
        assert_eq!(Hosts::saved(&c), Some(h.clone()));
        assert_eq!(Hosts::saved(&Config::parse(&c.to_text()).unwrap()), Some(h));
    }

    #[test]
    fn reads_the_go_config() {
        let c = Config::parse("devicetoken: abc.def.ghi\nusertoken: \"x.y.z\"\n").unwrap();
        assert_eq!(c.device_token(), Some("abc.def.ghi"));
        assert_eq!(c.user_token(), Some("x.y.z"));
    }

    #[test]
    fn empty_values_are_missing() {
        let c = Config::parse("devicetoken: \"\"\nusertoken:\n").unwrap();
        assert_eq!(c.device_token(), None);
        assert_eq!(c.user_token(), None);
    }

    #[test]
    fn a_raw_token_is_not_a_config() {
        assert!(Config::parse("eyJhbGciOiJIUzI1NiJ9.eyJ.sig\n").is_err());
    }

    #[test]
    fn round_trip_keeps_unknown_keys() {
        let mut c = Config::parse("devicetoken: a\nfuture: 'b: c'\n").unwrap();
        c.set_user_token("u");
        let again = Config::parse(&c.to_text()).unwrap();
        assert_eq!(again.get("future"), Some("b: c"));
        assert_eq!(again.user_token(), Some("u"));
        assert_eq!(again, c);
    }

    #[test]
    fn hosts_follow_file_then_env() {
        let c = Config::parse("synchost: http://pi:3000/\nconnecthost: http://pi:3000\n").unwrap();
        let h = Hosts::resolve_with(&c, |_| None);
        assert_eq!(h.sync, "http://pi:3000");
        assert_eq!(h.auth, DEFAULT_AUTH_HOST);
        assert_eq!(h.connect_url(), "http://pi:3000/device/browser/connect");

        let h = Hosts::resolve_with(&c, |k| (k == "RMAPI_AUTH").then(|| "http://a".to_string()));
        assert_eq!(h.auth, "http://a");

        let h = Hosts::resolve_with(&c, |k| (k == "RMAPI_HOST").then(|| "http://h:1/".to_string()));
        assert_eq!(h, Hosts { auth: "http://h:1".into(), sync: "http://h:1".into(), connect: "http://h:1".into() });
    }

    #[test]
    fn save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub").join("rmapi.conf");
        let mut c = Config::default();
        c.set_device_token("d");
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p).unwrap().device_token(), Some("d"));
        assert_eq!(Config::load(&dir.path().join("none")).unwrap(), Config::default());
    }
}
