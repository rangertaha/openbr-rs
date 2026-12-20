//! `/etc/openbr/openbrd.toml`.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Default configuration file.
pub const DEFAULT_CONFIG: &str = "/etc/openbr/openbrd.toml";

/// Daemon settings. Every field has a default, so an empty file is valid.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Socket path, when not socket activated.
    pub socket: PathBuf,
    /// Socket permissions, octal (`"0660"`).
    pub socket_mode: String,
    /// State directory: the database and temporary uploads.
    pub state_dir: PathBuf,
    /// Model files.
    pub models_dir: PathBuf,
    /// Largest request body, in MiB.
    pub max_body_mib: u64,
    /// Largest image, in pixels.
    pub max_image_pixels: u64,
    /// Directories image and video paths must be under; empty allows any
    /// path the daemon can read.
    pub allowed_paths: Vec<PathBuf>,
    /// Keep source images and video frames so clients can show them.
    pub store_sources: bool,
    /// Detector score threshold.
    pub detect_threshold: f32,
    /// Enrollment pose limits, in degrees.
    pub max_enroll_yaw: f32,
    /// See `max_enroll_yaw`.
    pub max_enroll_pitch: f32,
    /// What to do with a face past the pose limits: `reject` or `warn`.
    pub enroll_pose_policy: String,
    /// Video jobs that may run at once.
    pub max_video_jobs: usize,
    /// `ffmpeg` program.
    pub ffmpeg: String,
    /// `ffprobe` program.
    pub ffprobe: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            socket: PathBuf::from(openbr_api::DEFAULT_SOCKET),
            socket_mode: "0660".into(),
            state_dir: PathBuf::from("/var/lib/openbr"),
            models_dir: PathBuf::from(openbr_core::models::DEFAULT_MODELS_DIR),
            max_body_mib: 64,
            max_image_pixels: openbr_core::image::DEFAULT_MAX_PIXELS,
            allowed_paths: Vec::new(),
            store_sources: true,
            detect_threshold: 0.9,
            max_enroll_yaw: 45.0,
            max_enroll_pitch: 35.0,
            enroll_pose_policy: "reject".into(),
            max_video_jobs: 2,
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
        }
    }
}

impl Config {
    /// Parses a configuration file's text and checks the values.
    pub fn parse(text: &str) -> anyhow::Result<Config> {
        let c: Config = toml::from_str(text)?;
        c.validate()?;
        Ok(c)
    }

    /// Reads a configuration file; a missing file at the default path
    /// gives the defaults.
    pub fn load(path: &Path) -> anyhow::Result<Config> {
        match std::fs::read_to_string(path) {
            Ok(t) => Config::parse(&t).map_err(|e| anyhow::anyhow!("{}: {e}", path.display())),
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && path == Path::new(DEFAULT_CONFIG) =>
            {
                Ok(Config::default())
            }
            Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
        }
    }

    /// Checks ranges and enumerations.
    pub fn validate(&self) -> anyhow::Result<()> {
        self.mode()?;
        anyhow::ensure!(
            (1..=4096).contains(&self.max_body_mib),
            "max_body_mib must be 1 to 4096"
        );
        anyhow::ensure!(
            (0.0..=1.0).contains(&self.detect_threshold),
            "detect_threshold must be 0 to 1"
        );
        anyhow::ensure!(
            matches!(self.enroll_pose_policy.as_str(), "reject" | "warn"),
            "enroll_pose_policy must be \"reject\" or \"warn\""
        );
        anyhow::ensure!(
            (1..=64).contains(&self.max_video_jobs),
            "max_video_jobs must be 1 to 64"
        );
        anyhow::ensure!(
            self.max_image_pixels >= 1024,
            "max_image_pixels is too small"
        );
        Ok(())
    }

    /// The socket mode as a number.
    pub fn mode(&self) -> anyhow::Result<u32> {
        u32::from_str_radix(self.socket_mode.trim_start_matches("0o"), 8)
            .ok()
            .filter(|m| *m <= 0o777)
            .ok_or_else(|| anyhow::anyhow!("socket_mode must be octal, like \"0660\""))
    }

    /// The database file.
    pub fn database(&self) -> PathBuf {
        self.state_dir.join("openbr.db")
    }

    /// Where uploaded videos wait while a job reads them.
    pub fn uploads_dir(&self) -> PathBuf {
        self.state_dir.join("uploads")
    }

    /// The largest request body in bytes.
    pub fn max_body_bytes(&self) -> usize {
        (self.max_body_mib as usize).saturating_mul(1 << 20)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
    }

    #[test]
    fn values_are_checked() {
        let c = Config::parse("socket = \"/tmp/x.sock\"\nsocket_mode = \"0600\"\nmax_body_mib = 8")
            .unwrap();
        assert_eq!(c.mode().unwrap(), 0o600);
        assert_eq!(c.max_body_bytes(), 8 << 20);
        assert!(Config::parse("socket_mode = \"999\"").is_err());
        assert!(Config::parse("enroll_pose_policy = \"maybe\"").is_err());
        assert!(Config::parse("unknown = 1").is_err());
        assert!(Config::parse("max_body_mib = 0").is_err());
    }

    #[test]
    fn missing_file() {
        assert!(Config::load(Path::new("/nonexistent/openbrd.toml")).is_err());
    }
}
