// SPDX-License-Identifier: Apache-2.0
#![cfg(feature = "packages")]

use octofhir_canonical_manager::{
    CanonicalManager, FcmConfig,
    store::{LockedPackage, Lockfile},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::{Command, Output},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const CANONICAL: &str = "http://example.org/ValueSet/test";
const FIRST: &str = "example.foo@1.0.0";
const SECOND: &str = "example.foo@2.0.0";

struct Fixture {
    dir: TempDir,
    registry: TcpListener,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let registry = TcpListener::bind("127.0.0.1:0").unwrap();
        registry.set_nonblocking(true).unwrap();
        let mut config = format!(
            r#"
packages = []
[registry]
url = "http://{}/"
fallbacks = []
timeout = 2
retry_attempts = 1
[storage]
cache_dir = "cache"
packages_dir = "packages"
"#,
            registry.local_addr().unwrap()
        );
        for major in [1, 2] {
            let folder = dir.path().join(format!("ig-{major}"));
            fs::create_dir(&folder).unwrap();
            config.push_str(&format!(
                r#"
[[local_packages]]
name = "example.foo"
version = "{major}.0.0"
path = "ig-{major}"
"#
            ));
            fs::write(
                folder.join("package.json"),
                json!({
                    "name":"example.foo", "version": format!("{major}.0.0"),
                    "fhirVersions":["4.0.1"], "dependencies":{}, "canonical":"http://example.org"
                })
                .to_string(),
            )
            .unwrap();
            fs::write(
                folder.join("ValueSet-test.json"),
                json!({
                    "resourceType":"ValueSet", "id":"test", "url": CANONICAL,
                    "version": format!("2026.{major}"), "status":"active"
                })
                .to_string(),
            )
            .unwrap();
        }
        fs::write(dir.path().join("fcm.toml"), config).unwrap();
        Self { dir, registry }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_octofhir"));
        let root = self.dir.path();
        command
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("FCM_CACHE_DIR", root.join("cache"))
            .env("FCM_PACKAGES_DIR", root.join("packages"))
            .env(
                "FCM_REGISTRY_URL",
                format!("http://{}/", self.registry.local_addr().unwrap()),
            )
            .env_remove("FCM_REGISTRY_TOKEN")
            .env("NO_PROXY", "127.0.0.1")
            .args(["--format", "json"]);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().arg("package").args(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn assert_no_requests(&self) {
        assert_eq!(
            self.registry.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

#[test]
fn installed_versions_resolve_by_business_version_without_network() {
    let f = Fixture::new();
    let miss = f.run(&["install", FIRST, "--offline"]);
    assert!(!miss.status.success());
    assert!(
        String::from_utf8_lossy(&miss.stderr)
            .contains("Missing installed package example.foo@1.0.0"),
        "{miss:?}"
    );
    assert!(!f.run(&["install", "../escape@1.0.0"]).status.success());
    f.ok(&["install", FIRST]);
    f.ok(&["install", SECOND]);
    f.ok(&["install", FIRST, "--offline"]);
    let all = f.ok(&["list"]);
    assert_eq!(all["packages"], json!([FIRST, SECOND]));
    assert_eq!(f.ok(&["search", "FOO", "--offline"]), all);
    assert_eq!(
        f.ok(&["search", "none", "--offline"])["packages"],
        json!([])
    );
    let pinned = f.ok(&["resolve", &format!("{CANONICAL}|2026.1"), "--offline"]);
    assert_eq!(pinned["package"], FIRST);
    assert_eq!(pinned["resource"]["version"], "2026.1");
    assert_eq!(
        f.ok(&[
            "resolve",
            &format!("{CANONICAL}|2026.2"),
            "--fhir-version",
            "4.0.1"
        ])["package"],
        SECOND
    );
    let missing = f.run(&["resolve", &format!("{CANONICAL}|missing")]);
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    f.assert_no_requests();
}

#[test]
fn frozen_install_and_lock_check_leave_lockfile_untouched() {
    let f = Fixture::new();
    let lock = f.dir.path().join("fcm.lock");
    assert!(!f.run(&["lock", "--check"]).status.success());
    assert!(!lock.exists());
    f.ok(&["install", FIRST]);
    f.ok(&["lock"]);
    let initial = fs::read(&lock).unwrap();
    f.ok(&["lock", "--check"]);
    f.ok(&["install", FIRST, "--offline", "--frozen-lockfile"]);
    assert!(
        !f.run(&["install", SECOND, "--frozen-lockfile"])
            .status
            .success()
    );
    assert_eq!(fs::read(&lock).unwrap(), initial);
    assert_eq!(f.ok(&["list"])["packages"], json!([FIRST]));
    f.ok(&["install", SECOND]);
    fs::write(&lock, &initial).unwrap();
    assert!(!f.run(&["lock", "--check"]).status.success());
    assert_eq!(fs::read(&lock).unwrap(), initial);
    f.assert_no_requests();
}

fn serve(f: &Fixture, responses: Vec<(String, Vec<u8>)>) -> thread::JoinHandle<()> {
    let listener = f.registry.try_clone().unwrap();
    thread::spawn(move || {
        for (path, body) in responses {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let request = lines.next().unwrap().unwrap();
            assert!(request.starts_with(&format!("GET {path} ")), "{request}");
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let mime = if path.ends_with(".tgz") {
                "application/gzip"
            } else {
                "application/json"
            };
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).unwrap();
            stream.write_all(&body).unwrap();
        }
    })
}

#[test]
fn explicit_search_queries_configured_registry() {
    let f = Fixture::new();
    let server = serve(
        &f,
        vec![(
            "/catalog?name=foo".into(),
            br#"[{"Name":"example.foo","Version":"1.0.0"}]"#.to_vec(),
        )],
    );
    let result = f.ok(&["search", "foo"]);
    server.join().unwrap();
    assert_eq!(result["source"], "registry");
    assert_eq!(result["packages"][0]["name"], "example.foo");
    f.assert_no_requests();
}

#[cfg(any(feature = "local", feature = "diff"))]
const PROFILE: &str = "https://example.org/StructureDefinition/NamedPatient";

#[cfg(any(feature = "local", feature = "diff"))]
fn installed_guides() -> Fixture {
    let f = Fixture::new();
    let root = f.dir.path();
    // Both installed packages define the same canonical AND business version.
    // Only the version pinned by the intermediate package requires a name.
    for major in [1, 2] {
        fs::write(
            root.join(format!("ig-{major}/StructureDefinition-NamedPatient.json")),
            json!({
                "resourceType":"StructureDefinition", "id":"NamedPatient",
                "status":"active","name":"NamedPatient", "url":PROFILE, "version":"2026.1",
                "type":"Patient", "kind":"resource", "derivation":"constraint","abstract":false,
                "baseDefinition":"http://hl7.org/fhir/StructureDefinition/Patient",
                "differential":{"element":[{"path":"Patient"},{"path":"Patient.name","min":if major == 1 {1} else {0}}]}
            }).to_string()
        ).unwrap();
    }
    let mut config = fs::OpenOptions::new()
        .append(true)
        .open(root.join("fcm.toml"))
        .unwrap();
    // The official examples archive also contains the core Patient definition.
    // It belongs in the lock but must not shadow the embedded core schema.
    let examples = root.join("examples");
    fs::create_dir(&examples).unwrap();
    writeln!(
        config,
        r#"
[[local_packages]]
name = "hl7.fhir.r4.examples"
version = "4.0.1"
path = "examples""#
    )
    .unwrap();
    fs::write(examples.join("package.json"),json!({"name":"hl7.fhir.r4.examples","version":"4.0.1","type":"fhir.examples","fhirVersions":["4.0.1"]}).to_string()).unwrap();
    fs::write(
        examples.join("StructureDefinition-Patient.json"),
        json!({
            "resourceType":"StructureDefinition","id":"Patient","type":"Patient","status":"active",
            "url":"http://hl7.org/fhir/StructureDefinition/Patient","version":"4.0.1",
            "kind":"resource","abstract":false,"derivation":"specialization"
        })
        .to_string(),
    )
    .unwrap();
    for (name, dep, pin) in [
        ("example.root", "example.middle", "1.0.0"),
        ("example.middle", "example.foo", "1.0.0"),
        ("example.previous", "example.foo", "2.0.0"),
    ] {
        writeln!(
            config,
            r#"
[[local_packages]]
name = "{name}"
version = "1.0.0"
path = "{name}""#
        )
        .unwrap();
        let folder = root.join(name);
        fs::create_dir(&folder).unwrap();
        fs::write(
            folder.join("package.json"),
            json!({
                "name":name,"version":"1.0.0","fhirVersions":["4.0.1"],
                "dependencies":{(dep):pin, "hl7.fhir.r4.examples":"4.0.1"}
            })
            .to_string(),
        )
        .unwrap();
        if name != "example.middle" {
            fs::write(folder.join("StructureDefinition-Child.json"),json!({
                "resourceType":"StructureDefinition","id":"Child","name":"Child","status":"active",
                "url":"https://example.org/StructureDefinition/Child","type":"Patient","kind":"resource",
                "abstract":false,"derivation":"constraint","baseDefinition":PROFILE,
                "differential":{"element":[{"id":"Patient","path":"Patient"}]}
            }).to_string()).unwrap();
        }
    }
    drop(config);
    f.ok(&["install", "example.previous@1.0.0"]);
    f.ok(&["install", "example.root@1.0.0"]);
    f
}

#[cfg(feature = "diff")]
#[test]
fn diff_uses_each_installed_roots_own_base_version() {
    let f = installed_guides();
    let output = f
        .command()
        .args([
            "diff",
            "example.previous@1.0.0",
            "example.root@1.0.0",
            "--offline",
            "--fail-on-breaking",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report.to_string().contains("Patient.name"), "{report}");
    f.assert_no_requests();
}

#[cfg(feature = "local")]
#[tokio::test]
async fn validate_follows_the_exact_transitive_package_pin_offline() {
    let f = installed_guides();
    let root = f.dir.path();
    fs::write(
        root.join("patient.json"),
        r#"{"resourceType":"Patient","id":"p"}"#,
    )
    .unwrap();
    for (spec, code) in [("example.root@1.0.0", 1), (SECOND, 0)] {
        let output = f
            .command()
            .args([
                "validate",
                "patient.json",
                "--offline",
                "--package",
                spec,
                "--ig-profile",
                &format!("{PROFILE}|2026.1"),
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{spec}: {output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["summary"]["invalid"], code);
    }
    // A stale local export cannot override the dependency graph in the store.
    let manifest = root.join("packages/example.middle-1.0.0/package/package.json");
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    if manifest.exists() {
        fs::remove_file(&manifest).unwrap();
    }
    fs::write(
        &manifest,
        json!({
            "name":"example.middle", "version":"1.0.0",
            "dependencies":{"example.foo":"3.0.0"}
        })
        .to_string(),
    )
    .unwrap();
    let check = f
        .command()
        .args([
            "validate",
            "patient.json",
            "--offline",
            "--package",
            "example.root@1.0.0",
            "--ig-profile",
            PROFILE,
        ])
        .output()
        .unwrap();
    assert_eq!(check.status.code(), Some(1), "{check:?}");
    // Delete the pinned version from the test store. The other version must
    // not silently take over even though it declares the same canonical.
    let mut config = FcmConfig::from_file(&root.join("fcm.toml")).await.unwrap();
    config.storage.cache_dir = root.join("cache");
    config.storage.packages_dir = root.join("packages");
    let manager = CanonicalManager::new(config).await.unwrap();
    manager
        .remove_package("example.foo", "1.0.0")
        .await
        .unwrap();
    drop(manager);
    let missing = f
        .command()
        .args([
            "validate",
            "patient.json",
            "--offline",
            "--package",
            "example.root@1.0.0",
        ])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("example.foo@1.0.0"),
        "{missing:?}"
    );
    f.assert_no_requests();
}

#[test]
fn frozen_install_never_downloads_a_missing_local_override() {
    let seed = Fixture::new();
    seed.ok(&["install", FIRST]);
    seed.ok(&["lock"]);
    let lock = fs::read(seed.dir.path().join("fcm.lock")).unwrap();
    let empty = Fixture::new();
    let root = empty.dir.path();
    fs::write(root.join("fcm.lock"), &lock).unwrap();
    let result = empty.run(&["install", FIRST, "--frozen-lockfile"]);
    assert!(!result.status.success(), "{result:?}");
    assert_eq!(empty.ok(&["list"])["packages"], json!([]));
    assert_eq!(fs::read(root.join("fcm.lock")).unwrap(), lock);
    empty.assert_no_requests();
}

#[tokio::test]
async fn missing_exact_dependency_rejects_install_and_lock_even_with_other_versions() {
    let f = Fixture::new();
    let root = f.dir.path();
    fs::write(
        root.join("ig-1/package.json"),
        json!({
            "name":"example.foo","version":"1.0.0","fhirVersions":["4.0.1"],
            "dependencies":{"example.foo":"2.0.0"}
        })
        .to_string(),
    )
    .unwrap();
    f.ok(&["install", FIRST]);
    f.ok(&["lock"]);
    let lock = fs::read(root.join("fcm.lock")).unwrap();
    for spec in [FIRST, SECOND] {
        f.ok(&["install", spec, "--frozen-lockfile"]);
    }

    // Remove just one version from this fixture's store. The materialized
    // package directory is no longer authoritative for graph verification.
    let mut config = FcmConfig::from_file(&root.join("fcm.toml")).await.unwrap();
    config.storage.cache_dir = root.join("cache");
    config.storage.packages_dir = root.join("packages");
    let manager = CanonicalManager::new(config).await.unwrap();
    manager
        .remove_package("example.foo", "2.0.0")
        .await
        .unwrap();
    drop(manager);
    assert_eq!(f.ok(&["list"])["packages"], json!([FIRST]));
    for args in [
        &["install", FIRST, "--offline"][..],
        &["install", FIRST, "--frozen-lockfile"],
        &["install", FIRST, "--offline", "--frozen-lockfile"],
        &["lock", "--check"],
        &["lock"],
    ] {
        let result = f.run(args);
        assert!(!result.status.success(), "{args:?}: {result:?}");
        assert_eq!(fs::read(root.join("fcm.lock")).unwrap(), lock);
    }
    f.assert_no_requests();
}

fn tarball(f: &Fixture, name: &str, dependencies: Value) -> Vec<u8> {
    let dir = f.dir.path().join(name);
    fs::create_dir_all(dir.join("package")).unwrap();
    fs::write(
        dir.join("package/package.json"),
        json!({
            "name":name, "version":"1.0.0", "fhirVersions":["4.0.1"], "dependencies":dependencies
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("package/ValueSet-test.json"),
        json!({
            "resourceType":"ValueSet","id":"test","status":"active",
            "url":format!("http://example.org/ValueSet/{name}")
        })
        .to_string(),
    )
    .unwrap();
    let output = Command::new("tar")
        .current_dir(dir)
        .args(["-czf", "-", "package"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    output.stdout
}

#[tokio::test]
async fn frozen_restore_fetches_only_locked_archives_and_offline_never_fetches() {
    let f = Fixture::new();
    let root = f.dir.path();
    let mut lock = Lockfile::empty();
    let mut responses = Vec::new();
    for (name, deps) in [
        ("example.base", json!({})),
        ("example.root", json!({"example.base":"1.0.0"})),
    ] {
        let archive = tarball(&f, name, deps.clone());
        let path = format!("/-/{}-1.0.0.tgz", name);
        lock.upsert(LockedPackage {
            name: name.into(),
            version: "1.0.0".into(),
            resolved: format!("http://{}{path}", f.registry.local_addr().unwrap()),
            integrity: Lockfile::compute_integrity(&archive),
            fhir_version: Some("4.0.1".into()),
            dependencies: deps
                .as_object()
                .unwrap()
                .keys()
                .map(|key| format!("{key}@1.0.0"))
                .collect(),
        });
        responses.push((path, archive));
    }
    lock.save(root).await.unwrap();
    let original = fs::read(root.join("fcm.lock")).unwrap();
    let spec = "example.root@1.0.0";
    for args in [
        &["install", spec, "--frozen-lockfile", "--offline"][..],
        &["install", "example.root@2.0.0", "--frozen-lockfile"],
        &["install", "example.base@1.0.0", "--frozen-lockfile"],
    ] {
        let output = f.run(args);
        assert!(!output.status.success(), "{args:?}: {output:?}");
    }
    f.assert_no_requests();
    assert_eq!(f.ok(&["list"])["packages"], json!([]));
    let server = serve(&f, responses);
    f.ok(&["install", spec, "--frozen-lockfile"]);
    server.join().unwrap();
    assert_eq!(
        f.ok(&["list"])["packages"],
        json!(["example.base@1.0.0", spec])
    );
    f.ok(&["lock", "--check"]);
    f.ok(&["install", spec, "--frozen-lockfile", "--offline"]);
    f.ok(&["install", spec, "--frozen-lockfile"]);
    assert_eq!(fs::read(root.join("fcm.lock")).unwrap(), original);
    f.assert_no_requests();
}
