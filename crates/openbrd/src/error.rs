//! API errors and their JSON bodies.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use openbr_api::ErrorBody;
use openbr_core::Error;

/// An error response: status, stable code and message.
#[derive(Debug)]
pub struct ApiError {
    /// HTTP status.
    pub status: StatusCode,
    /// Stable code.
    pub code: &'static str,
    /// Message.
    pub message: String,
}

impl ApiError {
    /// A 400 `bad_request`.
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", msg)
    }

    /// A 404 `not_found`.
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", msg)
    }

    /// A 422 `no_face`.
    pub fn no_face() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "no_face",
            "no face found in the image",
        )
    }

    /// A 503 `engine_unavailable`.
    pub fn unavailable(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "engine_unavailable", msg)
    }

    /// A 500 `internal`.
    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", msg)
    }

    /// Any status and code.
    pub fn new(status: StatusCode, code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: msg.into(),
        }
    }
}

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        let msg = e.to_string();
        match e {
            Error::Image(_) | Error::Format(_) | Error::Invalid(_) | Error::Io { .. } => {
                Self::bad_request(msg)
            }
            Error::NotFound(_) => Self::not_found(msg),
            Error::Exists(_) => Self::new(StatusCode::CONFLICT, "conflict", msg),
            Error::Model(_) => Self::unavailable(msg),
            Error::Inference(_) => Self::internal(msg),
        }
    }
}

impl From<tokio::task::JoinError> for ApiError {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::internal(format!("worker failed: {e}"))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if self.status.is_server_error() {
            tracing::warn!(status = self.status.as_u16(), code = self.code, error = %self.message, "request failed");
        }
        let body = ErrorBody {
            error: self.message,
            code: self.code.to_string(),
        };
        (self.status, Json(body)).into_response()
    }
}

/// Result for handlers.
pub type ApiResult<T> = Result<T, ApiError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_errors_map_to_statuses() {
        assert_eq!(
            ApiError::from(Error::NotFound("x".into())).status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            ApiError::from(Error::Exists("x".into())).status,
            StatusCode::CONFLICT
        );
        assert_eq!(
            ApiError::from(Error::Model("x".into())).code,
            "engine_unavailable"
        );
        assert_eq!(
            ApiError::from(Error::Image("x".into())).status,
            StatusCode::BAD_REQUEST
        );
    }
}
