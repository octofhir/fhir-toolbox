// SPDX-License-Identifier: Apache-2.0
#![cfg(feature = "impact")]

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const PROFILE: &str = "https://example.org/StructureDefinition/PatientProfile";
const PRIVATE: &str = "secret-patient-999";

fn guides(root: &Path) {
    for (folder, version, required) in [("old", "1.0.0", "name"), ("new", "2.0.0", "gender")] {
        let dir = root.join(folder);
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            json!({
                "name":"example.impact","version":version,"fhirVersions":["4.0.1"]
            })
            .to_string(),
        )
        .unwrap();
        let path = format!("Patient.{required}");
        fs::write(dir.join("StructureDefinition-PatientProfile.json"),json!({
            "resourceType":"StructureDefinition","id":"PatientProfile",
            "name":"PatientProfile","url":PROFILE,"version":version,
            "status":"active","abstract":false,"type":"Patient","kind":"resource",
            "derivation":"constraint","baseDefinition":"http://hl7.org/fhir/StructureDefinition/Patient",
            "differential":{"element":[{"id":"Patient","path":"Patient"},{"id":path,"path":path,"min":1}]}
        }).to_string()).unwrap();
    }
}

fn run(root: &Path, args: &[&str], stdin: &str, expected: i32) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_octofhir"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args([
            "--offline",
            "impact",
            "--from",
            "old",
            "--to",
            "new",
            "--input",
        ])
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
        .write_all(stdin.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!stdout.contains(PRIVATE) && !stderr.contains(PRIVATE));
    assert_eq!(output.status.code(), Some(expected), "{stdout} {stderr}");
    stdout
}

fn regression() -> Value {
    json!({"resourceType":"Patient","id":PRIVATE,"name":[{"family":PRIVATE}]})
}

#[test]
fn directory_reports_all_transitions_and_bundle_positions_without_data() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    guides(root);
    let input = root.join("input");
    fs::create_dir_all(input.join("nested")).unwrap();
    let bundle = json!({"resourceType":"Bundle","type":"collection","entry":[
        {"fullUrl":format!("urn:uuid:{PRIVATE}"),"resource":regression()},
        {"resource":{"resourceType":"Patient","gender":"female"}}
    ]});
    fs::write(input.join(format!("a-{PRIVATE}.json")), bundle.to_string()).unwrap();
    fs::write(input.join("nested/rows.ndjson"),
        "\n{\"resourceType\":\"Patient\",\"name\":[{\"family\":\"Doe\"}],\"gender\":\"female\"}\n{\"resourceType\":\"Patient\"}\n").unwrap();
    fs::write(input.join("ignored.txt"), PRIVATE).unwrap();
    let text = run(
        root,
        &["input", "--ig-profile", PROFILE, "-f", "json"],
        "",
        1,
    );
    let result: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        result["summary"],
        json!({
            "total":4,"previously_valid":2,"newly_invalid":1,"newly_valid":1,
            "unchanged_valid":1,"unchanged_invalid":1,"unresolved":0
        }),
        "{text}"
    );
    let rows = &result["results"];
    assert_eq!(rows[0]["status"], "newly_invalid");
    assert_eq!(rows[0]["entry"], 1);
    assert_eq!(rows[0]["before"]["valid"], true);
    assert_eq!(rows[0]["after"]["valid"], false);
    let issue = &rows[0]["after"]["issues"][0];
    assert_eq!(issue["path"], json!(["Patient", "gender"]), "{text}");
    assert_eq!(issue["code"], "FS1011");
    assert!(issue.get("message").is_none());
    assert_eq!(rows[1]["status"], "newly_valid");
    assert_eq!(rows[2]["file"], 2);
    assert_eq!(rows[2]["line"], 2);
    assert_eq!(rows[3]["status"], "unchanged_invalid");
}

#[test]
fn malformed_ndjson_is_unresolved_and_does_not_hide_later_regressions() {
    let tmp = tempfile::tempdir().unwrap();
    guides(tmp.path());
    let input = format!(
        "{{invalid {PRIVATE}\n\n{}\n{{\"resourceType\":\"Bundle\",\"entry\":[{{}}]}}\n",
        regression()
    );
    let text = run(tmp.path(), &["-", "--ndjson", "-f", "ndjson"], &input, 2);
    let rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 4, "{text}");
    assert_eq!(rows[0]["error"], "json.syntax");
    assert_eq!(rows[1]["line"], 3);
    assert_eq!(rows[1]["status"], "newly_invalid");
    assert_eq!(rows[2]["entry"], 1);
    assert_eq!(rows[2]["status"], "unresolved");
    assert_eq!(rows[3]["summary"]["newly_invalid"], 1);
    assert_eq!(rows[3]["summary"]["unresolved"], 2);
}

#[test]
fn stdin_does_not_fail_for_an_existing_violation_or_print_sensitive_values() {
    let tmp = tempfile::tempdir().unwrap();
    guides(tmp.path());
    let patient = json!({"resourceType":"Patient","id":PRIVATE});
    let text = run(tmp.path(), &["-"], &patient.to_string(), 0);
    assert!(text.contains("unchanged_invalid"), "{text}");
    let text = run(
        tmp.path(),
        &["-", "-f", "json"],
        &json!({
            "resourceType":"Patient","meta":{"profile":[format!("https://example.org/{PRIVATE}")]}
        })
        .to_string(),
        2,
    );
    let result: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(result["summary"]["unresolved"], 1);
}

#[test]
fn inputs_are_compared_with_separate_pinned_bases() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    guides(root);
    for (side, version) in [("old", "1.0.0"), ("new", "2.0.0")] {
        let base = root.join(format!("{side}-base"));
        fs::create_dir(&base).unwrap();
        fs::write(
            base.join("package.json"),
            json!({
                "name":"example.base","version":version,"fhirVersions":["4.0.1"]
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            root.join(side).join("package.json"),
            json!({
                "name":"example.impact","version":version,"fhirVersions":["4.0.1"],
                "dependencies":{"example.base":version}
            })
            .to_string(),
        )
        .unwrap();
    }
    fs::write(root.join("resource.json"), regression().to_string()).unwrap();
    let output = run(
        root,
        &[
            "resource.json",
            "--old-base",
            "old-base",
            "--new-base",
            "new-base",
        ],
        "",
        1,
    );
    assert!(output.contains("Patient.gender"), "{output}");
    run(
        root,
        &[
            "resource.json",
            "--old-base",
            "new-base",
            "--new-base",
            "old-base",
        ],
        "",
        2,
    );
}

#[test]
fn local_html_preserves_exit_code_and_omits_patient_values() {
    let tmp = tempfile::tempdir().unwrap();
    guides(tmp.path());
    let report = run(
        tmp.path(),
        &["-", "--ig-profile", PROFILE, "-f", "html"],
        &regression().to_string(),
        1,
    );
    assert!(report.contains("data-kind=\"newly_invalid\""));
    assert!(report.contains("gender"));
    assert!(report.contains("default-src 'none'"));
}

#[test]
fn contract_gate_and_untrusted_definition_text() {
    let tmp = tempfile::tempdir().unwrap();
    guides(tmp.path());
    for (side, code) in [("old", "family"), ("new", "surname")] {
        fs::write(tmp.path().join(side).join("SearchParameter-family.json"),json!({
            "resourceType":"SearchParameter","url":"https://example.test/<script>bad()</script>",
            "type":"string","code":code,"base":["Patient"]
        }).to_string()).unwrap();
    }
    for format in ["json", "html"] {
        let output = Command::new(env!("CARGO_BIN_EXE_octofhir"))
            .current_dir(tmp.path())
            .args([
                "--offline",
                "diff",
                "old",
                "new",
                "--contracts",
                "--fail-on-breaking",
                "-f",
                format,
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let report = String::from_utf8(output.stdout).unwrap();
        if format == "html" {
            assert!(report.contains("&lt;script&gt;bad()"));
            assert!(!report.contains("<script>bad()"));
        } else {
            let result: Value = serde_json::from_str(&report).unwrap();
            assert_eq!(result["resources"][0]["changes"][0]["severity"], "breaking");
        }
    }
}

#[test]
fn unknown_property_names_are_private_even_when_they_look_like_element_names() {
    let tmp = tempfile::tempdir().unwrap();
    guides(tmp.path());
    for format in ["human", "json", "ndjson", "html"] {
        let report = run(
            tmp.path(),
            &["-", "--ig-profile", PROFILE, "-f", format],
            r#"{"resourceType":"Patient","MrSmith123":true,"MrSmith.name":"private"}"#,
            0,
        );
        assert!(!report.contains("MrSmith"), "{report}");
        assert!(report.contains("FS1001"));
    }
}

#[test]
fn invalid_encoding_is_local_to_one_record() {
    let tmp = tempfile::tempdir().unwrap();
    guides(tmp.path());
    let mut data = vec![0xff, b'\n'];
    data.extend(regression().to_string().bytes());
    fs::write(tmp.path().join("input.ndjson"), data).unwrap();
    let result: Value = serde_json::from_str(&run(
        tmp.path(),
        &["input.ndjson", "--ig-profile", PROFILE, "-f", "json"],
        "",
        2,
    ))
    .unwrap();
    assert_eq!(result["results"][0]["error"], "input.invalid_utf8");
    assert_eq!(result["results"][1]["status"], "newly_invalid");
}
