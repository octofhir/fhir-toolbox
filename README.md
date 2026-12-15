<p align="center"><img src=".github/banner.png" alt="octo/toolbox — FHIR tools for agents, offline, on your packages" width="100%"></p>

<p align="center"><b>FHIR tools for agents, offline: find profiles and extensions, validate against an IG, evaluate FHIRPath, run views.</b></p>

<p align="center">
  <a href="https://github.com/octofhir/fhir-toolbox/actions/workflows/ci.yml"><img src="https://github.com/octofhir/fhir-toolbox/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://crates.io/crates/fhir-toolbox"><img src="https://img.shields.io/crates/v/fhir-toolbox.svg" alt="crates.io"></a>
  <a href="https://docs.rs/fhir-toolbox"><img src="https://docs.rs/fhir-toolbox/badge.svg" alt="docs.rs"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License: MIT OR Apache-2.0"></a>
</p>

## Command line

Install the [OctoFHIR CLI](cli/README.md) with Homebrew on macOS or Linux.
The native executable includes the validation, FHIRPath, FHIR Shorthand,
package, comparison and UCUM libraries. It can also connect to an existing server.

```sh
brew install octofhir/tap/octofhir
octofhir doctor
printf '%s\n' '{"resourceType":"Patient","active":true}' | octofhir --offline validate -
```

[Native downloads and checksums](https://github.com/octofhir/fhir-toolbox/releases/tag/cli-v0.1.0)
are available for Windows, macOS and Linux. See the [installation guide](cli/README.md)
for npx, Docker and GitHub Actions. Try the [US Core upgrade example](cli/examples/us-core/README.md)
to compare how two versions of an implementation guide validate synthetic patients.

The `fhir-toolbox` binary continues to speak MCP on stdio. Existing clients can keep their commands or switch to `octofhir mcp`.

## Toolbox for agents

An agent working with FHIR needs the definitions of the implementation guide in front of it, and a
way to check what it writes. `fhir-toolbox` gives it both over the Model Context Protocol, with no
server and no network once the packages are installed.

```sh
fhir-toolbox --package hl7.fhir.us.core@6.1.0
```

A package is `name@version`, installed from the FHIR package registry with its dependencies when it
is missing, or a folder. `--fhir` picks the core version: `r4` by default, `r4b`, `r5` or `r6`.

To use it from an MCP client, run it as a stdio server:

```json
{"mcpServers": {"fhir": {"command": "fhir-toolbox", "args": ["-p", "hl7.fhir.us.core@6.1.0"]}}}
```

## Tools

Version 0.2.3 provides eleven tools in the default build. Install the stdio
server with `cargo install --locked fhir-toolbox --version 0.2.3`. Existing MCP
clients can keep the same executable name and arguments. See the
[upgrade notes](CHANGELOG.md#020) for library and profile selection changes.

| Tool | What it does |
|---|---|
| `list_packages` | Active FHIR release, loaded packages and profile and extension counts |
| `find_profiles` | Profiles in the packages, by words and by the type they constrain |
| `find_extensions` | Extensions, by words and by where they may be used |
| `describe_profile` | The differential of a profile or extension, element by element |
| `compare_profiles` | Breaking changes, warnings and relaxations between versions, including inherited rules |
| `validate_many` | Check 1–100 independent resources in order, optionally against a shared profile |
| `validate_resource` | Validation against FHIR, and a profile when given |
| `evaluate_fhirpath` | A FHIRPath expression, on a resource when given |
| `run_view` | A SQL on FHIR ViewDefinition over resources, as rows |
| `inspect_unit` | UCUM syntax, dimension and compatibility with another unit |
| `convert_quantity` | Convert the measurement and comparator of a FHIR Quantity |

For example, call `validate_many` with the following arguments to check two resources offline.

```json
{"resources":[{"resourceType":"Patient"},{"resourceType":"Patient","activ":true}]}
```

Each entry in `results` carries a zero-based `index` and the same fields as a
single check. `valid` and `invalid` count completed checks. `failed` counts
rows that could not be checked, such as a missing resource type. These rows
include an `error`. A missing or ambiguous shared profile fails the entire call.
Use a Bundle for cross-entry references. The validator treats batch rows independently.

`validate_resource` does not check code bindings: that takes a terminology server, and the toolbox
stays offline.

## Pick a profile without guessing

Pass the `canonical` returned by `find_profiles`
to both `describe_profile` and `validate_resource`. The suffix is the version
of the StructureDefinition. A package can have a different version.

```json
{
  "profile": "http://example.org/StructureDefinition/named-patient|2",
  "resource": {"resourceType": "Patient", "name": [{"family": "Doe"}]}
}
```

The example assumes the named profile has been loaded. A unique short name
works too. Ambiguous references, an unknown requested version, a wrong resource
type or an unreadable profile or base produce a tool error. If the selected
profile applies but the resource fails its rules, the result is `valid: false`
with the issues. Omitting `profile` requests core validation.

## Check an IG upgrade

Load both packages with `-p ./v1 -p ./v2`. Check the inventory with
`list_packages` and use `find_profiles` to look up the two canonical references.
For example, call `compare_profiles` with these arguments.

```json
{
  "before": "http://example.org/StructureDefinition/named-patient|1",
  "after": "http://example.org/StructureDefinition/named-patient|2"
}
```

A change from optional to required produces a `min-increased` finding at
`Patient.name` with severity `breaking`. The two sides use their own base
chains. Both must have the same URL and constrained type. The results cover
the [rules supported by fhir-diff](https://github.com/octofhir/fhir-diff).
Use `validate_resource` to test a concrete example against both versions.

Profile and extension searches and comparisons take `limit` (default 20) and
`offset` (default 0). The total and severity counts always cover the full result.

### Assess local resources against two package graphs

Use `fhir_toolbox::impact::Impact::new(before, after).await?` with two
`fhir_diff::Loaded` values for the same core release. Provide each root
with its own bases. Reuse the pair across records and call
`pair.assess(&resource, Some(profile_url)).await` with an unversioned
canonical. Both sides select their own version of that URL. Without an
explicit URL the tool uses matching `meta.profile` declarations, or the
unique root profile for that resource type when none are declared.

Each assessment contains the two verdicts, issues and a status.
A missing or ambiguous profile or base gives `unresolved`. The other
outcomes are `newly_invalid`, `newly_valid`, `unchanged_valid` and
`unchanged_invalid`. These describe validation outcomes only. External
terminology bindings are outside this check. Treat issue messages as
sensitive because they can contain input values.

Hosts can opt into the read-only `assess_impact` MCP tool with
`Server::new(toolbox).with_impact(pair)`. The host selects both packages.
The client supplies one resource and an optional profile URL. No package
paths, URLs to fetch or remote validation services are accepted.

### Compare terminology and integration contracts

Precompute a `fhir_diff::semantic::Report` from two root catalogs and pass it to
`Server::with_contracts`. An MCP client can then call `compare_contracts` without
arguments. The report covers CodeSystem, ValueSet, SearchParameter and CapabilityStatement.
Starting with 0.1.1, the [CLI](cli/README.md) exposes this tool alongside `assess_impact` when both
`mcp --from` and `--to` are set. Paths and registry access stay under operator control.

## Work with units

The `units` feature adds two offline tools backed by
[octofhir-ucum](https://github.com/octofhir/ucum-rs). Call `inspect_unit` with
`{"code":"km/h","compareTo":"m/s"}` to check compatibility. For `convert_quantity`
pass a coded measurement and the desired UCUM code.

```json
{
  "quantity": {"value": 500, "system": "http://unitsofmeasure.org", "code": "mg"},
  "to": "g"
}
```

The result contains `quantity.value` of 0.5 and `quantity.code` of `g`.
Conversion uses the case-sensitive code and a numeric value. The returned
measurement includes the comparator when present. It omits any unrelated
metadata or extensions. An incorrect system or incompatible conversion is
a tool error.

## Choose a build

The default build includes the stdio server, registry access and unit tools.
For local packages only, build from this checkout with the features you need.

| Application | Features with defaults disabled | How to use it |
| --- | --- | --- |
| Rust service | None | Call `Toolbox::call` and pass package folders |
| Existing MCP host | `mcp` | Wrap the toolbox in `mcp::Server` and supply a transport |
| Offline stdio process | `cli,units` | Run `fhir-toolbox -p ./my-package` |
| Service that installs packages | `registry` | Pass a package name and version to the builder |

```sh
cargo install --locked --path . --no-default-features --features cli,units
fhir-toolbox --fhir r4 --package ./my-package
```

Without `registry`, a `name@version` request returns an error before any network
access. The local library build omits the registry client, SQLite, MCP and the
argument parser. It still uses a Tokio runtime for asynchronous work.

## As a library

Use `toolbox.validate(&resource, Some(profile_url)).await?` for a typed
validation result and `toolbox.evaluate(expression, Some(&resource)).await?`
for FHIRPath values. Both methods reuse the prepared engines and work
without MCP or the CLI.

[`Toolbox`](https://docs.rs/fhir-toolbox) depends on no transport, so a FHIR server can offer the same
tools next to its own. The following example uses registry installation.
For folder paths only, remove `features = ["registry"]` from the dependency.

```toml
[dependencies]
fhir-toolbox = { version = "0.2.3", default-features = false, features = ["registry"] }
octofhir-fhirschema = { version = "0.4", default-features = false }
serde_json = "1"
```

```rust,no_run
use fhir_toolbox::Toolbox;
use octofhir_fhirschema::FhirVersion;
use serde_json::json;

# async fn run() -> Result<(), fhir_toolbox::Error> {
let toolbox = Toolbox::builder(FhirVersion::R4)
    .package("hl7.fhir.us.core@6.1.0")
    .build()
    .await?;
let found = toolbox
    .call("find_profiles", &json!({"query": "blood pressure"}))
    .await?;
# Ok(())
# }
```

### Use packages held by the host

A service with an existing package store can pass a `fhir_diff::Loaded`
directly. Use `fhir-toolbox` 0.2.1 or later and `fhir-diff` 0.2 with default
features disabled on both. Include each package's non-core base definitions
in its dependencies. The toolbox consumes these values in memory without
writing package files or fetching missing dependencies.

```rust
use fhir_toolbox::Toolbox;
use octofhir_fhirschema::FhirVersion;

async fn from_store(loaded: fhir_diff::Loaded) -> Result<Toolbox, fhir_toolbox::Error> {
    Toolbox::builder(FhirVersion::R4)
        .loaded_package(loaded)
        .build()
        .await
}
```

You can mix `loaded_package` and `package` calls. The builder processes
each root followed by its dependencies in call order. The first copy of
each `name@version` wins. Other versions of the same package remain available.

## License

MIT or Apache-2.0, at your option.
