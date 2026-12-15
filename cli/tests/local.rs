#![cfg(feature = "local")]

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use tempfile::tempdir;

fn run(args: &[&str], input: &str, code: i32) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_octofhir"))
        .arg("--offline")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn document(args: &[&str], input: &str, code: i32) -> Value {
    serde_json::from_str(&run(args, input, code)).unwrap()
}

const PATIENT: &str = r#"{"resourceType":"Patient","id":"p"}"#;
const INVALID: &str = r#"{"resourceType":"Patient","id":"bad_id"}"#;

#[test]
fn r5_resource_ids_and_element_ids_have_different_rules() {
    let ok = document(&["validate", "--fhir", "r5", "-f", "json"], PATIENT, 0);
    assert_eq!(
        ok["summary"],
        json!({"total":1,"valid":1,"invalid":0,"failed":0})
    );
    let bad = document(
        &["validate", "-", "--fhir", "r5", "--format", "json"],
        r#"{"resourceType":"Patient","name":[{"id":"n"}]}"#,
        1,
    );
    assert!(bad["results"][0]["diagnostics"].as_array().unwrap().iter().any(|issue| issue["constraint"]=="ele-1" && issue["expression"]=="Patient.name[0]"));
}

#[test]
fn malformed_ndjson_does_not_hide_later_results() {
    let input = format!("{INVALID}\r\n\n{{\n{PATIENT}\n");
    let output = run(&["validate", "--ndjson", "-f", "ndjson"], &input, 2);
    let rows: Vec<Value> = output
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["status"], "invalid");
    assert_eq!(rows[0]["diagnostics"][0]["code"], "FS1014");
    assert_eq!(rows[1]["diagnostics"][0]["code"], "json.syntax");
    assert_eq!(rows[1]["line"], 3);
    assert_eq!(rows[2]["status"], "valid");
    assert_eq!(rows[2]["line"], 4);
}

#[test]
fn source_checks_preserve_information_lost_by_plain_json_parsing() {
    for (input, code) in [
        (
            r#"{"resourceType":"Patient","id":"a","\u0069d":"b"}"#,
            "json.duplicate",
        ),
        (
            r#"{"resourceType":"Observation","valueQuantity":{"value":1.1234567890123456789}}"#,
            "json.decimal",
        ),
    ] {
        let report = document(&["validate", "--fhir", "r5", "-f", "json"], input, 1);
        assert_eq!(report["results"][0]["diagnostics"][0]["code"], code);
    }
}

#[test]
fn recursive_input_is_sorted_and_stream_extensions_are_detected() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::create_dir(dir.join("nested")).unwrap();
    fs::write(dir.join("nested/b.NDJSON"), format!("{INVALID}\n{PATIENT}")).unwrap();
    fs::write(dir.join("a.json"), PATIENT).unwrap();
    fs::write(dir.join("ignored.txt"), "bad").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir, dir.join("nested/loop")).unwrap();
    let report = document(&["validate", dir.to_str().unwrap(), "-f", "json"], "", 1);
    assert_eq!(
        report["summary"],
        json!({"total":3,"valid":2,"invalid":1,"failed":0})
    );
    assert!(
        report["results"][0]["source"]
            .as_str()
            .unwrap()
            .ends_with("a.json")
    );
    assert_eq!(report["results"][1]["line"], 1);
    assert_eq!(report["results"][2]["line"], 2);
}

#[test]
fn local_profile_changes_the_verdict() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("package.json"),
        json!({"name":"example.local","version":"1.0.0","fhirVersions":["4.0.1"]}).to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("StructureDefinition-Example.json"),
        json!({
            "resourceType":"StructureDefinition", "status":"active","name":"NamedPatient",
            "url":"https://example.org/StructureDefinition/NamedPatient",
            "type":"Patient", "kind":"resource", "derivation":"constraint","abstract":false,
            "baseDefinition":"http://hl7.org/fhir/StructureDefinition/Patient",
            "differential":{"element":[{"path":"Patient"},{"path":"Patient.name","min":1}]}
        })
        .to_string(),
    )
    .unwrap();
    let args = [
        "validate",
        "--package",
        dir.to_str().unwrap(),
        "--ig-profile",
        "NamedPatient",
        "-f",
        "json",
    ];
    assert_eq!(document(&args, PATIENT, 1)["summary"]["invalid"], 1);
    assert_eq!(
        document(
            &args,
            r#"{"resourceType":"Patient","name":[{"family":"Doe"}]}"#,
            0
        )["summary"]["valid"],
        1
    );
}

#[test]
fn fhirpath_handles_zero_or_many_results_and_reports_errors() {
    let output = document(
        &["path", "Patient.name.family", "-", "-f", "json"],
        r#"{"resourceType":"Patient","name":[{"family":"Doe"},{"family":"Smith"}]}"#,
        0,
    );
    assert_eq!(output["results"][0]["result"], json!(["Doe", "Smith"]));
    let empty = document(&["path", "name.family", "-", "-f", "json"], PATIENT, 0);
    assert_eq!(empty["results"][0]["result"], json!([]));
    let broken = document(&["path", "1 +", "-f", "json"], "", 2);
    assert_eq!(
        broken["results"][0]["diagnostics"][0]["code"],
        "fhirpath.execution"
    );
}

#[test]
fn machine_formats_produce_single_documents_for_multiple_rows() {
    let input = format!("{PATIENT}\n{INVALID}");
    let sarif = document(&["validate", "--ndjson", "-f", "sarif"], &input, 1);
    assert_eq!(sarif["version"], "2.1.0");
    let result = &sarif["runs"][0]["results"][0];
    assert_eq!(result["ruleId"], "FS1014");
    assert_eq!(
        result["locations"][0]["physicalLocation"]["region"]["startLine"],
        2
    );
    let outcome = document(
        &["validate", "--ndjson", "-f", "OperationOutcome"],
        &input,
        1,
    );
    assert_eq!(outcome["resourceType"], "OperationOutcome");
    assert_eq!(outcome["issue"][0]["expression"], json!(["Patient.id"]));
    let ok = document(&["validate", "-f", "operationoutcome"], PATIENT, 0);
    assert_eq!(ok["issue"][0]["severity"], "information");
}

#[test]
fn missing_and_empty_inputs_are_failures() {
    let dir = tempdir().unwrap();
    for path in [dir.path().to_path_buf(), dir.path().join("missing.json")] {
        let output = document(&["validate", path.to_str().unwrap(), "-f", "json"], "", 2);
        assert_eq!(output["summary"]["failed"], 1);
    }
    assert_eq!(
        document(&["validate", "--ndjson", "-f", "json"], "\n", 2)["results"][0]["diagnostics"][0]
            ["code"],
        "input.empty"
    );
    assert!(run(&["validate"], PATIENT, 0).contains("valid"));
}
