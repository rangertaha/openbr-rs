# Changelog

All notable changes to this project are documented in this file. The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0]

### Added

- `openbrd`, a face recognition service on a Unix socket: HTTP/JSON API under `/v1` with an OpenAPI 3.1 document at `/v1/openapi.json`, systemd socket activation, `sd_notify`, graceful shutdown on SIGTERM and logs to stderr or journald.
- Face detection with YuNet and recognition with SFace (OpenCV Zoo), run in pure Rust on tract. `openbr model fetch` downloads them with pinned URLs and SHA-256 checks.
- Identities, faces, galleries (watchlists), operator reviews, jobs and an audit log in SQLite.
- Image recognition with top-k identities, similarity, calibrated confidence and a match/possible/no_match decision.
- Video file and stream recognition through ffmpeg, with a face tracker and results streamed as NDJSON or server-sent events.
- Head pose (yaw, pitch, roll) estimated from the 5 landmarks, pose-aware face quality and enrollment pose limits.
- Jobs: per-gallery threshold calibration, identity prototype refresh and re-embedding after a recognizer change.
- `openbr`, the operator command line client, with tables or `--json`, a man page and bash, zsh and fish completions.
- `openbr-mcp`, an MCP server over stdio with 11 tools for agents.
- `openbr-api`, the shared request and response types and an async Unix socket client.
- `openbr-desktop`, a Tauri desktop app for recognition in photos, videos and streams, identities, the review queue, galleries, models, jobs and the audit log (`make desktop`, `make desktop-deb`).
- `GET /v1/faces/{id}/candidates`: the closest identities to a stored face, from its stored embedding, for review.
- `source_name` on video requests, so uploaded videos keep their file name in the audit log and on their faces.
- Hardened systemd units, a default configuration and a Debian package (`make deb`).
- LFW benchmark (`make bench`, local only).

[0.1.0]: https://github.com/rangertaha/openbr-rs/releases/tag/v0.1.0
