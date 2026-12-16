from __future__ import annotations

import shutil
from pathlib import Path

import pytest
from scripts.docs import naming

ROOT = Path(__file__).resolve().parents[2]


def _copy_inputs(tmp_path: Path) -> Path:
    for path in (naming.SOURCE, naming.PAGE):
        (tmp_path / path).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / path, tmp_path / path)
    for pattern in (
        "langs/csharp/src/*/PublicAPI.*.txt",
        "langs/csharp/src/*/PublicAPI/*/PublicAPI.*.txt",
        "langs/python/api/vmx.api.txt",
        "langs/typescript/api/vmx.api.txt",
        "langs/swift/Sources/**/*.swift",
        "langs/rust/src/**/*.rs",
    ):
        for source in ROOT.glob(pattern):
            target = tmp_path / source.relative_to(ROOT)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, target)
    return tmp_path


def test_repository_tables_and_symbols_are_current() -> None:
    assert naming.check(ROOT) == []


def test_source_covers_every_table_row() -> None:
    entries = naming.load_entries(ROOT)
    counts = {table: sum(entry["table"] == table for entry in entries) for table in naming.HEADERS}
    assert counts == {"7.7.1": 8, "7.7.2": 7, "7.7.3": 8}


def test_every_entry_names_all_five_flavors(tmp_path: Path) -> None:
    root = _copy_inputs(tmp_path)
    source = root / naming.SOURCE
    source.write_text(
        source.read_text(encoding="utf-8").replace('  rust: "`ComponentVm`"\n', "", 1),
        encoding="utf-8",
    )
    with pytest.raises(ValueError, match="lacks rust"):
        naming.load_entries(root)


def test_a_hand_edited_table_fails(tmp_path: Path) -> None:
    root = _copy_inputs(tmp_path)
    page = root / naming.PAGE
    page.write_text(
        page.read_text(encoding="utf-8").replace("`move_item`", "`move_to`", 1), encoding="utf-8"
    )
    assert any("table 7.7.2 differs" in problem for problem in naming.check(root))


@pytest.mark.parametrize(
    ("flavor", "listing", "name"),
    [
        ("csharp", "langs/csharp/src/VMx/PublicAPI.Shipped.txt", "RaiseCanExecuteChanged"),
        ("python", "langs/python/api/vmx.api.txt", "raise_can_execute_changed"),
        ("typescript", "langs/typescript/api/vmx.api.txt", "raiseCanExecuteChanged"),
        ("swift", "langs/swift/Sources", "raiseCanExecuteChanged"),
        ("rust", "langs/rust/src", "raise_can_execute_changed"),
    ],
)
def test_a_missing_symbol_fails(tmp_path: Path, flavor: str, listing: str, name: str) -> None:
    root = _copy_inputs(tmp_path)
    target = root / listing
    files = [target] if target.is_file() else [*target.rglob("*.swift"), *target.rglob("*.rs")]
    for path in files:
        path.write_text(
            path.read_text(encoding="utf-8").replace(name, "renamed_symbol"), encoding="utf-8"
        )
    problems = naming.check(root)
    assert (
        f"{naming.SOURCE}: Command requery / {flavor}: `{name}` is not in the public API"
        in problems
    )
