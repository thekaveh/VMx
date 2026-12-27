#!/usr/bin/env python3
"""Fail when a Swift forwarding decorator leaves a base view-model member inherited.

``ForwardingComponentVM`` and ``ForwardingCompositeVM`` are is-a subclasses of
the Swift component base (ADR-0059 §2.1). A member the base declares that the
decorator does not override is inherited unchanged, so it reads the decorator's
own storage instead of the wrapped view-model. ADR-0151 and ADR-0221 record
defects of that kind.

The check finds the class headers (``open class ComponentVMBase``,
``open class ComponentVMOf<``, ``open class CompositeVM<``,
``open class ForwardingComponentVM<`` and ``open class ForwardingCompositeVM<``)
under ``langs/swift/Sources/VMx``, so a file move does not change the result.
It reads each class body at its top level and lists every ``var``, ``func`` and
``subscript`` that is not marked ``private``, ``fileprivate``, ``final``,
``static`` or ``class``. ``private(set)`` restricts only the setter and does not
count. Comments and string literals are masked first, and members of extensions
are not read, because they cannot be overridden. Overloads share one name.

A finding is reported for each overridable member of a base class that the
decorator neither overrides nor lists in ``ALLOWLIST``, and for each
``ALLOWLIST`` entry that names no overridable member of the classes it applies
to. A missing class header is also a finding.

Exit codes: 0 when there is no finding, 1 when there is one.
"""

from __future__ import annotations

import argparse
import re
import sys
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

SOURCE_DIR = "langs/swift/Sources/VMx"
DEFAULT_ROOT = Path(__file__).resolve().parents[1]

# The class headers the check locates, root first.
CLASS_NAMES = (
    "ComponentVMBase",
    "ComponentVMOf",
    "CompositeVM",
    "ForwardingComponentVM",
    "ForwardingCompositeVM",
)
# The base classes whose members each decorator must override. Both decorators
# inherit ComponentVMBase; each one also inherits its own layer.
DECORATORS = {
    "ForwardingComponentVM": ("ComponentVMBase", "ComponentVMOf"),
    "ForwardingCompositeVM": ("ComponentVMBase", "CompositeVM"),
}
_HEADER = {
    name: re.compile(rf"^open class {name}(?=[\s<:{{])", re.MULTILINE) for name in CLASS_NAMES
}

_TEST_SEAM = "test seam"
_COMMAND_STORAGE = "lazy command storage; the decorator overrides the public command getters"
_HOOK = "lifecycle hook; only the base lifecycle methods call it, and the decorator forwards them"
_PARENT_LINK = (
    "the decorator's own parent link; ownership routes through _ownershipIdentity (ADR-0151)"
)
_MEMBER_OWNER = (
    "member owner link; ownMember reads and writes it only on _ownershipIdentity (ADR-0403)"
)
_SELF_ONLY = "called only on self"
_AGGREGATE_OWNER = "called only on an aggregate's owner, which is the aggregate itself"
_OWNERSHIP_PARENT = (
    "called only on a child's ownership or parent link; a container links itself, "
    "and the decorator forwards every mutator to the wrapped composite"
)

_BASE_RESERVED: dict[str, str] = {
    "afterHookReleaseForTesting": _TEST_SEAM,
    "childStartProbeForTesting": _TEST_SEAM,
    "commitInFlightStatusForTesting": _TEST_SEAM,
    "builtSelectCommand": _COMMAND_STORAGE,
    "builtDeselectCommand": _COMMAND_STORAGE,
    "builtSelectNextCommand": _COMMAND_STORAGE,
    "builtSelectPreviousCommand": _COMMAND_STORAGE,
    "builtReconstructCommand": _COMMAND_STORAGE,
    "_onConstruct": _HOOK,
    "_onDestruct": _HOOK,
    "_onDispose": _HOOK,
    "_parent": _PARENT_LINK,
    "_ownershipParent": _PARENT_LINK,
    "_forwardingOwner": _PARENT_LINK,
    "_linkParent": _PARENT_LINK,
    "_unlinkParent": _PARENT_LINK,
    "_updateForwardingOwner": _PARENT_LINK,
    "ownMember": _PARENT_LINK,
    "ownMemberRefusal": _MEMBER_OWNER,
    "_memberOwner": _MEMBER_OWNER,
    "_setMemberOwner": _MEMBER_OWNER,
    "_claimMemberOwner": _MEMBER_OWNER,
    "_abandonChildTransition": _SELF_ONLY,
    "_commitUnlessDisposalRequested": _AGGREGATE_OWNER,
    "_flipConstructedForSeal": (
        "called only on the container whose own construct walk seals; "
        "the decorator forwards construct()"
    ),
    "_isDisposalRequested": (
        "called only on an aggregate's owner and on _ownershipIdentity (ADR-0151)"
    ),
    "_transitionChildren": _SELF_ONLY,
    "_transitionContainerChildren": _SELF_ONLY,
}

# decorator -> member -> reason. Each entry is a member the decorator leaves to
# the inherited implementation on purpose (#1933).
ALLOWLIST: dict[str, dict[str, str]] = {
    "ForwardingComponentVM": {
        **_BASE_RESERVED,
        "_setModel": "called by the model setter, which the decorator overrides",
    },
    "ForwardingCompositeVM": {
        **_BASE_RESERVED,
        "lateChildProbeForTesting": _TEST_SEAM,
        "lateStartRecordCountForTesting": _TEST_SEAM,
        "_exitBatch": (
            "called only on a BatchUpdateHandle's owner; the decorator forwards "
            "batchUpdate(), so the owner is the wrapped composite"
        ),
        "_disposesRefusedPopulation": _SELF_ONLY,
        "_memberAdmittedLocked": _SELF_ONLY,
        "_memberLeftLocked": _SELF_ONLY,
        "_currentCommittedLocked": _SELF_ONLY,
        "_lostKeyLocked": _SELF_ONLY,
        "childDisposed": _OWNERSHIP_PARENT,
        "containsIdentity": _OWNERSHIP_PARENT,
        "detachForTransfer": _OWNERSHIP_PARENT,
        "ownershipOwner": _OWNERSHIP_PARENT,
        "ownershipOwnerParent": _OWNERSHIP_PARENT,
    },
}

# A Swift identifier, a number, an operator run, or one other non-space character.
_TOKEN = re.compile(r"@|[A-Za-z_]\w*|\d[\w.]*|[+\-*/%<>=!&|^~?]+|\S")
_IDENT = re.compile(r"[A-Za-z_]\w*")
_MODIFIERS = frozenset(
    {
        "open",
        "public",
        "internal",
        "private",
        "fileprivate",
        "package",
        "final",
        "static",
        "class",
        "override",
        "required",
        "convenience",
        "dynamic",
        "lazy",
        "weak",
        "unowned",
        "nonisolated",
        "mutating",
        "nonmutating",
        "indirect",
        "distributed",
        "isolated",
    }
)
# An access modifier followed by "(set)" restricts the setter only.
_ACCESS = frozenset({"private", "fileprivate", "internal", "public", "package"})
_NOT_OVERRIDABLE = frozenset({"private", "fileprivate", "final", "static", "class"})
_SPECIAL = re.compile(r'//|/\*|"')
_IN_INTERPOLATION = re.compile(r'[()]|"|//|/\*')


@dataclass(frozen=True)
class Member:
    """One ``var``, ``func`` or ``subscript`` declared at the top level of a class body."""

    name: str
    modifiers: frozenset[str]
    location: str

    @property
    def overridable(self) -> bool:
        return not (self.modifiers & _NOT_OVERRIDABLE)


@dataclass(frozen=True)
class ClassDecl:
    name: str
    location: str
    members: tuple[Member, ...]


def _blank(chars: list[str], start: int, end: int) -> None:
    for index in range(start, end):
        if chars[index] != "\n":
            chars[index] = " "


def _block_comment_end(text: str, start: int) -> int:
    """Return the index after the block comment at ``start``; Swift block comments nest."""
    depth = 0
    pos = start
    while pos < len(text):
        if text.startswith("/*", pos):
            depth += 1
            pos += 2
        elif text.startswith("*/", pos):
            depth -= 1
            pos += 2
            if depth == 0:
                return pos
        else:
            pos += 1
    return len(text)


def _line_comment_end(text: str, start: int) -> int:
    end = text.find("\n", start)
    return len(text) if end < 0 else end


def _string_end(text: str, start: int) -> int:
    """Return the index after the string literal at ``start``, interpolations included."""
    quote = '"""' if text.startswith('"""', start) else '"'
    multiline = len(quote) == 3
    pos = start + len(quote)
    while pos < len(text):
        char = text[pos]
        if char == "\\":
            pos = _interpolation_end(text, pos + 2) if text.startswith("\\(", pos) else pos + 2
            continue
        if text.startswith(quote, pos):
            return pos + len(quote)
        if char == "\n" and not multiline:
            return pos
        pos += 1
    return len(text)


def _interpolation_end(text: str, pos: int) -> int:
    """Return the index after the ``)`` that closes the interpolation whose body is at ``pos``."""
    depth = 1
    while pos < len(text):
        match = _IN_INTERPOLATION.search(text, pos)
        if match is None:
            break
        token = match.group()
        at = match.start()
        if token == "(":
            depth += 1
            pos = at + 1
        elif token == ")":
            depth -= 1
            pos = at + 1
            if depth == 0:
                return pos
        elif token == '"':
            pos = _string_end(text, at)
        elif token == "//":
            pos = _line_comment_end(text, at)
        else:
            pos = _block_comment_end(text, at)
    return len(text)


def mask(text: str) -> str:
    """Return ``text`` with comments and string literals blanked, newlines kept."""
    chars = list(text)
    pos = 0
    while True:
        match = _SPECIAL.search(text, pos)
        if match is None:
            break
        start = match.start()
        if match.group() == "//":
            end = _line_comment_end(text, start)
        elif match.group() == "/*":
            end = _block_comment_end(text, start)
        else:
            end = _string_end(text, start)
        _blank(chars, start, end)
        pos = max(end, start + 1)
    return "".join(chars)


def _after_setter_group(tokens: list[str], index: int) -> int:
    """Return the index after the ``(set)`` group that starts at ``index``."""
    while index < len(tokens) and tokens[index] != ")":
        index += 1
    return index + 1


def _members(masked: str, path: Path, root: Path, start: int, end: int) -> list[Member]:
    """List the top-level ``var``, ``func`` and ``subscript`` declarations of a class body."""
    body = masked[start:end]
    tokens = [(match.group(), start + match.start()) for match in _TOKEN.finditer(body)]
    words = [token for token, _ in tokens]
    members: list[Member] = []
    depth = 0
    modifiers: set[str] = set()
    previous = ""
    index = 0
    while index < len(tokens):
        token, position = tokens[index]
        if token in ("{", "}"):
            depth += 1 if token == "{" else -1
            modifiers = set()
            previous = token
            index += 1
            continue
        if depth > 0:
            previous = token
            index += 1
            continue
        if token == "@":
            # An attribute name; its arguments are read as ordinary tokens.
            index += 2 if index + 1 < len(words) and _IDENT.fullmatch(words[index + 1]) else 1
            previous = "@"
            continue
        is_word = _IDENT.fullmatch(token) is not None and previous != "."
        if is_word and token in _MODIFIERS:
            if token in _ACCESS and index + 1 < len(words) and words[index + 1] == "(":
                index = _after_setter_group(words, index + 1)
                previous = ")"
                continue
            modifiers.add(token)
            previous = token
            index += 1
            continue
        if is_word and token in ("var", "func", "subscript"):
            location = _location(masked, root, path, position)
            if token == "subscript":
                members.append(Member("subscript", frozenset(modifiers), location))
                index += 1
            elif index + 1 < len(words):
                members.append(Member(words[index + 1], frozenset(modifiers), location))
                index += 2
            else:
                index += 1
            modifiers = set()
            previous = token
            continue
        modifiers = set()
        previous = token
        index += 1
    return members


def _location(masked: str, root: Path, path: Path, position: int) -> str:
    line = masked.count("\n", 0, position) + 1
    return f"{path.relative_to(root).as_posix()}:{line}"


def _load_classes(root: Path) -> tuple[dict[str, ClassDecl], list[str]]:
    """Locate each class header and read its body; return the classes and the problems."""
    found: dict[str, list[ClassDecl]] = {name: [] for name in CLASS_NAMES}
    for path in _swift_files(root):
        masked = mask(path.read_text(encoding="utf-8"))
        for name in CLASS_NAMES:
            for header in _HEADER[name].finditer(masked):
                open_brace = masked.index("{", header.start())
                close_brace = _matching_brace(masked, open_brace)
                location = _location(masked, root, path, header.start())
                members = tuple(_members(masked, path, root, open_brace + 1, close_brace))
                found[name].append(ClassDecl(name, location, members))
    classes: dict[str, ClassDecl] = {}
    problems: list[str] = []
    for name in CLASS_NAMES:
        declarations = found[name]
        if len(declarations) == 1:
            classes[name] = declarations[0]
        elif not declarations:
            problems.append(f"{SOURCE_DIR}: no `open class {name}` declaration found")
        else:
            where = ", ".join(declaration.location for declaration in declarations)
            problems.append(
                f"{SOURCE_DIR}: {len(declarations)} `open class {name}` declarations: {where}"
            )
    return classes, problems


def _matching_brace(masked: str, open_brace: int) -> int:
    depth = 0
    for match in re.finditer(r"[{}]", masked[open_brace:]):
        depth += 1 if match.group() == "{" else -1
        if depth == 0:
            return open_brace + match.start()
    raise ValueError("unbalanced braces in a Swift class body")


def _swift_files(root: Path) -> Iterator[Path]:
    source = root / SOURCE_DIR
    if not source.is_dir():
        return
    for path in sorted(source.rglob("*.swift")):
        if ".build" not in path.relative_to(root).parts and path.is_file():
            yield path


def findings(root: Path) -> list[str]:
    """Return one line per decorator member that is inherited without a reason."""
    classes, problems = _load_classes(root)
    result = list(problems)
    for decorator, layers in DECORATORS.items():
        if any(name not in classes for name in (decorator, *layers)):
            continue
        decorated = classes[decorator]
        overridden = {member.name for member in decorated.members if "override" in member.modifiers}
        inherited: dict[str, tuple[Member, str]] = {}
        for layer in layers:
            for member in classes[layer].members:
                if member.overridable:
                    inherited[member.name] = (member, layer)
        allowed = ALLOWLIST.get(decorator, {})
        for name, (member, layer) in sorted(inherited.items()):
            if name not in overridden and name not in allowed:
                result.append(
                    f"{member.location}: {decorator} inherits {layer} member '{name}' "
                    "without an override or an ALLOWLIST entry"
                )
        for name in sorted(allowed):
            if name not in inherited:
                result.append(
                    f"{decorated.location}: ALLOWLIST entry '{name}' for {decorator} "
                    f"names no overridable member of {' or '.join(layers)}"
                )
    return result


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=DEFAULT_ROOT)
    args = parser.parse_args(argv)
    found = findings(args.root)
    if not found:
        print("OK: every inherited Swift base member is overridden or allowlisted in its decorator")
        return 0
    for finding in found:
        print(finding)
    print(
        f"FAIL: {len(found)} finding(s). Override each inherited member in the forwarding "
        "decorator, or add a reviewed entry to ALLOWLIST in this script (#1933).",
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    sys.exit(main())
