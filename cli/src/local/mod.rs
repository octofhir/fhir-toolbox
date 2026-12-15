//! Local operations share one immutable model and expression cache per invocation.
mod output;

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use fhir_toolbox::Toolbox;
use octofhir_fhirschema::validation::{ResourceJsonError, SourceIssue, parse_resource_json};
use octofhir_fhirschema::{FhirVersion, ValidationResult, get_schemas};
use serde_json::{Value, json};

use output::{Diagnostic, Format, Record, Report, Status};

#[derive(Subcommand)]
pub enum Local {
    /// Validate a JSON resource, NDJSON stream, or directory without network access.
    Validate {
        /// File, directory, or - for stdin.
        #[arg(default_value = "-")]
        input: PathBuf,
        /// Canonical URL (optionally versioned) or unique name in a loaded package.
        #[arg(long, visible_alias = "profile-url")]
        ig_profile: Option<String>,
        #[command(flatten)]
        options: Options,
    },
    /// Evaluate FHIRPath on each input resource, or on an empty collection.
    Path {
        /// FHIRPath expression.
        expression: String,
        /// File, directory, or - for stdin.
        input: Option<PathBuf>,
        #[command(flatten)]
        options: Options,
    },
}

#[derive(Args)]
pub struct Options {
    /// FHIR core release (r4, r4b, r5, r6).
    #[arg(long, default_value = "r4")]
    fhir: FhirVersion,
    /// Local package folder or installed name@version. Repeat to add dependencies.
    #[arg(long = "package")]
    packages: Vec<String>,
    /// Read one resource per nonblank line (automatic for .ndjson and .jsonl).
    #[arg(long)]
    ndjson: bool,
}

enum Operation {
    Validate(Option<String>),
    Path(String),
}

struct Session {
    toolbox: Toolbox,
    version: FhirVersion,
    operation: Operation,
}

impl Session {
    async fn evaluate(&self, source: &str, line: Option<usize>, text: Option<&str>) -> Record {
        let mut row = Record::new(source, line);
        let mut args = json!({});
        if let Some(text) = text {
            let resource = match parse_resource_json(text, self.version) {
                Ok(value) => value,
                Err(ResourceJsonError::Syntax(error)) => {
                    return row.failed("json.syntax", error.to_string());
                }
                Err(ResourceJsonError::Invalid(issues)) => {
                    row.status = match self.operation {
                        Operation::Validate(_) => Status::Invalid,
                        Operation::Path(_) => Status::Failed,
                    };
                    for issue in issues {
                        let code = match issue {
                            SourceIssue::Duplicate(_) => "json.duplicate",
                            SourceIssue::Decimal(_) => "json.decimal",
                        };
                        row.diagnostics
                            .push(Diagnostic::error(code, issue.to_string()));
                    }
                    return row;
                }
            };
            if resource["resourceType"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
            {
                return row.failed(
                    "resource.type",
                    "Expected a FHIR object with a resourceType",
                );
            }
            args["resource"] = resource;
        }
        let (tool, code) = match &self.operation {
            Operation::Validate(profile) => {
                if let Some(url) = profile {
                    args["profile"] = Value::String(url.clone());
                }
                ("validate_resource", "validation.execution")
            }
            Operation::Path(expression) => {
                args["expression"] = Value::String(expression.clone());
                ("evaluate_fhirpath", "fhirpath.execution")
            }
        };
        let response = match self.toolbox.call(tool, &args).await {
            Ok(value) => value,
            Err(error) => return row.failed(code, error.to_string()),
        };
        match self.operation {
            Operation::Validate(_) => match serde_json::from_value::<ValidationResult>(response) {
                Ok(validation) => row.validation(validation),
                Err(error) => row.failed("validation.response", error.to_string()),
            },
            Operation::Path(_) => {
                let mut response = response;
                row.result = Some(response["result"].take());
                row
            }
        }
    }

    async fn read(
        &self,
        source: &str,
        mut reader: impl BufRead,
        ndjson: bool,
        report: &mut Report<'_>,
    ) -> Result<()> {
        let mut buffer = String::new();
        if !ndjson {
            let row = match reader.read_to_string(&mut buffer) {
                Ok(_) => self.evaluate(source, None, Some(&buffer)).await,
                Err(error) => Record::new(source, None).failed("input.read", error.to_string()),
            };
            return report.emit(row);
        }

        let mut seen = false;
        for line in 1.. {
            buffer.clear();
            match reader.read_line(&mut buffer) {
                Ok(0) => break,
                Ok(_) if buffer.trim().is_empty() => continue,
                Ok(_) => {
                    seen = true;
                    report.emit(self.evaluate(source, Some(line), Some(&buffer)).await)?;
                }
                Err(error) => {
                    return report.emit(
                        Record::new(source, Some(line)).failed("input.read", error.to_string()),
                    );
                }
            }
        }
        if !seen {
            report.emit(Record::new(source, None).failed("input.empty", "No NDJSON records"))?;
        }
        Ok(())
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

// Do not follow descendant symlinks, including loops or links outside the requested tree.
fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            collect(&path, files)?;
        } else if kind.is_file() && matches!(extension(&path).as_str(), "json" | "jsonl" | "ndjson")
        {
            files.push(path);
        }
    }
    Ok(())
}

/// Both modes use only embedded cores and explicitly supplied local packages.
pub async fn run(cmd: Local, format: Option<String>, _offline: bool) -> Result<u8> {
    let format = Format::parse(format.as_deref())?;
    let (operation, input, options) = match cmd {
        Local::Validate {
            input,
            ig_profile,
            options,
        } => (Operation::Validate(ig_profile), Some(input), options),
        Local::Path {
            expression,
            input,
            options,
        } => (Operation::Path(expression), input, options),
    };
    ensure!(
        !options.ndjson || input.is_some(),
        "--ndjson requires an input file or - for stdin"
    );
    ensure!(
        !get_schemas(options.fhir).is_empty(),
        "{} is not embedded in this build",
        options.fhir.as_str()
    );
    let mut builder = Toolbox::builder(options.fhir);
    for spec in &options.packages {
        builder = builder.loaded_package(crate::load_package(spec).await?);
    }
    let session = Session {
        toolbox: builder.build().await?,
        version: options.fhir,
        operation,
    };
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    let mut report = Report::new(&mut stdout, format)?;
    match input {
        None => report.emit(session.evaluate("<expression>", None, None).await)?,
        Some(path) if path == Path::new("-") => {
            session
                .read("-", io::stdin().lock(), options.ndjson, &mut report)
                .await?;
        }
        Some(path) => {
            let mut files = Vec::new();
            if path.is_dir() {
                if let Err(error) = collect(&path, &mut files) {
                    report.emit(
                        Record::new(&path.to_string_lossy(), None)
                            .failed("input.read", error.to_string()),
                    )?;
                } else if files.is_empty() {
                    report.emit(
                        Record::new(&path.to_string_lossy(), None)
                            .failed("input.empty", "No JSON or NDJSON files"),
                    )?;
                }
                files.sort();
            } else {
                files.push(path);
            }
            for path in files {
                let source = path.to_string_lossy();
                let ndjson =
                    options.ndjson || matches!(extension(&path).as_str(), "ndjson" | "jsonl");
                match File::open(&path) {
                    Ok(file) => {
                        session
                            .read(&source, BufReader::new(file), ndjson, &mut report)
                            .await?
                    }
                    Err(error) => report
                        .emit(Record::new(&source, None).failed("input.open", error.to_string()))?,
                }
            }
        }
    }
    report.finish()
}
