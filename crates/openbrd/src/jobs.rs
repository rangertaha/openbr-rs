//! Long-running jobs: video recognition, calibration, prototype refresh
//! and re-embedding. Each runs on a worker thread, records events and
//! progress in the store, and stops when its cancel flag is set.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use openbr_api as api;
use openbr_core::calibrate::{MIN_PAIRS, calibrate, prototype};
use openbr_core::engine::Engine;
use openbr_core::recognize::rank;
use openbr_core::store::labelled_scores;
use openbr_core::track::{Detection, Track, Tracker, TrackerParams};
use openbr_core::video::{FrameReader, VideoOptions, VideoSource};
use serde_json::{Value, json};

use crate::ctx::Ctx;
use crate::error::{ApiError, ApiResult};
use crate::state::{Analyzed, AppState, SearchScope, analyze, best_decision, jpeg, to_candidates};

/// Default false match rate for calibration.
pub const DEFAULT_FMR: f32 = 0.001;

impl AppState {
    fn register(&self, job: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.cancels
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(job.to_string(), flag.clone());
        flag
    }

    fn unregister(&self, job: &str) {
        self.cancels
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(job);
    }

    /// Sets a job's cancel flag; queued or running jobs stop soon after.
    pub fn cancel(&self, job: &str) -> ApiResult<api::Job> {
        let j = self.store.job(job)?;
        if let Some(f) = self
            .cancels
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(job)
        {
            f.store(true, Ordering::Relaxed);
        }
        Ok(j)
    }

    fn event(&self, job: &str, ev: &impl serde::Serialize) {
        let v = serde_json::to_value(ev).unwrap_or(Value::Null);
        if let Err(e) = self.store.add_job_event(job, &v) {
            tracing::error!(job, error = %e, "cannot record job event");
        }
    }

    fn finish(&self, job: &str, outcome: Result<Value, String>, cancelled: bool) {
        let r = match (&outcome, cancelled) {
            (Ok(v), true) => self.store.update_job(
                job,
                Some(api::JobState::Cancelled),
                None,
                Some("cancelled"),
                Some(v),
                None,
            ),
            (Ok(v), false) => self.store.update_job(
                job,
                Some(api::JobState::Succeeded),
                Some(1.0),
                Some("done"),
                Some(v),
                None,
            ),
            (Err(e), _) => self.store.update_job(
                job,
                Some(api::JobState::Failed),
                None,
                Some("failed"),
                None,
                Some(e),
            ),
        };
        if let Err(e) = r {
            tracing::error!(job, error = %e, "cannot update job");
        }
        match outcome {
            Ok(_) => tracing::info!(job, cancelled, "job finished"),
            Err(e) => tracing::warn!(job, error = %e, "job failed"),
        }
    }

    /// Starts a job running `work` on a worker thread. `work` gets the
    /// cancel flag and returns the result or an error message.
    fn spawn_job<F>(
        &self,
        job: &api::Job,
        permit: Option<Arc<tokio::sync::Semaphore>>,
        cleanup: Option<std::path::PathBuf>,
        work: F,
    ) where
        F: FnOnce(AppState, String, Arc<AtomicBool>) -> Result<Value, String> + Send + 'static,
    {
        let flag = self.register(&job.id);
        let state = self.clone();
        let id = job.id.clone();
        tokio::spawn(async move {
            let _permit = match permit {
                Some(sem) => sem.acquire_owned().await.ok(),
                None => None,
            };
            let _ = state.store.update_job(
                &id,
                Some(api::JobState::Running),
                None,
                Some("running"),
                None,
                None,
            );
            let (s2, id2, f2) = (state.clone(), id.clone(), flag.clone());
            let outcome = tokio::task::spawn_blocking(move || work(s2, id2, f2))
                .await
                .unwrap_or_else(|e| Err(format!("worker failed: {e}")));
            state.finish(&id, outcome, flag.load(Ordering::Relaxed));
            state.unregister(&id);
            if let Some(p) = cleanup {
                let _ = std::fs::remove_file(p);
            }
        });
    }

    /// `POST /v1/recognize/video`.
    pub async fn start_video(&self, ctx: &Ctx, req: api::VideoRequest) -> ApiResult<api::Job> {
        if !(1..=100).contains(&req.k) {
            return Err(ApiError::bad_request("k must be 1 to 100"));
        }
        if !(0.1..=30.0).contains(&req.fps) {
            return Err(ApiError::bad_request("fps must be between 0.1 and 30"));
        }
        let engine = self.engine()?;
        if let Some(g) = &req.gallery {
            self.store
                .thresholds(Some(g), "", &self.default_thresholds())?;
        }
        let (src, name, temp) = match &req.video {
            api::VideoInput::Path(p) => {
                let real = self.check_path(p)?;
                (real.to_string_lossy().into_owned(), p.clone(), None)
            }
            api::VideoInput::Url(u) => (u.clone(), u.clone(), None),
            api::VideoInput::Base64(b) => {
                use base64::Engine as _;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b.trim())
                    .map_err(|_| ApiError::bad_request("video is not valid base64"))?;
                let dir = self.cfg.uploads_dir();
                tokio::fs::create_dir_all(&dir)
                    .await
                    .map_err(|e| ApiError::internal(format!("{}: {e}", dir.display())))?;
                let path = dir.join(openbr_core::util::new_id("upload"));
                tokio::fs::write(&path, &bytes)
                    .await
                    .map_err(|e| ApiError::internal(format!("{}: {e}", path.display())))?;
                let name = req
                    .source_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .unwrap_or("upload")
                    .to_string();
                (path.to_string_lossy().into_owned(), name, Some(path))
            }
        };
        let source = match VideoSource::parse(&src) {
            Ok(s) => s,
            Err(e) => {
                if let Some(t) = &temp {
                    let _ = std::fs::remove_file(t);
                }
                return Err(e.into());
            }
        };
        let params = json!({
            "source": name, "gallery": req.gallery, "k": req.k, "fps": req.fps,
            "max_frames": req.max_frames, "store": req.store,
        });
        let job = self
            .store
            .create_job("recognize_video", &params, &ctx.client)?;
        self.audit(ctx, "recognize_video", &job.id, &name, params.clone());
        let opts = VideoOptions {
            fps: req.fps,
            max_frames: req.max_frames,
            ffmpeg: self.cfg.ffmpeg.clone(),
            ffprobe: self.cfg.ffprobe.clone(),
            ..Default::default()
        };
        let ctx2 = ctx.clone();
        self.spawn_job(
            &job,
            Some(self.video_slots.clone()),
            temp,
            move |state, id, cancel| {
                let out = run_video(
                    &state,
                    &id,
                    engine.as_ref(),
                    &source,
                    &name,
                    &req,
                    &opts,
                    &cancel,
                );
                let detail = match &out {
                    Ok(v) => v.clone(),
                    Err(e) => json!({"error": e}),
                };
                state.audit(&ctx2, "recognize_video.finish", &id, &name, detail);
                out
            },
        );
        Ok(self.store.job(&job.id)?)
    }

    /// `POST /v1/jobs`.
    pub async fn start_job(&self, ctx: &Ctx, req: api::JobRequest) -> ApiResult<api::Job> {
        let params = serde_json::to_value(&req).unwrap_or(Value::Null);
        let (kind, job) = match req {
            api::JobRequest::Calibrate {
                gallery,
                target_fmr,
            } => {
                let fmr = target_fmr.unwrap_or(DEFAULT_FMR);
                if !(1e-6..=0.5).contains(&fmr) {
                    return Err(ApiError::bad_request(
                        "target_fmr must be between 1e-6 and 0.5",
                    ));
                }
                self.store
                    .thresholds(Some(&gallery), "", &self.default_thresholds())?;
                let job = self.store.create_job("calibrate", &params, &ctx.client)?;
                self.spawn_job(&job, None, None, move |state, _id, _c| {
                    run_calibrate(&state, &gallery, fmr)
                });
                ("calibrate", job)
            }
            api::JobRequest::RefreshPrototypes { gallery } => {
                if let Some(g) = &gallery {
                    self.store
                        .thresholds(Some(g), "", &self.default_thresholds())?;
                }
                let job = self
                    .store
                    .create_job("refresh_prototypes", &params, &ctx.client)?;
                self.spawn_job(&job, None, None, move |state, id, c| {
                    run_refresh(&state, &id, gallery.as_deref(), &c)
                });
                ("refresh_prototypes", job)
            }
            api::JobRequest::Reembed {} => {
                let engine = self.engine()?;
                let job = self.store.create_job("reembed", &params, &ctx.client)?;
                self.spawn_job(&job, None, None, move |state, id, c| {
                    run_reembed(&state, &id, engine.as_ref(), &c)
                });
                ("reembed", job)
            }
        };
        self.audit(ctx, &format!("job.{kind}"), &job.id, "", params);
        Ok(self.store.job(&job.id)?)
    }
}

fn from_detection(d: &Detection) -> Analyzed {
    Analyzed {
        face: d.face,
        det: api::DetectedFace::from(&d.face),
        embedding: d.embedding.clone(),
        quality: d.quality,
        crop: d.crop.clone(),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_video(
    state: &AppState,
    job: &str,
    engine: &dyn Engine,
    source: &VideoSource,
    name: &str,
    req: &api::VideoRequest,
    opts: &VideoOptions,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let fail = |e: String| {
        state.event(job, &api::VideoEvent::Error { error: e.clone() });
        e
    };
    let mut reader = FrameReader::open(source, opts).map_err(|e| fail(e.to_string()))?;
    let (width, height) = reader.size();
    state.event(
        job,
        &api::VideoEvent::Started {
            width,
            height,
            fps: req.fps,
        },
    );
    let mut scope = state
        .scope(req.gallery.as_deref())
        .map_err(|e| fail(e.message))?;
    let mut tracker = Tracker::new(TrackerParams {
        min_similarity: scope.thresholds.threshold.max(0.3),
        max_gap: (req.fps * 2.0).ceil().max(2.0) as u64,
        ..Default::default()
    });
    let keep_frames = req.store && state.cfg.store_sources;
    let mut best_frames: HashMap<u64, Vec<u8>> = HashMap::new();
    let mut frames = 0u64;
    let (tracks, matched) = (std::cell::Cell::new(0u64), std::cell::Cell::new(0u64));
    let progress_every = (req.fps.ceil() as u64 * 2).max(1);
    let finalize = |t: Track, scope: &SearchScope, frames_kept: &mut HashMap<u64, Vec<u8>>| {
        let candidates = to_candidates(rank(
            &t.embedding(),
            &scope.candidates,
            req.k,
            &scope.thresholds,
        ));
        let decision = best_decision(&candidates);
        let a = from_detection(&t.best);
        let jpeg_bytes = frames_kept.remove(&t.id);
        let face_id = if req.store {
            let src = jpeg_bytes.as_deref().map(|b| ("image/jpeg", b));
            let track = format!("{job}/{}", t.id);
            match state.store_face(
                &a,
                None,
                "video",
                name,
                src,
                Some((t.best_frame, t.best_ms)),
                Some(&track),
            ) {
                Ok(f) => Some(f.id),
                Err(e) => {
                    tracing::warn!(job, error = %e.message, "cannot store track face");
                    None
                }
            }
        } else {
            None
        };
        tracks.set(tracks.get() + 1);
        if decision == api::Decision::Match {
            matched.set(matched.get() + 1);
        }
        state.event(
            job,
            &api::VideoEvent::Track(api::TrackResult {
                track: t.id,
                face_id,
                first_ms: t.first_ms,
                last_ms: t.last_ms,
                detections: t.detections,
                face: a.det,
                quality: a.quality,
                best_ms: t.best_ms,
                decision,
                candidates,
            }),
        );
    };
    let mut cancelled = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let frame = match reader.next_frame() {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => return Err(fail(e.to_string())),
        };
        frames += 1;
        if frames.is_multiple_of(500)
            && let Ok(s) = state.scope(req.gallery.as_deref())
        {
            scope = s;
        }
        let analyzed = analyze(engine, &frame.image).map_err(|e| fail(e.to_string()))?;
        let dets: Vec<Detection> = analyzed
            .into_iter()
            .map(|a| Detection {
                face: a.face,
                embedding: a.embedding,
                quality: a.quality,
                crop: a.crop,
            })
            .collect();
        let update = tracker.update(frame.index, frame.ms, dets);
        if keep_frames {
            let mut encoded: Option<Vec<u8>> = None;
            for t in tracker.active() {
                if t.best_frame == frame.index {
                    let bytes = encoded.get_or_insert_with(|| jpeg(&frame.image)).clone();
                    best_frames.insert(t.id, bytes);
                }
            }
        }
        for id in &update.started {
            if let Some(t) = tracker.get(*id) {
                let candidates = to_candidates(rank(
                    &t.best.embedding,
                    &scope.candidates,
                    req.k,
                    &scope.thresholds,
                ));
                state.event(
                    job,
                    &api::VideoEvent::TrackStarted {
                        track: *id,
                        ms: frame.ms,
                        face: api::DetectedFace::from(&t.best.face),
                        decision: best_decision(&candidates),
                        candidates,
                    },
                );
            }
        }
        for t in update.ended {
            finalize(t, &scope, &mut best_frames);
        }
        if frames.is_multiple_of(progress_every) {
            let active = tracker.active().len() as u64;
            state.event(
                job,
                &api::VideoEvent::Progress {
                    frames,
                    ms: frame.ms,
                    active_tracks: active,
                },
            );
            let msg = format!(
                "{frames} frames, {:.1} s, {} tracks",
                frame.ms as f64 / 1000.0,
                tracks.get()
            );
            let _ = state
                .store
                .update_job(job, None, None, Some(&msg), None, None);
        }
    }
    for t in tracker.finish() {
        finalize(t, &scope, &mut best_frames);
    }
    let (tracks, matched) = (tracks.get(), matched.get());
    state.event(
        job,
        &api::VideoEvent::Done {
            frames,
            tracks,
            cancelled,
        },
    );
    Ok(json!({"frames": frames, "tracks": tracks, "matched": matched, "cancelled": cancelled}))
}

fn run_calibrate(state: &AppState, gallery: &str, fmr: f32) -> Result<Value, String> {
    let model = state.recognizer();
    let by_id = state
        .store
        .identity_embeddings(&model, Some(gallery))
        .map_err(|e| e.to_string())?;
    let rej = state
        .store
        .rejections(&model, Some(gallery))
        .map_err(|e| e.to_string())?;
    let (g, i) = labelled_scores(&by_id, &rej, 200_000);
    let cal = calibrate(&g, &i, fmr).ok_or_else(|| {
        format!(
            "not enough labelled data: {} genuine and {} impostor scores, need {MIN_PAIRS} of each \
             (enroll several faces for each of several identities, or review matches)",
            g.len(),
            i.len()
        )
    })?;
    state
        .store
        .set_calibration(gallery, &model, &cal)
        .map_err(|e| e.to_string())?;
    serde_json::to_value(&cal).map_err(|e| e.to_string())
}

fn run_refresh(
    state: &AppState,
    job: &str,
    gallery: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let model = state.recognizer();
    let by_id = state
        .store
        .identity_embeddings(&model, gallery)
        .map_err(|e| e.to_string())?;
    let total = by_id.len().max(1);
    let (mut done, mut outliers) = (0usize, 0usize);
    for (iid, faces) in &by_id {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let embs: Vec<_> = faces.iter().map(|(_, e)| e.clone()).collect();
        if let Some(p) = prototype(&embs, 0.3) {
            let ids: Vec<String> = p.outliers.iter().map(|i| faces[*i].0.clone()).collect();
            outliers += ids.len();
            state
                .store
                .set_prototype(iid, &model, &p.vector, embs.len() - ids.len(), &ids)
                .map_err(|e| e.to_string())?;
        }
        done += 1;
        let _ = state.store.update_job(
            job,
            None,
            Some(done as f32 / total as f32),
            None,
            None,
            None,
        );
    }
    Ok(json!({"model": model, "identities": done, "outlier_faces": outliers}))
}

fn run_reembed(
    state: &AppState,
    job: &str,
    engine: &dyn Engine,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let model = engine.info().recognizer;
    let ids = state
        .store
        .faces_without_embedding(&model)
        .map_err(|e| e.to_string())?;
    let total = ids.len().max(1);
    let (mut done, mut failed) = (0usize, 0usize);
    for (n, id) in ids.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let ok = state
            .store
            .face_crop(id)
            .and_then(|png| openbr_core::image::decode(&png, 1 << 20))
            .and_then(|crop| engine.embed_aligned(&crop))
            .and_then(|e| state.store.set_embedding(id, &model, &e));
        match ok {
            Ok(()) => done += 1,
            Err(e) => {
                failed += 1;
                tracing::warn!(face = %id, error = %e, "re-embed failed");
            }
        }
        if n % 20 == 0 || n + 1 == ids.len() {
            let msg = format!("{} of {} faces", n + 1, ids.len());
            let _ = state.store.update_job(
                job,
                None,
                Some((n + 1) as f32 / total as f32),
                Some(&msg),
                None,
                None,
            );
        }
    }
    Ok(json!({"model": model, "embedded": done, "failed": failed}))
}
