//! End to end checks with the real YuNet and SFace models.
//!
//! Skipped unless `OPENBR_MODELS` names a directory holding the model files
//! (`openbr models fetch --dir DIR`) and `OPENBR_TEST_IMAGES` a directory
//! with these images (not shipped, see the README):
//!
//! - `family.jpg`: OpenBR's `data/family.jpg`, four people
//! - `testface.jpg`: OpenBR's `3rdparty/stasm4.0.0/data/testface.jpg`
//! - `collins1.jpg`, `collins2.jpg`: two NASA portraits of Eileen Collins
//!   taken years apart (public domain, Wikimedia Commons)

#![cfg(feature = "onnx")]

use std::path::PathBuf;

use openbr_core::detect::{DetectParams, Face, largest};
use openbr_core::embedding::Embedding;
use openbr_core::engine::Engine;
use openbr_core::image::{RgbImage, decode};
use openbr_core::onnx::OnnxEngine;

fn setup() -> Option<(OnnxEngine, PathBuf)> {
    let models = std::env::var_os("OPENBR_MODELS")?;
    let images = std::env::var_os("OPENBR_TEST_IMAGES")?;
    let engine =
        OnnxEngine::load(&PathBuf::from(models), DetectParams::default()).expect("load models");
    Some((engine, PathBuf::from(images)))
}

fn load(dir: &std::path::Path, name: &str) -> RgbImage {
    decode(&std::fs::read(dir.join(name)).expect(name), 50_000_000).expect(name)
}

fn embed_largest(e: &OnnxEngine, img: &RgbImage) -> (Face, Embedding) {
    let faces = e.detect(img).unwrap();
    let f = *largest(&faces).expect("a face");
    (f, e.embed(img, &f).unwrap())
}

/// The two children sit at the outer edges of the photo, lower than the parents.
fn is_children(a: &Face, b: &Face) -> bool {
    a.bbox.y > 300.0 && b.bbox.y > 300.0
}

#[test]
fn real_models_detect_and_recognize() {
    let Some((e, dir)) = setup() else {
        eprintln!("skipped: set OPENBR_MODELS and OPENBR_TEST_IMAGES");
        return;
    };
    let t = e.info().match_threshold;

    let family = load(&dir, "family.jpg");
    let faces = e.detect(&family).unwrap();
    eprintln!("family.jpg: {} faces", faces.len());
    for f in &faces {
        eprintln!("  {:?} score {:.3}", f.bbox, f.score);
    }
    assert_eq!(faces.len(), 4);

    let single = load(&dir, "testface.jpg");
    assert_eq!(e.detect(&single).unwrap().len(), 1);

    let (_, c1) = embed_largest(&e, &load(&dir, "collins1.jpg"));
    let (_, c2) = embed_largest(&e, &load(&dir, "collins2.jpg"));
    let (_, kid) = embed_largest(&e, &single);
    let same = c1.cosine(&c2);
    eprintln!("collins1 vs collins2 (same person): {same:.3}");
    assert!(same >= t, "same person scored {same}");

    let fam: Vec<Embedding> = faces.iter().map(|f| e.embed(&family, f).unwrap()).collect();
    let mut worst_diff = f32::MIN;
    for (i, a) in fam.iter().enumerate() {
        for (j, b) in fam.iter().enumerate().skip(i + 1) {
            let score = a.cosine(b);
            eprintln!(
                "family {i} (x={:.0}) vs family {j} (x={:.0}): {score:.3}",
                faces[i].bbox.x, faces[j].bbox.x
            );
            if is_children(&faces[i], &faces[j]) {
                // Young siblings look alike to SFace; only require they
                // score well below the same-person pair.
                assert!(score < same - 0.2, "siblings scored {score}");
                continue;
            }
            worst_diff = worst_diff.max(score);
        }
        for (name, other) in [("collins1", &c1), ("collins2", &c2), ("testface", &kid)] {
            eprintln!("family {i} vs {name}: {:.3}", a.cosine(other));
            worst_diff = worst_diff.max(a.cosine(other));
        }
    }
    worst_diff = worst_diff.max(c1.cosine(&kid)).max(c2.cosine(&kid));
    eprintln!("highest score between unrelated people: {worst_diff:.3} (threshold {t})");
    assert!(worst_diff < t);

    // The same photo mirrored and shrunk is still the same person.
    let mirrored = image::imageops::resize(
        &image::imageops::flip_horizontal(&family),
        family.width() / 2,
        family.height() / 2,
        image::imageops::FilterType::Triangle,
    );
    let mfaces = e.detect(&mirrored).unwrap();
    assert_eq!(mfaces.len(), 4);
    let mut lowest_same = f32::MAX;
    for a in &fam {
        let best = mfaces
            .iter()
            .map(|f| e.embed(&mirrored, f).unwrap().cosine(a))
            .fold(f32::MIN, f32::max);
        lowest_same = lowest_same.min(best);
    }
    eprintln!("family faces vs their mirrored half-size copies, lowest: {lowest_same:.3}");
    assert!(lowest_same >= t);
}
