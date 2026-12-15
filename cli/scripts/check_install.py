"""Use the setup action's installer on an archive from the native runner."""

import hashlib
import shutil
import sys
import tempfile
from pathlib import Path

from install import install

archive = Path(sys.argv[1])
version = sys.argv[2]
checksum = hashlib.sha256(archive.read_bytes()).hexdigest()


def fetch(url, path):
    if url.endswith("/SHA256SUMS"):
        path.write_text(f"{checksum}  {archive.name}\n")
    else:
        assert url.endswith("/" + archive.name)
        shutil.copyfile(archive, path)


with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    try:
        install(version, "0" * 64, root, fetch)
    except ValueError as error:
        assert "Pinned SHA-256" in str(error)
    else:
        raise RuntimeError("Installer accepted an invalid checksum")
    result = install(version, checksum, root, fetch)
    assert result.is_file()
