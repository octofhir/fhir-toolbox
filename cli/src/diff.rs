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
    /// Compare root CodeSystem, ValueSet, SearchParameter and CapabilityStatement resources.
    #[arg(long, conflicts_with_all = ["profiles","old_bases","new_bases"])]
    contracts: bool,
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
    if args.contracts {
        let report = crate::contracts::compare(&args.old, &args.new).await?;
        let summary = format!(
            "{} contracts · {} breaking · {} warnings · {} info",
            report.resources.len(),
            report.count(Severity::Breaking),
            report.count(Severity::Warning),
            report.count(Severity::Info)
        );
        match format.unwrap_or("human") {
            "json" => println!("{}", serde_json::to_string_pretty(&report)?),
            "html" => {
                let mut out = std::io::stdout().lock();
                crate::html::comparison(&mut out, &report.old, &report.new)?;
                for r in &report.resources {
                    crate::html::changes(
                        &mut out,
                        &format!("{}\n{}", r.resource_type, r.url),
                        &r.changes,
                    )?;
                }
                crate::html::end(
                    &mut out,
                    &format!("{summary}\n{}", report.notes.join(" · ")),
                )?;
            }
            "human" | "text" => {
                println!("{} → {}", report.old, report.new);
                for r in &report.resources {
                    if !r.changes.is_empty() {
                        println!("{} {}", r.resource_type, r.url);
                    }
                    for c in &r.changes {
                        println!(
                            "  {} {} {} {}",
                            c.severity.as_str(),
                            c.rule,
                            c.path,
                            c.message
                        );
                    }
                }
                for note in &report.notes {
                    println!("note: {note}");
                }
                println!("{summary}");
            }
            _ => anyhow::bail!("Expected human, json or html for --contracts"),
        }
        return Ok(u8::from(
            args.fail_on_breaking && report.worst() == Some(Severity::Breaking),
        ));
    }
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
        "html" => {
            let mut out = std::io::stdout().lock();
            crate::html::comparison(&mut out, &report.old, &report.new)?;
            for p in &report.profiles {
                crate::html::changes(&mut out, &format!("{}\n{}", p.name, p.url), &p.changes)?;
            }
            crate::html::end(
                &mut out,
                &format!(
                    "{} profiles · {}",
                    report.profiles.len(),
                    report.notes.join(" · ")
                ),
            )?;
            return Ok(u8::from(
                args.fail_on_breaking && report.worst() == Some(Severity::Breaking),
            ));
        }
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
