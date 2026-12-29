# Changelog

## 0.2.4

- Update the SQL on FHIR engine to octofhir-sof 0.4.0.

## 0.2.3

- Enable `mcp::Server::with_contracts` to serve a precomputed FHIR Diff 0.2.1 report.
  The optional `compare_contracts` tool accepts no arguments.
- Match each root profile by its canonical version within its own package graph.
  Treat failed constraint evaluation as unresolved and preserve invariant identifiers.
- Mask unknown property names in issue paths. The MCP assessment omits diagnostic messages
  that may contain resource values. Rust callers must still protect full assessment results.

## 0.2.2

- Expose `Toolbox::validate` and `Toolbox::evaluate` for direct Rust calls.
- Add `impact::Impact` to validate one resource against two isolated guides
  with the same core release, plus an opt-in `assess_impact` MCP tool.
- Require FHIRSchema 0.4.1 and FHIRPath 0.5.14.

## 0.2.1

- Add `Builder::loaded_package` for services that already hold FHIR packages
  and their dependencies. The builder takes ownership of `fhir_diff::Loaded`
  and moves the definitions into the toolbox. This works with defaults
  disabled and preserves package order and first-copy deduplication across
  in-memory and folder inputs.

## 0.2.0

### Migrating from 0.1

- The `fhir-toolbox` binary still serves MCP on stdio. Clients should refresh
  `tools/list` to discover the eleven tools in the default build.
- Update direct `octofhir-fhirschema` dependencies to 0.4 alongside Toolbox 0.2.
  `Toolbox::builder` takes that crate's `FhirVersion`. FHIRPath now uses 0.5.13
  and profile comparison uses fhir-diff 0.2.
- With defaults disabled, opt into `mcp` for the server adapter and `registry`
  for installation by package name. Embedded hosts supplying their own
  package folders can omit both features.
- When multiple profiles match, pass a versioned canonical from
  `find_profiles`. Handle tool errors separately from completed validations
  that report `valid: false`.

### Changes

- Validate up to 100 independent resources with `validate_many`. The ordered
  results distinguish invalid resources from rows that could not be checked.

- Inspect UCUM expressions and convert FHIR quantities with the optional
  `units` feature, enabled by default.
- Add `list_packages`, semantic `compare_profiles` and paging of search and
  comparison results.
- Select profiles by unique name, URL or exact `URL|version`. Find and describe
  results include a reusable canonical and the StructureDefinition version.
- Report missing, ambiguous and untranslatable profiles as tool errors. Enforce
  type and base chain checks for explicitly selected profiles.
- Include typed fixed values, patterns, bounds, slicing and constraints in
  element descriptions.
- Build the local library, MCP transport, CLI and registry support separately.

## [0.1.0] - 2026-11-07

First release: `find_profiles`, `find_extensions`, `describe_profile`, `validate_resource`,
`evaluate_fhirpath` and `run_view` on the packages given, as a library and as an MCP server on stdio.
