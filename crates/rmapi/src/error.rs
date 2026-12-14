//! The library's error type.

use std::path::PathBuf;

/// Everything that can go wrong in the library.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The config file exists but cannot be read as an rmapi config.
    #[error("cannot parse the config file {path}: {reason}")]
    Config {
        /// The config file.
        path: PathBuf,
        /// Why it cannot be read.
        reason: String,
    },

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
    UserTokenRefused {
        /// The HTTP status of the refusal.
        status: u16,
    },

    /// Someone else wrote the library root first, and every retry lost the race too.
    #[error("the library changed on the cloud during {attempts} attempts; nothing was committed, try again")]
    SyncConflict {
        /// How many commit attempts were made.
        attempts: u32,
    },

    /// The root generation the write was based on is no longer current (412).
    #[error("the library root changed on the cloud (412 Precondition Failed)")]
    WrongGeneration,

    /// The server answered with an unexpected status.
    #[error("{method} {url} failed with status {status}{detail}")]
    Status {
        /// The HTTP method.
        method: String,
        /// The URL requested.
        url: String,
        /// The HTTP status received.
        status: u16,
        /// Extra text from the server, with its own leading separator, or empty.
        detail: String,
    },

    /// Network or TLS failure.
    #[error("{method} {url}: {source}")]
    Http {
        /// The HTTP method.
        method: String,
        /// The URL requested.
        url: String,
        /// The underlying failure.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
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

    /// A local file or I/O failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),

    /// JSON that cannot be read or written.
    #[error(transparent)]
    Json(#[from] serde_json::Error),

    /// A zip archive (`.rmdoc`, `get`) that cannot be read or written.
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
}

/// `Result` with the library's [`Error`] as the default error type.
pub type Result<T, E = Error> = std::result::Result<T, E>;
