"""tools/README.md names every script and module in tools/ (#1736)."""

from pathlib import Path

_TOOLS = Path(__file__).resolve().parents[1]


def _entries() -> list[Path]:
    # Skip the README itself and cache folders, such as __pycache__ and .pytest_cache.
    return [
        path
        for path in sorted(_TOOLS.iterdir())
        if path.name != "README.md" and not path.name.startswith((".", "__"))
    ]


def test_every_tools_entry_is_named_in_the_readme() -> None:
    readme = (_TOOLS / "README.md").read_text(encoding="utf-8")

    missing = []
    for path in _entries():
        if path.is_dir():
            named = f"{path.name}/" in readme
        else:
            named = f"`{path.name}`" in readme
        if not named:
            missing.append(path.name)

    assert not missing, f"tools/README.md does not name: {', '.join(missing)}"
