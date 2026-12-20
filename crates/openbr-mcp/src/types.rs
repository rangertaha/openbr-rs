//! Tool inputs and compact outputs. Outputs keep what an agent needs to act
//! on and leave out landmarks, raw thresholds and timestamps it rarely uses.

use openbr_api as api;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---- inputs ----

/// An image: a path the daemon can read, or the file's bytes in base64.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImageArg {
    /// Absolute path of an image file readable by openbrd.
    #[serde(default)]
    pub path: Option<String>,
    /// The image file's bytes, base64 encoded (JPEG, PNG, WebP, BMP, GIF, TIFF).
    #[serde(default)]
    pub base64: Option<String>,
}

impl ImageArg {
    pub fn input(&self) -> Result<api::ImageInput, String> {
        match (&self.path, &self.base64) {
            (Some(p), None) => Ok(api::ImageInput::Path(p.clone())),
            (None, Some(b)) => Ok(api::ImageInput::Base64(b.clone())),
            _ => Err("give exactly one of `path` or `base64`".into()),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecognizeImageParams {
    #[serde(flatten)]
    pub image: ImageArg,
    /// Search only this gallery (watchlist). Omit to search every identity.
    #[serde(default)]
    pub gallery: Option<String>,
    /// Candidates per face, 1 to 20 (default 3).
    #[serde(default)]
    pub k: Option<usize>,
    /// Store the faces so they can be reviewed later (default true).
    #[serde(default)]
    pub store: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecognizeVideoParams {
    /// Absolute path of a video file readable by openbrd.
    #[serde(default)]
    pub path: Option<String>,
    /// Stream or file URL: rtsp://, rtsps://, http://, https:// or file://.
    #[serde(default)]
    pub url: Option<String>,
    /// Search only this gallery.
    #[serde(default)]
    pub gallery: Option<String>,
    /// Frames per second to analyze (default 2, at most 30).
    #[serde(default)]
    pub fps: Option<f32>,
    /// Stop after this many analyzed frames (useful for live streams).
    #[serde(default)]
    pub max_frames: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct JobResultsParams {
    /// Job id from recognize_video.
    pub job_id: String,
    /// Only events after this sequence number (pass the previous `next_after`).
    #[serde(default)]
    pub after: Option<u64>,
    /// Wait up to this many seconds (0 to 60) for the job to finish before answering.
    #[serde(default)]
    pub wait_secs: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchIdentitiesParams {
    /// Text to find in names, external ids and tags.
    #[serde(default)]
    pub query: Option<String>,
    /// Only members of this gallery.
    #[serde(default)]
    pub gallery: Option<String>,
    /// At most this many (default 20, at most 200).
    #[serde(default)]
    pub limit: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct IdentityIdParams {
    /// Identity id (idn_...).
    pub identity_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateIdentityParams {
    /// Name of the person.
    pub name: String,
    /// Id in another system (unique).
    #[serde(default)]
    pub external_id: Option<String>,
    /// Tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Free-form metadata object.
    #[serde(default)]
    pub metadata: Option<Value>,
    /// Galleries to add the identity to; missing ones are created.
    #[serde(default)]
    pub galleries: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateIdentityParams {
    /// Identity id.
    pub identity_id: String,
    /// New name.
    #[serde(default)]
    pub name: Option<String>,
    /// New external id; an empty string clears it.
    #[serde(default)]
    pub external_id: Option<String>,
    /// Replaces the tags.
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Replaces the metadata object.
    #[serde(default)]
    pub metadata: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EnrollParams {
    /// Identity id.
    pub identity_id: String,
    #[serde(flatten)]
    pub image: ImageArg,
    /// Enroll even if the face is turned past the daemon's pose limits.
    #[serde(default)]
    pub allow_turned: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewChoice {
    /// The face is this person: link it to the identity.
    Confirm,
    /// The face is not this person.
    Reject,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewParams {
    /// Face id from a recognition result.
    pub face_id: String,
    /// Identity the face was matched to.
    pub identity_id: String,
    /// confirm or reject.
    pub decision: ReviewChoice,
    /// Why (kept in the audit log).
    #[serde(default)]
    pub note: Option<String>,
}

// ---- outputs ----

#[derive(Debug, Serialize, JsonSchema)]
pub struct Pose {
    /// Degrees, positive when the face turns toward the image's right.
    pub yaw: f32,
    /// Degrees, positive when the face tilts up.
    pub pitch: f32,
    /// Degrees, positive clockwise in the image.
    pub roll: f32,
}

fn pose(p: Option<api::HeadPose>) -> Option<Pose> {
    p.map(|p| Pose {
        yaw: round1(p.yaw),
        pitch: round1(p.pitch),
        roll: round1(p.roll),
    })
}

fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn round3(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

fn bbox(b: &api::BBox) -> [i32; 4] {
    [
        b.x.round() as i32,
        b.y.round() as i32,
        b.width.round() as i32,
        b.height.round() as i32,
    ]
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CandidateOut {
    pub identity_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// Cosine similarity, -1 to 1.
    pub score: f32,
    /// Calibrated probability that this is the same person, 0 to 1.
    pub confidence: f32,
    /// match, possible or no_match.
    pub decision: String,
}

impl From<&api::Candidate> for CandidateOut {
    fn from(c: &api::Candidate) -> Self {
        Self {
            identity_id: c.identity_id.clone(),
            name: c.name.clone(),
            external_id: c.external_id.clone(),
            score: round3(c.score),
            confidence: round3(c.confidence),
            decision: c.decision.to_string(),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceOut {
    /// Stored face id, for review_match and enroll; absent when not stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_id: Option<String>,
    /// [x, y, width, height] in pixels.
    pub bbox: [i32; 4],
    /// Head pose estimated from 5 landmarks (an estimate, not true 3D).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<Pose>,
    /// 0 to 1: detector score, size, frontalness and sharpness.
    pub quality: f32,
    /// The best candidate's decision: match, possible or no_match.
    pub decision: String,
    pub candidates: Vec<CandidateOut>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecognizeImageOut {
    pub width: u32,
    pub height: u32,
    pub model: String,
    /// Similarity needed for a match.
    pub threshold: f32,
    /// Whether the threshold was calibrated on this gallery's data.
    pub calibrated: bool,
    pub faces: Vec<FaceOut>,
}

impl From<api::RecognizeResponse> for RecognizeImageOut {
    fn from(r: api::RecognizeResponse) -> Self {
        Self {
            width: r.width,
            height: r.height,
            model: r.model,
            threshold: round3(r.thresholds.threshold),
            calibrated: r.thresholds.calibrated,
            faces: r
                .faces
                .iter()
                .map(|f| FaceOut {
                    face_id: f.face_id.clone(),
                    bbox: bbox(&f.face.bbox),
                    pose: pose(f.face.pose),
                    quality: round3(f.quality),
                    decision: f.decision.to_string(),
                    candidates: f.candidates.iter().map(Into::into).collect(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct JobStarted {
    pub job_id: String,
    pub state: String,
    /// What to do next.
    pub next: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TrackOut {
    /// Track number within the job: one per person appearance.
    pub track: u64,
    /// Seconds into the video.
    pub first_s: f32,
    pub last_s: f32,
    /// Frame the best (most frontal, sharpest) face came from, in seconds.
    pub best_s: f32,
    pub detections: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<Pose>,
    pub quality: f32,
    pub decision: String,
    pub candidates: Vec<CandidateOut>,
}

impl From<&api::TrackResult> for TrackOut {
    fn from(t: &api::TrackResult) -> Self {
        Self {
            track: t.track,
            first_s: t.first_ms as f32 / 1000.0,
            last_s: t.last_ms as f32 / 1000.0,
            best_s: t.best_ms as f32 / 1000.0,
            detections: t.detections,
            face_id: t.face_id.clone(),
            pose: pose(t.face.pose),
            quality: round3(t.quality),
            decision: t.decision.to_string(),
            candidates: t.candidates.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct JobResults {
    pub job_id: String,
    pub kind: String,
    /// queued, running, succeeded, failed or cancelled.
    pub state: String,
    /// Whether the job has ended.
    pub done: bool,
    /// 0 to 1 when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<f32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// Finished tracks (video jobs) since `after`.
    pub tracks: Vec<TrackOut>,
    /// Summary when the job has ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Pass as `after` to get only newer results.
    pub next_after: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct IdentityOut {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub galleries: Vec<String>,
    /// Number of faces linked to the identity.
    pub faces: u64,
    #[serde(skip_serializing_if = "is_empty_object")]
    pub metadata: Value,
    pub updated: String,
}

fn is_empty_object(v: &Value) -> bool {
    v.is_null() || v.as_object().is_some_and(|m| m.is_empty())
}

impl From<api::Identity> for IdentityOut {
    fn from(i: api::Identity) -> Self {
        Self {
            id: i.id,
            name: i.name,
            external_id: i.external_id,
            tags: i.tags,
            galleries: i.galleries,
            faces: i.faces,
            metadata: i.metadata,
            updated: i.updated,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct IdentityList {
    /// How many match in all.
    pub total: u64,
    pub identities: Vec<IdentityOut>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StoredFaceOut {
    pub face_id: String,
    /// image or video.
    pub source: String,
    pub source_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<Pose>,
    pub quality: f32,
    /// Set when prototype refresh found the face unlike the identity's others.
    pub outlier: bool,
    pub created: String,
}

impl From<&api::Face> for StoredFaceOut {
    fn from(f: &api::Face) -> Self {
        Self {
            face_id: f.id.clone(),
            source: f.source.kind.clone(),
            source_name: f.source.name.clone(),
            pose: pose(f.pose),
            quality: round3(f.quality),
            outlier: f.outlier,
            created: f.created.clone(),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct IdentityDetail {
    pub identity: IdentityOut,
    pub faces: Vec<StoredFaceOut>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EnrollOut {
    pub identity_id: String,
    pub face_id: String,
    pub faces: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<Pose>,
    pub quality: f32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GalleryOut {
    pub name: String,
    pub id: String,
    pub members: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub threshold: f32,
    /// Lower bound for a "possible" match.
    pub possible: f32,
    pub calibrated: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GalleryList {
    pub galleries: Vec<GalleryOut>,
}

impl From<api::Gallery> for GalleryOut {
    fn from(g: api::Gallery) -> Self {
        Self {
            name: g.name,
            id: g.id,
            members: g.members,
            description: g.description,
            threshold: round3(g.thresholds.threshold),
            possible: round3(g.thresholds.possible),
            calibrated: g.thresholds.calibrated,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReviewOut {
    pub review_id: String,
    pub face_id: String,
    pub identity_id: String,
    pub decision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
    /// The face's identity after the review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_identity_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelOut {
    pub id: String,
    /// detector or recognizer.
    pub role: String,
    pub name: String,
    pub version: String,
    pub license: String,
    pub source: String,
    pub active: bool,
    /// Whether the model files are on disk.
    pub present: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelList {
    pub models: Vec<ModelOut>,
    /// The loaded detector and recognizer, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loaded: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
