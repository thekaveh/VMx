#!/usr/bin/env python3
"""Phase 6 cross-layer import check (C#, Python, and TypeScript showcases).

Enforces the Pure-VM layering of spec §6.1:

* Models → may import Models only.
* Messages → may import Models + Messages.
* ViewModels → may import Models + Messages + ViewModels (and the *adapter
  sub-layer* of Views, but never plain Views).
* Views → may import anywhere.

A Models, Messages or ViewModels file may not reference a project module that
belongs to no layer, such as a root module (``src/composition.ts`` or
``notes_showcase/__main__.py``) or a C# namespace outside the layers. That module
can reach the views, so the reference is a violation. Files outside every layer
(the composition root) are otherwise not scanned. A C# ``global using`` or
``<Using Include>`` of ``NotesShowcase.Views``, ``NotesShowcase.ViewModels`` or
``NotesShowcase.Messages`` is reported wherever it appears, in every file,
because it makes the namespace visible to every layer. The ``Views.Adapter``
sub-namespace is exempt, as the adapter exception below allows.

Each flavor is scanned for every reference to another layer, in every form
the language allows:

* Python: ``import`` and ``from ... import`` statements, parsed with ``ast``.
  Relative imports resolve against the importing file's package, and
  ``from notes_showcase import views`` names the ``views`` layer. A file that
  fails to parse is a violation.
* C#: ``using`` (plain, ``static``, ``global`` and alias forms) and every
  namespace-qualified reference such as ``NotesShowcase.Views.Foo`` or
  ``Views.Foo`` in code. A member access such as ``this.Views.Count`` is not a
  layer reference. A type declared in the root namespace ``NotesShowcase`` (such
  as ``App``) belongs to no layer, and C# lets a nested namespace name it without
  a qualifier, so a bare use of its name is also a reference. A type that the
  scanned file declares hides the root type of that name. A member, parameter or
  local named like a root type is still reported; rename it. Comments and string
  literals are ignored.
* TypeScript: ``import``, ``export ... from``, side-effect ``import "x"`` and
  dynamic ``import("x")``, including forms that span several lines. Comments
  are ignored; string specifiers are kept.

Why the adapter exception:

The C# Avalonia flavor places its INPC sidecars (``BindableDerived<T>``,
``BindableVm``, etc.) under ``Views/Adapter/`` because they're framework-
specific binding helpers, but the VM layer references them directly (the
WPF/Avalonia binding model requires INPC-aware properties to live on the
VM, not on the view). The Python and TypeScript flavors avoid this with
adapter-side helpers (``bind_derived_property`` / ``useDerivedProperty``)
because their binding models don't require an INPC sidecar.

To stay symmetric *and* faithful to the Pure-VM contract, the adapter
sub-layer (``Views.Adapter`` / ``views.adapter`` / ``views/adapter``) is
treated as a peer of the VM layer for import purposes. Plain Views (and
Views.Modals, etc.) are still off-limits.

Swift is enforced by SwiftPM target boundaries instead of this text-import scan.

Run from repo root:

    python3 tools/check-layer-imports.py
"""

from __future__ import annotations

import argparse
import ast
import re
import sys
from pathlib import Path

# Each flavor describes its layer roots and the adapter sub-layer exception.
FLAVORS = {
    "csharp": {
        "root": "examples/csharp/avalonia/NotesShowcase",
        "suffixes": {".cs"},
        "layers": ["Models", "Messages", "ViewModels", "Views"],
        "adapter_segment": "Views.Adapter",
    },
    "python": {
        "root": "examples/python/textual/notes_showcase/src/notes_showcase",
        "suffixes": {".py"},
        "layers": ["models", "messages", "viewmodels", "views"],
        "adapter_segment": "views.adapter",
    },
    "typescript": {
        "root": "examples/typescript/react/notes-showcase/src",
        "suffixes": {".ts", ".tsx"},
        "layers": ["models", "messages", "viewmodels", "views"],
        "adapter_segment": "views/adapter",
    },
}

_PY_PACKAGE = "notes_showcase"

# Directories that hold build output, never source.
_BUILD_DIRS = frozenset({"bin", "obj", "node_modules", "dist", "__pycache__"})

# C#: `Views.Foo` or `NotesShowcase.Views.Foo` (at least one member after the
# layer). A preceding `.` means a member access on some other object, such as
# `this.Views.Count`, so it is not a layer reference.
_CSHARP_QUALIFIED_RE = re.compile(
    r"(?<![\w.])(?:NotesShowcase\.)?((?:Models|Messages|ViewModels|Views)\.\w+(?:\.\w+)*)"
)
# C#: the namespace on its own, as in `using NotesShowcase.Views;`.
_CSHARP_NAMESPACE_RE = re.compile(
    r"(?<![\w.])NotesShowcase\.((?:Models|Messages|ViewModels|Views))(?![\w.])"
)
# C#: a project namespace outside every layer, as in `using NotesShowcase.Infrastructure;`.
# The head segment is the module name.
_CSHARP_UNLAYERED_RE = re.compile(
    r"(?<![\w.])NotesShowcase\.(?!(?:Models|Messages|ViewModels|Views)\b)(\w+)"
)
# C#: a file whose namespace is the project root, as in `namespace NotesShowcase;` or
# `namespace NotesShowcase {`. Its types (today `App` and `Program`) belong to no layer.
_CSHARP_ROOT_NAMESPACE_RE = re.compile(r"(?m)^[ \t]*namespace\s+NotesShowcase\s*[;{]")
# C#: the name of each type that such a file declares.
_CSHARP_TYPE_DECLARATION_RE = re.compile(
    r"\b(?:class|struct|interface|enum|record(?:\s+(?:class|struct))?)\s+([A-Za-z_]\w*)"
)
# C#: the name of a delegate type, as in `public delegate void AppHook();`.
_CSHARP_DELEGATE_DECLARATION_RE = re.compile(
    r"\bdelegate\s+[\w<>\[\],.?\s]+?\s([A-Za-z_]\w*)\s*(?:<[^>]*>)?\s*\("
)
# C#: `global using NotesShowcase.Views;` (also static, alias and `global::` forms). Such a
# using makes the Views, ViewModels or Messages namespace visible to every layer. The
# Views.Adapter sub-namespace is the adapter exception, so it is not matched.
_CSHARP_GLOBAL_VIEW_USING_RE = re.compile(
    r"(?m)^[ \t]*global\s+using\s+(?:static\s+)?(?:\w+\s*=\s*)?(?:global::)?"
    r"(NotesShowcase\.(?!Views\.Adapter\b)(?:Views|ViewModels|Messages)\b[\w.]*)\s*;"
)
# The project-file form of the same using: `<Using Include="NotesShowcase.Views" />`.
_CSPROJ_VIEW_USING_RE = re.compile(
    r"""<Using\s+Include\s*=\s*["'](NotesShowcase\.(?:Views|ViewModels|Messages)\b[\w.]*)["']"""
)

# TypeScript: the module specifier of a static import or re-export (the
# clause may span lines), a side-effect import, or a dynamic import.
_TS_SPECIFIER_RE = re.compile(
    r"""\b(?:import|export)\b[\w\s{},*$]*?\bfrom\s*["']([^"'\n]+)["']"""
    r"""|\bimport\b\s*["']([^"'\n]+)["']"""
    r"""|\bimport\s*\(\s*["']([^"'\n]+)["']"""
)


def _blank(text: str) -> str:
    """Replace every character except newlines with a space."""
    return re.sub(r"[^\n]", " ", text)


def _string_end(text: str, start: int) -> int:
    """Return the offset just past the string literal that opens at ``start``."""
    n = len(text)
    quote = text[start]
    if quote == '"' and start > 0 and text[start - 1] == "@":
        # C# verbatim string: no backslash escapes, `""` is a quote.
        j = start + 1
        while j < n:
            if text[j] == '"':
                if j + 1 < n and text[j + 1] == '"':
                    j += 2
                    continue
                return j + 1
            j += 1
        return n
    j = start + 1
    while j < n:
        c = text[j]
        if c == "\\":
            j += 2
            continue
        if c == quote:
            return j + 1
        if c == "\n" and quote != "`":
            # An unterminated single-line string ends at the newline.
            return j
        j += 1
    return n


def _mask_source(text: str, *, keep_strings: bool) -> str:
    """Blank comments, and string literals unless ``keep_strings``.

    Every masked character becomes a space and newlines are kept, so offsets
    and line numbers in the result match the source.
    """
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            end = text.find("\n", i)
            end = n if end == -1 else end
            out.append(_blank(text[i:end]))
        elif ch == "/" and nxt == "*":
            close = text.find("*/", i + 2)
            end = n if close == -1 else close + 2
            out.append(_blank(text[i:end]))
        elif ch in "\"'`" or (ch == "@" and nxt == '"'):
            quote_at = i + 1 if ch == "@" else i
            end = _string_end(text, quote_at)
            if keep_strings:
                out.append(text[i:end])
            else:
                out.append(_blank(text[i:end]))
        else:
            out.append(ch)
            i += 1
            continue
        i = end
    return "".join(out)


def _layer_of(path_parts: tuple[str, ...], layers: list[str]) -> str | None:
    """Return the first matching layer name found in the path parts (case-insensitive)."""
    lower = [p.lower() for p in path_parts]
    layer_lower = [layer.lower() for layer in layers]
    for p in lower:
        if p in layer_lower:
            return layers[layer_lower.index(p)]
    return None


def _ts_resolved_layer(
    importing: Path, specifier: str, base: Path, layers: list[str]
) -> str | None:
    """Resolve a TS relative/absolute import to the layer it targets.

    Returns the layer name (``models`` / ``viewmodels`` / ``views``) or ``None``
    if the specifier resolves outside the layered src tree (e.g. an npm package
    or ``vmx``).
    """
    if not specifier.startswith(("./", "../")):
        return None
    try:
        target = (importing.parent / specifier).resolve()
    except (OSError, RuntimeError):
        return None
    try:
        rel = target.relative_to(base)
    except ValueError:
        return None
    return _layer_of(rel.parts, layers)


def _ts_in_adapter(importing: Path, specifier: str, base: Path, adapter_segment: str) -> bool:
    """True when a TS specifier resolves inside the anchored ``views/adapter`` segment."""
    try:
        resolved = (importing.parent / specifier).resolve().relative_to(base)
    except (ValueError, OSError, RuntimeError):
        return False
    # Anchored: "views/adapter" must appear as whole segments, not as a prefix
    # of e.g. "views/adapterx".
    return f"/{adapter_segment}/" in f"/{resolved.as_posix()}/"


def _csharp_layer_from_import(ns: str, layers: list[str]) -> str | None:
    """`Models.Foo` → 'Models'; `Views.Adapter.Foo` → 'Views' (adapter handled separately)."""
    head = ns.split(".", 1)[0]
    return head if head in layers else None


def _python_layer_from_import(module: str, layers: list[str]) -> str | None:
    head = module.split(".", 1)[0]
    return head if head in layers else None


def _below_package(name: str) -> str | None:
    """Return a dotted name relative to the ``notes_showcase`` root.

    ``""`` names the root itself. ``None`` means the name is outside the package.
    """
    if name == _PY_PACKAGE:
        return ""
    prefix = _PY_PACKAGE + "."
    if name.startswith(prefix):
        return name[len(prefix) :]
    return None


def _python_import_targets(
    node: ast.Import | ast.ImportFrom, pkg_dir: tuple[str, ...]
) -> list[str]:
    """Return the dotted names below the package root that one import statement names.

    ``pkg_dir`` is the importing file's directory relative to the package root.
    A name of ``""`` (the root) is never returned, so the root's own names are
    returned instead: ``from notes_showcase import views`` names ``views``.
    """
    if isinstance(node, ast.Import):
        targets: list[str] = []
        for alias in node.names:
            below = _below_package(alias.name)
            if below:
                targets.append(below)
        return targets

    if node.level:
        up = node.level - 1
        if up > len(pkg_dir):
            return []  # relative import escapes the package
        parts = list(pkg_dir[: len(pkg_dir) - up])
        if node.module:
            parts.extend(node.module.split("."))
        dotted = ".".join(parts)
    else:
        resolved = _below_package(node.module or "")
        if resolved is None:
            return []  # not a notes_showcase import
        dotted = resolved

    if dotted:
        return [dotted]
    return [alias.name for alias in node.names if alias.name != "*"]


def _is_adapter(target: str, adapter_segment: str, sep: str) -> bool:
    """Anchored adapter-exception check (whole segments only)."""
    return target == adapter_segment or target.startswith(adapter_segment + sep)


def _csharp_root_types(base: Path) -> frozenset[str]:
    """Names of the types declared in the project's root namespace (``NotesShowcase``).

    A file in a nested namespace, such as ``NotesShowcase.ViewModels``, can name these
    types without a qualifier or a ``using``, because C# looks a name up in every
    enclosing namespace. They belong to no layer.
    """
    names: set[str] = set()
    for src in base.rglob("*.cs"):
        if any(part in _BUILD_DIRS for part in src.parts) or not src.is_file():
            continue
        masked = _mask_source(src.read_text(encoding="utf-8"), keep_strings=False)
        if _CSHARP_ROOT_NAMESPACE_RE.search(masked):
            names.update(_csharp_declared_types(masked))
    return frozenset(names)


def _csharp_declared_types(masked: str) -> set[str]:
    """Names of the types, delegate types included, that masked C# source declares."""
    return set(_CSHARP_TYPE_DECLARATION_RE.findall(masked)) | set(
        _CSHARP_DELEGATE_DECLARATION_RE.findall(masked)
    )


def _refs(
    flavor: str, src: Path, base: Path, text: str, root_types: frozenset[str] = frozenset()
) -> list[tuple[int, str]]:
    """Return (line, target) for each reference to another module in one file.

    For C#, ``root_types`` are the type names of the project root namespace; a bare
    use of one is returned as a reference to that unlayered name.

    Raises SyntaxError when a Python file does not parse.
    """
    if flavor == "python":
        tree = ast.parse(text, filename=str(src))
        pkg_dir = src.relative_to(base).parts[:-1]
        refs: list[tuple[int, str]] = []
        for node in ast.walk(tree):
            if isinstance(node, ast.Import | ast.ImportFrom):
                for target in _python_import_targets(node, pkg_dir):
                    refs.append((node.lineno, target))
        return refs

    if flavor == "csharp":
        masked = _mask_source(text, keep_strings=False)
        csharp_refs: list[tuple[int, str]] = []
        regexes = [_CSHARP_QUALIFIED_RE, _CSHARP_NAMESPACE_RE, _CSHARP_UNLAYERED_RE]
        # A type that this file declares hides the root type of the same name.
        visible = sorted(root_types - _csharp_declared_types(masked))
        if visible:
            names = "|".join(re.escape(name) for name in visible)
            # A bare root type name; `x.App` is a member access, not the type.
            regexes.append(re.compile(rf"(?<!\w)(?<!\.)({names})\b"))
        for regex in regexes:
            for m in regex.finditer(masked):
                csharp_refs.append((masked.count("\n", 0, m.start()) + 1, m.group(1)))
        return csharp_refs

    masked = _mask_source(text, keep_strings=True)
    ts_refs: list[tuple[int, str]] = []
    for m in _TS_SPECIFIER_RE.finditer(masked):
        specifier = next(g for g in m.groups() if g is not None)
        ts_refs.append((masked.count("\n", 0, m.start()) + 1, specifier))
    return ts_refs


def _target_layer(flavor: str, cfg: dict, src: Path, base: Path, target: str) -> str | None:
    """Return the layer a reference targets, or None when it is allowed or unrelated."""
    layers: list[str] = cfg["layers"]
    adapter_segment: str = cfg["adapter_segment"]

    if flavor == "typescript":
        tgt_layer = _ts_resolved_layer(src, target, base, layers)
        if tgt_layer == "views" and _ts_in_adapter(src, target, base, adapter_segment):
            return None
        return tgt_layer

    # C# and Python names are dotted namespaces or modules.
    if flavor == "csharp":
        tgt_layer = _csharp_layer_from_import(target, layers)
    else:
        tgt_layer = _python_layer_from_import(target, layers)
    if tgt_layer is None or _is_adapter(target, adapter_segment, "."):
        return None
    return tgt_layer


def _ts_inside_project(importing: Path, specifier: str, base: Path) -> bool:
    """True when a relative TS specifier resolves to a file inside the layered src tree."""
    if not specifier.startswith(("./", "../")):
        return False
    try:
        (importing.parent / specifier).resolve().relative_to(base)
    except (ValueError, OSError, RuntimeError):
        return False
    return True


def _unlayered_target(flavor: str, cfg: dict, src: Path, base: Path, target: str) -> bool:
    """True when a reference names a project module that belongs to no layer."""
    layers: list[str] = cfg["layers"]
    if flavor == "typescript":
        return _ts_inside_project(src, target, base) and (
            _ts_resolved_layer(src, target, base, layers) is None
        )
    # C# namespaces and Python modules: the head segment names the module.
    return target.split(".", 1)[0] not in layers


def _view_using_violations(
    flavor: str, rel: Path, text: str, scanned: str, pattern: re.Pattern[str]
) -> list[tuple[int, str]]:
    """Report each global using, or project-file Using, of a layer namespace.

    Each finding is a ``(line number, message)`` pair. ``scanned`` is ``text`` with
    comments blanked, so line numbers match ``text``.
    """
    lines = text.split("\n")
    found: list[tuple[int, str]] = []
    for match in pattern.finditer(scanned):
        line_no = scanned.count("\n", 0, match.start(1)) + 1
        snippet = lines[line_no - 1].strip()
        found.append(
            (
                line_no,
                f"{flavor}: {rel}:{line_no}: global using of {match.group(1)} makes it visible "
                f"to every layer: {snippet}",
            )
        )
    return found


def check_flavor(flavor: str, cfg: dict, repo_root: Path) -> list[str]:
    base = repo_root / cfg["root"]
    if not base.exists():
        return [f"{flavor}: source root not found: {base}"]

    layers: list[str] = cfg["layers"]
    violations: list[str] = []
    root_types = _csharp_root_types(base) if flavor == "csharp" else frozenset()

    for src in base.rglob("*"):
        if src.suffix not in cfg["suffixes"]:
            continue
        if not src.is_file():
            continue
        # Skip build artefacts.
        if any(part in _BUILD_DIRS for part in src.parts):
            continue

        rel = src.relative_to(base)
        own_layer = _layer_of(rel.parts, layers)

        try:
            text = src.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue

        # A C# global using of a layer namespace reaches every layer, so it is
        # checked in every file, including the composition root.
        global_usings: list[tuple[int, str]] = []
        if flavor == "csharp":
            global_usings = _view_using_violations(
                flavor,
                rel,
                text,
                _mask_source(text, keep_strings=False),
                _CSHARP_GLOBAL_VIEW_USING_RE,
            )

        if own_layer is None:
            # The composition root is not checked for its own imports.
            violations.extend(message for _, message in global_usings)
            continue

        own_idx = layers.index(own_layer)
        forbidden_layers = layers[own_idx + 1 :]  # everything strictly above

        try:
            refs = _refs(flavor, src, base, text, root_types)
        except (SyntaxError, ValueError) as exc:
            line_no = getattr(exc, "lineno", None) or 1
            violations.append(f"{flavor}: {rel}:{line_no}: syntax error: {exc}")
            continue

        lines = text.split("\n")
        forbidden_lines: set[int] = set()
        for line_no, target in sorted(refs):
            snippet = lines[line_no - 1].strip() if line_no <= len(lines) else target
            tgt_layer = _target_layer(flavor, cfg, src, base, target)
            if tgt_layer is not None and tgt_layer in forbidden_layers:
                forbidden_lines.add(line_no)
                violations.append(
                    f"{flavor}: {rel}:{line_no}: forbidden import of {tgt_layer} "
                    f"from {own_layer}: {snippet}"
                )
            elif own_layer != layers[-1] and _unlayered_target(flavor, cfg, src, base, target):
                violations.append(
                    f"{flavor}: {rel}:{line_no}: forbidden import of a module outside every "
                    f"layer from {own_layer}: {snippet}"
                )
        # A global using that already has a forbidden-import report on its line is reported once.
        violations.extend(
            message for line_no, message in global_usings if line_no not in forbidden_lines
        )

    if flavor == "csharp":
        for proj in base.rglob("*.csproj"):
            if any(part in _BUILD_DIRS for part in proj.parts):
                continue
            try:
                text = proj.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            # Blank XML comments so a commented-out Using is not reported.
            scanned = re.sub(r"<!--.*?-->", lambda m: _blank(m.group(0)), text, flags=re.DOTALL)
            violations.extend(
                message
                for _, message in _view_using_violations(
                    flavor, proj.relative_to(base), text, scanned, _CSPROJ_VIEW_USING_RE
                )
            )

    return violations


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--root", default=".", help="Repo root (default: current dir)")
    args = ap.parse_args()
    repo_root = Path(args.root).resolve()

    failures: list[str] = []
    checked = 0
    for flavor, cfg in FLAVORS.items():
        base = repo_root / str(cfg["root"])
        if base.exists():
            checked += 1
        failures.extend(check_flavor(flavor, cfg, repo_root))

    if failures:
        print("\n".join(failures), file=sys.stderr)
        print(
            f"\n[FAIL] {len(failures)} layer violation(s) across {checked} flavors",
            file=sys.stderr,
        )
        return 1

    print(f"[OK] cross-layer imports clean across {checked} flavors")
    return 0


if __name__ == "__main__":
    sys.exit(main())
