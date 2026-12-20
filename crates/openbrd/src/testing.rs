//! Helpers for tests of openbrd and its clients: a daemon with the stub
//! engine on a temporary socket, and synthetic images the stub engine sees
//! as faces. Nothing here touches the network or needs models.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{Rgb, RgbImage};

use crate::config::Config;
use crate::{engines, server};

/// A configuration rooted in `dir`.
pub fn config(dir: &Path) -> Config {
    Config {
        socket: dir.join("openbr.sock"),
        socket_mode: "0600".into(),
        state_dir: dir.join("state"),
        models_dir: dir.join("models"),
        ..Config::default()
    }
}

/// Starts a stub daemon on the current Tokio runtime and returns its
/// socket path.
pub async fn start_stub(cfg: Config) -> anyhow::Result<PathBuf> {
    let socket = cfg.socket.clone();
    let l = server::bind(&socket, cfg.mode()?)?;
    let listener = tokio::net::UnixListener::from_std(l)?;
    let state = server::init(cfg, engines::stub_loader(), &engines::stub_seeds())?;
    tokio::spawn(async move {
        let _ = server::serve(listener, state, std::future::pending()).await;
    });
    Ok(socket)
}

/// Starts a stub daemon on its own thread and runtime, for synchronous
/// tests that run the client binaries.
pub fn spawn_stub(cfg: Config) -> PathBuf {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async move {
            let socket = start_stub(cfg).await.expect("start stub daemon");
            tx.send(socket).expect("send socket");
            std::future::pending::<()>().await;
        });
    });
    rx.recv().expect("stub daemon started")
}

/// A synthetic "person": a pattern the stub engine detects as one face.
/// The same `person` with another `variant` differs a little (noise), so
/// it scores high against the same person and low against others.
pub fn face_image(person: u32, variant: u32, size: u32) -> RgbImage {
    let mut rng = (person as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut next = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let blobs: Vec<(f32, f32, f32, u8)> = (0..6)
        .map(|_| {
            let v = next();
            (
                (v % 100) as f32 / 100.0,
                ((v >> 8) % 100) as f32 / 100.0,
                0.08 + ((v >> 16) % 20) as f32 / 100.0,
                (v >> 24) as u8,
            )
        })
        .collect();
    let mut noise = (variant as u64 + 7).wrapping_mul(0x2545_F491_4F6C_DD1D);
    RgbImage::from_fn(size, size, |x, y| {
        let (fx, fy) = (x as f32 / size as f32, y as f32 / size as f32);
        let mut v = 60.0f32;
        for (bx, by, r, c) in &blobs {
            let d2 = (fx - bx).powi(2) + (fy - by).powi(2);
            if d2 < r * r {
                v = *c as f32;
            }
        }
        noise ^= noise << 13;
        noise ^= noise >> 7;
        noise ^= noise << 17;
        let n = if variant == 0 {
            0.0
        } else {
            (noise % 13) as f32 - 6.0
        };
        let g = (v + n).clamp(0.0, 255.0) as u8;
        Rgb([g, g.wrapping_add(20), 255 - g])
    })
}

/// [`face_image`] as PNG bytes.
pub fn face_png(person: u32, variant: u32) -> Vec<u8> {
    png(&face_image(person, variant, 128))
}

/// Encodes an image as PNG.
pub fn png(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("png");
    out
}

/// A flat gray image: no faces for the stub engine.
pub fn blank_png() -> Vec<u8> {
    png(&RgbImage::from_pixel(128, 128, Rgb([128, 128, 128])))
}

/// Whether `ffmpeg` and `ffprobe` can run here.
pub fn have_ffmpeg() -> bool {
    ["ffmpeg", "ffprobe"].iter().all(|p| {
        std::process::Command::new(p)
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// Writes a 2 fps MJPEG video into `dir`: four frames of `a`, six blank
/// frames, four frames of `b`. Returns its path, or `None` without ffmpeg.
pub fn two_person_video(dir: &Path, a: u32, b: u32) -> Option<PathBuf> {
    if !have_ffmpeg() {
        return None;
    }
    let frames = dir.join("frames");
    std::fs::create_dir_all(&frames).ok()?;
    let blank = RgbImage::from_pixel(128, 128, Rgb([128, 128, 128]));
    let mut n = 0;
    let mut put = |img: &RgbImage| {
        img.save(frames.join(format!("f{n:03}.png")))
            .expect("frame");
        n += 1;
    };
    for v in 1..=4 {
        put(&face_image(a, v, 128));
    }
    for _ in 0..6 {
        put(&blank);
    }
    for v in 1..=4 {
        put(&face_image(b, v, 128));
    }
    let out = dir.join("two.avi");
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
            "-framerate",
            "2",
            "-i",
        ])
        .arg(frames.join("f%03d.png"))
        .args(["-c:v", "mjpeg", "-q:v", "2", "-pix_fmt", "yuvj420p"])
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openbr_core::engine::{Engine, StubEngine};

    #[test]
    fn synthetic_people_match_themselves_only() {
        let e = StubEngine::default();
        let emb = |p, v| {
            let img = face_image(p, v, 128);
            let f = e.detect(&img).unwrap()[0];
            e.embed(&img, &f).unwrap()
        };
        let t = e.info().match_threshold;
        for p in 0..6 {
            assert!(emb(p, 0).cosine(&emb(p, 3)) >= t, "person {p} variants");
            for q in p + 1..6 {
                assert!(
                    emb(p, 0).cosine(&emb(q, 0)) < t - 0.1,
                    "persons {p} and {q}"
                );
            }
        }
    }
}
