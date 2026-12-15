# Check three synthetic patients against US Core

Start in this directory. The examples contain synthetic data only. Install the
guides before going offline and keep the package store available to both commands.

```sh
fixtures="$PWD/patients.ndjson"
work=$(mktemp -d)
cd "$work" || exit 1
export FCM_PACKAGES_DIR="$PWD/packages" FCM_CACHE_DIR="$PWD/cache"
octofhir package install hl7.fhir.us.core@9.0.0
octofhir package install hl7.fhir.us.core@6.1.0
octofhir --offline diff hl7.fhir.us.core@6.1.0 hl7.fhir.us.core@9.0.0 \
  --ig-profile http://hl7.org/fhir/us/core/StructureDefinition/us-core-patient
octofhir --offline impact --from hl7.fhir.us.core@6.1.0 --to hl7.fhir.us.core@9.0.0 \
  --input "$fixtures" --format ndjson
```

If you have unpacked packages instead, use their directories and supply
the matching SDC bases. Start this alternative in the example directory with a populated local FHIR cache.

```sh
fixtures="$PWD/patients.ndjson"
store="$HOME/.fhir/packages"
octofhir --offline impact \
  --from "$store/hl7.fhir.us.core#6.1.0" --old-base "$store/hl7.fhir.uv.sdc#3.0.0" \
  --to "$store/hl7.fhir.us.core#9.0.0" --new-base "$store/hl7.fhir.uv.sdc#4.0.0" \
  --input "$fixtures" --format ndjson
```

The minimum cardinality of `Patient.gender` changes from 1 to 0. Only the first
record changes validation status under the local structural checks.

| Line | Result | Explanation |
|---|---|---|
| 1 | `newly_valid` | Gender is absent, while name and identifier are present. |
| 2 | `unchanged_valid` | All three elements are present. |
| 3 | `unchanged_invalid` | Both profiles still require name and identifier. |

The last record has fewer issues after the upgrade. A change in the number of
issues alone does not change the validity status. This example does not check
terminology servers or establish conformance of a deployment.

## Review the migration before changing production

Continue in the same shell and working directory. Use HTML for a local review or JSON for assertions in a pipeline. Keep the
reports outside any directory used as input. In an isolated package store,
record the dependency graph and keep the lockfile with the test fixtures.

```sh
octofhir --offline package lock
octofhir --offline package lock --check
old=hl7.fhir.us.core@6.1.0
new=hl7.fhir.us.core@9.0.0
octofhir --offline diff "$old" "$new" --format html > profiles.html
octofhir --offline diff "$old" "$new" --contracts --format html > contracts.html
octofhir --offline impact --from "$old" --to "$new" --input "$fixtures" \
  --format html > impact.html
```

1. **Profiles.** Search for `Patient.gender` in the profile report. A relaxed
   minimum explains why one synthetic patient can now pass. Review extension
   profile changes by canonical URL before transforming existing extensions.
   Inspect package notes for skipped versions and unavailable bases.
2. **Integration.** Filter the contracts report by `Media` and
   `searchParam[gender]`. The earlier server CapabilityStatement required the
   former and listed the latter as optional. Test any client relying on these
   capabilities against the proposed server. Inspect terminology changes
   separately, including the publication status of code systems.
3. **Data.** Search the impact report by location or diagnostic code. Investigate
   unresolved records first, fix newly invalid records, then replay the same
   dataset. Keep pre-existing failures visible. An unchanged verdict can still
   have a different set of issues.
4. **Decision.** Keep the original guide, its lockfile and source data available
   until the integration checks and dataset review are complete. Review
   terminology bindings with an approved provider when membership depends on
   filters, imports or externally defined concepts.
