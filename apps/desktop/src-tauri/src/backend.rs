//! Calls to openbrd on behalf of the web view. Everything here takes a
//! [`Client`], so the tests run it against a stub daemon without Tauri.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use openbr_api::client::Client;
use openbr_api::*;
use serde::{Deserialize, Serialize};

use crate::error::{CmdError, CmdResult, ErrorKind};
use crate::settings::SocketSource;

/// Client name in openbrd's audit log.
pub const CLIENT_NAME: &str = "openbr-desktop";

/// Videos up to this size are uploaded; bigger ones are sent as a path the
/// daemon has to be able to read. openbrd's default body limit is 64 MiB
/// and base64 adds a third.
pub const MAX_VIDEO_UPLOAD: u64 = 44 * 1024 * 1024;

/// A client for `socket`.
pub fn client(socket: &Path, operator: &str) -> Client {
    let c = Client::new(socket).with_client_name(CLIENT_NAME);
    if operator.is_empty() {
        c
    } else {
        c.with_operator(operator)
    }
}

/// What the status bar shows. Never an error: an unreachable daemon is a
/// state, not a failure.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// The socket in use.
    pub socket: String,
    /// Where its path came from.
    pub socket_source: SocketSource,
    /// The daemon answered.
    pub reachable: bool,
    /// Its health report.
    pub health: Option<Health>,
    /// Why it could not be reached or answered with an error.
    pub error: Option<CmdError>,
    /// This app's version.
    pub app_version: String,
}

/// `GET /v1/health`, as a status.
pub async fn status(c: &Client, source: SocketSource) -> Status {
    let (health, error) = match c.health().await {
        Ok(h) => (Some(h), None),
        Err(e) => (None, Some(CmdError::from(e))),
    };
    Status {
        socket: c.socket().display().to_string(),
        socket_source: source,
        reachable: health.is_some(),
        health,
        error,
        app_version: env!("CARGO_PKG_VERSION").into(),
    }
}

/// The MIME type of image bytes, by their magic numbers.
pub fn image_mime(bytes: &[u8]) -> &'static str {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "image/webp",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'B', b'M', ..] => "image/bmp",
        _ => "application/octet-stream",
    }
}

/// A `data:` URL for image bytes.
pub fn data_url(bytes: &[u8]) -> String {
    format!(
        "data:{};base64,{}",
        image_mime(bytes),
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

async fn read_file(path: &Path) -> CmdResult<Vec<u8>> {
    tokio::fs::read(path)
        .await
        .map_err(|e| CmdError::io(&path.display().to_string(), e))
}

/// Options for a recognition.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RecognizeOptions {
    /// Gallery to search; empty searches every identity.
    pub gallery: String,
    /// Candidates per face.
    pub k: Option<usize>,
    /// Keep the faces for review (default true).
    pub store: Option<bool>,
}

impl RecognizeOptions {
    fn gallery(&self) -> Option<String> {
        Some(self.gallery.trim().to_string()).filter(|g| !g.is_empty())
    }
}

/// A recognized photo with the image to draw the boxes on.
#[derive(Debug, Clone, Serialize)]
pub struct RecognizedImage {
    /// File name.
    pub name: String,
    /// The image as a data URL.
    pub image: String,
    /// openbrd's answer.
    pub result: RecognizeResponse,
}

/// Uploads a local photo to `POST /v1/recognize`.
pub async fn recognize_file(
    c: &Client,
    path: &Path,
    opts: &RecognizeOptions,
) -> CmdResult<RecognizedImage> {
    let bytes = read_file(path).await?;
    let name = file_name(path);
    let mut req = RecognizeRequest::new(ImageInput::from_bytes(&bytes));
    req.gallery = opts.gallery();
    req.k = opts.k.unwrap_or(5);
    req.store = opts.store.unwrap_or(true);
    req.source_name = Some(name.clone());
    let result = c.recognize(&req).await?;
    Ok(RecognizedImage {
        name,
        image: data_url(&bytes),
        result,
    })
}

/// Where a video comes from.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum VideoSource {
    /// A local file.
    File(String),
    /// A stream or remote file URL.
    Url(String),
}

/// Options for a video job.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct VideoOptions {
    /// Gallery to search.
    pub gallery: String,
    /// Candidates per track.
    pub k: Option<usize>,
    /// Frames per second to analyze.
    pub fps: Option<f32>,
    /// Stop after this many frames.
    pub max_frames: Option<u64>,
    /// Keep each track's best face for review (default true).
    pub store: Option<bool>,
}

/// Checks a stream URL before it goes to the daemon.
pub fn check_url(url: &str) -> CmdResult<String> {
    let url = url.trim();
    let ok = ["rtsp://", "rtsps://", "http://", "https://"]
        .iter()
        .any(|p| url.len() > p.len() && url[..p.len()].eq_ignore_ascii_case(p));
    if ok {
        Ok(url.to_string())
    } else {
        Err(CmdError::new(
            ErrorKind::Other,
            "stream URLs start with rtsp://, rtsps://, http:// or https://",
        ))
    }
}

/// The video input for a source: small files are uploaded, large ones
/// sent as their absolute path.
pub async fn video_input(src: &VideoSource) -> CmdResult<(VideoInput, String)> {
    match src {
        VideoSource::Url(u) => {
            let u = check_url(u)?;
            Ok((VideoInput::Url(u.clone()), u))
        }
        VideoSource::File(p) => {
            let path = PathBuf::from(p);
            let meta = tokio::fs::metadata(&path)
                .await
                .map_err(|e| CmdError::io(p, e))?;
            if !meta.is_file() {
                return Err(CmdError::new(ErrorKind::Io, format!("{p}: not a file")));
            }
            let name = file_name(&path);
            if meta.len() <= MAX_VIDEO_UPLOAD {
                Ok((VideoInput::from_bytes(&read_file(&path).await?), name))
            } else {
                let abs = std::fs::canonicalize(&path).map_err(|e| CmdError::io(p, e))?;
                Ok((VideoInput::Path(abs.display().to_string()), name))
            }
        }
    }
}

/// Starts `POST /v1/recognize/video`.
pub async fn start_video(c: &Client, src: &VideoSource, opts: &VideoOptions) -> CmdResult<Job> {
    let (input, name) = video_input(src).await?;
    let mut req = VideoRequest::new(input);
    req.source_name = Some(name);
    req.gallery = Some(opts.gallery.trim().to_string()).filter(|g| !g.is_empty());
    req.k = opts.k.unwrap_or(5);
    req.fps = opts.fps.unwrap_or(2.0);
    req.max_frames = opts.max_frames;
    req.store = opts.store.unwrap_or(true);
    Ok(c.recognize_video(&req).await?)
}

/// Follows a job's events until it finishes or `sink` returns false.
pub async fn follow(
    c: &Client,
    job: &str,
    after: u64,
    sink: impl FnMut(JobEvent) -> bool,
) -> CmdResult<()> {
    Ok(c.follow_job(job, after, sink).await?)
}

/// The result of enrolling one file.
#[derive(Debug, Clone, Serialize)]
pub struct EnrollOutcome {
    /// The file.
    pub file: String,
    /// The enrollment, when it worked.
    pub enrolled: Option<EnrollResponse>,
    /// Why it did not.
    pub error: Option<CmdError>,
}

/// Enrolls each file into an identity; one bad file does not stop the rest.
pub async fn enroll_files(
    c: &Client,
    identity: &str,
    paths: &[String],
    allow_turned: bool,
) -> CmdResult<Vec<EnrollOutcome>> {
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let path = Path::new(p);
        let res = match read_file(path).await {
            Ok(bytes) => c
                .enroll(
                    identity,
                    &EnrollRequest {
                        image: ImageInput::from_bytes(&bytes),
                        source_name: Some(file_name(path)),
                        allow_turned,
                    },
                )
                .await
                .map_err(CmdError::from),
            Err(e) => Err(e),
        };
        if let Err(e) = &res
            && e.kind != ErrorKind::Api
            && e.kind != ErrorKind::Io
        {
            return Err(e.clone());
        }
        let (enrolled, error) = match res {
            Ok(r) => (Some(r), None),
            Err(e) => (None, Some(e)),
        };
        out.push(EnrollOutcome {
            file: p.clone(),
            enrolled,
            error,
        });
    }
    Ok(out)
}

/// An identity with its faces, for the detail page.
#[derive(Debug, Clone, Serialize)]
pub struct IdentityDetail {
    /// The identity.
    pub identity: Identity,
    /// Its faces, newest first as openbrd lists them.
    pub faces: Vec<Face>,
    /// All faces, when there are more than were fetched.
    pub total_faces: u64,
}

/// `GET /v1/identities/{id}` and its faces.
pub async fn identity_detail(c: &Client, id: &str, limit: u64) -> CmdResult<IdentityDetail> {
    let identity = c.identity(id).await?;
    let page = c.faces(Some(id), false, Some(limit), None).await?;
    Ok(IdentityDetail {
        identity,
        faces: page.items,
        total_faces: page.total,
    })
}

/// One face waiting for an operator.
#[derive(Debug, Clone, Serialize)]
pub struct QueueItem {
    /// The unlinked face.
    pub face: Face,
    /// Its closest identities.
    pub candidates: FaceCandidates,
}

/// A page of the review queue.
#[derive(Debug, Clone, Serialize)]
pub struct ReviewQueue {
    /// Unlinked faces in all.
    pub total: u64,
    /// Offset of the first item.
    pub offset: u64,
    /// This page.
    pub items: Vec<QueueItem>,
}

/// Unlinked faces with their candidates.
pub async fn review_queue(
    c: &Client,
    gallery: Option<&str>,
    k: usize,
    limit: u64,
    offset: u64,
) -> CmdResult<ReviewQueue> {
    let gallery = gallery.map(str::trim).filter(|g| !g.is_empty());
    let page = c.faces(None, true, Some(limit), Some(offset)).await?;
    let mut set = tokio::task::JoinSet::new();
    for (i, face) in page.items.into_iter().enumerate() {
        let c = c.clone();
        let gallery = gallery.map(str::to_string);
        set.spawn(async move {
            let cands = c
                .face_candidates(&face.id, gallery.as_deref(), Some(k))
                .await;
            (i, face, cands)
        });
    }
    let mut items = Vec::new();
    while let Some(r) = set.join_next().await {
        let (i, face, cands) = r.map_err(|e| CmdError::new(ErrorKind::Other, e.to_string()))?;
        items.push((
            i,
            QueueItem {
                face,
                candidates: cands?,
            },
        ));
    }
    items.sort_by_key(|(i, _)| *i);
    Ok(ReviewQueue {
        total: page.total,
        offset: page.offset,
        items: items.into_iter().map(|(_, it)| it).collect(),
    })
}

/// Assigns a face to an identity an operator picked: a confirmed review,
/// so it counts as a genuine pair for calibration.
pub async fn assign(
    c: &Client,
    face: &str,
    identity: &str,
    note: &str,
) -> CmdResult<ReviewResponse> {
    Ok(c.review(
        face,
        &ReviewRequest {
            identity_id: identity.into(),
            decision: ReviewDecision::Confirm,
            note: note.into(),
        },
    )
    .await?)
}

/// Finds the `openbr` command: next to this program first, then on `PATH`.
pub fn openbr_command() -> PathBuf {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("openbr")))
        .filter(|p| p.is_file());
    sibling.unwrap_or_else(|| PathBuf::from("openbr"))
}

/// What `openbr model fetch` printed.
#[derive(Debug, Clone, Serialize)]
pub struct FetchOutput {
    /// It exited with status 0.
    pub ok: bool,
    /// Its output, stdout then stderr.
    pub output: String,
}

/// Runs `openbr model fetch` into the daemon's models directory; it
/// downloads the pinned files, checks them and reloads the daemon.
pub async fn fetch_models(program: &Path, socket: &Path, dir: &str) -> CmdResult<FetchOutput> {
    let out = tokio::process::Command::new(program)
        .arg("--socket")
        .arg(socket)
        .args(["model", "fetch", "--dir", dir])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| CmdError::io(&program.display().to_string(), e))?;
    let mut output = String::from_utf8_lossy(&out.stdout).into_owned();
    output.push_str(&String::from_utf8_lossy(&out.stderr));
    if !out.status.success() && output.contains("ermission denied") {
        output.push_str(&format!(
            "\nThe models directory is not writable by you. Run: sudo openbr model fetch --dir {dir}\n"
        ));
    }
    Ok(FetchOutput {
        ok: out.status.success(),
        output,
    })
}

/// Filters for the audit log.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AuditFilter {
    /// Only entries after this sequence number.
    pub after: Option<u64>,
    /// Exact action.
    pub action: String,
    /// Exact target.
    pub target: String,
    /// At most this many.
    pub limit: Option<u64>,
}

/// `GET /v1/audit`.
pub async fn audit(c: &Client, f: &AuditFilter) -> CmdResult<Vec<AuditEntry>> {
    let some = |s: &str| Some(s.trim()).filter(|s| !s.is_empty()).map(str::to_string);
    Ok(c.audit(
        f.after,
        some(&f.action).as_deref(),
        some(&f.target).as_deref(),
        f.limit,
    )
    .await?)
}

/// The path part of a `openbr://` media URL, split into what and which
/// face: `/crop/face_x` or `/source/face_x`.
pub fn media_path(path: &str) -> Option<(&str, &str)> {
    let mut it = path.trim_start_matches('/').splitn(2, '/');
    let kind = it.next()?;
    let id = it.next()?.split(['?', '#']).next()?;
    let valid = !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    (matches!(kind, "crop" | "source") && valid).then_some((kind, id))
}

/// Fetches a face crop or source image for the `openbr://` protocol.
pub async fn media(c: &Client, kind: &str, id: &str) -> CmdResult<Vec<u8>> {
    let bytes = match kind {
        "crop" => c.face_crop(id).await?,
        _ => c.face_source(id).await?,
    };
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_and_data_urls() {
        assert_eq!(image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), "image/jpeg");
        assert_eq!(image_mime(b"\x89PNG\r\n"), "image/png");
        assert_eq!(image_mime(b"RIFF\0\0\0\0WEBPVP8 "), "image/webp");
        assert_eq!(image_mime(b"hello"), "application/octet-stream");
        assert_eq!(data_url(b"\x89PNG"), "data:image/png;base64,iVBORw==");
    }

    #[test]
    fn media_paths() {
        assert_eq!(media_path("/crop/face_01ab"), Some(("crop", "face_01ab")));
        assert_eq!(
            media_path("source/face_01ab?v=2"),
            Some(("source", "face_01ab"))
        );
        assert_eq!(media_path("/crop/"), None);
        assert_eq!(media_path("/crop/../etc"), None);
        assert_eq!(media_path("/health/x"), None);
        assert_eq!(media_path("/crop"), None);
    }

    #[test]
    fn stream_urls() {
        assert!(check_url(" rtsp://cam.local/1 ").is_ok());
        assert!(check_url("HTTPS://example.com/live.m3u8").is_ok());
        assert!(check_url("file:///etc/passwd").is_err());
        assert!(check_url("rtsp://").is_err());
    }

    #[test]
    fn video_sources_from_json() {
        let s: VideoSource =
            serde_json::from_value(serde_json::json!({"kind": "url", "value": "rtsp://c/1"}))
                .unwrap();
        assert!(matches!(s, VideoSource::Url(u) if u == "rtsp://c/1"));
    }
}
