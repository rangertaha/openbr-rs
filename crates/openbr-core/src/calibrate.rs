//! What openbr-rs calls retraining: fitting thresholds and confidence to
//! labelled scores, and refreshing identity prototypes. The recognizer's
//! weights are never changed.

use serde::{Deserialize, Serialize};

use crate::embedding::Embedding;
use crate::recognize::Thresholds;

/// Fewest genuine and impostor scores calibration accepts.
pub const MIN_PAIRS: usize = 5;

/// The outcome of a calibration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    /// The new thresholds and confidence mapping.
    pub thresholds: Thresholds,
    /// The false match rate asked for.
    pub target_fmr: f32,
    /// False match rate on the impostor scores at the threshold.
    pub fmr: f32,
    /// False non-match rate on the genuine scores at the threshold.
    pub fnmr: f32,
    /// Number of genuine (same person) scores used.
    pub genuine: usize,
    /// Number of impostor (different people) scores used.
    pub impostor: usize,
}

/// The lowest threshold whose false match rate on `impostor` is at most
/// `fmr`: a hair above the impostor score at that quantile. `None` when
/// there are no finite scores or `fmr` isn't in `[0, 1]`.
///
/// ```
/// use openbr_core::calibrate::threshold_at_fmr;
/// let impostor: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).collect();
/// let t = threshold_at_fmr(&impostor, 0.05).unwrap();
/// assert!(impostor.iter().filter(|s| **s >= t).count() <= 5);
/// ```
pub fn threshold_at_fmr(impostor: &[f32], fmr: f32) -> Option<f32> {
    if !(0.0..=1.0).contains(&fmr) {
        return None;
    }
    let mut s: Vec<f32> = impostor.iter().copied().filter(|v| v.is_finite()).collect();
    if s.is_empty() {
        return None;
    }
    s.sort_by(|a, b| b.total_cmp(a));
    let allowed = (fmr as f64 * s.len() as f64).floor() as usize;
    if allowed >= s.len() {
        return Some(s[s.len() - 1]);
    }
    Some(next_up(s[allowed]))
}

fn next_up(x: f32) -> f32 {
    x + (x.abs() * 1e-6).max(1e-6)
}

/// Fits `p = 1 / (1 + exp(-(a * s + b)))` to genuine (label 1) and impostor
/// (label 0) scores by Newton's method on the logistic loss, with a small
/// ridge term so separable data still converges. Returns `(a, b)`.
pub fn fit_platt(genuine: &[f32], impostor: &[f32]) -> Option<(f32, f32)> {
    let data: Vec<(f64, f64)> = genuine
        .iter()
        .map(|s| (*s as f64, 1.0))
        .chain(impostor.iter().map(|s| (*s as f64, 0.0)))
        .filter(|(s, _)| s.is_finite())
        .collect();
    if genuine.is_empty() || impostor.is_empty() || data.is_empty() {
        return None;
    }
    let (mut a, mut b) = (10.0f64, -5.0f64);
    let ridge = 1e-3;
    for _ in 0..100 {
        let (mut ga, mut gb, mut haa, mut hab, mut hbb) = (ridge * a, 0.0, ridge, 0.0, 1e-9);
        for (s, y) in &data {
            let p = 1.0 / (1.0 + (-(a * s + b)).exp());
            let w = (p * (1.0 - p)).max(1e-12);
            ga += (p - y) * s;
            gb += p - y;
            haa += w * s * s;
            hab += w * s;
            hbb += w;
        }
        let det = haa * hbb - hab * hab;
        if det.abs() < 1e-15 {
            break;
        }
        let da = (hbb * ga - hab * gb) / det;
        let db = (haa * gb - hab * ga) / det;
        a -= da;
        b -= db;
        if !a.is_finite() || !b.is_finite() {
            return None;
        }
        if da.abs() < 1e-7 && db.abs() < 1e-7 {
            break;
        }
    }
    Some((a as f32, b as f32))
}

/// The least distance between the possible and match thresholds.
pub const MIN_POSSIBLE_GAP: f32 = 0.05;

/// Calibrates thresholds from labelled scores: the match threshold at
/// `target_fmr`, the possible threshold at ten times that rate (and at
/// least [`MIN_POSSIBLE_GAP`] lower), and the confidence mapping by Platt
/// scaling. `None` when there are fewer than [`MIN_PAIRS`] scores of either
/// kind.
pub fn calibrate(genuine: &[f32], impostor: &[f32], target_fmr: f32) -> Option<Calibration> {
    if genuine.len() < MIN_PAIRS || impostor.len() < MIN_PAIRS {
        return None;
    }
    let threshold = threshold_at_fmr(impostor, target_fmr)?;
    // With few impostor pairs both rates land on the same score; keep a
    // band for "possible" anyway.
    let possible =
        threshold_at_fmr(impostor, (target_fmr * 10.0).min(1.0))?.min(threshold - MIN_POSSIBLE_GAP);
    let (a, b) = fit_platt(genuine, impostor)?;
    let rate = |xs: &[f32], f: &dyn Fn(f32) -> bool| {
        xs.iter().filter(|s| f(**s)).count() as f32 / xs.len() as f32
    };
    Some(Calibration {
        thresholds: Thresholds {
            threshold,
            possible,
            a,
            b,
            calibrated: true,
        },
        target_fmr,
        fmr: rate(impostor, &|s| s >= threshold),
        fnmr: rate(genuine, &|s| s < threshold),
        genuine: genuine.len(),
        impostor: impostor.len(),
    })
}

/// An identity's prototype and the faces left out of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Prototype {
    /// The normalized mean of the kept embeddings.
    pub vector: Embedding,
    /// Indexes (into the input) of embeddings rejected as outliers.
    pub outliers: Vec<usize>,
}

/// The mean embedding of an identity's faces. With three or more faces,
/// a face is rejected as an outlier (a wrong enrollment, a bad crop) when
/// its similarity to the mean is under `min_sim`, or more than three
/// standard deviations and 0.15 below the average similarity; the mean is
/// then taken again without the outliers. If half or more would be
/// rejected, none are.
/// `None` for no embeddings or mixed dimensions.
pub fn prototype(embeddings: &[Embedding], min_sim: f32) -> Option<Prototype> {
    let dim = embeddings.first()?.dim();
    if embeddings.iter().any(|e| e.dim() != dim) {
        return None;
    }
    let mean_of = |keep: &dyn Fn(usize) -> bool| {
        let mut sum = vec![0f32; dim];
        for (i, e) in embeddings.iter().enumerate() {
            if keep(i) {
                for (s, v) in sum.iter_mut().zip(e.as_slice()) {
                    *s += v;
                }
            }
        }
        Embedding::new(sum)
    };
    let mean = mean_of(&|_| true)?;
    let mut outliers = Vec::new();
    if embeddings.len() >= 3 {
        let sims: Vec<f32> = embeddings.iter().map(|e| e.cosine(&mean)).collect();
        let avg = sims.iter().sum::<f32>() / sims.len() as f32;
        let sd = (sims.iter().map(|s| (s - avg).powi(2)).sum::<f32>() / sims.len() as f32).sqrt();
        let cut = (avg - 3.0 * sd).min(avg - 0.15);
        outliers = (0..sims.len())
            .filter(|i| sims[*i] < min_sim || sims[*i] < cut)
            .collect();
        if outliers.len() * 2 >= embeddings.len() {
            outliers.clear();
        }
    }
    let vector = if outliers.is_empty() {
        mean
    } else {
        mean_of(&|i| !outliers.contains(&i))?
    };
    Some(Prototype { vector, outliers })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(v: &[f32]) -> Embedding {
        Embedding::new(v.to_vec()).unwrap()
    }

    #[test]
    fn threshold_respects_fmr() {
        let imp: Vec<f32> = (0..1000).map(|i| i as f32 / 1000.0).collect();
        for fmr in [0.0, 0.001, 0.01, 0.1, 0.5] {
            let t = threshold_at_fmr(&imp, fmr).unwrap();
            let got = imp.iter().filter(|s| **s >= t).count() as f32 / imp.len() as f32;
            assert!(got <= fmr + 1e-6, "fmr {fmr} got {got}");
        }
        assert!(threshold_at_fmr(&[], 0.1).is_none());
        assert!(threshold_at_fmr(&[0.1], 1.5).is_none());
        assert!(threshold_at_fmr(&[f32::NAN], 0.1).is_none());
        assert_eq!(threshold_at_fmr(&[0.2, 0.4], 1.0), Some(0.2));
    }

    #[test]
    fn platt_separates_classes() {
        let g = [0.7, 0.8, 0.75, 0.9, 0.65, 0.5];
        let i = [0.1, 0.0, 0.2, -0.1, 0.15, 0.45];
        let (a, b) = fit_platt(&g, &i).unwrap();
        let p = |s: f32| 1.0 / (1.0 + (-(a * s + b)).exp());
        assert!(a > 0.0);
        assert!(p(0.8) > 0.9 && p(0.0) < 0.1);
        assert!(fit_platt(&[], &i).is_none());
    }

    #[test]
    fn calibrate_needs_enough_data() {
        let g: Vec<f32> = (0..50).map(|i| 0.5 + i as f32 / 200.0).collect();
        let i: Vec<f32> = (0..500).map(|i| -0.2 + i as f32 / 1000.0).collect();
        let c = calibrate(&g, &i, 0.01).unwrap();
        assert!(c.fmr <= 0.01);
        assert!(c.thresholds.possible <= c.thresholds.threshold);
        assert!(c.thresholds.calibrated);
        assert_eq!((c.genuine, c.impostor), (50, 500));
        assert!(calibrate(&g[..2], &i, 0.01).is_none());
    }

    #[test]
    fn prototype_rejects_outliers() {
        let mut faces: Vec<Embedding> = (0..6).map(|i| e(&[1.0, 0.05 * i as f32, 0.0])).collect();
        faces.push(e(&[0.0, 0.0, 1.0]));
        let p = prototype(&faces, 0.5).unwrap();
        assert_eq!(p.outliers, vec![6]);
        assert!(p.vector.cosine(&e(&[1.0, 0.1, 0.0])) > 0.99);
        let two = prototype(&faces[5..], 0.5).unwrap();
        assert!(two.outliers.is_empty());
        assert!(prototype(&[], 0.5).is_none());
        assert!(prototype(&[e(&[1.0]), e(&[1.0, 0.0])], 0.5).is_none());
    }

    #[test]
    fn possible_band_survives_few_impostors() {
        let genuine = [0.7, 0.75, 0.8, 0.85, 0.9, 0.95];
        let impostor = [0.1, 0.12, 0.15, 0.2, 0.25, 0.3];
        let c = calibrate(&genuine, &impostor, 0.001).unwrap();
        assert!(c.thresholds.threshold - c.thresholds.possible >= MIN_POSSIBLE_GAP - 1e-6);
    }
}
