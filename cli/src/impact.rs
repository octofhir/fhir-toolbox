// SPDX-License-Identifier: Apache-2.0
//! Stream resource comparisons using one pair of validators for the entire dataset.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use crate::local::{collect, extension};
use anyhow::{Result, bail};
use fhir_toolbox::impact::Impact;
use octofhir_fhirschema::validation::{ResourceJsonError, parse_resource_json};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(clap::Args)]
pub struct Args {
    /// Original guide folder or installed name@version.
    #[arg(long)]
    from: String,
    /// Updated guide folder or installed name@version.
    #[arg(long)]
    to: String,
    /// JSON resource, Bundle, NDJSON file, directory, or - for stdin.
    #[arg(long)]
    input: PathBuf,
    /// Select the same profile on both sides by unversioned canonical URL.
    #[arg(long)]
    ig_profile: Option<String>,
    /// Additional base for the original guide. Repeat for multiple bases.
    #[arg(long = "old-base")]
    old_bases: Vec<String>,
    /// Additional base for the updated guide. Repeat for multiple bases.
    #[arg(long = "new-base")]
    new_bases: Vec<String>,
    /// Read one resource or Bundle per nonblank line. Automatic for .ndjson and .jsonl.
    #[arg(long)]
    ndjson: bool,
}

#[derive(Default, Serialize)]
struct Summary {
    total: usize,
    previously_valid: usize,
    newly_invalid: usize,
    newly_valid: usize,
    unchanged_valid: usize,
    unchanged_invalid: usize,
    unresolved: usize,
}

enum Format {
    Human,
    Html,
    Json,
    Ndjson,
}

struct Report<'a> {
    engine: Impact,
    profile: Option<String>,
    format: Format,
    out: &'a mut dyn Write,
    summary: Summary,
}

fn safe_element(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_[]".contains(&c))
}

// Only structural data belongs in an impact report. Validator messages can
// contain input values, and arbitrary JSON keys may contain other text.
fn issue_path(issue: &Value) -> Vec<Value> {
    issue["path"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| {
            if part.is_u64() || part.as_str().is_some_and(safe_element) {
                part.clone()
            } else {
                json!("?")
            }
        })
        .collect()
}

fn verdict(side: &Value) -> Value {
    let mut issues: Vec<_> = side["issues"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|issue| {
            let mut item =
                json!({"code":issue["code"],"severity":issue["severity"],"path":issue_path(issue)});
            if let Some(key) = issue.get("constraint") {
                item["constraint"] = key.clone();
            }
            item
        })
        .collect();
    issues.sort_by_cached_key(Value::to_string);
    let mut result = json!({"valid":side["valid"].as_bool(),"issues":issues});
    if let Some(reason) = side["reason"].as_str() {
        result["reason"] = json!(reason);
    }
    result
}

impl Report<'_> {
    fn emit(
        &mut self,
        file: usize,
        line: Option<usize>,
        entry: Option<usize>,
        result: Value,
    ) -> Result<()> {
        let summary = &mut self.summary;
        summary.total += 1;
        summary.previously_valid += usize::from(result["before"]["valid"] == true);
        let status = result["status"].as_str().unwrap_or("unresolved");
        match status {
            "newly_invalid" => summary.newly_invalid += 1,
            "newly_valid" => summary.newly_valid += 1,
            "unchanged_valid" => summary.unchanged_valid += 1,
            "unchanged_invalid" => summary.unchanged_invalid += 1,
            _ => summary.unresolved += 1,
        }
        let mut row = json!({
            "index":summary.total, "file":file, "status":status,
            "before":verdict(&result["before"]), "after":verdict(&result["after"]),
        });
        if let Some(n) = line {
            row["line"] = json!(n);
        }
        if let Some(n) = entry {
            row["entry"] = json!(n);
        }
        if status == "unresolved" {
            row["error"] = json!(
                result["input_error"]
                    .as_str()
                    .or_else(|| result["after"]["reason"].as_str())
                    .or_else(|| result["before"]["reason"].as_str())
                    .unwrap_or("assessment.unresolved")
            );
        }
        match self.format {
            Format::Html => crate::html::assessment(self.out, &row)?,
            Format::Json => {
                if summary.total > 1 {
                    write!(self.out, ",")?;
                }
                write!(self.out, "{row}")?;
            }
            Format::Ndjson => writeln!(self.out, "{row}")?,
            Format::Human => {
                write!(self.out, "#{} file {file}", summary.total)?;
                if let Some(n) = line {
                    write!(self.out, " line {n}")?;
                }
                if let Some(n) = entry {
                    write!(self.out, " entry {n}")?;
                }
                write!(self.out, "  {status}")?;
                if let Some(code) = row["error"].as_str() {
                    write!(self.out, "  {code}")?;
                }
                for side in ["before", "after"] {
                    for issue in row[side]["issues"].as_array().into_iter().flatten() {
                        write!(
                            self.out,
                            "  {side} {}",
                            issue["code"].as_str().unwrap_or("issue")
                        )?;
                        if let Some(key) = issue["constraint"].as_str() {
                            write!(self.out, " {key}")?;
                        }
                        for (i, part) in issue["path"].as_array().into_iter().flatten().enumerate()
                        {
                            if let Some(field) = part.as_str() {
                                let separator = if i == 0 {
                                    " "
                                } else if field.starts_with('[') {
                                    ""
                                } else {
                                    "."
                                };
                                write!(self.out, "{separator}{field}")?;
                            } else {
                                write!(self.out, "[{part}]")?;
                            }
                        }
                    }
                }
                writeln!(self.out)?;
            }
        }
        Ok(())
    }

    fn problem(&mut self, file: usize, line: Option<usize>, code: &str) -> Result<()> {
        self.emit(file, line, None, json!({"input_error":code}))
    }

    async fn assess(
        &mut self,
        file: usize,
        line: Option<usize>,
        entry: Option<usize>,
        resource: &Value,
    ) -> Result<()> {
        let result = if resource["resourceType"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
        {
            json!({"input_error":"resource.type"})
        } else {
            self.engine.assess(resource, self.profile.as_deref()).await
        };
        self.emit(file, line, entry, result)
    }

    async fn document(&mut self, file: usize, line: Option<usize>, text: &str) -> Result<()> {
        let value = match parse_resource_json(text, self.engine.version()) {
            Ok(value) => value,
            Err(ResourceJsonError::Syntax(_)) => return self.problem(file, line, "json.syntax"),
            Err(ResourceJsonError::Invalid(_)) => return self.problem(file, line, "json.invalid"),
        };
        if value["resourceType"] != "Bundle" {
            return self.assess(file, line, None, &value).await;
        }
        let Some(entries) = value["entry"]
            .as_array()
            .filter(|entries| !entries.is_empty())
        else {
            return self.problem(file, line, "bundle.empty");
        };
        for (index, entry) in entries.iter().enumerate() {
            self.assess(file, line, Some(index + 1), &entry["resource"])
                .await?;
        }
        Ok(())
    }

    async fn read(&mut self, file: usize, mut input: impl BufRead, ndjson: bool) -> Result<()> {
        if !ndjson {
            let mut buffer = String::new();
            if input.read_to_string(&mut buffer).is_err() {
                return self.problem(file, None, "input.read");
            }
            return self.document(file, None, &buffer).await;
        }
        let mut buffer = Vec::new();
        let previous = self.summary.total;
        for line in 1.. {
            buffer.clear();
            match input.read_until(b'\n', &mut buffer) {
                Ok(0) => break,
                Ok(_) => match std::str::from_utf8(&buffer) {
                    Ok(text) if text.trim().is_empty() => continue,
                    Ok(text) => self.document(file, Some(line), text).await?,
                    Err(_) => self.problem(file, Some(line), "input.invalid_utf8")?,
                },
                Err(_) => return self.problem(file, Some(line), "input.read"),
            }
        }
        if self.summary.total == previous {
            self.problem(file, None, "input.empty")?;
        }
        Ok(())
    }

    fn finish(self) -> Result<u8> {
        let s = self.summary;
        match self.format {
            Format::Html => crate::html::end(
                self.out,
                &format!(
                    "{} resources · {} previously valid · {} newly invalid · {} newly valid · {} unresolved",
                    s.total, s.previously_valid, s.newly_invalid, s.newly_valid, s.unresolved
                ),
            )?,
            Format::Json => writeln!(self.out, "],\"summary\":{}}}", json!(s))?,
            Format::Ndjson => writeln!(self.out, "{}", json!({"summary":s}))?,
            Format::Human => writeln!(
                self.out,
                "Total {}  Previously valid {}\nNewly invalid {}  Newly valid {}\nUnchanged valid {}  Unchanged invalid {}  Unresolved {}",
                s.total,
                s.previously_valid,
                s.newly_invalid,
                s.newly_valid,
                s.unchanged_valid,
                s.unchanged_invalid,
                s.unresolved
            )?,
        }
        self.out.flush()?;
        Ok(if s.unresolved > 0 {
            2
        } else {
            u8::from(s.newly_invalid > 0)
        })
    }
}

pub async fn run(args: Args, format: Option<&str>) -> Result<u8> {
    let format = match format.unwrap_or("human") {
        "human" | "text" => Format::Human,
        "json" => Format::Json,
        "html" => Format::Html,
        "ndjson" | "jsonl" => Format::Ndjson,
        _ => bail!("Expected human, json, html or ndjson"),
    };
    let old = crate::diff::side(&args.from, &args.old_bases).await?;
    let new = crate::diff::side(&args.to, &args.new_bases).await?;
    let caption = format!(
        "{} → {} · Local validation results. File, line and entry numbers identify the input without disclosing resource values.",
        old.package.id(),
        new.package.id()
    );
    let engine = Impact::new(old, new).await?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    if matches!(format, Format::Html) {
        crate::html::start(
            &mut out,
            "Dataset impact",
            &caption,
            ["Outcome", "Input", "Before", "After and next steps"],
        )?;
    }
    if matches!(format, Format::Json) {
        write!(out, "{{\"results\":[")?;
    }
    let mut report = Report {
        engine,
        profile: args.ig_profile,
        format,
        out: &mut out,
        summary: Summary::default(),
    };
    if args.input == Path::new("-") {
        report.read(1, io::stdin().lock(), args.ndjson).await?;
    } else {
        let mut files = Vec::new();
        if args.input.is_dir() {
            if collect(&args.input, &mut files).is_err() {
                report.problem(1, None, "input.read")?;
                return report.finish();
            }
            files.sort();
            if files.is_empty() {
                report.problem(1, None, "input.empty")?;
            }
        } else {
            files.push(args.input);
        }
        for (index, path) in files.iter().enumerate() {
            let ndjson = args.ndjson || matches!(extension(path).as_str(), "ndjson" | "jsonl");
            match File::open(path) {
                Ok(file) => report.read(index + 1, BufReader::new(file), ndjson).await?,
                Err(_) => report.problem(index + 1, None, "input.open")?,
            }
        }
    }
    report.finish()
}
