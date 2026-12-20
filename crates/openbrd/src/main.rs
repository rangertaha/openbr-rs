use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, Parser, ValueEnum};
use openbrd::config::{Config, DEFAULT_CONFIG};
use openbrd::{engines, server};

#[derive(Clone, Copy, Debug, ValueEnum)]
enum EngineKind {
    /// YuNet and SFace from the models directory
    Onnx,
    /// Built-in stand-in with no models, for testing only: it does not recognize faces
    Stub,
}

/// Face recognition service for people and agents, on a Unix socket.
#[derive(Parser, Debug)]
#[command(name = "openbrd", version, about, long_about = None, after_long_help = AFTER)]
struct Args {
    /// Configuration file
    #[arg(short, long, value_name = "FILE", default_value = DEFAULT_CONFIG)]
    config: PathBuf,
    /// Socket path (overrides the configuration; ignored when systemd passes a socket)
    #[arg(short, long, value_name = "PATH")]
    socket: Option<PathBuf>,
    /// State directory (overrides the configuration)
    #[arg(long, value_name = "DIR")]
    state_dir: Option<PathBuf>,
    /// Models directory (overrides the configuration)
    #[arg(long, value_name = "DIR")]
    models_dir: Option<PathBuf>,
    /// Recognition engine
    #[arg(long, value_enum, default_value = "onnx")]
    engine: EngineKind,
    /// Check the configuration and exit
    #[arg(long)]
    check_config: bool,
    /// Print the man page and exit
    #[arg(long)]
    man: bool,
}

const AFTER: &str = "\
Files:
  /etc/openbr/openbrd.toml   configuration
  /var/lib/openbr/openbr.db  identities, faces, galleries, jobs and the audit log
  /var/lib/openbr/models     model files (openbr models fetch)
  /run/openbr/openbr.sock    API socket

Inspired by OpenBR (Open Source Biometric Recognition, https://github.com/biometrics/openbr).
See also: openbr(1), openbr-mcp(1), systemd.socket(5)";

fn init_logging() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_env("OPENBR_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let journald = std::env::var_os("JOURNAL_STREAM").is_some();
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr);
    if journald {
        builder
            .without_time()
            .with_ansi(false)
            .with_target(false)
            .init();
    } else {
        use std::io::IsTerminal;
        builder
            .with_ansi(std::io::stderr().is_terminal())
            .with_target(false)
            .init();
    }
}

fn man_page() -> std::io::Result<()> {
    let cmd = Args::command();
    let man = clap_mangen::Man::new(cmd).section("8");
    let mut out = std::io::stdout().lock();
    man.render(&mut out)
}

fn main() -> ExitCode {
    let args = Args::parse();
    if args.man {
        return match man_page() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    init_logging();
    let mut cfg = match Config::load(&args.config) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("openbrd: {e:#}");
            return ExitCode::from(2);
        }
    };
    if let Some(s) = args.socket {
        cfg.socket = s;
    }
    if let Some(d) = args.state_dir {
        cfg.state_dir = d;
    }
    if let Some(d) = args.models_dir {
        cfg.models_dir = d;
    }
    if args.check_config {
        println!("{cfg:#?}");
        return ExitCode::SUCCESS;
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("openbrd: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(cfg, args.engine)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cfg: Config, kind: EngineKind) -> anyhow::Result<()> {
    let (loader, seeds) = match kind {
        EngineKind::Stub => {
            tracing::warn!("running the stub engine: results are not face recognition");
            (engines::stub_loader(), engines::stub_seeds())
        }
        #[cfg(feature = "onnx")]
        EngineKind::Onnx => (
            engines::onnx_loader(cfg.models_dir.clone(), cfg.detect_threshold),
            engines::onnx_seeds(),
        ),
        #[cfg(not(feature = "onnx"))]
        EngineKind::Onnx => anyhow::bail!("built without the onnx feature; use --engine stub"),
    };
    let (listener, owned) = server::listener(&cfg)?;
    let state = tokio::task::spawn_blocking(move || server::init(cfg, loader, &seeds)).await??;
    server::notify("READY=1\nSTATUS=serving");
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "ready");
    let result = server::serve(listener, state, server::shutdown_signal()).await;
    server::notify("STOPPING=1");
    if let Some(p) = owned {
        let _ = std::fs::remove_file(p);
    }
    result
}
