"""Install the single native executable for a GitHub Actions runner."""

import hashlib
import os
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request
import zipfile
from pathlib import Path


def fetch_release(url, path):
    with urllib.request.urlopen(url, timeout=120) as response, path.open("xb") as out:
        shutil.copyfileobj(response, out)


def install(version, expected, directory, fetch):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("Use an exact CLI release version")
    system = platform.system()
    suffix = {
        "Darwin": "apple-darwin",
        "Linux": "unknown-linux-gnu",
        "Windows": "pc-windows-msvc",
    }[system]
    cpu = {
        "x86_64": "x86_64",
        "amd64": "x86_64",
        "aarch64": "aarch64",
        "arm64": "aarch64",
    }[platform.machine().lower()]
    exe = "octofhir.exe" if system == "Windows" else "octofhir"
    name = f"octofhir-{cpu}-{suffix}" + (".zip" if system == "Windows" else ".tar.gz")
    url = f"https://github.com/octofhir/fhir-toolbox/releases/download/cli-v{version}/"
    manifest = directory / "SHA256SUMS"
    fetch(url + "SHA256SUMS", manifest)
    hashes = [
        row.split()[0]
        for row in manifest.read_text().splitlines()
        if len(row.split()) == 2 and row.split()[1] == name
    ]
    if len(hashes) != 1 or not re.fullmatch("[a-f0-9]{64}", hashes[0]):
        raise ValueError(f"Missing or ambiguous checksum for {name}")
    if expected and hashes[0] != expected.lower():
        raise ValueError("Pinned SHA-256 differs from the published checksum")
    archive = directory / name
    fetch(url + name, archive)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != hashes[0]:
        raise ValueError("Incorrect archive checksum")
    path = directory / exe
    with path.open("xb") as out:
        if system == "Windows":
            with zipfile.ZipFile(archive) as bundle, bundle.open(exe) as binary:
                shutil.copyfileobj(binary, out)
        else:
            with tarfile.open(archive) as bundle:
                member = bundle.getmember(exe)
                if not member.isfile():
                    raise ValueError("Expected a regular executable")
                with bundle.extractfile(member) as binary:
                    shutil.copyfileobj(binary, out)
    path.chmod(0o755)
    reported = subprocess.check_output([str(path), "--version"], text=True, timeout=30)
    if reported.strip() != f"octofhir {version}":
        raise ValueError("Unexpected CLI version")
    return path


if __name__ == "__main__":
    root = Path(tempfile.mkdtemp(prefix="octofhir-", dir=os.environ["RUNNER_TEMP"]))
    path = install(
        os.environ["OCTOFHIR_VERSION"],
        os.environ.get("OCTOFHIR_SHA256"),
        root,
        fetch_release,
    )
    with open(os.environ["GITHUB_PATH"], "a", encoding="utf-8") as stream:
        print(root, file=stream)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
        print(f"path={path}", file=stream)
