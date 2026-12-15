use anyhow::Result;
use fhir_diff::{Filter, Pool, Severity, report};

#[derive(clap::Args)]
pub struct Args {
    old: String,
    new: String,
    /// Return exit status 1 when a breaking change is found.
    #[arg(long)]
    fail_on_breaking: bool,
    /// Restrict comparison to a profile name or URL. Repeat to include more.
    #[arg(long = "ig-profile")]
    profiles: Vec<String>,
}

pub async fn run(args: Args, format: Option<&str>) -> Result<u8> {
    let before = crate::load_package(&args.old).await?;
    let after = crate::load_package(&args.new).await?;
    let (a, b) = Pool::pair(&before, &after);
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
