//! The detection and recognition interface, and a stub engine for tests.

use image::RgbImage;
use image::imageops::{self, FilterType};
use serde::{Deserialize, Serialize};

use crate::align::REFERENCE_112;
use crate::detect::Face;
use crate::embedding::Embedding;
use crate::geometry::{Point, Rect};
use crate::{Error, Result};

/// What an engine is and how to read its scores.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineInfo {
    /// Detector name.
    pub detector: String,
    /// Recognizer name; galleries record it so embeddings from different
    /// recognizers are never mixed.
    pub recognizer: String,
    /// Embedding size.
    pub dim: usize,
    /// Cosine similarity at or above which two faces are taken to be the
    /// same person.
    pub match_threshold: f32,
}

/// Finds faces and turns them into embeddings.
///
/// Implementations must not panic on any image and must be usable from
/// several threads at once.
pub trait Engine: Send + Sync {
    /// Names, embedding size and threshold.
    fn info(&self) -> EngineInfo;
    /// Every face found, best first.
    fn detect(&self, img: &RgbImage) -> Result<Vec<Face>>;
    /// The embedding of a face already aligned to 112x112 by
    /// [`align`](crate::align::align). Stored crops are re-embedded this way
    /// when the recognizer changes.
    fn embed_aligned(&self, crop: &RgbImage) -> Result<Embedding>;
    /// The embedding of one face found by [`Engine::detect`] in `img`.
    fn embed(&self, img: &RgbImage, face: &Face) -> Result<Embedding> {
        self.embed_aligned(&crate::align::align(img, face)?)
    }
}

/// An engine that needs no models, for tests and trying the API.
///
/// It splits the image into square tiles along its longer side (at most
/// four) and calls every tile that isn't a flat color a face, with its
/// landmarks where the aligner expects them. The embedding is the aligned
/// crop shrunk to `side` x `side` gray with the mean removed, so the same
/// picture always matches itself and different pictures score lower.
#[derive(Debug, Clone)]
pub struct StubEngine {
    recognizer: String,
    side: u32,
}

impl Default for StubEngine {
    fn default() -> Self {
        Self::named("stub", 8)
    }
}

impl StubEngine {
    /// A stub recognizer with its own name and an embedding of
    /// `side * side` values (clamped to 2..=32), to stand in for a second
    /// model version.
    pub fn named(recognizer: &str, side: u32) -> Self {
        Self {
            recognizer: recognizer.to_string(),
            side: side.clamp(2, 32),
        }
    }
}

impl Engine for StubEngine {
    fn info(&self) -> EngineInfo {
        EngineInfo {
            detector: "stub".into(),
            recognizer: self.recognizer.clone(),
            dim: (self.side * self.side) as usize,
            match_threshold: 0.9,
        }
    }

    fn detect(&self, img: &RgbImage) -> Result<Vec<Face>> {
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return Ok(Vec::new());
        }
        let wide = w >= h;
        let side = w.min(h);
        let n = ((w.max(h) / side).clamp(1, 4)) as usize;
        let mut faces = Vec::new();
        for i in 0..n as u32 {
            let (x, y) = if wide { (i * side, 0) } else { (0, i * side) };
            let tile = imageops::crop_imm(img, x, y, side, side).to_image();
            if is_flat(&tile) {
                continue;
            }
            let s = side as f32 / 112.0;
            let landmarks =
                REFERENCE_112.map(|p| Point::new(x as f32 + p.x * s, y as f32 + p.y * s));
            faces.push(Face {
                bbox: Rect::new(x as f32, y as f32, side as f32, side as f32),
                score: 0.99,
                landmarks,
            });
        }
        Ok(faces)
    }

    fn embed_aligned(&self, crop: &RgbImage) -> Result<Embedding> {
        if crop.width() == 0 || crop.height() == 0 {
            return Err(Error::Invalid("empty face crop".into()));
        }
        let small = imageops::resize(crop, self.side, self.side, FilterType::Triangle);
        let gray: Vec<f32> = small
            .pixels()
            .map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32)
            .collect();
        let mean = gray.iter().sum::<f32>() / gray.len() as f32;
        Embedding::new(gray.iter().map(|g| g - mean).collect())
            .ok_or_else(|| Error::Inference("face has no detail".into()))
    }
}

fn is_flat(img: &RgbImage) -> bool {
    let mut lo = [255u8; 3];
    let mut hi = [0u8; 3];
    for p in img.pixels() {
        for c in 0..3 {
            lo[c] = lo[c].min(p[c]);
            hi[c] = hi[c].max(p[c]);
        }
    }
    (0..3).all(|c| hi[c].saturating_sub(lo[c]) < 8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn pattern(w: u32, h: u32, seed: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            let v = (x.wrapping_mul(7 + seed) ^ y.wrapping_mul(13 + seed * 3)) % 251;
            Rgb([v as u8, (v * 3 % 256) as u8, 128])
        })
    }

    #[test]
    fn flat_images_have_no_faces() {
        let e = StubEngine::default();
        assert!(
            e.detect(&RgbImage::from_pixel(50, 50, Rgb([9, 9, 9])))
                .unwrap()
                .is_empty()
        );
        assert!(e.detect(&RgbImage::new(0, 0)).unwrap().is_empty());
    }

    #[test]
    fn wide_images_have_one_face_per_tile() {
        let e = StubEngine::default();
        assert_eq!(e.detect(&pattern(64, 64, 1)).unwrap().len(), 1);
        assert_eq!(e.detect(&pattern(192, 64, 1)).unwrap().len(), 3);
        assert_eq!(e.detect(&pattern(64, 640, 1)).unwrap().len(), 4);
    }

    #[test]
    fn same_image_matches_and_different_does_not() {
        let e = StubEngine::default();
        let a = pattern(64, 64, 1);
        let b = pattern(64, 64, 5);
        let fa = e.detect(&a).unwrap()[0];
        let fb = e.detect(&b).unwrap()[0];
        let ea = e.embed(&a, &fa).unwrap();
        let eb = e.embed(&b, &fb).unwrap();
        assert!(ea.cosine(&e.embed(&a, &fa).unwrap()) > 0.999);
        assert!(ea.cosine(&eb) < e.info().match_threshold);
        assert_eq!(ea.dim(), e.info().dim);
    }

    #[test]
    fn degenerate_faces_fail_and_versions_differ() {
        let e = StubEngine::default();
        let mut f = e.detect(&pattern(32, 32, 2)).unwrap()[0];
        f.landmarks = [Point::new(1.0, 1.0); 5];
        assert!(e.embed(&pattern(32, 32, 2), &f).is_err());
        assert!(
            e.embed_aligned(&RgbImage::from_pixel(112, 112, Rgb([5, 5, 5])))
                .is_err()
        );
        let v2 = StubEngine::named("stub-v2", 4);
        assert_eq!(v2.info().dim, 16);
        assert_eq!(v2.info().recognizer, "stub-v2");
    }
}
