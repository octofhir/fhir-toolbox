//! Compare actual validation outcomes using two independent, reusable package contexts.

use crate::{Error, Toolbox};
use fhir_diff::Loaded;
use octofhir_fhirschema::{FhirSchemaErrorCode as Code, FhirVersion};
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

// Preserve the direct dependency pin when the same package also appears
// transitively at a different version. Unavailable bases remain unresolved.
fn pinned(mut loaded: Loaded) -> Loaded {
    loaded.dependencies.retain(|dep| {
        let Some(pin) = loaded.package.dependencies.get(&dep.name) else {
            return true;
        };
        let numeric = pin.split(['-', '+']).next().unwrap_or_default();
        let exact =
            numeric.split('.').count() == 3 && numeric.split('.').all(|s| s.parse::<u32>().is_ok());
        !exact || dep.version == *pin
    });
    loaded
}

fn unknown(code: &str, reason: &str) -> Value {
    json!({"valid":null,"issues":[],"error":reason,"reason":code})
}

async fn assess_side(toolbox: &Toolbox, resource: &Value, profile: &str) -> Value {
    let mut candidates = toolbox
        .definitions
        .iter()
        .filter(|d| d.package == toolbox.packages[0] && d.is_profile() && d.url() == profile);
    let Some(definition) = candidates.next() else {
        return unknown("profile.missing", "Profile not found in the root package");
    };
    if candidates.next().is_some() {
        return unknown("profile.ambiguous", "Ambiguous profile in the root package");
    }
    let result = match toolbox
        .validate(resource, Some(&definition.canonical()))
        .await
    {
        Ok(result) => result,
        Err(error) => return unknown("profile.validation", &error.to_string()),
    };
    let mut issues = Vec::new();
    let mut incomplete = None;
    for (severity, list) in [("error", result.errors), ("warning", result.warnings)] {
        for mut issue in list {
            // 0.4.1 uses the same code for false and evaluation failures.
            // An evaluator failure cannot establish an invalid resource.
            if issue.error_type == Code::UnknownSchema.to_string()
                || (issue.error_type == Code::ConstraintViolation.to_string()
                    && issue.constraint_key.as_ref().is_some_and(|key| {
                        issue.message.as_deref().is_some_and(|msg| {
                            msg.starts_with(&format!("Constraint '{key}' evaluation failed: "))
                        })
                    }))
            {
                incomplete = Some(if issue.error_type == Code::UnknownSchema.to_string() {
                    "schema.unavailable"
                } else {
                    "invariant.evaluation"
                });
            }
            // Unknown keys are input data. A dotted key may span multiple path segments.
            let message = issue.message.as_deref().unwrap_or_default();
            let child = if issue.error_type == Code::UnknownElement.to_string() {
                let excluded = message
                    .strip_prefix("Excluded element '")
                    .and_then(|s| s.strip_suffix("' is present"));
                if excluded.is_none() {
                    issue.path = vec![json!(definition.kind()), json!("?")];
                }
                excluded
            } else if issue.error_type == Code::CardinalityViolation.to_string() {
                // Schema 0.4.1 reports the parent for a missing child.
                message
                    .strip_prefix("Required element '")
                    .and_then(|s| s.strip_suffix("' is missing"))
            } else {
                None
            };
            if let Some(child) = child
                && !child.is_empty()
                && child
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_[]".contains(&b))
                && issue.path.last().and_then(Value::as_str) != Some(child)
            {
                issue.path.push(Value::String(child.to_owned()));
            }
            let mut item = json!({"severity":severity,"code":issue.error_type,"path":issue.path,"message":issue.message});
            if let Some(key) = issue.constraint_key.filter(|k| {
                !k.is_empty()
                    && k.len() <= 128
                    && k.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
            }) {
                item["constraint"] = json!(key);
            }
            issues.push(item);
        }
    }
    if let Some(reason) = incomplete {
        return json!({"valid":null,"issues":issues,"profile":definition.canonical(),"error":"Validation could not be completed","reason":reason});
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
                .loaded_package(pinned(old))
                .build()
                .await?,
            after: Toolbox::builder(version)
                .loaded_package(pinned(new))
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
                return json!({"status":"unresolved","error":error,"profile":null,"before":unknown("profile.selection",error),"after":unknown("profile.selection",error)});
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
