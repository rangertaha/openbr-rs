//! Who is calling (socket peer credentials and client headers), and
//! request bodies as JSON or multipart forms.

use axum::extract::connect_info::{ConnectInfo, Connected};
use axum::extract::{FromRequest, FromRequestParts, Multipart, Request};
use axum::http::request::Parts;
use axum::serve::IncomingStream;
use base64::Engine as _;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tokio::net::UnixListener;

use crate::error::ApiError;

/// The peer process of a Unix socket connection.
#[derive(Debug, Clone, Copy, Default)]
pub struct PeerInfo {
    /// User id.
    pub uid: Option<u32>,
    /// Process id.
    pub pid: Option<i32>,
}

impl Connected<IncomingStream<'_, UnixListener>> for PeerInfo {
    fn connect_info(stream: IncomingStream<'_, UnixListener>) -> Self {
        match stream.io().peer_cred() {
            Ok(c) => PeerInfo {
                uid: Some(c.uid()),
                pid: c.pid(),
            },
            Err(_) => PeerInfo::default(),
        }
    }
}

/// The caller, for the audit log.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    /// `X-Openbr-Client`, or the user agent.
    pub client: String,
    /// `X-Openbr-Operator`, or the peer's user name when unset.
    pub operator: String,
    /// Peer credentials.
    pub peer: PeerInfo,
}

fn header(parts: &Parts, name: &str) -> String {
    parts
        .headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().filter(|c| !c.is_control()).take(128).collect())
        .unwrap_or_default()
}

fn user_name(uid: u32) -> Option<String> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd.lines().find_map(|l| {
        let mut f = l.split(':');
        let name = f.next()?;
        let id = f.nth(1)?.parse::<u32>().ok()?;
        (id == uid).then(|| name.to_string())
    })
}

impl<S: Send + Sync> FromRequestParts<S> for Ctx {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<PeerInfo>>()
            .map(|c| c.0)
            .unwrap_or_default();
        let mut client = header(parts, "x-openbr-client");
        if client.is_empty() {
            client = header(parts, "user-agent");
        }
        let mut operator = header(parts, "x-openbr-operator");
        if operator.is_empty() {
            operator = peer.uid.and_then(user_name).unwrap_or_default();
        }
        Ok(Ctx {
            client,
            operator,
            peer,
        })
    }
}

/// A body sent as JSON, or as a multipart form whose file fields become
/// `{"base64": ...}` images (the file name fills `source_name`) and whose
/// text fields are read as JSON values when they parse, strings otherwise.
pub struct Body<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Body<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let ct = req
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let value = if ct.starts_with("multipart/form-data") {
            let mut mp = Multipart::from_request(req, state)
                .await
                .map_err(|e| ApiError::bad_request(e.body_text()))?;
            let mut obj = Map::new();
            let mut file_name = None;
            while let Some(field) = mp
                .next_field()
                .await
                .map_err(|e| ApiError::bad_request(e.body_text()))?
            {
                let name = field.name().unwrap_or("").to_string();
                if name.is_empty() {
                    continue;
                }
                if let Some(fname) = field.file_name().map(str::to_string) {
                    let bytes = field
                        .bytes()
                        .await
                        .map_err(|e| ApiError::bad_request(e.body_text()))?;
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    obj.insert(name, serde_json::json!({ "base64": b64 }));
                    file_name.get_or_insert(fname);
                } else {
                    let text = field
                        .text()
                        .await
                        .map_err(|e| ApiError::bad_request(e.body_text()))?;
                    let v = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
                    obj.insert(name, v);
                }
            }
            if let Some(f) = file_name {
                obj.entry("source_name").or_insert(Value::String(f));
            }
            Value::Object(obj)
        } else {
            let bytes = axum::body::Bytes::from_request(req, state)
                .await
                .map_err(|e| ApiError::new(e.status(), "too_large", e.body_text()))?;
            if bytes.is_empty() {
                Value::Object(Map::new())
            } else {
                serde_json::from_slice(&bytes)
                    .map_err(|e| ApiError::bad_request(format!("invalid JSON: {e}")))?
            }
        };
        serde_json::from_value(value)
            .map(Body)
            .map_err(|e| ApiError::bad_request(format!("invalid request: {e}")))
    }
}
