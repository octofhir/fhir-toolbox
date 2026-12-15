// SPDX-License-Identifier: Apache-2.0
use anyhow::{Context, Result, ensure};
use maki_core::{
    ConfigLoader,
    canonical::CanonicalManagerConfig,
    export::{BuildOptions, BuildOrchestrator},
};
use std::path::PathBuf;

#[derive(clap::Subcommand)]
pub enum Fsh {
    /// Compile input/fsh using the project's Maki configuration.
    Build {
        #[arg(default_value = ".")]
        project: PathBuf,
        /// Write generated files here instead of PROJECT/fsh-generated.
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[arg(long)]
        snapshot: bool,
        /// Allow package downloads. By default all dependencies must be installed.
        #[arg(long)]
        install_dependencies: bool,
    },
}

pub async fn run(cmd: Fsh, format: Option<&str>, offline: bool) -> Result<u8> {
    let Fsh::Build {
        project,
        output,
        snapshot,
        install_dependencies,
    } = cmd;
    ensure!(
        !offline || !install_dependencies,
        "Cannot install dependencies in offline mode"
    );
    ensure!(
        matches!(format, None | Some("human" | "json")),
        "FSH supports human and json formats"
    );
    let project = project.canonicalize()?;
    let input_dir = project.join("input/fsh");
    ensure!(
        input_dir.is_dir(),
        "Missing input directory {}",
        input_dir.display()
    );
    let config = ConfigLoader::load(None, Some(&project))?;
    config
        .build
        .as_ref()
        .context("Missing build section")?
        .validate()
        .map_err(|errors| anyhow::anyhow!("{}", errors.join(", ")))?;
    let builder = BuildOrchestrator::new(
        config,
        BuildOptions {
            input_dir,
            output_dir: output.unwrap_or_else(|| project.join("fsh-generated")),
            generate_snapshots: snapshot,
            use_cache: false,
            ..Default::default()
        },
    );
    let result = if install_dependencies {
        builder.build().await?
    } else {
        builder
            .build_offline(CanonicalManagerConfig::load().await?)
            .await?
    };
    let stats = result.stats;
    if format == Some("json") {
        println!(
            "{}",
            serde_json::json!({"output":result.output_dir,"resources":stats.total_resources(),"errors":stats.errors,"warnings":stats.warnings})
        );
    } else {
        println!(
            "{} resources, {} errors, {} warnings in {}",
            stats.total_resources(),
            stats.errors,
            stats.warnings,
            result.output_dir.display()
        );
    }
    Ok(u8::from(stats.has_errors()))
}
