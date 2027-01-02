//! Shared daemon state and the image pipeline: loading images, detecting
//! and embedding faces, ranking identities, enrolling.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use image::RgbImage;
use openbr_api as api;
use openbr_core::align::align;
use openbr_core::detect::Face;
use openbr_core::embedding::Embedding;
use openbr_core::engine::Engine;
use openbr_core::recognize::{CandidateSet, Ranked, Thresholds, quality, rank, sharpness};
use openbr_core::store::{AuditRecord, IdentityRef, NewFace, Store};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::config::Config;
use crate::ctx::Ctx;
use crate::engines::Engines;
use crate::error::{ApiError, ApiResult};

/// Everything handlers share. Cheap to clone.
#[derive(Clone)]
pub struct AppState(pub Arc<Inner>);

/// The shared parts.
pub struct Inner {
    /// The store.
    pub store: Arc<Store>,
    /// The engine.
    pub engines: Arc<Engines>,
    /// Settings.
    pub cfg: Arc<Config>,
    /// Start time.
    pub started: Instant,
    /// Cancel flags of running jobs.
    pub cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Limits concurrent video jobs.
    pub video_slots: Arc<Semaphore>,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

/// A decoded image and what it came from.
pub struct LoadedImage {
    /// Pixels.
    pub image: RgbImage,
    /// The encoded bytes.
    pub bytes: Vec<u8>,
    /// Their MIME type.
    pub mime: &'static str,
    /// Name to record as the source.
    pub name: String,
}

/// One detected, aligned and embedded face.
#[derive(Clone)]
pub struct Analyzed {
    /// Detector output.
    pub face: Face,
    /// The same, in API form with the head pose.
    pub det: api::DetectedFace,
    /// The embedding.
    pub embedding: Embedding,
    /// Quality.
    pub quality: f32,
    /// Aligned crop.
    pub crop: RgbImage,
}

/// Encodes an image as PNG.
pub fn png(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png);
    out
}

/// Encodes an image as JPEG at quality 85.
pub fn jpeg(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
    let _ = img.write_with_encoder(enc);
    out
}

fn mime_of(bytes: &[u8]) -> &'static str {
    match image::guess_format(bytes) {
        Ok(f) => f.to_mime_type(),
        Err(_) => "application/octet-stream",
    }
}

/// Detects every face, then aligns, embeds and scores each one.
pub fn analyze(engine: &dyn Engine, img: &RgbImage) -> openbr_core::Result<Vec<Analyzed>> {
    let mut out = Vec::new();
    for face in engine.detect(img)? {
        let crop = align(img, &face)?;
        let embedding = engine.embed_aligned(&crop)?;
        let det = api::DetectedFace::from(&face);
        let pose = det.pose.map(|p| openbr_core::pose::HeadPose {
            yaw: p.yaw,
            pitch: p.pitch,
            roll: p.roll,
        });
        let q = quality(&face, pose, sharpness(&crop));
        out.push(Analyzed {
            face,
            det,
            embedding,
            quality: q,
            crop,
        });
    }
    Ok(out)
}

/// API candidates from ranked identities.
pub fn to_candidates(ranked: Vec<Ranked<IdentityRef>>) -> Vec<api::Candidate> {
    ranked
        .into_iter()
        .map(|r| api::Candidate {
            identity_id: r.key.id,
            name: r.key.name,
            external_id: r.key.external_id,
            score: r.score,
            confidence: r.confidence,
            decision: r.decision,
        })
        .collect()
}

/// The decision of the best candidate, `no_match` without any.
pub fn best_decision(c: &[api::Candidate]) -> api::Decision {
    c.first().map_or(api::Decision::NoMatch, |c| c.decision)
}

/// What a search runs against.
pub struct SearchScope {
    /// Recognizer id.
    pub model: String,
    /// Thresholds.
    pub thresholds: Thresholds,
    /// Identities and their vectors.
    pub candidates: Vec<CandidateSet<IdentityRef>>,
}

impl AppState {
    /// The engine, or 503.
    pub fn engine(&self) -> ApiResult<Arc<dyn Engine>> {
        self.engines.get().map_err(ApiError::from)
    }

    /// The default thresholds of the loaded engine (0.5 without one).
    pub fn default_thresholds(&self) -> Thresholds {
        let t = self.engines.status().0.map_or(0.5, |i| i.match_threshold);
        Thresholds::from_threshold(t)
    }

    /// The active recognizer id.
    pub fn recognizer(&self) -> String {
        self.engines
            .status()
            .0
            .map(|i| i.recognizer)
            .or_else(|| self.store.active_model("recognizer").ok().flatten())
            .unwrap_or_default()
    }

    /// Candidates and thresholds for a gallery (or every identity).
    pub fn scope(&self, gallery: Option<&str>) -> ApiResult<SearchScope> {
        let model = self.recognizer();
        let thresholds = self
            .store
            .thresholds(gallery, &model, &self.default_thresholds())?;
        let candidates = self.store.candidates(&model, gallery)?;
        Ok(SearchScope {
            model,
            thresholds,
            candidates,
        })
    }

    /// Writes an audit record; failures are logged, not returned.
    pub fn audit(&self, ctx: &Ctx, action: &str, target: &str, source: &str, detail: Value) {
        let rec = AuditRecord {
            client: ctx.client.clone(),
            operator: ctx.operator.clone(),
            uid: ctx.peer.uid,
            pid: ctx.peer.pid,
            action: action.to_string(),
            target: target.to_string(),
            source: source.to_string(),
            detail,
        };
        if let Err(e) = self.store.audit(&rec) {
            tracing::error!(error = %e, action, "audit write failed");
        }
        tracing::info!(action, target, source, client = %ctx.client, uid = ?ctx.peer.uid, "audit");
    }

    /// Checks a path against `allowed_paths` and returns it resolved.
    pub fn check_path(&self, p: &str) -> ApiResult<PathBuf> {
        let path = Path::new(p);
        if !path.is_absolute() {
            return Err(ApiError::bad_request(format!(
                "{p}: paths must be absolute"
            )));
        }
        let real = path
            .canonicalize()
            .map_err(|e| ApiError::bad_request(format!("{p}: {e}")))?;
        if !self.cfg.allowed_paths.is_empty()
            && !self.cfg.allowed_paths.iter().any(|a| real.starts_with(a))
        {
            return Err(ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                "forbidden",
                format!("{p} is outside the allowed paths"),
            ));
        }
        Ok(real)
    }

    /// Reads and decodes an image input.
    pub async fn load_image(
        &self,
        input: &api::ImageInput,
        name: Option<&str>,
    ) -> ApiResult<LoadedImage> {
        let (bytes, default_name) = match input {
            api::ImageInput::Base64(s) => {
                use base64::Engine as _;
                let b = base64::engine::general_purpose::STANDARD
                    .decode(s.trim())
                    .map_err(|_| ApiError::bad_request("image is not valid base64"))?;
                (b, "upload".to_string())
            }
            api::ImageInput::Path(p) => {
                let real = self.check_path(p)?;
                let max = self.cfg.max_body_bytes() as u64;
                let meta = tokio::fs::metadata(&real)
                    .await
                    .map_err(|e| ApiError::bad_request(format!("{p}: {e}")))?;
                if !meta.is_file() || meta.len() > max {
                    return Err(ApiError::bad_request(format!(
                        "{p}: not a file or larger than {max} bytes"
                    )));
                }
                let b = tokio::fs::read(&real)
                    .await
                    .map_err(|e| ApiError::bad_request(format!("{p}: {e}")))?;
                (b, p.clone())
            }
        };
        let max_pixels = self.cfg.max_image_pixels;
        let (image, bytes) = tokio::task::spawn_blocking(move || {
            openbr_core::image::decode(&bytes, max_pixels).map(|img| (img, bytes))
        })
        .await??;
        Ok(LoadedImage {
            image,
            mime: mime_of(&bytes),
            bytes,
            name: name
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .unwrap_or(default_name),
        })
    }

    /// Runs [`analyze`] on a worker thread.
    pub async fn analyze(&self, img: RgbImage) -> ApiResult<(RgbImage, Vec<Analyzed>)> {
        let engine = self.engine()?;
        Ok(
            tokio::task::spawn_blocking(move || analyze(engine.as_ref(), &img).map(|a| (img, a)))
                .await??,
        )
    }

    /// Stores a face (and its source, when sources are kept).
    #[allow(clippy::too_many_arguments)]
    pub fn store_face(
        &self,
        a: &Analyzed,
        identity: Option<&str>,
        kind: &str,
        name: &str,
        source: Option<(&str, &[u8])>,
        frame: Option<(u64, u64)>,
        track: Option<&str>,
    ) -> ApiResult<api::Face> {
        let source_id = match source {
            Some((mime, bytes)) if self.cfg.store_sources => {
                Some(self.store.put_source(mime, bytes)?)
            }
            _ => None,
        };
        let model = self.recognizer();
        let crop = png(&a.crop);
        Ok(self.store.insert_face(&NewFace {
            identity_id: identity,
            source_kind: kind,
            source_name: name,
            source_id: source_id.as_deref(),
            frame: frame.map(|f| f.0),
            timestamp_ms: frame.map(|f| f.1),
            detection: &a.det,
            quality: a.quality,
            crop_png: &crop,
            track,
            model: &model,
            embedding: &a.embedding,
        })?)
    }

    /// `POST /v1/recognize`.
    pub async fn recognize(
        &self,
        ctx: &Ctx,
        req: api::RecognizeRequest,
    ) -> ApiResult<api::RecognizeResponse> {
        if !(1..=100).contains(&req.k) {
            return Err(ApiError::bad_request("k must be 1 to 100"));
        }
        let loaded = self
            .load_image(&req.image, req.source_name.as_deref())
            .await?;
        let scope = self.scope(req.gallery.as_deref())?;
        let (img, faces) = self.analyze(loaded.image).await?;
        let mut results = Vec::with_capacity(faces.len());
        for a in &faces {
            let candidates = to_candidates(rank(
                &a.embedding,
                &scope.candidates,
                req.k,
                &scope.thresholds,
            ));
            let face_id = if req.store {
                let f = self.store_face(
                    a,
                    None,
                    "image",
                    &loaded.name,
                    Some((loaded.mime, &loaded.bytes)),
                    None,
                    None,
                )?;
                Some(f.id)
            } else {
                None
            };
            results.push(api::FaceResult {
                face_id,
                face: a.det,
                quality: a.quality,
                decision: best_decision(&candidates),
                candidates,
            });
        }
        let summary: Vec<Value> = results
            .iter()
            .map(|r| {
                json!({
                    "face_id": r.face_id,
                    "decision": r.decision,
                    "top": r.candidates.first().map(|c| json!({"identity_id": c.identity_id, "score": c.score})),
                })
            })
            .collect();
        self.audit(
            ctx,
            "recognize",
            req.gallery.as_deref().unwrap_or(""),
            &loaded.name,
            json!({"model": scope.model, "faces": summary}),
        );
        Ok(api::RecognizeResponse {
            schema_version: api::SCHEMA_VERSION.into(),
            width: img.width(),
            height: img.height(),
            gallery: req.gallery,
            model: scope.model,
            thresholds: scope.thresholds.to_api(),
            faces: results,
        })
    }

    /// `POST /v1/identities/{id}/enroll`.
    pub async fn enroll(
        &self,
        ctx: &Ctx,
        identity: &str,
        req: api::EnrollRequest,
    ) -> ApiResult<api::EnrollResponse> {
        self.store.identity(identity)?;
        let loaded = self
            .load_image(&req.image, req.source_name.as_deref())
            .await?;
        let (_, faces) = self.analyze(loaded.image).await?;
        let a = faces
            .iter()
            .max_by(|x, y| x.face.bbox.area().total_cmp(&y.face.bbox.area()))
            .ok_or_else(ApiError::no_face)?;
        let mut warnings = Vec::new();
        if let Some(p) = a.det.pose
            && (p.yaw.abs() > self.cfg.max_enroll_yaw || p.pitch.abs() > self.cfg.max_enroll_pitch)
        {
            let msg = format!(
                "face is turned (yaw {:.0}, pitch {:.0} degrees; limits {:.0} and {:.0})",
                p.yaw, p.pitch, self.cfg.max_enroll_yaw, self.cfg.max_enroll_pitch
            );
            if self.cfg.enroll_pose_policy == "reject" && !req.allow_turned {
                return Err(ApiError::new(
                    axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                    "pose_rejected",
                    format!("{msg}; use a frontal photo or set allow_turned"),
                ));
            }
            warnings.push(msg);
        }
        if faces.len() > 1 {
            warnings.push(format!("{} faces found; enrolled the largest", faces.len()));
        }
        let face = self.store_face(
            a,
            Some(identity),
            "image",
            &loaded.name,
            Some((loaded.mime, &loaded.bytes)),
            None,
            None,
        )?;
        self.audit(
            ctx,
            "identity.enroll",
            identity,
            &loaded.name,
            json!({"face_id": face.id, "quality": a.quality, "pose": a.det.pose, "warnings": warnings}),
        );
        Ok(api::EnrollResponse {
            identity: self.store.identity(identity)?,
            face,
            warnings,
        })
    }
}
