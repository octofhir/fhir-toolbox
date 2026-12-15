// SPDX-License-Identifier: Apache-2.0
// On Windows dirs::home_dir uses a known folder rather than the child HOME.
// Never run these disk tests against a developer's real credential directory.
#![cfg(all(feature = "remote", unix))]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

const PATIENT: &str = r#"{"resourceType":"Patient","id":"1"}"#;

struct Home(TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn credentials(&self) -> std::path::PathBuf {
        self.0.path().join(".octofhir/credentials.qa.json")
    }
    fn run(&self, args: &[&str], server: Option<&str>, input: &str, success: bool) -> String {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_octofhir"));
        cmd.env("HOME", self.0.path())
            .env("OCTOFHIR_PROFILE", "qa")
            .env_remove("OCTOFHIR_URL")
            .env("NO_PROXY", "*")
            .env("no_proxy", "*")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(url) = server {
            cmd.env("OCTOFHIR_URL", url);
        }
        let mut child = cmd.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        if !input.is_empty() {
            stdin.write_all(input.as_bytes()).unwrap();
        }
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(success, output.status.success(), "{args:?} {stderr}");
        for secret in [
            "SECRET",
            "private-diagnostic",
            "token-A",
            "YWxpY2U6U0VDUkVU",
        ] {
            assert!(
                !stderr.contains(secret) && !stdout.contains(secret),
                "disclosed sensitive output"
            );
        }
        if success { stdout } else { stderr }
    }
}

struct Mock {
    listener: TcpListener,
    url: String,
}

impl Mock {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/tenant", listener.local_addr().unwrap());
        Self { listener, url }
    }

    fn quiet(&self) {
        assert_eq!(
            self.listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    fn respond(&self, status: &str, body: &str) -> std::thread::JoinHandle<String> {
        let listener = self.listener.try_clone().unwrap();
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        std::thread::spawn(move || {
            let start = Instant::now();
            let stream: TcpStream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(10) =>
                    {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("missing request: {e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut request = String::new();
            let mut len = 0;
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                request.push_str(&line);
                if line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse().unwrap();
                }
            }
            let mut bytes = vec![0; len];
            reader.read_exact(&mut bytes).unwrap();
            request.push_str(std::str::from_utf8(&bytes).unwrap());
            reader.get_mut().write_all(reply.as_bytes()).unwrap();
            request
        })
    }
}

#[test]
fn profiles_and_credentials_are_bound_to_the_deployment() {
    let home = Home::new();
    let a = Mock::new();
    let b = Mock::new();
    home.run(&["config", "set", "server", &a.url], None, "", true);
    let cfg = home.0.path().join(".octofhir/config.toml");
    let mut existing = fs::read_to_string(&cfg).unwrap();
    existing.push_str("\n# preserve\n[other]\nfuture = true\n");
    fs::write(&cfg, existing).unwrap();
    home.run(
        &["-p", "qa", "config", "set", "format", "table"],
        None,
        "",
        true,
    );
    assert!(
        fs::read_to_string(cfg)
            .unwrap()
            .contains("# preserve\n[other]\nfuture = true")
    );
    assert!(
        home.run(&["config", "show"], None, "", true)
            .contains(&a.url)
    );
    home.run(
        &["login", "-u", "alice", "--password-stdin"],
        None,
        "SECRET\n",
        true,
    );
    assert_eq!(
        fs::metadata(home.credentials())
            .unwrap()
            .permissions()
            .mode()
            & 0o077,
        0
    );
    assert!(home.run(&["whoami"], None, "", true).contains("alice"));
    home.run(&["get", "Patient/1"], Some(&b.url), "", false);
    home.run(
        &["delete", "Patient/1", "-s", &format!("{}/other", a.url)],
        None,
        "",
        false,
    );
    home.run(&["get", "Patient/1/extra"], None, "", false);
    home.run(&["get", "Patient/.."], None, "", false);
    home.run(
        &["login", "-u", "alice", "--password", "SECRET"],
        Some(&b.url),
        "",
        false,
    );
    home.run(&["-p", "../qa", "logout"], None, "", false);
    home.run(&["-p", "other", "whoami"], None, "", false);
    home.run(&["--offline", "get", "Patient/1"], Some(&a.url), "", false);
    a.quiet();
    b.quiet();
    let request = a.respond("200 OK", PATIENT);
    let out = home.run(
        &[
            "-s",
            &format!("{}/", a.url),
            "get",
            "Patient/1",
            "--format",
            "json",
        ],
        Some(&b.url),
        "",
        true,
    );
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["id"], "1");
    assert!(request.join().unwrap().contains("Basic YWxpY2U6U0VDUkVU"));
    home.run(&["config", "set", "server", &b.url], None, "", true);
    home.run(&["get", "Patient/1"], None, "", false);
    b.quiet();
    let request = b.respond("200 OK", "OK");
    home.run(&["status"], None, "", true);
    let req = request.join().unwrap().to_ascii_lowercase();
    assert!(req.starts_with("get /tenant/healthz "));
    assert!(!req.contains("authorization:"));
    home.run(&["logout"], None, "", true);
    home.run(&["logout"], None, "", true);
    assert!(!home.credentials().exists());
    symlink(home.0.path().join("outside"), home.credentials()).unwrap();
    home.run(
        &["login", "-u", "alice", "--password", "SECRET"],
        None,
        "",
        false,
    );
    assert!(!home.0.path().join("outside").exists());
}

#[test]
fn oauth_grants_redaction_and_failed_replacement() {
    let home = Home::new();
    let a = Mock::new();
    let b = Mock::new();
    for (flow, args, grant) in [
        ("oauth", vec!["--client-secret-stdin"], "client_credentials"),
        (
            "o-auth",
            vec!["--username", "test@example.org", "--password-stdin"],
            "password",
        ),
    ] {
        let request = a.respond("200 OK", r#"{"access_token":"token-A"}"#);
        let mut login = vec!["login", "--auth-flow", flow, "--client-id", "app"];
        login.extend(["--scope", "openid user/Patient.rs"]);
        login.extend(args);
        home.run(&login, Some(&a.url), "SECRET&+\n", true);
        let req = request.join().unwrap();
        assert!(req.starts_with("POST /tenant/auth/token "));
        assert!(req.contains(&format!("grant_type={grant}")));
        assert!(req.contains("SECRET%26%2B"));
        assert!(req.contains("scope=openid+user%2FPatient.rs"));
        assert!(!req.to_lowercase().contains("authorization:"));
        assert!(home.run(&["whoami"], None, "", true).contains("Bearer"));
    }
    let original = fs::read(home.credentials()).unwrap();
    let request = a.respond(
        &format!("307 Temporary Redirect\r\nLocation: {}/capture", b.url),
        "private-diagnostic",
    );
    home.run(
        &[
            "login",
            "--auth-flow",
            "oauth",
            "--client-id",
            "app",
            "--client-secret-stdin",
        ],
        None,
        "SECRET\n",
        false,
    );
    request.join().unwrap();
    b.quiet();
    assert_eq!(fs::read(home.credentials()).unwrap(), original);
    let request = a.respond(
        "403 Forbidden",
        r#"{"resourceType":"OperationOutcome","issue":[{"diagnostics":"private-diagnostic"}]}"#,
    );
    assert!(
        home.run(&["delete", "Patient/1"], None, "", false)
            .contains("OperationOutcome")
    );
    assert!(request.join().unwrap().contains("Bearer token-A"));
    let request = a.respond(
        &format!("308 Permanent Redirect\r\nLocation: {}/capture", b.url),
        "",
    );
    home.run(&["create", "Patient"], None, PATIENT, false);
    request.join().unwrap();
    b.quiet();
}

#[test]
fn fhir_http_contract_and_output() {
    let home = Home::new();
    let a = Mock::new();
    let file = home.0.path().join("input.json");
    fs::write(&file, PATIENT).unwrap();
    for (args, route) in [
        (vec!["create", "Patient"], "POST /tenant/fhir/Patient"),
        (
            vec!["update", "Patient/1", "--file", file.to_str().unwrap()],
            "PUT /tenant/fhir/Patient/1",
        ),
        (vec!["delete", "Patient/1"], "DELETE /tenant/fhir/Patient/1"),
        (
            vec!["history", "Patient/1"],
            "GET /tenant/fhir/Patient/1/_history",
        ),
        (
            vec!["search", "Patient", "name=a+b", "name=x=y", "--count", "2"],
            "GET /tenant/fhir/Patient?name=a%2Bb&name=x%3Dy&_count=2",
        ),
        (vec!["metadata", "-f", "table"], "GET /tenant/fhir/metadata"),
    ] {
        let request = if args[0] == "delete" {
            a.respond("204 No Content", "")
        } else {
            a.respond("200 OK", PATIENT)
        };
        let stdin = if args[0] == "create" { PATIENT } else { "" };
        let out = home.run(&args, Some(&a.url), stdin, true);
        let req = request.join().unwrap();
        assert!(req.starts_with(&format!("{route} HTTP/1.1")), "{req}");
        assert!(req.to_lowercase().contains("accept: application/fhir+json"));
        if matches!(args[0], "create" | "update") {
            assert!(
                req.to_lowercase()
                    .contains("content-type: application/fhir+json")
            );
            assert_eq!(
                serde_json::from_str::<Value>(req.split_once("\r\n\r\n").unwrap().1).unwrap(),
                json!({"resourceType":"Patient","id":"1"})
            );
            assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["id"], "1");
        }
    }
    home.run(
        &["search", "Patient", "_count=1", "--count", "2"],
        Some(&a.url),
        "",
        false,
    );
    a.quiet();
    let request = a.respond("200 OK", PATIENT);
    let out = home.run(
        &["get", "Patient/1", "--format", "yaml"],
        Some(&a.url),
        "",
        true,
    );
    assert_eq!(serde_yaml_ng::from_str::<Value>(&out).unwrap()["id"], "1");
    request.join().unwrap();
    let request = a.respond("503 Unavailable", "private-diagnostic");
    home.run(&["status"], Some(&a.url), "", false);
    request.join().unwrap();
}

#[test]
fn saved_format_can_be_overridden_and_repaired() {
    let home = Home::new();
    let mock = Mock::new();
    let folder = home.0.path().join(".octofhir");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("config.toml");
    for invalid in ["42", r#""unsupported""#] {
        fs::write(
            &file,
            format!("[qa]\nserver = {:?}\nformat = {invalid} # note\n", mock.url),
        )
        .unwrap();
        home.run(
            &["login", "-u", "alice", "--password-stdin"],
            None,
            "SECRET\n",
            true,
        );
        home.run(&["logout"], None, "", true);
        home.run(&["get", "Patient/1"], None, "", false);
        mock.quiet();
        let request = mock.respond("200 OK", PATIENT);
        let out = home.run(&["get", "Patient/1", "-f", "json"], None, "", true);
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["id"], "1");
        request.join().unwrap();
        home.run(&["config", "set", "format", "table"], None, "", true);
        assert!(fs::read_to_string(&file).unwrap().contains("# note"));
        let request = mock.respond("200 OK", PATIENT);
        let out = home.run(&["get", "Patient/1"], None, "", true);
        assert!(out.starts_with("Resource: Patient/1"));
        request.join().unwrap();
    }
}
