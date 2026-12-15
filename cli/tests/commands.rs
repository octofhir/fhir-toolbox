use serde_json::{Value, json};
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_octofhir"))
        .args(args)
        .env("OCTOFHIR_URL", "this is deliberately invalid")
        .env("OCTOFHIR_PROFILE", "not-a-profile")
        .output()
        .unwrap()
}

fn json_result(args: &[&str]) -> Value {
    let output = run(args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn doctor_and_completions_work_offline() {
    let info = json_result(&["--offline", "doctor", "--format", "json"]);
    assert_eq!(info["offline"], true);
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    let names = info["commands"].as_array().unwrap();
    for (name, expected) in [
        ("impact", cfg!(feature = "impact")),
        ("fsh", cfg!(feature = "fsh")),
        ("login", cfg!(feature = "remote")),
        ("validate", cfg!(feature = "local")),
        ("ucum", cfg!(feature = "units")),
        ("diff", cfg!(feature = "diff")),
        ("mcp", cfg!(feature = "mcp")),
        ("package", cfg!(feature = "packages")),
    ] {
        assert_eq!(names.contains(&json!(name)), expected, "{name}");
    }
    for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
        let result = run(&["completions", shell]);
        assert!(result.status.success());
        assert!(String::from_utf8_lossy(&result.stdout).contains("octofhir"));
    }
    assert_eq!(run(&["--offline", "fsh", "build"]).status.code(), Some(2));
}

#[test]
#[cfg(feature = "units")]
fn quantity_codes_and_exit_status() {
    let ok = json_result(&["ucum", "validate", "mg/dL", "-f", "json"]);
    assert_eq!(ok["valid"], true);
    let bad = run(&["ucum", "validate", "!invalid!", "--format", "json"]);
    assert_eq!(bad.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<Value>(&bad.stdout).unwrap()["valid"],
        false
    );
    let gram = json_result(&["--format", "json", "ucum", "convert", "1000", "mg", "g"]);
    assert_eq!(gram["code"], "g");
    assert_eq!(gram["value"].as_f64(), Some(1.0));
    assert_eq!(
        run(&["ucum", "convert", "1", "g", "s"]).status.code(),
        Some(2)
    );
}

#[test]
#[cfg(feature = "diff")]
fn compare_local_profile_cardinalities() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old");
    let new = dir.path().join("new");
    for (path, version, min) in [(&old, "1.0.0", 0), (&new, "2.0.0", 1)] {
        fs::create_dir(path).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":"example.ig","version":version,"fhirVersions":["4.0.1"]}).to_string(),
        )
        .unwrap();
        fs::write(path.join("StructureDefinition-Example.json"),json!({
            "resourceType":"StructureDefinition","id":"Example","name":"Example","status":"active",
            "url":"https://example.org/StructureDefinition/Example","type":"Patient","kind":"resource",
            "abstract":false,"derivation":"constraint","baseDefinition":"http://hl7.org/fhir/StructureDefinition/Patient",
            "differential":{"element":[{"id":"Patient","path":"Patient"},{"id":"Patient.name","path":"Patient.name","min":min}]}
        }).to_string()).unwrap();
    }
    let args = [
        "--offline",
        "diff",
        old.to_str().unwrap(),
        new.to_str().unwrap(),
        "-f",
        "json",
    ];
    let result = json_result(&args);
    assert!(result.to_string().contains("Patient.name"), "{result}");
    let mut gate = args.to_vec();
    gate.push("--fail-on-breaking");
    assert_eq!(run(&gate).status.code(), Some(1));
}
