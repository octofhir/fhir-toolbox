//! Exact keys for validation. Falling back to the first schema with a matching
//! URL would select an arbitrary version when multiple IGs are loaded.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use octofhir_fhirschema::{FhirSchema, SchemaProvider};

use crate::{Definition, Error, Toolbox, packages};

pub(crate) struct Catalog {
    schemas: HashMap<String, Arc<FhirSchema>>,
    ambiguous: HashSet<String>,
}

#[async_trait::async_trait]
impl SchemaProvider for Catalog {
    async fn get_schema(&self, key: &str) -> Option<Arc<FhirSchema>> {
        self.schemas.get(key).cloned()
    }
}

impl Catalog {
    pub(crate) fn build(
        model: &mut HashMap<String, FhirSchema>,
        definitions: &[Definition],
    ) -> Self {
        let mut schemas = HashMap::new();
        for (name, schema) in model.iter() {
            let shared = Arc::new(schema.clone());
            schemas.insert(name.clone(), shared.clone());
            schemas.insert(schema.url.clone(), shared.clone());
            if let Some(version) = &schema.version {
                schemas.insert(format!("{}|{version}", schema.url), shared);
            }
        }

        // Count even definitions that fail translation. A broken second version
        // must not silently make an unversioned reference unambiguous.
        let mut seen = HashSet::new();
        let mut ambiguous = HashSet::new();
        let mut register = |key: String| {
            if schemas.contains_key(&key) || !seen.insert(key.clone()) {
                ambiguous.insert(key);
            }
        };
        for definition in definitions {
            register(definition.url().to_owned());
            if definition.version().is_some() {
                register(definition.canonical());
            }
        }

        for definition in definitions {
            let key = definition.canonical();
            // A relative name must never replace an embedded resource type.
            if !definition.url().contains(':') || ambiguous.contains(&key) {
                continue;
            }
            if let Some(schema) = packages::schema_of(definition) {
                let shared = Arc::new(schema.clone());
                schemas.insert(key.clone(), shared.clone());
                if !ambiguous.contains(definition.url()) {
                    schemas.insert(definition.url().to_owned(), shared);
                }
                model.insert(key, schema);
            }
        }
        Self { schemas, ambiguous }
    }

    /// Verify the entire base chain. The general-purpose schema compiler
    /// tolerates missing bases, but an explicit validation request must not.
    pub(crate) fn validation_key(
        &self,
        definition: &Definition,
        kind: &str,
    ) -> Result<String, Error> {
        let key = definition.canonical();
        if definition.kind() != kind {
            return Err(Error::InvalidArguments(format!(
                "{key} constrains {}, received {kind}",
                definition.kind()
            )));
        }
        if !definition.url().contains(':') || definition.url().contains('|') {
            return Err(Error::Failed(format!("invalid profile URL in {key}")));
        }
        let mut current = key.as_str();
        let mut visited = HashSet::new();
        loop {
            if !visited.insert(current) {
                return Err(Error::Failed(format!("cyclic baseDefinition at {current}")));
            }
            if self.ambiguous.contains(current) {
                return Err(Error::Failed(format!(
                    "ambiguous schema {current} in the loaded packages"
                )));
            }
            let schema = self.schemas.get(current).ok_or_else(|| {
                Error::Failed(format!(
                    "cannot validate {key}, missing or unreadable schema {current}"
                ))
            })?;
            if schema.derivation.as_deref() == Some("constraint") && schema.base.is_none() {
                return Err(Error::Failed(format!(
                    "missing baseDefinition for {current}"
                )));
            }
            match schema.base.as_deref() {
                Some(base) => current = base,
                None => break,
            }
        }
        Ok(key)
    }
}

impl Toolbox {
    pub(crate) fn definition(&self, selector: &str) -> Result<&Definition, Error> {
        let (key, version) = match selector.split_once('|') {
            Some((key, version)) if !version.is_empty() && !version.contains('|') => {
                (key, Some(version))
            }
            Some(_) => {
                return Err(Error::InvalidArguments(
                    "expected profile URL|version".into(),
                ));
            }
            None => (selector, None),
        };
        if key.trim().is_empty() {
            return Err(Error::InvalidArguments("profile must not be empty".into()));
        }
        let by_url = self.definitions.iter().any(|d| d.url() == key);
        let mut matches = self.definitions.iter().filter(|d| {
            (if by_url { d.url() } else { d.name() }) == key
                && version.is_none_or(|v| d.version() == Some(v))
        });
        let first = matches
            .next()
            .ok_or_else(|| Error::Failed(format!("{selector} is in no loaded package")))?;
        if let Some(second) = matches.next() {
            let detail = if first.canonical() == second.canonical() {
                format!(
                    "{} and {} both define {}",
                    first.package,
                    second.package,
                    first.canonical()
                )
            } else {
                format!(
                    "specify a canonical such as {} or {}",
                    first.canonical(),
                    second.canonical()
                )
            };
            return Err(Error::InvalidArguments(format!(
                "ambiguous profile {selector}, {detail}"
            )));
        }
        Ok(first)
    }
}
