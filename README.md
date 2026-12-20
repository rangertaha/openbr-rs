# openbr-rs

[![Build](https://github.com/rangertaha/openbr-rs/actions/workflows/release.yml/badge.svg)](https://github.com/rangertaha/openbr-rs/actions/workflows/release.yml) [![Release](https://img.shields.io/github/v/release/rangertaha/openbr-rs)](https://github.com/rangertaha/openbr-rs/releases/latest) [![License: GPL v3+](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE) [![Rust 1.91+](https://img.shields.io/badge/rust-1.91%2B-orange.svg)](https://www.rust-lang.org)

Face recognition as a local Linux service, for human operators and AI agents. It finds faces in images, video files and camera streams, recommends who they are from the identities you enrolled, and keeps a review queue and an audit log.

Inspired by [OpenBR](https://github.com/biometrics/openbr) (Open Source Biometric Recognition, [openbiometrics.org](http://openbiometrics.org)). openbr-rs is written in Rust from scratch and does not use libopenbr.

## Responsible use

Face recognition identifies people. Only process images and video you have the right to process, with the consent or other lawful basis your local privacy law requires (GDPR, BIPA and similar laws treat face templates as biometric data). A match is a recommendation with a score, not proof: have a person review it (`openbr review`, or `review_match` for agents) before anyone acts on it. Scores are less reliable for children, close relatives, low-quality or turned faces, and groups the models saw less of in training. Every recognition query and identity change goes into the audit log.

* `openbrd`: a daemon on a Unix socket with an HTTP/JSON API under `/v1` and an OpenAPI 3.1 document
* `openbr`: the operator's command line, readable tables or `--json`
* `openbr-mcp`: an MCP server so agents can recognize faces, manage identities and record reviews
* `openbr-desktop`: a desktop app (Tauri, Svelte) for photos, video, streams, identities, the review queue, galleries, models, jobs and the audit log
* `openbr-api`: Rust types and an async client shared by the CLI, the MCP server and the desktop app
* Face detection (YuNet) and recognition (SFace) from OpenCV Zoo, run in pure Rust with [tract](https://github.com/sonos/tract); no C++ and no Python at run time
* Identities with external ids, tags and metadata; galleries (watchlists) that scope searches
* Results as top-k identities with similarity, calibrated confidence and a match, possible or no_match decision
* Video files and RTSP/HTTP streams through ffmpeg, with a tracker so one person gives one result
* Head pose (yaw, pitch, roll) and a quality score for every face
* Jobs for threshold calibration, prototype refresh and re-embedding with a new model
* systemd socket activation, `sd_notify`, hardened units and a Debian package

## Requirements

* Linux with systemd for the packaged service (openbrd also runs by hand)
* ffmpeg and ffprobe for video and streams (images work without them)
* [Rust](https://www.rust-lang.org/tools/install) 1.91 or newer to build from source

## Installation

From source:

```bash
git clone https://github.com/rangertaha/openbr-rs
cd openbr-rs
make build    # target/release/{openbrd,openbr,openbr-mcp}
make deb      # target/debian/openbr_0.1.0-1_amd64.deb, needs cargo-deb
```

The Debian package installs the three programs, the `openbrd.service` and `openbrd.socket` units, `/etc/openbr/openbrd.toml`, the man pages `openbr(1)`, `openbr-mcp(1)` and `openbrd(8)`, and bash, zsh and fish completions. Its postinst creates the `openbr` system user and group.

```bash
sudo dpkg -i target/debian/openbr_0.1.0-1_amd64.deb
sudo openbr model fetch                 # downloads the models into /var/lib/openbr/models
sudo systemctl enable --now openbrd.socket
sudo usermod -aG openbr "$USER"         # then log in again
openbr status
```

The socket is `/run/openbr/openbr.sock`, mode 0660, group `openbr`: members of the group can use the service and nobody else can. Programs and their state:

| Path | What |
|---|---|
| `/run/openbr/openbr.sock` | the API socket (`--socket`, `OPENBR_SOCKET`) |
| `/etc/openbr/openbrd.toml` | configuration, every key optional ([packaging/openbrd.toml](packaging/openbrd.toml)) |
| `/var/lib/openbr/openbr.db` | SQLite database: identities, faces, galleries, reviews, jobs, audit log |
| `/var/lib/openbr/models/` | the ONNX models |

Without systemd, run the daemon as yourself on any socket:

```bash
make run OPENBR_MODELS=~/openbr-models     # prints the OPENBR_SOCKET to export
openbr model fetch --dir ~/openbr-models
```

## Usage

The output below is from openbrd with the real models, on LFW images (see [Accuracy](#accuracy)) enrolled under made-up names; file names are shortened.

Create identities in a gallery and enroll faces. Each enrolled face gets a quality score and a head pose (yaw/pitch/roll in degrees):

```
$ openbr identity create "Alice Example" --external-id E-1001 --gallery lobby
ID                    NAME           EXTERNAL ID  FACES  GALLERIES  TAGS
idn_f95e2e0c8507542e  Alice Example  E-1001       0      lobby      -
$ openbr identity enroll idn_f95e2e0c8507542e alice-1.jpg alice-2.jpg alice-3.jpg
alice-1.jpg: face_ebc620eee16ff4b7 quality 0.57 pose +22/-11/-6
alice-2.jpg: face_57da97ac7527a0f0 quality 0.67 pose +12/-16/-8
alice-3.jpg: face_ea20e71b2dc3ea03 quality 0.51 pose -31/-8/-2
```

Recognize an image. Every face gets the closest identities, the cosine similarity, a calibrated confidence and a decision:

```
$ openbr recognize door.jpg --gallery lobby
250x250, 1 faces, model sface-2021dec, threshold 0.363
#  FACE                   BOX           YAW/PITCH/ROLL  QUALITY  DECISION  CANDIDATE      SCORE  CONF
1  face_069a383d3544a7f6  86,71 87x120  -8/-4/-1        0.69     match     Alice Example  0.806  1.00
                                                                 no_match  Carol Example  0.185  0.01
                                                                 no_match  Bob Example    0.160  0.01
```

Recognize a video file or stream (`rtsp://`, `http://`, `https://`). Faces are tracked across frames; each track ends with one result from its most frontal, sharpest face:

```
$ openbr recognize lobby.mp4 --gallery lobby --fps 2 -k 2
job job_be0366b02d8a2d5d (Ctrl-C cancels it)
started: 500x500 at 2 fps
00:00.0  track 1 appeared  pose -29/-12/+4  first guess match: Bob Example 0.681
00:05.0  track 2 appeared  pose -17/-7/-5  first guess no_match: Carol Example 0.217
00:00.0-00:02.5  track 1  match     Bob Example  score 0.826  conf 1.00  (6 detections, best at 00:02.5, face face_4c7d997634dbf3a7)
00:10.0  track 3 appeared  pose +22/-15/-15  first guess match: Alice Example 0.765
00:05.0-00:07.5  track 2  no_match  Bob Example  score 0.275  conf 0.10  (6 detections, best at 00:07.5, face face_eb36548a967e4d4a)
00:10.0-00:12.5  track 3  match     Alice Example  score 0.867  conf 1.00  (6 detections, best at 00:12.0, face face_b71e995447fd9912)
done: 26 frames, 4 tracks
```

With `--json` the same command prints one JSON event per line (NDJSON), and `--detach` returns the job id at once (`openbr job events ID --follow`).

Review the faces nobody is linked to, confirm or reject a match, and read the audit log:

```
$ openbr face ls --unassigned
$ openbr review face_4c7d997634dbf3a7 idn_50721ef72053d8fb --confirm --note "badge photo matches"
confirmed: face_4c7d997634dbf3a7 is idn_50721ef72053d8fb (rev_ed397b61408c6cf3)
$ openbr audit --action recognize
SEQ  TIME                      ACTION                  TARGET                WHO             CLIENT      SOURCE
13   2026-12-20T03:53:30.532Z  recognize               lobby                 coder uid 1000  openbr-cli  door.jpg
18   2026-12-20T03:53:31.212Z  recognize_video         job_be0366b02d8a2d5d  coder uid 1000  openbr-cli  /srv/video/lobby.mp4
19   2026-12-20T03:53:32.765Z  recognize_video.finish  job_be0366b02d8a2d5d  coder uid 1000  openbr-cli  /srv/video/lobby.mp4
```

Other commands: `openbr detect`, `openbr compare A B`, `openbr identity {ls,create,show,update,rm,merge,enroll,attach,detach}`, `openbr face {ls,show,rm,crop,source}`, `openbr gallery {ls,create,show,rm,add,remove,set}`, `openbr model {ls,fetch,activate,reload}`, `openbr job {ls,show,events,cancel,calibrate,prototypes,reembed}`. `openbr --help`, `man openbr`, and `openbr --completions bash|zsh|fish`. Exit status: 0 success, 1 error, 2 usage error, 3 openbrd not reachable.

## API

openbrd speaks HTTP/1.1 and JSON on its Unix socket. Every route is under `/v1`, and `GET /v1/openapi.json` returns the OpenAPI 3.1 description ([crates/openbrd/openapi.json](crates/openbrd/openapi.json)). Responses that stand alone carry `"schema_version": "1"`; fields may be added within a version, and anything renamed or removed bumps it.

```bash
curl -s --unix-socket /run/openbr/openbr.sock http://openbr/v1/health
curl -s --unix-socket /run/openbr/openbr.sock http://openbr/v1/recognize \
     -F image=@door.jpg -F gallery=lobby
curl -s --unix-socket /run/openbr/openbr.sock http://openbr/v1/recognize \
     -H 'content-type: application/json' -d '{"image": {"path": "/srv/openbr/inbox/door.jpg"}, "k": 3}'
```

| Area | Routes |
|---|---|
| Service | `GET /health`, `GET /openapi.json`, `GET /models`, `POST /models/reload`, `POST /models/{id}/activate` |
| Recognition | `POST /detect`, `POST /compare`, `POST /recognize`, `POST /recognize/video` |
| Identities | `GET,POST /identities`, `GET,PATCH,DELETE /identities/{id}`, `POST /identities/{id}/merge`, `POST /identities/{id}/enroll`, `POST /identities/{id}/faces`, `DELETE /identities/{id}/faces/{face}` |
| Faces | `GET /faces`, `GET,DELETE /faces/{id}`, `GET /faces/{id}/crop`, `GET /faces/{id}/source`, `GET /faces/{id}/candidates`, `POST /faces/{id}/review` |
| Galleries | `GET,POST /galleries`, `GET,PATCH,DELETE /galleries/{id}`, `POST /galleries/{id}/members`, `DELETE /galleries/{id}/members/{identity}` |
| Jobs | `GET,POST /jobs`, `GET /jobs/{id}`, `POST /jobs/{id}/cancel`, `GET /jobs/{id}/events` (`follow=true` streams NDJSON, or server-sent events with `Accept: text/event-stream`) |
| Audit | `GET /audit` |

Images come as multipart uploads, as base64 in JSON (`{"base64": "..."}`), or as a path the daemon can read (`{"path": "/abs/file.jpg"}`), limited to `allowed_paths` when that is set. Videos come as a path, a URL or base64. Requests are limited to `max_body_mib` (64 MiB) and decoded images to `max_image_pixels`. Errors are `{"error": {"code": "...", "message": "..."}}` with the HTTP status: 400 bad input, 403 path not allowed, 404, 409 conflict, 413 too large, 422 no face or pose rejected, 503 models not loaded.

The daemon records who asked: the caller's uid and pid from the socket (`SO_PEERCRED`), the client name from `X-Openbr-Client`, and the operator from `X-Openbr-Operator` (else the uid's user name). The Rust client in `openbr-api` sets them.

## Agents

`openbr-mcp` is an MCP server on stdin and stdout, and a client of openbrd. Add it to an MCP client's server list:

```json
{"mcpServers": {"openbr": {"command": "openbr-mcp", "args": ["--operator", "assistant"]}}}
```

The user it runs as must be in the `openbr` group. Its calls show up in the audit log with the client name `openbr-mcp`.

| Tool | Does |
|---|---|
| `recognize_image` | faces in an image (path or base64) with candidates, scores, confidence, decision, pose and quality |
| `recognize_video` | starts a video or stream job and returns its id |
| `get_job_results` | a job's state and finished tracks; can wait up to 60 s and page with `after` |
| `search_identities` | identities by name, external id or tag, optionally in a gallery |
| `get_identity` | an identity with its faces |
| `create_identity` | a new identity with external id, tags, metadata and galleries |
| `update_identity` | change name, external id, tags or metadata |
| `enroll_face_to_identity` | add the largest face of an image to an identity |
| `list_galleries` | galleries with member counts and thresholds |
| `review_match` | record a person's confirm or reject decision |
| `list_models` | models, licenses, which are active and loaded |

Results are structured JSON with output schemas (`openbr-mcp --list-tools` prints them). The server's instructions tell the agent to report confidence and leave the decision to a person.

## Desktop app

`apps/desktop` is a Tauri 2 app with a Svelte and TypeScript front end. Its Rust side talks to openbrd through `openbr-api` on the Unix socket; the web view never opens the socket. It runs as your user, so it needs the same `openbr` group membership as the CLI.

```bash
make desktop        # .deb and AppImage, needs npm and tauri-cli (cargo install tauri-cli)
make desktop-deb    # just the .deb
sudo dpkg -i apps/desktop/src-tauri/target/release/bundle/deb/openbr-desktop_0.1.0_amd64.deb
openbr-desktop
```

The socket comes from Settings, else `OPENBR_SOCKET`, else `/run/openbr/openbr.sock`, so `OPENBR_SOCKET=$PWD/target/run/openbr.sock openbr-desktop` uses the daemon from `make run`. Settings are kept in `~/.config/io.github.rangertaha.openbr/settings.json`.

| View | Does |
|---|---|
| Recognize | drop or open a photo or video, or enter a stream URL; pick the gallery, top k and fps. Photos show face boxes, landmarks, head pose and each face's candidates (identity, score, confidence, decision). Videos and streams show tracks on a timeline as they end, with the best frame of each; Esc cancels the job |
| Identities | search, create, edit, merge and delete; enroll photos (open or drop them), attach unlinked faces, detach faces; faces with their crops and the video sightings |
| Review | pending matches and unlinked faces with their candidates (`GET /v1/faces/{id}/candidates`); confirm, reject or assign from the keyboard |
| Galleries | create, describe, set thresholds, calibrate, add and remove members |
| Models and jobs | the registry, activate a model, fetch missing files (runs `openbr model fetch`), start calibration, prototype refresh and re-embed jobs, follow their progress, open a video job |
| Audit log | filter by action, target, operator, client and text; new entries come in live |
| Settings | socket, operator name, theme (system, light, dark), default gallery, top k and fps |

The status bar shows the daemon's version and health, the loaded models and the record counts, and a clear "not reachable" state with what to do when openbrd is down. Face crops and source frames come through an `openbr://` protocol served by the Rust side. Press `?` for the keyboard shortcuts: `Ctrl+1` to `Ctrl+7` switch views, `J`/`K` move, and in Review `C` confirms the top candidate, `1`-`9` a numbered one, `R` rejects and `A` assigns.

The screenshots use drawn test faces and the stub engine (`openbrd --engine stub`), not photos of people.

![Recognize: a photo with three faces, boxes, landmarks and candidates](docs/images/desktop-recognize.png)

![Recognize: a stream with tracks on the timeline and the best frame of each](docs/images/desktop-stream.png)

![Review queue](docs/images/desktop-review.png)

![Identities in the light theme](docs/images/desktop-identities.png)

## How recognition works

1. YuNet finds faces and 5 landmarks (eyes, nose tip, mouth corners). It runs at 640x640, so larger images are shrunk to fit, and faces under about 10 pixels are missed.
2. A least-squares similarity transform maps the landmarks onto the standard 112x112 template, and the face is warped to an aligned crop. The crop is stored, so faces can be re-embedded later without the source image.
3. SFace turns the crop into a 128-value embedding, normalized to unit length.
4. Search compares the embedding with every stored face of the candidate identities (and their prototypes) by cosine similarity, keeps each identity's best score, and returns the top k. The search is brute force, which stays fast up to tens of thousands of faces.
5. The decision uses the gallery's thresholds: `match` at or above the match threshold (0.363 for SFace until calibrated), `possible` above the lower bound, else `no_match`. Confidence is a logistic function of the score, fitted by calibration.

Video goes through `ffmpeg` at `fps` frames per second (2 by default). A tracker links detections across frames by box overlap (IoU) and embedding similarity, and ends a track after about 2 seconds without the face. Each finished track is recognized once, with its average embedding, and its best face (frontal, sharp, large) is stored with the frame for review.

### Head pose

Yaw, pitch and roll come from fitting the 5 landmarks to a generic 3D face with a scaled orthographic camera (a small least-squares solve, no extra model). Yaw is positive when the face turns toward the image's right, pitch positive when it tilts up, roll positive clockwise. It is an estimate from 5 points, not a true 3D measurement: expect a few degrees of error near frontal and more beyond 45 degrees of yaw. It feeds the quality score, picks the best face of a video track, and gates enrollment: faces past `max_enroll_yaw` (45) or `max_enroll_pitch` (35) are rejected unless the request sets `allow_turned`, or only warned about with `enroll_pose_policy = "warn"`.

### Retraining

openbr-rs does not train or fine-tune the neural networks. "Retraining" here means three jobs that adapt the system to your data, each with progress in `openbr job ls`:

* **Calibrate** (`openbr job calibrate GALLERY --fmr 0.001`): builds genuine pairs (faces of the same identity, and confirmed reviews) and impostor pairs (faces of different identities, and rejected reviews) from the gallery, sets the match threshold so the false match rate on those pairs is at most the target, sets the possible threshold at ten times that rate, and fits the confidence curve (Platt scaling). It needs at least 5 pairs of each kind, and its numbers are only as good as the labels: a few dozen identities with several faces each is a sensible minimum. Thresholds can also be set by hand with `openbr gallery set`.
* **Refresh prototypes** (`openbr job prototypes`): computes each identity's mean embedding from its faces and marks faces far from the rest as outliers (mislabelled or unusable), which then stop taking part in search. Nothing is deleted.
* **Re-embed** (`openbr model activate ID`, or `openbr job reembed`): after a recognizer change, embeds every stored aligned crop with the new model. Embeddings are tagged with their model, search only uses the active model's, and calibration done for the old model is ignored until you calibrate again.

Reviews feed calibration. Nothing changes on its own: calibration and prototype refresh run when you start them.

## Models

The models are not in the repository or the package. `openbr model fetch` downloads them from OpenCV Zoo at a pinned commit (`48b10fa`) and checks their SHA-256 before use; openbrd checks them again at start-up.

| Model | File | License | Source |
|---|---|---|---|
| YuNet face detector (2023mar) | `face_detection_yunet_2023mar.onnx`, 232,589 bytes | MIT, Copyright (c) 2020 Shiqi Yu | [opencv_zoo/models/face_detection_yunet](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet) |
| SFace face recognizer (2021dec) | `face_recognition_sface_2021dec.onnx`, 38,696,353 bytes | Apache-2.0 | [opencv_zoo/models/face_recognition_sface](https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface) |

Both run on tract, a pure Rust ONNX runtime; ONNX Runtime (`ort`) was not needed. InsightFace/ArcFace weights are not used because their license forbids commercial use.

## Accuracy

`make bench` runs the LFW verification protocol (`pairs.txt`: 10 folds of 300 same-person and 300 different-person pairs) with the active models. The threshold for each fold is chosen on the other nine. Where YuNet finds no face, the usual LFW face position is used instead. The dataset is not part of the repository; point `LFW_DIR` at it (default `~/datasets/lfw`).

| | |
|---|---|
| Accuracy | 98.82% +- 0.40% (threshold 0.311 +- 0.001) |
| Accuracy at the default threshold 0.363 | 98.58% |
| TAR at FAR = 1e-3 | 97.43% (3,000 impostor pairs, so this is a coarse estimate) |
| Images without a detected face | 67 of 7,701 |
| Time per image, one thread | decode 0.6 ms, detect 29.0 ms, align and embed 30.1 ms |

Measured on an Intel Core i7-8809G (3.1 GHz, 4 cores), Linux, Rust 1.100.1, release build, YuNet 2023mar and SFace 2021dec, December 2026. For comparison, OpenCV Zoo reports 99.40% on LFW for SFace with its own pipeline.

LFW is mostly frontal, well-lit adult faces of public figures, so real cameras will do worse. In the real-model test, two young siblings scored 0.426, above the default threshold: expect false matches between close relatives, and between children.

## Development

```bash
make check        # fmt-check, clippy -D warnings, tests, docs
make deny         # licenses, advisories and sources (cargo-deny)
make e2e-models OPENBR_MODELS=~/openbr-models OPENBR_TEST_IMAGES=~/faces
make bench OPENBR_MODELS=~/openbr-models
```

The tests need no network, no root and no models. The daemon, CLI and MCP tests start openbrd on a temporary socket with a stub engine that treats synthetic patterns as faces, and the video tests build a small clip with ffmpeg (skipped without it). Tests with the real models run only when `OPENBR_MODELS` is set. The desktop app in `apps/desktop` is not part of the Cargo workspace: it has its own lock file, `make desktop-check` runs its checks (svelte-check, vitest, clippy, and its Rust tests against a stub openbrd) and `make desktop-deny` its license checks.

```
crates/openbr-core   detection decoding, alignment, embeddings, pose, tracking, calibration, SQLite store, ffmpeg reader
crates/openbr-api    API types and the async Unix socket client
crates/openbrd       the daemon
crates/openbr        the operator CLI
crates/openbr-mcp    the MCP server
apps/desktop         the desktop app (Tauri, Svelte)
packaging/           systemd units, default config, Debian maintainer scripts
```

## TODO

* RPM package and static musl builds
* Approximate nearest-neighbor search for very large galleries
* Live table view for streams (the CLI prints events as lines)
* Pagination and filters on the audit log by operator and time range
* Per-identity thresholds, and calibration from video tracks
* GPU execution
* Export and import of identities and galleries

Changes are listed in [CHANGELOG.md](CHANGELOG.md).

## Credits

The ideas and names in openbr-rs, templates, galleries, enroll, compare and search, come from OpenBR, the Open Source Biometric Recognition project ([github.com/biometrics/openbr](https://github.com/biometrics/openbr), [openbiometrics.org](http://openbiometrics.org)). OpenBR is Copyright 2012 The MITRE Corporation, licensed under Apache-2.0, and was created by Josh Klontz, Brendan Klare, Scott Klum, Charles Otto and the OpenBR contributors. openbr-rs is an independent Rust implementation, contains no OpenBR code or data, and is not affiliated with or endorsed by MITRE or the OpenBR project.

```bibtex
@inproceedings{klontz2013open,
  title     = {Open Source Biometric Recognition},
  author    = {Klontz, Joshua C. and Klare, Brendan F. and Klum, Scott and Jain, Anil K. and Burge, Mark J.},
  booktitle = {IEEE International Conference on Biometrics: Theory, Applications and Systems (BTAS)},
  year      = {2013}
}
```

The models come from [OpenCV Zoo](https://github.com/opencv/opencv_zoo):

* YuNet, by Shiqi Yu and contributors (MIT). Wu, W., Peng, H., Yu, S. "YuNet: A Tiny Millisecond-level Face Detector", Machine Intelligence Research, 2023.
* SFace, by Yaoyao Zhong, Weihong Deng and colleagues, converted to ONNX by Chengrui Wang (Apache-2.0). Zhong, Y., Deng, W., et al. "SFace: Sigmoid-Constrained Hypersphere Loss for Robust Face Recognition", IEEE Transactions on Image Processing, 2021.

Inference runs on [tract](https://github.com/sonos/tract) by Sonos (MIT or Apache-2.0).

## License

Copyright (C) 2026 Rangertaha

This program is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version.

This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.

You should have received a copy of the GNU General Public License along with this program. If not, see <https://www.gnu.org/licenses/>.

The downloaded models keep their own licenses (MIT and Apache-2.0, above).
