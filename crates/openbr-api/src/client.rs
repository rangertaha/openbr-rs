//! An async client for openbrd over its Unix socket. Each call opens a
//! connection, so a `Client` is cheap to clone and share.

use std::path::{Path, PathBuf};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::net::UnixStream;

use crate::*;

/// What can go wrong talking to the daemon.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Nothing is listening on the socket.
    #[error("cannot connect to openbrd at {socket}: {source}")]
    NotRunning {
        /// The socket path.
        socket: PathBuf,
        /// The connect error.
        source: std::io::Error,
    },
    /// The socket exists but this user may not connect.
    #[error("permission denied connecting to openbrd at {socket}")]
    PermissionDenied {
        /// The socket path.
        socket: PathBuf,
    },
    /// The daemon answered with an error.
    #[error("{message}")]
    Api {
        /// HTTP status.
        status: u16,
        /// Stable error code.
        code: String,
        /// Message.
        message: String,
    },
    /// The HTTP exchange failed.
    #[error("http: {0}")]
    Http(String),
    /// The response wasn't what the API promises.
    #[error("unexpected response: {0}")]
    Decode(String),
}

impl ClientError {
    /// True when the daemon isn't reachable at all.
    pub fn is_unreachable(&self) -> bool {
        matches!(
            self,
            ClientError::NotRunning { .. } | ClientError::PermissionDenied { .. }
        )
    }
}

/// A client for one socket.
#[derive(Debug, Clone)]
pub struct Client {
    socket: PathBuf,
    client_name: String,
    operator: String,
}

/// Percent-encodes a path segment or query value.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn query(pairs: &[(&str, Option<String>)]) -> String {
    let parts: Vec<String> = pairs
        .iter()
        .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}={}", encode(v))))
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.join("&"))
    }
}

impl Client {
    /// A client for `socket`, identifying itself as `openbr-api`.
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            client_name: "openbr-api".into(),
            operator: String::new(),
        }
    }

    /// Sets the client name recorded in the audit log (`X-Openbr-Client`).
    pub fn with_client_name(mut self, name: &str) -> Self {
        self.client_name = name.to_string();
        self
    }

    /// Sets the operator recorded in the audit log and on reviews
    /// (`X-Openbr-Operator`).
    pub fn with_operator(mut self, operator: &str) -> Self {
        self.operator = operator.to_string();
        self
    }

    /// The socket path.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<Response<Incoming>, ClientError> {
        let stream = UnixStream::connect(&self.socket)
            .await
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::PermissionDenied => ClientError::PermissionDenied {
                    socket: self.socket.clone(),
                },
                _ => ClientError::NotRunning {
                    socket: self.socket.clone(),
                    source: e,
                },
            })?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| ClientError::Http(e.to_string()))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut req = Request::builder()
            .method(method)
            .uri(format!("http://openbrd{path}"))
            .header("host", "openbrd")
            .header(
                "user-agent",
                format!("{}/{}", self.client_name, env!("CARGO_PKG_VERSION")),
            )
            .header("x-openbr-client", &self.client_name);
        if !self.operator.is_empty() {
            req = req.header("x-openbr-operator", &self.operator);
        }
        let has_body = body.is_some();
        if has_body {
            req = req.header("content-type", "application/json");
        }
        let req = req
            .body(Full::new(Bytes::from(body.unwrap_or_default())))
            .map_err(|e| ClientError::Http(e.to_string()))?;
        sender
            .send_request(req)
            .await
            .map_err(|e| ClientError::Http(e.to_string()))
    }

    async fn error_from(status: StatusCode, body: &[u8]) -> ClientError {
        match serde_json::from_slice::<ErrorBody>(body) {
            Ok(e) => ClientError::Api {
                status: status.as_u16(),
                code: e.code,
                message: e.error,
            },
            Err(_) => ClientError::Api {
                status: status.as_u16(),
                code: "http".into(),
                message: format!("HTTP {status}: {}", String::from_utf8_lossy(body).trim()),
            },
        }
    }

    /// Sends a request and returns the raw response body; non-2xx
    /// responses become [`ClientError::Api`].
    pub async fn raw(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<Bytes, ClientError> {
        let resp = self.send(method, path, body).await?;
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| ClientError::Http(e.to_string()))?
            .to_bytes();
        if !status.is_success() {
            return Err(Self::error_from(status, &bytes).await);
        }
        Ok(bytes)
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&impl Serialize>,
    ) -> Result<T, ClientError> {
        let body = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|e| ClientError::Decode(e.to_string()))?;
        let bytes = self
            .raw(method, &format!("{API_PREFIX}{path}"), body)
            .await?;
        serde_json::from_slice(&bytes).map_err(|e| ClientError::Decode(e.to_string()))
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ClientError> {
        self.call(Method::GET, path, None::<&()>).await
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T, ClientError> {
        self.call(Method::POST, path, Some(body)).await
    }

    /// `GET /v1/health`.
    pub async fn health(&self) -> Result<Health, ClientError> {
        self.get("/health").await
    }

    /// `GET /v1/openapi.json`.
    pub async fn openapi(&self) -> Result<serde_json::Value, ClientError> {
        self.get("/openapi.json").await
    }

    /// `GET /v1/models`.
    pub async fn models(&self) -> Result<Models, ClientError> {
        self.get("/models").await
    }

    /// `POST /v1/models/{id}/activate`: makes a model active; activating a
    /// recognizer starts a re-embed job, returned here.
    pub async fn activate_model(&self, id: &str) -> Result<Option<Job>, ClientError> {
        self.post(&format!("/models/{}/activate", encode(id)), &())
            .await
    }

    /// `POST /v1/models/reload`: loads the active models again.
    pub async fn reload_models(&self) -> Result<Models, ClientError> {
        self.post("/models/reload", &()).await
    }

    /// `POST /v1/detect`.
    pub async fn detect(&self, req: &DetectRequest) -> Result<DetectResponse, ClientError> {
        self.post("/detect", req).await
    }

    /// `POST /v1/compare`.
    pub async fn compare(&self, req: &CompareRequest) -> Result<CompareResponse, ClientError> {
        self.post("/compare", req).await
    }

    /// `POST /v1/recognize`.
    pub async fn recognize(
        &self,
        req: &RecognizeRequest,
    ) -> Result<RecognizeResponse, ClientError> {
        self.post("/recognize", req).await
    }

    /// `POST /v1/recognize/video`: starts a video job.
    pub async fn recognize_video(&self, req: &VideoRequest) -> Result<Job, ClientError> {
        self.post("/recognize/video", req).await
    }

    /// `GET /v1/identities`.
    pub async fn identities(
        &self,
        q: Option<&str>,
        gallery: Option<&str>,
        limit: Option<u64>,
        offset: Option<u64>,
    ) -> Result<Page<Identity>, ClientError> {
        let qs = query(&[
            ("q", q.map(str::to_string)),
            ("gallery", gallery.map(str::to_string)),
            ("limit", limit.map(|v| v.to_string())),
            ("offset", offset.map(|v| v.to_string())),
        ]);
        self.get(&format!("/identities{qs}")).await
    }

    /// `POST /v1/identities`.
    pub async fn create_identity(&self, req: &NewIdentity) -> Result<Identity, ClientError> {
        self.post("/identities", req).await
    }

    /// `GET /v1/identities/{id}`.
    pub async fn identity(&self, id: &str) -> Result<Identity, ClientError> {
        self.get(&format!("/identities/{}", encode(id))).await
    }

    /// `PATCH /v1/identities/{id}`.
    pub async fn update_identity(
        &self,
        id: &str,
        patch: &IdentityPatch,
    ) -> Result<Identity, ClientError> {
        self.call(
            Method::PATCH,
            &format!("/identities/{}", encode(id)),
            Some(patch),
        )
        .await
    }

    /// `DELETE /v1/identities/{id}`; its faces become unassigned.
    pub async fn delete_identity(&self, id: &str) -> Result<Identity, ClientError> {
        self.call(
            Method::DELETE,
            &format!("/identities/{}", encode(id)),
            None::<&()>,
        )
        .await
    }

    /// `POST /v1/identities/{id}/merge`.
    pub async fn merge_identities(
        &self,
        into: &str,
        from: &[String],
    ) -> Result<Identity, ClientError> {
        let req = MergeRequest {
            from: from.to_vec(),
        };
        self.post(&format!("/identities/{}/merge", encode(into)), &req)
            .await
    }

    /// `POST /v1/identities/{id}/enroll`.
    pub async fn enroll(
        &self,
        id: &str,
        req: &EnrollRequest,
    ) -> Result<EnrollResponse, ClientError> {
        self.post(&format!("/identities/{}/enroll", encode(id)), req)
            .await
    }

    /// `POST /v1/identities/{id}/faces`.
    pub async fn attach_faces(
        &self,
        id: &str,
        face_ids: &[String],
    ) -> Result<Identity, ClientError> {
        let req = AttachFaces {
            face_ids: face_ids.to_vec(),
        };
        self.post(&format!("/identities/{}/faces", encode(id)), &req)
            .await
    }

    /// `DELETE /v1/identities/{id}/faces/{face}`.
    pub async fn detach_face(&self, id: &str, face: &str) -> Result<Identity, ClientError> {
        let path = format!("/identities/{}/faces/{}", encode(id), encode(face));
        self.call(Method::DELETE, &path, None::<&()>).await
    }

    /// `GET /v1/faces`.
    pub async fn faces(
        &self,
        identity: Option<&str>,
        unassigned: bool,
        limit: Option<u64>,
        offset: Option<u64>,
    ) -> Result<Page<Face>, ClientError> {
        let qs = query(&[
            ("identity", identity.map(str::to_string)),
            ("unassigned", unassigned.then(|| "true".to_string())),
            ("limit", limit.map(|v| v.to_string())),
            ("offset", offset.map(|v| v.to_string())),
        ]);
        self.get(&format!("/faces{qs}")).await
    }

    /// `GET /v1/faces/{id}`.
    pub async fn face(&self, id: &str) -> Result<Face, ClientError> {
        self.get(&format!("/faces/{}", encode(id))).await
    }

    /// `DELETE /v1/faces/{id}`.
    pub async fn delete_face(&self, id: &str) -> Result<Face, ClientError> {
        self.call(
            Method::DELETE,
            &format!("/faces/{}", encode(id)),
            None::<&()>,
        )
        .await
    }

    /// `GET /v1/faces/{id}/crop`: the aligned 112x112 crop as PNG.
    pub async fn face_crop(&self, id: &str) -> Result<Bytes, ClientError> {
        self.raw(
            Method::GET,
            &format!("{API_PREFIX}/faces/{}/crop", encode(id)),
            None,
        )
        .await
    }

    /// `GET /v1/faces/{id}/source`: the source image or video frame, as
    /// stored (JPEG for frames).
    pub async fn face_source(&self, id: &str) -> Result<Bytes, ClientError> {
        self.raw(
            Method::GET,
            &format!("{API_PREFIX}/faces/{}/source", encode(id)),
            None,
        )
        .await
    }

    /// `GET /v1/faces/{id}/candidates`: identities closest to a stored face.
    pub async fn face_candidates(
        &self,
        id: &str,
        gallery: Option<&str>,
        k: Option<usize>,
    ) -> Result<FaceCandidates, ClientError> {
        let qs = query(&[
            ("gallery", gallery.map(str::to_string)),
            ("k", k.map(|v| v.to_string())),
        ]);
        self.get(&format!("/faces/{}/candidates{qs}", encode(id)))
            .await
    }

    /// `POST /v1/faces/{id}/review`.
    pub async fn review(
        &self,
        face: &str,
        req: &ReviewRequest,
    ) -> Result<ReviewResponse, ClientError> {
        self.post(&format!("/faces/{}/review", encode(face)), req)
            .await
    }

    /// `GET /v1/galleries`.
    pub async fn galleries(&self) -> Result<Vec<Gallery>, ClientError> {
        self.get("/galleries").await
    }

    /// `POST /v1/galleries`.
    pub async fn create_gallery(&self, req: &NewGallery) -> Result<Gallery, ClientError> {
        self.post("/galleries", req).await
    }

    /// `GET /v1/galleries/{id}`.
    pub async fn gallery(&self, id: &str) -> Result<Gallery, ClientError> {
        self.get(&format!("/galleries/{}", encode(id))).await
    }

    /// `PATCH /v1/galleries/{id}`.
    pub async fn update_gallery(
        &self,
        id: &str,
        patch: &GalleryPatch,
    ) -> Result<Gallery, ClientError> {
        self.call(
            Method::PATCH,
            &format!("/galleries/{}", encode(id)),
            Some(patch),
        )
        .await
    }

    /// `DELETE /v1/galleries/{id}`; the identities stay.
    pub async fn delete_gallery(&self, id: &str) -> Result<Gallery, ClientError> {
        self.call(
            Method::DELETE,
            &format!("/galleries/{}", encode(id)),
            None::<&()>,
        )
        .await
    }

    /// `POST /v1/galleries/{id}/members`.
    pub async fn add_members(
        &self,
        id: &str,
        identity_ids: &[String],
    ) -> Result<Gallery, ClientError> {
        let req = Members {
            identity_ids: identity_ids.to_vec(),
        };
        self.post(&format!("/galleries/{}/members", encode(id)), &req)
            .await
    }

    /// `DELETE /v1/galleries/{id}/members/{identity}`.
    pub async fn remove_member(&self, id: &str, identity: &str) -> Result<Gallery, ClientError> {
        let path = format!("/galleries/{}/members/{}", encode(id), encode(identity));
        self.call(Method::DELETE, &path, None::<&()>).await
    }

    /// `GET /v1/jobs`.
    pub async fn jobs(&self, limit: Option<u64>) -> Result<Vec<Job>, ClientError> {
        self.get(&format!(
            "/jobs{}",
            query(&[("limit", limit.map(|v| v.to_string()))])
        ))
        .await
    }

    /// `POST /v1/jobs`.
    pub async fn start_job(&self, req: &JobRequest) -> Result<Job, ClientError> {
        self.post("/jobs", req).await
    }

    /// `GET /v1/jobs/{id}`.
    pub async fn job(&self, id: &str) -> Result<Job, ClientError> {
        self.get(&format!("/jobs/{}", encode(id))).await
    }

    /// `POST /v1/jobs/{id}/cancel`.
    pub async fn cancel_job(&self, id: &str) -> Result<Job, ClientError> {
        self.post(&format!("/jobs/{}/cancel", encode(id)), &())
            .await
    }

    /// `GET /v1/jobs/{id}/events?after=N`: the events so far.
    pub async fn job_events(&self, id: &str, after: u64) -> Result<JobEvents, ClientError> {
        self.get(&format!("/jobs/{}/events?after={after}", encode(id)))
            .await
    }

    /// `GET /v1/jobs/{id}/events?follow=true`: streams events as NDJSON
    /// and calls `on_event` for each until the job finishes or `on_event`
    /// returns false.
    pub async fn follow_job(
        &self,
        id: &str,
        after: u64,
        mut on_event: impl FnMut(JobEvent) -> bool,
    ) -> Result<(), ClientError> {
        let path = format!(
            "{API_PREFIX}/jobs/{}/events?follow=true&after={after}",
            encode(id)
        );
        let resp = self.send(Method::GET, &path, None).await?;
        let status = resp.status();
        let mut body = resp.into_body();
        if !status.is_success() {
            let bytes = body
                .collect()
                .await
                .map_err(|e| ClientError::Http(e.to_string()))?
                .to_bytes();
            return Err(Self::error_from(status, &bytes).await);
        }
        let mut buf: Vec<u8> = Vec::new();
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|e| ClientError::Http(e.to_string()))?;
            let Ok(data) = frame.into_data() else {
                continue;
            };
            buf.extend_from_slice(&data);
            while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line = &line[..line.len() - 1];
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let ev: JobEvent =
                    serde_json::from_slice(line).map_err(|e| ClientError::Decode(e.to_string()))?;
                if !on_event(ev) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// `GET /v1/audit`.
    pub async fn audit(
        &self,
        after: Option<u64>,
        action: Option<&str>,
        target: Option<&str>,
        limit: Option<u64>,
    ) -> Result<Vec<AuditEntry>, ClientError> {
        let qs = query(&[
            ("after", after.map(|v| v.to_string())),
            ("action", action.map(str::to_string)),
            ("target", target.map(str::to_string)),
            ("limit", limit.map(|v| v.to_string())),
        ]);
        self.get(&format!("/audit{qs}")).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding() {
        assert_eq!(encode("a b/c"), "a%20b%2Fc");
        assert_eq!(encode("idn_01"), "idn_01");
        assert_eq!(query(&[("a", None)]), "");
        assert_eq!(
            query(&[
                ("a", Some("x y".into())),
                ("b", None),
                ("c", Some("1".into()))
            ]),
            "?a=x%20y&c=1"
        );
    }

    #[tokio::test]
    async fn missing_socket_is_unreachable() {
        let c = Client::new("/nonexistent/openbr.sock");
        let err = c.health().await.unwrap_err();
        assert!(err.is_unreachable());
        assert!(err.to_string().contains("/nonexistent/openbr.sock"));
    }
}
