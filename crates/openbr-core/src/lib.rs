//! Face detection, alignment, embeddings, galleries and search.
//!
//! The pieces follow OpenBR's model: an image is *enrolled* into a
//! *template* (here a face embedding), templates are kept in named
//! *galleries*, and a probe is *compared* with another image or *searched*
//! against a gallery.
//!
//! The heavy lifting is behind the [`Engine`](engine::Engine) trait. The
//! `onnx` feature provides [`OnnxEngine`](onnx::OnnxEngine), which runs
//! OpenCV Zoo's YuNet detector and SFace recognizer on tract. The
//! [`StubEngine`](engine::StubEngine) needs no models and is used in tests.
//!
//! ```
//! use openbr_core::engine::{Engine, StubEngine};
//! use openbr_core::image::RgbImage;
//!
//! let engine = StubEngine::default();
//! let img = RgbImage::from_fn(64, 64, |x, y| image::Rgb([(x * 4) as u8, (y * 4) as u8, 90]));
//! let faces = engine.detect(&img).unwrap();
//! let a = engine.embed(&img, &faces[0]).unwrap();
//! assert!((a.cosine(&a) - 1.0).abs() < 1e-5);
//! ```

#![warn(missing_docs)]

pub mod align;
pub mod calibrate;
pub mod detect;
pub mod embedding;
pub mod engine;
pub mod error;
pub mod geometry;
pub mod image;
pub mod models;
#[cfg(feature = "onnx")]
pub mod onnx;
pub mod pose;
pub mod recognize;
pub mod store;
pub mod track;
pub mod util;
pub mod video;

pub use error::{Error, Result};
pub use openbr_api as api;

pub use ::image as image_crate;
