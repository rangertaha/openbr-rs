//! The command glue against openbrd with the stub engine on a temporary
//! socket. No network, no models, no window.

use std::path::Path;

use openbr_api::client::Client;
use openbr_api::*;
use openbr_desktop::backend::{self, *};
use openbr_desktop::error::ErrorKind;
use openbr_desktop::settings::SocketSource;
use openbrd::testing::{blank_png, config, face_png, start_stub, two_person_video};
use serde_json::json;

async fn daemon() -> (tempfile::TempDir, Client) {
    let dir = tempfile::tempdir().unwrap();
    let socket = start_stub(config(dir.path())).await.unwrap();
    (dir, backend::client(&socket, "desk-tester"))
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> String {
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p.display().to_string()
}

async fn person(c: &Client, dir: &Path, name: &str, gallery: &str, person: u32) -> Identity {
    let i = c
        .create_identity(&NewIdentity {
            name: name.into(),
            galleries: vec![gallery.into()],
            metadata: json!({}),
            ..Default::default()
        })
        .await
        .unwrap();
    let files = [
        write(dir, &format!("{name}-0.png"), &face_png(person, 0)),
        write(dir, &format!("{name}-1.png"), &face_png(person, 1)),
    ];
    let out = enroll_files(c, &i.id, &files, false).await.unwrap();
    assert!(out.iter().all(|o| o.enrolled.is_some()));
    c.identity(&i.id).await.unwrap()
}

#[tokio::test]
async fn status_reports_reachable_and_unreachable() {
    let (_d, c) = daemon().await;
    let s = status(&c, SocketSource::Settings).await;
    assert!(s.reachable);
    assert_eq!(s.health.unwrap().engine.unwrap().recognizer, "stub");
    assert!(s.error.is_none());

    let down = backend::client(Path::new("/nonexistent/openbr.sock"), "");
    let s = status(&down, SocketSource::Default).await;
    assert!(!s.reachable);
    let e = s.error.unwrap();
    assert_eq!(e.kind, ErrorKind::Unreachable);
    assert!(e.message.contains("/nonexistent/openbr.sock"));
    let v = serde_json::to_value(&backend::status(&down, SocketSource::Environment).await).unwrap();
    assert_eq!(v["socket_source"], "environment");
}

#[tokio::test]
async fn recognize_a_photo_file() {
    let (d, c) = daemon().await;
    let ada = person(&c, d.path(), "Ada", "lobby", 1).await;
    person(&c, d.path(), "Bob", "other", 2).await;
    let photo = write(d.path(), "door.png", &face_png(1, 7));

    let opts = RecognizeOptions {
        gallery: "lobby".into(),
        k: Some(3),
        store: Some(true),
    };
    let r = recognize_file(&c, photo.as_ref(), &opts).await.unwrap();
    assert_eq!(r.name, "door.png");
    assert!(r.image.starts_with("data:image/png;base64,"));
    assert_eq!(r.result.gallery.as_deref(), Some("lobby"));
    let f = &r.result.faces[0];
    assert_eq!(f.decision, Decision::Match);
    assert_eq!(f.candidates.len(), 1, "only the lobby gallery");
    assert_eq!(f.candidates[0].identity_id, ada.id);
    assert!(f.face_id.is_some());

    let e = recognize_file(&c, d.path().join("missing.jpg").as_ref(), &opts)
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Io);

    let log = audit(
        &c,
        &AuditFilter {
            action: "recognize".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].client, CLIENT_NAME);
    assert_eq!(log[0].operator, "desk-tester");
    assert_eq!(log[0].source, "door.png");
}

#[tokio::test]
async fn enroll_keeps_going_past_bad_files() {
    let (d, c) = daemon().await;
    let i = c
        .create_identity(&NewIdentity {
            name: "Cy".into(),
            metadata: json!({}),
            ..Default::default()
        })
        .await
        .unwrap();
    let files = vec![
        write(d.path(), "a.png", &face_png(3, 0)),
        write(d.path(), "blank.png", &blank_png()),
        d.path().join("nope.png").display().to_string(),
        write(d.path(), "b.png", &face_png(3, 2)),
    ];
    let out = enroll_files(&c, &i.id, &files, false).await.unwrap();
    assert_eq!(out.len(), 4);
    assert!(out[0].enrolled.is_some() && out[3].enrolled.is_some());
    let no_face = out[1].error.as_ref().unwrap();
    assert_eq!((no_face.kind, no_face.status), (ErrorKind::Api, Some(422)));
    assert_eq!(out[2].error.as_ref().unwrap().kind, ErrorKind::Io);

    let detail = identity_detail(&c, &i.id, 50).await.unwrap();
    assert_eq!(detail.identity.faces, 2);
    assert_eq!(detail.faces.len(), 2);
    assert_eq!(detail.total_faces, 2);
    assert_eq!(detail.faces[0].source.kind, "image");

    let down = backend::client(Path::new("/nonexistent/openbr.sock"), "");
    let e = enroll_files(&down, &i.id, &files[..1], false)
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unreachable);
}

#[tokio::test]
async fn review_queue_and_assign() {
    let (d, c) = daemon().await;
    let ada = person(&c, d.path(), "Ada", "lobby", 1).await;
    person(&c, d.path(), "Bob", "lobby", 2).await;
    for (name, p) in [("seen-ada.png", 1), ("stranger.png", 9)] {
        let f = write(d.path(), name, &face_png(p, 5));
        recognize_file(&c, f.as_ref(), &RecognizeOptions::default())
            .await
            .unwrap();
    }

    let q = review_queue(&c, Some("lobby"), 2, 10, 0).await.unwrap();
    assert_eq!(q.total, 2);
    assert_eq!(q.items.len(), 2);
    let pending: Vec<_> = q
        .items
        .iter()
        .filter(|it| it.candidates.decision == Decision::Match)
        .collect();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].face.source.name, "seen-ada.png");
    assert_eq!(pending[0].candidates.candidates[0].identity_id, ada.id);
    assert_eq!(pending[0].candidates.candidates.len(), 2);

    let face = pending[0].face.id.clone();
    let r = assign(&c, &face, &ada.id, "badge photo").await.unwrap();
    assert_eq!(r.face.identity_id.as_deref(), Some(ada.id.as_str()));
    assert_eq!(r.review.operator, "desk-tester");

    let q = review_queue(&c, None, 3, 10, 0).await.unwrap();
    assert_eq!(q.total, 1);
    assert_eq!(q.items[0].face.source.name, "stranger.png");
    assert_eq!(q.items[0].candidates.decision, Decision::NoMatch);

    let crop = media(&c, "crop", &face).await.unwrap();
    assert_eq!(image_mime(&crop), "image/png");
    let src = media(&c, "source", &face).await.unwrap();
    assert_eq!(image_mime(&src), "image/png");
    let e = media(&c, "crop", "face_missing").await.unwrap_err();
    assert_eq!(e.status, Some(404));
}

#[tokio::test]
async fn video_events_reach_the_sink() {
    let (d, c) = daemon().await;
    let ada = person(&c, d.path(), "Ada", "lobby", 1).await;
    let Some(video) = two_person_video(d.path(), 1, 2) else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let opts = VideoOptions {
        gallery: "lobby".into(),
        fps: Some(2.0),
        ..Default::default()
    };
    let src = VideoSource::File(video.display().to_string());
    let job = start_video(&c, &src, &opts).await.unwrap();
    assert_eq!(job.kind, "recognize_video");
    assert_eq!(job.params["source"], "two.avi");

    let mut events = Vec::new();
    follow(&c, &job.id, 0, |ev| {
        events.push(ev.event);
        true
    })
    .await
    .unwrap();
    let kinds: Vec<&str> = events.iter().filter_map(|e| e["type"].as_str()).collect();
    assert_eq!(kinds.first(), Some(&"started"));
    assert_eq!(kinds.last(), Some(&"done"));
    let tracks: Vec<TrackResult> = events
        .iter()
        .filter(|e| e["type"] == "track")
        .map(|e| serde_json::from_value(e.clone()).unwrap())
        .collect();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].candidates[0].identity_id, ada.id);
    assert!(tracks[0].face_id.is_some());

    // A follower that stops early does not error.
    let mut n = 0;
    follow(&c, &job.id, 0, |_| {
        n += 1;
        false
    })
    .await
    .unwrap();
    assert_eq!(n, 1);

    let e = start_video(&c, &VideoSource::Url("ftp://cam/1".into()), &opts)
        .await
        .unwrap_err();
    assert!(e.message.contains("rtsp://"));
}

#[tokio::test]
async fn small_videos_upload_large_ones_go_by_path() {
    let d = tempfile::tempdir().unwrap();
    let small = write(d.path(), "small.avi", b"RIFF....AVI ");
    let (input, name) = video_input(&VideoSource::File(small)).await.unwrap();
    assert!(matches!(input, VideoInput::Base64(_)));
    assert_eq!(name, "small.avi");

    let big = d.path().join("big.mp4");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(MAX_VIDEO_UPLOAD + 1).unwrap();
    let (input, _) = video_input(&VideoSource::File(big.display().to_string()))
        .await
        .unwrap();
    let real = std::fs::canonicalize(&big).unwrap();
    assert_eq!(input, VideoInput::Path(real.display().to_string()));

    let e = video_input(&VideoSource::File(d.path().display().to_string()))
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Io);
}

#[cfg(unix)]
#[tokio::test]
async fn model_fetch_runs_the_cli() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let prog = d.path().join("openbr");
    std::fs::write(
        &prog,
        "#!/bin/sh\necho \"args: $*\"\necho 'mkdir: Permission denied' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = fetch_models(&prog, Path::new("/tmp/x.sock"), "/var/lib/openbr/models")
        .await
        .unwrap();
    assert!(!out.ok);
    assert!(
        out.output
            .contains("args: --socket /tmp/x.sock model fetch --dir /var/lib/openbr/models")
    );
    assert!(out.output.contains("sudo openbr model fetch"));

    let e = fetch_models(&d.path().join("missing"), Path::new("/x"), "/y")
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Io);
}
