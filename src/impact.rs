//! Compare actual validation outcomes using two independent, reusable package contexts.

use crate::{Error, Toolbox};
use fhir_diff::Loaded;
use octofhir_fhirschema::FhirVersion;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// A pair of prepared validators. No package or resource is fetched during assessment.
pub struct Impact {
    before: Toolbox,
    after: Toolbox,
}

fn release(input: &Loaded) -> Result<FhirVersion, Error> {
    let [release] = input.package.fhir_versions.as_slice() else {
        return Err(Error::Package(format!(
            "Expected one FHIR release for {}",
            input.package.id()
        )));
    };
    FhirVersion::parse(release)
        .ok_or_else(|| Error::Package(format!("Unsupported FHIR release {release}")))
}

fn unknown(reason: &str) -> Value {
    json!({"valid":null,"issues":[],"error":reason})
}

async fn assess_side(toolbox: &Toolbox, resource: &Value, profile: &str) -> Value {
    let Some(definition) = toolbox
        .definitions
        .iter()
        .find(|d| d.package == toolbox.packages[0] && d.is_profile() && d.url() == profile)
    else {
        return unknown("Profile not found in the root package");
    };
    let result = match toolbox.validate(resource, Some(profile)).await {
        Ok(result) => result,
        Err(error) => return unknown(&error.to_string()),
    };
    let mut issues = Vec::new();
    for (severity, list) in [("error", result.errors), ("warning", result.warnings)] {
        for mut issue in list {
            // Schema 0.4.1 reports the parent for missing children. Only extend
            // this specific diagnostic, never interpret arbitrary message text.
            if issue.error_type
                == octofhir_fhirschema::FhirSchemaErrorCode::CardinalityViolation.to_string()
                && let Some(child) = issue
                    .message
                    .as_deref()
                    .and_then(|s| s.strip_prefix("Required element '"))
                    .and_then(|s| s.strip_suffix("' is missing"))
                && !child.is_empty()
                && child
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_[]".contains(&b))
                && issue.path.last().and_then(Value::as_str) != Some(child)
            {
                issue.path.push(Value::String(child.to_owned()));
            }
            issues.push(json!({"severity":severity,"code":issue.error_type,"path":issue.path,"message":issue.message}));
        }
    }
    json!({"valid":result.valid,"issues":issues,"profile":definition.canonical()})
}

impl Impact {
    /// Prepare both package graphs independently. Cross-release conversion is out of scope.
    pub async fn new(old: Loaded, new: Loaded) -> Result<Self, Error> {
        let version = release(&old)?;
        if version != release(&new)? {
            return Err(Error::Package(
                "Impact requires the same FHIR release on both sides".into(),
            ));
        }
        Ok(Self {
            before: Toolbox::builder(version)
                .loaded_package(old)
                .build()
                .await?,
            after: Toolbox::builder(version)
                .loaded_package(new)
                .build()
                .await?,
        })
    }

    /// Core release shared by both validators.
    pub fn version(&self) -> FhirVersion {
        self.before.version
    }

    fn select(&self, resource: &Value, explicit: Option<&str>) -> Result<String, &'static str> {
        let kind = resource["resourceType"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Missing resourceType")?;
        if let Some(url) = explicit {
            if !url.contains(':') || url.contains('|') {
                return Err("Supply an unversioned canonical profile URL");
            }
            return Ok(url.to_owned());
        }
        let mut candidates = BTreeSet::new();
        for side in [&self.before, &self.after] {
            for definition in &side.definitions {
                if definition.package == side.packages[0]
                    && definition.is_profile()
                    && definition.kind() == kind
                {
                    candidates.insert(definition.url());
                }
            }
        }
        if let Some(declared) = resource.get("meta").and_then(|meta| meta.get("profile")) {
            let list = declared
                .as_array()
                .ok_or("Expected meta.profile to be an array")?;
            if !list.is_empty() {
                candidates.retain(|url| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .any(|value| value.split('|').next() == Some(*url))
                });
            }
        }
        if candidates.len() != 1 {
            return Err("No unique matching profile. Specify a canonical URL");
        }
        Ok(candidates.pop_first().unwrap().to_owned())
    }

    /// Assess one resource against the same canonical in each root.
    /// An explicit unversioned URL takes priority over declared profile URLs.
    /// Without declarations, exactly one candidate must match the resource type.
    pub async fn assess(&self, resource: &Value, profile: Option<&str>) -> Value {
        let profile = match self.select(resource, profile) {
            Ok(profile) => profile,
            Err(error) => {
                return json!({"status":"unresolved","error":error,"profile":null,"before":unknown(error),"after":unknown(error)});
            }
        };
        let before = assess_side(&self.before, resource, &profile).await;
        let after = assess_side(&self.after, resource, &profile).await;
        let status = match (before["valid"].as_bool(), after["valid"].as_bool()) {
            (Some(true), Some(false)) => "newly_invalid",
            (Some(false), Some(true)) => "newly_valid",
            (Some(true), Some(true)) => "unchanged_valid",
            (Some(false), Some(false)) => "unchanged_invalid",
            _ => "unresolved",
        };
        json!({"profile":profile,"before":before,"after":after,"status":status})
    }
}
