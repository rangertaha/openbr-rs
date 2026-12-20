mod cli;
mod fetch;
mod output;

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, anyhow, bail};
use clap::{CommandFactory, Parser};
use openbr_api::client::{Client, ClientError};
use openbr_api::*;
use serde_json::{Map, Value};

use cli::*;
use output::{bbox, candidate, json, ms, or_dash, pose, table};

const VIDEO_EXTENSIONS: [&str; 10] = [
    "mp4", "mkv", "avi", "mov", "webm", "m4v", "mpg", "mpeg", "ts", "wmv",
];

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.man {
        let man = clap_mangen::Man::new(Cli::command());
        return match man.render(&mut std::io::stdout()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if let Some(shell) = cli.completions {
        clap_complete::generate(shell, &mut Cli::command(), "openbr", &mut std::io::stdout());
        return ExitCode::SUCCESS;
    }
    let Some(command) = cli.command else {
        let _ = Cli::command().print_help();
        return ExitCode::from(2);
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("openbr: {e}");
            return ExitCode::FAILURE;
        }
    };
    let operator = cli
        .operator
        .clone()
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_default();
    let client = Client::new(&cli.socket)
        .with_client_name("openbr-cli")
        .with_operator(&operator);
    let ctx = Ctx {
        client,
        json: cli.json,
    };
    match runtime.block_on(run(&ctx, command)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if let Some(ce) = e.downcast_ref::<ClientError>()
                && ce.is_unreachable()
            {
                eprintln!("openbr: {ce}");
                eprintln!(
                    "openbr: is openbrd running? Try `systemctl status openbrd.socket`, or pass --socket. \
                     Your user must be in the openbr group to use the system socket."
                );
                return ExitCode::from(3);
            }
            if let Some(ClientError::Api { code, message, .. }) = e.downcast_ref::<ClientError>() {
                eprintln!("openbr: {message} ({code})");
            } else {
                eprintln!("openbr: {e:#}");
            }
            ExitCode::FAILURE
        }
    }
}

struct Ctx {
    client: Client,
    json: bool,
}

fn read_image(path: &Path, by_path: bool) -> anyhow::Result<ImageInput> {
    if by_path {
        let abs = path
            .canonicalize()
            .with_context(|| format!("{}", path.display()))?;
        return Ok(ImageInput::Path(abs.to_string_lossy().into_owned()));
    }
    let bytes = std::fs::read(path).with_context(|| format!("{}", path.display()))?;
    Ok(ImageInput::from_bytes(&bytes))
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

fn parse_meta(pairs: &[String]) -> anyhow::Result<Value> {
    let mut m = Map::new();
    for p in pairs {
        let (k, v) = p
            .split_once('=')
            .ok_or_else(|| anyhow!("metadata must be KEY=VALUE, got {p:?}"))?;
        let v = serde_json::from_str::<Value>(v).unwrap_or_else(|_| Value::String(v.to_string()));
        m.insert(k.to_string(), v);
    }
    Ok(Value::Object(m))
}

fn is_video(input: &str, forced: bool) -> bool {
    forced
        || input.contains("://")
        || Path::new(input)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| VIDEO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

async fn run(ctx: &Ctx, command: Command) -> anyhow::Result<()> {
    let c = &ctx.client;
    match command {
        Command::Status => {
            let h = c.health().await?;
            if ctx.json {
                {
                    json(&h);
                    return Ok(());
                }
            }
            println!(
                "openbrd {} on {}: {}",
                h.version,
                c.socket().display(),
                h.status
            );
            match &h.engine {
                Some(e) => println!(
                    "engine: {} + {} ({} values, threshold {})",
                    e.detector, e.recognizer, e.dim, e.match_threshold
                ),
                None => println!(
                    "engine: not loaded ({})",
                    or_dash(h.engine_error.as_deref())
                ),
            }
            let n = h.counts;
            println!(
                "identities {}, faces {} ({} unassigned), galleries {}, active jobs {}, up {}s",
                n.identities,
                n.faces,
                n.unassigned_faces,
                n.galleries,
                n.active_jobs,
                h.uptime_secs
            );
        }
        Command::Recognize(a) => recognize(ctx, a).await?,
        Command::Detect { image, path } => {
            let r = c
                .detect(&DetectRequest {
                    image: read_image(&image, path)?,
                })
                .await?;
            if ctx.json {
                {
                    json(&r);
                    return Ok(());
                }
            }
            let rows: Vec<Vec<String>> = r
                .faces
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    vec![
                        (i + 1).to_string(),
                        bbox(f),
                        format!("{:.3}", f.score),
                        pose(f.pose),
                    ]
                })
                .collect();
            println!("{}x{}, {} faces", r.width, r.height, r.faces.len());
            table(&["#", "BOX", "SCORE", "YAW/PITCH/ROLL"], &rows);
        }
        Command::Compare { a, b } => {
            let r = c
                .compare(&CompareRequest {
                    a: read_image(&a, false)?,
                    b: read_image(&b, false)?,
                })
                .await?;
            if ctx.json {
                {
                    json(&r);
                    return Ok(());
                }
            }
            println!(
                "score {:.3}, confidence {:.2}: {}",
                r.score, r.confidence, r.decision
            );
        }
        Command::Identity(cmd) => identity(ctx, cmd).await?,
        Command::Face(cmd) => face(ctx, cmd).await?,
        Command::Gallery(cmd) => gallery(ctx, cmd).await?,
        Command::Model(cmd) => model(ctx, cmd).await?,
        Command::Job(cmd) => job(ctx, cmd).await?,
        Command::Review {
            face,
            identity,
            confirm,
            reject: _,
            note,
        } => {
            let decision = if confirm {
                ReviewDecision::Confirm
            } else {
                ReviewDecision::Reject
            };
            let r = c
                .review(
                    &face,
                    &ReviewRequest {
                        identity_id: identity,
                        decision,
                        note,
                    },
                )
                .await?;
            if ctx.json {
                {
                    json(&r);
                    return Ok(());
                }
            }
            let verb = if confirm { "confirmed" } else { "rejected" };
            println!(
                "{verb}: {} is {}{} ({})",
                r.review.face_id,
                if confirm { "" } else { "not " },
                r.review.identity_id,
                r.review.id
            );
        }
        Command::Audit {
            after,
            action,
            target,
            limit,
        } => {
            let log = c
                .audit(after, action.as_deref(), target.as_deref(), Some(limit))
                .await?;
            if ctx.json {
                {
                    json(&log);
                    return Ok(());
                }
            }
            let rows: Vec<Vec<String>> = log
                .iter()
                .map(|e| {
                    vec![
                        e.seq.to_string(),
                        e.time.clone(),
                        e.action.clone(),
                        or_dash(Some(&e.target)),
                        format!(
                            "{} {}",
                            or_dash(Some(&e.operator)),
                            e.uid.map(|u| format!("uid {u}")).unwrap_or_default()
                        )
                        .trim()
                        .to_string(),
                        or_dash(Some(&e.client)),
                        or_dash(Some(&e.source)),
                    ]
                })
                .collect();
            table(
                &["SEQ", "TIME", "ACTION", "TARGET", "WHO", "CLIENT", "SOURCE"],
                &rows,
            );
        }
    }
    Ok(())
}

async fn recognize(ctx: &Ctx, a: RecognizeArgs) -> anyhow::Result<()> {
    let c = &ctx.client;
    if !is_video(&a.input, a.video) {
        let p = Path::new(&a.input);
        let mut req = RecognizeRequest::new(read_image(p, a.path)?);
        req.gallery = a.gallery;
        req.k = a.k;
        req.store = !a.no_store;
        req.source_name = file_name(p);
        let r = c.recognize(&req).await?;
        if ctx.json {
            {
                json(&r);
                return Ok(());
            }
        }
        println!(
            "{}x{}, {} faces, model {}, threshold {:.3}{}",
            r.width,
            r.height,
            r.faces.len(),
            r.model,
            r.thresholds.threshold,
            if r.thresholds.calibrated {
                " (calibrated)"
            } else {
                ""
            }
        );
        let mut rows = Vec::new();
        for (i, f) in r.faces.iter().enumerate() {
            let (name, score, conf) = candidate(f.candidates.first());
            rows.push(vec![
                (i + 1).to_string(),
                or_dash(f.face_id.as_deref()),
                bbox(&f.face),
                pose(f.face.pose),
                format!("{:.2}", f.quality),
                f.decision.to_string(),
                name,
                score,
                conf,
            ]);
            for other in f.candidates.iter().skip(1) {
                let (name, score, conf) = candidate(Some(other));
                rows.push(vec![
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    other.decision.to_string(),
                    name,
                    score,
                    conf,
                ]);
            }
        }
        table(
            &[
                "#",
                "FACE",
                "BOX",
                "YAW/PITCH/ROLL",
                "QUALITY",
                "DECISION",
                "CANDIDATE",
                "SCORE",
                "CONF",
            ],
            &rows,
        );
        return Ok(());
    }
    let video = if a.input.contains("://") {
        VideoInput::Url(a.input.clone())
    } else if a.upload {
        VideoInput::from_bytes(&std::fs::read(&a.input).with_context(|| a.input.clone())?)
    } else {
        let abs = Path::new(&a.input)
            .canonicalize()
            .with_context(|| a.input.clone())?;
        VideoInput::Path(abs.to_string_lossy().into_owned())
    };
    let mut req = VideoRequest::new(video);
    req.gallery = a.gallery;
    req.k = a.k;
    req.fps = a.fps;
    req.max_frames = a.max_frames;
    req.store = !a.no_store;
    let job = c.recognize_video(&req).await?;
    if a.detach {
        if ctx.json {
            {
                json(&job);
                return Ok(());
            }
        }
        println!("{}", job.id);
        return Ok(());
    }
    if !ctx.json {
        println!("job {} (Ctrl-C cancels it)", job.id);
    }
    let follow = c.follow_job(&job.id, 0, |e| {
        print_event(ctx.json, &e);
        true
    });
    tokio::select! {
        r = follow => r?,
        _ = tokio::signal::ctrl_c() => {
            let _ = c.cancel_job(&job.id).await;
            eprintln!("openbr: cancelled {}", job.id);
            std::process::exit(130);
        }
    }
    let j = c.job(&job.id).await?;
    if j.state == JobState::Failed {
        bail!("job {} failed: {}", j.id, j.error.unwrap_or_default());
    }
    Ok(())
}

fn print_event(as_json: bool, e: &JobEvent) {
    let mut out = std::io::stdout().lock();
    if as_json {
        let _ = writeln!(out, "{}", serde_json::to_string(e).unwrap_or_default());
        let _ = out.flush();
        return;
    }
    let Ok(ev) = serde_json::from_value::<VideoEvent>(e.event.clone()) else {
        let _ = writeln!(out, "{}", e.event);
        return;
    };
    let line = match ev {
        VideoEvent::Started { width, height, fps } => {
            format!("started: {width}x{height} at {fps} fps")
        }
        VideoEvent::TrackStarted {
            track,
            ms: t,
            face,
            candidates,
            decision,
        } => {
            let (name, score, _) = candidate(candidates.first());
            format!(
                "{}  track {track} appeared  pose {}  first guess {decision}: {name} {score}",
                ms(t),
                pose(face.pose)
            )
        }
        VideoEvent::Track(t) => {
            let (name, score, conf) = candidate(t.candidates.first());
            format!(
                "{}-{}  track {}  {:<8}  {name}  score {score}  conf {conf}  ({} detections, best at {}, face {})",
                ms(t.first_ms),
                ms(t.last_ms),
                t.track,
                t.decision.to_string(),
                t.detections,
                ms(t.best_ms),
                or_dash(t.face_id.as_deref())
            )
        }
        VideoEvent::Progress {
            frames,
            ms: t,
            active_tracks,
        } => format!("{}  {frames} frames, {active_tracks} open tracks", ms(t)),
        VideoEvent::Done {
            frames,
            tracks,
            cancelled,
        } => format!(
            "{}: {frames} frames, {tracks} tracks",
            if cancelled { "cancelled" } else { "done" }
        ),
        VideoEvent::Error { error } => format!("error: {error}"),
    };
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn identity_rows(items: &[Identity]) -> Vec<Vec<String>> {
    items
        .iter()
        .map(|i| {
            vec![
                i.id.clone(),
                i.name.clone(),
                or_dash(i.external_id.as_deref()),
                i.faces.to_string(),
                or_dash(Some(&i.galleries.join(","))),
                or_dash(Some(&i.tags.join(","))),
            ]
        })
        .collect()
}

fn face_rows(items: &[Face]) -> Vec<Vec<String>> {
    items
        .iter()
        .map(|f| {
            let when = match f.source.timestamp_ms {
                Some(t) => format!("{} @{}", f.source.name, ms(t)),
                None => f.source.name.clone(),
            };
            vec![
                f.id.clone(),
                or_dash(f.identity_name.as_deref()),
                when,
                format!("{:.2}", f.quality),
                pose(f.pose),
                f.models.join(","),
                f.created.clone(),
            ]
        })
        .collect()
}

const FACE_HEADERS: [&str; 7] = [
    "FACE",
    "IDENTITY",
    "SOURCE",
    "QUALITY",
    "YAW/PITCH/ROLL",
    "MODELS",
    "CREATED",
];
const IDENTITY_HEADERS: [&str; 6] = ["ID", "NAME", "EXTERNAL ID", "FACES", "GALLERIES", "TAGS"];

async fn identity(ctx: &Ctx, cmd: IdentityCmd) -> anyhow::Result<()> {
    let c = &ctx.client;
    let show = |i: &Identity| {
        if ctx.json {
            json(i);
        } else {
            table(&IDENTITY_HEADERS, &identity_rows(std::slice::from_ref(i)));
        }
    };
    match cmd {
        IdentityCmd::Ls {
            query,
            gallery,
            limit,
        } => {
            let page = c
                .identities(query.as_deref(), gallery.as_deref(), Some(limit), None)
                .await?;
            if ctx.json {
                {
                    json(&page);
                    return Ok(());
                }
            }
            table(&IDENTITY_HEADERS, &identity_rows(&page.items));
            if page.total > page.items.len() as u64 {
                println!("({} of {})", page.items.len(), page.total);
            }
        }
        IdentityCmd::Create {
            name,
            external_id,
            tags,
            meta,
            galleries,
        } => {
            let i = c
                .create_identity(&NewIdentity {
                    name,
                    external_id,
                    metadata: parse_meta(&meta)?,
                    tags,
                    galleries,
                })
                .await?;
            show(&i);
        }
        IdentityCmd::Show { id } => {
            let i = c.identity(&id).await?;
            let faces = c.faces(Some(&id), false, Some(1000), None).await?;
            if ctx.json {
                json(&serde_json::json!({"identity": i, "faces": faces.items}));
                return Ok(());
            }
            table(&IDENTITY_HEADERS, &identity_rows(std::slice::from_ref(&i)));
            if i.metadata.as_object().is_some_and(|m| !m.is_empty()) {
                println!("metadata: {}", i.metadata);
            }
            println!();
            table(&FACE_HEADERS, &face_rows(&faces.items));
        }
        IdentityCmd::Update {
            id,
            name,
            external_id,
            tags,
            meta,
        } => {
            let metadata = meta.as_deref().map(parse_meta).transpose()?;
            let i = c
                .update_identity(
                    &id,
                    &IdentityPatch {
                        name,
                        external_id,
                        metadata,
                        tags,
                    },
                )
                .await?;
            show(&i);
        }
        IdentityCmd::Rm { id } => {
            let i = c.delete_identity(&id).await?;
            if ctx.json {
                {
                    json(&i);
                    return Ok(());
                }
            }
            println!(
                "deleted {} ({}); {} faces are now unassigned",
                i.id, i.name, i.faces
            );
        }
        IdentityCmd::Merge { into, from } => show(&c.merge_identities(&into, &from).await?),
        IdentityCmd::Enroll {
            id,
            images,
            path,
            allow_turned,
        } => {
            let mut results = Vec::new();
            let mut failed = 0;
            for img in &images {
                let req = EnrollRequest {
                    image: read_image(img, path)?,
                    source_name: file_name(img),
                    allow_turned,
                };
                match c.enroll(&id, &req).await {
                    Ok(r) => {
                        if !ctx.json {
                            println!(
                                "{}: {} quality {:.2} pose {}",
                                img.display(),
                                r.face.id,
                                r.face.quality,
                                pose(r.face.pose)
                            );
                            for w in &r.warnings {
                                println!("  warning: {w}");
                            }
                        }
                        results.push(serde_json::to_value(&r)?);
                    }
                    Err(ClientError::Api { message, code, .. }) => {
                        failed += 1;
                        eprintln!("openbr: {}: {message} ({code})", img.display());
                        results.push(
                            serde_json::json!({"image": img, "error": message, "code": code}),
                        );
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            if ctx.json {
                json(&results);
            }
            if failed > 0 {
                bail!("{failed} of {} images not enrolled", images.len());
            }
        }
        IdentityCmd::Attach { id, faces } => show(&c.attach_faces(&id, &faces).await?),
        IdentityCmd::Detach { id, face } => show(&c.detach_face(&id, &face).await?),
    }
    Ok(())
}

async fn face(ctx: &Ctx, cmd: FaceCmd) -> anyhow::Result<()> {
    let c = &ctx.client;
    match cmd {
        FaceCmd::Ls {
            unassigned,
            identity,
            limit,
        } => {
            let page = c
                .faces(identity.as_deref(), unassigned, Some(limit), None)
                .await?;
            if ctx.json {
                {
                    json(&page);
                    return Ok(());
                }
            }
            table(&FACE_HEADERS, &face_rows(&page.items));
            if page.total > page.items.len() as u64 {
                println!("({} of {})", page.items.len(), page.total);
            }
        }
        FaceCmd::Show { id } => {
            let f = c.face(&id).await?;
            if ctx.json {
                {
                    json(&f);
                    return Ok(());
                }
            }
            table(&FACE_HEADERS, &face_rows(std::slice::from_ref(&f)));
        }
        FaceCmd::Rm { id } => {
            let f = c.delete_face(&id).await?;
            if ctx.json {
                {
                    json(&f);
                    return Ok(());
                }
            }
            println!("deleted {}", f.id);
        }
        FaceCmd::Crop { id, output } => {
            let b = c.face_crop(&id).await?;
            std::fs::write(&output, &b).with_context(|| output.display().to_string())?;
            if !ctx.json {
                println!("wrote {} ({} bytes)", output.display(), b.len());
            }
        }
        FaceCmd::Source { id, output } => {
            let b = c.face_source(&id).await?;
            std::fs::write(&output, &b).with_context(|| output.display().to_string())?;
            if !ctx.json {
                println!("wrote {} ({} bytes)", output.display(), b.len());
            }
        }
    }
    Ok(())
}

fn gallery_rows(items: &[Gallery]) -> Vec<Vec<String>> {
    items
        .iter()
        .map(|g| {
            vec![
                g.name.clone(),
                g.id.clone(),
                g.members.to_string(),
                format!("{:.3}", g.thresholds.threshold),
                format!("{:.3}", g.thresholds.possible),
                if g.thresholds.calibrated { "yes" } else { "no" }.into(),
                or_dash(Some(&g.description)),
            ]
        })
        .collect()
}

const GALLERY_HEADERS: [&str; 7] = [
    "NAME",
    "ID",
    "MEMBERS",
    "THRESHOLD",
    "POSSIBLE",
    "CALIBRATED",
    "DESCRIPTION",
];

async fn gallery(ctx: &Ctx, cmd: GalleryCmd) -> anyhow::Result<()> {
    let c = &ctx.client;
    let show = |g: &Gallery| {
        if ctx.json {
            json(g);
        } else {
            table(&GALLERY_HEADERS, &gallery_rows(std::slice::from_ref(g)));
        }
    };
    match cmd {
        GalleryCmd::Ls => {
            let gs = c.galleries().await?;
            if ctx.json {
                {
                    json(&gs);
                    return Ok(());
                }
            }
            table(&GALLERY_HEADERS, &gallery_rows(&gs));
        }
        GalleryCmd::Create { name, description } => {
            show(&c.create_gallery(&NewGallery { name, description }).await?)
        }
        GalleryCmd::Show { gallery } => {
            let g = c.gallery(&gallery).await?;
            let members = c.identities(None, Some(&g.id), Some(1000), None).await?;
            if ctx.json {
                json(&serde_json::json!({"gallery": g, "members": members.items}));
                return Ok(());
            }
            show(&g);
            if let Some(cal) = &g.calibration {
                println!("calibration: {cal}");
            }
            println!();
            table(&IDENTITY_HEADERS, &identity_rows(&members.items));
        }
        GalleryCmd::Rm { gallery } => {
            let g = c.delete_gallery(&gallery).await?;
            if ctx.json {
                {
                    json(&g);
                    return Ok(());
                }
            }
            println!(
                "deleted gallery {} ({} members kept as identities)",
                g.name, g.members
            );
        }
        GalleryCmd::Add {
            gallery,
            identities,
        } => show(&c.add_members(&gallery, &identities).await?),
        GalleryCmd::Remove { gallery, identity } => {
            show(&c.remove_member(&gallery, &identity).await?)
        }
        GalleryCmd::Set {
            gallery,
            description,
            threshold,
            possible,
        } => {
            show(
                &c.update_gallery(
                    &gallery,
                    &GalleryPatch {
                        description,
                        threshold,
                        possible,
                    },
                )
                .await?,
            );
        }
    }
    Ok(())
}

async fn model(ctx: &Ctx, cmd: ModelCmd) -> anyhow::Result<()> {
    let c = &ctx.client;
    match cmd {
        ModelCmd::Ls => {
            let m = c.models().await?;
            if ctx.json {
                {
                    json(&m);
                    return Ok(());
                }
            }
            let rows: Vec<Vec<String>> = m
                .models
                .iter()
                .map(|m| {
                    vec![
                        m.id.clone(),
                        m.role.clone(),
                        if m.active { "yes" } else { "no" }.into(),
                        if m.present { "yes" } else { "no" }.into(),
                        m.license.clone(),
                        or_dash(Some(&m.source)),
                    ]
                })
                .collect();
            table(
                &["ID", "ROLE", "ACTIVE", "PRESENT", "LICENSE", "SOURCE"],
                &rows,
            );
            println!("models directory: {}", m.dir);
            match m.engine {
                Some(e) => println!("loaded: {} + {}", e.detector, e.recognizer),
                None => println!("loaded: nothing ({})", or_dash(m.engine_error.as_deref())),
            }
        }
        ModelCmd::Fetch { dir, force } => {
            let wanted: Vec<fetch::Wanted> = match c.models().await {
                Ok(m) => m
                    .models
                    .into_iter()
                    .filter(|m| !m.url.is_empty())
                    .map(|m| fetch::Wanted {
                        id: m.id,
                        file: m.file,
                        url: m.url,
                        sha256: m.sha256,
                        license: m.license,
                    })
                    .collect(),
                Err(_) => fetch::builtin(),
            };
            let wanted = if wanted.is_empty() {
                fetch::builtin()
            } else {
                wanted
            };
            let mut report = Vec::new();
            for w in &wanted {
                let d = dir.clone();
                let w2 = w.clone();
                let outcome =
                    tokio::task::spawn_blocking(move || fetch::fetch(&d, &w2, force)).await??;
                let what = match outcome {
                    fetch::Outcome::AlreadyPresent => "already present".to_string(),
                    fetch::Outcome::Downloaded(n) => format!("downloaded {n} bytes, sha256 ok"),
                };
                if !ctx.json {
                    println!("{} ({}): {what}", w.file, w.license);
                }
                report.push(serde_json::json!({"id": w.id, "file": w.file, "license": w.license, "result": what}));
            }
            let reloaded = c.reload_models().await.is_ok();
            if ctx.json {
                json(
                    &serde_json::json!({"dir": dir, "models": report, "daemon_reloaded": reloaded}),
                );
                return Ok(());
            }
            if reloaded {
                println!("openbrd reloaded the models");
            }
        }
        ModelCmd::Activate { id } => {
            let job = c.activate_model(&id).await?;
            if ctx.json {
                {
                    json(&job);
                    return Ok(());
                }
            }
            match job {
                Some(j) => println!("{id} is active; re-embedding stored faces in job {}", j.id),
                None => println!("{id} is active"),
            }
        }
        ModelCmd::Reload => {
            let m = c.reload_models().await?;
            if ctx.json {
                {
                    json(&m);
                    return Ok(());
                }
            }
            if let Some(e) = m.engine {
                println!("loaded: {} + {}", e.detector, e.recognizer);
            }
        }
    }
    Ok(())
}

fn job_rows(items: &[Job]) -> Vec<Vec<String>> {
    items
        .iter()
        .map(|j| {
            vec![
                j.id.clone(),
                j.kind.clone(),
                serde_json::to_value(j.state)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default(),
                j.progress
                    .map_or("-".into(), |p| format!("{:.0}%", p * 100.0)),
                or_dash(Some(&j.message)),
                j.created.clone(),
            ]
        })
        .collect()
}

const JOB_HEADERS: [&str; 6] = ["JOB", "KIND", "STATE", "PROGRESS", "MESSAGE", "CREATED"];

async fn job(ctx: &Ctx, cmd: JobCmd) -> anyhow::Result<()> {
    let c = &ctx.client;
    let started = |j: &Job| {
        if ctx.json {
            json(j);
        } else {
            println!("started {} job {}", j.kind, j.id);
        }
    };
    match cmd {
        JobCmd::Ls { limit } => {
            let jobs = c.jobs(Some(limit)).await?;
            if ctx.json {
                {
                    json(&jobs);
                    return Ok(());
                }
            }
            table(&JOB_HEADERS, &job_rows(&jobs));
        }
        JobCmd::Show { id } => {
            let j = c.job(&id).await?;
            if ctx.json {
                {
                    json(&j);
                    return Ok(());
                }
            }
            table(&JOB_HEADERS, &job_rows(std::slice::from_ref(&j)));
            if let Some(r) = &j.result {
                println!("result: {r}");
            }
            if let Some(e) = &j.error {
                println!("error: {e}");
            }
        }
        JobCmd::Events { id, follow } => {
            if follow {
                c.follow_job(&id, 0, |e| {
                    print_event(ctx.json, &e);
                    true
                })
                .await?;
            } else {
                for e in c.job_events(&id, 0).await?.events {
                    print_event(ctx.json, &e);
                }
            }
        }
        JobCmd::Cancel { id } => {
            let j = c.cancel_job(&id).await?;
            if ctx.json {
                {
                    json(&j);
                    return Ok(());
                }
            }
            println!("cancelling {}", j.id);
        }
        JobCmd::Calibrate { gallery, fmr } => started(
            &c.start_job(&JobRequest::Calibrate {
                gallery,
                target_fmr: Some(fmr),
            })
            .await?,
        ),
        JobCmd::Prototypes { gallery } => started(
            &c.start_job(&JobRequest::RefreshPrototypes { gallery })
                .await?,
        ),
        JobCmd::Reembed => started(&c.start_job(&JobRequest::Reembed {}).await?),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_detection() {
        assert!(is_video("rtsp://cam/1", false));
        assert!(is_video("clip.MP4", false));
        assert!(!is_video("photo.jpg", false));
        assert!(is_video("photo.jpg", true));
    }

    #[test]
    fn metadata_pairs() {
        let m = parse_meta(&["dept=math".into(), "level=3".into()]).unwrap();
        assert_eq!(m, serde_json::json!({"dept": "math", "level": 3}));
        assert!(parse_meta(&["nope".into()]).is_err());
    }

    #[test]
    fn cli_is_consistent() {
        Cli::command().debug_assert();
    }
}
