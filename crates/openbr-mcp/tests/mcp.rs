//! openbr-mcp as a child process over stdio, against a stub openbrd.

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::transport::TokioChildProcess;
use serde_json::{Value, json};

use openbrd::testing::{config, face_png, start_stub, two_person_video};

fn args(v: Value) -> serde_json::Map<String, Value> {
    v.as_object().cloned().unwrap()
}

fn structured(r: CallToolResult) -> Value {
    assert_ne!(r.is_error, Some(true), "{r:?}");
    r.structured_content.expect("structured content")
}

#[tokio::test]
async fn lists_tools_and_calls_them() {
    let dir = tempfile::tempdir().unwrap();
    let socket = start_stub(config(dir.path())).await.unwrap();
    let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_openbr-mcp"));
    cmd.arg("--socket")
        .arg(&socket)
        .args(["--operator", "mcp-test"]);
    let client = ().serve(TokioChildProcess::new(cmd).unwrap()).await.unwrap();

    let tools = client.list_all_tools().await.unwrap();
    let mut names: Vec<_> = tools.iter().map(|t| t.name.to_string()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "create_identity",
            "enroll_face_to_identity",
            "get_identity",
            "get_job_results",
            "list_galleries",
            "list_models",
            "recognize_image",
            "recognize_video",
            "review_match",
            "search_identities",
            "update_identity",
        ]
    );
    assert!(tools.iter().all(|t| t.output_schema.is_some()));

    let call = |name: &'static str, a: Value| {
        let client = &client;
        async move {
            client
                .call_tool(CallToolRequestParams::new(name).with_arguments(args(a)))
                .await
        }
    };

    let ada = structured(
        call(
            "create_identity",
            json!({"name": "Ada", "galleries": ["staff"], "metadata": {"dept": "math"}}),
        )
        .await
        .unwrap(),
    );
    let id = ada["id"].as_str().unwrap().to_string();
    let img = dir.path().join("ada.png");
    std::fs::write(&img, face_png(1, 0)).unwrap();
    let e = structured(
        call(
            "enroll_face_to_identity",
            json!({"identity_id": id, "path": img.to_str().unwrap()}),
        )
        .await
        .unwrap(),
    );
    assert_eq!(e["faces"], 1);
    assert!(e["pose"]["yaw"].is_number());

    let probe = dir.path().join("probe.png");
    std::fs::write(&probe, face_png(1, 4)).unwrap();
    let r = structured(
        call(
            "recognize_image",
            json!({"path": probe.to_str().unwrap(), "gallery": "staff"}),
        )
        .await
        .unwrap(),
    );
    let face = &r["faces"][0];
    assert_eq!(face["decision"], "match");
    assert_eq!(face["candidates"][0]["identity_id"], id.as_str());
    assert!(face["candidates"][0]["confidence"].as_f64().unwrap() > 0.5);
    assert!(face.get("landmarks").is_none(), "compact output");

    // Base64 input, and a stranger.
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(face_png(5, 0));
    let r = structured(
        call("recognize_image", json!({"base64": b64}))
            .await
            .unwrap(),
    );
    assert_eq!(r["faces"][0]["decision"], "no_match");
    let stranger = r["faces"][0]["face_id"].as_str().unwrap().to_string();

    let rv = structured(
        call("review_match", json!({"face_id": stranger, "identity_id": id, "decision": "reject", "note": "different person"}))
            .await
            .unwrap(),
    );
    assert_eq!(rv["decision"], "reject");
    assert!(rv.get("face_identity_id").is_none());

    let g = structured(call("list_galleries", json!({})).await.unwrap());
    assert_eq!(g["galleries"][0]["name"], "staff");
    let s = structured(
        call("search_identities", json!({"query": "ad"}))
            .await
            .unwrap(),
    );
    assert_eq!(s["total"], 1);
    let u = structured(
        call(
            "update_identity",
            json!({"identity_id": id, "tags": ["vip"]}),
        )
        .await
        .unwrap(),
    );
    assert_eq!(u["tags"], json!(["vip"]));
    let d = structured(
        call("get_identity", json!({"identity_id": id}))
            .await
            .unwrap(),
    );
    assert_eq!(d["faces"].as_array().unwrap().len(), 1);
    let m = structured(call("list_models", json!({})).await.unwrap());
    assert_eq!(m["loaded"], "stub + stub");

    // Bad input names the problem.
    let bad = call("recognize_image", json!({})).await.unwrap_err();
    assert!(bad.to_string().contains("path"), "{bad}");
    let missing = call("get_identity", json!({"identity_id": "idn_nope"}))
        .await
        .unwrap_err();
    assert!(missing.to_string().contains("not_found"), "{missing}");

    if let Some(video) = two_person_video(dir.path(), 1, 2) {
        let job = structured(
            call("recognize_video", json!({"path": video.to_str().unwrap()}))
                .await
                .unwrap(),
        );
        let job_id = job["job_id"].as_str().unwrap();
        let res = structured(
            call(
                "get_job_results",
                json!({"job_id": job_id, "wait_secs": 30}),
            )
            .await
            .unwrap(),
        );
        assert_eq!(res["state"], "succeeded", "{res}");
        let tracks = res["tracks"].as_array().unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0]["candidates"][0]["name"], "Ada");
        assert_eq!(tracks[0]["decision"], "match");
        let more = structured(
            call(
                "get_job_results",
                json!({"job_id": job_id, "after": res["next_after"]}),
            )
            .await
            .unwrap(),
        );
        assert!(more["tracks"].as_array().unwrap().is_empty());
    }

    client.cancel().await.unwrap();
}

#[test]
fn list_tools_flag() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_openbr-mcp"))
        .arg("--list-tools")
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 11);
}
