#!/usr/bin/env python3
"""Pack VMx + its Vue adapter and verify a fresh ESM/CJS SSR consumer."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def run(command: list[str], cwd: Path, cache: Path) -> str:
    env = {**os.environ, "npm_config_cache": str(cache)}
    return subprocess.run(
        command, cwd=cwd, check=True, text=True, capture_output=True, env=env, timeout=300
    ).stdout


def pack(package: Path, destination: Path) -> Path:
    payload = json.loads(
        run(
            [
                "npm",
                "pack",
                "--json",
                "--ignore-scripts",
                "--pack-destination",
                str(destination),
            ],
            package,
            destination / ".npm-cache",
        )
    )
    return destination / payload[0]["filename"]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--vue", default="3.5.47")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="vmx-vue-consumer-") as directory:
        work = Path(directory)
        core = pack(ROOT / "langs" / "typescript", work)
        adapter = pack(ROOT / "packages" / "vue", work)
        (work / "package.json").write_text(
            json.dumps({"private": True, "type": "module"}), encoding="utf-8"
        )
        run(
            [
                "npm",
                "install",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                str(core),
                str(adapter),
                f"vue@{args.vue}",
                "rxjs@7.8.2",
            ],
            work,
            work / ".npm-cache",
        )
        # One copy of each peer: a second vue would split reactivity.
        for peer in ("vue", "@thekaveh/vmx", "rxjs"):
            copies = run(["npm", "ls", peer, "--all", "--parseable"], work, work / ".npm-cache")
            if len(set(copies.splitlines())) != 1:
                print(f"FAIL: expected one installed copy of {peer}, found:\n{copies}")
                return 1
        source = """
import { createSSRApp, h } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { MessageHub } from '@thekaveh/vmx';
import { useVmProperty } from '@thekaveh/vmx-vue';
const vm = { hub: new MessageHub(), title: 'vmx-vue' };
const app = createSSRApp({
  setup() {
    const title = useVmProperty(vm, 'title');
    return () => h('span', null, title.value);
  },
});
if ((await renderToString(app)) !== '<span>vmx-vue</span>') process.exit(1);
vm.hub.dispose();
"""
        (work / "smoke.mjs").write_text(source, encoding="utf-8")
        run(["node", "smoke.mjs"], work, work / ".npm-cache")
        cjs = """
const adapter = require('@thekaveh/vmx-vue');
const valid = typeof adapter.useVmProperty === 'function'
  && typeof adapter.useVm === 'function';
if (!valid) process.exit(1);
"""
        (work / "smoke.cjs").write_text(cjs, encoding="utf-8")
        run(["node", "smoke.cjs"], work, work / ".npm-cache")
    print(f"OK: fresh Vue {args.vue} ESM/CJS consumer passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
