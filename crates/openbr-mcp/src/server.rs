//! The MCP server: one tool per task, each a call to openbrd.

use std::time::{Duration, Instant};

use openbr_api as api;
use openbr_api::client::{Client, ClientError};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData, ServerHandler, tool, tool_handler, tool_router};

use crate::types::*;

const INSTRUCTIONS: &str = "\
Face recognition through openbrd, a local service. recognize_image finds faces in an image \
and recommends identities with a similarity score, a calibrated confidence and a decision \
(match, possible, no_match). recognize_video starts a job over a video file or stream that \
groups faces into tracks (one per person appearance); poll get_job_results for the tracks. \
Identities hold people and their faces; galleries are watchlists that scope a search. \
A match is a recommendation, not proof: report the confidence, and have a person confirm \
it (review_match) before anyone acts on it. Only process images and video the user has the \
right to process.";

/// The server. Cheap to clone.
#[derive(Clone)]
pub struct Server {
    client: Client,
    tool_router: ToolRouter<Self>,
}

impl Server {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            tool_router: Self::tool_router(),
        }
    }

    /// The tool list, for `openbr-mcp --list-tools`.
    pub fn tools(&self) -> Vec<rmcp::model::Tool> {
        self.tool_router.list_all()
    }
}

fn err(e: ClientError) -> ErrorData {
    match e {
        ClientError::Api {
            status,
            code,
            message,
            ..
        } if status < 500 => ErrorData::invalid_params(format!("{message} ({code})"), None),
        e if e.is_unreachable() => ErrorData::internal_error(
            format!("{e}; openbrd is not running or this user may not use its socket"),
            None,
        ),
        e => ErrorData::internal_error(e.to_string(), None),
    }
}

fn bad(msg: impl Into<String>) -> ErrorData {
    ErrorData::invalid_params(msg.into(), None)
}

#[tool_router]
impl Server {
    #[tool(
        name = "recognize_image",
        annotations(
            title = "Recognize faces in an image",
            read_only_hint = false,
            open_world_hint = false
        ),
        description = "Detects every face in an image and recommends the closest identities for each, \
        with similarity, calibrated confidence and a match/possible/no_match decision, plus head pose \
        and quality. Give `path` (readable by the daemon) or `base64`. Faces are stored for review \
        unless store is false."
    )]
    async fn recognize_image(
        &self,
        Parameters(p): Parameters<RecognizeImageParams>,
    ) -> Result<Json<RecognizeImageOut>, ErrorData> {
        let mut req = api::RecognizeRequest::new(p.image.input().map_err(bad)?);
        req.gallery = p.gallery;
        req.k = p.k.unwrap_or(3).clamp(1, 20);
        req.store = p.store.unwrap_or(true);
        req.source_name = p
            .image
            .path
            .as_deref()
            .and_then(|s| std::path::Path::new(s).file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let r = self.client.recognize(&req).await.map_err(err)?;
        Ok(Json(r.into()))
    }

    #[tool(
        name = "recognize_video",
        annotations(
            title = "Recognize faces in a video or stream",
            read_only_hint = false,
            open_world_hint = true
        ),
        description = "Starts a job that samples frames from a video file (`path`) or a stream (`url`), \
        tracks each person across frames and recognizes the best face of each track. Returns the job id \
        at once; call get_job_results to read the tracks."
    )]
    async fn recognize_video(
        &self,
        Parameters(p): Parameters<RecognizeVideoParams>,
    ) -> Result<Json<JobStarted>, ErrorData> {
        let video = match (p.path, p.url) {
            (Some(path), None) => api::VideoInput::Path(path),
            (None, Some(url)) => api::VideoInput::Url(url),
            _ => return Err(bad("give exactly one of `path` or `url`")),
        };
        let mut req = api::VideoRequest::new(video);
        req.gallery = p.gallery;
        if let Some(fps) = p.fps {
            req.fps = fps;
        }
        req.max_frames = p.max_frames;
        let job = self.client.recognize_video(&req).await.map_err(err)?;
        Ok(Json(JobStarted {
            next: format!(
                "call get_job_results with job_id {} (wait_secs up to 60)",
                job.id
            ),
            job_id: job.id,
            state: state_name(job.state),
        }))
    }

    #[tool(
        name = "get_job_results",
        annotations(
            title = "Get a job's results",
            read_only_hint = true,
            open_world_hint = false
        ),
        description = "Returns a job's state and, for video jobs, the finished tracks with their \
        recommended identities. Set wait_secs to wait for the job to end; pass next_after as `after` \
        to page through new tracks."
    )]
    async fn get_job_results(
        &self,
        Parameters(p): Parameters<JobResultsParams>,
    ) -> Result<Json<JobResults>, ErrorData> {
        let after = p.after.unwrap_or(0);
        let deadline = Instant::now() + Duration::from_secs(p.wait_secs.unwrap_or(0).min(60));
        loop {
            let ev = self
                .client
                .job_events(&p.job_id, after)
                .await
                .map_err(err)?;
            if ev.job.state.is_final() || Instant::now() >= deadline {
                return Ok(Json(job_results(ev, after)));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    #[tool(
        name = "search_identities",
        annotations(
            title = "Search identities",
            read_only_hint = true,
            open_world_hint = false
        ),
        description = "Lists identities whose name, external id or tags contain `query`, optionally \
        only members of a gallery."
    )]
    async fn search_identities(
        &self,
        Parameters(p): Parameters<SearchIdentitiesParams>,
    ) -> Result<Json<IdentityList>, ErrorData> {
        let page = self
            .client
            .identities(
                p.query.as_deref(),
                p.gallery.as_deref(),
                Some(p.limit.unwrap_or(20).min(200)),
                None,
            )
            .await
            .map_err(err)?;
        Ok(Json(IdentityList {
            total: page.total,
            identities: page.items.into_iter().map(Into::into).collect(),
        }))
    }

    #[tool(
        name = "get_identity",
        annotations(
            title = "Get an identity",
            read_only_hint = true,
            open_world_hint = false
        ),
        description = "Returns an identity with its metadata, galleries and faces."
    )]
    async fn get_identity(
        &self,
        Parameters(p): Parameters<IdentityIdParams>,
    ) -> Result<Json<IdentityDetail>, ErrorData> {
        let i = self.client.identity(&p.identity_id).await.map_err(err)?;
        let faces = self
            .client
            .faces(Some(&p.identity_id), false, Some(100), None)
            .await
            .map_err(err)?;
        Ok(Json(IdentityDetail {
            identity: i.into(),
            faces: faces.items.iter().map(Into::into).collect(),
        }))
    }

    #[tool(
        name = "create_identity",
        annotations(
            title = "Create an identity",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Creates an identity (a person) with optional external id, tags, metadata and \
        galleries. Add faces with enroll_face_to_identity."
    )]
    async fn create_identity(
        &self,
        Parameters(p): Parameters<CreateIdentityParams>,
    ) -> Result<Json<IdentityOut>, ErrorData> {
        let i = self
            .client
            .create_identity(&api::NewIdentity {
                name: p.name,
                external_id: p.external_id,
                metadata: p.metadata.unwrap_or_else(|| serde_json::json!({})),
                tags: p.tags,
                galleries: p.galleries,
            })
            .await
            .map_err(err)?;
        Ok(Json(i.into()))
    }

    #[tool(
        name = "update_identity",
        annotations(
            title = "Update an identity",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Changes an identity's name, external id, tags or metadata. Fields left out stay as they are."
    )]
    async fn update_identity(
        &self,
        Parameters(p): Parameters<UpdateIdentityParams>,
    ) -> Result<Json<IdentityOut>, ErrorData> {
        let i = self
            .client
            .update_identity(
                &p.identity_id,
                &api::IdentityPatch {
                    name: p.name,
                    external_id: p.external_id,
                    metadata: p.metadata,
                    tags: p.tags,
                },
            )
            .await
            .map_err(err)?;
        Ok(Json(i.into()))
    }

    #[tool(
        name = "enroll_face_to_identity",
        annotations(
            title = "Enroll a face",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Adds the largest face of an image to an identity, so later searches find it. \
        Faces turned too far are refused unless allow_turned is set."
    )]
    async fn enroll_face_to_identity(
        &self,
        Parameters(p): Parameters<EnrollParams>,
    ) -> Result<Json<EnrollOut>, ErrorData> {
        let req = api::EnrollRequest {
            image: p.image.input().map_err(bad)?,
            source_name: p
                .image
                .path
                .as_deref()
                .and_then(|s| std::path::Path::new(s).file_name())
                .map(|n| n.to_string_lossy().into_owned()),
            allow_turned: p.allow_turned,
        };
        let r = self
            .client
            .enroll(&p.identity_id, &req)
            .await
            .map_err(err)?;
        let face = StoredFaceOut::from(&r.face);
        Ok(Json(EnrollOut {
            identity_id: r.identity.id,
            face_id: face.face_id,
            faces: r.identity.faces,
            pose: face.pose,
            quality: face.quality,
            warnings: r.warnings,
        }))
    }

    #[tool(
        name = "list_galleries",
        annotations(
            title = "List galleries",
            read_only_hint = true,
            open_world_hint = false
        ),
        description = "Lists the galleries (watchlists) with member counts and match thresholds."
    )]
    async fn list_galleries(&self) -> Result<Json<GalleryList>, ErrorData> {
        let gs = self.client.galleries().await.map_err(err)?;
        Ok(Json(GalleryList {
            galleries: gs.into_iter().map(Into::into).collect(),
        }))
    }

    #[tool(
        name = "review_match",
        annotations(
            title = "Confirm or reject a match",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Records a person's decision on a recommended match. confirm links the face to \
        the identity; reject records that it is someone else. Both feed threshold calibration. Only \
        call it with a decision a person made."
    )]
    async fn review_match(
        &self,
        Parameters(p): Parameters<ReviewParams>,
    ) -> Result<Json<ReviewOut>, ErrorData> {
        let decision = match p.decision {
            ReviewChoice::Confirm => api::ReviewDecision::Confirm,
            ReviewChoice::Reject => api::ReviewDecision::Reject,
        };
        let r = self
            .client
            .review(
                &p.face_id,
                &api::ReviewRequest {
                    identity_id: p.identity_id,
                    decision,
                    note: p.note.unwrap_or_default(),
                },
            )
            .await
            .map_err(err)?;
        Ok(Json(ReviewOut {
            review_id: r.review.id,
            face_id: r.review.face_id,
            identity_id: r.review.identity_id,
            decision: serde_json::to_value(r.review.decision)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
            score: r.review.score,
            face_identity_id: r.face.identity_id,
        }))
    }

    #[tool(
        name = "list_models",
        annotations(title = "List models", read_only_hint = true, open_world_hint = false),
        description = "Lists the detector and recognizer models with their licenses, which are active, \
        and what is loaded."
    )]
    async fn list_models(&self) -> Result<Json<ModelList>, ErrorData> {
        let m = self.client.models().await.map_err(err)?;
        Ok(Json(ModelList {
            loaded: m
                .engine
                .map(|e| format!("{} + {}", e.detector, e.recognizer)),
            error: m.engine_error,
            models: m
                .models
                .into_iter()
                .map(|m| ModelOut {
                    id: m.id,
                    role: m.role,
                    name: m.name,
                    version: m.version,
                    license: m.license,
                    source: m.source,
                    active: m.active,
                    present: m.present,
                })
                .collect(),
        }))
    }
}

fn state_name(s: api::JobState) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn job_results(ev: api::JobEvents, after: u64) -> JobResults {
    let mut tracks = Vec::new();
    let mut next_after = after;
    for e in &ev.events {
        next_after = next_after.max(e.seq);
        if let Ok(api::VideoEvent::Track(t)) =
            serde_json::from_value::<api::VideoEvent>(e.event.clone())
        {
            tracks.push(TrackOut::from(&t));
        }
    }
    let j = ev.job;
    JobResults {
        job_id: j.id,
        kind: j.kind,
        state: state_name(j.state),
        done: j.state.is_final(),
        progress: j.progress,
        message: j.message,
        tracks,
        result: j.result,
        error: j.error,
        next_after,
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }
}
