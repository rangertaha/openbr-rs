//! The ONNX engine: OpenCV Zoo's YuNet detector and SFace recognizer, run
//! on tract (pure Rust, no ONNX Runtime).

use std::path::Path;
use std::sync::Arc;

use image::RgbImage;
use image::imageops::{self, FilterType};
use tract_onnx::prelude::*;

use crate::align::ALIGNED_SIZE;
use crate::detect::{DetectParams, Face, YunetLevel, decode_yunet, nms};
use crate::embedding::Embedding;
use crate::engine::{Engine, EngineInfo};
use crate::models::{self, SFACE, YUNET};
use crate::{Error, Result};

/// YuNet 2023mar has a fixed 640x640 input; images are shrunk to fit and
/// padded with black.
pub const DETECTOR_SIZE: usize = 640;
/// SFace's cosine threshold from OpenCV's documentation.
pub const SFACE_THRESHOLD: f32 = 0.363;
const STRIDES: [usize; 3] = [8, 16, 32];

type Plan = Arc<TypedSimplePlan>;

/// YuNet plus SFace, loaded once and shared between threads.
pub struct OnnxEngine {
    detector: Plan,
    recognizer: Plan,
    params: DetectParams,
}

impl std::fmt::Debug for OnnxEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnnxEngine")
            .field("params", &self.params)
            .finish()
    }
}

fn model_err(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Model(format!("{}: {e}", path.display()))
}

fn load_plan(path: &Path, shape: [usize; 4]) -> Result<Plan> {
    let model = tract_onnx::onnx()
        .model_for_path(path)
        .map_err(|e| model_err(path, e))?
        .with_input_fact(0, f32::fact(shape).into())
        .map_err(|e| model_err(path, e))?
        .into_optimized()
        .map_err(|e| model_err(path, e))?
        .into_runnable()
        .map_err(|e| model_err(path, e))?;
    Ok(model)
}

impl OnnxEngine {
    /// Loads both models from `dir` after checking their SHA-256 sums
    /// against the pinned ones in [`models`].
    pub fn load(dir: &Path, params: DetectParams) -> Result<OnnxEngine> {
        for m in models::MODELS {
            if !models::verify(dir, &m)? {
                return Err(Error::Model(format!(
                    "{} is missing from {} (run `openbr models fetch`)",
                    m.file,
                    dir.display()
                )));
            }
        }
        Self::load_files(&dir.join(YUNET.file), &dir.join(SFACE.file), params)
    }

    /// Loads the models from explicit paths without checking sums.
    pub fn load_files(
        detector: &Path,
        recognizer: &Path,
        params: DetectParams,
    ) -> Result<OnnxEngine> {
        let s = ALIGNED_SIZE as usize;
        Ok(OnnxEngine {
            detector: load_plan(detector, [1, 3, DETECTOR_SIZE, DETECTOR_SIZE])?,
            recognizer: load_plan(recognizer, [1, 3, s, s])?,
            params,
        })
    }
}

/// Packs an RGB image into a `1x3xHxW` float tensor of raw 0..255 values,
/// in BGR channel order when `bgr` is set.
fn to_tensor(img: &RgbImage, h: usize, w: usize, bgr: bool) -> Result<Tensor> {
    let mut data = vec![0f32; 3 * h * w];
    let plane = h * w;
    for (x, y, p) in img.enumerate_pixels() {
        let (x, y) = (x as usize, y as usize);
        if x >= w || y >= h {
            continue;
        }
        let i = y * w + x;
        let (c0, c2) = if bgr { (p[2], p[0]) } else { (p[0], p[2]) };
        data[i] = c0 as f32;
        data[plane + i] = p[1] as f32;
        data[2 * plane + i] = c2 as f32;
    }
    Tensor::from_shape(&[1, 3, h, w], &data).map_err(|e| Error::Inference(e.to_string()))
}

fn values(t: &TValue) -> Result<Vec<f32>> {
    let view = t
        .to_plain_array_view::<f32>()
        .map_err(|e| Error::Inference(e.to_string()))?;
    Ok(view.iter().copied().collect())
}

impl Engine for OnnxEngine {
    fn info(&self) -> EngineInfo {
        EngineInfo {
            detector: "yunet-2023mar".into(),
            recognizer: "sface-2021dec".into(),
            dim: 128,
            match_threshold: SFACE_THRESHOLD,
        }
    }

    fn detect(&self, img: &RgbImage) -> Result<Vec<Face>> {
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return Ok(Vec::new());
        }
        let scale = (DETECTOR_SIZE as f32 / w.max(h) as f32).min(1.0);
        let sw = ((w as f32 * scale).round() as u32).clamp(1, DETECTOR_SIZE as u32);
        let sh = ((h as f32 * scale).round() as u32).clamp(1, DETECTOR_SIZE as u32);
        let resized;
        let input = if scale < 1.0 {
            resized = imageops::resize(img, sw, sh, FilterType::Triangle);
            &resized
        } else {
            img
        };
        let tensor = to_tensor(input, DETECTOR_SIZE, DETECTOR_SIZE, true)?;
        let out = self
            .detector
            .run(tvec!(tensor.into()))
            .map_err(|e| Error::Inference(e.to_string()))?;
        if out.len() != 12 {
            return Err(Error::Inference(format!(
                "detector gave {} outputs, expected 12",
                out.len()
            )));
        }
        let flat: Vec<Vec<f32>> = out.iter().map(values).collect::<Result<_>>()?;
        let levels: Vec<YunetLevel<'_>> = STRIDES
            .iter()
            .enumerate()
            .map(|(i, &stride)| YunetLevel {
                stride,
                cls: &flat[i],
                obj: &flat[3 + i],
                bbox: &flat[6 + i],
                kps: &flat[9 + i],
            })
            .collect();
        let faces = decode_yunet(&levels, DETECTOR_SIZE, DETECTOR_SIZE, &self.params);
        let faces = nms(faces, self.params.nms_threshold, self.params.max_faces);
        let inv = if scale < 1.0 {
            w as f32 / sw as f32
        } else {
            1.0
        };
        Ok(faces
            .into_iter()
            .map(|f| f.scaled(inv))
            .filter(|f| f.bbox.clip(w, h).area() > 0.0)
            .collect())
    }

    fn embed_aligned(&self, crop: &RgbImage) -> Result<Embedding> {
        let s = ALIGNED_SIZE as usize;
        if crop.dimensions() != (ALIGNED_SIZE, ALIGNED_SIZE) {
            return Err(Error::Invalid(format!("face crop must be {s}x{s}")));
        }
        let tensor = to_tensor(crop, s, s, false)?;
        let out = self
            .recognizer
            .run(tvec!(tensor.into()))
            .map_err(|e| Error::Inference(e.to_string()))?;
        let first = out
            .first()
            .ok_or_else(|| Error::Inference("recognizer gave no output".into()))?;
        Embedding::new(values(first)?)
            .ok_or_else(|| Error::Inference("recognizer output is not usable".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tensor_layout_and_channel_order() {
        let img = RgbImage::from_fn(2, 1, |x, _| image::Rgb([10 + x as u8, 20, 30]));
        let t = to_tensor(&img, 2, 3, true).unwrap();
        assert_eq!(t.shape(), &[1, 3, 2, 3]);
        let v: Vec<f32> = t
            .to_plain_array_view::<f32>()
            .unwrap()
            .iter()
            .copied()
            .collect();
        assert_eq!(&v[0..3], &[30.0, 30.0, 0.0]);
        assert_eq!(&v[6..9], &[20.0, 20.0, 0.0]);
        assert_eq!(&v[12..15], &[10.0, 11.0, 0.0]);
        let rgb = to_tensor(&img, 1, 2, false).unwrap();
        let v: Vec<f32> = rgb
            .to_plain_array_view::<f32>()
            .unwrap()
            .iter()
            .copied()
            .collect();
        assert_eq!(v, [10.0, 11.0, 20.0, 20.0, 30.0, 30.0]);
    }

    #[test]
    fn missing_models_are_a_clear_error() {
        let dir = tempfile::tempdir().unwrap();
        let err = OnnxEngine::load(dir.path(), DetectParams::default()).unwrap_err();
        assert!(err.to_string().contains("models fetch"), "{err}");
    }
}
