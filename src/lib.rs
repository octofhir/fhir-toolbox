//! FHIR tools for agents, offline.
//!
//! A [`Toolbox`] holds the FHIR packages it was given. [`Toolbox::tools`] says what it can do, as
//! the tool definitions of the Model Context Protocol, and [`Toolbox::call`] does it.
//! Disable defaults for local packages only. Enable `mcp` to serve them over
//! a transport of your choice, or `registry` to install packages by name.

mod catalog;
mod compare;
mod error;
pub mod impact;
#[cfg(feature = "mcp")]
pub mod mcp;
mod packages;
mod tools;
#[cfg(feature = "units")]
mod units;

use std::sync::Arc;

use octofhir_fhirpath::{FhirPathEngine, evaluator::create_function_registry};
use octofhir_fhirschema::{
    FhirSchemaModelProvider, FhirValidator, FhirVersion, ModelFhirVersion, get_schemas,
};

pub use error::Error;
pub use packages::Definition;

/// The FHIR packages a toolbox holds, and what works on them.
pub struct Toolbox {
    version: FhirVersion,
    definitions: Vec<Definition>,
    packages: Vec<String>,
    engine: Arc<FhirPathEngine>,
    validator: FhirValidator,
    model: Arc<FhirSchemaModelProvider>,
    catalog: Arc<catalog::Catalog>,
}

/// What to load into a [`Toolbox`].
pub struct Builder {
    version: FhirVersion,
    packages: Vec<packages::Source>,
}

impl Toolbox {
    /// A toolbox for `version` holding only the core of that version.
    pub fn builder(version: FhirVersion) -> Builder {
        Builder {
            version,
            packages: Vec::new(),
        }
    }

    /// The packages loaded, as `name@version`.
    pub fn packages(&self) -> &[String] {
        &self.packages
    }
}

impl Builder {
    /// Load a package from a folder or, with `registry`, by `name@version`.
    pub fn package(mut self, spec: impl Into<String>) -> Self {
        self.packages.push(packages::Source::Spec(spec.into()));
        self
    }

    /// Add a package and its dependencies supplied by the host.
    ///
    /// The toolbox uses the provided definitions directly, without reading
    /// files or contacting a registry. Supply all non-core bases in `loaded`.
    /// Inputs are processed in builder order, each root before its dependencies.
    /// The first occurrence of a given `name@version` wins.
    pub fn loaded_package(mut self, loaded: fhir_diff::Loaded) -> Self {
        self.packages.push(packages::Source::Loaded(loaded));
        self
    }

    /// Read the packages and prepare the validator and the FHIRPath engine.
    pub async fn build(self) -> Result<Toolbox, Error> {
        let sources = self.packages;
        let (definitions, packages) = tokio::task::spawn_blocking(move || packages::load(sources))
            .await
            .map_err(|error| Error::Package(error.to_string()))??;

        let mut schemas = get_schemas(self.version).clone();
        let catalog = Arc::new(catalog::Catalog::build(&mut schemas, &definitions));
        let model = Arc::new(FhirSchemaModelProvider::new(
            schemas,
            model_version(self.version),
        ));
        let engine = Arc::new(
            FhirPathEngine::new(Arc::new(create_function_registry()), model.clone())
                .await
                .map_err(|error| Error::Engine(error.to_string()))?,
        );
        let validator = FhirValidator::new_with_fhirpath(catalog.clone(), engine.clone());
        Ok(Toolbox {
            version: self.version,
            definitions,
            packages,
            engine,
            validator,
            catalog,
            model,
        })
    }
}

fn model_version(version: FhirVersion) -> ModelFhirVersion {
    match version {
        FhirVersion::R4 => ModelFhirVersion::R4,
        FhirVersion::R4B => ModelFhirVersion::R4B,
        FhirVersion::R5 => ModelFhirVersion::R5,
        FhirVersion::R6 => ModelFhirVersion::R6,
    }
}
