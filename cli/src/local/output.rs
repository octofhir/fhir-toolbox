//! Emit each record before reading the next one, even inside a JSON document.
use std::io::Write;

use anyhow::{Result, bail};
use octofhir_fhirschema::{ValidationError, ValidationResult};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(super) enum Format {
    Human,
    Json,
    Ndjson,
    Sarif,
    Outcome,
}

impl Format {
    pub fn parse(value: Option<&str>) -> Result<Self> {
        Ok(
            match value.unwrap_or("human").to_ascii_lowercase().as_str() {
                "human" | "text" => Self::Human,
                "json" => Self::Json,
                "ndjson" | "jsonl" => Self::Ndjson,
                "sarif" => Self::Sarif,
                "operationoutcome" | "operation-outcome" | "outcome" => Self::Outcome,
                _ => bail!("Expected human, json, ndjson, sarif or operationoutcome"),
            },
        )
    }
}

#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub(super) enum Status {
    Valid,
    Invalid,
    Failed,
}

#[derive(Serialize)]
pub(super) struct Diagnostic {
    severity: &'static str,
    code: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    expression: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    constraint: Option<String>,
}

impl Diagnostic {
    pub fn error(code: &str, message: impl Into<String>) -> Self {
        Self {
            severity: "error",
            code: code.into(),
            message: message.into(),
            expression: None,
            constraint: None,
        }
    }

    fn from_issue(issue: ValidationError, severity: &'static str) -> Self {
        let mut expression = String::new();
        for part in issue.path {
            if let Some(field) = part.as_str() {
                if !expression.is_empty() && !field.starts_with('[') {
                    expression.push('.');
                }
                expression.push_str(field);
            } else if let Some(index) = part.as_u64() {
                expression.push_str(&format!("[{index}]"));
            }
        }
        Self {
            severity,
            code: issue.error_type,
            message: issue.message.unwrap_or_else(|| "Validation issue".into()),
            expression: (!expression.is_empty()).then_some(expression),
            constraint: issue.constraint_key,
        }
    }
}

#[derive(Serialize)]
pub(super) struct Record {
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
    pub status: Status,
    pub diagnostics: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

impl Record {
    pub fn new(source: &str, line: Option<usize>) -> Self {
        Self {
            source: source.into(),
            line,
            status: Status::Valid,
            diagnostics: Vec::new(),
            result: None,
        }
    }

    pub fn failed(mut self, code: &str, message: impl Into<String>) -> Self {
        self.status = Status::Failed;
        self.diagnostics.push(Diagnostic::error(code, message));
        self
    }

    pub fn validation(mut self, result: ValidationResult) -> Self {
        if !result.valid {
            self.status = Status::Invalid;
        }
        for (issues, severity) in [(result.errors, "error"), (result.warnings, "warning")] {
            self.diagnostics.extend(
                issues
                    .into_iter()
                    .map(|e| Diagnostic::from_issue(e, severity)),
            );
        }
        // Invariant checks may traverse unordered schema maps.
        self.diagnostics.sort_by(|a, b| {
            (
                &a.severity,
                &a.expression,
                &a.code,
                &a.constraint,
                &a.message,
            )
                .cmp(&(
                    &b.severity,
                    &b.expression,
                    &b.code,
                    &b.constraint,
                    &b.message,
                ))
        });
        self
    }

    fn location(&self) -> String {
        self.line
            .map_or_else(|| self.source.clone(), |n| format!("{}:{n}", self.source))
    }
}

#[derive(Default, Serialize)]
struct Summary {
    total: usize,
    valid: usize,
    invalid: usize,
    failed: usize,
}

pub(super) struct Report<'a> {
    out: &'a mut dyn Write,
    format: Format,
    summary: Summary,
    written: bool,
}

impl<'a> Report<'a> {
    pub fn new(out: &'a mut dyn Write, format: Format) -> Result<Self> {
        let prefix = match format {
            Format::Human | Format::Ndjson => "",
            Format::Json => r#"{"results":["#,
            Format::Outcome => r#"{"resourceType":"OperationOutcome","issue":["#,
            Format::Sarif => {
                r#"{"version":"2.1.0","runs":[{"tool":{"driver":{"name":"OctoFHIR"}},"results":["#
            }
        };
        out.write_all(prefix.as_bytes())?;
        Ok(Self {
            out,
            format,
            summary: Summary::default(),
            written: false,
        })
    }

    fn item(&mut self, value: &impl Serialize) -> Result<()> {
        if self.written {
            self.out.write_all(b",")?;
        }
        serde_json::to_writer(&mut *self.out, value)?;
        self.written = true;
        Ok(())
    }

    pub fn emit(&mut self, row: Record) -> Result<()> {
        self.summary.total += 1;
        let label = match row.status {
            Status::Valid => {
                self.summary.valid += 1;
                "valid"
            }
            Status::Invalid => {
                self.summary.invalid += 1;
                "invalid"
            }
            Status::Failed => {
                self.summary.failed += 1;
                "failed"
            }
        };
        match self.format {
            Format::Json => self.item(&row)?,
            Format::Ndjson => {
                serde_json::to_writer(&mut *self.out, &row)?;
                writeln!(self.out)?;
                self.out.flush()?;
            }
            Format::Human => {
                let location = row.location();
                if let Some(result) = &row.result {
                    writeln!(self.out, "{location}: {result}")?;
                } else {
                    writeln!(self.out, "{location}: {label}")?;
                }
                for issue in &row.diagnostics {
                    writeln!(
                        self.out,
                        "  {} {} {} {}",
                        issue.severity,
                        issue.code,
                        issue.expression.as_deref().unwrap_or(""),
                        issue.message
                    )?;
                }
            }
            Format::Outcome | Format::Sarif => {
                for issue in &row.diagnostics {
                    self.diagnostic(&row, issue)?;
                }
                if let Some(result) = &row.result {
                    let issue = Diagnostic {
                        severity: "information",
                        code: "fhirpath.result".into(),
                        message: result.to_string(),
                        expression: None,
                        constraint: None,
                    };
                    self.diagnostic(&row, &issue)?;
                }
            }
        }
        Ok(())
    }

    fn diagnostic(&mut self, row: &Record, issue: &Diagnostic) -> Result<()> {
        if matches!(self.format, Format::Outcome) {
            let code = match (row.status, issue.severity) {
                (_, "information") => "informational",
                (Status::Failed, _) => "processing",
                _ => "invalid",
            };
            let mut item = json!({
                "severity":issue.severity, "code":code,
                "details":{"text":issue.code},
                "diagnostics":format!("{}: {}",row.location(),issue.message)
            });
            if let Some(path) = &issue.expression {
                item["expression"] = json!([path]);
            }
            return self.item(&item);
        }
        let level = if issue.severity == "information" {
            "note"
        } else {
            issue.severity
        };
        let mut location = json!({"artifactLocation":{"uri":artifact_uri(&row.source)}});
        if let Some(line) = row.line {
            location["region"] = json!({"startLine":line});
        }
        self.item(&json!({
            "ruleId":issue.code,"level":level,"message":{"text":issue.message},
            "locations":[{"physicalLocation":location}],
            "properties":{"expression":issue.expression,"constraint":issue.constraint}
        }))
    }

    pub fn finish(mut self) -> Result<u8> {
        match self.format {
            Format::Json => {
                self.out.write_all(br#"],"summary":"#)?;
                serde_json::to_writer(&mut *self.out, &self.summary)?;
                writeln!(self.out, "}}")?;
            }
            Format::Sarif => self.out.write_all(b"]}]}\n")?,
            Format::Outcome => {
                if !self.written {
                    self.item(&json!({"severity":"information","code":"informational",
                        "diagnostics":format!("Validated {} resource(s)", self.summary.valid)}))?;
                }
                self.out.write_all(b"]}\n")?;
            }
            Format::Human | Format::Ndjson => {}
        }
        self.out.flush()?;
        Ok(if self.summary.failed > 0 {
            2
        } else if self.summary.invalid > 0 {
            1
        } else {
            0
        })
    }
}

// SARIF artifactLocation.uri is a URI reference, including for relative paths.
fn artifact_uri(source: &str) -> String {
    let mut uri = String::new();
    for byte in source.replace('\\', "/").bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}
