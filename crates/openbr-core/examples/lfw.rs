//! LFW verification benchmark (the pairs.txt protocol), run by `make bench`.
//! Local only: it needs the LFW dataset and the ONNX models.
//!
//! LFW_DIR: dataset root holding lfw/ and pairs.txt (default ~/datasets/lfw)
//! OPENBR_MODELS: models directory (default /var/lib/openbr/models)
//! BENCH_THREADS: worker threads (default 1, so timings are per image)
//! BENCH_LIMIT: only the first N pairs of each fold and kind (quick runs)

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use openbr_core::align::REFERENCE_112;
use openbr_core::detect::{DetectParams, Face};
use openbr_core::engine::Engine;
use openbr_core::geometry::{Point, Rect};
use openbr_core::onnx::OnnxEngine;

struct Pair {
    fold: usize,
    same: bool,
    a: (String, u32),
    b: (String, u32),
}

fn parse_pairs(text: &str, limit: Option<usize>) -> Result<Vec<Pair>, String> {
    let mut lines = text.lines();
    let head: Vec<usize> = lines
        .next()
        .ok_or("empty pairs.txt")?
        .split_whitespace()
        .map(|s| s.parse().map_err(|_| "bad header"))
        .collect::<Result<_, _>>()?;
    let [folds, n] = head[..] else {
        return Err("bad header".into());
    };
    let mut pairs = Vec::new();
    for fold in 0..folds {
        for same in [true, false] {
            for i in 0..n {
                let l = lines.next().ok_or("pairs.txt ends early")?;
                let f: Vec<&str> = l.split('\t').collect();
                let num = |s: &str| {
                    s.trim()
                        .parse::<u32>()
                        .map_err(|_| format!("bad line {l:?}"))
                };
                let p = match (same, f.len()) {
                    (true, 3) => Pair {
                        fold,
                        same,
                        a: (f[0].into(), num(f[1])?),
                        b: (f[0].into(), num(f[2])?),
                    },
                    (false, 4) => Pair {
                        fold,
                        same,
                        a: (f[0].into(), num(f[1])?),
                        b: (f[2].into(), num(f[3])?),
                    },
                    _ => return Err(format!("bad line {l:?}")),
                };
                if limit.is_none_or(|m| i < m) {
                    pairs.push(p);
                }
            }
        }
    }
    Ok(pairs)
}

fn image_path(root: &Path, (name, n): &(String, u32)) -> PathBuf {
    root.join("lfw")
        .join(name)
        .join(format!("{name}_{n:04}.jpg"))
}

/// The face nearest the image center (LFW centers the labelled person).
fn central(faces: &[Face], w: u32, h: u32) -> Option<Face> {
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    faces.iter().copied().min_by(|a, b| {
        let d = |f: &Face| {
            let (x, y) = (
                f.bbox.x + f.bbox.width / 2.0,
                f.bbox.y + f.bbox.height / 2.0,
            );
            (x - cx).powi(2) + (y - cy).powi(2)
        };
        d(a).total_cmp(&d(b))
    })
}

/// Landmarks for the usual LFW face position, when detection fails.
fn fallback(w: u32, h: u32) -> Face {
    let side = w.min(h) as f32 * 0.42;
    let (x0, y0) = (w as f32 / 2.0 - side / 2.0, h as f32 / 2.0 - side / 2.0);
    let s = side / 112.0;
    let lm = REFERENCE_112.map(|p| Point {
        x: x0 + p.x * s,
        y: y0 + p.y * s,
    });
    Face {
        bbox: Rect {
            x: x0,
            y: y0,
            width: side,
            height: side,
        },
        score: 0.0,
        landmarks: lm,
    }
}

fn std_dev(v: &[f64]) -> f64 {
    let m = v.iter().sum::<f64>() / v.len() as f64;
    (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
}

fn accuracy(scores: &[(f32, bool)], t: f32) -> f64 {
    let ok = scores.iter().filter(|(s, same)| (*s >= t) == *same).count();
    ok as f64 / scores.len() as f64
}

fn best_threshold(scores: &[(f32, bool)]) -> f32 {
    let mut cands: Vec<f32> = scores.iter().map(|s| s.0).collect();
    cands.sort_by(f32::total_cmp);
    let mut best = (0.0, 0.0f32);
    for t in cands {
        let a = accuracy(scores, t);
        if a > best.0 {
            best = (a, t);
        }
    }
    best.1
}

fn main() {
    if let Err(e) = run() {
        eprintln!("lfw: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let root = PathBuf::from(std::env::var("LFW_DIR").unwrap_or(format!("{home}/datasets/lfw")));
    let models =
        PathBuf::from(std::env::var("OPENBR_MODELS").unwrap_or("/var/lib/openbr/models".into()));
    let threads: usize = std::env::var("BENCH_THREADS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1);
    let limit = std::env::var("BENCH_LIMIT")
        .ok()
        .and_then(|s| s.parse().ok());
    let text = std::fs::read_to_string(root.join("pairs.txt"))
        .map_err(|e| format!("{}: {e} (set LFW_DIR)", root.join("pairs.txt").display()))?;
    let pairs = parse_pairs(&text, limit)?;
    let engine = OnnxEngine::load(&models, DetectParams::default()).map_err(|e| e.to_string())?;
    let info = engine.info();

    let wanted: Vec<(String, u32)> = pairs
        .iter()
        .flat_map(|p| [p.a.clone(), p.b.clone()])
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    eprintln!(
        "{} pairs, {} images, {threads} threads",
        pairs.len(),
        wanted.len()
    );

    let next = AtomicUsize::new(0);
    let out = Mutex::new(BTreeMap::new());
    let stats = Mutex::new((0usize, 0f64, 0f64, 0f64)); // fallbacks, decode, detect, embed (ms)
    let started = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(key) = wanted.get(i) else { break };
                    let t0 = Instant::now();
                    let Ok(bytes) = std::fs::read(image_path(&root, key)) else {
                        eprintln!("missing {}", image_path(&root, key).display());
                        continue;
                    };
                    let Ok(img) = openbr_core::image::decode(&bytes, 40_000_000) else {
                        continue;
                    };
                    let t1 = Instant::now();
                    let faces = engine.detect(&img).unwrap_or_default();
                    let t2 = Instant::now();
                    let (face, fell_back) = match central(&faces, img.width(), img.height()) {
                        Some(f) => (f, false),
                        None => (fallback(img.width(), img.height()), true),
                    };
                    let Ok(emb) = engine.embed(&img, &face) else {
                        continue;
                    };
                    let t3 = Instant::now();
                    out.lock().unwrap().insert(key.clone(), emb);
                    let mut st = stats.lock().unwrap();
                    st.0 += fell_back as usize;
                    st.1 += (t1 - t0).as_secs_f64() * 1e3;
                    st.2 += (t2 - t1).as_secs_f64() * 1e3;
                    st.3 += (t3 - t2).as_secs_f64() * 1e3;
                    if i.is_multiple_of(500) {
                        eprintln!("{i}/{}", wanted.len());
                    }
                }
            });
        }
    });
    let wall = started.elapsed().as_secs_f64();
    let embs = out.into_inner().unwrap();
    let (fallbacks, dec, det, emb) = stats.into_inner().unwrap();
    let n = embs.len() as f64;

    let mut folds: Vec<Vec<(f32, bool)>> = vec![Vec::new(); 10];
    let mut skipped = 0;
    for p in &pairs {
        match (embs.get(&p.a), embs.get(&p.b)) {
            (Some(a), Some(b)) => folds[p.fold].push((a.cosine(b), p.same)),
            _ => skipped += 1,
        }
    }
    let folds: Vec<_> = folds.into_iter().filter(|f| !f.is_empty()).collect();
    let mut accs = Vec::new();
    let mut thresholds = Vec::new();
    for k in 0..folds.len() {
        let train: Vec<(f32, bool)> = folds
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != k)
            .flat_map(|(_, f)| f.iter().copied())
            .collect();
        let t = best_threshold(&train);
        thresholds.push(t as f64);
        accs.push(accuracy(&folds[k], t));
    }
    let all: Vec<(f32, bool)> = folds.iter().flatten().copied().collect();
    let mut impostor: Vec<f32> = all.iter().filter(|s| !s.1).map(|s| s.0).collect();
    impostor.sort_by(|a, b| b.total_cmp(a));
    let genuine: Vec<f32> = all.iter().filter(|s| s.1).map(|s| s.0).collect();
    // Highest threshold letting at most FAR x impostors through.
    let allowed = (impostor.len() as f64 * 1e-3).floor() as usize;
    let t_far = impostor.get(allowed).copied().unwrap_or(1.0);
    let tar = genuine.iter().filter(|&&s| s > t_far).count() as f64 / genuine.len() as f64;
    let at_default = accuracy(&all, info.match_threshold);
    let mean = accs.iter().sum::<f64>() / accs.len() as f64;

    println!(
        "LFW pairs.txt, {} pairs ({} skipped), {} images",
        all.len(),
        skipped,
        embs.len()
    );
    println!("models: {} + {}", info.detector, info.recognizer);
    println!(
        "accuracy: {:.2}% +- {:.2}% (10-fold, threshold {:.3} +- {:.3})",
        mean * 100.0,
        std_dev(&accs) * 100.0,
        thresholds.iter().sum::<f64>() / thresholds.len() as f64,
        std_dev(&thresholds)
    );
    println!(
        "accuracy at the default threshold {:.3}: {:.2}%",
        info.match_threshold,
        at_default * 100.0
    );
    println!(
        "TAR at FAR=1e-3: {:.2}% (threshold {:.3}, {} impostor pairs)",
        tar * 100.0,
        t_far,
        impostor.len()
    );
    println!("no face found (center fallback used): {fallbacks} images");
    println!(
        "per image: decode {:.1} ms, detect {:.1} ms, align+embed {:.1} ms ({threads} threads, {:.1} images/s)",
        dec / n,
        det / n,
        emb / n,
        n / wall
    );
    Ok(())
}
