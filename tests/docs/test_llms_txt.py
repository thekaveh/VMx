from __future__ import annotations

import re
from pathlib import Path

from scripts.docs import build_docs
from scripts.docs.manifest import load_manifest

ROOT = Path(__file__).resolve().parents[2]
SITE = ROOT / "generated/site"
LINK = re.compile(r"^- \[[^\]]+\]\((?P<url>[^)]+)\)$", re.MULTILINE)


def _build() -> list:
    build_docs.build(site=True, wiki=False, check=True, repo_root=ROOT)
    return load_manifest(ROOT / "docs/manifest.yaml", ROOT).pages()


def test_llms_txt_lists_every_top_level_section_and_page() -> None:
    pages = _build()
    text = (SITE / "llms.txt").read_text(encoding="utf-8")
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)

    assert text.startswith("# VMx\n\n> ")
    for section in manifest.sections:
        assert f"\n## {section.label}\n" in text, section.id
    urls = LINK.findall(text)
    assert urls == [build_docs.page_url(page) for page in pages]


def test_every_llms_txt_link_has_a_generated_page() -> None:
    pages = {build_docs.page_url(page): page for page in _build()}
    text = (SITE / "llms.txt").read_text(encoding="utf-8")

    for url in LINK.findall(text):
        assert url in pages, url
        page = SITE / build_docs.site_path(pages[url])
        assert page.is_file(), url


def test_llms_full_holds_every_page_not_excluded() -> None:
    pages = _build()
    text = (SITE / "llms-full.txt").read_text(encoding="utf-8")

    known = {page.id for page in pages}
    assert set(build_docs.LLMS_FULL_EXCLUDED_IDS) <= known
    for page in pages:
        marker = f"Source: {build_docs.page_url(page)}\n"
        if page.id in build_docs.LLMS_FULL_EXCLUDED_IDS:
            assert marker not in text, page.id
        else:
            assert marker in text, page.id


def test_page_url_follows_mkdocs_directory_urls() -> None:
    by_id = {page.id: page for page in _build()}

    assert build_docs.page_url(by_id["home"]) == build_docs.SITE_URL
    assert build_docs.page_url(by_id["installation"]) == build_docs.SITE_URL + "installation/"
    assert (
        build_docs.page_url(by_id["quickstart-overview"])
        == build_docs.SITE_URL + "getting-started/"
    )
    assert (
        build_docs.page_url(by_id["getting-started-csharp"])
        == build_docs.SITE_URL + "getting-started/csharp/"
    )
    assert f"site_url: {build_docs.SITE_URL}\n" in (ROOT / "mkdocs.yml").read_text(encoding="utf-8")
