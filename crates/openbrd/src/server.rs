//! Listening on the Unix socket (bound here or passed by systemd),
//! readiness notification and shutdown.

use std::collections::HashMap;
use std::os::fd::FromRawFd;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, bail};
use openbr_core::store::{ModelSeed, Store};
use tokio::net::UnixListener;
use tokio::sync::Semaphore;

use crate::config::Config;
use crate::ctx::PeerInfo;
use crate::engines::{Engines, Loader};
use crate::state::{AppState, Inner};

/// The first file descriptor systemd passes.
const SD_LISTEN_FDS_START: i32 = 3;

/// Takes the socket systemd passed, if `LISTEN_PID` is this process and
/// `LISTEN_FDS` is at least 1.
pub fn activated_listener() -> anyhow::Result<Option<std::os::unix::net::UnixListener>> {
    let pid_ok = std::env::var("LISTEN_PID")
        .ok()
        .and_then(|p| p.parse::<u32>().ok())
        .is_some_and(|p| p == std::process::id());
    let fds = std::env::var("LISTEN_FDS")
        .ok()
        .and_then(|n| n.parse::<i32>().ok())
        .unwrap_or(0);
    if !pid_ok || fds < 1 {
        return Ok(None);
    }
    // SAFETY: systemd hands this process descriptor 3 for its own use and
    // nothing else in the process has taken ownership of it.
    let l = unsafe {
        libc::fcntl(SD_LISTEN_FDS_START, libc::F_SETFD, libc::FD_CLOEXEC);
        std::os::unix::net::UnixListener::from_raw_fd(SD_LISTEN_FDS_START)
    };
    l.local_addr()
        .context("descriptor 3 from systemd is not a Unix socket")?;
    l.set_nonblocking(true)?;
    Ok(Some(l))
}

/// Binds the socket at `path` with `mode`, replacing a stale socket file
/// but refusing to take over one a running daemon answers on.
pub fn bind(path: &Path, mode: u32) -> anyhow::Result<std::os::unix::net::UnixListener> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.file_type().is_socket() {
            bail!("{} exists and is not a socket", path.display());
        }
        if UnixStream::connect(path).is_ok() {
            bail!("another openbrd is listening on {}", path.display());
        }
        std::fs::remove_file(path).with_context(|| format!("removing stale {}", path.display()))?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let l = std::os::unix::net::UnixListener::bind(path)
        .with_context(|| format!("binding {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    l.set_nonblocking(true)?;
    Ok(l)
}

/// Sends a state line (`READY=1`, `STOPPING=1`, `STATUS=...`) to systemd
/// when `NOTIFY_SOCKET` is set; otherwise does nothing.
pub fn notify(state: &str) {
    let Some(target) = std::env::var_os("NOTIFY_SOCKET") else {
        return;
    };
    let Ok(sock) = UnixDatagram::unbound() else {
        return;
    };
    let target = target.to_string_lossy().into_owned();
    let sent = if let Some(name) = target.strip_prefix('@') {
        use std::os::linux::net::SocketAddrExt;
        std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes())
            .and_then(|a| sock.send_to_addr(state.as_bytes(), &a))
    } else {
        sock.send_to(state.as_bytes(), &target)
    };
    if let Err(e) = sent {
        tracing::warn!(error = %e, "sd_notify failed");
    }
}

/// Opens the store, seeds the model registry, marks interrupted jobs and
/// loads the active models (a failure leaves the daemon running without an
/// engine until models are installed and reloaded).
pub fn init(cfg: Config, loader: Loader, seeds: &[ModelSeed]) -> anyhow::Result<AppState> {
    let store = Store::open(&cfg.database())
        .with_context(|| format!("opening {}", cfg.database().display()))?;
    store.seed_models(seeds)?;
    let n = store.fail_interrupted_jobs()?;
    if n > 0 {
        tracing::warn!(jobs = n, "marked jobs from a previous run as failed");
    }
    let engines = Engines::new(loader, &cfg.models_dir);
    let state = AppState(Arc::new(Inner {
        store: Arc::new(store),
        engines: Arc::new(engines),
        video_slots: Arc::new(Semaphore::new(cfg.max_video_jobs)),
        cfg: Arc::new(cfg),
        started: Instant::now(),
        cancels: Mutex::new(HashMap::new()),
    }));
    match crate::routes::load_active(&state) {
        Ok(info) => {
            tracing::info!(detector = %info.detector, recognizer = %info.recognizer, "engine loaded")
        }
        Err(e) => {
            tracing::warn!(error = %e, "no engine loaded; recognition is unavailable until models are installed")
        }
    }
    Ok(state)
}

/// Serves the API on `listener` until `shutdown` resolves, then waits for
/// open requests to finish.
pub async fn serve(
    listener: UnixListener,
    state: AppState,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let app = crate::routes::router(state);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<PeerInfo>(),
    )
    .with_graceful_shutdown(shutdown)
    .await?;
    Ok(())
}

/// Resolves on SIGTERM or SIGINT.
pub async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(_) => return std::future::pending().await,
    };
    let mut int = match signal(SignalKind::interrupt()) {
        Ok(s) => s,
        Err(_) => return std::future::pending().await,
    };
    tokio::select! {
        _ = term.recv() => tracing::info!("SIGTERM, shutting down"),
        _ = int.recv() => tracing::info!("SIGINT, shutting down"),
    }
}

/// A listener: systemd's when activated, otherwise bound at the configured
/// path. The path is returned when this process owns the socket file.
pub fn listener(cfg: &Config) -> anyhow::Result<(UnixListener, Option<PathBuf>)> {
    if let Some(l) = activated_listener()? {
        tracing::info!("using the socket passed by systemd");
        return Ok((UnixListener::from_std(l)?, None));
    }
    let l = bind(&cfg.socket, cfg.mode()?)?;
    tracing::info!(socket = %cfg.socket.display(), "listening");
    Ok((UnixListener::from_std(l)?, Some(cfg.socket.clone())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_replaces_stale_sockets_only() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.sock");
        let l = bind(&p, 0o600).unwrap();
        assert!(bind(&p, 0o600).is_err(), "live socket taken over");
        drop(l);
        bind(&p, 0o660).unwrap();
        let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o660);
        let f = dir.path().join("file");
        std::fs::write(&f, b"x").unwrap();
        assert!(bind(&f, 0o600).is_err());
    }

    #[test]
    fn notify_reaches_a_datagram_socket() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("notify");
        let rx = UnixDatagram::bind(&p).unwrap();
        // SAFETY: tests in this crate don't read NOTIFY_SOCKET concurrently.
        unsafe { std::env::set_var("NOTIFY_SOCKET", &p) };
        notify("READY=1");
        unsafe { std::env::remove_var("NOTIFY_SOCKET") };
        let mut buf = [0u8; 16];
        let n = rx.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"READY=1");
        assert!(activated_listener().unwrap().is_none());
    }
}
