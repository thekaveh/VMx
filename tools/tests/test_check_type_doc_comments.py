from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools/check-type-doc-comments.py"
SPEC = importlib.util.spec_from_file_location("check_type_doc_comments", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
MODULE = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = MODULE
SPEC.loader.exec_module(MODULE)


def test_typescript_class_with_jsdoc_passes_and_bare_class_fails() -> None:
    source = "/** A documented view-model. */\nexport class A {}\n\nexport abstract class B {}\n"

    assert MODULE.missing_doc_comments(source, "typescript") == [(4, "B")]


def test_typescript_decorator_may_sit_between_comment_and_class() -> None:
    source = "/**\n * Documented.\n */\n@sealed\nexport class A {}\n"

    assert MODULE.missing_doc_comments(source, "typescript") == []


def test_swift_line_comment_header_is_not_a_doc_comment() -> None:
    source = (
        "// File header.\n\npublic final class A {}\n"
        "/// Documented.\n@MainActor\npublic struct B {}\n"
    )

    assert MODULE.missing_doc_comments(source, "swift") == [(3, "A")]


def test_main_fails_when_a_type_has_no_doc_comment(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    (tmp_path / "a.ts").write_text("export class A {}\n", encoding="utf-8")
    monkeypatch.setattr(MODULE, "ROOT", tmp_path)
    monkeypatch.setitem(MODULE.SOURCES, "typescript", (tmp_path, "*.ts"))

    assert MODULE.main(["--flavor", "typescript"]) == 1


def test_typescript_plain_block_comment_is_not_a_doc_comment() -> None:
    directive = "/* eslint-disable-next-line max-classes-per-file */\nexport class A {}\n"
    plain = "/*\n * plain\n */\nexport class B {}\n"
    empty = "/**/\nexport class C {}\n"

    assert MODULE.missing_doc_comments(directive, "typescript") == [(2, "A")]
    assert MODULE.missing_doc_comments(plain, "typescript") == [(4, "B")]
    assert MODULE.missing_doc_comments(empty, "typescript") == [(2, "C")]
