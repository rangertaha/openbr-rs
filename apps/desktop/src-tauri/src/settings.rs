//! Settings kept in the app's config directory as JSON.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What the operator can change in the Settings view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// openbrd socket; empty means `OPENBR_SOCKET` or the system socket.
    pub socket: String,
    /// Operator name for the audit log and reviews; empty means the user name.
    pub operator: String,
    /// `system`, `light` or `dark`.
    pub theme: String,
    /// Gallery preselected in Recognize and Review; empty searches everyone.
    pub gallery: String,
    /// Candidates per face.
    pub k: usize,
    /// Frames per second for video and streams.
    pub fps: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            socket: String::new(),
            operator: String::new(),
            theme: "system".into(),
            gallery: String::new(),
            k: 5,
            fps: 2.0,
        }
    }
}

/// Where the socket path came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SocketSource {
    /// The Settings view.
    Settings,
    /// The `OPENBR_SOCKET` environment variable.
    Environment,
    /// The system daemon's socket.
    Default,
}

/// The socket to use: the setting, else `OPENBR_SOCKET`, else the system
/// socket.
pub fn resolve_socket(setting: &str, env: Option<&str>) -> (PathBuf, SocketSource) {
    let setting = setting.trim();
    if !setting.is_empty() {
        return (PathBuf::from(setting), SocketSource::Settings);
    }
    match env.map(str::trim).filter(|s| !s.is_empty()) {
        Some(e) => (PathBuf::from(e), SocketSource::Environment),
        None => (
            PathBuf::from(openbr_api::DEFAULT_SOCKET),
            SocketSource::Default,
        ),
    }
}

impl Settings {
    /// Reads the settings, or the defaults when the file is missing or
    /// unreadable.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
            .unwrap_or_default()
            .sanitized()
    }

    /// Writes the settings, creating the directory.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, path)
    }

    /// Keeps values in the ranges openbrd accepts.
    pub fn sanitized(mut self) -> Self {
        self.k = self.k.clamp(1, 100);
        if !self.fps.is_finite() {
            self.fps = 2.0;
        }
        self.fps = self.fps.clamp(0.1, 30.0);
        if !matches!(self.theme.as_str(), "system" | "light" | "dark") {
            self.theme = "system".into();
        }
        self.socket = self.socket.trim().to_string();
        self.operator = self.operator.trim().to_string();
        self.gallery = self.gallery.trim().to_string();
        self
    }

    /// The effective socket path and where it came from.
    pub fn socket(&self) -> (PathBuf, SocketSource) {
        resolve_socket(&self.socket, std::env::var("OPENBR_SOCKET").ok().as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_resolution_order() {
        assert_eq!(
            resolve_socket("/tmp/a.sock", Some("/tmp/b.sock")),
            (PathBuf::from("/tmp/a.sock"), SocketSource::Settings)
        );
        assert_eq!(
            resolve_socket("  ", Some("/tmp/b.sock")),
            (PathBuf::from("/tmp/b.sock"), SocketSource::Environment)
        );
        assert_eq!(
            resolve_socket("", Some("")),
            (
                PathBuf::from("/run/openbr/openbr.sock"),
                SocketSource::Default
            )
        );
    }

    #[test]
    fn load_save_and_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        let s = Settings {
            socket: " /tmp/x.sock ".into(),
            k: 500,
            fps: 0.0,
            theme: "neon".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(
            (s.socket.as_str(), s.k, s.fps, s.theme.as_str()),
            ("/tmp/x.sock", 100, 0.1, "system")
        );
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        std::fs::write(&path, b"{\"k\": 3}").unwrap();
        assert_eq!(Settings::load(&path).k, 3);
        assert_eq!(Settings::load(&path).fps, 2.0);
    }
}
