from __future__ import annotations

import re
import shutil
import struct
import zlib
from pathlib import Path
from statistics import median

import pytest
from scripts.docs import build_docs
from scripts.docs.check_docs import check_project_opening
from scripts.docs.manifest import load_manifest
from scripts.docs.opener import load_opener
from scripts.docs.transforms import build_source_map, rewrite_for_surface

REVISION = "0123456789abcdef0123456789abcdef01234567"

ROOT = Path(__file__).resolve().parents[2]


def test_project_opening_matches_canonical_contract() -> None:
    assert check_project_opening(ROOT) == []


def test_opener_accepts_a_concise_summary(tmp_path: Path) -> None:
    (tmp_path / "assets").mkdir()
    (tmp_path / "assets/poster.png").write_bytes(b"png")
    (tmp_path / "opener.yaml").write_text(
        "tagline: One spec.\n"
        "summary: VMx keeps viewmodel lifecycles predictable.\n"
        "poster:\n"
        "  source: assets/poster.png\n"
        "  alt: Poster\n",
        encoding="utf-8",
    )

    opener = load_opener(tmp_path / "opener.yaml", tmp_path)

    assert opener.summary == "VMx keeps viewmodel lifecycles predictable."


def test_opener_summary_states_purpose_without_release_status() -> None:
    summary = load_opener(ROOT / "docs/opener.yaml", ROOT).summary

    assert "MVVM" in summary
    assert "specification" in summary
    for release_term in ("PyPI", "SwiftPM", "NuGet", "npm", "crates.io", "publish", "registr"):
        assert release_term not in summary
    assert re.search(r"\d", summary) is None


def _section(markdown: str, heading: re.Pattern[str]) -> str:
    """Return the text after ``heading`` up to the next H1-H3 outside a code fence."""
    match = heading.search(markdown)
    assert match is not None, heading.pattern
    lines: list[str] = []
    fenced = False
    for line in markdown[match.end() :].splitlines(keepends=True):
        if line.startswith("```"):
            fenced = not fenced
        elif not fenced and re.match(r"#{1,3} ", line):
            break
        lines.append(line)
    return "".join(lines)


AVAILABILITY_PAGES = {
    "README.md": re.compile(r"^## 2\. Availability$", re.MULTILINE),
    "docs/content/index.md": re.compile(r"^## 1\.1\. Availability$", re.MULTILINE),
}
PUBLISHED_PACKAGES = {
    "Python": ("vmx", "PyPI"),
    "Swift": ("VMx", "SwiftPM"),
    "TypeScript": ("@thekaveh/vmx", "npm"),
    "React adapter": ("@thekaveh/vmx-react", "npm"),
}
_SOURCE_LINE = re.compile(r"(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)")
_PUBLISHED_VERSION = re.compile(r"`([^`]+)` ((?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*))\b")


def _availability_cells(markdown: str, heading: re.Pattern[str], column: int) -> dict[str, str]:
    """Return one cell of each Availability table row, by flavor."""
    availability = _section(markdown, heading)
    return {
        cells[0]: cells[column] if len(cells) > column else ""
        for line in availability.splitlines()
        if line.startswith("| ")
        and (cells := [cell.strip() for cell in line.strip("|").split("|")])[0]
        not in {"Flavor", ""}
        and not set(cells[0]) <= {"-"}
    }


def _availability_rows(markdown: str, heading: re.Pattern[str]) -> dict[str, str]:
    """Return the Public package cell of each Availability table row, by flavor."""
    return _availability_cells(markdown, heading, 1)


def _published_version(cell: str) -> tuple[str, str] | None:
    """Return the package name and version that a Public package cell names."""
    match = _PUBLISHED_VERSION.search(cell)
    return (match.group(1), match.group(2)) if match else None


def availability_mismatches(readme: str, site: str) -> list[str]:
    """Require the site index to name the README's published version of each flavor."""
    readme_rows = _availability_rows(readme, AVAILABILITY_PAGES["README.md"])
    site_rows = _availability_rows(site, AVAILABILITY_PAGES["docs/content/index.md"])
    mismatches: list[str] = []
    for flavor in PUBLISHED_PACKAGES:
        expected = _published_version(readme_rows.get(flavor, ""))
        actual = _published_version(site_rows.get(flavor, ""))
        if expected is None or actual != expected:
            mismatches.append(
                f"{flavor} row: README.md names {expected}, docs/content/index.md names {actual}"
            )
    # The Source line column is copied too, so both pages must name the same
    # bare version for every flavor.
    readme_sources = _availability_cells(readme, AVAILABILITY_PAGES["README.md"], 2)
    site_sources = _availability_cells(site, AVAILABILITY_PAGES["docs/content/index.md"], 2)
    for flavor, expected_source in readme_sources.items():
        actual_source = site_sources.get(flavor)
        if not _SOURCE_LINE.fullmatch(expected_source) or actual_source != expected_source:
            mismatches.append(
                f"{flavor} source line: README.md names {expected_source!r}, "
                f"docs/content/index.md names {actual_source!r}"
            )
    return mismatches


@pytest.mark.parametrize("relative_path", sorted(AVAILABILITY_PAGES))
def test_entry_pages_keep_package_availability_in_its_own_section(relative_path: str) -> None:
    markdown = (ROOT / relative_path).read_text(encoding="utf-8")
    rows = _availability_rows(markdown, AVAILABILITY_PAGES[relative_path])

    unpublished = {"Vue adapter", "C#", "Rust"}
    assert set(rows) == {*PUBLISHED_PACKAGES, *unpublished}
    for flavor, (package, registry) in PUBLISHED_PACKAGES.items():
        published = _published_version(rows[flavor])
        assert published is not None, flavor
        assert published[0] == package, flavor
        assert registry in rows[flavor], flavor
    for flavor in unpublished:
        assert "Not yet published" in rows[flavor], flavor


def test_entry_pages_name_the_same_published_versions() -> None:
    # #1336: README.md is the source; the site index must name the same versions.
    assert (
        availability_mismatches(
            (ROOT / "README.md").read_text(encoding="utf-8"),
            (ROOT / "docs/content/index.md").read_text(encoding="utf-8"),
        )
        == []
    )


def _synthetic_availability(heading: str, typescript: str) -> str:
    return (
        f"{heading}\n\n"
        "| Flavor | Public package | Source line |\n"
        "| --- | --- | --- |\n"
        "| Python | `vmx` 3.23.0 on PyPI | 3.30.0 |\n"
        "| Swift | `VMx` 3.24.0 through SwiftPM | 3.31.0 |\n"
        f"| TypeScript | `@thekaveh/vmx` {typescript} on npm | 3.31.0 |\n"
        "| React adapter | `@thekaveh/vmx-react` 0.1.2 on npm | 0.1.3 |\n"
        "| C# | Not yet published to NuGet | 3.30.0 |\n"
        "| Rust | Not yet published to crates.io | 0.36.0 |\n"
    )


def test_availability_check_names_a_differing_typescript_row() -> None:
    readme = _synthetic_availability("## 2. Availability", "3.31.0")
    site = _synthetic_availability("## 1.1. Availability", "3.30.0")

    assert availability_mismatches(readme, site) == [
        "TypeScript row: README.md names ('@thekaveh/vmx', '3.31.0'), "
        "docs/content/index.md names ('@thekaveh/vmx', '3.30.0')"
    ]


def test_availability_check_names_a_differing_source_line() -> None:
    readme = _synthetic_availability("## 2. Availability", "3.31.0")
    site = _synthetic_availability("## 1.1. Availability", "3.31.0").replace(
        "| Not yet published to crates.io | 0.36.0 |", "| Not yet published to crates.io | 0.37.0 |"
    )

    assert availability_mismatches(readme, site) == [
        "Rust source line: README.md names '0.36.0', docs/content/index.md names '0.37.0'"
    ]


def test_availability_check_accepts_matching_versions() -> None:
    readme = _synthetic_availability("## 2. Availability", "3.31.0")
    site = _synthetic_availability("## 1.1. Availability", "3.31.0")

    assert availability_mismatches(readme, site) == []


def test_readme_reaches_install_and_first_steps_before_reference_catalogs() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    headings = re.findall(r"^#{2,3} (.+)$", readme, re.MULTILINE)
    position = {title: index for index, title in enumerate(headings)}

    assert position["3.1 Install"] < position["3.2 First steps"]
    for reference in (
        "4. Architecture",
        "5. Flavors",
        "6.3 Conformance catalog",
        "7. Repository layout",
    ):
        assert position["3.2 First steps"] < position[reference]
    assert "22 opt-in capability micro-interfaces" not in readme


def test_readme_install_states_its_working_directory_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    install = _section(readme, re.compile(r"^### 3\.1 Install$", re.MULTILINE))
    examples = _section(readme, re.compile(r"^### 3\.3 Examples$", re.MULTILINE))

    assert "project directory" in install
    assert "git clone https://github.com/thekaveh/VMx.git ../VMx" in install
    commands = [
        line
        for block in re.findall(r"```bash\n(.*?)```", install, re.DOTALL)
        for line in block.splitlines()
        if line and not line.startswith("#")
    ]
    source_commands = [line for line in commands if "langs/" in line or "packages/" in line]
    assert source_commands
    assert all("../VMx/" in line for line in source_commands), source_commands
    assert "root of a VMx checkout" in examples
    assert "from the example dir" not in examples


@pytest.mark.parametrize(
    ("relative_path", "title"),
    [("README.md", "VMx"), ("docs/content/index.md", "1. VMx")],
)
def test_project_opening_uses_centered_poster_first_hierarchy(
    relative_path: str,
    title: str,
) -> None:
    opener = load_opener(ROOT / "docs/opener.yaml", ROOT)
    markdown = (ROOT / relative_path).read_text(encoding="utf-8")

    expected_parts = (
        '<p align="center">\n  <img ',
        f'<h1 align="center">{title}</h1>',
        "<!-- vmx-opener:start -->",
        f'<p align="center"><strong>{opener.tagline}</strong></p>',
        f'<p align="center">{opener.summary}</p>',
        "<!-- vmx-opener:end -->",
    )
    positions = [markdown.index(part) for part in expected_parts]

    assert positions == sorted(positions)
    assert positions[0] == 0


def test_readme_centers_badge_groups_and_uses_unnumbered_contents() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")

    expected_targets = {
        "Language builds": (
            "https://github.com/thekaveh/VMx/actions/workflows/csharp.yml",
            "https://github.com/thekaveh/VMx/actions/workflows/python.yml",
            "https://github.com/thekaveh/VMx/actions/workflows/typescript.yml",
            "https://github.com/thekaveh/VMx/actions/workflows/swift.yml",
            "https://github.com/thekaveh/VMx/actions/workflows/rust.yml",
        ),
        "Quality gates": (
            "https://github.com/thekaveh/VMx/actions/workflows/conformance.yml",
            "https://github.com/thekaveh/VMx/actions/workflows/spec-discipline.yml",
            "https://github.com/thekaveh/VMx/actions/workflows/examples-contract-checks.yml",
            "https://github.com/thekaveh/VMx/actions/workflows/docs.yml",
            "https://github.com/thekaveh/VMx/actions/workflows/security-audit.yml",
        ),
        "Delivery": (
            "https://github.com/thekaveh/VMx/actions/workflows/release.yml",
            "LICENSE",
        ),
    }
    for label, targets in expected_targets.items():
        match = re.search(
            rf'<p align="center">\n  <strong>{re.escape(label)}:</strong><br>(?P<badges>.*?)\n</p>',
            readme,
            re.DOTALL,
        )
        assert match is not None
        assert re.findall(r'<a href="([^"]+)"><img ', match.group("badges")) == list(targets)
    assert "## Contents" in readme
    assert "## 0. Contents" not in readme


def _read_png_rgb(path: Path) -> list[list[tuple[int, ...]]]:
    """Decode an 8-bit RGB PNG without interlacing into rows of pixels, with stdlib only."""
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    header, compressed, pos = b"", bytearray(), 8
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos : pos + 8])
        if kind == b"IHDR":
            header = data[pos + 8 : pos + 8 + length]
        elif kind == b"IDAT":
            compressed += data[pos + 8 : pos + 8 + length]
        pos += 12 + length
    width, height, depth, color, _, _, interlace = struct.unpack(">IIBBBBB", header)
    assert (depth, color, interlace) == (8, 2, 0), "only 8-bit RGB without interlacing is read"
    stride, raw = width * 3, zlib.decompress(compressed)
    rows: list[list[tuple[int, ...]]] = []
    previous = bytes(stride)
    for y in range(height):
        start = y * (stride + 1)
        kind, line = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        assert kind <= 4, f"unknown PNG filter {kind}"
        for i in range(stride):
            left = line[i - 3] if i >= 3 else 0
            up = previous[i]
            upper_left = previous[i - 3] if i >= 3 else 0
            if kind == 4:
                estimate = left + up - upper_left
                distances = [abs(estimate - left), abs(estimate - up), abs(estimate - upper_left)]
                predictor = (left, up, upper_left)[distances.index(min(distances))]
            else:
                predictor = (0, left, up, (left + up) // 2)[kind]
            line[i] = (line[i] + predictor) & 0xFF
        rows.append([tuple(line[x : x + 3]) for x in range(0, stride, 3)])
        previous = bytes(line)
    return rows


def test_project_poster_has_dark_edge_to_edge_canvas() -> None:
    rows = _read_png_rgb(ROOT / "assets/vmx-poster.png")
    width, height = len(rows[0]), len(rows)
    assert (width, height) == (1600, 900)
    edge_pixels = [
        *rows[0],
        *rows[height - 1],
        *(row[0] for row in rows),
        *(row[width - 1] for row in rows),
    ]
    band_width = 16
    border_band = [
        pixel
        for y, row in enumerate(rows)
        for x, pixel in enumerate(row)
        if x < band_width or x >= width - band_width or y < band_width or y >= height - band_width
    ]
    corners = [rows[0][0], rows[0][width - 1], rows[height - 1][0], rows[height - 1][width - 1]]
    median_edge = tuple(median(pixel[channel] for pixel in edge_pixels) for channel in range(3))
    olive_pixels = sum(
        green >= 60 and green - red >= 20 and green - blue >= 15 for red, green, blue in border_band
    )

    assert max(max(pixel) for pixel in corners) <= 35
    assert max(median_edge) <= 12
    assert olive_pixels / len(border_band) < 0.01


def test_project_opening_rejects_punctuation_only_drift(tmp_path: Path) -> None:
    (tmp_path / "docs/content").mkdir(parents=True)
    (tmp_path / "assets").mkdir()
    shutil.copy2(ROOT / "docs/opener.yaml", tmp_path / "docs/opener.yaml")
    shutil.copy2(ROOT / "README.md", tmp_path / "README.md")
    shutil.copy2(ROOT / "docs/content/index.md", tmp_path / "docs/content/index.md")
    shutil.copy2(ROOT / "assets/vmx-poster.png", tmp_path / "assets/vmx-poster.png")
    readme = (tmp_path / "README.md").read_text(encoding="utf-8")
    (tmp_path / "README.md").write_text(
        readme.replace("idioms.", "idioms!", 1),
        encoding="utf-8",
    )

    findings = check_project_opening(tmp_path)

    assert any("canonical summary" in finding.message for finding in findings)


def test_project_opening_rejects_reordered_centered_title(tmp_path: Path) -> None:
    (tmp_path / "docs/content").mkdir(parents=True)
    (tmp_path / "assets").mkdir()
    shutil.copy2(ROOT / "docs/opener.yaml", tmp_path / "docs/opener.yaml")
    shutil.copy2(ROOT / "README.md", tmp_path / "README.md")
    shutil.copy2(ROOT / "docs/content/index.md", tmp_path / "docs/content/index.md")
    shutil.copy2(ROOT / "assets/vmx-poster.png", tmp_path / "assets/vmx-poster.png")
    landing_path = tmp_path / "docs/content/index.md"
    landing = landing_path.read_text(encoding="utf-8")
    title = '<h1 align="center">1. VMx</h1>\n\n'
    landing_path.write_text(
        landing.replace(title, "", 1).replace(
            "<!-- vmx-opener:end -->",
            f"<!-- vmx-opener:end -->\n\n{title.rstrip()}",
            1,
        ),
        encoding="utf-8",
    )

    findings = check_project_opening(tmp_path)

    assert any("ordered centered hero" in finding.message for finding in findings)


@pytest.mark.parametrize(
    ("surface", "expected"),
    [
        ("site", 'src="assets/vmx-poster.png"'),
        # GitHub resolves relative raw-HTML URLs on a wiki page against /wiki.
        ("wiki", 'src="/thekaveh/VMx/wiki/assets/vmx-poster.png"'),
    ],
)
def test_project_poster_path_is_local_to_generated_surface(surface: str, expected: str) -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    source = Path("docs/content/index.md")
    source_map = build_source_map(manifest, surface)

    rendered = rewrite_for_surface(
        '<img src="../../assets/vmx-poster.png" alt="VMx">\n',
        surface=surface,
        current_source=source,
        current_output=source_map[source],
        source_map=source_map,
        repo_root=ROOT,
    )

    assert expected in rendered


def test_project_poster_is_copied_byte_identically_to_generated_surfaces(
    tmp_path: Path,
) -> None:
    manifest = load_manifest(ROOT / "docs/manifest.yaml", ROOT)
    site = tmp_path / "site"
    wiki = tmp_path / "wiki"

    build_docs.render_site(manifest, site, ROOT, revision=REVISION)
    build_docs.render_wiki(manifest, wiki, ROOT, revision=REVISION)

    expected = (ROOT / "assets/vmx-poster.png").read_bytes()
    assert (site / "assets/vmx-poster.png").read_bytes() == expected
    assert (wiki / "assets/vmx-poster.png").read_bytes() == expected
