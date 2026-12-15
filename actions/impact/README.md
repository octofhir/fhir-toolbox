# OctoFHIR dataset impact

Use this composite action on Linux or macOS to find resources that pass validation
under the old guide and fail under the new one. It runs `octofhir --offline impact`
using the executable already on `PATH`. Use the [setup action](../../action.yml)
in a separate step if needed. A fully offline runner needs the CLI, the action
source, both guides and their dependencies available locally.

## Example

This step assumes a trusted checkout of this repository and an installed CLI
with `impact` support. The sample paths refer to synthetic data in the workspace.

```yaml
- name: Check the guide upgrade
  id: impact
  uses: ./actions/impact
  with:
    from: ./guides/old
    to: ./guides/new
    input: ./fixtures/patients.ndjson
    ig-profile: https://example.org/StructureDefinition/demo
    format: json

- name: Check for a local report even if validation failed
  if: always() && steps.impact.outputs.report-path != ''
  shell: bash
  env:
    REPORT: ${{ steps.impact.outputs.report-path }}
  run: test -s "$REPORT"
```

In another repository, use `octofhir/fhir-toolbox/actions/impact@<commit-sha>`
with a reviewed revision containing this action. Use trusted workflows and
synthetic fixtures for pull requests. Keep sensitive values out of input names,
paths and arguments because the runner can log step metadata.

## Inputs

| Input | Meaning |
| --- | --- |
| `from`, `to` | Required. Guide directories or exact `name@version` packages already installed on the runner. |
| `input` | Required. Local JSON resource, Bundle, NDJSON file or directory. Standard input is unavailable. |
| `ig-profile` | Optional unversioned canonical URL to apply on both sides. Omit it to use the CLI's profile selection. |
| `format` | `json` by default. Use `html` for a standalone interactive report with a CLI that supports HTML. |

## Results

The action preserves the CLI exit status in the step and in the `exit-code` output.

| Code | Meaning |
| --- | --- |
| 0 | No newly invalid or unresolved resources. Existing invalid resources can still be present. |
| 1 | At least one newly invalid resource and no unresolved resources. |
| 2 | At least one unresolved resource, an input or setup error, or a CLI error. Unresolved takes precedence over newly invalid. |

The `report-path` output points to a fresh private directory under
`RUNNER_TEMP` and is empty when the command produced no report. A failed
step can still produce a report. Check the status and report before consuming
the results. Reports remain local to the job. The action performs no uploads
and does not print CLI output or diagnostics. Treat the report as sensitive
because resource positions and guide metadata can identify records indirectly.

## Local smoke test

Run `python3 actions/impact/test.py cli/target/debug/octofhir` from the
repository root. The standard-library test executes the action's Bash block
against two synthetic local guides with an isolated home directory.
