//! The error type shared by the library.

use std::path::PathBuf;

/// Everything that can go wrong in the library. None of these come from a panic.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The bytes are not an image in a supported format, or it is too large.
    #[error("bad image: {0}")]
    Image(String),
    /// A gallery file is truncated, corrupt or from an unknown version.
    #[error("bad gallery file: {0}")]
    Format(String),
    /// A name, id or parameter failed validation.
    #[error("{0}")]
    Invalid(String),
    /// The named gallery or template does not exist.
    #[error("{0} not found")]
    NotFound(String),
    /// The gallery already exists.
    #[error("{0} already exists")]
    Exists(String),
    /// The model files are missing or failed to load.
    #[error("model: {0}")]
    Model(String),
    /// Inference failed.
    #[error("inference: {0}")]
    Inference(String),
    /// A file could not be read or written.
    #[error("{path}: {source}")]
    Io {
        /// The file involved.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }
}

/// `Result` with the library's [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;
