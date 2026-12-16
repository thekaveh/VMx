#!/usr/bin/env python3
"""Verify the exact allowlisted contents of the TypeScript npm package."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ENTRIES = ("index", "notifications", "conformance", "testing", "devtools")
EXPECTED_PACKAGE_NAME = "@thekaveh/vmx"
FIXTURES = (
    "command-truthtable.json",
    "derived-properties.json",
    "lifecycle-transitions.json",
    "message-ordering.json",
)

REQUIRED_PATHS = {
    "LICENSE",
    "NOTICE",
    "README.md",
    "package.json",
    *(f"src/fixtures/{name}" for name in FIXTURES),
    *(
        f"dist/{entry}{suffix}"
        for entry in ENTRIES
        for suffix in (".js", ".js.map", ".cjs", ".cjs.map", ".d.ts", ".d.cts")
    ),
}

_ESM_CHUNK = re.compile(r"^dist/chunk-[A-Za-z0-9_-]+\.js(?:\.map)?$")
_CJS_CHUNK = re.compile(r"^dist/chunk-[A-Za-z0-9_-]+\.cjs(?:\.map)?$")
_DTS_CHUNK = re.compile(r"^dist/(?:relayCommand|formVM|messageHub)-[A-Za-z0-9_-]+\.d\.(?:ts|cts)$")


def _has_pair(paths: set[str], suffix: str, mate_suffix: str) -> bool:
    return any(
        path.endswith(suffix) and path[: -len(suffix)] + mate_suffix in paths for path in paths
    )


def validate_paths(paths: set[str]) -> list[str]:
    """Return deterministic allowlist errors for npm package paths."""
    errors = [f"missing required package file: {path}" for path in sorted(REQUIRED_PATHS - paths)]

    allowed = REQUIRED_PATHS | {
        path
        for path in paths
        if _ESM_CHUNK.fullmatch(path) or _CJS_CHUNK.fullmatch(path) or _DTS_CHUNK.fullmatch(path)
    }
    errors.extend(f"unexpected package file: {path}" for path in sorted(paths - allowed))

    esm = {path for path in paths if _ESM_CHUNK.fullmatch(path)}
    cjs = {path for path in paths if _CJS_CHUNK.fullmatch(path)}
    dts = {path for path in paths if _DTS_CHUNK.fullmatch(path)}
    if not _has_pair(esm, ".js", ".js.map"):
        errors.append("missing generated ESM chunk and source map")
    if not _has_pair(cjs, ".cjs", ".cjs.map"):
        errors.append("missing generated CommonJS chunk and source map")
    # tsup may choose different content hashes for the ESM and CJS declaration
    # graphs. Require both formats for every allowlisted stem, rather than
    # accepting arbitrary declarations.
    stems = ("relayCommand-", "formVM-", "messageHub-")
    if not all(
        any(path.startswith(f"dist/{stem}") and path.endswith(".d.ts") for path in dts)
        and any(path.startswith(f"dist/{stem}") and path.endswith(".d.cts") for path in dts)
        for stem in stems
    ):
        errors.append("missing generated declaration chunk pair")
    return errors


def validate_name(name: str) -> list[str]:
    """Require the publish target encoded in the packed npm metadata."""
    if name != EXPECTED_PACKAGE_NAME:
        return [f"package name {name!r} != expected {EXPECTED_PACKAGE_NAME!r}"]
    return []


def json_array(output: str) -> list[object]:
    """Return the trailing JSON array after any npm lifecycle output."""
    for index in range(len(output) - 1, -1, -1):
        if output[index] != "[":
            continue
        try:
            payload = json.loads(output[index:])
        except json.JSONDecodeError:
            continue
        if isinstance(payload, list):
            return payload
    raise ValueError("npm command did not emit a valid JSON array")


def package_contents(package_dir: Path) -> tuple[str, set[str]]:
    """Run npm's real dry-run pack and return its identity and file paths."""
    result = subprocess.run(
        ["npm", "pack", "--dry-run", "--json"],
        cwd=package_dir,
        check=True,
        capture_output=True,
        text=True,
        timeout=120,
    )
    payload = json_array(result.stdout)
    if not isinstance(payload, list) or len(payload) != 1:
        raise ValueError("npm pack JSON must contain exactly one package")
    package = payload[0]
    if not isinstance(package, dict) or not isinstance(package.get("files"), list):
        raise ValueError("npm pack JSON has no files array")
    name = package.get("name")
    if not isinstance(name, str):
        raise ValueError("npm pack JSON has no package name")
    paths = {
        item["path"]
        for item in package["files"]
        if isinstance(item, dict) and isinstance(item.get("path"), str)
    }
    if len(paths) != len(package["files"]):
        raise ValueError("npm pack files contain invalid or duplicate paths")
    return name, paths


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--package-dir",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "langs" / "typescript",
    )
    args = parser.parse_args(argv)

    try:
        name, paths = package_contents(args.package_dir.resolve())
        errors = validate_name(name) + validate_paths(paths)
    except (
        OSError,
        ValueError,
        json.JSONDecodeError,
        subprocess.CalledProcessError,
        subprocess.TimeoutExpired,
    ) as error:
        print(f"ERROR: unable to inspect npm package: {error}", file=sys.stderr)
        if isinstance(error, subprocess.CalledProcessError) and error.stderr:
            print(error.stderr.rstrip(), file=sys.stderr)
        return 2

    if errors:
        for message in errors:
            print(f"ERROR: {message}", file=sys.stderr)
        return 1

    print(f"OK: TypeScript npm package {name} contains {len(paths)} allowlisted files")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
