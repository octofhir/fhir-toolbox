// SPDX-License-Identifier: Apache-2.0
// Copyright 2025-2026 Alexander Streltsov
// Adapted for Toolbox from octofhir/server-rs 6d3789b, crates/octofhir-cli.

mod auth;
mod client;
mod config;
mod output;

use anyhow::{Context, Result, ensure};
use clap::{Subcommand, ValueEnum};
use std::io::Read;

use config::Profile;

#[derive(Clone, Copy, ValueEnum, Default)]
pub enum OutputFormat {
    #[default]
    Json,
    Yaml,
    Table,
}

#[derive(Subcommand)]
pub enum Remote {
    /// Login to a FHIR server
    Login(LoginArgs),
    /// Logout (remove stored credentials)
    Logout,
    /// Show current auth info
    Whoami,
    /// Read a resource by reference (e.g. Patient/123)
    Get(GetArgs),
    /// Create a new resource
    Create(CreateArgs),
    /// Update a resource
    Update(UpdateArgs),
    /// Delete a resource
    Delete(DeleteArgs),
    /// View resource history
    History(HistoryArgs),
    /// Search for resources
    Search(SearchArgs),
    /// Get server CapabilityStatement
    Metadata,
    /// Check server health
    Status,
    /// Manage CLI configuration
    Config(ConfigArgs),
}

#[derive(Clone, Copy, ValueEnum, Default)]
pub enum AuthFlow {
    /// HTTP Basic Auth (default) — stores username:password
    #[default]
    Basic,
    /// OAuth 2.0 — obtains and stores a Bearer token
    #[value(name = "oauth", alias = "o-auth")]
    OAuth,
}

#[derive(clap::Args)]
pub struct LoginArgs {
    /// Username
    #[arg(short, long)]
    pub username: Option<String>,
    /// Read the password on stdin
    #[arg(long, conflicts_with = "password")]
    pub password_stdin: bool,
    /// Password (prefer --password-stdin)
    #[arg(long, hide = true)]
    pub password: Option<String>,
    /// Auth flow to use
    #[arg(long, default_value = "basic")]
    pub auth_flow: AuthFlow,
    /// OAuth client ID, required for both grants
    #[arg(long)]
    pub client_id: Option<String>,
    /// Space-separated OAuth scopes. Omit to use the server default.
    #[arg(long)]
    pub scope: Option<String>,
    /// Read the OAuth client secret on stdin
    #[arg(long, conflicts_with_all = ["client_secret", "password_stdin"])]
    pub client_secret_stdin: bool,
    /// OAuth client secret (prefer --client-secret-stdin)
    #[arg(long, hide = true)]
    pub client_secret: Option<String>,
}

#[derive(clap::Args)]
pub struct GetArgs {
    /// Resource reference (e.g. Patient/123)
    pub reference: String,
}

#[derive(clap::Args)]
pub struct CreateArgs {
    /// Resource type (e.g. Patient)
    pub resource_type: String,
    /// Path to JSON file (reads from stdin if omitted)
    #[arg(long)]
    pub file: Option<String>,
}

#[derive(clap::Args)]
pub struct UpdateArgs {
    /// Resource reference (e.g. Patient/123)
    pub reference: String,
    /// Path to JSON file (reads from stdin if omitted)
    #[arg(long)]
    pub file: Option<String>,
}

#[derive(clap::Args)]
pub struct DeleteArgs {
    /// Resource reference (e.g. Patient/123)
    pub reference: String,
}

#[derive(clap::Args)]
pub struct HistoryArgs {
    /// Resource reference (e.g. Patient/123)
    pub reference: String,
}

#[derive(clap::Args)]
pub struct SearchArgs {
    /// Resource type (e.g. Patient)
    pub resource_type: String,
    /// Search parameters as key=value pairs (e.g. name=Smith birthdate=gt1990-01-01)
    pub params: Vec<String>,
    /// Number of results per page
    #[arg(long)]
    pub count: Option<u32>,
}

#[derive(clap::Args)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub command: ConfigCommands,
}

#[derive(Subcommand)]
pub enum ConfigCommands {
    /// Show current config
    Show,
    /// Set config value
    Set(ConfigSetArgs),
}

#[derive(clap::Args)]
pub struct ConfigSetArgs {
    /// Key to set (server, format)
    pub key: String,
    /// Value
    pub value: String,
}

impl Remote {
    pub fn requires_network(&self) -> bool {
        !matches!(
            self,
            Self::Config(_)
                | Self::Logout
                | Self::Whoami
                | Self::Login(LoginArgs {
                    auth_flow: AuthFlow::Basic,
                    ..
                })
        )
    }
}

fn resource_type(name: &str) -> Result<&str> {
    ensure!(
        name.starts_with(|c: char| c.is_ascii_uppercase())
            && name.bytes().all(|b| b.is_ascii_alphanumeric()),
        "Expected a FHIR resource type"
    );
    Ok(name)
}

fn reference(value: &str) -> Result<&str> {
    let (kind, id) = value.split_once('/').context("Expected ResourceType/id")?;
    resource_type(kind)?;
    ensure!(
        (1..=64).contains(&id.len())
            && !matches!(id, "." | "..")
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')),
        "Invalid FHIR resource ID"
    );
    Ok(value)
}

fn read_body(file: Option<String>) -> Result<serde_json::Value> {
    let content = match file {
        Some(path) => std::fs::read(path).context("Cannot read input file")?,
        None => {
            let mut bytes = Vec::new();
            std::io::stdin().read_to_end(&mut bytes)?;
            bytes
        }
    };
    serde_json::from_slice(&content).context("Invalid JSON")
}

fn search_params(args: &SearchArgs) -> Result<Vec<(String, String)>> {
    let mut params = Vec::new();
    for raw in &args.params {
        let (key, value) = raw.split_once('=').context("Expected key=value")?;
        ensure!(!key.is_empty(), "Search parameter name is required");
        ensure!(
            key != "_count" || args.count.is_none(),
            "Use either --count or _count"
        );
        params.push((key.to_string(), value.to_string()));
    }
    if let Some(count) = args.count {
        params.push(("_count".into(), count.to_string()));
    }
    Ok(params)
}

pub async fn run(
    command: Remote,
    server: Option<String>,
    profile: String,
    format: Option<String>,
) -> Result<()> {
    use reqwest::Method;
    let profile = Profile::new(profile)?;
    let base = || profile.resolve(server.as_deref());
    let mut params = Vec::new();
    let mut body = None;
    let (method, path) = match command {
        Remote::Config(args) => return profile.configure(args.command),
        Remote::Logout => return profile.logout(),
        Remote::Whoami => return auth::whoami(&profile),
        Remote::Login(args) => return auth::login(&profile, base()?, args).await,
        Remote::Status => return client::status(&base()?).await,
        Remote::Get(args) => (Method::GET, reference(&args.reference)?.to_owned()),
        Remote::History(args) => (
            Method::GET,
            format!("{}/_history", reference(&args.reference)?),
        ),
        Remote::Create(args) => {
            resource_type(&args.resource_type)?;
            body = Some(args.file);
            (Method::POST, args.resource_type)
        }
        Remote::Update(args) => {
            reference(&args.reference)?;
            body = Some(args.file);
            (Method::PUT, args.reference)
        }
        Remote::Delete(args) => (Method::DELETE, reference(&args.reference)?.to_owned()),
        Remote::Search(args) => {
            params = search_params(&args)?;
            resource_type(&args.resource_type)?;
            (Method::GET, args.resource_type)
        }
        Remote::Metadata => (Method::GET, "metadata".into()),
    };
    let format = profile.format(format.as_deref())?;
    let client = client::FhirClient::new(base()?, profile.credentials()?)?;
    let body = body.map(read_body).transpose()?;
    let deleting = method == Method::DELETE;
    let value = client
        .request(method, &path, &params, body.as_ref())
        .await?;
    if deleting {
        eprintln!("Deleted {path}");
    } else if path == "metadata" && matches!(format, OutputFormat::Table) {
        output::metadata(&value);
    } else {
        output::print_value(&value, format)?;
    }
    Ok(())
}
