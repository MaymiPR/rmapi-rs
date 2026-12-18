//! Signing in and opening the library: tokens from the config file, pairing with a one-time code when there is no
//! device token, a fresh user token when the stored one is missing or about to expire, then the tree mirrored from
//! the server into the cache.

use std::path::PathBuf;
use std::sync::Arc;

use crate::config::{self, Config, Hosts};
use crate::error::{Error, Result};
use crate::filetree::FileTree;
use crate::sync::Tree;
use crate::token::{self, Claims};
use crate::transport::{Tokens, Transport, TransportOptions};

/// Asks the user for a one-time code; gets the URL where the code is shown.
pub type CodePrompt = Box<dyn FnMut(&str) -> std::io::Result<String>>;

/// How to open a [`Session`].
pub struct SessionOptions {
    /// Fail instead of asking for a one-time code.
    pub non_interactive: bool,
    /// Parallel downloads while mirroring.
    pub concurrency: usize,
    /// The config file; `None` uses [`config::config_path`].
    pub config_path: Option<PathBuf>,
    /// The cache folder; `None` uses [`config::cache_dir`].
    pub cache_dir: Option<PathBuf>,
    /// Asks for the one-time code.
    pub prompt: Option<CodePrompt>,
}

impl Default for SessionOptions {
    fn default() -> Self {
        let concurrency =
            std::env::var("RMAPI_CONCURRENT").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(20);
        SessionOptions { non_interactive: false, concurrency, config_path: None, cache_dir: None, prompt: None }
    }
}

/// A signed-in client with the library mirrored.
pub struct Session {
    /// The HTTP client, with the tokens.
    pub transport: Arc<Transport>,
    /// The mirrored library tree.
    pub tree: Tree,
    /// The folders and documents, as a file tree.
    pub files: FileTree,
    /// Where the tree cache is saved.
    pub cache_path: PathBuf,
    /// Parallel downloads while mirroring.
    pub concurrency: usize,
    /// The account's e-mail address, from the user token.
    pub user: String,
}

impl Session {
    /// Signs in and mirrors the library.
    pub fn open(mut options: SessionOptions) -> Result<Session> {
        let config_path = match options.config_path.take() {
            Some(p) => p,
            None => config::config_path()?,
        };
        let transport = sign_in(&config_path, &mut options)?;
        let cache_path = match options.cache_dir.take() {
            Some(d) => d,
            None => config::cache_dir()?,
        }
        .join("tree.json");
        let mut tree = Tree::load(&cache_path);
        tree.mirror(transport.as_ref(), options.concurrency)?;
        if let Err(e) = tree.save(&cache_path) {
            log::warn!("cannot write the tree cache {}: {e}", cache_path.display());
        }
        let files = FileTree::new(&tree);
        let user =
            Claims::parse(&transport.tokens().user).and_then(|c| c.email().map(str::to_string)).unwrap_or_default();
        Ok(Session { transport, tree, files, cache_path, concurrency: options.concurrency, user })
    }

    /// Mirrors the library again.
    pub fn refresh(&mut self) -> Result<()> {
        self.tree.mirror(self.transport.as_ref(), self.concurrency)?;
        self.save_cache();
        self.files = FileTree::new(&self.tree);
        Ok(())
    }

    /// Writes the tree cache; a failure is logged, not returned.
    pub fn save_cache(&mut self) {
        if let Err(e) = self.tree.save(&self.cache_path) {
            log::warn!("cannot write the tree cache {}: {e}", self.cache_path.display());
        }
    }
}

/// Makes sure the config holds a device token and a current user token, and returns a transport that saves renewed
/// tokens back to the config file.
pub fn sign_in(config_path: &std::path::Path, options: &mut SessionOptions) -> Result<Arc<Transport>> {
    let mut config = Config::load(config_path)?;
    let hosts = Hosts::resolve(&config);
    // tokens go only to the hosts that issued them: another host (RMAPI_HOST, RMAPI_AUTH) needs its own config
    let saved = Hosts::saved(&config);
    if let Some(s) = &saved
        && config.device_token().is_some()
        && (s.auth != hosts.auth || s.sync != hosts.sync)
    {
        return Err(Error::Invalid(format!(
            "the tokens in {} were issued by {}, not {}: unset RMAPI_HOST and RMAPI_AUTH, or pair with another \
             config file (RMAPI_CONFIG)",
            config_path.display(),
            s.auth,
            hosts.auth
        )));
    }
    // a file paired without its hosts (by the Go rmapi or an earlier build) says nothing about where its tokens
    // belong: they are sent only once the environment names the host, which is then saved with them
    if saved.is_none() && config.device_token().is_some() && !config::host_named() {
        return Err(Error::Invalid(format!(
            "the tokens in {} were saved without their host: name it once with RMAPI_HOST (a self-hosted cloud) or \
             RMAPI_AUTH={} (the reMarkable cloud), and it is saved with them; or remove the devicetoken line and pair \
             again",
            config_path.display(),
            config::DEFAULT_AUTH_HOST
        )));
    }
    let ca_file = config::ca_file(&config);
    let save_path = config_path.to_path_buf();
    let on_refresh = Box::new(move |t: &Tokens| {
        let mut c = Config::load(&save_path).unwrap_or_default();
        c.set_device_token(&t.device);
        c.set_user_token(&t.user);
        if let Err(e) = c.save(&save_path) {
            log::warn!("cannot save the renewed token to {}: {e}", save_path.display());
        }
    });
    let tokens = Tokens {
        device: config.device_token().unwrap_or_default().to_string(),
        user: config.user_token().unwrap_or_default().to_string(),
    };
    let transport = Transport::new(
        hosts.clone(),
        tokens,
        TransportOptions { ca_file, on_refresh: Some(on_refresh), ..Default::default() },
    )?;

    for _ in 0..3 {
        let mut tokens = transport.tokens();
        if tokens.device.is_empty() {
            if options.non_interactive {
                return Err(Error::NotPaired);
            }
            let url = hosts.connect_url();
            let code = match options.prompt.as_mut() {
                Some(p) => p(&url)?,
                None => read_code(&url)?,
            };
            tokens.device = transport.new_device_token(code.trim())?;
            tokens.user.clear();
            transport.set_tokens(tokens.clone());
            config.set_device_token(&tokens.device);
            config.set_user_token("");
            hosts.save_to(&mut config);
            config.save(config_path)?;
        }
        // a user token kept by a file without hosts is not reused: the named host checks the device token first
        let fresh = Claims::parse(&tokens.user).is_some_and(|c| !c.expired(token::now(), 60));
        if fresh && Hosts::saved(&config).is_some() {
            return Ok(transport);
        }
        match transport.new_user_token() {
            Ok(user) => {
                tokens.user = user;
                transport.set_tokens(tokens.clone());
                config.set_user_token(&tokens.user);
                // the host accepted the device token: the tokens belong to it
                hosts.save_to(&mut config);
                config.save(config_path)?;
                return Ok(transport);
            }
            Err(Error::Unauthorized) if saved.is_none() => {
                // a file paired without its hosts may be meant for another cloud: keep its tokens
                return Err(Error::Invalid(format!(
                    "{} refused the device token in {}; if it was paired with another cloud, set RMAPI_HOST to it, \
                     otherwise remove its devicetoken line and pair again",
                    hosts.auth,
                    config_path.display()
                )));
            }
            Err(Error::Unauthorized) => {
                log::warn!("the device token is no longer valid; pair again");
                transport.set_tokens(Tokens::default());
                config.set_device_token("");
                config.set_user_token("");
                config.save(config_path)?;
            }
            Err(e) => return Err(e),
        }
    }
    Err(Error::Unauthorized)
}

/// Asks on the terminal for the 8-character one-time code.
pub fn read_code(url: &str) -> std::io::Result<String> {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    loop {
        eprint!("Enter one-time code (go to {url}): ");
        std::io::stderr().flush()?;
        let mut line = String::new();
        if stdin.lock().read_line(&mut line)? == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "no one-time code given"));
        }
        let code = line.trim();
        if code.chars().count() == 8 {
            return Ok(code.to_string());
        }
        eprintln!("The code has the wrong length, it should be 8 characters");
    }
}
