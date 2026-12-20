use serde::{Deserialize, Serialize};
use serde_json::Value;

fn schema_version() -> String {
    crate::SCHEMA_VERSION.to_string()
}

fn yes() -> bool {
    true
}

fn default_k() -> usize {
    5
}

fn default_fps() -> f32 {
    2.0
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

/// A point in image pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point {
    /// Horizontal position.
    pub x: f32,
    /// Vertical position.
    pub y: f32,
}

/// A box in image pixels: top left corner and size.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct BBox {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// Head pose in degrees, estimated from the five landmarks and an average
/// face: an estimate, not a 3D measurement. Yaw is positive when the face
/// turns toward the image's right, pitch when it tilts up, roll clockwise.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct HeadPose {
    /// Degrees.
    pub yaw: f32,
    /// Degrees.
    pub pitch: f32,
    /// Degrees.
    pub roll: f32,
}

/// A detected face: box, detector score, five landmarks (eyes, nose tip,
/// mouth corners) and the head pose estimated from them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DetectedFace {
    /// Bounding box.
    pub bbox: BBox,
    /// Detector confidence in `[0, 1]`.
    pub score: f32,
    /// The five landmarks.
    pub landmarks: [Point; 5],
    /// Head pose, when the landmarks allow an estimate.
    #[serde(default)]
    pub pose: Option<HeadPose>,
}

/// An image: uploaded bytes or a file the daemon can read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ImageInput {
    /// The encoded image (JPEG, PNG, WebP, ...) in standard base64.
    Base64(String),
    /// A path on the daemon's machine.
    Path(String),
}

impl ImageInput {
    /// Base64 encodes image bytes for upload.
    ///
    /// ```
    /// use openbr_api::ImageInput;
    /// assert_eq!(ImageInput::from_bytes(b"hi"), ImageInput::Base64("aGk=".into()));
    /// ```
    pub fn from_bytes(bytes: &[u8]) -> Self {
        use base64::Engine as _;
        ImageInput::Base64(base64::engine::general_purpose::STANDARD.encode(bytes))
    }
}

impl VideoInput {
    /// Base64 encodes a video file for upload.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        use base64::Engine as _;
        VideoInput::Base64(base64::engine::general_purpose::STANDARD.encode(bytes))
    }
}

/// A video: a file the daemon can read, a stream URL (rtsp, http, https)
/// or uploaded bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum VideoInput {
    /// A path on the daemon's machine.
    Path(String),
    /// A stream or remote file URL.
    Url(String),
    /// The whole file in standard base64.
    Base64(String),
}

/// Whether a candidate is the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// At or above the gallery's match threshold.
    Match,
    /// Close to the threshold: needs an operator's review.
    Possible,
    /// Below the possible threshold.
    NoMatch,
}

impl std::fmt::Display for Decision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Decision::Match => "match",
            Decision::Possible => "possible",
            Decision::NoMatch => "no_match",
        })
    }
}

/// Thresholds in force for a search.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Thresholds {
    /// Match threshold (cosine similarity).
    pub threshold: f32,
    /// Possible match threshold.
    pub possible: f32,
    /// True when calibrated on labelled data for this gallery and model.
    pub calibrated: bool,
}

/// The loaded detector and recognizer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineInfo {
    /// Detector model id.
    pub detector: String,
    /// Recognizer model id; embeddings are tagged with it.
    pub recognizer: String,
    /// Embedding size.
    pub dim: usize,
    /// The recognizer's default match threshold.
    pub match_threshold: f32,
}

/// Counts of stored records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Counts {
    /// Identities.
    pub identities: u64,
    /// Faces.
    pub faces: u64,
    /// Faces not linked to an identity.
    pub unassigned_faces: u64,
    /// Galleries.
    pub galleries: u64,
    /// Jobs queued or running.
    pub active_jobs: u64,
}

/// `GET /v1/health`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Health {
    /// Response schema version.
    #[serde(default = "schema_version")]
    pub schema_version: String,
    /// `ok`, or `degraded` while no engine is loaded.
    pub status: String,
    /// openbrd's version.
    pub version: String,
    /// The engine, when loaded.
    pub engine: Option<EngineInfo>,
    /// Why no engine is loaded.
    pub engine_error: Option<String>,
    /// Record counts.
    pub counts: Counts,
    /// Seconds since start.
    pub uptime_secs: u64,
}

/// A person or subject with faces attached.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    /// Stable id (`idn_...`).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Id in another system (unique when set).
    pub external_id: Option<String>,
    /// Free-form JSON object.
    pub metadata: Value,
    /// Tags.
    pub tags: Vec<String>,
    /// Names of the galleries it belongs to.
    pub galleries: Vec<String>,
    /// Number of attached faces.
    pub faces: u64,
    /// RFC 3339 time.
    pub created: String,
    /// RFC 3339 time.
    pub updated: String,
}

/// `POST /v1/identities`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct NewIdentity {
    /// Display name.
    pub name: String,
    /// Id in another system.
    #[serde(default)]
    pub external_id: Option<String>,
    /// Free-form JSON object.
    #[serde(default = "empty_object")]
    pub metadata: Value,
    /// Tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Galleries (names or ids) to add it to; created if missing.
    #[serde(default)]
    pub galleries: Vec<String>,
}

/// `PATCH /v1/identities/{id}`: only the fields given change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct IdentityPatch {
    /// New name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New external id; an empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// Replaces the metadata object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// Replaces the tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

/// `POST /v1/identities/{id}/merge`: moves the faces and gallery
/// memberships of `from` into the target, then deletes `from`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeRequest {
    /// Identities to merge into the target.
    pub from: Vec<String>,
}

/// `POST /v1/identities/{id}/faces`: links existing faces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachFaces {
    /// Face ids.
    pub face_ids: Vec<String>,
}

/// `POST /v1/identities/{id}/enroll`: detects the largest face in the
/// image and attaches it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnrollRequest {
    /// The image.
    pub image: ImageInput,
    /// Name to record as the source (a file name, say).
    #[serde(default)]
    pub source_name: Option<String>,
    /// Enroll even if the face is turned past the daemon's pose limits.
    #[serde(default)]
    pub allow_turned: bool,
}

/// Where a face came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaceSource {
    /// `image` or `video`.
    pub kind: String,
    /// File name, path or URL as given.
    pub name: String,
    /// Frame index (video only).
    pub frame: Option<u64>,
    /// Milliseconds from the start (video only).
    pub timestamp_ms: Option<u64>,
    /// Whether `GET /v1/faces/{id}/source` can return the image or frame.
    pub stored: bool,
}

/// One detected and embedded face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Face {
    /// Stable id (`face_...`).
    pub id: String,
    /// Linked identity, if any.
    pub identity_id: Option<String>,
    /// Its name.
    pub identity_name: Option<String>,
    /// Where it came from.
    pub source: FaceSource,
    /// Box in the source image or frame.
    pub bbox: BBox,
    /// Landmarks in the source image or frame.
    pub landmarks: [Point; 5],
    /// Detector score.
    pub det_score: f32,
    /// Head pose estimate.
    pub pose: Option<HeadPose>,
    /// Quality in `[0, 1]`.
    pub quality: f32,
    /// Recognizer ids it has embeddings for.
    pub models: Vec<String>,
    /// Left out of its identity's prototype as an outlier.
    pub outlier: bool,
    /// Video track it came from (`job_id/track`).
    pub track: Option<String>,
    /// RFC 3339 time.
    pub created: String,
    /// RFC 3339 time.
    pub updated: String,
}

/// `POST /v1/identities/{id}/enroll` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnrollResponse {
    /// The identity after enrollment.
    pub identity: Identity,
    /// The new face.
    pub face: Face,
    /// Problems that didn't stop the enrollment, such as a turned face.
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// A page of results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page<T> {
    /// The items.
    pub items: Vec<T>,
    /// Total matching items.
    pub total: u64,
    /// Offset of the first item.
    pub offset: u64,
}

/// A named collection of identities (a watchlist) that scopes searches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gallery {
    /// Stable id (`gal_...`).
    pub id: String,
    /// Unique name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Number of identities.
    pub members: u64,
    /// Thresholds for the active recognizer.
    pub thresholds: Thresholds,
    /// Calibration details, when calibrated.
    pub calibration: Option<Value>,
    /// RFC 3339 time.
    pub created: String,
    /// RFC 3339 time.
    pub updated: String,
}

/// `POST /v1/galleries`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct NewGallery {
    /// Unique name: letters, digits, `_`, `-`, `.`.
    pub name: String,
    /// Description.
    #[serde(default)]
    pub description: String,
}

/// `PATCH /v1/galleries/{id}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GalleryPatch {
    /// New description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Sets the match threshold by hand (clears calibration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f32>,
    /// Sets the possible threshold by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub possible: Option<f32>,
}

/// `POST /v1/galleries/{id}/members`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Members {
    /// Identity ids.
    pub identity_ids: Vec<String>,
}

/// A detector or recognizer in the registry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    /// Id, `<name>-<version>`.
    pub id: String,
    /// `detector` or `recognizer`.
    pub role: String,
    /// Name.
    pub name: String,
    /// Version.
    pub version: String,
    /// SPDX license of the weights.
    pub license: String,
    /// Project page.
    pub source: String,
    /// Pinned download URL.
    pub url: String,
    /// Expected SHA-256.
    pub sha256: String,
    /// File name in the models directory.
    pub file: String,
    /// The file is present.
    pub present: bool,
    /// The active model for its role.
    pub active: bool,
}

/// `GET /v1/models`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Models {
    /// The models directory on the daemon.
    pub dir: String,
    /// The loaded engine.
    pub engine: Option<EngineInfo>,
    /// Why no engine is loaded.
    pub engine_error: Option<String>,
    /// The registry.
    pub models: Vec<Model>,
}

/// `POST /v1/detect`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectRequest {
    /// The image.
    pub image: ImageInput,
}

/// `POST /v1/detect` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectResponse {
    /// Response schema version.
    #[serde(default = "schema_version")]
    pub schema_version: String,
    /// Image width.
    pub width: u32,
    /// Image height.
    pub height: u32,
    /// Faces, best first.
    pub faces: Vec<DetectedFace>,
}

/// `POST /v1/compare`: the largest face in each image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompareRequest {
    /// First image.
    pub a: ImageInput,
    /// Second image.
    pub b: ImageInput,
}

/// `POST /v1/compare` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompareResponse {
    /// Response schema version.
    #[serde(default = "schema_version")]
    pub schema_version: String,
    /// Cosine similarity.
    pub score: f32,
    /// Estimated probability of the same person.
    pub confidence: f32,
    /// Decision against the recognizer's default thresholds.
    pub decision: Decision,
    /// Face used in `a`.
    pub face_a: DetectedFace,
    /// Face used in `b`.
    pub face_b: DetectedFace,
}

/// `POST /v1/recognize`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecognizeRequest {
    /// The image.
    pub image: ImageInput,
    /// Gallery (name or id) to search; all identities when absent.
    #[serde(default)]
    pub gallery: Option<String>,
    /// Candidates per face (1 to 100).
    #[serde(default = "default_k")]
    pub k: usize,
    /// Store the faces found as unassigned faces for review (default true).
    #[serde(default = "yes")]
    pub store: bool,
    /// Name to record as the source.
    #[serde(default)]
    pub source_name: Option<String>,
}

impl RecognizeRequest {
    /// A request with the defaults: all identities, 5 candidates, stored.
    pub fn new(image: ImageInput) -> Self {
        Self {
            image,
            gallery: None,
            k: default_k(),
            store: true,
            source_name: None,
        }
    }
}

/// A recommended identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    /// Identity id.
    pub identity_id: String,
    /// Name.
    pub name: String,
    /// External id.
    pub external_id: Option<String>,
    /// Best cosine similarity to the identity's faces or prototype.
    pub score: f32,
    /// Calibrated probability of a genuine match.
    pub confidence: f32,
    /// Decision against the gallery's thresholds.
    pub decision: Decision,
}

/// One face in a recognition result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaceResult {
    /// Stored face id, when stored.
    pub face_id: Option<String>,
    /// The detection.
    pub face: DetectedFace,
    /// Quality in `[0, 1]`.
    pub quality: f32,
    /// The best candidate's decision (`no_match` without candidates).
    pub decision: Decision,
    /// Best first.
    pub candidates: Vec<Candidate>,
}

/// `POST /v1/recognize` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecognizeResponse {
    /// Response schema version.
    #[serde(default = "schema_version")]
    pub schema_version: String,
    /// Image width.
    pub width: u32,
    /// Image height.
    pub height: u32,
    /// Gallery searched, if any.
    pub gallery: Option<String>,
    /// Recognizer used.
    pub model: String,
    /// Thresholds used.
    pub thresholds: Thresholds,
    /// One per face, best detection first.
    pub faces: Vec<FaceResult>,
}

/// `POST /v1/recognize/video`: starts a job and returns it. Follow its
/// events with `GET /v1/jobs/{id}/events?follow=true`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoRequest {
    /// The video.
    pub video: VideoInput,
    /// Gallery (name or id) to search; all identities when absent.
    #[serde(default)]
    pub gallery: Option<String>,
    /// Candidates per track.
    #[serde(default = "default_k")]
    pub k: usize,
    /// Frames per second to analyze (0.1 to 30, default 2).
    #[serde(default = "default_fps")]
    pub fps: f32,
    /// Stop after this many sampled frames (streams run until cancelled
    /// otherwise).
    #[serde(default)]
    pub max_frames: Option<u64>,
    /// Store each track's best face for review (default true).
    #[serde(default = "yes")]
    pub store: bool,
    /// Name to record as the source of an uploaded video (a file name,
    /// say); paths and URLs are recorded as given.
    #[serde(default)]
    pub source_name: Option<String>,
}

impl VideoRequest {
    /// A request with the defaults.
    pub fn new(video: VideoInput) -> Self {
        Self {
            video,
            gallery: None,
            k: default_k(),
            fps: default_fps(),
            max_frames: None,
            store: true,
            source_name: None,
        }
    }
}

/// An event in a video job's stream, one JSON object per line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VideoEvent {
    /// The video opened.
    Started {
        /// Frame width after scaling.
        width: u32,
        /// Frame height after scaling.
        height: u32,
        /// Sampling rate.
        fps: f32,
    },
    /// A new face track appeared, with a first guess.
    TrackStarted {
        /// Track number within the job.
        track: u64,
        /// Time in milliseconds.
        ms: u64,
        /// The first detection.
        face: DetectedFace,
        /// Candidates for the first detection.
        candidates: Vec<Candidate>,
        /// Their best decision.
        decision: Decision,
    },
    /// A track ended; the final result for that person.
    Track(TrackResult),
    /// Frames analyzed so far.
    Progress {
        /// Sampled frames read.
        frames: u64,
        /// Time reached, in milliseconds.
        ms: u64,
        /// Tracks open.
        active_tracks: u64,
    },
    /// The video ended or the job was cancelled.
    Done {
        /// Sampled frames read.
        frames: u64,
        /// Tracks found.
        tracks: u64,
        /// True when cancelled.
        cancelled: bool,
    },
    /// The job failed.
    Error {
        /// What went wrong.
        error: String,
    },
}

/// The result for one face track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackResult {
    /// Track number within the job.
    pub track: u64,
    /// Stored face id of the best detection, when stored.
    pub face_id: Option<String>,
    /// First time seen, ms.
    pub first_ms: u64,
    /// Last time seen, ms.
    pub last_ms: u64,
    /// Detections joined.
    pub detections: u64,
    /// The best detection.
    pub face: DetectedFace,
    /// Its quality.
    pub quality: f32,
    /// Time of the best detection, ms.
    pub best_ms: u64,
    /// The best candidate's decision.
    pub decision: Decision,
    /// Candidates for the track's mean embedding, best first.
    pub candidates: Vec<Candidate>,
}

/// Job states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Waiting to run.
    Queued,
    /// Running.
    Running,
    /// Finished.
    Succeeded,
    /// Stopped by an error.
    Failed,
    /// Stopped on request.
    Cancelled,
}

impl JobState {
    /// True once the job can't change any more.
    pub fn is_final(self) -> bool {
        matches!(
            self,
            JobState::Succeeded | JobState::Failed | JobState::Cancelled
        )
    }
}

/// A long-running task: video analysis, calibration, prototype refresh or
/// re-embedding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// Stable id (`job_...`).
    pub id: String,
    /// `recognize_video`, `calibrate`, `refresh_prototypes` or `reembed`.
    pub kind: String,
    /// State.
    pub state: JobState,
    /// Progress in `[0, 1]`, when known.
    pub progress: Option<f32>,
    /// Latest status line.
    pub message: String,
    /// Parameters.
    pub params: Value,
    /// Result, when finished.
    pub result: Option<Value>,
    /// Error, when failed.
    pub error: Option<String>,
    /// Number of events so far.
    pub events: u64,
    /// RFC 3339 time.
    pub created: String,
    /// RFC 3339 time.
    pub updated: String,
}

/// One stored job event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobEvent {
    /// Sequence number from 1.
    pub seq: u64,
    /// The event; video jobs emit [`VideoEvent`]s.
    pub event: Value,
}

/// `GET /v1/jobs/{id}/events` (JSON form).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobEvents {
    /// The job.
    pub job: Job,
    /// Events after the requested sequence number.
    pub events: Vec<JobEvent>,
}

/// `POST /v1/jobs`: starts a maintenance job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobRequest {
    /// Fits a gallery's thresholds and confidence to its labelled faces and
    /// reviews.
    Calibrate {
        /// Gallery name or id.
        gallery: String,
        /// False match rate to aim for (default 0.001).
        #[serde(default)]
        target_fmr: Option<f32>,
    },
    /// Recomputes identity prototypes and flags outlier faces.
    RefreshPrototypes {
        /// Only this gallery's identities.
        #[serde(default)]
        gallery: Option<String>,
    },
    /// Embeds every stored face crop with the active recognizer.
    Reembed {},
}

/// `GET /v1/faces/{id}/candidates`: the closest identities to a stored
/// face, searched with its stored embedding (no image needed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaceCandidates {
    /// Response schema version.
    #[serde(default = "schema_version")]
    pub schema_version: String,
    /// The face.
    pub face_id: String,
    /// Gallery searched, if any.
    pub gallery: Option<String>,
    /// Recognizer used.
    pub model: String,
    /// Thresholds used.
    pub thresholds: Thresholds,
    /// The best candidate's decision (`no_match` without candidates).
    pub decision: Decision,
    /// Best first; empty when the face has no embedding for the active
    /// recognizer.
    pub candidates: Vec<Candidate>,
}

/// Operator decisions on a recommended match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    /// The face is this identity: link it.
    Confirm,
    /// The face is not this identity.
    Reject,
}

/// `POST /v1/faces/{id}/review`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewRequest {
    /// The recommended identity.
    pub identity_id: String,
    /// Confirm or reject.
    pub decision: ReviewDecision,
    /// Free text.
    #[serde(default)]
    pub note: String,
}

/// A recorded review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    /// Stable id (`rev_...`).
    pub id: String,
    /// The face.
    pub face_id: String,
    /// The identity.
    pub identity_id: String,
    /// Confirm or reject.
    pub decision: ReviewDecision,
    /// Similarity at review time.
    pub score: Option<f32>,
    /// Who reviewed.
    pub operator: String,
    /// Free text.
    pub note: String,
    /// RFC 3339 time.
    pub created: String,
}

/// `POST /v1/faces/{id}/review` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewResponse {
    /// The review.
    pub review: Review,
    /// The face afterwards.
    pub face: Face,
}

/// One audit log entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEntry {
    /// Sequence number, increasing.
    pub seq: u64,
    /// RFC 3339 time with milliseconds.
    pub time: String,
    /// Client name sent in `X-Openbr-Client`.
    pub client: String,
    /// Operator sent in `X-Openbr-Operator`.
    pub operator: String,
    /// Peer user id from the socket.
    pub uid: Option<u32>,
    /// Peer process id from the socket.
    pub pid: Option<i32>,
    /// What was done, such as `recognize` or `identity.update`.
    pub action: String,
    /// The record acted on.
    pub target: String,
    /// Input source (file name, path or URL).
    pub source: String,
    /// Details: results, changed fields.
    pub detail: Value,
}

/// The body of every error response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// What went wrong.
    pub error: String,
    /// Stable code: `bad_request`, `not_found`, `conflict`, `no_face`,
    /// `too_large`, `engine_unavailable`, `internal`.
    pub code: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inputs_use_one_key() {
        let i: ImageInput = serde_json::from_value(json!({"path": "/srv/a.jpg"})).unwrap();
        assert_eq!(i, ImageInput::Path("/srv/a.jpg".into()));
        assert!(serde_json::from_value::<ImageInput>(json!({"path": "a", "base64": "b"})).is_err());
        let v: VideoInput = serde_json::from_value(json!({"url": "rtsp://cam/1"})).unwrap();
        assert_eq!(v, VideoInput::Url("rtsp://cam/1".into()));
    }

    #[test]
    fn request_defaults() {
        let r: RecognizeRequest = serde_json::from_value(json!({"image": {"path": "x"}})).unwrap();
        assert_eq!(r, RecognizeRequest::new(ImageInput::Path("x".into())));
        let v: VideoRequest = serde_json::from_value(json!({"video": {"path": "x"}})).unwrap();
        assert_eq!(v, VideoRequest::new(VideoInput::Path("x".into())));
        let n: NewIdentity = serde_json::from_value(json!({"name": "Ada"})).unwrap();
        assert_eq!(n.metadata, json!({}));
        let p: IdentityPatch = serde_json::from_value(json!({"tags": ["a"]})).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), json!({"tags": ["a"]}));
    }

    #[test]
    fn video_events_are_tagged() {
        let e = VideoEvent::Done {
            frames: 3,
            tracks: 1,
            cancelled: false,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], "done");
        assert_eq!(serde_json::from_value::<VideoEvent>(v).unwrap(), e);
        let t: VideoEvent = serde_json::from_value(json!({
            "type": "track", "track": 1, "face_id": null, "first_ms": 0, "last_ms": 500,
            "detections": 2, "quality": 0.5, "best_ms": 0, "decision": "possible", "candidates": [],
            "face": {"bbox": {"x": 0, "y": 0, "width": 1, "height": 1}, "score": 0.9,
                     "landmarks": [{"x":0,"y":0},{"x":0,"y":0},{"x":0,"y":0},{"x":0,"y":0},{"x":0,"y":0}],
                     "pose": {"yaw": 10, "pitch": -5, "roll": 0}}
        }))
        .unwrap();
        assert!(matches!(
            t,
            VideoEvent::Track(TrackResult {
                decision: Decision::Possible,
                ..
            })
        ));
    }

    #[test]
    fn job_requests_are_tagged_by_kind() {
        let j: JobRequest =
            serde_json::from_value(json!({"kind": "calibrate", "gallery": "staff"})).unwrap();
        assert_eq!(
            j,
            JobRequest::Calibrate {
                gallery: "staff".into(),
                target_fmr: None
            }
        );
        let r: JobRequest = serde_json::from_value(json!({"kind": "reembed"})).unwrap();
        assert_eq!(r, JobRequest::Reembed {});
        assert!(JobState::Cancelled.is_final() && !JobState::Running.is_final());
        assert_eq!(Decision::NoMatch.to_string(), "no_match");
    }
}
