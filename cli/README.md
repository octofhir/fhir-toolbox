# OctoFHIR CLI

Run local FHIR checks, inspect packages, or connect to an existing FHIR deployment. The executable contains no server, database migrations or container runtime. File validation and FHIRPath run locally.

## Install

Download the archive for your CPU and operating system from the [CLI release](https://github.com/octofhir/fhir-toolbox/releases/tag/cli-v0.1.1). Verify its digest against `SHA256SUMS` before unpacking. On macOS use `shasum -a 256`, on Linux use `sha256sum`, and on Windows use `Get-FileHash -Algorithm SHA256`. Put the executable in a directory on your PATH. Native archives do not require Rust.

Check `command -v octofhir` or `Get-Command octofhir` first. If you built the earlier server client locally, keep it available for rollback until you have tested the new client. Both clients use the same executable name. Keep your existing `fhir-toolbox` installation for MCP clients or change their command to `octofhir` with `mcp` as the first argument.

On macOS and Linux, install the prebuilt executable from the [official Homebrew tap](https://github.com/octofhir/homebrew-tap).

```sh
brew install octofhir/tap/octofhir
octofhir doctor
brew update
brew upgrade octofhir/tap/octofhir
```

With Node.js 20 or later and a system tar utility, run the release package directly. The first invocation downloads the native executable for the host and checks its digest. Prepare the cache before disconnecting from the network.

```sh
npx --yes --package=https://github.com/octofhir/fhir-toolbox/releases/download/cli-v0.1.1/octofhir-cli-0.1.1.tgz octofhir doctor
```

## First local check

```sh
printf '%s\n' '{"resourceType":"Patient","id":"demo","name":[{"family":"Rivera"}]}' > patient.json
octofhir validate patient.json
octofhir path 'Patient.name.family' patient.json
octofhir --offline validate patient.json --format json
octofhir ucum validate 'mg/dL'
octofhir ucum convert 1000 mg g
octofhir completions zsh > _octofhir
```

Use `--fhir r4` (default), `r4b`, `r5` or `r6`. Pass a directory to process JSON, NDJSON and JSONL files recursively in path order. Use `-` for standard input. NDJSON skips blank lines and reports one-based line numbers. Validation returns 0 on success, 1 for invalid data and 2 for input or execution errors. Failed records take precedence over invalid records. The JSON envelope has `results` and `summary` with total, valid, invalid and failed counts. NDJSON emits records without the envelope. SARIF and OperationOutcome are aggregate reports. Diagnostics may include input values or filenames. Store reports with the same protections as the source data.

```sh
octofhir validate ./examples --format sarif > report.sarif
octofhir validate resources.ndjson --format ndjson
octofhir validate - --ndjson --format operationoutcome < resources.ndjson
octofhir path 'Patient.active' resources.ndjson --format json
```

## Packages and profiles

The package commands use Canonical Manager configuration and its local store. Online search and install contact the configured registry. In offline mode search checks the local store and install requires the requested version to be present. Pin versions, commit the lockfile and check it in CI. Supply a directory or an installed package to validation, diff and MCP. Repeat `--package` for local bases required by a profile.

```sh
octofhir package search us.core
octofhir package install hl7.fhir.us.core@9.0.0
octofhir package list
octofhir package resolve http://hl7.org/fhir/us/core/StructureDefinition/us-core-patient
octofhir package lock
octofhir package lock --check
octofhir package install hl7.fhir.us.core@9.0.0 --frozen-lockfile
octofhir validate patient.json --package hl7.fhir.us.core@9.0.0 \
  --ig-profile http://hl7.org/fhir/us/core/StructureDefinition/us-core-patient
octofhir package install hl7.fhir.us.core@6.1.0
octofhir diff hl7.fhir.us.core@6.1.0 hl7.fhir.us.core@9.0.0 --format markdown
octofhir mcp --package hl7.fhir.us.core@9.0.0
```

A frozen install checks the entire configured store against `fcm.lock`.
It can restore missing packages in the requested dependency graph using
only exact archive URLs under configured registries, SHA-512 integrity
values and pinned FHIR versions. It never follows redirects, consults live
registry metadata or rewrites the lock. Missing local overrides and missing
packages outside the requested graph fail before download. For verification
only, add `--offline`. Both lock commands reject incomplete graphs.
Retry a normal install to repair an interrupted download. Old locks created
with Canonical Manager 0.2.17 may contain guessed archive URLs. If those URLs
fail, reinstall in a clean store and review the regenerated lock.

Use `diff --fail-on-breaking` to return status 1 for potential breaking changes. A profile change alone does not establish that a particular resource fails validation. Inspect the report notes for unresolved bases. Profile diff supports text, Markdown, JSON, HTML and SARIF. MCP reserves stdout for protocol messages. Use the full `--package` flag with `octofhir mcp`. The legacy `fhir-toolbox -p` syntax stays available on the previous executable.

## Check the effect on local data

Try the [three synthetic US Core patients](examples/us-core/README.md). Use `diff` for potential changes to profiles. Use `impact` to validate each
resource twice with independently prepared guides. No resource is sent to
an HTTP server. Both roots must declare the same single FHIR release.

```sh
octofhir --offline impact --from hl7.fhir.us.core@6.1.0 --to hl7.fhir.us.core@9.0.0 \
  --input ./examples --format json > impact.json
octofhir --offline impact --from ./old --to ./new --input patients.ndjson \
  --old-base ./sdc3 --new-base ./sdc4 \
  --ig-profile http://hl7.org/fhir/us/core/StructureDefinition/us-core-patient
octofhir --offline mcp --from hl7.fhir.us.core@6.1.0 --to hl7.fhir.us.core@9.0.0
```

Use `--old-base` and `--new-base` with local folders for either `diff` or
`impact`. Repeat for additional bases. Each side uses only its own profiles.
For installed packages the CLI follows pinned profile dependencies.

Use `--ig-profile` with an unversioned canonical URL. Without it, the CLI
matches the URL portion of `meta.profile` against the two roots. If no
profile is declared it looks for one unambiguous profile of the resource
type. Missing or ambiguous matches are unresolved. Terminology binding
checks requiring a terminology provider are outside this assessment.

Input can be a file, a directory, or `-` for stdin with optional `--ndjson`.
Bundle entries are assessed independently. This checks neither the Bundle
envelope nor references across entries. JSON includes results and counts.
NDJSON ends with a summary. Reports use one-based file, line and entry
positions. Files are sorted by path. Keep reports outside the input tree.

| Result | Meaning |
|---|---|
| `newly_invalid` | Passed before and failed after |
| `newly_valid` | Failed before and passed after |
| `unchanged_valid` | Passed both |
| `unchanged_invalid` | Failed both, possibly for different reasons |
| `unresolved` | An input or profile could not be assessed |

The overlapping `previously_valid` count includes any known pass on the old
guide. Exit 2 takes precedence for unresolved records or execution errors,
then 1 for newly invalid resources, otherwise 0. When both guides are
supplied to MCP the `assess_impact` tool accepts a single resource and an
optional profile URL. The assessment suppresses free-form issue messages and masks
unknown JSON keys. Treat results as sensitive. Invalid UTF-8 in NDJSON is reported per
line. If an invariant cannot execute, the affected assessment is unresolved.

## Inspect a guide upgrade locally

```sh
old=hl7.fhir.us.core@6.1.0
new=hl7.fhir.us.core@9.0.0
octofhir --offline diff "$old" "$new" -f html > profiles.html
octofhir --offline diff "$old" "$new" --contracts -f html > contracts.html
octofhir --offline impact --from "$old" --to "$new" --input patients.ndjson -f html > impact.html
```

Open a report directly in a browser. Filter rows by category or search for an
element path, rule or issue code. The HTML embeds all styles and scripts and
requires no server. Use NDJSON for large datasets to avoid loading a full table
into a browser.

`diff --contracts` reads only CodeSystem, ValueSet, SearchParameter and
CapabilityStatement in the two root packages. It supports human, JSON and HTML
output and the same breaking-change gate. Review changes to filters and imports
with a pinned terminology provider. The CLI does not expand dynamic value sets.
With both guides configured, MCP also exposes this report as `compare_contracts`
with no arguments. Changes to a published capability statement describe an
advertised interface. Verify behavior on a staging server before switching clients.

## Compile FHIR Shorthand

Run from a project with a Maki configuration such as `maki.yaml` and FSH sources under `input/fsh`. The CLI includes the Maki compiler. Install the core package for your FHIR release and any project dependencies first. For R4 use the following commands.

```sh
octofhir package install hl7.fhir.r4.core@4.0.1
octofhir --offline fsh build
octofhir fsh build --snapshot --output generated --format json
```

The default output directory is `fsh-generated`. The compiler uses installed packages by default. Only `--install-dependencies` enables the compiler's automatic downloads. Keep conflicting versions in separate package stores for FSH compilation.

## GitHub Actions

```yaml
steps:
  - uses: actions/checkout@v4
  - uses: octofhir/fhir-toolbox@cli-v0.1.1
    with:
      version: '0.1.1'
  - run: octofhir --offline validate ./examples
  - uses: octofhir/fhir-toolbox/actions/impact@cli-v0.1.1
    with:
      from: ./guides/old
      to: ./guides/new
      input: ./examples
      format: html
```

To pin the archive independently, set the action's `sha256` input to the digest for your runner architecture. The setup step downloads the binary. Validation can then run offline.

## Containers

The [published Linux image](https://github.com/orgs/octofhir/packages/container/package/cli)
supports amd64 and arm64.

```sh
docker run --rm --network none -i ghcr.io/octofhir/cli:0.1.1 --offline validate - < patient.json
```

To build locally, start with the Linux release archives and `SHA256SUMS` in a directory called `artifacts`. From the repository root run the following commands.

```sh
docker build -f cli/Dockerfile -t octofhir-cli:local artifacts
docker run --rm --network none -i octofhir-cli:local --offline validate - < patient.json
```

The image runs as UID 10001. Mount only the directories the command needs.

## Connect to an existing server

HTTP commands use the deployment root. Resource operations append the FHIR path. A profile is selected by `--profile` / `-p` or `OCTOFHIR_PROFILE` (default `default`). The URL comes from `--server`, `OCTOFHIR_URL`, profile settings, then the saved login. Use a different profile for each deployment. The client checks the server identity before sending saved credentials. Use HTTPS outside the loopback interface. Use stdin for secrets. Credentials are stored locally as JSON, without encryption, under `~/.octofhir`. Restrict access to this directory and log out when finished.

```sh
octofhir -p qa config set server https://fhir.example.org
octofhir -p qa login --username demo --password-stdin
octofhir -p qa whoami
octofhir -p qa metadata --format table
octofhir -p qa search Patient _id=demo
octofhir -p qa get Patient/demo
octofhir -p qa logout
```

OAuth clients may request a space-separated list of scopes. Omit `--scope` for the deployment's default. The server determines which permissions to grant.

```sh
octofhir -p qa login --auth-flow oauth --client-id example --username demo \
  --password-stdin --scope 'user/Patient.rs'
```

The client also supports `status`, `create`, `update`, `delete` and `history`. Use `--help` on each command for parameters. `--offline` disables network commands. Validation does not use HTTP credentials or send resources to a remote validator.

## Development

Build from this directory with `cargo build --locked`. Run `cargo test --locked` and `cargo clippy --locked --all-targets --all-features -- -D warnings`. Select features with `--no-default-features --features local` to build local validation and FHIRPath without the HTTP client, registry, SQLite or MCP transport. The sibling Toolbox library has its own manifest and lockfile.

The CLI is licensed under Apache-2.0. The HTTP client adapts the original OctoFHIR server client, preserving its Apache-2.0 license and attribution. The existing Toolbox library retains its dual license.
