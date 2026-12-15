# Check three synthetic patients against US Core

Start in this directory. The examples contain synthetic data only. Install the
guides before going offline and keep the package store available to both commands.

```sh
octofhir package install hl7.fhir.us.core@6.1.0
octofhir package install hl7.fhir.us.core@9.0.0
octofhir --offline diff hl7.fhir.us.core@6.1.0 hl7.fhir.us.core@9.0.0 \
  --ig-profile http://hl7.org/fhir/us/core/StructureDefinition/us-core-patient
octofhir --offline impact --from hl7.fhir.us.core@6.1.0 --to hl7.fhir.us.core@9.0.0 \
  --input patients.ndjson --format ndjson
```

If you have unpacked packages instead, use their directories and supply
the matching SDC bases. The following command uses a local FHIR cache.

```sh
store="$HOME/.fhir/packages"
octofhir --offline impact \
  --from "$store/hl7.fhir.us.core#6.1.0" --old-base "$store/hl7.fhir.uv.sdc#3.0.0" \
  --to "$store/hl7.fhir.us.core#9.0.0" --new-base "$store/hl7.fhir.uv.sdc#4.0.0" \
  --input patients.ndjson --format ndjson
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
