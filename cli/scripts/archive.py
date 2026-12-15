"""Pack a native CLI and run the archived binary in an empty working directory."""

import hashlib
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
target = sys.argv[1]
windows = target.endswith("windows-msvc")
assert bool(os.name == "nt") == windows
exe = "octofhir.exe" if windows else "octofhir"
out = root / "dist"
out.mkdir(exist_ok=True)
source = Path(sys.argv[2]).resolve()
files = [source, *(root / name for name in ("LICENSE", "NOTICE", "README.md"))]
assert source.name == exe
archive = out / (f"octofhir-{target}" + (".zip" if windows else ".tar.gz"))
with tempfile.TemporaryDirectory() as temp:
    directory = Path(temp)
    if windows:
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
            for file in files:
                bundle.write(file, file.name)
        with zipfile.ZipFile(archive) as bundle:
            bundle.extractall(directory)
    else:
        with tarfile.open(archive, "w:gz") as bundle:
            for file in files:
                bundle.add(file, file.name)
        with tarfile.open(archive) as bundle:
            for file in files:
                bundle.extract(file.name, directory, filter="data")
    binary = directory / exe
    assert (
        hashlib.sha256(binary.read_bytes()).digest()
        == hashlib.sha256(source.read_bytes()).digest()
    )
    env = {"HOME": temp, "PATH": temp}
    for key in ("SystemRoot", "WINDIR", "TEMP", "TMP"):
        if key in os.environ:
            env[key] = os.environ[key]

    def invoke(*args, data="", code=0):
        result = subprocess.run(
            [str(binary), "--offline", *args],
            input=data,
            text=True,
            capture_output=True,
            env=env,
            cwd=temp,
            timeout=45,
            check=False,
        )
        if result.returncode != code:
            raise RuntimeError((args, result.returncode, result.stderr, result.stdout))
        return result.stdout

    info = json.loads(invoke("doctor", "-f", "json"))
    assert info["arch"] == target.split("-")[0]
    assert {"validate", "path", "login", "mcp", "diff", "ucum", "package", "fsh", "impact"} <= set(
        info["commands"]
    )
    assert f'version = "{info["version"]}"' in (root / "Cargo.toml").read_text()
    patient = '{"resourceType":"Patient","id":"abc","active":true}'
    invoke("validate", "-", data=patient)
    invoke("validate", "-", data='{"resourceType":"Patient","active":"bad"}', code=1)
    assert "abc" in invoke("path", "Patient.id", "-", data=patient)
    invoke("ucum", "validate", "mg/dL")
    invoke("get", "Patient/1", code=2)
    core = directory / "core"
    core.mkdir()
    (core / "package.json").write_text(json.dumps({
        "name": "hl7.fhir.r4.core", "version": "4.0.1", "fhirVersions": ["4.0.1"]
    }))
    (directory / "fcm.toml").write_text("""
packages = []
[registry]
url = "http://127.0.0.1:1/"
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
""")
    env.update(USERPROFILE=temp, FCM_CACHE_DIR=str(directory / "cache"),
               FCM_PACKAGES_DIR=str(directory / "packages"), PATH="")
    sources = directory / "input/fsh"
    sources.mkdir(parents=True)
    (sources / "demo.fsh").write_text('CodeSystem: Colors\nId: colors\n* #red "Red"\n')
    (directory / "maki.yaml").write_text("""build:
  id: example.ig
  canonical: https://example.org/fhir
  name: ExampleIG
  status: draft
  version: 1.0.0
  fhirVersion: ['4.0.1']
""")
    invoke("fsh", "build", code=2)
    subprocess.run([str(binary), "package", "install", "hl7.fhir.r4.core@4.0.1"],
                   env=env, cwd=temp, timeout=45, check=True)
    assert json.loads(invoke("fsh", "build", "-f", "json"))["resources"] == 1
    output = directory / "fsh-generated/resources/CodeSystem-colors.json"
    assert json.loads(output.read_text())["concept"][0]["code"] == "red"
print(archive.name, hashlib.sha256(archive.read_bytes()).hexdigest())
