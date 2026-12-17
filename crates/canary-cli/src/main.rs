mod commands;

use clap::{Parser, Subcommand};
use commands::ReportFormat;
use std::path::PathBuf;

/// Canary Gate: prove your human-in-the-loop is real.
#[derive(Debug, Parser)]
#[command(
    name = "canary",
    version,
    author = "Zylino Sol",
    about = "Canary Gate: prove your human-in-the-loop is real.",
    long_about = "Canary Gate is a local-first rubber-stamp tester for AI-agent human approval gates. \
Ingest approval events, plant canaries, and see whether reviewers are really reading requests."
)]
struct Cli {
    /// Directory holding canary.db (default: ./canary-data, or CANARY_DATA_DIR)
    #[arg(long, global = true, value_name = "DIR")]
    data_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create the data directory, default canary.toml, and an empty database
    Init,

    /// Run the local dashboard and HTTP API on 127.0.0.1
    Serve {
        /// Port to listen on (always bound to 127.0.0.1)
        #[arg(long, default_value_t = 8787, value_name = "PORT")]
        port: u16,
    },

    /// (Re)load the bundled examples/demo-events.jsonl dataset
    SeedDemo,

    /// (Re)load the bundled adapter fixture demo and print its report
    DemoAdapters,

    /// POST Canary Gate event fixtures (JSONL/JSON file or directory) to a running server
    Simulate {
        /// JSONL/NDJSON file, JSON file, or directory containing fixture files
        #[arg(value_name = "PATH")]
        path: PathBuf,

        /// Base URL of a running `canary serve` (default: CANARY_URL or http://127.0.0.1:8787)
        #[arg(long, value_name = "URL")]
        url: Option<String>,
    },

    /// Ingest events from a JSONL file (one JSON object per line)
    Ingest {
        /// Path to the JSONL file
        #[arg(value_name = "FILE.jsonl")]
        file: PathBuf,
    },

    /// Print the oversight report to stdout
    Report {
        /// Output format: markdown or JSON
        #[arg(long, value_enum, default_value = "md", value_name = "FORMAT")]
        format: ReportFormat,
    },

    /// Print the Canary Gate version
    Version,
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_target(false)
        .with_max_level(tracing::Level::INFO)
        .init();

    if let Err(err) = run(cli).await {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    let data_dir = resolve_data_dir(cli.data_dir);

    match cli.command {
        Command::Init => commands::init(&data_dir),
        Command::Serve { port } => commands::serve(&data_dir, port).await,
        Command::SeedDemo => commands::seed_demo(&data_dir),
        Command::DemoAdapters => commands::demo_adapters(&data_dir),
        Command::Simulate { path, url } => commands::simulate(&path, url.as_deref()),
        Command::Ingest { file } => commands::ingest(&data_dir, &file),
        Command::Report { format } => commands::report(&data_dir, format),
        Command::Version => {
            println!("canary {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    }
}

/// Resolve the data directory: CLI flag, then CANARY_DATA_DIR, then the default.
fn resolve_data_dir(cli_value: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = cli_value {
        return dir;
    }

    match std::env::var_os("CANARY_DATA_DIR") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => PathBuf::from("canary-data"),
    }
}
