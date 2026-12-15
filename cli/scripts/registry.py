"""Exercise a public IG on an empty store, then reconstruct it from its lock."""

import json
import subprocess
import sys
import tempfile
from pathlib import Path

binary = Path(sys.argv[1]).resolve()
guide = "hl7.fhir.us.core@9.0.0"
profile = "http://hl7.org/fhir/us/core/StructureDefinition/us-core-patient"
fixtures = Path(__file__).resolve().parents[1] / "examples/us-core/patients.ndjson"


def invoke(root, *args, data=None, code=0):
    result = subprocess.run(
        [binary, *args],
        cwd=root,
        env={
            "HOME": str(root),
            "PATH": "",
            "FCM_PACKAGES_DIR": str(root / "packages"),
            "FCM_CACHE_DIR": str(root / "cache"),
        },
        input=data,
        text=True,
        capture_output=True,
        timeout=900,
        check=False,
    )
    if result.returncode != code:
        raise RuntimeError((args, result.returncode, result.stderr[:1000], result.stdout[:1200]))
    return result.stdout


def check(root, lock):
    invoke(root, "--offline", "package", "lock", "--check")
    invoke(root, "--offline", "package", "install", guide, "--frozen-lockfile")
    assert (root / "fcm.lock").read_bytes() == lock
    assert guide in invoke(root, "--offline", "package", "search", "us.core")
    assert guide in invoke(root, "--offline", "package", "resolve", profile)
    results = json.loads(invoke(
        root, "--offline", "validate", "-", "--ndjson", "--format", "json",
        "--ig-profile", profile, "--package", guide, data=fixtures.read_text(), code=1,
    ))
    assert results["summary"] == {"total": 3, "valid": 2, "invalid": 1, "failed": 0}
    assert [row["status"] for row in results["results"]] == ["valid", "valid", "invalid"]
    print(guide, results["summary"], flush=True)


with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp)
    invoke(directory, "package", "install", guide)
    invoke(directory, "--offline", "package", "lock")
    pinned = (directory / "fcm.lock").read_bytes()
    check(directory, pinned)

with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp)
    (directory / "fcm.lock").write_bytes(pinned)
    invoke(directory, "package", "install", guide, "--frozen-lockfile")
    check(directory, pinned)
