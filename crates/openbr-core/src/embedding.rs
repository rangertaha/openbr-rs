//! Face embeddings and cosine similarity.

use serde::{Deserialize, Serialize};

/// A face embedding, stored L2-normalized so the dot product is the cosine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Embedding(Vec<f32>);

impl Embedding {
    /// Normalizes `v` to unit length. Returns `None` for an empty vector,
    /// one with non-finite values, or the zero vector.
    ///
    /// ```
    /// use openbr_core::embedding::Embedding;
    /// let e = Embedding::new(vec![3.0, 4.0]).unwrap();
    /// assert_eq!(e.as_slice(), &[0.6, 0.8]);
    /// assert!(Embedding::new(vec![0.0, 0.0]).is_none());
    /// ```
    pub fn new(mut v: Vec<f32>) -> Option<Embedding> {
        if v.is_empty() || v.iter().any(|x| !x.is_finite()) {
            return None;
        }
        let norm = v
            .iter()
            .map(|x| (*x as f64) * (*x as f64))
            .sum::<f64>()
            .sqrt();
        if norm <= f64::EPSILON || !norm.is_finite() {
            return None;
        }
        for x in v.iter_mut() {
            *x = (*x as f64 / norm) as f32;
        }
        Some(Embedding(v))
    }

    /// Wraps a vector that is already unit length, as read from a gallery.
    pub(crate) fn from_normalized(v: Vec<f32>) -> Embedding {
        Embedding(v)
    }

    /// The values.
    pub fn as_slice(&self) -> &[f32] {
        &self.0
    }

    /// Number of dimensions.
    pub fn dim(&self) -> usize {
        self.0.len()
    }

    /// Cosine similarity in `[-1, 1]`; 0 when the dimensions differ.
    pub fn cosine(&self, other: &Embedding) -> f32 {
        cosine(&self.0, &other.0)
    }
}

/// Cosine similarity of two unit vectors (their dot product), clamped to
/// `[-1, 1]`. Returns 0 when the lengths differ or a value isn't finite.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    if dot.is_finite() {
        dot.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_of_known_vectors() {
        let a = Embedding::new(vec![1.0, 0.0]).unwrap();
        let b = Embedding::new(vec![0.0, 2.0]).unwrap();
        let c = Embedding::new(vec![-5.0, 0.0]).unwrap();
        let d = Embedding::new(vec![1.0, 1.0]).unwrap();
        assert_eq!(a.cosine(&a), 1.0);
        assert_eq!(a.cosine(&b), 0.0);
        assert_eq!(a.cosine(&c), -1.0);
        assert!((a.cosine(&d) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
    }

    #[test]
    fn mismatched_or_bad_input() {
        let a = Embedding::new(vec![1.0, 0.0]).unwrap();
        let b = Embedding::new(vec![1.0, 0.0, 0.0]).unwrap();
        assert_eq!(a.cosine(&b), 0.0);
        assert!(Embedding::new(vec![]).is_none());
        assert!(Embedding::new(vec![f32::NAN, 1.0]).is_none());
        assert!(Embedding::new(vec![f32::INFINITY]).is_none());
        assert_eq!(cosine(&[], &[]), 0.0);
        assert_eq!(cosine(&[f32::MAX, f32::MAX], &[f32::MAX, f32::MAX]), 0.0);
    }

    #[test]
    fn normalization_is_unit_length() {
        let e = Embedding::new(vec![1.0, 2.0, 3.0, 4.0]).unwrap();
        let n: f32 = e.as_slice().iter().map(|x| x * x).sum();
        assert!((n - 1.0).abs() < 1e-6);
        assert_eq!(e.dim(), 4);
    }
}
