# Changelog

## Unreleased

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
