//! Faces, YuNet output decoding and non-maximum suppression.

use serde::{Deserialize, Serialize};

use crate::geometry::{Point, Rect};

/// A detected face: its box, confidence and five landmarks (right eye,
/// left eye, nose tip, right and left mouth corners, as seen in the image:
/// the first eye is the one further left).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Face {
    /// Bounding box in image pixels.
    pub bbox: Rect,
    /// Detector confidence in `[0, 1]`.
    pub score: f32,
    /// The five landmarks.
    pub landmarks: [Point; 5],
}

impl Face {
    /// The same face with every coordinate multiplied by `s`.
    pub fn scaled(&self, s: f32) -> Face {
        let mut f = *self;
        f.bbox = Rect::new(
            self.bbox.x * s,
            self.bbox.y * s,
            self.bbox.width * s,
            self.bbox.height * s,
        );
        for p in f.landmarks.iter_mut() {
            p.x *= s;
            p.y *= s;
        }
        f
    }
}

impl From<&Face> for openbr_api::DetectedFace {
    fn from(f: &Face) -> Self {
        openbr_api::DetectedFace {
            bbox: openbr_api::BBox {
                x: f.bbox.x,
                y: f.bbox.y,
                width: f.bbox.width,
                height: f.bbox.height,
            },
            score: f.score,
            landmarks: f.landmarks.map(|p| openbr_api::Point { x: p.x, y: p.y }),
            pose: crate::pose::estimate(&f.landmarks).map(|p| openbr_api::HeadPose {
                yaw: p.yaw,
                pitch: p.pitch,
                roll: p.roll,
            }),
        }
    }
}

impl From<&openbr_api::DetectedFace> for Face {
    fn from(f: &openbr_api::DetectedFace) -> Self {
        Face {
            bbox: Rect::new(f.bbox.x, f.bbox.y, f.bbox.width, f.bbox.height),
            score: f.score,
            landmarks: f.landmarks.map(|p| Point::new(p.x, p.y)),
        }
    }
}

/// Detection settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectParams {
    /// Faces scoring below this are dropped.
    pub score_threshold: f32,
    /// Boxes overlapping a better one by more than this IoU are dropped.
    pub nms_threshold: f32,
    /// At most this many faces are returned.
    pub max_faces: usize,
}

impl Default for DetectParams {
    fn default() -> Self {
        // The same defaults as OpenCV's FaceDetectorYN.
        Self {
            score_threshold: 0.9,
            nms_threshold: 0.3,
            max_faces: 200,
        }
    }
}

/// One stride level of YuNet's output, each a flat slice in row-major
/// anchor order: `cls` and `obj` hold one value per anchor, `bbox` four and
/// `kps` ten.
#[derive(Debug, Clone, Copy)]
pub struct YunetLevel<'a> {
    /// Anchor spacing in input pixels (8, 16 or 32).
    pub stride: usize,
    /// Class scores.
    pub cls: &'a [f32],
    /// Objectness scores.
    pub obj: &'a [f32],
    /// Box offsets: dx, dy, log w, log h.
    pub bbox: &'a [f32],
    /// Landmark offsets, five x/y pairs.
    pub kps: &'a [f32],
}

/// Decodes YuNet (2023mar) outputs for an input of `width` x `height`
/// pixels into faces above `params.score_threshold`, in input coordinates,
/// before NMS. Levels with slices of the wrong length are skipped.
pub fn decode_yunet(
    levels: &[YunetLevel<'_>],
    width: usize,
    height: usize,
    params: &DetectParams,
) -> Vec<Face> {
    let mut faces = Vec::new();
    for lvl in levels {
        if lvl.stride == 0 {
            continue;
        }
        let cols = width / lvl.stride;
        let rows = height / lvl.stride;
        let n = cols * rows;
        if lvl.cls.len() != n
            || lvl.obj.len() != n
            || lvl.bbox.len() != n * 4
            || lvl.kps.len() != n * 10
        {
            continue;
        }
        let s = lvl.stride as f32;
        for r in 0..rows {
            for c in 0..cols {
                let i = r * cols + c;
                let cls = lvl.cls[i].clamp(0.0, 1.0);
                let obj = lvl.obj[i].clamp(0.0, 1.0);
                let score = (cls * obj).sqrt();
                if score.is_nan() || score < params.score_threshold {
                    continue;
                }
                let b = &lvl.bbox[i * 4..i * 4 + 4];
                let cx = (c as f32 + b[0]) * s;
                let cy = (r as f32 + b[1]) * s;
                let w = b[2].exp() * s;
                let h = b[3].exp() * s;
                if ![cx, cy, w, h].iter().all(|v| v.is_finite()) {
                    continue;
                }
                let k = &lvl.kps[i * 10..i * 10 + 10];
                let mut landmarks = [Point::default(); 5];
                for (j, p) in landmarks.iter_mut().enumerate() {
                    *p = Point::new((k[2 * j] + c as f32) * s, (k[2 * j + 1] + r as f32) * s);
                }
                faces.push(Face {
                    bbox: Rect::new(cx - w / 2.0, cy - h / 2.0, w, h),
                    score,
                    landmarks,
                });
            }
        }
    }
    faces
}

/// Greedy non-maximum suppression: keeps the best scoring faces, drops any
/// overlapping a kept one by more than `iou`, returns at most `max` faces
/// sorted by score.
pub fn nms(mut faces: Vec<Face>, iou: f32, max: usize) -> Vec<Face> {
    faces.retain(|f| f.score.is_finite());
    faces.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Face> = Vec::new();
    for f in faces {
        if kept.len() >= max {
            break;
        }
        if kept.iter().all(|k| k.bbox.iou(&f.bbox) <= iou) {
            kept.push(f);
        }
    }
    kept
}

/// The largest face by box area, if any.
pub fn largest(faces: &[Face]) -> Option<&Face> {
    faces
        .iter()
        .max_by(|a, b| a.bbox.area().total_cmp(&b.bbox.area()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(x: f32, score: f32) -> Face {
        Face {
            bbox: Rect::new(x, 0.0, 10.0, 10.0),
            score,
            landmarks: [Point::default(); 5],
        }
    }

    #[test]
    fn nms_drops_overlaps_and_sorts() {
        let out = nms(
            vec![
                face(0.0, 0.8),
                face(1.0, 0.9),
                face(50.0, 0.85),
                face(0.0, f32::NAN),
            ],
            0.3,
            10,
        );
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].score, 0.9);
        assert_eq!(out[1].bbox.x, 50.0);
        assert_eq!(nms(vec![face(0.0, 0.8), face(50.0, 0.7)], 0.3, 1).len(), 1);
    }

    #[test]
    fn largest_picks_by_area() {
        let mut big = face(0.0, 0.5);
        big.bbox.width = 30.0;
        let faces = [face(0.0, 0.9), big];
        assert_eq!(largest(&faces).unwrap().bbox.width, 30.0);
        assert!(largest(&[]).is_none());
    }

    #[test]
    fn decodes_one_anchor() {
        // A 16x16 input at stride 8 has 2x2 anchors; light up anchor (r=1, c=0).
        let mut cls = vec![0.0; 4];
        let mut obj = vec![0.0; 4];
        let mut bbox = vec![0.0; 16];
        let mut kps = vec![0.0; 40];
        cls[2] = 0.9025;
        obj[2] = 1.0;
        bbox[8..12].copy_from_slice(&[0.5, 0.5, 0.0, (2.0f32).ln()]);
        kps[20..30].copy_from_slice(&[0.25, 0.25, 0.75, 0.25, 0.5, 0.5, 0.3, 0.75, 0.7, 0.75]);
        let lvl = YunetLevel {
            stride: 8,
            cls: &cls,
            obj: &obj,
            bbox: &bbox,
            kps: &kps,
        };
        let faces = decode_yunet(&[lvl], 16, 16, &DetectParams::default());
        assert_eq!(faces.len(), 1);
        let f = faces[0];
        assert!((f.score - 0.95).abs() < 1e-6);
        assert_eq!(f.bbox, Rect::new(0.0, 4.0, 8.0, 16.0));
        assert_eq!(f.landmarks[0], Point::new(2.0, 10.0));
        assert_eq!(f.landmarks[4], Point::new(5.6, 14.0));
    }

    #[test]
    fn decode_skips_malformed_levels() {
        let lvl = YunetLevel {
            stride: 8,
            cls: &[1.0],
            obj: &[1.0],
            bbox: &[0.0; 4],
            kps: &[0.0; 10],
        };
        assert!(decode_yunet(&[lvl], 16, 16, &DetectParams::default()).is_empty());
        let zero = YunetLevel { stride: 0, ..lvl };
        assert!(decode_yunet(&[zero], 16, 16, &DetectParams::default()).is_empty());
    }

    #[test]
    fn scaled_scales_everything() {
        let mut f = face(2.0, 0.9);
        f.landmarks[1] = Point::new(4.0, 6.0);
        let s = f.scaled(0.5);
        assert_eq!(s.bbox, Rect::new(1.0, 0.0, 5.0, 5.0));
        assert_eq!(s.landmarks[1], Point::new(2.0, 3.0));
    }
}
