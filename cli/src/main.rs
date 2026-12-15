// SPDX-License-Identifier: Apache-2.0
use std::process::ExitCode;

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};
use serde_json::json;

#[cfg(any(feature = "diff", feature = "mcp"))]
mod contracts;
#[cfg(feature = "diff")]
mod diff;
#[cfg(feature = "fsh")]
mod fsh;
#[cfg(feature = "diff")]
mod html;
#[cfg(feature = "impact")]
mod impact;
#[cfg(feature = "local")]
mod local;
#[cfg(feature = "packages")]
mod packages;
#[cfg(feature = "remote")]
mod remote;
#[cfg(feature = "units")]
mod units;

/// Work with FHIR resources, profiles and servers.
#[derive(Parser)]
#[command(name = "octofhir", version, subcommand_required = true)]
struct Cli {
    /// Output format for the selected command.
    #[arg(short, long, global = true)]
    format: Option<String>,
    /// Block network commands and use installed packages only.
    #[arg(long, global = true)]
    offline: bool,
    /// FHIR server URL for HTTP commands.
    #[cfg(feature = "remote")]
    #[arg(short, long, global = true, env = "OCTOFHIR_URL")]
    server: Option<String>,
    /// Connection profile for HTTP commands.
    #[cfg(feature = "remote")]
    #[arg(
        short,
        long,
        global = true,
        env = "OCTOFHIR_PROFILE",
        default_value = "default"
    )]
    profile: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[cfg(feature = "local")]
    #[command(flatten)]
    Local(local::Local),
    #[cfg(feature = "remote")]
    #[command(flatten)]
    Remote(remote::Remote),
    /// Install, inspect and lock implementation guides.
    #[cfg(feature = "packages")]
    #[command(subcommand)]
    Package(packages::Package),
    /// Validate UCUM codes and convert quantities.
    #[cfg(feature = "units")]
    #[command(subcommand)]
    Ucum(units::Ucum),
    /// Compare two local or installed FHIR packages.
    #[cfg(feature = "diff")]
    Diff(diff::Args),
    /// Check local resources against two isolated versions of an implementation guide.
    #[cfg(feature = "impact")]
    Impact(impact::Args),
    /// Build FHIR Shorthand projects with Maki.
    #[command(subcommand)]
    #[cfg(feature = "fsh")]
    Fsh(fsh::Fsh),
    /// Serve the Toolbox over MCP on standard input and output.
    #[cfg(feature = "mcp")]
    Mcp {
        /// Local folder or installed name@version. Repeat for multiple guides.
        #[arg(long = "package")]
        packages: Vec<String>,
        /// FHIR release (R4, R4B, R5 or R6).
        #[arg(long, default_value = "R4")]
        fhir: String,
        /// Preload the original guide for the assess_impact tool.
        #[arg(long, requires = "to")]
        from: Option<String>,
        /// Preload the proposed guide for the assess_impact tool.
        #[arg(long, requires = "from")]
        to: Option<String>,
    },
    /// Print shell completion code.
    Completions { shell: clap_complete::Shell },
    /// Show the build, platform and available commands without contacting a server.
    Doctor,
}

#[cfg(any(feature = "local", feature = "diff", feature = "mcp"))]
pub(crate) async fn load_package(spec: &str) -> Result<fhir_diff::Loaded> {
    if std::path::Path::new(spec).is_dir() {
        return fhir_diff::load(spec).map_err(anyhow::Error::msg);
    }
    #[cfg(feature = "packages")]
    if spec.contains('@') {
        return packages::installed_package(spec).await;
    }
    anyhow::bail!("Expected an existing package directory, got {spec}");
}

fn doctor(format: Option<&str>, offline: bool) -> Result<()> {
    let cmd = Cli::command();
    let names: Vec<_> = cmd.get_subcommands().map(|s| s.get_name()).collect();
    let version = env!("CARGO_PKG_VERSION");
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    match format.unwrap_or("human") {
        "human" => println!(
            "octofhir {version} ({os}/{arch})\nOffline: {offline}\nCommands: {}",
            names.join(", ")
        ),
        "json" => println!(
            "{}",
            json!({"version":version,"platform":os,"arch":arch,"offline":offline,"commands":names})
        ),
        other => anyhow::bail!("Unsupported doctor format: {other}"),
    }
    Ok(())
}

async fn run(cli: Cli) -> Result<u8> {
    match cli.command {
        #[cfg(feature = "local")]
        Command::Local(cmd) => return local::run(cmd, cli.format, cli.offline).await,
        #[cfg(feature = "remote")]
        Command::Remote(cmd) => {
            anyhow::ensure!(
                !cli.offline || !cmd.requires_network(),
                "HTTP commands are disabled in offline mode"
            );
            remote::run(cmd, cli.server, cli.profile, cli.format).await?;
        }
        #[cfg(feature = "packages")]
        Command::Package(cmd) => return packages::run(cmd, cli.format, cli.offline).await,
        #[cfg(feature = "units")]
        Command::Ucum(cmd) => return units::run(cmd, cli.format.as_deref()),
        #[cfg(feature = "diff")]
        Command::Diff(cmd) => return diff::run(cmd, cli.format.as_deref()).await,
        #[cfg(feature = "impact")]
        Command::Impact(cmd) => return impact::run(cmd, cli.format.as_deref()).await,
        #[cfg(feature = "mcp")]
        Command::Mcp {
            packages,
            fhir,
            from,
            to,
        } => {
            use rmcp::ServiceExt;
            let release = octofhir_fhirschema::FhirVersion::parse(&fhir)
                .ok_or_else(|| anyhow::anyhow!("Unknown FHIR release: {fhir}"))?;
            let mut builder = fhir_toolbox::Toolbox::builder(release);
            for spec in packages {
                builder = builder.loaded_package(load_package(&spec).await?);
            }
            let server = fhir_toolbox::mcp::Server::new(builder.build().await?);
            let server = if let (Some(old), Some(new)) = (from, to) {
                let before = load_package(&old).await?;
                let after = load_package(&new).await?;
                let report = contracts::compare(&old, &new).await?;
                let pair = fhir_toolbox::impact::Impact::new(before, after).await?;
                anyhow::ensure!(
                    pair.version() == release,
                    "Select the guides' FHIR release with --fhir"
                );
                server.with_impact(pair).with_contracts(report)
            } else {
                server
            };
            server
                .serve(rmcp::transport::stdio())
                .await?
                .waiting()
                .await?;
        }
        #[cfg(feature = "fsh")]
        Command::Fsh(cmd) => return fsh::run(cmd, cli.format.as_deref(), cli.offline).await,
        Command::Completions { shell } => clap_complete::generate(
            shell,
            &mut Cli::command(),
            "octofhir",
            &mut std::io::stdout(),
        ),
        Command::Doctor => doctor(cli.format.as_deref(), cli.offline)?,
    }
    Ok(0)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let machine = matches!(cli.format.as_deref(), Some("json" | "ndjson"));
    match run(cli).await {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            if machine {
                eprintln!(
                    "{}",
                    json!({"code":"command_failed","message":error.to_string()})
                );
            } else {
                eprintln!("error: {error:#}");
            }
            ExitCode::from(2)
        }
    }
}

#[test]
fn parser_is_consistent() {
    Cli::command().debug_assert();
}
