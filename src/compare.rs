//! Compare the two specified profiles in isolation. Only load the selected
//! ancestry on each side so another IG cannot override its version of a base.

use fhir_diff::{Filter, Loaded, Package, Pool, Severity};
use octofhir_fhirschema::FhirVersion;
use serde_json::{Value, json};

use crate::{Definition, Error, Toolbox};

fn source(definition: &Definition) -> fhir_diff::Definition {
    fhir_diff::Definition {
        file: definition.canonical(),
        json: definition.json.clone(),
    }
}

impl Toolbox {
    fn pool(&self, definition: &Definition) -> Result<Pool, Error> {
        self.catalog.validation_key(definition, definition.kind())?;
        let core = match self.version {
            FhirVersion::R4 => "4.0.1",
            FhirVersion::R4B => "4.3.0",
            FhirVersion::R5 => "5.0.0",
            FhirVersion::R6 => "6.0.0",
        };
        let mut bases = Package::default();
        // A pool indexes by plain URL. Refuse repeated URLs in one
        // ancestry instead of replacing a previously resolved version.
        let mut seen = std::collections::HashSet::from([definition.url()]);
        let mut current = definition;
        while let Some(base) = current.json["baseDefinition"].as_str() {
            // An embedded core schema is already in the pool. Validation
            // above rejects unknown bases and cycles before this walk.
            let url = base.split('|').next().unwrap_or(base);
            if !self.definitions.iter().any(|d| d.url() == url) {
                break;
            }
            if !seen.insert(url) {
                return Err(Error::Failed(format!(
                    "repeated profile URL in base chain at {base}"
                )));
            }
            current = self.definition(base)?;
            bases.definitions.push(source(current));
        }
        let pool = Pool::new(&Loaded {
            package: Package {
                fhir_versions: vec![core.to_owned()],
                definitions: vec![source(definition)],
                ..Package::default()
            },
            dependencies: vec![bases],
        });
        if let Some((key, reason)) = pool.skipped.first() {
            return Err(Error::Failed(format!("cannot compare {key}, {reason}")));
        }
        Ok(pool)
    }

    pub(crate) fn compare_profiles(
        &self,
        before: &str,
        after: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Value, Error> {
        let old = self.definition(before)?;
        let new = self.definition(after)?;
        if old.kind() != new.kind()
            || old.url() != new.url()
            || ![old, new]
                .iter()
                .all(|d| d.is_profile() || d.is_extension())
        {
            return Err(Error::InvalidArguments(
                "choose versions of the same profile or extension with the same URL and type"
                    .into(),
            ));
        }
        let report = fhir_diff::diff(
            &old.canonical(),
            &self.pool(old)?,
            &new.canonical(),
            &self.pool(new)?,
            &Filter::default(),
        );
        if !report.notes.is_empty() {
            return Err(Error::Failed(report.notes.join(", ")));
        }
        let [profile] = report.profiles.as_slice() else {
            return Err(Error::Failed(
                "cannot determine a unique profile diff".into(),
            ));
        };
        let changes: Vec<_> = profile.changes.iter().skip(offset).take(limit).collect();
        Ok(json!({
            "before": report.old,
            "after": report.new,
            "status": profile.status,
            "total": profile.changes.len(),
            "counts": {
                "breaking": report.count(Severity::Breaking),
                "warning": report.count(Severity::Warning),
                "info": report.count(Severity::Info),
            },
            "changes": changes,
        }))
    }
}
