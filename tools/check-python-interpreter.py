#!/usr/bin/env python3
"""Assert this interpreter's identity, then run Python argv with that executable."""

import argparse
import os
import subprocess
import sys
import sysconfig
from pathlib import Path


def version_tag() -> str:
    """major.minor of this interpreter, plus "t" on a free-threaded build."""
    suffix = "t" if sysconfig.get_config_var("Py_GIL_DISABLED") == 1 else ""
    return f"{sys.version_info.major}.{sys.version_info.minor}{suffix}"


def normalized(path: str) -> str:
    """Normalize directory aliases without following the executable symlink itself."""
    directory, filename = os.path.split(os.path.abspath(path))
    return os.path.normcase(os.path.join(os.path.realpath(directory), filename))


# The identity step records its virtualenv and executable here (in GITHUB_ENV), so
# a later --venv guard in the same job checks the executable without repeating it.
CAPTURED_VENV = "VMX_PYTHON_VENV"
CAPTURED_EXECUTABLE = "VMX_PYTHON_EXECUTABLE"


def captured_executable(venv: str | None) -> str | None:
    """Return the executable captured for this virtualenv, if a capture recorded one."""
    captured_venv = os.environ.get(CAPTURED_VENV)
    if venv is None or not captured_venv:
        return None
    if os.path.normcase(os.path.realpath(venv)) != os.path.normcase(captured_venv):
        return None
    return os.environ.get(CAPTURED_EXECUTABLE)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--expected-version", default=os.environ.get("UV_PYTHON"))
    context = parser.add_mutually_exclusive_group(required=True)
    context.add_argument("--venv")
    context.add_argument("--tool-context", action="store_true")
    parser.add_argument("--expected-executable")
    parser.add_argument("--capture-output", action="store_true")
    parser.add_argument("python_args", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if args.expected_executable is None:
        args.expected_executable = captured_executable(args.venv)
    actual = version_tag()
    print(
        f"Python identity: requested={args.expected_version} actual={actual} "
        f"sys.executable={sys.executable} sys.prefix={sys.prefix}",
        file=sys.stderr,
        flush=True,
    )
    if args.expected_version != actual:
        parser.exit(1, "Python version mismatch\n")
    if args.venv:
        if os.path.normcase(os.path.realpath(sys.prefix)) != os.path.normcase(
            os.path.realpath(args.venv)
        ):
            parser.exit(1, "Python prefix mismatch\n")
        entries = (
            ["Scripts/python.exe"]
            if os.name == "nt"
            else ["bin/python", "bin/python3", f"bin/python{actual}"]
        )
        if normalized(sys.executable) not in {
            normalized(os.path.join(args.venv, entry)) for entry in entries
        }:
            parser.exit(1, "Python executable mismatch for virtualenv\n")
    if args.expected_executable is not None and normalized(sys.executable) != normalized(
        args.expected_executable
    ):
        parser.exit(1, "Python executable mismatch against initial assertion\n")
    if args.capture_output:
        if "\n" in sys.executable or "\r" in sys.executable:
            parser.exit(1, "Python executable cannot contain newlines in a step output\n")
        github_output = os.environ.get("GITHUB_OUTPUT")
        if github_output:
            with Path(github_output).open("a", encoding="utf-8") as output:
                output.write(f"executable={sys.executable}\n")
        else:
            # Outside GitHub Actions a maintainer can still run a step's exact command (#1471).
            print(
                "GITHUB_OUTPUT is not set; skipping the executable step output",
                file=sys.stderr,
                flush=True,
            )
        environment = os.environ.get("GITHUB_ENV")
        if args.venv and environment:
            venv = os.path.normcase(os.path.realpath(args.venv))
            if "\n" in venv or "\r" in venv:
                parser.exit(1, "Python virtualenv path cannot contain newlines in GITHUB_ENV\n")
            with Path(environment).open("a", encoding="utf-8") as env:
                env.write(f"{CAPTURED_VENV}={venv}\n{CAPTURED_EXECUTABLE}={sys.executable}\n")
    child_args = args.python_args
    if child_args and child_args[0] == "--":
        child_args = child_args[1:]
    if child_args:
        return subprocess.run([sys.executable, *child_args], check=False, timeout=1800).returncode
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
