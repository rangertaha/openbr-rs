//! The `/v1` routes.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Body as HttpBody;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use openbr_api as api;
use openbr_core::recognize::{Thresholds, rank};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ctx::{Body, Ctx};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// Builds the router.
pub fn router(state: AppState) -> Router {
    let limit = state.cfg.max_body_bytes();
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/openapi.json", get(openapi))
        .route("/v1/models", get(models))
        .route("/v1/models/reload", post(reload_models))
        .route("/v1/models/{id}/activate", post(activate_model))
        .route("/v1/detect", post(detect))
        .route("/v1/compare", post(compare))
        .route("/v1/recognize", post(recognize))
        .route("/v1/recognize/video", post(recognize_video))
        .route("/v1/identities", get(list_identities).post(create_identity))
        .route(
            "/v1/identities/{id}",
            get(get_identity)
                .patch(update_identity)
                .delete(delete_identity),
        )
        .route("/v1/identities/{id}/merge", post(merge_identities))
        .route("/v1/identities/{id}/enroll", post(enroll))
        .route("/v1/identities/{id}/faces", post(attach_faces))
        .route(
            "/v1/identities/{id}/faces/{face}",
            axum::routing::delete(detach_face),
        )
        .route("/v1/faces", get(list_faces))
        .route("/v1/faces/{id}", get(get_face).delete(delete_face))
        .route("/v1/faces/{id}/crop", get(face_crop))
        .route("/v1/faces/{id}/source", get(face_source))
        .route("/v1/faces/{id}/candidates", get(face_candidates))
        .route("/v1/faces/{id}/review", post(review))
        .route("/v1/galleries", get(list_galleries).post(create_gallery))
        .route(
            "/v1/galleries/{id}",
            get(get_gallery)
                .patch(update_gallery)
                .delete(delete_gallery),
        )
        .route("/v1/galleries/{id}/members", post(add_members))
        .route(
            "/v1/galleries/{id}/members/{identity}",
            axum::routing::delete(remove_member),
        )
        .route("/v1/jobs", get(list_jobs).post(start_job))
        .route("/v1/jobs/{id}", get(get_job))
        .route("/v1/jobs/{id}/cancel", post(cancel_job))
        .route("/v1/jobs/{id}/events", get(job_events))
        .route("/v1/audit", get(audit))
        .fallback(|| async { ApiError::not_found("no such route; see /v1/openapi.json") })
        .layer(DefaultBodyLimit::max(limit))
        .with_state(state)
}

async fn health(State(s): State<AppState>) -> ApiResult<Json<api::Health>> {
    let (engine, engine_error) = s.engines.status();
    Ok(Json(api::Health {
        schema_version: api::SCHEMA_VERSION.into(),
        status: if engine.is_some() { "ok" } else { "degraded" }.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        engine,
        engine_error,
        counts: s.store.counts()?,
        uptime_secs: s.started.elapsed().as_secs(),
    }))
}

async fn openapi() -> Response {
    ([(header::CONTENT_TYPE, "application/json")], crate::OPENAPI).into_response()
}

fn models_response(s: &AppState) -> ApiResult<api::Models> {
    let dir = s.engines.models_dir().to_path_buf();
    let (engine, engine_error) = s.engines.status();
    let models = s.store.models(&|f| f.is_empty() || dir.join(f).is_file())?;
    Ok(api::Models {
        dir: dir.display().to_string(),
        engine,
        engine_error,
        models,
    })
}

async fn models(State(s): State<AppState>) -> ApiResult<Json<api::Models>> {
    models_response(&s).map(Json)
}

/// Loads the active detector and recognizer.
pub fn load_active(s: &AppState) -> openbr_core::Result<openbr_core::engine::EngineInfo> {
    let det = s.store.active_model("detector")?.unwrap_or_default();
    let rec = s.store.active_model("recognizer")?.unwrap_or_default();
    s.engines.reload(&det, &rec)
}

async fn reload_models(State(s): State<AppState>, ctx: Ctx) -> ApiResult<Json<api::Models>> {
    let s2 = s.clone();
    let r = tokio::task::spawn_blocking(move || load_active(&s2)).await?;
    s.audit(&ctx, "model.reload", "", "", json!({"ok": r.is_ok()}));
    r?;
    models_response(&s).map(Json)
}

async fn activate_model(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
) -> ApiResult<Json<Option<api::Job>>> {
    let previous_rec = s.store.active_model("recognizer")?;
    let previous_det = s.store.active_model("detector")?;
    let role = s.store.activate_model(&id)?;
    let s2 = s.clone();
    let loaded = tokio::task::spawn_blocking(move || load_active(&s2)).await?;
    if let Err(e) = loaded {
        for prev in [previous_det, previous_rec].into_iter().flatten() {
            let _ = s.store.activate_model(&prev);
        }
        return Err(e.into());
    }
    s.audit(&ctx, "model.activate", &id, "", json!({"role": role}));
    if role == "recognizer" {
        let job = s.start_job(&ctx, api::JobRequest::Reembed {}).await?;
        return Ok(Json(Some(job)));
    }
    Ok(Json(None))
}

async fn detect(
    State(s): State<AppState>,
    ctx: Ctx,
    Body(req): Body<api::DetectRequest>,
) -> ApiResult<Json<api::DetectResponse>> {
    let loaded = s.load_image(&req.image, None).await?;
    let engine = s.engine()?;
    let (w, h) = loaded.image.dimensions();
    let img = loaded.image;
    let faces = tokio::task::spawn_blocking(move || engine.detect(&img)).await??;
    let faces: Vec<api::DetectedFace> = faces.iter().map(api::DetectedFace::from).collect();
    s.audit(
        &ctx,
        "detect",
        "",
        &loaded.name,
        json!({"faces": faces.len()}),
    );
    Ok(Json(api::DetectResponse {
        schema_version: api::SCHEMA_VERSION.into(),
        width: w,
        height: h,
        faces,
    }))
}

async fn compare(
    State(s): State<AppState>,
    ctx: Ctx,
    Body(req): Body<api::CompareRequest>,
) -> ApiResult<Json<api::CompareResponse>> {
    let a = s.load_image(&req.a, None).await?;
    let b = s.load_image(&req.b, None).await?;
    let largest = |v: Vec<crate::state::Analyzed>| {
        v.into_iter()
            .max_by(|x, y| x.face.bbox.area().total_cmp(&y.face.bbox.area()))
            .ok_or_else(ApiError::no_face)
    };
    let (_, fa) = s.analyze(a.image).await?;
    let (_, fb) = s.analyze(b.image).await?;
    let (fa, fb) = (largest(fa)?, largest(fb)?);
    let t: Thresholds = s.default_thresholds();
    let score = fa.embedding.cosine(&fb.embedding);
    s.audit(
        &ctx,
        "compare",
        "",
        &format!("{} | {}", a.name, b.name),
        json!({"score": score}),
    );
    Ok(Json(api::CompareResponse {
        schema_version: api::SCHEMA_VERSION.into(),
        score,
        confidence: t.confidence(score),
        decision: t.decide(score),
        face_a: fa.det,
        face_b: fb.det,
    }))
}

async fn recognize(
    State(s): State<AppState>,
    ctx: Ctx,
    Body(req): Body<api::RecognizeRequest>,
) -> ApiResult<Json<api::RecognizeResponse>> {
    s.recognize(&ctx, req).await.map(Json)
}

async fn recognize_video(
    State(s): State<AppState>,
    ctx: Ctx,
    Body(req): Body<api::VideoRequest>,
) -> ApiResult<(StatusCode, Json<api::Job>)> {
    s.start_video(&ctx, req)
        .await
        .map(|j| (StatusCode::ACCEPTED, Json(j)))
}

#[derive(Deserialize)]
struct ListQuery {
    q: Option<String>,
    gallery: Option<String>,
    identity: Option<String>,
    #[serde(default)]
    unassigned: bool,
    limit: Option<u64>,
    offset: Option<u64>,
}

async fn list_identities(
    State(s): State<AppState>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<api::Page<api::Identity>>> {
    Ok(Json(s.store.identities(
        q.q.as_deref(),
        q.gallery.as_deref(),
        q.limit,
        q.offset,
    )?))
}

async fn create_identity(
    State(s): State<AppState>,
    ctx: Ctx,
    Body(req): Body<api::NewIdentity>,
) -> ApiResult<(StatusCode, Json<api::Identity>)> {
    let i = s.store.create_identity(&req)?;
    s.audit(
        &ctx,
        "identity.create",
        &i.id,
        "",
        json!({"name": i.name, "external_id": i.external_id, "galleries": i.galleries}),
    );
    Ok((StatusCode::CREATED, Json(i)))
}

async fn get_identity(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<api::Identity>> {
    Ok(Json(s.store.identity(&id)?))
}

async fn update_identity(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
    Body(p): Body<api::IdentityPatch>,
) -> ApiResult<Json<api::Identity>> {
    let i = s.store.update_identity(&id, &p)?;
    s.audit(
        &ctx,
        "identity.update",
        &id,
        "",
        serde_json::to_value(&p).unwrap_or(Value::Null),
    );
    Ok(Json(i))
}

async fn delete_identity(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
) -> ApiResult<Json<api::Identity>> {
    let i = s.store.delete_identity(&id)?;
    s.audit(
        &ctx,
        "identity.delete",
        &id,
        "",
        json!({"name": i.name, "faces": i.faces}),
    );
    Ok(Json(i))
}

async fn merge_identities(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
    Body(req): Body<api::MergeRequest>,
) -> ApiResult<Json<api::Identity>> {
    let i = s.store.merge_identities(&id, &req.from)?;
    s.audit(&ctx, "identity.merge", &id, "", json!({"from": req.from}));
    Ok(Json(i))
}

async fn enroll(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
    Body(req): Body<api::EnrollRequest>,
) -> ApiResult<(StatusCode, Json<api::EnrollResponse>)> {
    s.enroll(&ctx, &id, req)
        .await
        .map(|r| (StatusCode::CREATED, Json(r)))
}

async fn attach_faces(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
    Body(req): Body<api::AttachFaces>,
) -> ApiResult<Json<api::Identity>> {
    s.store.set_face_identity(&req.face_ids, Some(&id))?;
    s.audit(
        &ctx,
        "identity.attach",
        &id,
        "",
        json!({"face_ids": req.face_ids}),
    );
    Ok(Json(s.store.identity(&id)?))
}

async fn detach_face(
    State(s): State<AppState>,
    ctx: Ctx,
    Path((id, face)): Path<(String, String)>,
) -> ApiResult<Json<api::Identity>> {
    s.store.detach_face(&id, &face)?;
    s.audit(&ctx, "identity.detach", &id, "", json!({"face_id": face}));
    Ok(Json(s.store.identity(&id)?))
}

async fn list_faces(
    State(s): State<AppState>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<api::Page<api::Face>>> {
    Ok(Json(s.store.faces(
        q.identity.as_deref(),
        q.unassigned,
        q.limit,
        q.offset,
    )?))
}

async fn get_face(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<api::Face>> {
    Ok(Json(s.store.face(&id)?))
}

async fn delete_face(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
) -> ApiResult<Json<api::Face>> {
    let f = s.store.delete_face(&id)?;
    s.audit(
        &ctx,
        "face.delete",
        &id,
        &f.source.name,
        json!({"identity_id": f.identity_id}),
    );
    Ok(Json(f))
}

async fn face_crop(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Response> {
    let png = s.store.face_crop(&id)?;
    Ok(([(header::CONTENT_TYPE, "image/png".to_string())], png).into_response())
}

async fn face_source(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Response> {
    let (mime, data) = s.store.face_source(&id)?;
    Ok(([(header::CONTENT_TYPE, mime)], data).into_response())
}

#[derive(Deserialize)]
struct CandidatesQuery {
    gallery: Option<String>,
    k: Option<usize>,
}

async fn face_candidates(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
    Query(q): Query<CandidatesQuery>,
) -> ApiResult<Json<api::FaceCandidates>> {
    let k = q.k.unwrap_or(5);
    if !(1..=100).contains(&k) {
        return Err(ApiError::bad_request("k must be 1 to 100"));
    }
    let face = s.store.face(&id)?;
    let scope = s.scope(q.gallery.as_deref())?;
    let candidates = match s.store.embedding(&id, &scope.model)? {
        Some(e) => crate::state::to_candidates(rank(&e, &scope.candidates, k, &scope.thresholds)),
        None => Vec::new(),
    };
    s.audit(
        &ctx,
        "face.candidates",
        &id,
        &face.source.name,
        json!({
            "gallery": q.gallery,
            "top": candidates.first().map(|c| json!({"identity_id": c.identity_id, "score": c.score})),
        }),
    );
    Ok(Json(api::FaceCandidates {
        schema_version: api::SCHEMA_VERSION.into(),
        face_id: id,
        gallery: q.gallery,
        model: scope.model,
        thresholds: scope.thresholds.to_api(),
        decision: crate::state::best_decision(&candidates),
        candidates,
    }))
}

async fn review(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
    Body(req): Body<api::ReviewRequest>,
) -> ApiResult<Json<api::ReviewResponse>> {
    let model = s.recognizer();
    let score = match s.store.embedding(&id, &model)? {
        Some(e) => {
            let cands: Vec<_> = s
                .store
                .candidates(&model, None)?
                .into_iter()
                .filter(|c| c.key.id == req.identity_id)
                .collect();
            rank(&e, &cands, 1, &s.default_thresholds())
                .first()
                .map(|r| r.score)
        }
        None => None,
    };
    let review = s.store.add_review(
        &id,
        &req.identity_id,
        req.decision,
        score,
        &ctx.operator,
        &req.note,
    )?;
    s.audit(
        &ctx,
        "face.review",
        &id,
        "",
        json!({"identity_id": req.identity_id, "decision": req.decision, "score": score, "note": req.note}),
    );
    Ok(Json(api::ReviewResponse {
        review,
        face: s.store.face(&id)?,
    }))
}

async fn list_galleries(State(s): State<AppState>) -> ApiResult<Json<Vec<api::Gallery>>> {
    Ok(Json(
        s.store
            .galleries(&s.recognizer(), &s.default_thresholds())?,
    ))
}

async fn create_gallery(
    State(s): State<AppState>,
    ctx: Ctx,
    Body(req): Body<api::NewGallery>,
) -> ApiResult<(StatusCode, Json<api::Gallery>)> {
    let g = s
        .store
        .create_gallery(&req, &s.recognizer(), &s.default_thresholds())?;
    s.audit(&ctx, "gallery.create", &g.id, "", json!({"name": g.name}));
    Ok((StatusCode::CREATED, Json(g)))
}

async fn get_gallery(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<api::Gallery>> {
    Ok(Json(s.store.gallery(
        &id,
        &s.recognizer(),
        &s.default_thresholds(),
    )?))
}

async fn update_gallery(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
    Body(p): Body<api::GalleryPatch>,
) -> ApiResult<Json<api::Gallery>> {
    let g = s
        .store
        .update_gallery(&id, &p, &s.recognizer(), &s.default_thresholds())?;
    s.audit(
        &ctx,
        "gallery.update",
        &g.id,
        "",
        serde_json::to_value(&p).unwrap_or(Value::Null),
    );
    Ok(Json(g))
}

async fn delete_gallery(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
) -> ApiResult<Json<api::Gallery>> {
    let g = s
        .store
        .delete_gallery(&id, &s.recognizer(), &s.default_thresholds())?;
    s.audit(&ctx, "gallery.delete", &g.id, "", json!({"name": g.name}));
    Ok(Json(g))
}

async fn add_members(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
    Body(req): Body<api::Members>,
) -> ApiResult<Json<api::Gallery>> {
    let g = s.store.add_members(
        &id,
        &req.identity_ids,
        &s.recognizer(),
        &s.default_thresholds(),
    )?;
    s.audit(
        &ctx,
        "gallery.add_members",
        &g.id,
        "",
        json!({"identity_ids": req.identity_ids}),
    );
    Ok(Json(g))
}

async fn remove_member(
    State(s): State<AppState>,
    ctx: Ctx,
    Path((id, identity)): Path<(String, String)>,
) -> ApiResult<Json<api::Gallery>> {
    let g = s
        .store
        .remove_member(&id, &identity, &s.recognizer(), &s.default_thresholds())?;
    s.audit(
        &ctx,
        "gallery.remove_member",
        &g.id,
        "",
        json!({"identity_id": identity}),
    );
    Ok(Json(g))
}

#[derive(Deserialize)]
struct JobsQuery {
    limit: Option<u64>,
}

async fn list_jobs(
    State(s): State<AppState>,
    Query(q): Query<JobsQuery>,
) -> ApiResult<Json<Vec<api::Job>>> {
    Ok(Json(s.store.jobs(q.limit)?))
}

async fn start_job(
    State(s): State<AppState>,
    ctx: Ctx,
    Body(req): Body<api::JobRequest>,
) -> ApiResult<(StatusCode, Json<api::Job>)> {
    s.start_job(&ctx, req)
        .await
        .map(|j| (StatusCode::ACCEPTED, Json(j)))
}

async fn get_job(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<api::Job>> {
    Ok(Json(s.store.job(&id)?))
}

async fn cancel_job(
    State(s): State<AppState>,
    ctx: Ctx,
    Path(id): Path<String>,
) -> ApiResult<Json<api::Job>> {
    let j = s.cancel(&id)?;
    s.audit(&ctx, "job.cancel", &id, "", json!({"kind": j.kind}));
    Ok(Json(j))
}

#[derive(Deserialize)]
struct EventsQuery {
    #[serde(default)]
    after: u64,
    #[serde(default)]
    follow: bool,
    limit: Option<u64>,
}

async fn job_events(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<EventsQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let job = s.store.job(&id)?;
    if !q.follow {
        let events = s.store.job_events(&id, q.after, q.limit.unwrap_or(1000))?;
        return Ok(Json(api::JobEvents { job, events }).into_response());
    }
    let sse = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/event-stream"));
    let content_type = if sse {
        "text/event-stream"
    } else {
        "application/x-ndjson"
    };
    let stream = futures_util::stream::unfold(
        (s, id, q.after, false),
        move |(s, id, after, done)| async move {
            if done {
                return None;
            }
            loop {
                let events = s.store.job_events(&id, after, 500).unwrap_or_default();
                if !events.is_empty() {
                    let last = events.last().map_or(after, |e| e.seq);
                    let mut chunk = String::new();
                    for e in &events {
                        let line = serde_json::to_string(e).unwrap_or_default();
                        if sse {
                            chunk.push_str(&format!("id: {}\ndata: {line}\n\n", e.seq));
                        } else {
                            chunk.push_str(&line);
                            chunk.push('\n');
                        }
                    }
                    return Some((Ok::<_, Infallible>(chunk), (s, id, last, false)));
                }
                let finished = s.store.job(&id).map(|j| j.state.is_final()).unwrap_or(true);
                if finished {
                    // One more read catches events written just before the state changed.
                    let tail = s.store.job_events(&id, after, 500).unwrap_or_default();
                    if tail.is_empty() {
                        return None;
                    }
                    continue;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        },
    );
    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-cache")
        .body(HttpBody::from_stream(stream))
        .map_err(|e| ApiError::internal(e.to_string()))
}

#[derive(Deserialize)]
struct AuditQuery {
    after: Option<u64>,
    action: Option<String>,
    target: Option<String>,
    limit: Option<u64>,
}

async fn audit(
    State(s): State<AppState>,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Json<Vec<api::AuditEntry>>> {
    Ok(Json(s.store.audit_log(
        q.after,
        q.action.as_deref(),
        q.target.as_deref(),
        q.limit,
    )?))
}
