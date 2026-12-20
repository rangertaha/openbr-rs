//! openbr desktop: a Tauri front end for openbrd. The Rust side owns the
//! Unix socket; the web view only calls the commands below and loads face
//! images through the `openbr://` protocol.

pub mod backend;
pub mod error;
pub mod settings;

use std::path::PathBuf;
use std::sync::RwLock;

use openbr_api::client::Client;
use openbr_api::*;
use serde_json::json;
use tauri::http::{Response, StatusCode, header};
use tauri::ipc::Channel;
use tauri::{Manager, State};

use backend::*;
use error::{CmdError, CmdResult, ErrorKind};
use settings::{Settings, SocketSource};

/// Shared by every command.
pub struct AppState {
    settings: RwLock<Settings>,
    path: PathBuf,
}

impl AppState {
    /// State with settings read from `path`.
    pub fn load(path: PathBuf) -> Self {
        Self {
            settings: RwLock::new(Settings::load(&path)),
            path,
        }
    }

    fn settings(&self) -> Settings {
        self.settings.read().map(|s| s.clone()).unwrap_or_default()
    }

    fn socket(&self) -> (PathBuf, SocketSource) {
        self.settings().socket()
    }

    fn client(&self) -> Client {
        let s = self.settings();
        backend::client(&s.socket().0, &s.operator)
    }
}

type St<'a> = State<'a, AppState>;

fn opt(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[tauri::command(rename_all = "snake_case")]
fn settings_get(state: St<'_>) -> Settings {
    state.settings()
}

#[tauri::command(rename_all = "snake_case")]
fn settings_set(state: St<'_>, settings: Settings) -> CmdResult<Settings> {
    let s = settings.sanitized();
    s.save(&state.path)
        .map_err(|e| CmdError::io(&state.path.display().to_string(), e))?;
    if let Ok(mut cur) = state.settings.write() {
        *cur = s.clone();
    }
    Ok(s)
}

#[tauri::command(rename_all = "snake_case")]
async fn status(state: St<'_>) -> CmdResult<Status> {
    let (_, source) = state.socket();
    Ok(backend::status(&state.client(), source).await)
}

#[tauri::command(rename_all = "snake_case")]
async fn models(state: St<'_>) -> CmdResult<Models> {
    Ok(state.client().models().await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn model_activate(state: St<'_>, id: String) -> CmdResult<Option<Job>> {
    Ok(state.client().activate_model(&id).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn models_reload(state: St<'_>) -> CmdResult<Models> {
    Ok(state.client().reload_models().await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn models_fetch(state: St<'_>, dir: String) -> CmdResult<FetchOutput> {
    let (socket, _) = state.socket();
    backend::fetch_models(&openbr_command(), &socket, &dir).await
}

#[tauri::command(rename_all = "snake_case")]
async fn recognize_image(
    state: St<'_>,
    path: String,
    opts: RecognizeOptions,
) -> CmdResult<RecognizedImage> {
    backend::recognize_file(&state.client(), path.as_ref(), &opts).await
}

fn forward(c: Client, id: String, after: u64, on_event: Channel<JobEvent>) {
    tauri::async_runtime::spawn(async move {
        let r = backend::follow(&c, &id, after, |ev| on_event.send(ev).is_ok()).await;
        if let Err(e) = r {
            let _ = on_event.send(JobEvent {
                seq: 0,
                event: json!({"type": "error", "error": e.message}),
            });
        }
    });
}

#[tauri::command(rename_all = "snake_case")]
async fn video_start(
    state: St<'_>,
    source: VideoSource,
    opts: VideoOptions,
    on_event: Channel<JobEvent>,
) -> CmdResult<Job> {
    let c = state.client();
    let job = backend::start_video(&c, &source, &opts).await?;
    forward(c, job.id.clone(), 0, on_event);
    Ok(job)
}

#[tauri::command(rename_all = "snake_case")]
async fn job_follow(
    state: St<'_>,
    id: String,
    after: u64,
    on_event: Channel<JobEvent>,
) -> CmdResult<Job> {
    let c = state.client();
    let job = c.job(&id).await?;
    forward(c, id, after, on_event);
    Ok(job)
}

#[tauri::command(rename_all = "snake_case")]
async fn identities(
    state: St<'_>,
    q: Option<String>,
    gallery: Option<String>,
    limit: Option<u64>,
    offset: Option<u64>,
) -> CmdResult<Page<Identity>> {
    Ok(state
        .client()
        .identities(opt(q).as_deref(), opt(gallery).as_deref(), limit, offset)
        .await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn identity_get(state: St<'_>, id: String, limit: Option<u64>) -> CmdResult<IdentityDetail> {
    backend::identity_detail(&state.client(), &id, limit.unwrap_or(200)).await
}

#[tauri::command(rename_all = "snake_case")]
async fn identity_create(state: St<'_>, identity: NewIdentity) -> CmdResult<Identity> {
    Ok(state.client().create_identity(&identity).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn identity_update(state: St<'_>, id: String, patch: IdentityPatch) -> CmdResult<Identity> {
    Ok(state.client().update_identity(&id, &patch).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn identity_delete(state: St<'_>, id: String) -> CmdResult<Identity> {
    Ok(state.client().delete_identity(&id).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn identity_merge(state: St<'_>, into: String, from: Vec<String>) -> CmdResult<Identity> {
    Ok(state.client().merge_identities(&into, &from).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn identity_enroll(
    state: St<'_>,
    id: String,
    paths: Vec<String>,
    allow_turned: bool,
) -> CmdResult<Vec<EnrollOutcome>> {
    backend::enroll_files(&state.client(), &id, &paths, allow_turned).await
}

#[tauri::command(rename_all = "snake_case")]
async fn identity_attach(state: St<'_>, id: String, face_ids: Vec<String>) -> CmdResult<Identity> {
    Ok(state.client().attach_faces(&id, &face_ids).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn identity_detach(state: St<'_>, id: String, face: String) -> CmdResult<Identity> {
    Ok(state.client().detach_face(&id, &face).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn faces(
    state: St<'_>,
    identity: Option<String>,
    unassigned: bool,
    limit: Option<u64>,
    offset: Option<u64>,
) -> CmdResult<Page<Face>> {
    Ok(state
        .client()
        .faces(opt(identity).as_deref(), unassigned, limit, offset)
        .await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn face_get(state: St<'_>, id: String) -> CmdResult<Face> {
    Ok(state.client().face(&id).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn face_delete(state: St<'_>, id: String) -> CmdResult<Face> {
    Ok(state.client().delete_face(&id).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn face_candidates(
    state: St<'_>,
    id: String,
    gallery: Option<String>,
    k: Option<usize>,
) -> CmdResult<FaceCandidates> {
    Ok(state
        .client()
        .face_candidates(&id, opt(gallery).as_deref(), k)
        .await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn face_review(
    state: St<'_>,
    face: String,
    identity_id: String,
    decision: ReviewDecision,
    note: Option<String>,
) -> CmdResult<ReviewResponse> {
    let req = ReviewRequest {
        identity_id,
        decision,
        note: note.unwrap_or_default(),
    };
    Ok(state.client().review(&face, &req).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn face_assign(
    state: St<'_>,
    face: String,
    identity_id: String,
    note: Option<String>,
) -> CmdResult<ReviewResponse> {
    backend::assign(
        &state.client(),
        &face,
        &identity_id,
        note.as_deref().unwrap_or(""),
    )
    .await
}

#[tauri::command(rename_all = "snake_case")]
async fn review_queue(
    state: St<'_>,
    gallery: Option<String>,
    k: Option<usize>,
    limit: Option<u64>,
    offset: Option<u64>,
) -> CmdResult<ReviewQueue> {
    backend::review_queue(
        &state.client(),
        gallery.as_deref(),
        k.unwrap_or(3),
        limit.unwrap_or(25),
        offset.unwrap_or(0),
    )
    .await
}

#[tauri::command(rename_all = "snake_case")]
async fn galleries(state: St<'_>) -> CmdResult<Vec<Gallery>> {
    Ok(state.client().galleries().await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn gallery_create(state: St<'_>, gallery: NewGallery) -> CmdResult<Gallery> {
    Ok(state.client().create_gallery(&gallery).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn gallery_update(state: St<'_>, id: String, patch: GalleryPatch) -> CmdResult<Gallery> {
    Ok(state.client().update_gallery(&id, &patch).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn gallery_delete(state: St<'_>, id: String) -> CmdResult<Gallery> {
    Ok(state.client().delete_gallery(&id).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn gallery_add(state: St<'_>, id: String, identity_ids: Vec<String>) -> CmdResult<Gallery> {
    Ok(state.client().add_members(&id, &identity_ids).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn gallery_remove(state: St<'_>, id: String, identity: String) -> CmdResult<Gallery> {
    Ok(state.client().remove_member(&id, &identity).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn jobs(state: St<'_>, limit: Option<u64>) -> CmdResult<Vec<Job>> {
    Ok(state.client().jobs(limit).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn job_get(state: St<'_>, id: String) -> CmdResult<Job> {
    Ok(state.client().job(&id).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn job_start(state: St<'_>, request: JobRequest) -> CmdResult<Job> {
    Ok(state.client().start_job(&request).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn job_cancel(state: St<'_>, id: String) -> CmdResult<Job> {
    Ok(state.client().cancel_job(&id).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn job_events(state: St<'_>, id: String, after: u64) -> CmdResult<JobEvents> {
    Ok(state.client().job_events(&id, after).await?)
}

#[tauri::command(rename_all = "snake_case")]
async fn audit(state: St<'_>, filter: AuditFilter) -> CmdResult<Vec<AuditEntry>> {
    backend::audit(&state.client(), &filter).await
}

fn media_response(status: StatusCode, mime: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "max-age=3600")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(body)
        .unwrap_or_default()
}

/// Builds and runs the app.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            app.manage(AppState::load(dir.join("settings.json")));
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("openbr", |ctx, request, responder| {
            let client = ctx.app_handle().state::<AppState>().client();
            let path = request.uri().path().to_string();
            tauri::async_runtime::spawn(async move {
                let resp = match media_path(&path) {
                    None => {
                        media_response(StatusCode::NOT_FOUND, "text/plain", b"not found".to_vec())
                    }
                    Some((kind, id)) => match backend::media(&client, kind, id).await {
                        Ok(bytes) => {
                            let mime = image_mime(&bytes);
                            media_response(StatusCode::OK, mime, bytes)
                        }
                        Err(e) => {
                            let status = match e.kind {
                                ErrorKind::Api => e
                                    .status
                                    .and_then(|s| StatusCode::from_u16(s).ok())
                                    .unwrap_or(StatusCode::BAD_GATEWAY),
                                _ => StatusCode::BAD_GATEWAY,
                            };
                            media_response(status, "text/plain", e.message.into_bytes())
                        }
                    },
                };
                responder.respond(resp);
            });
        })
        .invoke_handler(tauri::generate_handler![
            settings_get,
            settings_set,
            status,
            models,
            model_activate,
            models_reload,
            models_fetch,
            recognize_image,
            video_start,
            job_follow,
            identities,
            identity_get,
            identity_create,
            identity_update,
            identity_delete,
            identity_merge,
            identity_enroll,
            identity_attach,
            identity_detach,
            faces,
            face_get,
            face_delete,
            face_candidates,
            face_review,
            face_assign,
            review_queue,
            galleries,
            gallery_create,
            gallery_update,
            gallery_delete,
            gallery_add,
            gallery_remove,
            jobs,
            job_get,
            job_start,
            job_cancel,
            job_events,
            audit,
        ])
        .run(tauri::generate_context!())
        .expect("error while running openbr desktop");
}
