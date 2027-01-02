//! Head pose (yaw, pitch, roll) estimated from the detector's five
//! landmarks by fitting a generic 3D face under scaled orthographic
//! projection.
//!
//! Five points and an average face give an estimate, not a true 3D
//! measurement: expect errors of several degrees, more for faces far from
//! the average shape or turned past about 60 degrees, where landmarks are
//! hidden.

use serde::{Deserialize, Serialize};

use crate::geometry::Point;

/// Head pose in degrees.
///
/// - `yaw`: turn left or right; positive when the face turns toward the
///   image's right edge.
/// - `pitch`: nod; positive when the face tilts up.
/// - `roll`: in-plane tilt; positive clockwise in the image.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct HeadPose {
    /// Degrees.
    pub yaw: f32,
    /// Degrees.
    pub pitch: f32,
    /// Degrees.
    pub roll: f32,
}

/// A generic face in millimetres, in landmark order (the eye and mouth
/// corner on the image's left first); x right, y down, z toward the camera.
pub const MODEL: [[f64; 3]; 5] = [
    [-32.0, -30.0, 0.0],
    [32.0, -30.0, 0.0],
    [0.0, 0.0, 24.0],
    [-24.0, 32.0, 2.0],
    [24.0, 32.0, 2.0],
];

fn solve4(mut a: [[f64; 4]; 4], mut b: [f64; 4]) -> Option<[f64; 4]> {
    for col in 0..4 {
        let pivot = (col..4).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for row in 0..4 {
            if row != col {
                let f = a[row][col] / a[col][col];
                for k in col..4 {
                    a[row][k] -= f * a[col][k];
                }
                b[row] -= f * b[col];
            }
        }
    }
    let x = [
        b[0] / a[0][0],
        b[1] / a[1][1],
        b[2] / a[2][2],
        b[3] / a[3][3],
    ];
    x.iter().all(|v| v.is_finite()).then_some(x)
}

fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Estimates the head pose from five landmarks. Returns `None` for
/// degenerate or non-finite landmarks.
///
/// ```
/// use openbr_core::geometry::Point;
/// use openbr_core::pose::{estimate, MODEL};
/// // The model seen straight on, scaled and shifted.
/// let lm = MODEL.map(|p| Point::new(100.0 + p[0] as f32 * 2.0, 80.0 + p[1] as f32 * 2.0));
/// let pose = estimate(&lm).unwrap();
/// assert!(pose.yaw.abs() < 1.0 && pose.pitch.abs() < 1.0 && pose.roll.abs() < 1.0);
/// ```
pub fn estimate(landmarks: &[Point; 5]) -> Option<HeadPose> {
    if landmarks
        .iter()
        .any(|p| !p.x.is_finite() || !p.y.is_finite())
    {
        return None;
    }
    // Least squares for the 2x4 projection [M | t] with x = M X + t.
    let mut ata = [[0f64; 4]; 4];
    let mut atx = [0f64; 4];
    let mut aty = [0f64; 4];
    for (m, p) in MODEL.iter().zip(landmarks) {
        let row = [m[0], m[1], m[2], 1.0];
        for i in 0..4 {
            for j in 0..4 {
                ata[i][j] += row[i] * row[j];
            }
            atx[i] += row[i] * p.x as f64;
            aty[i] += row[i] * p.y as f64;
        }
    }
    let px = solve4(ata, atx)?;
    let py = solve4(ata, aty)?;
    let m1 = [px[0], px[1], px[2]];
    let m2 = [py[0], py[1], py[2]];
    let (n1, n2) = (norm(m1), norm(m2));
    if n1 < 1e-9 || n2 < 1e-9 {
        return None;
    }
    let r1 = m1.map(|v| v / n1);
    let mut r2 = m2.map(|v| v / n2);
    // Make the second row orthogonal to the first.
    let d = r1[0] * r2[0] + r1[1] * r2[1] + r1[2] * r2[2];
    r2 = [r2[0] - d * r1[0], r2[1] - d * r1[1], r2[2] - d * r1[2]];
    let n2 = norm(r2);
    if n2 < 1e-9 {
        return None;
    }
    let r2 = r2.map(|v| v / n2);
    let r3 = cross(r1, r2);
    // R = Rz(roll) * Ry(yaw) * Rx(pitch), rows r1, r2, r3.
    let yaw = (-r3[0]).clamp(-1.0, 1.0).asin();
    let pitch = r3[1].atan2(r3[2]);
    let roll = r2[0].atan2(r1[0]);
    let pose = HeadPose {
        yaw: yaw.to_degrees() as f32,
        pitch: pitch.to_degrees() as f32,
        roll: roll.to_degrees() as f32,
    };
    (pose.yaw.is_finite() && pose.pitch.is_finite() && pose.roll.is_finite()).then_some(pose)
}

impl HeadPose {
    /// How far from frontal, in degrees: the length of (yaw, pitch).
    pub fn off_axis(&self) -> f32 {
        (self.yaw * self.yaw + self.pitch * self.pitch).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(yaw: f64, pitch: f64, roll: f64) -> [Point; 5] {
        let (a, b, g) = (pitch.to_radians(), yaw.to_radians(), roll.to_radians());
        let rx = [
            [1.0, 0.0, 0.0],
            [0.0, a.cos(), -a.sin()],
            [0.0, a.sin(), a.cos()],
        ];
        let ry = [
            [b.cos(), 0.0, b.sin()],
            [0.0, 1.0, 0.0],
            [-b.sin(), 0.0, b.cos()],
        ];
        let rz = [
            [g.cos(), -g.sin(), 0.0],
            [g.sin(), g.cos(), 0.0],
            [0.0, 0.0, 1.0],
        ];
        let mul = |p: [[f64; 3]; 3], q: [[f64; 3]; 3]| {
            let mut r = [[0.0; 3]; 3];
            for i in 0..3 {
                for j in 0..3 {
                    r[i][j] = (0..3).map(|k| p[i][k] * q[k][j]).sum();
                }
            }
            r
        };
        let r = mul(rz, mul(ry, rx));
        MODEL.map(|m| {
            let x: f64 = (0..3).map(|k| r[0][k] * m[k]).sum();
            let y: f64 = (0..3).map(|k| r[1][k] * m[k]).sum();
            Point::new((320.0 + 1.5 * x) as f32, (240.0 + 1.5 * y) as f32)
        })
    }

    #[test]
    fn recovers_known_angles() {
        for (yaw, pitch, roll) in [
            (0.0, 0.0, 0.0),
            (30.0, 0.0, 0.0),
            (-30.0, 0.0, 0.0),
            (0.0, 20.0, 0.0),
            (0.0, -20.0, 0.0),
            (0.0, 0.0, 15.0),
            (25.0, -15.0, 10.0),
            (-45.0, 10.0, -20.0),
        ] {
            let p = estimate(&project(yaw, pitch, roll)).unwrap();
            assert!((p.yaw as f64 - yaw).abs() < 3.0, "yaw {yaw}: {p:?}");
            assert!((p.pitch as f64 - pitch).abs() < 3.0, "pitch {pitch}: {p:?}");
            assert!((p.roll as f64 - roll).abs() < 3.0, "roll {roll}: {p:?}");
        }
    }

    #[test]
    fn noisy_landmarks_stay_close() {
        let mut lm = project(20.0, 10.0, 5.0);
        let noise = [
            (0.8, -0.5),
            (-0.6, 0.7),
            (0.5, 0.4),
            (-0.7, -0.3),
            (0.4, -0.8),
        ];
        for (p, (dx, dy)) in lm.iter_mut().zip(noise) {
            p.x += dx;
            p.y += dy;
        }
        let p = estimate(&lm).unwrap();
        assert!(
            (p.yaw - 20.0).abs() < 6.0
                && (p.pitch - 10.0).abs() < 6.0
                && (p.roll - 5.0).abs() < 4.0,
            "{p:?}"
        );
        assert!(p.off_axis() > 15.0);
    }

    #[test]
    fn degenerate_input() {
        assert!(estimate(&[Point::new(5.0, 5.0); 5]).is_none());
        let mut lm = project(0.0, 0.0, 0.0);
        lm[2].x = f32::NAN;
        assert!(estimate(&lm).is_none());
    }
}
