"""Emit a checksum manifest for exactly the supported native archives."""

import hashlib
import sys
from pathlib import Path

files = {
    f"octofhir-{cpu}-{platform}.tar.gz"
    for cpu in ("x86_64", "aarch64")
    for platform in ("apple-darwin", "unknown-linux-gnu")
} | {"octofhir-x86_64-pc-windows-msvc.zip"}
directory = Path(sys.argv[1])
if {p.name for p in directory.iterdir()} != files:
    raise SystemExit("Expected five native CLI archives")
with (directory / "SHA256SUMS").open("w", newline="\n") as output:
    for name in sorted(files):
        digest = hashlib.sha256((directory / name).read_bytes()).hexdigest()
        output.write(f"{digest}  {name}\n")
