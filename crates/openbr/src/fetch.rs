//! Downloading the model files from their pinned URLs.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, bail};
use sha2::{Digest, Sha256};

/// A model file to fetch. The list is the daemon's registry when it is
/// reachable, otherwise the built-in one.
#[derive(Debug, Clone)]
pub struct Wanted {
    pub id: String,
    pub file: String,
    pub url: String,
    pub sha256: String,
    pub license: String,
}

/// The built-in list: OpenCV Zoo's YuNet and SFace, pinned to one commit.
pub fn builtin() -> Vec<Wanted> {
    const BASE: &str = "https://media.githubusercontent.com/media/opencv/opencv_zoo/48b10fa505aeb51fbd127fc60a5c660040e823b7/models";
    vec![
        Wanted {
            id: "yunet-2023mar".into(),
            file: "face_detection_yunet_2023mar.onnx".into(),
            url: format!("{BASE}/face_detection_yunet/face_detection_yunet_2023mar.onnx"),
            sha256: "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4".into(),
            license: "MIT".into(),
        },
        Wanted {
            id: "sface-2021dec".into(),
            file: "face_recognition_sface_2021dec.onnx".into(),
            url: format!("{BASE}/face_recognition_sface/face_recognition_sface_2021dec.onnx"),
            sha256: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79".into(),
            license: "Apache-2.0".into(),
        },
    ]
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// What happened to one file.
pub enum Outcome {
    AlreadyPresent,
    Downloaded(u64),
}

/// Downloads `w` into `dir` unless a correct copy is there, checking the
/// SHA-256 before moving it into place.
pub fn fetch(dir: &Path, w: &Wanted, force: bool) -> anyhow::Result<Outcome> {
    if w.url.is_empty() {
        bail!("{} has no download URL", w.id);
    }
    if !w.url.starts_with("https://") {
        bail!("{}: refusing a non-https URL", w.id);
    }
    fs::create_dir_all(dir).with_context(|| {
        format!(
            "cannot create {} (run with sudo, or pass --dir)",
            dir.display()
        )
    })?;
    let dest = dir.join(&w.file);
    if !force && dest.exists() && sha256_file(&dest).ok().as_deref() == Some(w.sha256.as_str()) {
        return Ok(Outcome::AlreadyPresent);
    }
    let part = dir.join(format!(".{}.part", w.file));
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(600)))
            .user_agent(concat!("openbr/", env!("CARGO_PKG_VERSION")))
            .build(),
    );
    let resp = agent
        .get(&w.url)
        .call()
        .with_context(|| format!("downloading {}", w.url))?;
    let mut reader = resp
        .into_body()
        .into_with_config()
        .limit(512 << 20)
        .reader();
    let mut out = File::create(&part).with_context(|| {
        format!(
            "cannot write {} (run with sudo, or pass --dir)",
            part.display()
        )
    })?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf).context("reading the download")?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        total += n as u64;
    }
    out.sync_all()?;
    drop(out);
    let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != w.sha256 {
        let _ = fs::remove_file(&part);
        bail!("{}: sha256 {got} does not match {}", w.file, w.sha256);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&part, fs::Permissions::from_mode(0o644))?;
    }
    fs::rename(&part, &dest)?;
    Ok(Outcome::Downloaded(total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn present_files_are_not_downloaded() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("m.onnx"), b"abc").unwrap();
        let w = Wanted {
            id: "m".into(),
            file: "m.onnx".into(),
            url: "https://example.invalid/m.onnx".into(),
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            license: "MIT".into(),
        };
        assert!(matches!(
            fetch(dir.path(), &w, false).unwrap(),
            Outcome::AlreadyPresent
        ));
        let http = Wanted {
            url: "http://example.invalid/m.onnx".into(),
            ..w.clone()
        };
        assert!(fetch(dir.path(), &http, true).is_err());
        let none = Wanted {
            url: String::new(),
            ..w
        };
        assert!(fetch(dir.path(), &none, true).is_err());
    }

    #[test]
    fn builtin_matches_the_core_manifest() {
        let b = builtin();
        assert_eq!(b.len(), 2);
        assert!(
            b.iter()
                .all(|w| w.sha256.len() == 64 && w.url.ends_with(&w.file))
        );
    }
}
