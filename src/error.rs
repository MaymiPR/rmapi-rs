//! The library's error type.

use std::path::PathBuf;

/// Everything that can go wrong in the library.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The config file exists but cannot be read as an rmapi config.
    #[error("cannot parse the config file {path}: {reason}")]
    Config { path: PathBuf, reason: String },

    /// No device token is stored and asking for a one-time code is not allowed.
    #[error("no device token is stored and the command may not ask for a one-time code (-ni)")]
    NotPaired,

    /// The cloud did not accept the device token or the user token.
    #[error("the cloud refused the credentials (401 Unauthorized)")]
    Unauthorized,

    /// The cloud refused to mint a user token for a device token it otherwise accepts.
    #[error(
        "the cloud refused to create a user token ({status}): this happens when no reMarkable is paired with the \
         account or the device token was revoked; run `rmapi reset` and pair again"
    )]
    UserTokenRefused { status: u16 },

    /// Someone else wrote the library root first, and every retry lost the race too.
    #[error("the library changed on the cloud during {attempts} attempts; nothing was committed, try again")]
    SyncConflict { attempts: u32 },

    /// The root generation the write was based on is no longer current (412).
    #[error("the library root changed on the cloud (412 Precondition Failed)")]
    WrongGeneration,

    /// The server answered with an unexpected status.
    #[error("{method} {url} failed with status {status}{detail}")]
    Status { method: String, url: String, status: u16, detail: String },

    /// Network or TLS failure.
    #[error("{method} {url}: {source}")]
    Http {
        method: String,
        url: String,
        #[source]
        source: Box<ureq::Error>,
    },

    /// An index blob or JSON file has an unexpected shape.
    #[error("{0}")]
    Format(String),

    /// A path in the library does not exist.
    #[error("entry '{0}' doesn't exist")]
    NotFound(String),

    /// The operation is not valid for this entry.
    #[error("{0}")]
    Invalid(String),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),

    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
