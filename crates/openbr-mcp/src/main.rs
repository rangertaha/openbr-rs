mod server;
mod types;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, Parser};
use openbr_api::client::Client;
use rmcp::ServiceExt;

const AFTER: &str = "\
Configure it in an MCP client as a stdio server, for example:

  { \"command\": \"openbr-mcp\", \"args\": [\"--operator\", \"assistant\"] }

The user running it must be able to open the openbrd socket (be in the openbr
group). Every call is recorded in openbrd's audit log with the client name
openbr-mcp, the operator name and the user id.

Inspired by OpenBR (Open Source Biometric Recognition).";

/// MCP server (stdio) giving AI agents face recognition through openbrd.
#[derive(Parser, Debug)]
#[command(name = "openbr-mcp", version, about, after_long_help = AFTER)]
struct Args {
    /// openbrd socket
    #[arg(long, env = "OPENBR_SOCKET", default_value = openbr_api::DEFAULT_SOCKET, value_name = "PATH")]
    socket: PathBuf,
    /// Operator name recorded in the audit log
    #[arg(
        long,
        env = "OPENBR_OPERATOR",
        default_value = "agent",
        value_name = "NAME"
    )]
    operator: String,
    /// Print the tools as JSON and exit
    #[arg(long, exclusive = true)]
    list_tools: bool,
    /// Print the man page and exit
    #[arg(long, exclusive = true)]
    man: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();
    if args.man {
        return match clap_mangen::Man::new(Args::command()).render(&mut std::io::stdout()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let client = Client::new(&args.socket)
        .with_client_name("openbr-mcp")
        .with_operator(&args.operator);
    let server = server::Server::new(client);
    if args.list_tools {
        println!(
            "{}",
            serde_json::to_string_pretty(&server.tools()).unwrap_or_default()
        );
        return ExitCode::SUCCESS;
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("openbr-mcp: {e}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(async {
        let service = server.serve(rmcp::transport::stdio()).await?;
        service.waiting().await?;
        anyhow::Ok(())
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("openbr-mcp: {e:#}");
            ExitCode::FAILURE
        }
    }
}
