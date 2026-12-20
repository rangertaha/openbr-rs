//! Errors as the web view sees them: a kind it can switch on and a message
//! for the operator.

use openbr_api::client::ClientError;
use serde::Serialize;

/// Broad classes of failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// Nothing listens on the socket.
    Unreachable,
    /// The socket exists but this user may not connect.
    Permission,
    /// openbrd answered with an error.
    Api,
    /// A local file could not be read.
    Io,
    /// Anything else.
    Other,
}

/// A command error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CmdError {
    /// The class of failure.
    pub kind: ErrorKind,
    /// HTTP status for API errors.
    pub status: Option<u16>,
    /// openbrd's stable error code for API errors.
    pub code: Option<String>,
    /// What went wrong.
    pub message: String,
}

impl CmdError {
    /// An error of `kind`.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            status: None,
            code: None,
            message: message.into(),
        }
    }

    /// A local I/O error about `what`.
    pub fn io(what: &str, e: std::io::Error) -> Self {
        Self::new(ErrorKind::Io, format!("{what}: {e}"))
    }
}

impl std::fmt::Display for CmdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CmdError {}

impl From<ClientError> for CmdError {
    fn from(e: ClientError) -> Self {
        let message = e.to_string();
        match e {
            ClientError::NotRunning { .. } => Self::new(ErrorKind::Unreachable, message),
            ClientError::PermissionDenied { socket } => Self::new(
                ErrorKind::Permission,
                format!(
                    "permission denied on {}: add your user to the openbr group and log in again",
                    socket.display()
                ),
            ),
            ClientError::Api { status, code, .. } => Self {
                kind: ErrorKind::Api,
                status: Some(status),
                code: Some(code),
                message,
            },
            ClientError::Http(_) | ClientError::Decode(_) => Self::new(ErrorKind::Other, message),
        }
    }
}

/// Command results.
pub type CmdResult<T> = Result<T, CmdError>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn client_errors_keep_their_class() {
        let e: CmdError = ClientError::Api {
            status: 404,
            code: "not_found".into(),
            message: "no such identity".into(),
        }
        .into();
        assert_eq!(e.kind, ErrorKind::Api);
        assert_eq!(e.status, Some(404));
        assert_eq!(e.code.as_deref(), Some("not_found"));
        assert_eq!(e.message, "no such identity");

        let e: CmdError = ClientError::PermissionDenied {
            socket: PathBuf::from("/run/openbr/openbr.sock"),
        }
        .into();
        assert_eq!(e.kind, ErrorKind::Permission);
        assert!(e.message.contains("openbr group"));

        let v = serde_json::to_value(CmdError::new(ErrorKind::Unreachable, "down")).unwrap();
        assert_eq!(v["kind"], "unreachable");
        assert_eq!(v["status"], serde_json::Value::Null);
    }
}
