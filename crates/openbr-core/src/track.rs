//! A simple face tracker for video: detections in consecutive sampled
//! frames are joined into tracks by box overlap and embedding similarity,
//! so one person walking through the frame is one track.

use image::RgbImage;

use crate::detect::Face;
use crate::embedding::Embedding;

/// Tracker settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackerParams {
    /// Box overlap at or above which a detection can continue a track.
    pub min_iou: f32,
    /// Embedding similarity at or above which a detection can continue a
    /// track even without overlap (fast motion, a missed frame).
    pub min_similarity: f32,
    /// A track ends after this many sampled frames without a detection.
    pub max_gap: u64,
}

impl Default for TrackerParams {
    fn default() -> Self {
        Self {
            min_iou: 0.3,
            min_similarity: 0.5,
            max_gap: 5,
        }
    }
}

/// One face in one frame, ready for the tracker.
#[derive(Debug, Clone)]
pub struct Detection {
    /// The face.
    pub face: Face,
    /// Its embedding.
    pub embedding: Embedding,
    /// Its quality score.
    pub quality: f32,
    /// Its aligned crop.
    pub crop: RgbImage,
}

/// A face followed across frames.
#[derive(Debug, Clone)]
pub struct Track {
    /// Unique within one tracker, from 1.
    pub id: u64,
    /// First and last sampled frame index.
    pub first_frame: u64,
    /// See `first_frame`.
    pub last_frame: u64,
    /// First and last time, in milliseconds from the start.
    pub first_ms: u64,
    /// See `first_ms`.
    pub last_ms: u64,
    /// Number of detections joined.
    pub detections: u64,
    /// The best quality detection, with its frame index and time.
    pub best: Detection,
    /// Frame index of `best`.
    pub best_frame: u64,
    /// Time of `best`.
    pub best_ms: u64,
    sum: Vec<f32>,
    last_face: Face,
}

impl Track {
    /// The mean embedding of every detection in the track.
    pub fn embedding(&self) -> Embedding {
        Embedding::new(self.sum.clone()).unwrap_or_else(|| self.best.embedding.clone())
    }
}

/// Joins detections into tracks frame by frame.
#[derive(Debug)]
pub struct Tracker {
    params: TrackerParams,
    active: Vec<Track>,
    next_id: u64,
}

/// What changed with one frame.
#[derive(Debug, Default)]
pub struct Update {
    /// Ids of tracks started in this frame.
    pub started: Vec<u64>,
    /// Tracks that ended because they went unseen for too long.
    pub ended: Vec<Track>,
}

impl Tracker {
    /// An empty tracker.
    pub fn new(params: TrackerParams) -> Self {
        Self {
            params,
            active: Vec::new(),
            next_id: 1,
        }
    }

    /// The tracks still open.
    pub fn active(&self) -> &[Track] {
        &self.active
    }

    /// A track by id, if still open.
    pub fn get(&self, id: u64) -> Option<&Track> {
        self.active.iter().find(|t| t.id == id)
    }

    /// Adds one frame's detections. Each detection joins the open track it
    /// fits best (overlap plus similarity, greedily) or starts a new one.
    pub fn update(&mut self, frame: u64, ms: u64, detections: Vec<Detection>) -> Update {
        let mut out = Update::default();
        let gap = self.params.max_gap;
        let (ended, active): (Vec<Track>, Vec<Track>) = std::mem::take(&mut self.active)
            .into_iter()
            .partition(|t| frame.saturating_sub(t.last_frame) > gap);
        self.active = active;
        out.ended = ended;
        let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
        for (ti, t) in self.active.iter().enumerate() {
            let te = t.embedding();
            for (di, d) in detections.iter().enumerate() {
                let iou = t.last_face.bbox.iou(&d.face.bbox);
                let sim = te.cosine(&d.embedding);
                if iou >= self.params.min_iou || sim >= self.params.min_similarity {
                    pairs.push((iou + sim, ti, di));
                }
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut track_used = vec![false; self.active.len()];
        let mut det_track: Vec<Option<usize>> = vec![None; detections.len()];
        for (_, ti, di) in pairs {
            if !track_used[ti] && det_track[di].is_none() {
                track_used[ti] = true;
                det_track[di] = Some(ti);
            }
        }
        for (d, ti) in detections.into_iter().zip(det_track) {
            match ti {
                Some(ti) => {
                    let t = &mut self.active[ti];
                    t.last_frame = frame;
                    t.last_ms = ms;
                    t.detections += 1;
                    t.last_face = d.face;
                    if t.sum.len() == d.embedding.dim() {
                        for (s, v) in t.sum.iter_mut().zip(d.embedding.as_slice()) {
                            *s += v;
                        }
                    }
                    if d.quality > t.best.quality {
                        t.best = d;
                        t.best_frame = frame;
                        t.best_ms = ms;
                    }
                }
                None => {
                    let id = self.next_id;
                    self.next_id += 1;
                    out.started.push(id);
                    self.active.push(Track {
                        id,
                        first_frame: frame,
                        last_frame: frame,
                        first_ms: ms,
                        last_ms: ms,
                        detections: 1,
                        sum: d.embedding.as_slice().to_vec(),
                        last_face: d.face,
                        best: d,
                        best_frame: frame,
                        best_ms: ms,
                    });
                }
            }
        }
        out
    }

    /// Ends every open track, as at the end of the video.
    pub fn finish(&mut self) -> Vec<Track> {
        std::mem::take(&mut self.active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{Point, Rect};

    fn det(x: f32, emb: &[f32], quality: f32) -> Detection {
        Detection {
            face: Face {
                bbox: Rect::new(x, 10.0, 50.0, 50.0),
                score: 0.9,
                landmarks: [Point::default(); 5],
            },
            embedding: Embedding::new(emb.to_vec()).unwrap(),
            quality,
            crop: RgbImage::new(1, 1),
        }
    }

    #[test]
    fn one_moving_face_is_one_track() {
        let mut t = Tracker::new(TrackerParams::default());
        let mut started = 0;
        for f in 0..10u64 {
            let u = t.update(
                f,
                f * 500,
                vec![det(f as f32 * 5.0, &[1.0, 0.0], f as f32 / 10.0)],
            );
            started += u.started.len();
            assert!(u.ended.is_empty());
        }
        assert_eq!(started, 1);
        let tracks = t.finish();
        assert_eq!(tracks.len(), 1);
        let tr = &tracks[0];
        assert_eq!((tr.first_frame, tr.last_frame, tr.detections), (0, 9, 10));
        assert_eq!((tr.best_frame, tr.best_ms, tr.last_ms), (9, 4500, 4500));
    }

    #[test]
    fn two_people_two_tracks_and_gaps_end_tracks() {
        let p = TrackerParams {
            max_gap: 2,
            ..Default::default()
        };
        let mut t = Tracker::new(p);
        let u = t.update(
            0,
            0,
            vec![det(0.0, &[1.0, 0.0], 0.5), det(300.0, &[0.0, 1.0], 0.5)],
        );
        assert_eq!(u.started.len(), 2);
        // The second person jumps across the frame but keeps their track by embedding.
        let u = t.update(
            1,
            100,
            vec![det(2.0, &[1.0, 0.0], 0.5), det(150.0, &[0.0, 1.0], 0.5)],
        );
        assert!(u.started.is_empty());
        assert_eq!(t.active().len(), 2);
        t.update(2, 200, vec![det(4.0, &[1.0, 0.0], 0.5)]);
        t.update(3, 300, vec![det(6.0, &[1.0, 0.0], 0.5)]);
        let u = t.update(4, 400, vec![det(8.0, &[1.0, 0.0], 0.5)]);
        assert_eq!(u.ended.len(), 1);
        assert_eq!(u.ended[0].last_frame, 1);
        assert_eq!(t.active().len(), 1);
        assert!(t.get(1).is_some());
        // A new face where an expired track was starts its own track.
        let u = t.update(9, 900, vec![det(8.0, &[0.0, 1.0], 0.5)]);
        assert_eq!(u.ended.len(), 1);
        assert_eq!(u.started.len(), 1);
    }

    #[test]
    fn different_face_in_the_same_place_starts_a_track() {
        let p = TrackerParams {
            min_iou: 0.95,
            ..Default::default()
        };
        let mut t = Tracker::new(p);
        t.update(0, 0, vec![det(0.0, &[1.0, 0.0], 0.5)]);
        let u = t.update(1, 1, vec![det(10.0, &[0.0, 1.0], 0.5)]);
        assert_eq!(u.started, vec![2]);
    }
}
