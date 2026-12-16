from __future__ import annotations

import html
import json
import os
import re
import textwrap
import time
from html.parser import HTMLParser
from pathlib import Path

import pytest
import yaml
from markdown_it import MarkdownIt
from scripts.docs import build_docs, check_docs
from scripts.docs.check_docs import (
    LINK_CHECK_ROOTS,
    _check_descendant_heading_numbers,
    check,
    check_canonical_links,
    check_generated_html_links,
    check_generated_wiki_links,
    check_heading_case,
    check_historical_audits,
    check_package_readme_links,
    check_professional_markdown,
    check_raw_html_headings,
    check_self_containment,
    check_table_code_pipes,
)
from scripts.docs.links import find_html_link_attributes, find_links, is_forbidden
from scripts.docs.manifest import load_manifest, parse_manifest
from scripts.docs.transforms import build_source_map, rewrite_for_surface

ROOT = Path(__file__).resolve().parents[2]


class _StartTagCollector(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.attributes: list[list[tuple[str, str | None]]] = []

    def handle_starttag(
        self,
        _tag: str,
        attrs: list[tuple[str, str | None]],
    ) -> None:
        self.attributes.append(attrs)


def test_descendant_heading_numbers_require_hierarchy_and_sequence() -> None:
    valid = """# 5.2. Page

## 5.2.1. First

### 5.2.1.1. Detail

## 5.2.2. Second
"""
    assert _check_descendant_heading_numbers(valid, "5.2", Path("page.md")) == []

    invalid = """# 5.2. Page

## 5.2.2. Skipped first section

#### 5.2.2.1.1. Missing H3 parent
"""
    findings = _check_descendant_heading_numbers(invalid, "5.2", Path("page.md"))
    assert any("expected heading number '5.2.1.'" in item.message for item in findings)
    assert any("skips its H3 parent" in item.message for item in findings)


def test_descendant_heading_numbers_ignore_fenced_code() -> None:
    markdown = """# 3.1. Page

## 3.1.1. Real

```markdown
## Not a real heading
```
"""
    assert _check_descendant_heading_numbers(markdown, "3.1", Path("page.md")) == []


def test_descendant_heading_numbers_respect_longer_and_container_fences() -> None:
    markdown = """# 3.1. Page

## 3.1.1. Real

````markdown
```
## Not a real heading
```
````

> ```markdown
> ## Also not a real heading
> ```
"""
    assert _check_descendant_heading_numbers(markdown, "3.1", Path("page.md")) == []


def test_manifest_loads_all_canonical_pages() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    sources = {section.source for section in manifest.pages()}
    content = {path.relative_to(ROOT) for path in (ROOT / "docs/content").rglob("*.md")}
    assert content <= sources


def test_source_maps_preserve_site_paths_and_flatten_wiki() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    site_map = build_source_map(manifest, "site")
    wiki_map = build_source_map(manifest, "wiki")

    assert site_map[Path("docs/content/index.md")] == Path("index.md")
    assert site_map[Path("docs/content/architecture/system-architecture.md")] == Path(
        "architecture/system-architecture.md"
    )
    assert wiki_map[Path("docs/content/index.md")] == Path("Home.md")
    assert wiki_map[Path("docs/content/architecture/system-architecture.md")].name.endswith(
        "System-Architecture.md"
    )


def test_forbidden_link_matrix_keeps_surfaces_self_contained() -> None:
    assert is_forbidden("https://github.com/thekaveh/VMx/blob/main/README.md", "site")
    assert is_forbidden("https://thekaveh.github.io/VMx/quickstart/", "wiki")
    assert is_forbidden("https://github.com/thekaveh/VMx/wiki", "repo")
    assert not is_forbidden("https://example.com/VMx", "site")
    assert not is_forbidden("https://thekaveh.github.io/VMx/quickstart/", "repo")


@pytest.mark.parametrize(
    "target",
    [
        "HTTPS://GITHUB.COM/thekaveh/VMx/wiki",
        "https://github.com/thekaveh/VMx%2Fwiki",
        "https://github.com/thekaveh/VMx&#x2F;wiki",
    ],
)
def test_surface_containment_normalizes_equivalent_url_spellings(target: str) -> None:
    assert is_forbidden(target, "repo")


def test_surface_containment_requires_a_repository_path_boundary() -> None:
    assert not is_forbidden("https://github.com/thekaveh/VMxOther/wiki", "repo")


def test_repo_self_containment_normalizes_markdown_and_html_targets(
    tmp_path: Path,
) -> None:
    readme = tmp_path / "README.md"
    readme.write_text(
        "[Wiki](HTTPS://GITHUB.COM/thekaveh/VMx/wiki)\n"
        '<a href="https://github.com/thekaveh/VMx&#x2F;wiki">Wiki</a>\n',
        encoding="utf-8",
    )

    findings = check_self_containment(tmp_path)

    assert len(findings) == 2
    assert all("forbidden repo-surface link" in item.message for item in findings)


def test_repo_self_containment_scans_current_facing_markdown(tmp_path: Path) -> None:
    example = tmp_path / "examples/example.md"
    example.parent.mkdir(parents=True)
    example.write_text(
        "[Wiki copy](https://github.com/thekaveh/VMx/wiki/Example).\n",
        encoding="utf-8",
    )

    findings = check_self_containment(tmp_path)

    assert len(findings) == 1
    assert "examples/example.md" in findings[0].message


def _site_page(tmp_path: Path, relative: str, text: str) -> None:
    page = tmp_path / "generated/site" / relative
    page.parent.mkdir(parents=True, exist_ok=True)
    page.write_text(text, encoding="utf-8")


def test_repo_readme_may_not_link_the_wiki(tmp_path: Path) -> None:
    readme = tmp_path / "packages/react/README.md"
    readme.parent.mkdir(parents=True)
    readme.write_text("[Wiki](https://github.com/thekaveh/VMx/wiki)\n", encoding="utf-8")

    findings = check_self_containment(tmp_path)

    assert [finding.message for finding in findings] == [
        "packages/react/README.md: forbidden repo-surface link https://github.com/thekaveh/VMx/wiki"
    ]


def test_docs_content_page_may_not_link_the_site(tmp_path: Path) -> None:
    guide = tmp_path / "docs/content/guide.md"
    guide.parent.mkdir(parents=True)
    guide.write_text("[Published](https://thekaveh.github.io/VMx/)\n", encoding="utf-8")

    findings = check_self_containment(tmp_path)

    assert len(findings) == 1
    assert "docs/content page links the site" in findings[0].message


def test_repo_markdown_may_link_resolvable_site_pages(tmp_path: Path) -> None:
    _site_page(tmp_path, "index.md", "# VMx\n")
    _site_page(
        tmp_path,
        "examples/example.md",
        "# Example\n\n## 7.4.3 Serviced collections\n",
    )
    example = tmp_path / "examples/example.md"
    example.parent.mkdir(parents=True, exist_ok=True)
    example.write_text(
        "[Home](https://thekaveh.github.io/VMx/)\n"
        "[Example](https://thekaveh.github.io/VMx/examples/example/)\n"
        "[Section](https://thekaveh.github.io/VMx/examples/example/#743-serviced-collections)\n",
        encoding="utf-8",
    )

    assert check_self_containment(tmp_path) == []
    assert check_canonical_links(tmp_path) == []


def test_canonical_links_reject_a_missing_site_page(tmp_path: Path) -> None:
    readme = tmp_path / "langs/python/README.md"
    readme.parent.mkdir(parents=True)
    readme.write_text("[Missing](https://thekaveh.github.io/VMx/missing/page/)\n", encoding="utf-8")

    findings = check_canonical_links(tmp_path)

    assert [finding.message for finding in findings] == [
        "langs/python/README.md: site page does not exist: "
        "https://thekaveh.github.io/VMx/missing/page/"
    ]


def test_canonical_links_reject_a_missing_site_heading(tmp_path: Path) -> None:
    _site_page(tmp_path, "examples/example.md", "# Example\n")
    readme = tmp_path / "packages/react/README.md"
    readme.parent.mkdir(parents=True)
    readme.write_text(
        "[Missing](https://thekaveh.github.io/VMx/examples/example/#missing)\n",
        encoding="utf-8",
    )

    findings = check_canonical_links(tmp_path)

    assert [finding.message for finding in findings] == [
        "packages/react/README.md: site heading fragment does not exist: "
        "https://thekaveh.github.io/VMx/examples/example/#missing"
    ]


def test_canonical_links_reject_site_style_directory_fallback(tmp_path: Path) -> None:
    content = tmp_path / "docs/content"
    content.mkdir(parents=True)
    (content / "guide.md").write_text("# 1. Guide\n", encoding="utf-8")
    (content / "index.md").write_text("[Guide](guide/)\n", encoding="utf-8")

    findings = check_canonical_links(tmp_path)

    assert [finding.message for finding in findings] == [
        "docs/content/index.md: target does not exist: guide/"
    ]


def test_canonical_link_check_rejects_missing_markdown_and_html_targets(
    tmp_path: Path,
) -> None:
    page = tmp_path / "docs/content/index.md"
    page.parent.mkdir(parents=True)
    page.write_text(
        '[Missing](quickstart.md)\n<a href="missing/">Missing route</a>\n'
        '```python\nvalue = Model[str]("cancel")\n```\n',
        encoding="utf-8",
    )

    findings = check_canonical_links(tmp_path)

    assert len(findings) == 2
    assert all("target does not exist" in finding.message for finding in findings)


def test_canonical_link_check_accepts_case_and_quote_variants_for_html_attributes(
    tmp_path: Path,
) -> None:
    page = tmp_path / "docs/content/index.md"
    page.parent.mkdir(parents=True)
    page.write_text(
        "<A HREF='missing.md'>Missing</A>\n"
        "<img SRC='missing.png'>\n"
        "<a href=also-missing.md>Missing</a>\n",
        encoding="utf-8",
    )

    findings = check_canonical_links(tmp_path)

    assert len(findings) == 3
    assert all("target does not exist" in finding.message for finding in findings)


def test_canonical_link_check_rejects_missing_heading_fragment(tmp_path: Path) -> None:
    content = tmp_path / "docs/content"
    content.mkdir(parents=True)
    (content / "index.md").write_text(
        "[Precise section](target.md#missing-section)\n", encoding="utf-8"
    )
    (content / "target.md").write_text("# Target\n\n## 1. Existing Section\n", encoding="utf-8")

    findings = check_canonical_links(tmp_path)

    assert len(findings) == 1
    assert "heading fragment does not exist" in findings[0].message


def test_canonical_link_check_rejects_missing_target_in_root_readme(tmp_path: Path) -> None:
    (tmp_path / "README.md").write_text("[Missing](missing.md)\n", encoding="utf-8")

    findings = check_canonical_links(tmp_path)

    assert [finding.message for finding in findings] == [
        "README.md: target does not exist: missing.md"
    ]


def test_canonical_link_check_rejects_missing_fragment_outside_docs_content(
    tmp_path: Path,
) -> None:
    (tmp_path / "CONTRIBUTING.md").write_text("# Contributing\n\n## Setup\n", encoding="utf-8")
    readme = tmp_path / "langs/x/README.md"
    readme.parent.mkdir(parents=True)
    readme.write_text("[Contributing](../../CONTRIBUTING.md#missing)\n", encoding="utf-8")

    findings = check_canonical_links(tmp_path)

    assert [finding.message for finding in findings] == [
        "langs/x/README.md: heading fragment does not exist: ../../CONTRIBUTING.md#missing"
    ]


def test_reference_style_links_outside_docs_content_are_not_rejected(
    tmp_path: Path,
) -> None:
    (tmp_path / "CODE_OF_CONDUCT.md").write_text(
        "See the [covenant][cc].\n\n[cc]: https://www.contributor-covenant.org/\n",
        encoding="utf-8",
    )

    assert check_canonical_links(tmp_path) == []


def _repository_link_fixture(tmp_path: Path) -> Path:
    content = tmp_path / "docs/content"
    content.mkdir(parents=True)
    (content / "guide.md").write_text("# Guide\n\n## 1. Setup\n", encoding="utf-8")
    return content


def test_repository_url_link_accepts_existing_target_and_heading(tmp_path: Path) -> None:
    _repository_link_fixture(tmp_path)
    (tmp_path / "README.md").write_text(
        "[Setup](https://github.com/thekaveh/VMx/blob/main/docs/content/guide.md#1-setup)\n"
        "[Tree](https://github.com/thekaveh/VMx/tree/main/docs/content)\n"
        "[Raw](https://raw.githubusercontent.com/thekaveh/VMx/main/docs/content/guide.md)\n",
        encoding="utf-8",
    )

    assert check_canonical_links(tmp_path) == []


def test_repository_url_link_rejects_absent_path(tmp_path: Path) -> None:
    _repository_link_fixture(tmp_path)
    (tmp_path / "README.md").write_text(
        "[Gone](https://github.com/thekaveh/VMx/blob/main/docs/content/removed.md)\n",
        encoding="utf-8",
    )

    findings = check_canonical_links(tmp_path)

    assert [finding.message for finding in findings] == [
        "README.md: target does not exist: "
        "https://github.com/thekaveh/VMx/blob/main/docs/content/removed.md"
    ]


def test_repository_url_link_rejects_wrong_letter_case(tmp_path: Path) -> None:
    _repository_link_fixture(tmp_path)
    (tmp_path / "README.md").write_text(
        "[Case](https://github.com/thekaveh/VMx/blob/main/docs/Content/guide.md)\n",
        encoding="utf-8",
    )

    findings = check_canonical_links(tmp_path)

    assert len(findings) == 1
    assert "target does not exist" in findings[0].message


def test_repository_url_markdown_fragment_must_match_a_heading(tmp_path: Path) -> None:
    _repository_link_fixture(tmp_path)
    (tmp_path / "README.md").write_text(
        "[Gone](https://github.com/thekaveh/VMx/blob/main/docs/content/guide.md#2-missing)\n",
        encoding="utf-8",
    )

    findings = check_canonical_links(tmp_path)

    assert [finding.message for finding in findings] == [
        "README.md: heading fragment does not exist: "
        "https://github.com/thekaveh/VMx/blob/main/docs/content/guide.md#2-missing"
    ]


def test_repository_url_to_a_vmx_git_path_is_reported(tmp_path: Path) -> None:
    (tmp_path / "README.md").write_text(
        "[Clone](https://github.com/thekaveh/VMx.git/blob/main/README.md)\n",
        encoding="utf-8",
    )

    findings = check_canonical_links(tmp_path)

    assert len(findings) == 1
    assert "VMx.git path" in findings[0].message


def test_github_heading_anchors_match_github_rendering(tmp_path: Path) -> None:
    page = tmp_path / "docs/content/anchors.md"
    page.parent.mkdir(parents=True)
    page.write_text(
        "### 8.2.2.1. Python Console hello_vmx\n\n"
        "### 2.1 The `ICompositeVM<VM>` contract\n\n"
        "### 3.1 `select_component(vm)` / `deselect_component(vm)`\n",
        encoding="utf-8",
    )

    anchors = check_docs._heading_anchors(page)

    assert {
        "8221-python-console-hello_vmx",
        "21-the-icompositevmvm-contract",
        "31-select_componentvm--deselect_componentvm",
    } <= anchors


@pytest.mark.parametrize(
    ("heading", "github_id"),
    [
        ("5.4. Lifecycle & Messaging", "54-lifecycle--messaging"),
        ("3.2.3. Build A `ComponentVM<UserModel>`", "323-build-a-componentvmusermodel"),
        ("8.2.2.1. Python Console hello_vmx", "8221-python-console-hello_vmx"),
    ],
)
def test_github_heading_slug_matches_github_id(heading: str, github_id: str) -> None:
    assert check_docs._github_heading_slug(heading) == github_id


def test_package_readme_sources_require_absolute_https_links(tmp_path: Path) -> None:
    readme = tmp_path / "langs/python/README.md"
    readme.parent.mkdir(parents=True)
    readme.write_text(
        "# vmx\n\n[Guide](docs/guide.md)\n\n![Logo](assets/logo.png)\n",
        encoding="utf-8",
    )

    findings = check_package_readme_links(tmp_path)

    assert [finding.message for finding in findings] == [
        "langs/python/README.md: package README link must be an absolute https URL: docs/guide.md",
        "langs/python/README.md: package README image must be an absolute https URL: "
        "assets/logo.png",
    ]


def test_package_readme_sources_allow_absolute_and_same_page_links(tmp_path: Path) -> None:
    readme = tmp_path / "langs/python/README.md"
    readme.parent.mkdir(parents=True)
    readme.write_text(
        "# vmx\n\n[Top](#vmx)\n\n"
        "[Guide](https://github.com/thekaveh/VMx/blob/main/CONTRIBUTING.md)\n",
        encoding="utf-8",
    )

    assert check_package_readme_links(tmp_path) == []


def test_link_scan_covers_root_and_link_checked_roots_without_excluded_folders(
    tmp_path: Path,
) -> None:
    expected: list[Path] = [tmp_path / "AGENTS.md"]
    (tmp_path / "AGENTS.md").write_text("# Agents\n", encoding="utf-8")
    for root in LINK_CHECK_ROOTS:
        page = tmp_path / root / "nested/guide.md"
        page.parent.mkdir(parents=True, exist_ok=True)
        page.write_text("# Guide\n", encoding="utf-8")
        expected.append(page)
    excluded = tmp_path / "langs/python/.venv/lib/readme.md"
    excluded.parent.mkdir(parents=True)
    excluded.write_text("# Vendored\n", encoding="utf-8")

    scanned = check_docs._scan_link_checked_markdown(tmp_path)

    assert scanned == sorted(expected)
    assert excluded not in scanned


def _workflow_glob_matches(pattern: str, path: str) -> bool:
    """Match a GitHub Actions path filter: `**` crosses folders, `*` does not."""
    regex = ""
    index = 0
    while index < len(pattern):
        if pattern.startswith("**/", index):
            regex += "(?:.*/)?"
            index += 3
        elif pattern.startswith("**", index):
            regex += ".*"
            index += 2
        elif pattern[index] == "*":
            regex += "[^/]*"
            index += 1
        else:
            regex += re.escape(pattern[index])
            index += 1
    return re.fullmatch(regex, path) is not None


def test_docs_workflow_push_filter_covers_every_link_checked_root() -> None:
    workflow = yaml.safe_load((ROOT / ".github/workflows/docs.yml").read_text(encoding="utf-8"))
    push_paths = workflow[True]["push"]["paths"]
    samples = ["AGENTS.md", *(f"{root}/nested/guide.md" for root in LINK_CHECK_ROOTS)]

    for sample in samples:
        assert any(_workflow_glob_matches(pattern, sample) for pattern in push_paths), sample


def test_surface_rewrite_preserves_cross_page_and_local_fragments() -> None:
    source_map = {
        Path("docs/content/source.md"): Path("guide/source.md"),
        Path("docs/maintenance/ledger.md"): Path("maintenance/ledger.md"),
    }
    markdown = "[Ledger](../maintenance/ledger.md#precise-section) [Local](#local-section)"

    site = rewrite_for_surface(
        markdown,
        surface="site",
        current_source=Path("docs/content/source.md"),
        current_output=Path("guide/source.md"),
        source_map=source_map,
        repo_root=ROOT,
    )
    wiki = rewrite_for_surface(
        markdown,
        surface="wiki",
        current_source=Path("docs/content/source.md"),
        current_output=Path("Source.md"),
        source_map=source_map,
        repo_root=ROOT,
    )

    assert site == ("[Ledger](../maintenance/ledger.md#precise-section) [Local](#local-section)")
    assert wiki == "[[Ledger|ledger#precise-section]] [Local](#local-section)"


def test_generated_wiki_link_check_rejects_malformed_and_missing_targets(
    tmp_path: Path,
) -> None:
    wiki = tmp_path / "generated/wiki"
    wiki.mkdir(parents=True)
    (wiki / "Home.md").write_text(
        "[[Good|Existing]]\n[[Missing|Absent]]\n[Broken|Existing]]\n",
        encoding="utf-8",
    )
    (wiki / "Existing.md").write_text("# Existing\n", encoding="utf-8")

    findings = check_generated_wiki_links(tmp_path)

    assert len(findings) == 2
    assert any("malformed wiki link" in finding.message for finding in findings)
    assert any("wiki target does not exist: Absent" in finding.message for finding in findings)


def test_generated_wiki_link_check_rejects_table_row_and_code_label_aliases(
    tmp_path: Path,
) -> None:
    wiki = tmp_path / "generated/wiki"
    wiki.mkdir(parents=True)
    (wiki / "Home.md").write_text(
        "[[Good|Existing]] in a paragraph\n| Row | [[Row|Existing]] |\n[[`code`|Existing]]\n",
        encoding="utf-8",
    )
    (wiki / "Existing.md").write_text("# Existing\n", encoding="utf-8")

    findings = check_generated_wiki_links(tmp_path)

    assert len(findings) == 2
    assert any("table row" in finding.message for finding in findings)
    assert any("code-span label" in finding.message for finding in findings)


def test_generated_wiki_link_check_reports_one_table_row_finding_per_line(
    tmp_path: Path,
) -> None:
    wiki = tmp_path / "generated/wiki"
    wiki.mkdir(parents=True)
    (wiki / "Home.md").write_text(
        "| [[A|Existing]] | [[B|Existing]] |\n",
        encoding="utf-8",
    )
    (wiki / "Existing.md").write_text("# Existing\n", encoding="utf-8")

    findings = check_generated_wiki_links(tmp_path)

    assert len(findings) == 1
    assert "table row" in findings[0].message


def test_generated_wiki_link_check_rejects_table_row_without_leading_pipe(
    tmp_path: Path,
) -> None:
    wiki = tmp_path / "generated/wiki"
    wiki.mkdir(parents=True)
    (wiki / "Home.md").write_text(
        "| Name | Page |\n| --- | --- |\nCommand | [[Label|Existing]]\n\n"
        "[[Good|Existing]] in a paragraph\n",
        encoding="utf-8",
    )
    (wiki / "Existing.md").write_text("# Existing\n", encoding="utf-8")

    findings = check_generated_wiki_links(tmp_path)

    assert len(findings) == 1
    assert "table row" in findings[0].message
    assert "Home.md:3:" in findings[0].message


@pytest.mark.parametrize(
    "definition",
    [
        "[guide]: missing.md",
        "> [guide]: missing.md",
        "- item\n\n  [guide]: missing.md",
    ],
)
def test_reference_style_links_are_rejected_in_canonical_and_wiki_docs(
    tmp_path: Path,
    definition: str,
) -> None:
    canonical = tmp_path / "docs/content/index.md"
    canonical.parent.mkdir(parents=True)
    canonical.write_text(f"[Guide][guide]\n\n{definition}\n", encoding="utf-8")
    wiki = tmp_path / "generated/wiki/Home.md"
    wiki.parent.mkdir(parents=True)
    wiki.write_text(f"[Guide][guide]\n\n{definition}\n", encoding="utf-8")

    canonical_findings = check_canonical_links(tmp_path)
    wiki_findings = check_generated_wiki_links(tmp_path)

    assert any(
        "reference-style links are unsupported" in item.message for item in canonical_findings
    )
    assert any("unsupported reference-style link" in item.message for item in wiki_findings)


def test_canonical_docs_reject_raw_html_heading_elements(tmp_path: Path) -> None:
    page = tmp_path / "docs/content/index.md"
    page.parent.mkdir(parents=True)
    page.write_text("# 1. Page\n\n<h3>Skipped heading</h3>\n", encoding="utf-8")

    findings = check_raw_html_headings(tmp_path)

    assert len(findings) == 1
    assert "raw HTML heading" in findings[0].message


def test_canonical_landing_allows_exact_centered_h1(tmp_path: Path) -> None:
    page = tmp_path / "docs/content/index.md"
    page.parent.mkdir(parents=True)
    page.write_text('<h1 align="center">1. VMx</h1>\n', encoding="utf-8")

    assert check_raw_html_headings(tmp_path) == []


def test_repo_surface_markdown_rejects_decorative_status_icons(tmp_path: Path) -> None:
    (tmp_path / "README.md").write_text("Supported: ✓\n", encoding="utf-8")

    findings = check_professional_markdown(tmp_path)

    assert len(findings) == 1
    assert "decorative status icon" in findings[0].message


def test_historical_audits_require_notice_and_index_entry(tmp_path: Path) -> None:
    audit = tmp_path / "docs/audit"
    audit.mkdir(parents=True)
    (audit / "README.md").write_text("# Audit archive\n", encoding="utf-8")
    (audit / "old-report.md").write_text("# Old report\n", encoding="utf-8")

    findings = check_historical_audits(tmp_path)

    assert len(findings) == 2
    assert any("historical audit notice is missing" in item.message for item in findings)
    assert any("not listed" in item.message for item in findings)


def test_wiki_rewrite_maps_relative_html_routes_to_manifest_pages() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "wiki")

    rewritten = rewrite_for_surface(
        '<a href="getting-started/">Quickstart</a>',
        surface="wiki",
        current_source=Path("docs/content/index.md"),
        current_output=Path("Home.md"),
        source_map=source_map,
    )

    assert 'href="/thekaveh/VMx/wiki/Quickstart"' in rewritten


@pytest.mark.parametrize(
    ("source", "target", "expected"),
    [
        (
            "docs/content/installation.md",
            "index.md?mode=full#home",
            "../?mode=full#home",
        ),
        (
            "docs/content/architecture/system-architecture.md",
            "index.md#map",
            "../#map",
        ),
        ("docs/content/architecture/index.md", "index.md#map", "#map"),
        (
            "docs/content/installation.md",
            "getting-started/index.md",
            "../getting-started/",
        ),
        (
            "docs/content/architecture/system-architecture.md",
            "../getting-started/index.md",
            "../../getting-started/",
        ),
    ],
)
def test_site_rewrite_maps_index_html_links_to_directory_routes(
    source: str,
    target: str,
    expected: str,
) -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "site")
    current_source = Path(source)

    rewritten = rewrite_for_surface(
        f"<a href='{target}'>Target</a>",
        surface="site",
        current_source=current_source,
        current_output=source_map[current_source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == f"<a href='{expected}'>Target</a>"


def test_site_rewrite_maps_same_directory_html_markdown_link_to_sibling_route() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    site_map = build_source_map(manifest, "site")
    wiki_map = build_source_map(manifest, "wiki")
    link = '<a href="notes-workspace-vm-layer.md">VM layer</a>'
    source = Path("docs/content/examples/notes-workspace.md")

    site = rewrite_for_surface(
        link,
        surface="site",
        current_source=source,
        current_output=site_map[source],
        source_map=site_map,
        repo_root=ROOT,
    )
    wiki = rewrite_for_surface(
        link,
        surface="wiki",
        current_source=source,
        current_output=wiki_map[source],
        source_map=wiki_map,
        repo_root=ROOT,
    )

    assert site == '<a href="../notes-workspace-vm-layer/">VM layer</a>'
    assert wiki == '<a href="/thekaveh/VMx/wiki/VM-Layer-Map">VM layer</a>'


def test_html_rewrite_accepts_case_and_quote_variants() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "site")
    source = Path("docs/content/examples/notes-workspace.md")

    rewritten = rewrite_for_surface(
        "<A HREF='notes-workspace-vm-layer.md#details'>VM layer</A>",
        surface="site",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == "<A HREF='../notes-workspace-vm-layer/#details'>VM layer</A>"


def test_html_rewrite_supports_unquoted_attributes_and_preserves_code_and_comments() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "site")
    source = Path("docs/content/examples/notes-workspace.md")
    markdown = (
        "<a href=notes-workspace-vm-layer.md>Actual</a>\n\n"
        '`<a href="notes-workspace-vm-layer.md">inline</a>`\n\n'
        '```html\n<a href="notes-workspace-vm-layer.md">fenced</a>\n```\n\n'
        '    <a href="notes-workspace-vm-layer.md">indented</a>\n\n'
        '<!-- <a href="notes-workspace-vm-layer.md">commented</a> -->\n'
    )

    rewritten = rewrite_for_surface(
        markdown,
        surface="site",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten.startswith('<a href="../notes-workspace-vm-layer/">Actual</a>')
    assert '`<a href="notes-workspace-vm-layer.md">inline</a>`' in rewritten
    assert '```html\n<a href="notes-workspace-vm-layer.md">fenced</a>\n```' in rewritten
    assert '    <a href="notes-workspace-vm-layer.md">indented</a>' in rewritten
    assert '<!-- <a href="notes-workspace-vm-layer.md">commented</a> -->' in rewritten


def test_markdown_rewrite_preserves_links_and_generic_calls_inside_commonmark_code() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "wiki")
    source = Path("docs/content/flavors/python.md")
    markdown = (
        "[Quickstart](../getting-started/index.md)\n\n"
        "```python\n"
        "ServicedObservableCollection[Note](hub)\n"
        "```\n\n"
        "- ~~~~swift\n"
        '  ModalVM[str]("cancel")\n'
        "  ~~~~\n\n"
        '<a title="[Attribute](../installation.md)" '
        'href="../getting-started/index.md">HTML</a>\n'
    )

    rewritten = rewrite_for_surface(
        markdown,
        surface="wiki",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert "ServicedObservableCollection[Note](hub)" in rewritten
    assert 'ModalVM[str]("cancel")' in rewritten
    assert 'title="[Attribute](../installation.md)"' in rewritten
    assert 'href="/thekaveh/VMx/wiki/Quickstart"' in rewritten
    assert "[[Quickstart|Quickstart]]" in rewritten


def test_site_markdown_rewrite_keeps_generic_calls_inside_commonmark_code() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "site")
    source = Path("docs/content/flavors/python.md")
    markdown = (
        "```python\n"
        "ServicedObservableCollection[Note](hub)\n"
        "```\n\n"
        "- ~~~~swift\n"
        '  ModalVM[str]("cancel")\n'
        "  ~~~~\n"
    )

    rewritten = rewrite_for_surface(
        markdown,
        surface="site",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == markdown


@pytest.mark.parametrize(
    ("quote", "encoded", "expected"),
    [
        (
            '"',
            "notes-workspace-vm-layer.md?x=1&amp;y=&quot;two&quot;#details",
            "../notes-workspace-vm-layer/?x=1&amp;y=&quot;two&quot;#details",
        ),
        (
            "'",
            "notes-workspace-vm-layer.md?x=&#39;two&#39;&amp;y=1#details",
            "../notes-workspace-vm-layer/?x=&#x27;two&#x27;&amp;y=1#details",
        ),
    ],
)
def test_html_rewrite_escapes_decoded_attribute_delimiters(
    quote: str,
    encoded: str,
    expected: str,
) -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "site")
    source = Path("docs/content/examples/notes-workspace.md")

    rewritten = rewrite_for_surface(
        f"<a href={quote}{encoded}{quote}>Target</a>",
        surface="site",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    attributes = find_html_link_attributes(rewritten)
    assert len(attributes) == 1
    assert attributes[0].target == expected


@pytest.mark.parametrize("entity", ["&#32;", "&#9;", "&#10;", "&#61;", "&#96;"])
def test_html_rewrite_quotes_unquoted_attributes_after_entity_decoding(
    entity: str,
) -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "site")
    source = Path("docs/content/examples/notes-workspace.md")
    target = f"notes-workspace-vm-layer.md?x{entity}tail"

    rewritten = rewrite_for_surface(
        f"<a href={target}>Target</a>",
        surface="site",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )
    parser = _StartTagCollector()
    parser.feed(rewritten)

    assert len(parser.attributes) == 1
    assert parser.attributes[0] == [
        ("href", f"../notes-workspace-vm-layer/?x{html.unescape(entity)}tail")
    ]


def test_html_attribute_scanner_ignores_non_html_contexts() -> None:
    markdown = (
        "<a href=actual.md>Actual</a>\n"
        '<a title="`code`" href="backtick-attribute.md">Backtick</a>\n'
        '<a data-x="``code``" href="multi-backtick-attribute.md">Multi</a>\n'
        r'\<a href="escaped-tag.md">Escaped tag</a>'
        "\n"
        r'\\<a href="even-backslash-tag.md">Even tag</a>'
        "\n"
        "`<a href='inline.md'>Inline</a>`\n"
        "```\n<img src='fenced.png'>\n```\n"
        "- ```html\n"
        "  <a href='list-fenced.md'>List fenced</a>\n"
        "  ```\n"
        "> ```html\n"
        "> <a href='quoted-fenced.md'>Quoted fenced</a>\n"
        "> ```\n"
        "````\n"
        "<a href='long-fenced.md'>Long fenced</a>\n"
        "    ```\n"
        "<a href='still-fenced.md'>Still fenced</a>\n"
        "````\n"
        "    <a href='indented.md'>Indented</a>\n"
        "<!-- <a href='commented.md'>Commented</a> -->\n"
        "<script>const example = \"<a href='script-text.md'>Text</a>\";</script>\n"
        "<pre><a href='pre-text.md'>Text</a></pre>\n"
    )

    attributes = find_html_link_attributes(markdown)

    assert [(attribute.attribute.lower(), attribute.target) for attribute in attributes] == [
        ("href", "actual.md"),
        ("href", "backtick-attribute.md"),
        ("href", "multi-backtick-attribute.md"),
        ("href", "even-backslash-tag.md"),
        ("href", "pre-text.md"),
    ]


def test_self_containment_checks_raw_html_attributes(tmp_path: Path) -> None:
    (tmp_path / "README.md").write_text(
        "<A HREF='https://github.com/thekaveh/VMx/wiki'>Wiki</A>\n",
        encoding="utf-8",
    )

    findings = check_self_containment(tmp_path)

    assert len(findings) == 1
    assert "forbidden repo-surface link" in findings[0].message


def test_self_containment_ignores_html_like_code_and_comments(tmp_path: Path) -> None:
    forbidden = "https://github.com/thekaveh/VMx/wiki"
    (tmp_path / "README.md").write_text(
        f"`<a href='{forbidden}'>Inline</a>`\n"
        f"```\n<img src='{forbidden}'>\n```\n"
        f"    <a href='{forbidden}'>Indented</a>\n"
        f"<!-- <a href='{forbidden}'>Commented</a> -->\n",
        encoding="utf-8",
    )

    assert check_self_containment(tmp_path) == []


def test_generated_html_link_check_validates_routes_assets_and_fragments(
    tmp_path: Path,
) -> None:
    site = tmp_path / "generated/site"
    wiki = tmp_path / "generated/wiki"
    (site / "guide").mkdir(parents=True)
    (site / "assets").mkdir()
    wiki.mkdir(parents=True)
    (site / "guide/source.md").write_text(
        "<a href='../target/#existing'>Good</a>\n"
        "<a HREF='../target/#missing'>Bad fragment</a>\n"
        "<a href='../absent/'>Bad route</a>\n"
        "<img SRC='../../assets/one.svg'>\n",
        encoding="utf-8",
    )
    (site / "guide/target.md").write_text("# Target\n\n## Existing\n", encoding="utf-8")
    (site / "assets/one.svg").write_text("<svg></svg>\n", encoding="utf-8")
    (wiki / "Source.md").write_text(
        "<a href='Target#existing'>Good</a>\n"
        "<a HREF='Target#missing'>Bad fragment</a>\n"
        "<a href='../../README.md'>Traversal</a>\n"
        "<a href='/etc/hosts'>Absolute</a>\n",
        encoding="utf-8",
    )
    (wiki / "Target.md").write_text("# Target\n\n## Existing\n", encoding="utf-8")

    findings = check_generated_html_links(tmp_path)

    assert len(findings) == 5
    assert sum("heading fragment does not exist" in item.message for item in findings) == 2
    assert sum("target does not exist" in item.message for item in findings) == 3


def test_generated_site_links_honor_deployment_base_and_decode_paths(
    tmp_path: Path,
) -> None:
    site = tmp_path / "generated/site"
    site.mkdir(parents=True)
    (tmp_path / "mkdocs.yml").write_text(
        "site_url: https://example.test/VMx/\n",
        encoding="utf-8",
    )
    (site / "index.md").write_text(
        "# Home\n\n"
        "<a href='/VMx/#home'>Base root</a>\n"
        "<a href='/VMx/installation/#install'>Base-prefixed</a>\n"
        "<a href='/installation/'>Outside base</a>\n"
        "<a href='getting%2Dstarted/?mode=full#start'>Encoded</a>\n"
        "<a href='/VMx/%2e%2e/secret/'>Traversal</a>\n"
        "<a href='/VMx/%00/'>NUL</a>\n"
        "<a href='/VMx/%1f/'>Control</a>\n",
        encoding="utf-8",
    )
    (site / "installation.md").write_text("# Install\n\n## Install\n", encoding="utf-8")
    (site / "getting-started.md").write_text(
        "# Getting started\n\n## Start\n",
        encoding="utf-8",
    )

    findings = check_generated_html_links(tmp_path)

    assert len(findings) == 4
    assert all("target does not exist" in item.message for item in findings)
    assert any("/installation/" in item.message for item in findings)
    assert any("%2e%2e" in item.message for item in findings)
    assert any("%00" in item.message for item in findings)
    assert any("%1f" in item.message for item in findings)


def test_markdown_link_scanner_does_not_cross_line_boundaries() -> None:
    markdown = "The interval is [0, count)\n\n[Composite](composite.md)\n"

    assert find_links(markdown) == [
        find_links("[Composite](composite.md)")[0],
    ]


def test_markdown_link_scanner_handles_large_unmatched_bracket_input_linearly() -> None:
    started = time.monotonic()

    assert find_links("[" * 10_000) == []

    assert time.monotonic() - started < 1.0


def test_markdown_link_scanner_bounds_nested_candidate_validation() -> None:
    markdown = "[" * 1_600 + "x" + "](guide.md)" * 1_600
    started = time.monotonic()

    links = find_links(markdown)

    assert links
    assert links[0].target == "guide.md"
    assert time.monotonic() - started < 3.0


def test_markdown_link_scanner_bounds_unclosed_angle_recovery() -> None:
    markdown = "[bad](<x " * 2_000 + "[Docs](guide.md)"
    started = time.monotonic()

    links = find_links(markdown)

    assert links[-1].target == "guide.md"
    assert time.monotonic() - started < 2.0


@pytest.mark.parametrize(
    "markdown",
    [
        "Prose (said 'hello\n\n[Docs](guide.md)",
        'Prose (said "hello\n\n[Docs](guide.md)',
        "Prose (<tag\n\n[Docs](guide.md)",
        "[bad]( 'unterminated\n\n[Docs](guide.md)",
        '[bad]( "unterminated\n\n[Docs](guide.md)',
        "[bad]( <unterminated\n\n[Docs](guide.md)",
        "[bad]( 'unterminated\n[Docs](guide.md)",
        '[bad]( "unterminated\n[Docs](guide.md)',
        "[bad]( <unterminated\n[Docs](guide.md)",
        "[bad](foo 'unclosed [Docs](guide.md)",
        '[bad](foo "unclosed [Docs](guide.md)',
        "[bad](<unclosed [Docs](guide.md)",
        "[bad](foo 'unclosed [Docs](guide.md 'title')",
        '[bad](foo "unclosed [Docs](guide.md "title")',
        "[bad](<unclosed [Docs](<guide.md>)",
    ],
)
def test_markdown_link_scanner_ignores_unmatched_prose_parentheses(
    markdown: str,
) -> None:
    assert [link.target for link in find_links(markdown)] == ["guide.md"]


@pytest.mark.parametrize(
    ("markdown", "label", "target"),
    [
        ("[Docs](<guide path.md>)", "Docs", "guide path.md"),
        ("[Docs](guide(and)more.md)", "Docs", "guide(and)more.md"),
        (r"[Docs](guide\)name.md)", "Docs", "guide)name.md"),
        ("[Docs](guide.md 'title')", "Docs", "guide.md"),
        ("[Docs](guide.md (title))", "Docs", "guide.md"),
        ('[Docs](guide.md "line one\nline two")', "Docs", "guide.md"),
        ('[Docs](guide.md "literal [Other](other.md) text")', "Docs", "guide.md"),
        ("[Docs](it's.md)", "Docs", "it's.md"),
        ('[Docs](say"hi.md)', "Docs", 'say"hi.md'),
        ("[Docs](foo'bar(baz).md)", "Docs", "foo'bar(baz).md"),
        ("[a [nested] label](guide.md)", "a [nested] label", "guide.md"),
    ],
)
def test_markdown_link_scanner_supports_commonmark_destination_and_label_forms(
    markdown: str,
    label: str,
    target: str,
) -> None:
    links = find_links(markdown)
    assert [(link.label, link.target) for link in links] == [(label, target)]


def test_site_markdown_rewrite_preserves_commonmark_link_title() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "site")
    source = Path("docs/content/examples/notes-workspace.md")

    rewritten = rewrite_for_surface(
        "[VM [layer]]("
        "https://github.com/thekaveh/VMx/blob/main/"
        "docs/content/examples/notes-workspace-vm-layer.md 'Open details')",
        surface="site",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == "[VM [layer]](examples/notes-workspace-vm-layer.md 'Open details')"


@pytest.mark.parametrize("markdown", ["[Top]()", '[Top](<> "home")'])
@pytest.mark.parametrize("surface", ["site", "wiki"])
def test_surface_rewrite_preserves_empty_markdown_destinations(
    markdown: str,
    surface: str,
) -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, surface)
    source = Path("docs/content/index.md")

    assert (
        rewrite_for_surface(
            markdown,
            surface=surface,
            current_source=source,
            current_output=source_map[source],
            source_map=source_map,
            repo_root=ROOT,
        )
        == markdown
    )


@pytest.mark.parametrize("quote", ['"', "'"])
def test_wiki_markdown_rewrite_preserves_link_titles(quote: str) -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "wiki")
    source = Path("docs/content/flavors/python.md")

    rewritten = rewrite_for_surface(
        f"[Quickstart](../getting-started/index.md {quote}details{quote})",
        surface="wiki",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == f"[Quickstart](Quickstart {quote}details{quote})"


def test_wiki_markdown_rewrite_uses_markdown_for_nested_labels() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "wiki")
    source = Path("docs/content/examples/notes-workspace.md")

    rewritten = rewrite_for_surface(
        "[VM [layer]](notes-workspace-vm-layer.md)",
        surface="wiki",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == "[VM [layer]](VM-Layer-Map)"


def test_wiki_rewrite_uses_markdown_link_in_table_row() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "wiki")
    source = Path("docs/content/getting-started/csharp.md")

    rewritten = rewrite_for_surface(
        "| Commands | [Command Families](../primitives/command-families.md) |",
        surface="wiki",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == "| Commands | [Command Families](Command-Families) |"


def test_wiki_rewrite_uses_markdown_link_in_table_row_without_leading_pipe() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "wiki")
    source = Path("docs/content/getting-started/csharp.md")

    rewritten = rewrite_for_surface(
        "| Name | Page |\n| --- | --- |\n"
        "Commands | [Command Families](../primitives/command-families.md)\n\n"
        "[Command Families](../primitives/command-families.md)",
        surface="wiki",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == (
        "| Name | Page |\n| --- | --- |\n"
        "Commands | [Command Families](Command-Families)\n\n"
        "[[Command Families|Command-Families]]"
    )


def test_wiki_rewrite_uses_markdown_link_for_code_span_label() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "wiki")
    source = Path("docs/content/integration/textual.md")

    rewritten = rewrite_for_surface(
        "[`replace_all`](../primitives/builders-collections-tree-utilities.md"
        "#679-observablelist-whole-list-refresh)",
        surface="wiki",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == (
        "[`replace_all`](Builders-Collections-Tree-Utilities#679-observablelist-whole-list-refresh)"
    )


def test_surface_rewrite_preserves_inline_code_link_labels() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    markdown = (
        "[`docs/maintenance/2026-07-16-rust-capability-parity.md`]"
        "(../../../docs/maintenance/2026-07-16-rust-capability-parity.md)"
    )
    source = Path("docs/content/getting-started/rust.md")

    for surface in ("site", "wiki"):
        source_map = build_source_map(manifest, surface)
        rewritten = rewrite_for_surface(
            markdown,
            surface=surface,
            current_source=source,
            current_output=source_map[source],
            source_map=source_map,
            repo_root=ROOT,
        )
        assert "`docs/maintenance/2026-07-16-rust-capability-parity.md`" in rewritten
        assert "[                                                       ]" not in rewritten


def test_surface_rewrite_preserves_inline_code_label_when_link_is_stripped() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source = Path("docs/content/integration/wpf.md")
    markdown = "[`examples/csharp/wpf/TodoApp/`](../../../examples/csharp/wpf/TodoApp/)"

    for surface in ("site", "wiki"):
        source_map = build_source_map(manifest, surface)
        assert (
            rewrite_for_surface(
                markdown,
                surface=surface,
                current_source=source,
                current_output=source_map[source],
                source_map=source_map,
                repo_root=ROOT,
            )
            == "`examples/csharp/wpf/TodoApp/`"
        )


def test_generated_surfaces_reject_whitespace_only_link_labels(tmp_path: Path) -> None:
    site = tmp_path / "generated/site"
    wiki = tmp_path / "generated/wiki"
    site.mkdir(parents=True)
    wiki.mkdir(parents=True)
    (site / "page.md").write_text("[   ](target.md)\n", encoding="utf-8")
    (wiki / "Page.md").write_text("[[   |Target]]\n", encoding="utf-8")
    (wiki / "Target.md").write_text("# Target\n", encoding="utf-8")

    site_findings = check_self_containment(tmp_path)
    wiki_findings = check_generated_wiki_links(tmp_path)

    assert any("whitespace-only label" in finding.message for finding in site_findings)
    assert any("whitespace-only label" in finding.message for finding in wiki_findings)


@pytest.mark.parametrize(
    "empty_label",
    ["   ", "&nbsp;", "` `", "<span> </span>"],
)
def test_generated_surfaces_reject_visually_empty_link_labels(
    tmp_path: Path,
    empty_label: str,
) -> None:
    site = tmp_path / "generated/site"
    site.mkdir(parents=True)
    (site / "page.md").write_text(f"[{empty_label}](target.md)\n", encoding="utf-8")

    findings = check_self_containment(tmp_path)

    assert any("whitespace-only label" in finding.message for finding in findings)


def test_generated_surface_accepts_html_image_alt_link_label(tmp_path: Path) -> None:
    site = tmp_path / "generated/site"
    site.mkdir(parents=True)
    (site / "page.md").write_text(
        '[<img src="icon.png" alt="Guide">](guide.md)\n',
        encoding="utf-8",
    )

    assert not any(
        "whitespace-only label" in finding.message for finding in check_self_containment(tmp_path)
    )


def test_generated_surface_rejects_zero_width_only_link_label(tmp_path: Path) -> None:
    site = tmp_path / "generated/site"
    site.mkdir(parents=True)
    (site / "page.md").write_text("[\u200b](guide.md)\n", encoding="utf-8")

    assert any(
        "whitespace-only label" in finding.message for finding in check_self_containment(tmp_path)
    )


def test_commonmark_autolinks_participate_in_self_containment(tmp_path: Path) -> None:
    site = tmp_path / "generated/site"
    site.mkdir(parents=True)
    (site / "page.md").write_text(
        "<https://github.com/thekaveh/VMx/wiki>\n"
        "<maintainer@example.com>\n"
        "`<https://github.com/thekaveh/VMx/wiki>`\n"
        r"\<https://github.com/thekaveh/VMx/wiki>"
        "\n",
        encoding="utf-8",
    )

    links = find_links((site / "page.md").read_text(encoding="utf-8"))
    findings = check_self_containment(tmp_path)

    assert [link.target for link in links] == [
        "https://github.com/thekaveh/VMx/wiki",
        "mailto:maintainer@example.com",
    ]
    assert len(findings) == 1
    assert "forbidden site link" in findings[0].message


@pytest.mark.parametrize(
    "markdown",
    [
        "Text `` [Docs](guide.md) ``` tail",
        "Text ` [Docs](guide.md) `` tail",
        "Text `` [Docs](guide.md) ` tail",
        "Text ``` [Docs](guide.md) `` tail",
        "x <!--> [Docs](guide.md)",
        "x <!---> [Docs](guide.md)",
        "x <!-- unclosed [Docs](guide.md)",
        r"\[Docs](guide.md)",
        r"\![Docs](guide.md)",
        r"!\[Docs](guide.md)",
        r"\\[Docs](guide.md)",
        r"\` [Docs](guide.md) `",
        r"\`` [Docs](guide.md) ``",
        r"\` [Docs](guide.md) \`",
        r"\<!-- [Docs](guide.md) -->",
        r"\<script>[Docs](guide.md)</script>",
        "`foo <!-- ` [Docs](guide.md) -->",
    ],
)
def test_markdown_link_scanner_keeps_links_after_mismatched_inline_constructs(
    markdown: str,
) -> None:
    expected = [] if markdown.startswith((r"\[", r"!\[")) else ["guide.md"]
    assert [link.target for link in find_links(markdown)] == expected


@pytest.mark.parametrize(
    "markdown",
    [
        "Text `` [Docs](guide.md) `` tail",
        r"\\` [Docs](guide.md) `",
        r"\\<!-- [Docs](guide.md) -->",
        r"\\<script>[Docs](guide.md)</script>",
        "x <!-- closed [Docs](guide.md) --> tail",
        '<span title="[Docs](guide.md)">tail</span>',
    ],
)
def test_markdown_link_scanner_masks_real_code_comments_and_html_attributes(
    markdown: str,
) -> None:
    assert find_links(markdown) == []


def test_wiki_rewrite_preserves_link_after_unmatched_bracket() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "wiki")
    rewritten = rewrite_for_surface(
        "The interval is [0, count)\n\n"
        "[Composite Family](viewmodel-families/composite-family.md)\n",
        surface="wiki",
        current_source=Path("docs/content/primitives/builders-collections-tree-utilities.md"),
        current_output=Path("Builders-Collections-Tree-Utilities.md"),
        source_map=source_map,
    )

    assert "The interval is [0, count)" in rewritten
    assert "[[Composite Family|Composite-Family]]" in rewritten


def test_build_generates_self_contained_surfaces() -> None:
    build_docs.build(site=True, wiki=True, check=True, repo_root=ROOT)

    site_page = ROOT / "generated/site/flavors/csharp.md"
    wiki_page = ROOT / "generated/wiki/CSharp.md"
    assert site_page.exists()
    assert wiki_page.exists()
    assert "github.com/thekaveh/VMx/blob/main" not in site_page.read_text(encoding="utf-8")
    assert "thekaveh.github.io/VMx" not in wiki_page.read_text(encoding="utf-8")
    assert (ROOT / "mkdocs.yml").read_text(encoding="utf-8").find("repo_url") == -1
    assert "generator: false" in (ROOT / "mkdocs.yml").read_text(encoding="utf-8")
    rust_site = (ROOT / "generated/site/flavors/rust.md").read_text(encoding="utf-8")
    rust_wiki = (ROOT / "generated/wiki/Rust.md").read_text(encoding="utf-8")
    releases_site = (ROOT / "generated/site/contributing-releases.md").read_text(encoding="utf-8")
    ledger_path = "`docs/maintenance/2026-07-16-rust-capability-parity.md`"
    assert ledger_path in rust_site
    assert "[[Rust parity ledger|Rust-Parity-Status]]" not in rust_wiki
    assert ledger_path in rust_wiki
    assert "CONTRIBUTING.md#" not in releases_site


REVISION = "0123456789abcdef0123456789abcdef01234567"


def test_build_repo_root_is_fully_isolated(tmp_path: Path, monkeypatch) -> None:
    selected = tmp_path / "selected"
    other = tmp_path / "other"
    for root, marker, version in (
        (selected, "SELECTED", "9.9.9"),
        (other, "OTHER", "1.0.0"),
    ):
        (root / "docs/content").mkdir(parents=True)
        (root / "docs/content/index.md").write_text(
            f"# 1. {marker}\n\n[Details](details.md)\n", encoding="utf-8"
        )
        (root / "docs/content/details.md").write_text(
            f"# 2. {marker} details\n\n[Home](index.md)\n", encoding="utf-8"
        )
        (root / "docs/manifest.yaml").write_text(
            textwrap.dedent(
                """\
                surfaces: [repo, site, wiki]
                numbering: baked
                sections:
                  - id: home
                    number: "1"
                    title: Home
                    source: docs/content/index.md
                  - id: details
                    number: "2"
                    title: Details
                    source: docs/content/details.md
                """
            ),
            encoding="utf-8",
        )
        (root / "assets").mkdir()
        (root / "assets/vmx-poster.png").write_bytes(marker.encode("utf-8"))
        summary = " ".join(["word"] * 100)
        (root / "docs/opener.yaml").write_text(
            f'tagline: "{marker} tagline"\n'
            f'summary: "{summary}"\n'
            "poster:\n"
            '  source: "assets/vmx-poster.png"\n'
            f'  alt: "{marker} poster"\n',
            encoding="utf-8",
        )
        (root / "spec").mkdir()
        (root / "spec/VERSION").write_text(f"{version}\n", encoding="utf-8")

    monkeypatch.chdir(other)
    build_docs.build(site=True, wiki=True, check=True, repo_root=selected, revision=REVISION)

    assert "SELECTED" in (selected / "generated/site/index.md").read_text(encoding="utf-8")
    assert "OTHER" not in (selected / "generated/site/index.md").read_text(encoding="utf-8")
    assert "9.9.9" in (selected / "generated/wiki/_Footer.md").read_text(encoding="utf-8")
    assert (selected / "generated/site/assets/vmx-poster.png").read_bytes() == b"SELECTED"
    assert (selected / "generated/wiki/assets/vmx-poster.png").read_bytes() == b"SELECTED"
    assert "details.md" in (selected / "generated/site/index.md").read_text(encoding="utf-8")
    assert "[[Details|Details]]" in (selected / "generated/wiki/Home.md").read_text(
        encoding="utf-8"
    )


def test_docs_check_passes() -> None:
    assert check(ROOT) == []


def test_generated_wiki_has_sidebar_footer_and_diagram_assets() -> None:
    build_docs.build(site=True, wiki=True, check=True, repo_root=ROOT, revision=REVISION)
    assert (ROOT / "generated/wiki/_Sidebar.md").exists()
    footer = (ROOT / "generated/wiki/_Footer.md").read_text(encoding="utf-8")
    version = (ROOT / "spec/VERSION").read_text(encoding="utf-8").strip()
    license_text = (ROOT / "LICENSE").read_text(encoding="utf-8")
    assert "Apache License" in license_text
    assert footer == (
        f"VMx · Specification {version} · Apache-2.0 · thekaveh/VMx · "
        "built from commit 0123456789ab\n"
    )
    assert (ROOT / "generated/site/revision.txt").read_text(encoding="utf-8") == REVISION + "\n"
    mkdocs = (ROOT / "mkdocs.yml").read_text(encoding="utf-8")
    assert 'copyright: "VMx · Apache-2.0 · built from commit 0123456789ab"' in mkdocs
    assert (ROOT / "generated/wiki/assets/diagrams/system-architecture.png").exists()
    sidebar = (ROOT / "generated/wiki/_Sidebar.md").read_text(encoding="utf-8")
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    section = next(item for item in manifest.pages() if item.id == "system-architecture")
    page = build_source_map(manifest, "wiki")[section.source].stem
    assert f"[[{section.label}|{page}]]" in sidebar


SIDEBAR_MANIFEST = """surfaces: [repo, site, wiki]
numbering: baked
sections:
  - id: system-architecture
    number: "5.2"
    title: System Architecture
    source: docs/content/architecture/system-architecture.md
"""


def test_wiki_sidebar_entry_uses_manifest_label_and_page_stem() -> None:
    manifest = parse_manifest(SIDEBAR_MANIFEST)

    sidebar = build_docs._wiki_sidebar(manifest.sections, build_source_map(manifest, "wiki"))

    assert sidebar == ["- [[5.2. System Architecture|System-Architecture]]"]


FLAGGED_DIAGRAM_PAGES = (
    "docs/content/architecture/index.md",
    "docs/content/primitives/viewmodel-families/index.md",
    "docs/content/primitives/viewmodel-families/specialized/index.md",
)


def test_canonical_link_check_rejects_targets_reached_through_a_symlink(tmp_path: Path) -> None:
    diagrams = tmp_path / "docs/assets/diagrams"
    diagrams.mkdir(parents=True)
    (diagrams / "map.svg").write_text("<svg></svg>\n", encoding="utf-8")
    (tmp_path / "docs/content/assets").mkdir(parents=True)
    (tmp_path / "docs/content/assets/diagrams").symlink_to(
        "../../assets/diagrams", target_is_directory=True
    )
    page = tmp_path / "docs/content/guide/index.md"
    page.parent.mkdir()
    page.write_text(
        '<img src="../assets/diagrams/map.svg">\n<img src="../../assets/diagrams/map.svg">\n',
        encoding="utf-8",
    )

    findings = check_canonical_links(tmp_path)

    assert [finding.message for finding in findings] == [
        "docs/content/guide/index.md: target does not exist: ../assets/diagrams/map.svg"
    ]


def test_flagged_diagram_references_resolve_in_repository_rendering() -> None:
    diagrams = ROOT / "docs/assets/diagrams"
    references = [
        (page, attribute.target)
        for page in (ROOT / relative for relative in FLAGGED_DIAGRAM_PAGES)
        for attribute in find_html_link_attributes(page.read_text(encoding="utf-8"))
        if "assets/diagrams/" in attribute.target
    ]

    assert len(references) == 8
    for page, target in references:
        resolved = Path(os.path.normpath(page.parent / target))
        assert resolved.parent == diagrams, target
        assert resolved.is_file(), target
    assert [path for path in (ROOT / "docs/content").rglob("*") if path.is_symlink()] == []


@pytest.mark.parametrize(
    ("surface", "source", "fragment", "expected"),
    [
        (
            "site",
            "docs/content/architecture/index.md",
            '<img src="../../assets/diagrams/system-architecture.svg">',
            '<img src="../assets/diagrams/system-architecture.svg">',
        ),
        (
            "site",
            "docs/content/architecture/system-architecture.md",
            '<a href="../../assets/diagrams/system-architecture.html">HTML</a>',
            '<a href="../../assets/diagrams/system-architecture.html">HTML</a>',
        ),
        (
            "site",
            "docs/content/primitives/viewmodel-families/specialized/index.md",
            '<a href="../../../../assets/diagrams/specialized-vm-family.png">PNG</a>',
            '<a href="../../../assets/diagrams/specialized-vm-family.png">PNG</a>',
        ),
        (
            "site",
            "docs/content/architecture/system-architecture.md",
            "![Map](../../assets/diagrams/system-architecture.svg)",
            "![Map](../assets/diagrams/system-architecture.svg)",
        ),
        (
            "wiki",
            "docs/content/architecture/index.md",
            '<img src="../../assets/diagrams/system-architecture.svg">',
            '<img src="/thekaveh/VMx/wiki/assets/diagrams/system-architecture.svg">',
        ),
        (
            "wiki",
            "docs/content/primitives/viewmodel-families/specialized/index.md",
            '<a href="../../../../assets/diagrams/specialized-vm-family.png">PNG</a>',
            '<a href="/thekaveh/VMx/wiki/assets/diagrams/specialized-vm-family.png">PNG</a>',
        ),
    ],
)
def test_surface_rewrite_projects_canonical_diagram_paths(
    surface: str, source: str, fragment: str, expected: str
) -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, surface)
    current_source = Path(source)

    rewritten = rewrite_for_surface(
        fragment,
        surface=surface,
        current_source=current_source,
        current_output=source_map[current_source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == expected


TABBED_SOURCE = """Intro.

=== "C#"

    Use a project reference:

    ```bash
    dotnet add reference ../VMx/App.csproj
    ```

=== "Python"

    ```python
    def main():
        return 1

    ```

    Read [Upgrading](getting-started/upgrading-typescript.md).

After the tabs.

```markdown
=== "Literal"

    stays code
```
"""


def _rewrite_installation(markdown: str, surface: str) -> str:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, surface)
    source = Path("docs/content/installation.md")
    return rewrite_for_surface(
        markdown,
        surface=surface,
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )


ADAPTED_WIKI = """Intro.

<details open>
<summary>C#</summary>

Use a project reference:

```bash
dotnet add reference ../VMx/App.csproj
```

</details>

<details>
<summary>Python</summary>

```python
def main():
    return 1

```

Read [[Upgrading|Upgrading-TypeScript-and-React-Consumers]].

</details>

After the tabs.

```markdown
=== "Literal"

    stays code
```
"""


def test_wiki_rewrite_adapts_mkdocs_tabs_to_details_blocks() -> None:
    rewritten = _rewrite_installation(TABBED_SOURCE, "wiki")

    assert rewritten == ADAPTED_WIKI


def test_site_rewrite_keeps_mkdocs_tabs() -> None:
    rewritten = _rewrite_installation(TABBED_SOURCE, "site")

    assert '=== "C#"\n\n    Use a project reference:' in rewritten
    assert "<details" not in rewritten


def test_generated_wiki_tab_check_rejects_leaked_tab_declarations(tmp_path: Path) -> None:
    wiki = tmp_path / "generated/wiki"
    wiki.mkdir(parents=True)
    (wiki / "Leaky.md").write_text(
        '=== "C#"\n\n    ```bash\n    dotnet build\n    ```\n', encoding="utf-8"
    )
    (wiki / "Quoted.md").write_text('```markdown\n=== "C#"\n```\n', encoding="utf-8")

    findings = check_docs.check_generated_wiki_tabs(tmp_path)

    assert [finding.message for finding in findings] == [
        f"{wiki / 'Leaky.md'}:1: MkDocs tab declaration leaked into the wiki"
    ]


def test_wiki_rewrite_mkdocs_tabs_to_details_keeps_fences_and_links() -> None:
    rewritten = _rewrite_installation(TABBED_SOURCE, "wiki")
    tokens = MarkdownIt("commonmark").parse(rewritten)

    assert [token for token in tokens if token.type == "code_block"] == []
    assert sum(token.type == "fence" for token in tokens) == 3
    inline = "".join(token.content for token in tokens if token.type == "inline")
    assert "[[Upgrading|" in inline


def test_generated_wiki_adapts_every_tabbed_page() -> None:
    build_docs.build(site=False, wiki=True, check=False, repo_root=ROOT)

    assert check_docs.check_generated_wiki_tabs(ROOT) == []
    # Guard: some live page must still use content tabs, so the adaptation
    # above has real input. The fixture test covers the structure of the output.
    assert any(
        "<details" in page.read_text(encoding="utf-8")
        for page in (ROOT / "generated/wiki").glob("*.md")
    )


@pytest.mark.parametrize("surface", ["site", "wiki"])
def test_surface_rewrite_names_the_repository_path_of_an_unpublished_link(surface: str) -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, surface)
    source = Path("docs/content/getting-started/upgrading-typescript.md")

    rewritten = rewrite_for_surface(
        "[C#](../../../langs/csharp/CHANGELOG.md#unreleased) and "
        "[examples](../../../examples/csharp/)",
        surface=surface,
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == "C# (`langs/csharp/CHANGELOG.md`) and examples (`examples/csharp/`)"


def test_wiki_page_names_omit_numbers_and_spell_out_symbols() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    wiki_map = build_source_map(manifest, "wiki")

    assert wiki_map[Path("docs/content/flavors/csharp.md")] == Path("CSharp.md")
    assert wiki_map[Path("docs/content/integration/maui.md")] == Path("DotNET-MAUI-Integration.md")
    assert wiki_map[Path("docs/content/getting-started/index.md")] == Path("Quickstart.md")


def test_pages_outside_docs_content_publish_at_their_manifest_id() -> None:
    manifest = parse_manifest(
        textwrap.dedent(
            """\
            surfaces: [repo, site, wiki]
            numbering: baked
            sections:
              - id: outside-page
                number: "1"
                title: Outside Page
                source: docs/maintenance/outside.md
            """
        )
    )
    site_map = build_source_map(manifest, "site")

    assert site_map[Path("docs/maintenance/outside.md")] == Path("outside-page.md")


def test_source_map_rejects_duplicate_output_names() -> None:
    manifest = parse_manifest(
        textwrap.dedent(
            """\
            surfaces: [repo, site, wiki]
            numbering: baked
            sections:
              - id: one
                number: "1"
                title: Overview
                source: docs/content/one.md
              - id: two
                number: "2"
                title: Overview
                source: docs/content/two.md
            """
        )
    )

    with pytest.raises(ValueError, match="duplicate wiki page names"):
        build_source_map(manifest, "wiki")


def test_wiki_rewrite_drops_standalone_diagram_html_links() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source_map = build_source_map(manifest, "wiki")
    source = Path("docs/content/primitives/command-families.md")
    markdown = (
        "<p>\n"
        '  <a href="../../assets/diagrams/commands-capabilities.html">HTML</a>\n'
        "  &middot;\n"
        '  <a href="../../assets/diagrams/commands-capabilities.svg">SVG</a>\n'
        "</p>\n"
    )

    rewritten = rewrite_for_surface(
        markdown,
        surface="wiki",
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert rewritten == (
        "<p>\n"
        '  <a href="/thekaveh/VMx/wiki/assets/diagrams/commands-capabilities.svg">SVG</a>\n'
        "</p>\n"
    )


def test_generated_surfaces_publish_only_referenced_diagram_formats() -> None:
    build_docs.build(site=True, wiki=True, check=True, repo_root=ROOT)
    wiki_suffixes = {path.suffix for path in (ROOT / "generated/wiki/assets/diagrams").iterdir()}
    site_suffixes = {path.suffix for path in (ROOT / "generated/site/assets/diagrams").iterdir()}

    assert wiki_suffixes == {".svg", ".png"}
    assert site_suffixes == {".html", ".svg", ".png"}


def _lifecycle_cell(row: dict[str, object]) -> str:
    if not row["legal"]:
        return "Refused"
    if row["via"] == "reconstruct":
        return "Destructing → Destructed → Constructing → Constructed"
    if row["to_intermediate"]:
        return f"{row['to_intermediate']} → {row['to_final']}"
    if row["to_final"] == row["from"]:
        return "No-op"
    return str(row["to_final"])


def test_lifecycle_transition_table_matches_the_fixture() -> None:
    fixture = json.loads(
        (ROOT / "spec/fixtures/lifecycle-transitions.json").read_text(encoding="utf-8")
    )
    expected = {(row["from"], row["via"]): _lifecycle_cell(row) for row in fixture["transitions"]}
    page = (ROOT / "docs/content/architecture/lifecycle-messaging.md").read_text(encoding="utf-8")
    lines = page.split("## 5.4.1. Transition Table", 1)[1].splitlines()
    rows = [line for line in lines if line.startswith("| `")]
    header = next(line for line in lines if line.startswith("| From state"))
    operations = [cell.strip(" `") for cell in header.strip("|").split("|")[1:]]
    documented = {}
    for row in rows:
        cells = [cell.strip() for cell in row.strip("|").split("|")]
        state = cells[0].strip("`")
        for operation, cell in zip(operations, cells[1:], strict=True):
            documented[(state, operation)] = cell

    assert documented == expected


def test_heading_case_check_requires_title_case(tmp_path: Path) -> None:
    content = tmp_path / "docs/content"
    content.mkdir(parents=True)
    (content / "page.md").write_text(
        "# 1. Page\n\n"
        "## 1.1. Wire Up `hub.send` And Python asyncio\n\n"
        "## 1.2. Where to go next\n\n"
        "```text\n## not a heading\n```\n",
        encoding="utf-8",
    )

    findings = check_heading_case(tmp_path)

    assert [finding.message for finding in findings] == [
        "docs/content/page.md:5: heading is not in Title Case: to, go, next"
    ]


def test_table_code_pipe_check_rejects_pipes_in_code_spans(tmp_path: Path) -> None:
    content = tmp_path / "docs/content"
    content.mkdir(parents=True)
    (content / "page.md").write_text(
        "| Flavor | Call |\n"
        "| --- | --- |\n"
        "| Rust | `hub.batch(|| { ... })` |\n"
        "| Rust | `move \\|walk\\| walk` |\n"
        "| Rust | <code>hub.batch(&#124;&#124; { ... })</code> |\n"
        "`a | b` outside a table\n",
        encoding="utf-8",
    )

    findings = check_table_code_pipes(tmp_path)

    assert [finding.message.split(": ", 1)[0] for finding in findings] == [
        "docs/content/page.md:3",
        "docs/content/page.md:4",
    ]


def test_example_pages_name_existing_source_files() -> None:
    for name in ("editor-mode-discriminator-vm.md", "tag-autocomplete-searchable-state.md"):
        text = (ROOT / "docs/content/examples" / name).read_text(encoding="utf-8")
        parts = re.split(r"^## [\d.]+ Where It Lives$", text, maxsplit=1, flags=re.M)
        assert len(parts) == 2, name
        paths = re.findall(r"`(examples/[^`]+)`", parts[1].split("\n## ", 1)[0])
        assert len(paths) == 4, name
        for path in paths:
            assert (ROOT / path).is_file(), path


def test_examples_start_here_follows_manifest_order() -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    order = [
        section.source.name
        for section in manifest.pages()
        if section.source is not None and section.source.parent == Path("docs/content/examples")
    ]
    text = (ROOT / "docs/content/examples/index.md").read_text(encoding="utf-8")
    start = text.split("Start Here", 1)[1].split("\n## ", 1)[0]
    listed = re.findall(r"\]\(([\w-]+\.md)\)", start)
    assert listed == sorted(listed, key=order.index)
