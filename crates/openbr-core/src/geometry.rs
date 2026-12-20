//! Points, boxes, 2D similarity transforms and affine warping.

use image::{Rgb, RgbImage};
use serde::{Deserialize, Serialize};

/// A point in pixel coordinates; pixel centers are at whole numbers.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point {
    /// Horizontal position.
    pub x: f32,
    /// Vertical position.
    pub y: f32,
}

impl Point {
    /// A point at `(x, y)`.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// An axis-aligned box: top left corner, width and height.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width, never negative for boxes made by this crate.
    pub width: f32,
    /// Height, never negative for boxes made by this crate.
    pub height: f32,
}

impl Rect {
    /// A box from its corner and size.
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Width times height, 0 for empty or inverted boxes.
    pub fn area(&self) -> f32 {
        self.width.max(0.0) * self.height.max(0.0)
    }

    /// Intersection over union, in `[0, 1]`; 0 when either box is empty.
    ///
    /// ```
    /// use openbr_core::geometry::Rect;
    /// let a = Rect::new(0.0, 0.0, 10.0, 10.0);
    /// assert_eq!(a.iou(&a), 1.0);
    /// assert_eq!(a.iou(&Rect::new(20.0, 0.0, 10.0, 10.0)), 0.0);
    /// ```
    pub fn iou(&self, other: &Rect) -> f32 {
        let x1 = self.x.max(other.x);
        let y1 = self.y.max(other.y);
        let x2 = (self.x + self.width).min(other.x + other.width);
        let y2 = (self.y + self.height).min(other.y + other.height);
        let inter = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
        let union = self.area() + other.area() - inter;
        if union <= 0.0 || !union.is_finite() {
            0.0
        } else {
            (inter / union).clamp(0.0, 1.0)
        }
    }

    /// The box clipped to an image of `width` x `height`.
    pub fn clip(&self, width: u32, height: u32) -> Rect {
        let (w, h) = (width as f32, height as f32);
        let x1 = self.x.clamp(0.0, w);
        let y1 = self.y.clamp(0.0, h);
        let x2 = (self.x + self.width).clamp(0.0, w);
        let y2 = (self.y + self.height).clamp(0.0, h);
        Rect::new(x1, y1, (x2 - x1).max(0.0), (y2 - y1).max(0.0))
    }
}

/// A similarity transform (rotation, uniform scale, translation):
/// `x' = a*x - b*y + tx`, `y' = b*x + a*y + ty`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Similarity {
    /// `scale * cos(angle)`.
    pub a: f32,
    /// `scale * sin(angle)`.
    pub b: f32,
    /// Horizontal translation.
    pub tx: f32,
    /// Vertical translation.
    pub ty: f32,
}

impl Similarity {
    /// The identity transform.
    pub const IDENTITY: Similarity = Similarity {
        a: 1.0,
        b: 0.0,
        tx: 0.0,
        ty: 0.0,
    };

    /// The least squares similarity that maps `src` onto `dst` (the 2D case
    /// of Umeyama's method, without reflection).
    ///
    /// Returns `None` when the slices differ in length, hold fewer than two
    /// points, contain non-finite values or all `src` points coincide.
    ///
    /// ```
    /// use openbr_core::geometry::{Point, Similarity};
    /// let src = [Point::new(0.0, 0.0), Point::new(1.0, 0.0)];
    /// let dst = [Point::new(10.0, 10.0), Point::new(10.0, 12.0)];
    /// let t = Similarity::estimate(&src, &dst).unwrap();
    /// let p = t.apply(Point::new(1.0, 0.0));
    /// assert!((p.x - 10.0).abs() < 1e-4 && (p.y - 12.0).abs() < 1e-4);
    /// ```
    pub fn estimate(src: &[Point], dst: &[Point]) -> Option<Similarity> {
        if src.len() != dst.len() || src.len() < 2 {
            return None;
        }
        if src
            .iter()
            .chain(dst)
            .any(|p| !p.x.is_finite() || !p.y.is_finite())
        {
            return None;
        }
        let n = src.len() as f64;
        let mean = |ps: &[Point]| {
            let (sx, sy) = ps.iter().fold((0.0f64, 0.0f64), |(sx, sy), p| {
                (sx + p.x as f64, sy + p.y as f64)
            });
            (sx / n, sy / n)
        };
        let (msx, msy) = mean(src);
        let (mdx, mdy) = mean(dst);
        let (mut num_a, mut num_b, mut den) = (0.0f64, 0.0f64, 0.0f64);
        for (s, d) in src.iter().zip(dst) {
            let (xs, ys) = (s.x as f64 - msx, s.y as f64 - msy);
            let (xd, yd) = (d.x as f64 - mdx, d.y as f64 - mdy);
            num_a += xs * xd + ys * yd;
            num_b += xs * yd - ys * xd;
            den += xs * xs + ys * ys;
        }
        if den <= f64::EPSILON {
            return None;
        }
        let a = num_a / den;
        let b = num_b / den;
        let tx = mdx - (a * msx - b * msy);
        let ty = mdy - (b * msx + a * msy);
        let t = Similarity {
            a: a as f32,
            b: b as f32,
            tx: tx as f32,
            ty: ty as f32,
        };
        t.is_finite().then_some(t)
    }

    /// Maps a point.
    pub fn apply(&self, p: Point) -> Point {
        Point::new(
            self.a * p.x - self.b * p.y + self.tx,
            self.b * p.x + self.a * p.y + self.ty,
        )
    }

    /// The scale factor.
    pub fn scale(&self) -> f32 {
        (self.a * self.a + self.b * self.b).sqrt()
    }

    /// The inverse transform, or `None` when the scale is zero.
    pub fn inverse(&self) -> Option<Similarity> {
        let s2 = self.a * self.a + self.b * self.b;
        if s2 <= f32::EPSILON || !s2.is_finite() {
            return None;
        }
        let a = self.a / s2;
        let b = -self.b / s2;
        let tx = -(a * self.tx - b * self.ty);
        let ty = -(b * self.tx + a * self.ty);
        Some(Similarity { a, b, tx, ty })
    }

    fn is_finite(&self) -> bool {
        self.a.is_finite() && self.b.is_finite() && self.tx.is_finite() && self.ty.is_finite()
    }
}

/// Warps `src` into a new `width` x `height` image, where `t` maps source
/// coordinates to output coordinates. Bilinear sampling; pixels that map
/// outside the source are black. Returns `None` when `t` can't be inverted.
pub fn warp_similarity(
    src: &RgbImage,
    t: &Similarity,
    width: u32,
    height: u32,
) -> Option<RgbImage> {
    let inv = t.inverse()?;
    let mut out = RgbImage::new(width, height);
    for (x, y, px) in out.enumerate_pixels_mut() {
        let p = inv.apply(Point::new(x as f32, y as f32));
        *px = sample_bilinear(src, p.x, p.y);
    }
    Some(out)
}

/// Samples `img` at a fractional position; black outside the image.
pub fn sample_bilinear(img: &RgbImage, x: f32, y: f32) -> Rgb<u8> {
    let (w, h) = img.dimensions();
    if !x.is_finite() || !y.is_finite() || w == 0 || h == 0 {
        return Rgb([0, 0, 0]);
    }
    if x <= -1.0 || y <= -1.0 || x >= w as f32 || y >= h as f32 {
        return Rgb([0, 0, 0]);
    }
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let get = |xi: f32, yi: f32| -> [f32; 3] {
        if xi < 0.0 || yi < 0.0 || xi >= w as f32 || yi >= h as f32 {
            [0.0; 3]
        } else {
            let p = img.get_pixel(xi as u32, yi as u32).0;
            [p[0] as f32, p[1] as f32, p[2] as f32]
        }
    };
    let p00 = get(x0, y0);
    let p10 = get(x0 + 1.0, y0);
    let p01 = get(x0, y0 + 1.0);
    let p11 = get(x0 + 1.0, y0 + 1.0);
    let mut out = [0u8; 3];
    for c in 0..3 {
        let top = p00[c] * (1.0 - fx) + p10[c] * fx;
        let bottom = p01[c] * (1.0 - fx) + p11[c] * fx;
        out[c] = (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
    }
    Rgb(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Point, b: Point) -> bool {
        (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3
    }

    #[test]
    fn estimate_recovers_a_known_transform() {
        let angle = 0.3f32;
        let scale = 1.7f32;
        let truth = Similarity {
            a: scale * angle.cos(),
            b: scale * angle.sin(),
            tx: 12.5,
            ty: -4.0,
        };
        let src = [
            Point::new(10.0, 20.0),
            Point::new(50.0, 22.0),
            Point::new(30.0, 40.0),
            Point::new(15.0, 60.0),
            Point::new(45.0, 61.0),
        ];
        let dst: Vec<Point> = src.iter().map(|p| truth.apply(*p)).collect();
        let t = Similarity::estimate(&src, &dst).unwrap();
        assert!((t.a - truth.a).abs() < 1e-4);
        assert!((t.b - truth.b).abs() < 1e-4);
        assert!((t.tx - truth.tx).abs() < 1e-2);
        assert!((t.ty - truth.ty).abs() < 1e-2);
        assert!((t.scale() - scale).abs() < 1e-4);
    }

    #[test]
    fn estimate_rejects_degenerate_input() {
        let p = Point::new(1.0, 1.0);
        assert!(Similarity::estimate(&[p, p], &[p, Point::new(2.0, 2.0)]).is_none());
        assert!(Similarity::estimate(&[p], &[p]).is_none());
        assert!(Similarity::estimate(&[p, p], &[p]).is_none());
        let nan = Point::new(f32::NAN, 0.0);
        assert!(Similarity::estimate(&[p, nan], &[p, p]).is_none());
    }

    #[test]
    fn inverse_round_trips() {
        let t = Similarity {
            a: 0.8,
            b: -0.6,
            tx: 3.0,
            ty: 7.0,
        };
        let inv = t.inverse().unwrap();
        let p = Point::new(4.0, -9.0);
        assert!(close(inv.apply(t.apply(p)), p));
        let zero = Similarity {
            a: 0.0,
            b: 0.0,
            tx: 1.0,
            ty: 1.0,
        };
        assert!(zero.inverse().is_none());
    }

    #[test]
    fn identity_warp_copies_the_image() {
        let img = RgbImage::from_fn(9, 7, |x, y| Rgb([x as u8 * 20, y as u8 * 30, 5]));
        let out = warp_similarity(&img, &Similarity::IDENTITY, 9, 7).unwrap();
        assert_eq!(out, img);
    }

    #[test]
    fn translation_warp_moves_pixels_and_fills_black() {
        let img = RgbImage::from_fn(4, 4, |x, y| Rgb([(1 + x + 4 * y) as u8, 0, 0]));
        let t = Similarity {
            tx: 1.0,
            ..Similarity::IDENTITY
        };
        let out = warp_similarity(&img, &t, 4, 4).unwrap();
        assert_eq!(out.get_pixel(1, 0), img.get_pixel(0, 0));
        assert_eq!(out.get_pixel(0, 0), &Rgb([0, 0, 0]));
    }

    #[test]
    fn bilinear_sampling_interpolates() {
        let img = RgbImage::from_fn(2, 1, |x, _| Rgb([x as u8 * 100, 0, 0]));
        assert_eq!(sample_bilinear(&img, 0.5, 0.0).0[0], 50);
        assert_eq!(sample_bilinear(&img, f32::NAN, 0.0).0[0], 0);
        assert_eq!(sample_bilinear(&img, 5.0, 0.0).0[0], 0);
    }

    #[test]
    fn iou_and_clip() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 0.0, 10.0, 10.0);
        assert!((a.iou(&b) - 50.0 / 150.0).abs() < 1e-6);
        assert_eq!(Rect::new(0.0, 0.0, 0.0, 0.0).iou(&a), 0.0);
        let c = Rect::new(-5.0, -5.0, 20.0, 20.0).clip(8, 6);
        assert_eq!(c, Rect::new(0.0, 0.0, 8.0, 6.0));
    }
}
