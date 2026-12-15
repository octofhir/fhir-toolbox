"""Exercise the installed MCP stdio protocol with synthetic resources."""

import argparse
import json
import subprocess
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("binary", type=Path)
parser.add_argument("--units", action="store_true")
parser.add_argument("--unified", action="store_true")
args = parser.parse_args()


def send(process, method, params, request_id=None):
    message = {"jsonrpc": "2.0", "method": method, "params": params}
    if request_id is not None:
        message["id"] = request_id
    process.stdin.write(json.dumps(message) + "\n")
    process.stdin.flush()
    if request_id is None:
        return None
    reply = json.loads(process.stdout.readline())
    if reply.get("id") != request_id or "error" in reply:
        raise RuntimeError(reply)
    return reply["result"]


def check_server(process):
    hello = send(
        process,
        "initialize",
        {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "stdio-check", "version": "1"},
        },
        1,
    )
    if hello["serverInfo"]["name"] != "fhir-toolbox":
        raise RuntimeError(hello)
    send(process, "notifications/initialized", {})
    listing = send(process, "tools/list", {}, 2)
    names = {tool["name"] for tool in listing["tools"]}
    expected = {
        "list_packages",
        "find_profiles",
        "find_extensions",
        "describe_profile",
        "compare_profiles",
        "validate_many",
        "validate_resource",
        "evaluate_fhirpath",
        "run_view",
    }
    if args.units:
        expected.update(["inspect_unit", "convert_quantity"])
    if names != expected or len(listing["tools"]) != len(expected):
        raise RuntimeError(listing)

    batch = send(
        process,
        "tools/call",
        {
            "name": "validate_many",
            "arguments": {
                "resources": [
                    {"resourceType": "Patient"},
                    {"resourceType": "Patient", "activ": True},
                    {},
                ]
            },
        },
        3,
    )["structuredContent"]
    if [batch[k] for k in ("total", "valid", "invalid", "failed")] != [3, 1, 1, 1]:
        raise RuntimeError(batch)
    if [row["index"] for row in batch["results"]] != [0, 1, 2]:
        raise RuntimeError(batch)
    print(
        f"{hello['serverInfo']['name']} {hello['serverInfo']['version']}: {len(names)} tools, batch checked"
    )


with subprocess.Popen(
    [
        args.binary.resolve(),
        *(["--offline", "mcp"] if args.unified else []),
        "--fhir",
        "r4",
    ],
    text=True,
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
) as child:
    try:
        check_server(child)
        child.stdin.close()
        if child.wait(timeout=10):
            raise RuntimeError("MCP server did not exit cleanly")
    finally:
        if child.poll() is None:
            child.kill()
