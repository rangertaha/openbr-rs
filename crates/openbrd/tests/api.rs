//! openbrd on a temporary socket with the stub engine, driven through the
//! typed client. No network, no models.

use std::time::Duration;

use openbr_api::client::{Client, ClientError};
use openbr_api::*;
use openbrd::testing::{blank_png, config, face_png, start_stub, two_person_video};
use serde_json::json;

async fn daemon() -> (tempfile::TempDir, Client) {
    let dir = tempfile::tempdir().unwrap();
    let socket = start_stub(config(dir.path())).await.unwrap();
    let client = Client::new(socket)
        .with_client_name("api-test")
        .with_operator("tester");
    (dir, client)
}

fn img(person: u32, variant: u32) -> ImageInput {
    ImageInput::from_bytes(&face_png(person, variant))
}

async fn person(c: &Client, name: &str, galleries: &[&str], photos: &[(u32, u32)]) -> Identity {
    let i = c
        .create_identity(&NewIdentity {
            name: name.into(),
            metadata: json!({}),
            galleries: galleries.iter().map(|g| g.to_string()).collect(),
            ..Default::default()
        })
        .await
        .unwrap();
    for (p, v) in photos {
        c.enroll(
            &i.id,
            &EnrollRequest {
                image: img(*p, *v),
                source_name: Some(format!("p{p}v{v}.png")),
                allow_turned: false,
            },
        )
        .await
        .unwrap();
    }
    c.identity(&i.id).await.unwrap()
}

async fn wait_job(c: &Client, id: &str) -> Job {
    for _ in 0..200 {
        let j = c.job(id).await.unwrap();
        if j.state.is_final() {
            return j;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("job {id} did not finish");
}

fn api_code(e: ClientError) -> (u16, String) {
    match e {
        ClientError::Api { status, code, .. } => (status, code),
        other => panic!("expected an API error, got {other}"),
    }
}

#[tokio::test]
async fn health_models_and_openapi() {
    let (_d, c) = daemon().await;
    let h = c.health().await.unwrap();
    assert_eq!(h.status, "ok");
    assert_eq!(h.engine.unwrap().recognizer, "stub");
    let m = c.models().await.unwrap();
    let ids: Vec<_> = m.models.iter().map(|m| (m.id.as_str(), m.active)).collect();
    assert!(ids.contains(&("stub-v2", false)));
    let doc = c.openapi().await.unwrap();
    assert_eq!(doc["openapi"], "3.1.0");
}

#[tokio::test]
async fn openapi_lists_every_route() {
    let doc: serde_json::Value = serde_json::from_str(openbrd::OPENAPI).unwrap();
    let routes = include_str!("../src/routes.rs");
    let mut n = 0;
    for chunk in routes.split("\"/v1/").skip(1) {
        let path = format!("/v1/{}", chunk.split('"').next().unwrap());
        assert!(
            doc["paths"].get(&path).is_some(),
            "{path} missing from openapi.json"
        );
        n += 1;
    }
    assert!(n > 25);
}

#[tokio::test]
async fn identities_galleries_and_merge() {
    let (_d, c) = daemon().await;
    let a = person(&c, "Ada", &["staff"], &[(1, 0)]).await;
    let b = person(&c, "Bob", &[], &[(2, 0)]).await;
    assert_eq!(a.galleries, vec!["staff"]);
    assert_eq!(a.faces, 1);
    let page = c.identities(Some("ad"), None, None, None).await.unwrap();
    assert_eq!(page.total, 1);
    let up = c
        .update_identity(
            &a.id,
            &IdentityPatch {
                external_id: Some("E-1".into()),
                tags: Some(vec!["vip".into()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(up.external_id.as_deref(), Some("E-1"));
    let dup = c
        .create_identity(&NewIdentity {
            name: "Copy".into(),
            external_id: Some("E-1".into()),
            metadata: json!({}),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(api_code(dup).0, 409);
    let g = c
        .add_members("staff", std::slice::from_ref(&b.id))
        .await
        .unwrap();
    assert_eq!(g.members, 2);
    assert_eq!(
        c.identities(None, Some("staff"), None, None)
            .await
            .unwrap()
            .total,
        2
    );
    let g = c.remove_member(&g.id, &b.id).await.unwrap();
    assert_eq!(g.members, 1);
    let merged = c
        .merge_identities(&a.id, std::slice::from_ref(&b.id))
        .await
        .unwrap();
    assert_eq!(merged.faces, 2);
    assert_eq!(api_code(c.identity(&b.id).await.unwrap_err()).0, 404);
    c.create_gallery(&NewGallery {
        name: "door".into(),
        description: "front door".into(),
    })
    .await
    .unwrap();
    assert_eq!(
        api_code(
            c.create_gallery(&NewGallery {
                name: "door".into(),
                ..Default::default()
            })
            .await
            .unwrap_err()
        )
        .0,
        409
    );
    assert_eq!(
        api_code(
            c.create_gallery(&NewGallery {
                name: "../x".into(),
                ..Default::default()
            })
            .await
            .unwrap_err()
        )
        .0,
        400
    );
    let names: Vec<_> = c
        .galleries()
        .await
        .unwrap()
        .into_iter()
        .map(|g| g.name)
        .collect();
    assert_eq!(names, ["door", "staff"]);
    c.delete_gallery("door").await.unwrap();
    let gone = c.delete_identity(&a.id).await.unwrap();
    assert_eq!(gone.faces, 2);
    assert_eq!(c.faces(None, true, None, None).await.unwrap().total, 2);
}

#[tokio::test]
async fn recognize_recommends_identities_and_review_links() {
    let (_d, c) = daemon().await;
    let ada = person(&c, "Ada", &["watch"], &[(1, 0), (1, 1)]).await;
    person(&c, "Bob", &["watch"], &[(2, 0)]).await;
    person(&c, "Cy", &[], &[(3, 0)]).await;

    let mut req = RecognizeRequest::new(img(1, 5));
    req.gallery = Some("watch".into());
    let r = c.recognize(&req).await.unwrap();
    assert_eq!(r.model, "stub");
    assert_eq!(r.faces.len(), 1);
    let f = &r.faces[0];
    assert_eq!(f.decision, Decision::Match);
    assert_eq!(f.candidates[0].identity_id, ada.id);
    assert_eq!(f.candidates.len(), 2, "only gallery members");
    assert!(f.candidates[0].confidence > f.candidates[1].confidence);
    assert!(f.face.pose.is_some());

    // A stranger gets no match, and the face waits for review.
    let r = c
        .recognize(&RecognizeRequest::new(img(9, 0)))
        .await
        .unwrap();
    assert_eq!(r.faces[0].decision, Decision::NoMatch);
    let face_id = r.faces[0].face_id.clone().unwrap();
    assert!(
        c.faces(None, true, None, None)
            .await
            .unwrap()
            .items
            .iter()
            .any(|f| f.id == face_id)
    );
    let crop = c.face_crop(&face_id).await.unwrap();
    assert_eq!(&crop[..4], b"\x89PNG");
    let source = c.face_source(&face_id).await.unwrap();
    assert_eq!(source.as_ref(), face_png(9, 0).as_slice());

    let rv = c
        .review(
            &face_id,
            &ReviewRequest {
                identity_id: ada.id.clone(),
                decision: ReviewDecision::Confirm,
                note: "checked by hand".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(rv.review.operator, "tester");
    assert_eq!(rv.face.identity_id.as_deref(), Some(ada.id.as_str()));

    // Not stored when asked not to.
    let mut req = RecognizeRequest::new(img(8, 0));
    req.store = false;
    assert!(c.recognize(&req).await.unwrap().faces[0].face_id.is_none());

    let log = c.audit(None, Some("recognize"), None, None).await.unwrap();
    assert_eq!(log.len(), 3);
    assert_eq!(log[0].client, "api-test");
    assert_eq!(log[0].uid, Some(unsafe { libc::getuid() }));
    assert_eq!(
        c.audit(None, Some("face.review"), Some(&face_id), None)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn detect_compare_and_bad_input() {
    let (dir, c) = daemon().await;
    let d = c.detect(&DetectRequest { image: img(1, 0) }).await.unwrap();
    assert_eq!((d.width, d.faces.len()), (128, 1));
    let same = c
        .compare(&CompareRequest {
            a: img(1, 0),
            b: img(1, 2),
        })
        .await
        .unwrap();
    let diff = c
        .compare(&CompareRequest {
            a: img(1, 0),
            b: img(2, 0),
        })
        .await
        .unwrap();
    assert_eq!(same.decision, Decision::Match);
    assert_eq!(diff.decision, Decision::NoMatch);
    let no_face = c
        .compare(&CompareRequest {
            a: img(1, 0),
            b: ImageInput::from_bytes(&blank_png()),
        })
        .await
        .unwrap_err();
    assert_eq!(api_code(no_face), (422, "no_face".into()));
    let bad = c
        .detect(&DetectRequest {
            image: ImageInput::Base64("***".into()),
        })
        .await
        .unwrap_err();
    assert_eq!(api_code(bad).0, 400);
    let junk = c
        .detect(&DetectRequest {
            image: ImageInput::from_bytes(b"not an image"),
        })
        .await
        .unwrap_err();
    assert_eq!(api_code(junk).0, 400);
    let rel = c
        .detect(&DetectRequest {
            image: ImageInput::Path("x.png".into()),
        })
        .await
        .unwrap_err();
    assert_eq!(api_code(rel).0, 400);
    let p = dir.path().join("face.png");
    std::fs::write(&p, face_png(4, 0)).unwrap();
    let by_path = c
        .detect(&DetectRequest {
            image: ImageInput::Path(p.to_string_lossy().into()),
        })
        .await
        .unwrap();
    assert_eq!(by_path.faces.len(), 1);
    let none = c
        .enroll(
            "idn_missing",
            &EnrollRequest {
                image: img(1, 0),
                source_name: None,
                allow_turned: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(api_code(none).0, 404);
    let raw = c
        .raw(hyper::Method::GET, "/v1/nowhere", None)
        .await
        .unwrap_err();
    assert_eq!(api_code(raw).0, 404);
}

#[tokio::test]
async fn allowed_paths_and_body_limit() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.allowed_paths = vec![dir.path().join("ok")];
    cfg.max_body_mib = 1;
    let c = Client::new(start_stub(cfg).await.unwrap());
    std::fs::create_dir_all(dir.path().join("ok")).unwrap();
    let inside = dir.path().join("ok/a.png");
    let outside = dir.path().join("b.png");
    std::fs::write(&inside, face_png(1, 0)).unwrap();
    std::fs::write(&outside, face_png(1, 0)).unwrap();
    let path = |p: &std::path::Path| DetectRequest {
        image: ImageInput::Path(p.to_string_lossy().into()),
    };
    assert!(c.detect(&path(&inside)).await.is_ok());
    assert_eq!(
        api_code(c.detect(&path(&outside)).await.unwrap_err()),
        (403, "forbidden".into())
    );
    let big = vec![0u8; 2 << 20];
    let err = c
        .detect(&DetectRequest {
            image: ImageInput::from_bytes(&big),
        })
        .await
        .unwrap_err();
    assert_eq!(api_code(err).0, 413);
}

#[tokio::test]
async fn multipart_upload() {
    let (_d, c) = daemon().await;
    person(&c, "Ada", &[], &[(1, 0)]).await;
    let boundary = "XyZ";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"k\"\r\n\r\n1\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"door.png\"\r\nContent-Type: image/png\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(&face_png(1, 3));
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let resp = raw_post(
        &c,
        "/v1/recognize",
        &format!("multipart/form-data; boundary={boundary}"),
        body,
    )
    .await;
    let r: RecognizeResponse = serde_json::from_slice(&resp).unwrap();
    assert_eq!(r.faces[0].candidates.len(), 1);
    assert_eq!(r.faces[0].decision, Decision::Match);
    let f = c.face(r.faces[0].face_id.as_ref().unwrap()).await.unwrap();
    assert_eq!(f.source.name, "door.png");
}

async fn raw_post(c: &Client, path: &str, content_type: &str, body: Vec<u8>) -> Vec<u8> {
    use http_body_util::{BodyExt, Full};
    let stream = tokio::net::UnixStream::connect(c.socket()).await.unwrap();
    let (mut tx, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(conn);
    let req = hyper::Request::post(format!("http://openbrd{path}"))
        .header("host", "openbrd")
        .header("content-type", content_type)
        .body(Full::new(bytes::Bytes::from(body)))
        .unwrap();
    let resp = tx.send_request(req).await.unwrap();
    assert!(resp.status().is_success(), "{}", resp.status());
    resp.into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec()
}

#[tokio::test]
async fn video_job_streams_tracks() {
    let (dir, c) = daemon().await;
    let Some(video) = two_person_video(dir.path(), 1, 2) else {
        eprintln!("skipped: ffmpeg not available");
        return;
    };
    let ada = person(&c, "Ada", &["watch"], &[(1, 0)]).await;
    let mut req = VideoRequest::new(VideoInput::Path(video.to_string_lossy().into()));
    req.gallery = Some("watch".into());
    let job = c.recognize_video(&req).await.unwrap();
    assert_eq!(job.kind, "recognize_video");
    let mut events = Vec::new();
    c.follow_job(&job.id, 0, |e| {
        events.push(serde_json::from_value::<VideoEvent>(e.event).unwrap());
        true
    })
    .await
    .unwrap();
    let tracks: Vec<&TrackResult> = events
        .iter()
        .filter_map(|e| match e {
            VideoEvent::Track(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(tracks.len(), 2, "{events:#?}");
    assert_eq!(tracks[0].decision, Decision::Match);
    assert_eq!(tracks[0].candidates[0].identity_id, ada.id);
    assert_eq!(tracks[0].detections, 4);
    assert_eq!(tracks[1].decision, Decision::NoMatch);
    assert_eq!(tracks[1].first_ms, 5000);
    assert!(matches!(events.first(), Some(VideoEvent::Started { .. })));
    assert!(matches!(
        events.last(),
        Some(VideoEvent::Done {
            tracks: 2,
            cancelled: false,
            ..
        })
    ));
    let j = wait_job(&c, &job.id).await;
    assert_eq!(j.state, JobState::Succeeded);
    assert_eq!(j.result.unwrap()["matched"], 1);
    // Each track's best face is stored with its frame.
    let face = c.face(tracks[0].face_id.as_ref().unwrap()).await.unwrap();
    assert_eq!(face.source.kind, "video");
    assert!(face.track.unwrap().starts_with(&job.id));
    let frame = c.face_source(&face.id).await.unwrap();
    assert_eq!(&frame[..2], b"\xff\xd8");
    // Polling form.
    let page = c.job_events(&job.id, 0).await.unwrap();
    assert_eq!(page.events.len(), events.len());
    assert_eq!(
        c.audit(None, Some("recognize_video"), Some(&job.id), None)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn video_errors() {
    let (dir, c) = daemon().await;
    let bad = c
        .recognize_video(&VideoRequest::new(VideoInput::Url("gopher://x".into())))
        .await
        .unwrap_err();
    assert_eq!(api_code(bad).0, 400);
    let missing = c
        .recognize_video(&VideoRequest::new(VideoInput::Path(
            "/nonexistent.mp4".into(),
        )))
        .await
        .unwrap_err();
    assert_eq!(api_code(missing).0, 400);
    let mut req = VideoRequest::new(VideoInput::Url("rtsp://127.0.0.1:9/none".into()));
    req.fps = 100.0;
    assert_eq!(api_code(c.recognize_video(&req).await.unwrap_err()).0, 400);
    if openbrd::testing::have_ffmpeg() {
        let junk = dir.path().join("junk.mp4");
        std::fs::write(&junk, b"not a video").unwrap();
        let job = c
            .recognize_video(&VideoRequest::new(VideoInput::Path(
                junk.to_string_lossy().into(),
            )))
            .await
            .unwrap();
        let j = wait_job(&c, &job.id).await;
        assert_eq!(j.state, JobState::Failed);
        let ev = c.job_events(&job.id, 0).await.unwrap();
        assert_eq!(ev.events.last().unwrap().event["type"], "error");
    }
}

#[tokio::test]
async fn calibrate_refresh_and_reembed() {
    let (_d, c) = daemon().await;
    for p in 1..=4 {
        person(&c, &format!("P{p}"), &["team"], &[(p, 0), (p, 1), (p, 2)]).await;
    }
    let job = c
        .start_job(&JobRequest::Calibrate {
            gallery: "team".into(),
            target_fmr: Some(0.01),
        })
        .await
        .unwrap();
    let j = wait_job(&c, &job.id).await;
    assert_eq!(j.state, JobState::Succeeded, "{:?}", j.error);
    let g = c.gallery("team").await.unwrap();
    assert!(g.thresholds.calibrated);
    assert!(g.calibration.is_some());
    let mut req = RecognizeRequest::new(img(2, 7));
    req.gallery = Some("team".into());
    assert_eq!(
        c.recognize(&req).await.unwrap().faces[0].decision,
        Decision::Match
    );

    let empty = c
        .start_job(&JobRequest::Calibrate {
            gallery: "nope".into(),
            target_fmr: None,
        })
        .await
        .unwrap_err();
    assert_eq!(api_code(empty).0, 404);
    c.create_gallery(&NewGallery {
        name: "solo".into(),
        ..Default::default()
    })
    .await
    .unwrap();
    let job = c
        .start_job(&JobRequest::Calibrate {
            gallery: "solo".into(),
            target_fmr: None,
        })
        .await
        .unwrap();
    let j = wait_job(&c, &job.id).await;
    assert_eq!(j.state, JobState::Failed);
    assert!(j.error.unwrap().contains("not enough labelled data"));

    let job = c
        .start_job(&JobRequest::RefreshPrototypes { gallery: None })
        .await
        .unwrap();
    let j = wait_job(&c, &job.id).await;
    assert_eq!(j.result.unwrap()["identities"], 4);
    assert_eq!(
        c.recognize(&req).await.unwrap().faces[0].decision,
        Decision::Match
    );

    // A new recognizer: activation re-embeds the stored crops.
    let job = c
        .activate_model("stub-v2")
        .await
        .unwrap()
        .expect("re-embed job");
    let j = wait_job(&c, &job.id).await;
    assert_eq!(j.state, JobState::Succeeded);
    assert_eq!(j.result.unwrap()["embedded"], 12 + 2);
    assert_eq!(
        c.health().await.unwrap().engine.unwrap().recognizer,
        "stub-v2"
    );
    let r = c.recognize(&req).await.unwrap();
    assert_eq!(r.model, "stub-v2");
    assert!(
        !r.thresholds.calibrated,
        "calibration belongs to the old model"
    );
    assert_eq!(r.faces[0].candidates[0].name, "P2");
    let f = c.face(r.faces[0].face_id.as_ref().unwrap()).await.unwrap();
    assert_eq!(f.models, vec!["stub-v2"]);
    assert_eq!(api_code(c.activate_model("nope").await.unwrap_err()).0, 404);
}

#[tokio::test]
async fn cancel_and_list_jobs() {
    let (_d, c) = daemon().await;
    // A stream that never opens fails or is cancelled; either way it ends.
    let job = c
        .start_job(&JobRequest::RefreshPrototypes { gallery: None })
        .await
        .unwrap();
    c.cancel_job(&job.id).await.unwrap();
    let j = wait_job(&c, &job.id).await;
    assert!(j.state.is_final());
    assert_eq!(c.jobs(None).await.unwrap().len(), 1);
    assert_eq!(api_code(c.cancel_job("job_nope").await.unwrap_err()).0, 404);
}

#[tokio::test]
async fn daemon_not_running_is_reported() {
    let c = Client::new("/nonexistent/dir/openbr.sock");
    assert!(c.health().await.unwrap_err().is_unreachable());
}

#[tokio::test]
async fn stored_faces_get_candidates_without_the_image() {
    let (_d, c) = daemon().await;
    let ada = person(&c, "Ada", &["watch"], &[(1, 0), (1, 1)]).await;
    person(&c, "Bob", &[], &[(2, 0)]).await;

    let r = c
        .recognize(&RecognizeRequest::new(img(1, 4)))
        .await
        .unwrap();
    let face = r.faces[0].face_id.clone().unwrap();
    let fc = c.face_candidates(&face, None, Some(3)).await.unwrap();
    assert_eq!(fc.face_id, face);
    assert_eq!(fc.model, "stub");
    assert_eq!(fc.decision, Decision::Match);
    assert_eq!(fc.candidates.len(), 2);
    assert_eq!(fc.candidates[0].identity_id, ada.id);
    assert_eq!(fc.candidates[0].score, r.faces[0].candidates[0].score);

    let scoped = c.face_candidates(&face, Some("watch"), None).await.unwrap();
    assert_eq!(scoped.gallery.as_deref(), Some("watch"));
    assert_eq!(scoped.candidates.len(), 1);

    let (status, _) = api_code(c.face_candidates(&face, None, Some(0)).await.unwrap_err());
    assert_eq!(status, 400);
    let (status, _) = api_code(
        c.face_candidates("face_nope", None, None)
            .await
            .unwrap_err(),
    );
    assert_eq!(status, 404);
    let log = c
        .audit(None, Some("face.candidates"), Some(&face), None)
        .await
        .unwrap();
    assert_eq!(log.len(), 2);
}

#[tokio::test]
async fn uploaded_videos_keep_their_name() {
    let (dir, c) = daemon().await;
    let Some(video) = two_person_video(dir.path(), 1, 2) else {
        eprintln!("skipped: ffmpeg not available");
        return;
    };
    let bytes = std::fs::read(&video).unwrap();
    let mut req = VideoRequest::new(VideoInput::from_bytes(&bytes));
    req.source_name = Some("lobby.avi".into());
    let job = c.recognize_video(&req).await.unwrap();
    assert_eq!(job.params["source"], "lobby.avi");
    let j = wait_job(&c, &job.id).await;
    assert_eq!(j.state, JobState::Succeeded);
    let faces = c.faces(None, true, None, None).await.unwrap();
    assert!(!faces.items.is_empty());
    assert!(faces.items.iter().all(|f| f.source.name == "lobby.avi"));
    let log = c
        .audit(None, Some("recognize_video"), Some(&job.id), None)
        .await
        .unwrap();
    assert_eq!(log[0].source, "lobby.avi");

    let job = c
        .recognize_video(&VideoRequest::new(VideoInput::from_bytes(&bytes)))
        .await
        .unwrap();
    assert_eq!(job.params["source"], "upload");
    wait_job(&c, &job.id).await;
}
