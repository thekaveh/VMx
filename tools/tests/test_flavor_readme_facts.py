"""Keep flavor README export tables and Development commands tied to their sources.

The export test reads the first column of each README API table, or the bullets
of the Rust surface summary, and checks each name against the flavor's public
declarations. For C#, a generic span also needs an arity that the shipped
public API declares. The command test checks that each README Development
command occurs in the matching CONTRIBUTING section 2 fence.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FLAVOR_DIRS = {
    "csharp": ROOT / "langs/csharp",
    "python": ROOT / "langs/python",
    "typescript": ROOT / "langs/typescript",
    "swift": ROOT / "langs/swift",
    "rust": ROOT / "langs/rust",
}
CONTRIBUTING_SECTIONS = {
    "csharp": "### 2.1 C#",
    "python": "### 2.2 Python",
    "typescript": "### 2.3 TypeScript",
    "swift": "### 2.4 Swift",
    "rust": "### 2.5 Rust",
}
NOT_VMX_NAMES = {"Future", "Count"}
PRIMITIVE_NAMES = {
    "csharp": ("DiscriminatorVM", "FilteredCompositeVM", "ModalVM"),
    "python": ("DiscriminatorVM", "FilteredCompositeVM", "ModalVM"),
    "typescript": ("DiscriminatorVM", "FilteredCompositeVM", "ModalVM"),
    "swift": ("DiscriminatorVM", "FilteredCompositeVM", "ModalVM"),
    "rust": ("DiscriminatorVm", "FilteredCompositeVm", "ModalVm"),
}
SWIFT_SHIPPED_NAMES = ("FormVM", "HierarchicalVM", "DerivedProperty", "AsyncResourceVM")


def _readme(flavor: str) -> str:
    return (FLAVOR_DIRS[flavor] / "README.md").read_text(encoding="utf-8")


def _h2_section(text: str, title: str) -> str:
    """Return the lines of the first level-2 section whose title matches."""
    lines = text.splitlines()
    start = next(i for i, line in enumerate(lines) if re.match(rf"^## (?:\d+\.\s*)?{title}", line))
    end = next(
        (i for i in range(start + 1, len(lines)) if lines[i].startswith("## ")),
        len(lines),
    )
    return "\n".join(lines[start:end])


def _export_spans(flavor: str) -> list[tuple[str, str]]:
    """Return (name, span) pairs for the export names of one flavor README."""
    section = _h2_section(_readme(flavor), r"(API surface|Surface summary)")
    pairs: list[tuple[str, str]] = []
    if flavor == "rust":
        for span in re.findall(r"`([^`]+)`", section):
            if re.match(r"^[A-Z]\w*(<.*)?$", span) and span.split("<")[0] not in NOT_VMX_NAMES:
                pairs.append((re.sub(r"<.*", "", span), span))
        return pairs
    previous: str | None = None
    for line in section.splitlines():
        if not line.startswith("| `"):
            continue
        first_cell = line.split("|")[1]
        for span in re.findall(r"`([^`]+)`", first_cell):
            if span[0] in "<[":
                if previous is not None:
                    pairs.append((previous, span))
                continue
            range_match = re.match(r"^([A-Za-z_]\w*?)(\d+)\.\.(\d+)", span)
            if range_match:
                base, low, high = range_match.group(1), range_match.group(2), range_match.group(3)
                for number in range(int(low), int(high) + 1):
                    pairs.append((f"{base}{number}", f"{base}{number}<…>"))
                previous = f"{base}{low}"
                continue
            name = re.sub(r"\(.*|[<\[].*", "", span)
            name = re.sub(r"\.(INSTANCE|Instance|shared)$", "", name).split(".")[-1]
            if not re.fullmatch(r"[A-Za-z_]\w*", name) or len(name) == 1:
                continue
            if name in NOT_VMX_NAMES:
                continue
            previous = name
            pairs.append((name, span))
    return pairs


def _public_text(flavor: str) -> str:
    root = FLAVOR_DIRS[flavor]
    if flavor == "csharp":
        return "\n".join(
            (root / "src/VMx" / name).read_text(encoding="utf-8")
            for name in ("PublicAPI.Shipped.txt", "PublicAPI.Unshipped.txt")
        )
    if flavor == "python":
        return (root / "api/vmx.api.txt").read_text(encoding="utf-8")
    if flavor == "typescript":
        return (root / "api/vmx.api.txt").read_text(encoding="utf-8")
    if flavor == "swift":
        return "\n".join(
            line
            for path in sorted((root / "Sources/VMx").rglob("*.swift"))
            for line in path.read_text(encoding="utf-8").splitlines()
            if re.search(r"\b(public|open)\b", line)
        )
    return "\n".join(
        line
        for path in sorted((root / "src").rglob("*.rs"))
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip().startswith("pub ")
    )


def _top_level_arity(span: str) -> int | None:
    """Count the generic parameters of a span, or return None for an open form."""
    if "…" in span or "..." in span:
        return None
    if "<" not in span:
        return 0
    inner = span[span.index("<") + 1 : span.rindex(">")]
    depth = 0
    commas = 0
    for char in inner:
        if char == "<":
            depth += 1
        elif char == ">":
            depth -= 1
        elif char == "," and depth == 0:
            commas += 1
    return commas + 1


def _csharp_type_arities() -> dict[str, set[int]]:
    arities: dict[str, set[int]] = {}
    pattern = re.compile(r"^VMx(?:\.[A-Za-z_]\w*)*\.([A-Za-z_]\w*)(<.*>)?$")
    for line in _public_text("csharp").splitlines():
        match = pattern.match(line.strip())
        if match:
            arities.setdefault(match.group(1), set()).add(_top_level_arity(match.group(2) or ""))
    return arities


def _has_token(text: str, name: str) -> bool:
    return re.search(rf"\b{re.escape(name)}\b", text) is not None


def _normalized_commands(block: str) -> list[str]:
    commands = []
    for raw in block.splitlines():
        line = re.sub(r"\s+#.*$", "", raw).strip()
        if not line or line.startswith("#") or line.startswith("cd "):
            continue
        commands.append(line)
    return commands


def _fenced_blocks(section: str) -> list[str]:
    return re.findall(r"^```[a-z]*\n(.*?)^```", section, flags=re.M | re.S)


def _contributing_commands(flavor: str) -> set[str]:
    text = (ROOT / "CONTRIBUTING.md").read_text(encoding="utf-8")
    start = text.index(CONTRIBUTING_SECTIONS[flavor])
    end = text.find("\n### ", start + 1)
    section = text[start : end if end != -1 else len(text)]
    commands: set[str] = set()
    for block in _fenced_blocks(section):
        commands.update(_normalized_commands(block))
    return commands


def test_export_tables_name_only_public_identifiers_of_their_flavor() -> None:
    failures: list[str] = []
    csharp_arities = _csharp_type_arities()
    for flavor in FLAVOR_DIRS:
        public = _public_text(flavor)
        for name, span in _export_spans(flavor):
            if not _has_token(public, name):
                failures.append(f"{flavor}: {span} names no public {name}")
                continue
            if flavor != "csharp" or name not in csharp_arities:
                continue
            arity = _top_level_arity(span)
            if arity is not None and arity not in csharp_arities[name]:
                failures.append(f"csharp: {span} has no public {name} with {arity} type arguments")
    assert failures == []


def test_export_tables_name_the_shipped_primitives_in_each_flavor() -> None:
    for flavor, names in PRIMITIVE_NAMES.items():
        readme = _readme(flavor)
        for name in names:
            assert re.search(rf"`{name}\b", readme), f"{flavor} README omits {name}"
    swift = _readme("swift")
    for name in SWIFT_SHIPPED_NAMES:
        assert re.search(rf"`{name}\b", swift), f"swift README omits {name}"


def test_development_commands_occur_in_the_contributing_fence() -> None:
    failures: list[str] = []
    for flavor in CONTRIBUTING_SECTIONS:
        section = _h2_section(_readme(flavor), "Development")
        expected = _contributing_commands(flavor)
        for block in _fenced_blocks(section):
            for command in _normalized_commands(block):
                if command not in expected:
                    failures.append(f"{flavor}: {command}")
    assert failures == []
