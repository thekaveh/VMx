"""Compare the deployed documentation with the commit that last published it (#1873)."""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import urllib.error
import urllib.request

REPOSITORY = "thekaveh/VMx"
SITE_REVISION_URL = "https://thekaveh.github.io/VMx/revision.txt"
PUBLISHING_EVENTS = frozenset({"push", "workflow_dispatch"})
NOT_PUBLISHED = frozenset({"cancelled", "skipped"})


def expected_revision(runs: list[dict[str, object]]) -> str:
    """Return the head SHA of the newest run that tried to publish.

    `runs` is the `workflow_runs` list of the GitHub API, newest first, already
    limited to completed runs on main. A cancelled or skipped run never
    published; a failed run counts, so a failed deployment shows as drift.
    """
    for run in runs:
        if run.get("event") in PUBLISHING_EVENTS and run.get("conclusion") not in NOT_PUBLISHED:
            return str(run["head_sha"])
    raise ValueError("no completed publishing run on main")


def site_is_current(served_stamp: str, expected: str) -> bool:
    return served_stamp.strip() == expected


def _runs(workflow: str) -> list[dict[str, object]]:
    endpoint = (
        f"repos/{REPOSITORY}/actions/workflows/{workflow}/runs"
        "?branch=main&status=completed&per_page=20"
    )
    output = subprocess.run(
        ["gh", "api", endpoint], capture_output=True, text=True, timeout=60, check=True
    ).stdout
    return list(json.loads(output)["workflow_runs"])


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["expected", "site"])
    parser.add_argument("--workflow", default="docs.yml")
    args = parser.parse_args(argv)
    expected = expected_revision(_runs(args.workflow))
    if args.command == "expected":
        print(expected)
        return 0
    request = urllib.request.Request(SITE_REVISION_URL, headers={"Cache-Control": "no-cache"})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            served = response.read().decode("utf-8")
    except urllib.error.HTTPError as error:
        print(
            f"site serves no revision.txt (HTTP {error.code}), expected {expected}",
            file=sys.stderr,
        )
        return 1
    except OSError as error:  # URLError, or a timeout while the body is read
        print(f"cannot read {SITE_REVISION_URL}: {error}", file=sys.stderr)
        return 1
    if site_is_current(served, expected):
        print(f"site is current at {expected}")
        return 0
    print(f"site serves {served.strip()!r}, expected {expected}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
