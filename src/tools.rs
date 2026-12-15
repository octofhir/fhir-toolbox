//! The tools of a toolbox.

use octofhir_fhirpath::{Collection, EvaluationContext};
use octofhir_sof::ViewDefinition;
use serde_json::{Value, json};

use crate::packages::Definition;
use crate::{Error, Toolbox};

const MAX_BATCH: usize = 100;
const DEFAULT_LIMIT: usize = 20;

fn string<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, Error> {
    arguments[name]
        .as_str()
        .ok_or_else(|| Error::InvalidArguments(format!("{name} is required")))
}

fn page(arguments: &Value) -> Result<(usize, usize), Error> {
    let number = |key: &str, default| match arguments.get(key) {
        None => Ok(default),
        Some(value) => value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| Error::InvalidArguments(format!("{key} must be a nonnegative integer"))),
    };
    Ok((number("offset", 0)?, number("limit", DEFAULT_LIMIT)?))
}

fn summary(definition: &Definition) -> Value {
    json!({
        "url": definition.url(),
        "version": definition.version(),
        "canonical": definition.canonical(),
        "name": definition.name(),
        "title": definition.json["title"],
        "type": definition.kind(),
        "package": definition.package,
    })
}

/// What a differential says of an element.
fn element(element: &Value) -> Value {
    let mut described = json!({"path": element["path"]});
    for name in [
        "sliceName",
        "short",
        "min",
        "max",
        "type",
        "mustSupport",
        "binding",
        "maxLength",
        "constraint",
        "slicing",
        "contentReference",
    ] {
        if !element[name].is_null() {
            described[name] = element[name].clone();
        }
    }
    // Choice fields carry their FHIR type as a suffix, e.g. fixedBoolean.
    if let Some(fields) = element.as_object() {
        for (name, value) in fields {
            if ["fixed", "pattern", "minValue", "maxValue"]
                .iter()
                .any(|prefix| {
                    name.strip_prefix(prefix)
                        .is_some_and(|suffix| suffix.starts_with(char::is_uppercase))
                })
            {
                described[name] = value.clone();
            }
        }
    }
    described
}

impl Toolbox {
    /// The tools, as the `tools` of an MCP `tools/list` result.
    pub fn tools(&self) -> Vec<Value> {
        let text = |description: &str| json!({"type": "string", "description": description});
        let limit = json!({"type": "integer", "minimum": 0, "default": DEFAULT_LIMIT, "description": "Maximum number of results"});
        let offset = json!({"type": "integer", "minimum": 0, "default": 0, "description": "Number of results to skip"});
        let search = json!({"type": "object", "properties": {
            "query": text("Words to find in the name, title, URL or description"),
            "type": text("The resource type a profile constrains"),
            "limit": limit, "offset": offset,
        }});
        let tools = vec![
            json!({"name": "list_packages", "title": "List loaded packages",
                "description": "Get the active FHIR release, loaded package IDs and counts of profiles and extensions.",
                "annotations": {"readOnlyHint": true},
                "inputSchema": {"type":"object","properties":{}}}),
            json!({"name": "find_profiles", "title": "Find profiles",
                "description": "Find profiles in the loaded packages.",
                "annotations": {"readOnlyHint": true},
                "inputSchema": search}),
            json!({"name": "find_extensions", "title": "Find extensions",
            "description": "Find extensions in the loaded packages, with where they may be used.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "properties": {
                "query": text("Words to find in the name, title, URL or description"),
                "context": text("An element the extension may be used on, such as Patient"),
                "limit": limit, "offset": offset,
            }}}),
            json!({"name": "describe_profile", "title": "Describe a profile",
            "description": "What a profile or extension changes: its differential, element by element.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "required": ["profile"], "properties": {
                "profile": text("Canonical URL, URL|version or unique profile name"),
            }}}),
            json!({"name": "compare_profiles", "title": "Compare profile versions",
            "description": "Compare two versions of one loaded profile or extension. Classify effective changes, including inherited rules. Counts cover all changes.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type":"object", "required":["before","after"], "properties":{
                "before":text("Current canonical URL|version"),
                "after":text("Proposed canonical URL|version"),
                "limit":limit, "offset":offset,
            }}}),
            json!({"name": "validate_resource", "title": "Validate a resource",
            "description": "Validate a resource against FHIR, and a profile when one is given. Code bindings are not checked: that needs a terminology server.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "required": ["resource"], "properties": {
                "resource": {"type": "object", "description": "The FHIR resource"},
                "profile": text("Canonical URL, URL|version or unique profile name"),
            }}}),
            json!({"name": "validate_many", "title": "Validate a batch of resources",
            "description": "Validate up to 100 independent resources in order, optionally against one shared profile. Returns indexed results. Terminology bindings are not checked.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type":"object","required":["resources"],"properties":{
                "resources":{"type":"array","items":{"type":"object"},"minItems":1,"maxItems":MAX_BATCH},
                "profile":text("Canonical URL, URL|version or unique profile name"),
            }}}),
            json!({"name": "evaluate_fhirpath", "title": "Evaluate FHIRPath",
            "description": "Evaluate a FHIRPath expression, on a resource when one is given.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "required": ["expression"], "properties": {
                "expression": text("The FHIRPath expression"),
                "resource": {"type": "object", "description": "The FHIR resource"},
            }}}),
            json!({"name": "run_view", "title": "Run a view",
            "description": "Run a SQL on FHIR ViewDefinition over resources and return its rows.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "required": ["view", "resources"], "properties": {
                "view": {"type": "object", "description": "The ViewDefinition"},
                "resources": {"type": "array", "items": {"type": "object"},
                    "description": "The resources to run it over"},
            }}}),
        ];
        #[cfg(feature = "units")]
        let tools = tools.into_iter().chain(crate::units::tools()).collect();
        tools
    }

    /// Run a tool.
    pub async fn call(&self, name: &str, arguments: &Value) -> Result<Value, Error> {
        match name {
            #[cfg(feature = "units")]
            "inspect_unit" => crate::units::inspect(arguments),
            #[cfg(feature = "units")]
            "convert_quantity" => crate::units::convert(arguments),
            "list_packages" => Ok(json!({
                "fhir": self.version.as_str(), "packages": self.packages,
                "profiles": self.definitions.iter().filter(|d| d.is_profile()).count(),
                "extensions": self.definitions.iter().filter(|d| d.is_extension()).count(),
            })),
            "find_profiles" => self.find_profiles(arguments),
            "find_extensions" => self.find_extensions(arguments),
            "compare_profiles" => {
                let (offset, limit) = page(arguments)?;
                self.compare_profiles(
                    string(arguments, "before")?,
                    string(arguments, "after")?,
                    offset,
                    limit,
                )
            }
            "describe_profile" => self.describe_profile(arguments),
            "validate_many" => self.validate_many(arguments).await,
            "validate_resource" => self.validate_resource(arguments).await,
            "evaluate_fhirpath" => self.evaluate_fhirpath(arguments).await,
            "run_view" => self.run_view(arguments).await,
            other => Err(Error::UnknownTool(other.to_owned())),
        }
    }

    fn find_profiles(&self, arguments: &Value) -> Result<Value, Error> {
        let (offset, limit) = page(arguments)?;
        let query = arguments["query"].as_str().unwrap_or_default();
        let kind = arguments["type"].as_str();
        let found: Vec<&Definition> = self
            .definitions
            .iter()
            .filter(|definition| definition.is_profile() && definition.matches(query))
            .filter(|definition| kind.is_none_or(|kind| definition.kind() == kind))
            .collect();
        Ok(json!({
            "total": found.len(),
            "profiles": found.iter().skip(offset).take(limit).map(|d| summary(d)).collect::<Vec<_>>(),
        }))
    }

    fn find_extensions(&self, arguments: &Value) -> Result<Value, Error> {
        let (offset, limit) = page(arguments)?;
        let query = arguments["query"].as_str().unwrap_or_default();
        let context = arguments["context"].as_str();
        let found: Vec<&Definition> =
            self.definitions
                .iter()
                .filter(|definition| definition.is_extension() && definition.matches(query))
                .filter(|definition| {
                    context.is_none_or(|context| {
                        definition.contexts().iter().any(|used| {
                            *used == context || used.starts_with(&format!("{context}."))
                        })
                    })
                })
                .collect();
        let described = found.iter().skip(offset).take(limit).map(|definition| {
            let mut extension = summary(definition);
            extension["context"] = json!(definition.contexts());
            extension
        });
        Ok(json!({"total": found.len(), "extensions": described.collect::<Vec<_>>()}))
    }

    fn describe_profile(&self, arguments: &Value) -> Result<Value, Error> {
        let profile = string(arguments, "profile")?;
        let definition = self.definition(profile)?;
        let elements = definition.json["differential"]["element"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let mut described = summary(definition);
        described["description"] = definition.json["description"].clone();
        described["baseDefinition"] = definition.json["baseDefinition"].clone();
        described["elements"] = elements.iter().map(element).collect();
        Ok(described)
    }

    async fn validate_resource(&self, arguments: &Value) -> Result<Value, Error> {
        self.validate_one(&arguments["resource"], self.requested_profile(arguments)?)
            .await
    }

    fn requested_profile(&self, arguments: &Value) -> Result<Option<&Definition>, Error> {
        arguments
            .get("profile")
            .map(|_| self.definition(string(arguments, "profile")?))
            .transpose()
    }

    async fn validate_many(&self, arguments: &Value) -> Result<Value, Error> {
        let resources = arguments["resources"]
            .as_array()
            .filter(|rows| (1..=MAX_BATCH).contains(&rows.len()))
            .ok_or_else(|| {
                Error::InvalidArguments(format!("resources must contain 1 to {MAX_BATCH} items"))
            })?;
        let profile = self.requested_profile(arguments)?;
        let mut results = Vec::with_capacity(resources.len());
        let mut valid = 0usize;
        let mut failed = 0usize;
        for (index, resource) in resources.iter().enumerate() {
            let mut row = match self.validate_one(resource, profile).await {
                Ok(row) => {
                    valid += usize::from(row["valid"] == true);
                    row
                }
                Err(error) => {
                    failed += 1;
                    json!({"error":error.to_string()})
                }
            };
            row["index"] = index.into();
            results.push(row);
        }
        let mut output = json!({"total":results.len(),"valid":valid,"invalid":results.len()-valid-failed,"failed":failed});
        output["results"] = Value::Array(results);
        Ok(output)
    }

    async fn validate_one(
        &self,
        resource: &Value,
        profile: Option<&Definition>,
    ) -> Result<Value, Error> {
        let result = self.validate_definition(resource, profile).await?;
        serde_json::to_value(result).map_err(|error| Error::Failed(error.to_string()))
    }

    /// Validate one resource, optionally selecting an exact loaded profile.
    pub async fn validate(
        &self,
        resource: &Value,
        profile: Option<&str>,
    ) -> Result<octofhir_fhirschema::ValidationResult, Error> {
        self.validate_definition(resource, profile.map(|p| self.definition(p)).transpose()?)
            .await
    }

    async fn validate_definition(
        &self,
        resource: &Value,
        profile: Option<&Definition>,
    ) -> Result<octofhir_fhirschema::ValidationResult, Error> {
        let kind = resource["resourceType"]
            .as_str()
            .filter(|kind| !kind.trim().is_empty())
            .ok_or_else(|| Error::InvalidArguments("resource has no resourceType".into()))?;
        let mut schemas = vec![kind.to_owned()];
        if let Some(definition) = profile {
            schemas.push(self.catalog.validation_key(definition, kind)?);
        }
        let result = self.validator.validate(resource, schemas).await;
        if let Some(warning) = result.warnings.iter().find(|issue| {
            issue.error_type == octofhir_fhirschema::FhirSchemaErrorCode::UnknownSchema.to_string()
        }) {
            return Err(Error::Failed(
                warning
                    .message
                    .clone()
                    .unwrap_or_else(|| "profile compilation failed".into()),
            ));
        }
        Ok(result)
    }

    async fn evaluate_fhirpath(&self, arguments: &Value) -> Result<Value, Error> {
        let expression = string(arguments, "expression")?;
        let values = self.evaluate(expression, arguments.get("resource")).await?;
        Ok(json!({"result":values}))
    }

    /// Evaluate a FHIRPath expression with a resource or an empty collection.
    pub async fn evaluate(
        &self,
        expression: &str,
        resource: Option<&Value>,
    ) -> Result<Vec<Value>, Error> {
        let input = match resource {
            Some(resource) => {
                Collection::from_json_resource(resource.clone(), Some(self.model.clone()))
                    .await
                    .map_err(|error| Error::Failed(error.to_string()))?
            }
            None => Collection::empty(),
        };
        let context = EvaluationContext::new(input, self.model.clone(), None, None, None);
        let result = self
            .engine
            .evaluate(expression, &context)
            .await
            .map_err(|error| Error::Failed(error.to_string()))?;
        let values: Vec<Value> = result
            .value
            .iter()
            .map(|item| item.to_json_value())
            .collect();
        Ok(values)
    }

    async fn run_view(&self, arguments: &Value) -> Result<Value, Error> {
        let view = ViewDefinition::from_json(&arguments["view"])
            .map_err(|error| Error::InvalidArguments(error.to_string()))?;
        let resources = arguments["resources"]
            .as_array()
            .ok_or_else(|| Error::InvalidArguments("resources is required".into()))?;
        let result = octofhir_sof::execute(&view, resources)
            .await
            .map_err(|error| Error::Failed(error.to_string()))?;
        let names: Vec<&str> = result.columns.iter().map(|c| c.name.as_str()).collect();
        let rows: Vec<Value> = result
            .data
            .iter()
            .map(|row| {
                names
                    .iter()
                    .zip(row)
                    .map(|(name, value)| ((*name).to_owned(), value.clone()))
                    .collect()
            })
            .collect();
        Ok(json!({"columns": names, "rows": rows}))
    }
}
