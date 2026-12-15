use fhir_diff::{Definition, Loaded, Package};
use fhir_toolbox::impact::Impact;
use serde_json::json;

const URL: &str = "http://example.org/StructureDefinition/test";

fn guide(version: &str, min: u8) -> Loaded {
    Loaded {
        package: Package {
            name: "example.ig".into(),
            version: version.into(),
            fhir_versions: vec!["4.0.1".into()],
            definitions: vec![Definition {
                file: "StructureDefinition-test.json".into(),
                json: json!({
                    "resourceType":"StructureDefinition","kind":"resource","abstract":false,
                    "name":"ExamplePatient","url":URL,"version":"same-business-version",
                    "status":"active","type":"Patient","derivation":"constraint",
                    "baseDefinition":"http://hl7.org/fhir/StructureDefinition/Patient",
                    "differential":{"element":[{"id":"Patient","path":"Patient"},
                        {"id":"Patient.name","path":"Patient.name","min":min}]}
                }),
            }],
            ..Package::default()
        },
        dependencies: Vec::new(),
    }
}

#[tokio::test]
async fn isolated_versions_reuse_validators_and_preserve_both_verdicts() {
    let session = Impact::new(guide("1", 0), guide("2", 1)).await.unwrap();
    let patient = json!({"resourceType":"Patient","id":"hidden","active":true});
    for _ in 0..2 {
        let row = session.assess(&patient, None).await;
        assert_eq!(row["status"], "newly_invalid", "{row}");
        assert_eq!(row["before"]["valid"], true);
        assert_eq!(row["after"]["valid"], false);
        assert!(
            row["after"]["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["path"] == json!(["Patient", "name"])),
            "{row}"
        );
        assert!(!row.to_string().contains("hidden"));
    }
    let named = json!({"resourceType":"Patient","name":[{"family":"Example"}]});
    assert_eq!(
        session.assess(&named, Some(URL)).await["status"],
        "unchanged_valid"
    );
    let invalid = json!({"resourceType":"Patient","active":"bad"});
    assert_eq!(
        session.assess(&invalid, None).await["status"],
        "unchanged_invalid"
    );
    let reverse = Impact::new(guide("2", 1), guide("1", 0)).await.unwrap();
    assert_eq!(
        reverse.assess(&patient, None).await["status"],
        "newly_valid"
    );
}

#[tokio::test]
async fn unresolved_is_not_a_changed_verdict() {
    let mut second = guide("2", 1);
    second.package.definitions[0].json["baseDefinition"] = json!("https://example.org/missing");
    let session = Impact::new(guide("1", 0), second).await.unwrap();
    let patient = json!({"resourceType":"Patient","active":true});
    let row = session.assess(&patient, None).await;
    assert_eq!(row["status"], "unresolved");
    assert_eq!(row["before"]["valid"], true);
    assert!(row["after"]["valid"].is_null());
    let unknown =
        json!({"resourceType":"Patient","meta":{"profile":["https://example.org/unknown"]}});
    assert!(session.assess(&unknown, None).await["before"]["valid"].is_null());
    assert_eq!(
        session.assess(&patient, Some("ExamplePatient")).await["status"],
        "unresolved"
    );
    let mut r5 = guide("2", 1);
    r5.package.fhir_versions = vec!["5.0.0".into()];
    assert!(Impact::new(guide("1", 0), r5).await.is_err());
}

#[tokio::test]
async fn failed_execution_is_distinct_from_an_invariant_returning_false() {
    for (expression, expected) in [("false", "newly_invalid"), ("name.where(", "unresolved")] {
        let mut next = guide("2", 0);
        next.package.definitions[0].json["differential"]["element"][0]["constraint"] = json!([{
            "key":"invariant-1","severity":"error","expression":expression,"human":"Example constraint"
        }]);
        let impact = Impact::new(guide("1", 0), next).await.unwrap();
        let row = impact
            .assess(&json!({"resourceType":"Patient","active":true}), Some(URL))
            .await;
        assert_eq!(row["status"], expected, "{row}");
        assert_eq!(row["after"]["issues"][0]["constraint"], "invariant-1");
        if expected == "unresolved" {
            assert_eq!(row["after"]["reason"], "invariant.evaluation");
        }
    }
}

#[tokio::test]
async fn root_profile_version_is_explicit_and_duplicate_roots_are_unresolved() {
    let mut next = guide("2", 1);
    let mut base = guide("1", 0).package;
    base.name = "base".into();
    base.definitions[0].json["version"] = json!("earlier");
    next.dependencies.push(base.clone());
    let patient = json!({"resourceType":"Patient","active":true});
    let session = Impact::new(guide("1", 0), next.clone()).await.unwrap();
    let result = session.assess(&patient, None).await;
    assert_eq!(result["status"], "newly_invalid", "{result}");
    next.package.definitions.extend(base.definitions);
    let session = Impact::new(guide("1", 0), next).await.unwrap();
    assert_eq!(session.assess(&patient, None).await["status"], "unresolved");
}
