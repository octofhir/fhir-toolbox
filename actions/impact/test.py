# SPDX-License-Identifier: Apache-2.0
"""Exercise the composite step with a real, already built CLI and local synthetic data."""

import json
import os
import re
import subprocess
import sys
import tempfile
import textwrap
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROFILE = "https://example.org/StructureDefinition/demo"
PRIVATE = "synthetic-private-patient"
OLD = "old $(touch injected)"
NEW = "new guide"
DATA = "--dataset; echo unexpected.ndjson"


def step():
    # The action is one literal Bash block. Test that exact block with no YAML dependency.
    source = (HERE / "action.yml").read_text(encoding="utf-8")
    metadata, body = source.split("      run: |\n")
    assert "      shell: bash\n" in metadata
    assert "${{" not in body
    assert "eval " not in body
    assert "args=(--offline impact " in body
    bindings = dict(
        re.findall(
            r"^        (IMPACT_\w+): \$\{\{ inputs\.([\w-]+) \}\}$",
            metadata,
            flags=re.MULTILINE,
        )
    )
    assert set(bindings.values()) == {"from", "to", "input", "ig-profile", "format"}
    for key in ("exit-code", "report-path"):
        assert "value: ${{ steps.assess.outputs." + key + " }}" in metadata
    return textwrap.dedent(body), bindings


def guides(work):
    for name, version, required in ((OLD, "1.0.0", "name"), (NEW, "2.0.0", "gender")):
        folder = work / name
        folder.mkdir()
        manifest = {
            "name": "example.demo",
            "version": version,
            "fhirVersions": ["4.0.1"],
        }
        (folder / "package.json").write_text(json.dumps(manifest), encoding="utf-8")
        path = "Patient." + required
        profile = {
            "resourceType": "StructureDefinition",
            "id": "demo",
            "name": "Demo",
            "url": PROFILE,
            "version": version,
            "type": "Patient",
            "kind": "resource",
            "status": "active",
            "abstract": False,
            "derivation": "constraint",
            "baseDefinition": "http://hl7.org/fhir/StructureDefinition/Patient",
            "differential": {
                "element": [
                    {"id": "Patient", "path": "Patient"},
                    {"id": path, "path": path, "min": 1},
                ]
            },
        }
        (folder / "StructureDefinition-demo.json").write_text(
            json.dumps(profile), encoding="utf-8"
        )


def test(binary):
    script, bindings = step()
    assert binary.is_file() and binary.name == "octofhir", binary
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        work, temp, home = root / "workspace", root / "runner temp", root / "home"
        for directory in (work, temp, home):
            directory.mkdir()
        guides(work)
        output = root / "outputs"
        seen = set()

        def run(expected, *, report=True, runner_temp=temp, **changes):
            inputs = {
                "from": OLD,
                "to": NEW,
                "input": DATA,
                "ig-profile": PROFILE,
                "format": "json",
                **changes,
            }
            env = {
                "PATH": os.pathsep.join((str(binary.parent), "/usr/bin", "/bin")),
                "RUNNER_TEMP": str(runner_temp),
                "GITHUB_OUTPUT": str(output),
                "HOME": str(home),
                "USERPROFILE": str(home),
                **{env: inputs[key] for env, key in bindings.items()},
            }
            output.write_text("", encoding="utf-8")
            result = subprocess.run(
                ["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", script],
                check=False,
                cwd=work,
                env=env,
                capture_output=True,
                text=True,
                timeout=90,
            )
            logs = result.stdout + result.stderr
            assert PRIVATE not in logs and "unexpected" not in logs
            assert not (work / "injected").exists()
            assert result.returncode == expected, (result.returncode, logs)
            outputs = dict(
                line.split("=", 1) for line in output.read_text().splitlines()
            )
            assert outputs["exit-code"] == str(expected), outputs
            if not report:
                assert "report-path" not in outputs
                return
            path = Path(outputs["report-path"])
            assert path.is_absolute() and path.resolve().parent.parent == temp
            assert path.name == "impact." + inputs["format"] and path not in seen
            assert path.stat().st_mode & 0o077 == 0
            assert path.parent.stat().st_mode & 0o077 == 0
            seen.add(path)
            data = path.read_text(encoding="utf-8")
            assert PRIVATE not in data
            return json.loads(data) if inputs["format"] == "json" else data

        patient = {
            "resourceType": "Patient",
            "name": [{"family": PRIVATE}],
            "id": PRIVATE,
        }
        (work / DATA).write_text(json.dumps(patient), encoding="utf-8")
        assert run(1)["summary"]["newly_invalid"] == 1
        html = run(1, format="html")
        assert "<!doctype html>" in html.lower() and "newly_invalid" in html
        (work / DATA).write_text("invalid\n" + json.dumps(patient), encoding="utf-8")
        summary = run(2)["summary"]
        assert summary["unresolved"] == summary["newly_invalid"] == 1
        patient["gender"] = "female"
        patient["meta"] = {"profile": [PROFILE]}
        (work / DATA).write_text(json.dumps(patient), encoding="utf-8")
        assert run(0, **{"ig-profile": ""})["summary"]["unchanged_valid"] == 1
        assert (
            run(2, **{"ig-profile": "urn:unknown:$(touch injected)"})["summary"][
                "unresolved"
            ]
            == 1
        )
        run(2, report=False, format="../escape\ninjected=yes")
        run(2, report=False, **{"from": "absent\n::warning::" + PRIVATE})
        run(2, report=False, input="-")
        run(2, report=False, runner_temp="relative")
        run(2, report=False, runner_temp=str(temp) + "\nextra=output")
        (work / DATA).write_text('{"resourceType":"Patient"}', encoding="utf-8")
        assert run(0)["summary"]["unchanged_invalid"] == 1
        assert not (temp / "escape").exists()


if __name__ == "__main__":
    exe = (
        Path(sys.argv[1])
        if len(sys.argv) > 1
        else HERE.parents[1] / "cli/target/debug/octofhir"
    )
    test(exe.resolve())
    print("Offline impact action checks passed")
