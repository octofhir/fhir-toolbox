// SPDX-License-Identifier: Apache-2.0
#![cfg(all(feature = "fsh", feature = "packages"))]

use std::{fs, process::Command};

#[test]
fn offline_fsh_build_uses_installed_core_and_exports_code_system() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let registry = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    registry.set_nonblocking(true).unwrap();
    let url = format!("http://{}/", registry.local_addr().unwrap());
    fs::create_dir_all(root.join("input/fsh")).unwrap();
    fs::write(
        root.join("input/fsh/test.fsh"),
        "CodeSystem: Colors\nId: colors\n* #red \"Red\"\n",
    )
    .unwrap();
    fs::write(
        root.join("maki.yaml"),
        r#"build:
  id: example.ig
  canonical: https://example.org/fhir
  name: ExampleIG
  status: draft
  version: 1.0.0
  fhirVersion: ['4.0.1']
"#,
    )
    .unwrap();
    fs::create_dir(root.join("core")).unwrap();
    fs::write(
        root.join("core/package.json"),
        r#"{"name":"hl7.fhir.r4.core","version":"4.0.1","fhirVersions":["4.0.1"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("fcm.toml"),
        format!(
            r#"packages = []
[registry]
url = "{url}"
fallbacks = []
timeout = 1
retry_attempts = 1
[storage]
cache_dir = "cache"
packages_dir = "packages"
[[local_packages]]
name = "hl7.fhir.r4.core"
version = "4.0.1"
path = "core"
"#
        ),
    )
    .unwrap();
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_octofhir"))
            .current_dir(root)
            .env("PATH", "")
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("FCM_CACHE_DIR", root.join("cache"))
            .env("FCM_PACKAGES_DIR", root.join("packages"))
            .env("FCM_REGISTRY_URL", &url)
            .env_remove("FCM_REGISTRY_TOKEN")
            .args(["-f", "json"])
            .args(args)
            .output()
            .unwrap()
    };
    let missing = call(&["--offline", "fsh", "build"]);
    assert_eq!(missing.status.code(), Some(2), "{missing:?}");
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("hl7.fhir.r4.core@4.0.1"),
        "{missing:?}"
    );
    let install = call(&["package", "install", "hl7.fhir.r4.core@4.0.1"]);
    assert!(install.status.success(), "{install:?}");
    let result = call(&["--offline", "fsh", "build"]);
    assert!(result.status.success(), "{result:?}");
    let summary: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(summary["resources"], 1);
    let file = root.join("fsh-generated/resources/CodeSystem-colors.json");
    let cs: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(cs["concept"][0]["code"], "red");
    assert_eq!(
        registry.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
