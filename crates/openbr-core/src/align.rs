//! Face alignment: a similarity transform from the five detected landmarks
//! to the recognizer's reference positions, then a warp to its input size.

use image::RgbImage;

use crate::detect::Face;
use crate::geometry::{Point, Similarity, warp_similarity};
use crate::{Error, Result};

/// Side of the aligned face crop SFace expects.
pub const ALIGNED_SIZE: u32 = 112;

/// Where the five landmarks go in a 112x112 crop: the layout SFace was
/// trained on, the same one OpenCV's `FaceRecognizerSF::alignCrop` uses.
pub const REFERENCE_112: [Point; 5] = [
    Point::new(38.2946, 51.6963),
    Point::new(73.5318, 51.5014),
    Point::new(56.0252, 71.7366),
    Point::new(41.5493, 92.3655),
    Point::new(70.7299, 92.2041),
];

/// The transform from image coordinates to the aligned crop, or an error
/// when the landmarks are degenerate (all in one spot, or not finite).
pub fn alignment_transform(landmarks: &[Point; 5]) -> Result<Similarity> {
    Similarity::estimate(landmarks, &REFERENCE_112)
        .ok_or_else(|| Error::Invalid("face landmarks are degenerate".into()))
}

/// Cuts out the face and warps it to a 112x112 crop with the landmarks at
/// [`REFERENCE_112`].
///
/// ```
/// use openbr_core::align::{align, REFERENCE_112, ALIGNED_SIZE};
/// use openbr_core::detect::Face;
/// use openbr_core::geometry::Rect;
///
/// let img = image::RgbImage::new(200, 200);
/// let face = Face { bbox: Rect::new(0.0, 0.0, 112.0, 112.0), score: 1.0, landmarks: REFERENCE_112 };
/// assert_eq!(align(&img, &face).unwrap().dimensions(), (ALIGNED_SIZE, ALIGNED_SIZE));
/// ```
pub fn align(img: &RgbImage, face: &Face) -> Result<RgbImage> {
    let t = alignment_transform(&face.landmarks)?;
    warp_similarity(img, &t, ALIGNED_SIZE, ALIGNED_SIZE)
        .ok_or_else(|| Error::Invalid("face landmarks are degenerate".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;

    #[test]
    fn reference_landmarks_give_identity() {
        let t = alignment_transform(&REFERENCE_112).unwrap();
        assert!((t.a - 1.0).abs() < 1e-5 && t.b.abs() < 1e-5);
        assert!(t.tx.abs() < 1e-3 && t.ty.abs() < 1e-3);
    }

    #[test]
    fn scaled_and_shifted_face_maps_back_to_reference() {
        let lm = REFERENCE_112.map(|p| Point::new(p.x * 2.0 + 100.0, p.y * 2.0 + 40.0));
        let t = alignment_transform(&lm).unwrap();
        for (src, dst) in lm.iter().zip(REFERENCE_112.iter()) {
            let p = t.apply(*src);
            assert!((p.x - dst.x).abs() < 1e-3 && (p.y - dst.y).abs() < 1e-3);
        }
        assert!((t.scale() - 0.5).abs() < 1e-5);
    }

    #[test]
    fn aligned_crop_samples_the_face_region() {
        // A white square where the face is, black elsewhere.
        let img = RgbImage::from_fn(400, 400, |x, y| {
            if (100..324).contains(&x) && (40..264).contains(&y) {
                image::Rgb([255, 255, 255])
            } else {
                image::Rgb([0, 0, 0])
            }
        });
        let lm = REFERENCE_112.map(|p| Point::new(p.x * 2.0 + 100.0, p.y * 2.0 + 40.0));
        let face = Face {
            bbox: Rect::new(100.0, 40.0, 224.0, 224.0),
            score: 1.0,
            landmarks: lm,
        };
        let crop = align(&img, &face).unwrap();
        assert_eq!(crop.get_pixel(56, 56).0, [255, 255, 255]);
        assert_eq!(crop.get_pixel(5, 5).0, [255, 255, 255]);
    }

    #[test]
    fn degenerate_landmarks_are_an_error() {
        let face = Face {
            bbox: Rect::default(),
            score: 1.0,
            landmarks: [Point::new(3.0, 3.0); 5],
        };
        assert!(align(&RgbImage::new(10, 10), &face).is_err());
    }
}
