"""TypeScript directory barrels agree with the root export list (#1889).

A barrel is ``langs/typescript/src/<directory>/index.ts``. Each barrel must be a
package entry point (``tsup.config.ts``) or be imported from the package source
or from its tests. A barrel must also name exactly the names that
``src/index.ts`` re-exports from that directory, so a name that appears in only
one of the two lists is reported.
"""

from __future__ import annotations

import posixpath
import re
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
TS_ROOT = REPO_ROOT / "langs" / "typescript"

# `export { a, type B } from "./x.js";` and `export type { C } from "./y.js";`
_NAMED_EXPORT = re.compile(r'export\s+(?:type\s+)?\{([^}]*)\}\s*from\s*"([^"]+)"')
# Module specifiers of `from "x"`, `import "x"` and `import("x")`.
_SPECIFIER = re.compile(r'\b(?:from|import)\s*\(?\s*"([^"]+)"')
_TSUP_ENTRY = re.compile(r'"(src/[^"]+)"')


def _statements(text: str) -> list[tuple[str, set[str]]]:
    """Return ``(module path, exported names)`` for each named re-export."""
    statements = []
    for items, path in _NAMED_EXPORT.findall(text):
        names = set()
        for item in items.split(","):
            name = re.sub(r"^\s*type\s+", "", item).strip()
            if name:
                names.add(name.split(" as ")[-1].strip())
        statements.append((path, names))
    return statements


def _imports_of(source: Path) -> set[str]:
    """Return the ``.ts`` paths of the relative modules that ``source`` imports."""
    targets = set()
    for specifier in _SPECIFIER.findall(source.read_text(encoding="utf-8")):
        if not specifier.startswith("."):
            continue
        target = posixpath.normpath(posixpath.join(source.parent.as_posix(), specifier))
        targets.add(target[:-3] + ".ts" if target.endswith(".js") else target)
    return targets


def _is_imported(barrel: Path, ts_root: Path) -> bool:
    target = barrel.as_posix()
    for folder in ("src", "tests"):
        for source in (ts_root / folder).rglob("*.ts"):
            if source != barrel and target in _imports_of(source):
                return True
    return False


def barrel_problems(ts_root: Path) -> list[str]:
    """Return one message for each rule that a directory barrel breaks."""
    ts_root = ts_root.resolve()
    root = _statements((ts_root / "src" / "index.ts").read_text(encoding="utf-8"))
    entries = set(_TSUP_ENTRY.findall((ts_root / "tsup.config.ts").read_text(encoding="utf-8")))
    problems = []
    for barrel in sorted((ts_root / "src").glob("*/index.ts")):
        relative = barrel.relative_to(ts_root).as_posix()
        if relative in entries:
            continue
        if not _is_imported(barrel, ts_root):
            problems.append(
                f"{relative} is not a tsup entry and nothing in src or tests imports it"
            )
        directory = barrel.parent.name
        root_names: set[str] = set()
        for path, names in root:
            if path.startswith(f"./{directory}/"):
                root_names |= names
        barrel_names: set[str] = set()
        for _, names in _statements(barrel.read_text(encoding="utf-8")):
            barrel_names |= names
        for name in sorted(root_names - barrel_names):
            problems.append(f"{relative} does not export {name}, which src/index.ts exports")
        for name in sorted(barrel_names - root_names):
            problems.append(f"{relative} exports {name}, which src/index.ts does not export")
    return problems


def test_repository_barrels_agree_with_the_root_export_list() -> None:
    assert barrel_problems(TS_ROOT) == []


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def _package(tmp_path: Path, root_extra: str = "", entries: str = "") -> Path:
    """Return a minimal package: root exports A and B from barrel ``a``."""
    ts = tmp_path / "ts"
    _write(
        ts / "tsup.config.ts",
        f'export default {{ entry: {{ index: "src/index.ts"{entries} }} }};\n',
    )
    _write(
        ts / "src" / "index.ts",
        'export { A } from "./a/index.js";\nexport { B } from "./a/b.js";\n' + root_extra,
    )
    _write(
        ts / "src" / "a" / "index.ts",
        'export { A } from "./leaf.js";\nexport { B } from "./b.js";\n',
    )
    _write(ts / "src" / "a" / "leaf.ts", "export class A {}\n")
    _write(ts / "src" / "a" / "b.ts", "export class B {}\n")
    return ts


def test_agreeing_fixture_package_has_no_problems(tmp_path: Path) -> None:
    assert barrel_problems(_package(tmp_path)) == []


def test_barrel_that_nothing_imports_is_reported(tmp_path: Path) -> None:
    ts = _package(tmp_path)
    _write(ts / "src" / "orphan" / "index.ts", 'export { C } from "./c.js";\n')
    _write(ts / "src" / "orphan" / "c.ts", "export class C {}\n")

    problems = barrel_problems(ts)

    assert (
        "src/orphan/index.ts is not a tsup entry and nothing in src or tests imports it" in problems
    )


def test_barrel_imported_only_by_a_test_is_accepted(tmp_path: Path) -> None:
    ts = _package(tmp_path, root_extra='export { C } from "./orphan/c.js";\n')
    _write(ts / "src" / "orphan" / "index.ts", 'export { C } from "./c.js";\n')
    _write(ts / "src" / "orphan" / "c.ts", "export class C {}\n")
    _write(ts / "tests" / "c.test.ts", 'import { C } from "../src/orphan/index.js";\n')

    assert barrel_problems(ts) == []


def test_barrel_missing_a_root_name_is_reported(tmp_path: Path) -> None:
    ts = _package(tmp_path)
    _write(ts / "src" / "a" / "index.ts", 'export { A } from "./leaf.js";\n')

    assert barrel_problems(ts) == ["src/a/index.ts does not export B, which src/index.ts exports"]


def test_barrel_extra_name_is_reported(tmp_path: Path) -> None:
    ts = _package(tmp_path)
    _write(
        ts / "src" / "a" / "index.ts",
        'export { A } from "./leaf.js";\nexport { B, C } from "./b.js";\n',
    )
    _write(ts / "src" / "a" / "b.ts", "export class B {}\nexport class C {}\n")

    assert barrel_problems(ts) == ["src/a/index.ts exports C, which src/index.ts does not export"]


def test_tsup_entry_barrel_needs_no_importer(tmp_path: Path) -> None:
    ts = _package(tmp_path, entries=', extra: "src/extra/index.ts"')
    _write(ts / "src" / "extra" / "index.ts", 'export { E } from "./e.js";\n')
    _write(ts / "src" / "extra" / "e.ts", "export class E {}\n")

    assert barrel_problems(ts) == []
