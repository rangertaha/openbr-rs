//! The openbr binary against a stub daemon on a temporary socket.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use openbrd::testing::{config, face_png, spawn_stub, two_person_video};
use serde_json::Value;

struct Env {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let socket = spawn_stub(config(dir.path()));
    Env { dir, socket }
}

impl Env {
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_openbr"))
            .arg("--socket")
            .arg(&self.socket)
            .args(args)
            .env("OPENBR_OPERATOR", "cli-test")
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut a = vec!["--json"];
        a.extend_from_slice(args);
        serde_json::from_str(&self.ok(&a)).unwrap()
    }

    fn image(&self, person: u32, variant: u32) -> String {
        let p = self.dir.path().join(format!("p{person}v{variant}.png"));
        std::fs::write(&p, face_png(person, variant)).unwrap();
        p.to_string_lossy().into_owned()
    }
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn status_table_and_json() {
    let e = env();
    let out = e.ok(&["status"]);
    assert!(out.contains("engine: stub + stub"), "{out}");
    let v = e.json(&["status"]);
    assert_eq!(v["schema_version"], "1");
    assert_eq!(v["status"], "ok");
}

#[test]
fn enroll_recognize_review_audit() {
    let e = env();
    let ada = e.json(&[
        "identity",
        "create",
        "Ada Lovelace",
        "--external-id",
        "E-1",
        "--gallery",
        "staff",
        "--meta",
        "dept=math",
    ]);
    let id = ada["id"].as_str().unwrap().to_string();
    assert_eq!(ada["metadata"]["dept"], "math");
    let out = e.ok(&["identity", "enroll", &id, &e.image(1, 0), &e.image(1, 1)]);
    assert_eq!(out.matches("quality").count(), 2, "{out}");

    let table = e.ok(&["recognize", &e.image(1, 4), "--gallery", "staff"]);
    assert!(
        table.contains("CANDIDATE") && table.contains("Ada Lovelace") && table.contains("match"),
        "{table}"
    );
    let r = e.json(&["recognize", &e.image(7, 0)]);
    assert_eq!(r["faces"][0]["decision"], "no_match");
    let face = r["faces"][0]["face_id"].as_str().unwrap().to_string();

    let queue = e.ok(&["face", "ls", "--unassigned"]);
    assert!(queue.contains(&face));
    let out = e.ok(&["review", &face, &id, "--confirm", "--note", "same person"]);
    assert!(out.starts_with("confirmed"), "{out}");
    let shown = e.json(&["identity", "show", &id]);
    assert_eq!(shown["faces"].as_array().unwrap().len(), 3);

    let crop = e.dir.path().join("crop.png");
    e.ok(&["face", "crop", &face, "-o", path(&crop)]);
    assert_eq!(&std::fs::read(&crop).unwrap()[..4], b"\x89PNG");

    let log = e.json(&["audit", "--action", "face.review"]);
    assert_eq!(log[0]["operator"], "cli-test");
    assert_eq!(log[0]["client"], "openbr-cli");
    let all = e.ok(&["audit"]);
    assert!(
        all.contains("identity.create") && all.contains("recognize"),
        "{all}"
    );
}

#[test]
fn identity_and_gallery_management() {
    let e = env();
    let a = e.json(&["identity", "create", "A", "--tag", "x"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = e.json(&["identity", "create", "B"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    e.ok(&["gallery", "create", "door", "-d", "front door"]);
    e.ok(&["gallery", "add", "door", &a, &b]);
    let g = e.json(&["gallery", "show", "door"]);
    assert_eq!(g["gallery"]["members"], 2);
    e.ok(&["gallery", "set", "door", "--threshold", "0.95"]);
    assert!(e.ok(&["gallery", "ls"]).contains("0.950"));
    e.ok(&["gallery", "remove", "door", &b]);
    let up = e.json(&["identity", "update", &a, "--name", "Anne", "--tag", "y"]);
    assert_eq!(up["tags"], serde_json::json!(["y"]));
    let merged = e.json(&["identity", "merge", &a, &b]);
    assert_eq!(merged["name"], "Anne");
    let ls = e.ok(&["identity", "ls", "-q", "ann"]);
    assert!(ls.contains("Anne") && !ls.contains(&b), "{ls}");
    e.ok(&["identity", "rm", &a]);
    e.ok(&["gallery", "rm", "door"]);
    assert!(!e.ok(&["gallery", "ls"]).contains("door"));
}

#[test]
fn detect_compare_and_errors() {
    let e = env();
    let d = e.ok(&["detect", &e.image(1, 0)]);
    assert!(d.contains("1 faces"), "{d}");
    let c = e.json(&["compare", &e.image(1, 0), &e.image(1, 2)]);
    assert_eq!(c["decision"], "match");
    let o = e.run(&["identity", "show", "idn_missing"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("not_found"));
    let o = e.run(&["detect", "/nonexistent.png"]);
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn video_recognition_streams() {
    let e = env();
    let Some(video) = two_person_video(e.dir.path(), 1, 2) else {
        eprintln!("skipped: ffmpeg not available");
        return;
    };
    let id = e.json(&["identity", "create", "Ada"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    e.ok(&["identity", "enroll", &id, &e.image(1, 0)]);
    let out = e.ok(&["recognize", path(&video), "-k", "1"]);
    assert!(
        out.contains("track 1") && out.contains("Ada") && out.contains("done: 14 frames, 2 tracks"),
        "{out}"
    );
    let nd = e.ok(&["--json", "recognize", path(&video)]);
    let types: Vec<String> = nd
        .lines()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["event"]["type"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(types.first().unwrap(), "started");
    assert_eq!(types.last().unwrap(), "done");
    assert_eq!(types.iter().filter(|t| *t == "track").count(), 2);
    let jobs = e.json(&["job", "ls"]);
    assert_eq!(jobs.as_array().unwrap().len(), 2);
}

#[test]
fn jobs_and_models() {
    let e = env();
    let ls = e.ok(&["model", "ls"]);
    assert!(ls.contains("stub-v2") && ls.contains("recognizer"), "{ls}");
    let out = e.ok(&["job", "prototypes"]);
    assert!(out.starts_with("started refresh_prototypes job"), "{out}");
    let out = e.ok(&["model", "activate", "stub-v2"]);
    assert!(out.contains("re-embedding"), "{out}");
}

#[test]
fn daemon_down_exits_3() {
    let o = Command::new(env!("CARGO_BIN_EXE_openbr"))
        .args(["--socket", "/nonexistent/openbr.sock", "status"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&o.stderr).contains("is openbrd running?"));
}

#[test]
fn man_completions_version() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_openbr"))
            .args(args)
            .output()
            .unwrap()
    };
    let man = String::from_utf8(run(&["--man"]).stdout).unwrap();
    assert!(
        man.starts_with(".ie") || man.starts_with(".TH"),
        "{}",
        &man[..40]
    );
    assert!(man.contains("recognize") && man.contains("Exit status"));
    let bash = String::from_utf8(run(&["--completions", "bash"]).stdout).unwrap();
    assert!(bash.contains("openbr"));
    let v = String::from_utf8(run(&["--version"]).stdout).unwrap();
    assert!(v.contains("Inspired by OpenBR"));
    assert_eq!(run(&[]).status.code(), Some(2));
}
