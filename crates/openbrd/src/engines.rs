//! The loaded engine and how to load another one when the active models
//! change.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use openbr_core::engine::{Engine, EngineInfo, StubEngine};
use openbr_core::store::ModelSeed;
use openbr_core::{Error, Result};

/// Loads an engine for a detector and recognizer id.
pub type Loader = Arc<dyn Fn(&str, &str) -> Result<Arc<dyn Engine>> + Send + Sync>;

type Current = (Option<Arc<dyn Engine>>, Option<String>);

/// The current engine, or why there is none.
pub struct Engines {
    current: RwLock<Current>,
    loader: Loader,
    models_dir: PathBuf,
}

impl std::fmt::Debug for Engines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engines")
            .field("models_dir", &self.models_dir)
            .finish()
    }
}

impl Engines {
    /// No engine yet; [`Engines::reload`] loads one.
    pub fn new(loader: Loader, models_dir: &Path) -> Self {
        Self {
            current: RwLock::new((None, Some("not loaded yet".into()))),
            loader,
            models_dir: models_dir.to_path_buf(),
        }
    }

    /// The models directory.
    pub fn models_dir(&self) -> &Path {
        &self.models_dir
    }

    /// Loads the engine for these models, replacing the current one only
    /// on success.
    pub fn reload(&self, detector: &str, recognizer: &str) -> Result<EngineInfo> {
        match (self.loader)(detector, recognizer) {
            Ok(e) => {
                let info = e.info();
                *self.current.write().unwrap_or_else(|p| p.into_inner()) = (Some(e), None);
                Ok(info)
            }
            Err(err) => {
                let mut cur = self.current.write().unwrap_or_else(|p| p.into_inner());
                if cur.0.is_none() {
                    cur.1 = Some(err.to_string());
                }
                Err(err)
            }
        }
    }

    /// The engine, or an error saying why there is none.
    pub fn get(&self) -> Result<Arc<dyn Engine>> {
        let cur = self.current.read().unwrap_or_else(|p| p.into_inner());
        cur.0
            .clone()
            .ok_or_else(|| Error::Model(cur.1.clone().unwrap_or_else(|| "no engine loaded".into())))
    }

    /// The engine's info, or the load error.
    pub fn status(&self) -> (Option<EngineInfo>, Option<String>) {
        let cur = self.current.read().unwrap_or_else(|p| p.into_inner());
        (cur.0.as_ref().map(|e| e.info()), cur.1.clone())
    }
}

/// The registry entries for the ONNX models.
pub fn onnx_seeds() -> Vec<ModelSeed> {
    openbr_core::models::MODELS
        .iter()
        .map(|m| {
            let (name, version) = match m.role {
                "detector" => ("yunet", "2023mar"),
                _ => ("sface", "2021dec"),
            };
            ModelSeed {
                id: format!("{name}-{version}"),
                role: m.role.into(),
                name: name.into(),
                version: version.into(),
                license: m.license.into(),
                source: m.source.into(),
                url: m.url.into(),
                sha256: m.sha256.into(),
                file: m.file.into(),
            }
        })
        .collect()
}

/// Registry entries for the stub engine: a detector and two recognizer
/// versions, so re-embedding can be tried without models.
pub fn stub_seeds() -> Vec<ModelSeed> {
    let seed = |id: &str, role: &str| ModelSeed {
        id: id.into(),
        role: role.into(),
        name: id.into(),
        version: "0".into(),
        license: "GPL-3.0-or-later".into(),
        source: "built in".into(),
        url: String::new(),
        sha256: String::new(),
        file: String::new(),
    };
    vec![
        seed("stub", "detector"),
        seed("stub", "recognizer"),
        seed("stub-v2", "recognizer"),
    ]
}

/// A loader for the stub engine.
pub fn stub_loader() -> Loader {
    Arc::new(
        |_detector: &str, recognizer: &str| -> Result<Arc<dyn Engine>> {
            match recognizer {
                "stub" => Ok(Arc::new(StubEngine::default())),
                "stub-v2" => Ok(Arc::new(StubEngine::named("stub-v2", 4))),
                other => Err(Error::Model(format!("unknown stub recognizer {other}"))),
            }
        },
    )
}

/// A loader for YuNet and SFace from `dir`.
#[cfg(feature = "onnx")]
pub fn onnx_loader(dir: PathBuf, threshold: f32) -> Loader {
    Arc::new(
        move |detector: &str, recognizer: &str| -> Result<Arc<dyn Engine>> {
            if detector != "yunet-2023mar" || recognizer != "sface-2021dec" {
                return Err(Error::Model(format!(
                    "no engine for {detector} with {recognizer}"
                )));
            }
            let params = openbr_core::detect::DetectParams {
                score_threshold: threshold,
                ..Default::default()
            };
            Ok(Arc::new(openbr_core::onnx::OnnxEngine::load(&dir, params)?))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_keeps_the_old_engine_on_failure() {
        let e = Engines::new(stub_loader(), Path::new("/tmp"));
        assert!(e.get().is_err());
        assert_eq!(e.reload("stub", "stub").unwrap().recognizer, "stub");
        assert!(e.reload("stub", "nope").is_err());
        assert_eq!(e.get().unwrap().info().recognizer, "stub");
        assert!(e.status().1.is_none());
    }

    #[test]
    fn seeds() {
        let ids: Vec<String> = onnx_seeds().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["yunet-2023mar", "sface-2021dec"]);
        assert_eq!(stub_seeds().len(), 3);
    }
}
