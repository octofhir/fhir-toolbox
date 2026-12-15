use anyhow::Result;
use fhir_diff::{Filter, Pool, Severity, report};

#[derive(clap::Args)]
pub struct Args {
    old: String,
    new: String,
    /// Additional base package for the old guide only. Repeat for multiple bases.
    #[arg(long = "old-base")]
    old_bases: Vec<String>,
    /// Additional base package for the new guide only. Repeat for multiple bases.
    #[arg(long = "new-base")]
    new_bases: Vec<String>,
    /// Return exit status 1 when a breaking change is found.
    #[arg(long)]
    fail_on_breaking: bool,
    /// Restrict comparison to a profile name or URL. Repeat to include more.
    #[arg(long = "ig-profile")]
    profiles: Vec<String>,
}

pub(crate) async fn side(root: &str, bases: &[String]) -> Result<fhir_diff::Loaded> {
    let mut loaded = crate::load_package(root).await?;
    for spec in bases {
        let base = crate::load_package(spec).await?;
        let package = &base.package;
        if let Some(pin) = loaded.package.dependencies.get(&package.name) {
            anyhow::ensure!(
                pin == &package.version,
                "{} requires {}@{}, found {}",
                loaded.package.id(),
                package.name,
                pin,
                package.version
            );
        }
        anyhow::ensure!(
            package.name != loaded.package.name
                && !loaded
                    .dependencies
                    .iter()
                    .any(|other| other.name == package.name && other.version != package.version),
            "Conflicting base {} for {}",
            package.id(),
            loaded.package.id()
        );
        loaded.dependencies.extend(base.dependencies);
        loaded.dependencies.push(base.package);
    }
    Ok(loaded)
}

pub async fn run(args: Args, format: Option<&str>) -> Result<u8> {
    let before = side(&args.old, &args.old_bases).await?;
    let after = side(&args.new, &args.new_bases).await?;
    let (a, b) = (Pool::new(&before), Pool::new(&after));
    let report = fhir_diff::diff(
        &before.package.id(),
        &a,
        &after.package.id(),
        &b,
        &Filter {
            profiles: args.profiles,
        },
    );
    let output = match format.unwrap_or("human") {
        "human" | "text" => report::text(&report, Severity::Info),
        "markdown" => report::markdown(&report, Severity::Info),
        "json" => report::json(&report),
        "sarif" => report::sarif(&report, Severity::Info),
        other => anyhow::bail!("Unsupported diff format: {other}"),
    };
    println!("{output}");
    Ok(u8::from(
        args.fail_on_breaking && report.worst() == Some(Severity::Breaking),
    ))
}
