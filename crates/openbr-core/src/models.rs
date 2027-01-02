//! The model files: where they come from, their checksums and licenses.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{Error, Result};

/// A model file the ONNX engine needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ModelFile {
    /// Short name.
    pub name: &'static str,
    /// What it does: `detector` or `recognizer`.
    pub role: &'static str,
    /// File name in the models directory.
    pub file: &'static str,
    /// Pinned download URL.
    pub url: &'static str,
    /// Expected SHA-256, lowercase hex.
    pub sha256: &'static str,
    /// Size in bytes.
    pub size: u64,
    /// SPDX license of the weights.
    pub license: &'static str,
    /// Where the model is published.
    pub source: &'static str,
}

/// OpenCV Zoo's YuNet face detector (2023mar), MIT.
pub const YUNET: ModelFile = ModelFile {
    name: "yunet",
    role: "detector",
    file: "face_detection_yunet_2023mar.onnx",
    url: "https://media.githubusercontent.com/media/opencv/opencv_zoo/48b10fa505aeb51fbd127fc60a5c660040e823b7/models/face_detection_yunet/face_detection_yunet_2023mar.onnx",
    sha256: "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
    size: 232_589,
    license: "MIT",
    source: "https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet",
};

/// OpenCV Zoo's SFace recognizer (2021dec), Apache-2.0.
pub const SFACE: ModelFile = ModelFile {
    name: "sface",
    role: "recognizer",
    file: "face_recognition_sface_2021dec.onnx",
    url: "https://media.githubusercontent.com/media/opencv/opencv_zoo/48b10fa505aeb51fbd127fc60a5c660040e823b7/models/face_recognition_sface/face_recognition_sface_2021dec.onnx",
    sha256: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
    size: 38_696_353,
    license: "Apache-2.0",
    source: "https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface",
};

/// Every model file, detector first.
pub const MODELS: [ModelFile; 2] = [YUNET, SFACE];

/// Default models directory.
pub const DEFAULT_MODELS_DIR: &str = "/var/lib/openbr/models";

/// SHA-256 of a byte slice, lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// SHA-256 of a file, lowercase hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path).map_err(|e| Error::io(path, e))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| Error::io(path, e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `model` is in `dir` with the right checksum. A missing file is
/// `Ok(false)`; a file with the wrong checksum is an error naming it.
pub fn verify(dir: &Path, model: &ModelFile) -> Result<bool> {
    let path = dir.join(model.file);
    if !path.exists() {
        return Ok(false);
    }
    let got = sha256_file(&path)?;
    if got != model.sha256 {
        return Err(Error::Model(format!(
            "{} has sha256 {got}, expected {}",
            path.display(),
            model.sha256
        )));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_of_known_input() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn manifest_is_well_formed() {
        for m in MODELS {
            assert_eq!(m.sha256.len(), 64);
            assert!(m.url.starts_with("https://") && m.url.ends_with(m.file));
            assert!(m.url.contains("/48b10fa505aeb51fbd127fc60a5c660040e823b7/"));
        }
    }

    #[test]
    fn verify_reports_missing_and_mismatched() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!verify(dir.path(), &YUNET).unwrap());
        std::fs::write(dir.path().join(YUNET.file), b"wrong").unwrap();
        assert!(verify(dir.path(), &YUNET).is_err());
        let fake = ModelFile {
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ..YUNET
        };
        std::fs::write(dir.path().join(YUNET.file), b"abc").unwrap();
        assert!(verify(dir.path(), &fake).unwrap());
    }
}
