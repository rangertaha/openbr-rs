//! Ranking identities for a probe face, match confidence and decisions,
//! and a face quality score.

use serde::{Deserialize, Serialize};

use crate::detect::Face;
use crate::embedding::Embedding;
use crate::pose::HeadPose;

pub use openbr_api::Decision;

/// Thresholds and the score to confidence mapping for one gallery (or the
/// engine defaults when the gallery isn't calibrated).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Thresholds {
    /// Cosine at or above which a candidate is a match.
    pub threshold: f32,
    /// Cosine at or above which a candidate is a possible match.
    pub possible: f32,
    /// Confidence is `1 / (1 + exp(-(a * score + b)))`.
    pub a: f32,
    /// See `a`.
    pub b: f32,
    /// True when these came from calibration on labelled data.
    pub calibrated: bool,
}

impl Thresholds {
    /// Defaults around a recognizer's published threshold: possible 0.08
    /// below it, and a confidence of 0.5 at the threshold.
    ///
    /// ```
    /// use openbr_core::recognize::{Decision, Thresholds};
    /// let t = Thresholds::from_threshold(0.363);
    /// assert_eq!(t.decide(0.5), Decision::Match);
    /// assert_eq!(t.decide(0.3), Decision::Possible);
    /// assert_eq!(t.decide(0.1), Decision::NoMatch);
    /// assert!((t.confidence(0.363) - 0.5).abs() < 1e-6);
    /// ```
    pub fn from_threshold(threshold: f32) -> Self {
        let a = 25.0;
        Thresholds {
            threshold,
            possible: threshold - 0.08,
            a,
            b: -a * threshold,
            calibrated: false,
        }
    }

    /// The public part: thresholds and whether they are calibrated.
    pub fn to_api(&self) -> openbr_api::Thresholds {
        openbr_api::Thresholds {
            threshold: self.threshold,
            possible: self.possible,
            calibrated: self.calibrated,
        }
    }

    /// The decision for a score.
    pub fn decide(&self, score: f32) -> Decision {
        if score >= self.threshold {
            Decision::Match
        } else if score >= self.possible {
            Decision::Possible
        } else {
            Decision::NoMatch
        }
    }

    /// Estimated probability that a score is a genuine match, in `[0, 1]`.
    pub fn confidence(&self, score: f32) -> f32 {
        let z = self.a * score + self.b;
        if !z.is_finite() {
            return 0.0;
        }
        (1.0 / (1.0 + (-z).exp())).clamp(0.0, 1.0)
    }
}

/// An identity's stored vectors: its faces' embeddings and its prototype.
#[derive(Debug, Clone)]
pub struct CandidateSet<K> {
    /// Caller's key for the identity.
    pub key: K,
    /// Embeddings to compare against; the best one gives the score.
    pub vectors: Vec<Embedding>,
}

/// A ranked candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct Ranked<K> {
    /// The caller's key.
    pub key: K,
    /// Best cosine similarity over the identity's vectors.
    pub score: f32,
    /// Calibrated confidence.
    pub confidence: f32,
    /// Decision against the thresholds.
    pub decision: Decision,
}

/// Most candidates [`rank`] returns.
pub const MAX_K: usize = 100;

/// Scores each identity by its best matching vector and returns the top
/// `k` (capped at [`MAX_K`]), best first; ties keep input order. Vectors of
/// another dimension are ignored.
pub fn rank<K: Clone>(
    probe: &Embedding,
    candidates: &[CandidateSet<K>],
    k: usize,
    t: &Thresholds,
) -> Vec<Ranked<K>> {
    let mut scored: Vec<(usize, f32)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            c.vectors
                .iter()
                .filter(|v| v.dim() == probe.dim())
                .map(|v| v.cosine(probe))
                .reduce(f32::max)
                .map(|s| (i, s))
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.truncate(k.min(MAX_K));
    scored
        .into_iter()
        .map(|(i, score)| Ranked {
            key: candidates[i].key.clone(),
            score,
            confidence: t.confidence(score),
            decision: t.decide(score),
        })
        .collect()
}

/// Sharpness of an aligned crop in `[0, 1)`: the variance of a 3x3
/// Laplacian over the gray image, mapped by `v / (v + 100)`.
pub fn sharpness(crop: &image::RgbImage) -> f32 {
    let (w, h) = crop.dimensions();
    if w < 3 || h < 3 {
        return 0.0;
    }
    let gray = |x: u32, y: u32| {
        let p = crop.get_pixel(x, y);
        0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64
    };
    let (mut sum, mut sum2, mut n) = (0f64, 0f64, 0f64);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let l = gray(x - 1, y) + gray(x + 1, y) + gray(x, y - 1) + gray(x, y + 1)
                - 4.0 * gray(x, y);
            sum += l;
            sum2 += l * l;
            n += 1.0;
        }
    }
    let var = (sum2 / n - (sum / n).powi(2)).max(0.0);
    (var / (var + 100.0)) as f32
}

/// A quality score in `[0, 1]` for picking a track's best face and
/// flagging poor enrollments: detector confidence, times a size factor
/// (full at 80 pixels), times a frontal factor from the head pose (falling
/// to its floor at 60 degrees off axis), times a sharpness factor.
pub fn quality(face: &Face, pose: Option<HeadPose>, sharpness: f32) -> f32 {
    let size = (face.bbox.height.min(face.bbox.width) / 80.0).clamp(0.0, 1.0);
    let frontal = pose.map_or(0.5, |p| (1.0 - p.off_axis() / 60.0).clamp(0.0, 1.0));
    let sharp = sharpness.clamp(0.0, 1.0);
    let q = face.score.clamp(0.0, 1.0) * size * (0.4 + 0.6 * frontal) * (0.5 + 0.5 * sharp);
    if q.is_finite() { q } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{Point, Rect};

    fn e(v: &[f32]) -> Embedding {
        Embedding::new(v.to_vec()).unwrap()
    }

    #[test]
    fn rank_uses_best_vector_per_identity() {
        let t = Thresholds::from_threshold(0.5);
        let c = vec![
            CandidateSet {
                key: "a",
                vectors: vec![e(&[0.0, 1.0]), e(&[1.0, 0.1])],
            },
            CandidateSet {
                key: "b",
                vectors: vec![e(&[0.7, 0.7])],
            },
            CandidateSet {
                key: "c",
                vectors: vec![],
            },
            CandidateSet {
                key: "d",
                vectors: vec![e(&[1.0, 0.0, 0.0])],
            },
        ];
        let r = rank(&e(&[1.0, 0.0]), &c, 10, &t);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].key, "a");
        assert_eq!(r[0].decision, Decision::Match);
        assert!(r[0].confidence > r[1].confidence);
        assert_eq!(rank(&e(&[1.0, 0.0]), &c, 1, &t).len(), 1);
        assert!(rank(&e(&[1.0, 0.0]), &c, 0, &t).is_empty());
    }

    #[test]
    fn confidence_is_monotonic_and_bounded() {
        let t = Thresholds::from_threshold(0.4);
        let mut last = -1.0;
        for i in -10..=10 {
            let c = t.confidence(i as f32 / 10.0);
            assert!((0.0..=1.0).contains(&c) && c >= last);
            last = c;
        }
        let bad = Thresholds { a: f32::NAN, ..t };
        assert_eq!(bad.confidence(0.5), 0.0);
    }

    #[test]
    fn quality_prefers_big_frontal_sharp_faces() {
        let face = Face {
            bbox: Rect::new(0.0, 0.0, 100.0, 120.0),
            score: 0.95,
            landmarks: [Point::default(); 5],
        };
        let frontal = Some(HeadPose::default());
        let turned = Some(HeadPose {
            yaw: 45.0,
            ..Default::default()
        });
        let mut small = face;
        small.bbox.width = 20.0;
        assert!(quality(&face, frontal, 0.9) > quality(&face, turned, 0.9));
        assert!(quality(&face, frontal, 0.9) > quality(&small, frontal, 0.9));
        assert!(quality(&face, frontal, 0.9) > quality(&face, frontal, 0.1));
        assert!((quality(&face, frontal, 1.0) - 0.95).abs() < 1e-6);
        assert!(quality(&face, None, 1.0) < quality(&face, frontal, 1.0));
    }

    #[test]
    fn sharpness_rises_with_detail() {
        let flat = image::RgbImage::from_pixel(32, 32, image::Rgb([90, 90, 90]));
        let checker = image::RgbImage::from_fn(32, 32, |x, y| {
            if (x + y) % 2 == 0 {
                image::Rgb([0, 0, 0])
            } else {
                image::Rgb([255, 255, 255])
            }
        });
        assert_eq!(sharpness(&flat), 0.0);
        assert!(sharpness(&checker) > 0.9);
        assert_eq!(sharpness(&image::RgbImage::new(2, 2)), 0.0);
    }
}
