from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import re
import shutil
import sys
import tempfile
import unittest
from dataclasses import replace
from pathlib import Path
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parents[3]
GENERATOR_PATH = Path(__file__).resolve().parent / "generate_diagrams.py"


def load_generator_module():
    spec = importlib.util.spec_from_file_location("vmx_generate_diagrams", GENERATOR_PATH)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"unable to load generator from {GENERATOR_PATH}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


Rect = tuple[float, float, float, float]  # left, top, right, bottom


def _intersects(a: Rect, b: Rect, clearance: float = 0) -> bool:
    return (
        a[0] < b[2] + clearance
        and b[0] < a[2] + clearance
        and a[1] < b[3] + clearance
        and b[1] < a[3] + clearance
    )


def _inside(inner: Rect, outer: Rect, margin: float) -> bool:
    return (
        inner[0] >= outer[0] + margin
        and inner[1] >= outer[1] + margin
        and inner[2] <= outer[2] - margin
        and inner[3] <= outer[3] - margin
    )


def layout_collisions(generator, diagram) -> list[str]:
    """Report crowded, overlapping, or border-straddling elements in one diagram."""
    glyph = generator.MONO_GLYPH_WIDTH_FACTOR
    boxes = {box.title: (box.x, box.y, box.x + box.w, box.y + box.h) for box in diagram.boxes}
    groups = {
        group.label: (group.x, group.y, group.x + group.w, group.y + group.h)
        for group in diagram.boundaries
    }
    headers = {
        group.label: (
            group.x + 8,
            group.y + 6,
            group.x + 20 + len(group.label) * 12 * glyph,
            group.y + 30,
        )
        for group in diagram.boundaries
    }
    chips = {}
    for line in diagram.lines:
        if line.label and line.label_xy:
            width = max(54, len(line.label) * 7 + 18)
            left = line.label_xy[0] - width // 2
            top = line.label_xy[1] - 12
            chips[line.label] = (left, top, left + width, top + 20)

    problems: list[str] = []
    titles = list(boxes)
    for index, first in enumerate(titles):
        for second in titles[index + 1 :]:
            if _intersects(boxes[first], boxes[second], clearance=16):
                problems.append(f"boxes {first!r} and {second!r} are closer than 16 px")
    for box in diagram.boxes:
        rect = boxes[box.title]
        last_baseline = box.y + 54 + (len(box.lines) - 1) * max(18, box.line_size + 6)
        if box.lines and last_baseline > box.y + box.h - 14:
            problems.append(f"box {box.title!r} leaves under 14 px below its last line")
        for label, group in groups.items():
            if _intersects(rect, group) and not (
                _inside(rect, group, margin=12) and rect[1] >= headers[label][3] + 4
            ):
                problems.append(f"box {box.title!r} crosses group {label!r}")
    for label, chip in chips.items():
        for title, rect in boxes.items():
            if _intersects(chip, rect, clearance=4):
                problems.append(f"label {label!r} touches box {title!r}")
        for other, rect in chips.items():
            if other != label and _intersects(chip, rect, clearance=4):
                problems.append(f"label {label!r} touches label {other!r}")
        for group_label, group in groups.items():
            if _intersects(chip, headers[group_label], clearance=4):
                problems.append(f"label {label!r} touches header {group_label!r}")
            if _intersects(chip, group, clearance=4) and not _inside(chip, group, margin=4):
                problems.append(f"label {label!r} straddles group {group_label!r}")
    for line in diagram.lines:
        name = line.label or f"edge from {line.points[0]}"
        for start, end in zip(line.points, line.points[1:], strict=False):
            if start[0] != end[0] and start[1] != end[1]:
                problems.append(f"{name!r} has a diagonal segment {start}->{end}")
                continue
            segment = (
                min(start[0], end[0]),
                min(start[1], end[1]),
                max(start[0], end[0]),
                max(start[1], end[1]),
            )
            for title, rect in boxes.items():
                interior = (rect[0] + 1, rect[1] + 1, rect[2] - 1, rect[3] - 1)
                if _intersects(segment, interior):
                    problems.append(f"{name!r} passes through box {title!r}")
            for group_label, header in headers.items():
                if _intersects(segment, header):
                    problems.append(f"{name!r} crosses header {group_label!r}")
            for label, chip in chips.items():
                if label != line.label and _intersects(segment, chip):
                    problems.append(f"{name!r} runs under label {label!r}")
    return problems


class GenerateDiagramsTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.generator = load_generator_module()

    def test_load_source_facts_matches_repo_state(self) -> None:
        facts = self.generator.load_source_facts()
        registry = json.loads(
            (REPO_ROOT / "docs" / "assets" / "diagrams" / "diagram-registry.json").read_text(
                encoding="utf-8"
            )
        )
        capability_spec = (REPO_ROOT / "spec" / "14-capabilities.md").read_text(encoding="utf-8")
        notes_parity = (REPO_ROOT / "examples" / "notes-showcase-parity.md").read_text(
            encoding="utf-8"
        )
        capability_count = int(
            re.search(
                r"lists the (\d+) capability interfaces",
                capability_spec,
                re.MULTILINE,
            ).group(1)
        )
        notes_feature_count = len(re.findall(r"^\| \d+\s+\|", notes_parity, re.MULTILINE))

        self.assertEqual(
            facts.spec_version, (REPO_ROOT / "spec" / "VERSION").read_text(encoding="utf-8").strip()
        )
        self.assertEqual(
            facts.spec_chapter_count, len(list((REPO_ROOT / "spec").glob("[0-9][0-9]-*.md")))
        )
        self.assertEqual(
            facts.fixture_count, len(list((REPO_ROOT / "spec" / "fixtures").glob("*.json")))
        )
        self.assertFalse(hasattr(facts, "adr_count"))
        self.assertFalse(hasattr(facts, "library_conformance_count"))
        self.assertEqual(facts.capability_count, capability_count)
        self.assertEqual(facts.notes_feature_count, notes_feature_count)
        self.assertEqual(facts.registry_ids, tuple(item["id"] for item in registry))

    def test_system_architecture_renders_no_adr_or_conformance_id_counts(self) -> None:
        # Counts live only in spec/ADRs/README.md and spec/12-conformance.md (#1441).
        svg = self.generator.svg_doc(self.generator.system_architecture())

        self.assertIn("ADR registry", svg)
        self.assertIsNone(
            re.search(
                r"\d+\s+(?:ADRs|(?:library|THEME scenario)\s+IDs)\b|\b\d+ total\b",
                svg,
            )
        )

    def test_html_shell_uses_jetbrains_mono_and_dark_theme(self) -> None:
        html = self.generator.html_doc(
            self.generator.system_architecture(),
            "system-architecture.svg",
        )

        self.assertIn("fonts.googleapis.com", html)
        self.assertIn("JetBrains Mono", html)
        self.assertIn("color-scheme: dark;", html)
        self.assertNotIn("@media (prefers-color-scheme: dark)", html)
        self.assertIn("background: var(--page-bg);", html)
        self.assertNotIn("follow the labeled relationships between components", html)
        self.assertNotIn("Generated for", html)
        self.assertNotIn("Dark SVG source uses", html)
        self.assertIn("<svg", html)
        self.assertIn("@media (prefers-reduced-motion: reduce)", html)
        self.assertIn(".pulse-dot { animation: none; }", html)

    def test_svg_has_accessible_title_and_description(self) -> None:
        svg = self.generator.svg_doc(self.generator.system_architecture())

        self.assertIn('role="img"', svg)
        self.assertIn('aria-labelledby="diagram-title diagram-description"', svg)
        self.assertIn('<title id="diagram-title">VMx System Architecture</title>', svg)
        self.assertIn('<desc id="diagram-description">', svg)

    def test_flagship_cards_derive_notes_workspace_feature_count(self) -> None:
        original = self.generator.SOURCE_FACTS
        self.generator.SOURCE_FACTS = replace(original, notes_feature_count=92)
        try:
            diagrams = (
                self.generator.csharp_avalonia_notes_showcase(),
                self.generator.python_textual_notes_showcase(),
                self.generator.typescript_react_notes_showcase(),
            )
        finally:
            self.generator.SOURCE_FACTS = original

        rendered = "\n".join(
            item for diagram in diagrams for _, items in diagram.cards for item in items
        )
        self.assertEqual(rendered.count("92-row Notes Workspace contract"), 3)
        self.assertNotIn("19-row Notes Workspace contract", rendered)

    def test_every_diagram_box_text_stays_inside_bounds(self) -> None:
        for diagram in self.generator.build_diagrams().values():
            for box in diagram.boxes:
                text_runs = (
                    (box.title, box.title_size),
                    *((line, box.line_size) for line in box.lines),
                )
                for text, font_size in text_runs:
                    fitted_size = self.generator.fitted_font_size(
                        text,
                        font_size,
                        self.generator.box_text_width(box),
                    )
                    estimated_width = (
                        len(text) * fitted_size * self.generator.MONO_GLYPH_WIDTH_FACTOR
                    )
                    self.assertLessEqual(
                        estimated_width,
                        self.generator.box_text_width(box),
                        f"{diagram.title}: {box.title!r} text overflows: {text!r}",
                    )
                last_line_baseline = (
                    box.y + 54 + ((len(box.lines) - 1) * max(18, box.line_size + 6))
                )
                self.assertLessEqual(
                    last_line_baseline,
                    box.y + box.h - 2,
                    f"{diagram.title}: {box.title!r} body overflows vertically",
                )

    def test_system_architecture_layout_has_no_collisions(self) -> None:
        problems = layout_collisions(self.generator, self.generator.system_architecture())

        self.assertEqual(problems, [])

    def test_system_architecture_keeps_its_relationships(self) -> None:
        diagram = self.generator.system_architecture()

        self.assertEqual(
            sorted(line.label for line in diagram.lines if line.label),
            sorted(
                (
                    "norms",
                    "injected into",
                    "coordinates",
                    "idiomatic APIs",
                    "catalogues",
                    "enforces",
                    "versioned separately",
                    "documents",
                    "hosts",
                )
            ),
        )
        self.assertEqual(len(diagram.boxes), 22)
        self.assertEqual(len(diagram.boundaries), 5)

    def test_example_diagrams_declare_their_own_arrows(self) -> None:
        gui_arrows = sorted(self.generator.GUI_EXAMPLE_ARROWS)
        console_arrows = sorted(self.generator.CONSOLE_ARROWS)
        rust_console_arrows = sorted(self.generator.RUST_CONSOLE_ARROWS)
        expected = {
            "csharp-wpf-todo-app": (gui_arrows, True),
            "csharp-avalonia-notes-showcase": (gui_arrows, True),
            "python-tk-todo-app": (gui_arrows, True),
            "python-textual-inspector": (gui_arrows, True),
            "python-textual-notes-showcase": (gui_arrows, True),
            "typescript-react-notes-showcase": (gui_arrows, True),
            "swift-notes-showcase": (gui_arrows, True),
            "csharp-console-hello-vmx": (console_arrows, False),
            "python-console-hello-vmx": (console_arrows, False),
            "typescript-console-hello-vmx": (console_arrows, False),
            "swift-console-hello-vmx": (rust_console_arrows, False),
            "rust-console-hello-vmx": (rust_console_arrows, False),
        }
        diagrams = self.generator.build_diagrams()

        self.assertTrue(set(expected) <= set(diagrams))
        for diagram_id, (arrows, has_gestures) in expected.items():
            with self.subTest(diagram=diagram_id):
                diagram = diagrams[diagram_id]
                titles = {box.title for box in diagram.boxes}

                self.assertEqual(sorted(line.label for line in diagram.lines), arrows)
                self.assertIn("Run surface", titles)
                self.assertEqual("User gestures" in titles, has_gestures)

    def test_layout_check_reports_known_collisions(self) -> None:
        diagram = self.generator.system_architecture()
        group = diagram.boundaries[0]
        crowded = replace(
            diagram,
            boxes=(
                *diagram.boxes,
                self.generator.Box(group.x - 10, group.y + 40, 80, 80, "Straddler", ()),
            ),
            lines=(
                *diagram.lines,
                self.generator.Polyline(((0, 0), (40, 40)), label="slanted", label_xy=(20, 20)),
            ),
        )

        problems = layout_collisions(self.generator, crowded)

        self.assertTrue(any("'Straddler' crosses group" in item for item in problems))
        self.assertTrue(any("'slanted' has a diagonal segment" in item for item in problems))

    def test_class_lineage_routes_do_not_cross_boxes_or_overlap(self) -> None:
        diagram = self.generator.class_architecture()
        lineage = diagram.relationships[:5]
        seen_segments: set[tuple[tuple[int, int], tuple[int, int]]] = set()

        for relationship in lineage:
            for start, end in zip(relationship.points, relationship.points[1:], strict=False):
                segment = tuple(sorted((start, end)))
                self.assertNotIn(segment, seen_segments)
                seen_segments.add(segment)
                for box in diagram.boxes:
                    if start[0] == end[0]:
                        x = start[0]
                        low, high = sorted((start[1], end[1]))
                        crosses = box.x < x < box.x + box.w and max(low, box.y) < min(
                            high, box.y + box.h
                        )
                    else:
                        y = start[1]
                        low, high = sorted((start[0], end[0]))
                        crosses = box.y < y < box.y + box.h and max(low, box.x) < min(
                            high, box.x + box.w
                        )
                    self.assertFalse(
                        crosses,
                        f"{relationship.kind} segment {start}->{end} crosses {box.title}",
                    )

    def test_svg_output_is_dark_and_uses_architecture_palette(self) -> None:
        svg = self.generator.svg_doc(self.generator.system_architecture())

        self.assertIn('fill="#020617"', svg)
        self.assertIn('stroke="#1e293b"', svg)
        self.assertIn('stroke="#22d3ee"', svg)
        self.assertNotIn('fill="#f3f7fb"', svg)

    def test_class_architecture_uses_explicit_helper_boxes(self) -> None:
        diagram = self.generator.class_architecture()
        titles = {box.title for box in diagram.boxes}
        viewmodel_families = self.generator.viewmodel_families()
        capability_box = next(
            box for box in viewmodel_families.boxes if box.title == "Capability overlays"
        )

        self.assertIn("ComponentVM<M>", titles)
        self.assertIn("IComponentVM<M>", titles)
        self.assertIn("ICompositeVM<VM>", titles)
        self.assertIn("ICommand", titles)
        self.assertIn("IPageable", titles)
        self.assertIn("Confirm delegate", titles)
        self.assertIn(
            "PagedComposition and TokenPagedComposition are composition/paging "
            "primitives, not CompositeVM subclasses.",
            diagram.notes[0].lines[0],
        )
        self.assertIn(
            f"{self.generator.SOURCE_FACTS.capability_count} micro-interfaces",
            capability_box.lines,
        )

    def test_viewmodel_family_arrows_match_explicit_structural_relationships(self) -> None:
        diagram = self.generator.viewmodel_families()
        boxes = {box.title: box for box in diagram.boxes}

        def endpoint_title(point: tuple[int, int]) -> str | None:
            for title, box in boxes.items():
                on_vertical_edge = (
                    point[0] in (box.x, box.x + box.w) and box.y <= point[1] <= box.y + box.h
                )
                on_horizontal_edge = (
                    point[1] in (box.y, box.y + box.h) and box.x <= point[0] <= box.x + box.w
                )
                if on_vertical_edge or on_horizontal_edge:
                    return title
            return None

        labeled = {
            (endpoint_title(line.points[0]), endpoint_title(line.points[-1]), line.label)
            for line in diagram.lines
            if line.label is not None
        }
        lifecycle_targets = {
            endpoint_title(line.points[-1])
            for line in diagram.lines
            if endpoint_title(line.points[0]) == "Lifecycle base" and line.color == "#22d3ee"
        }

        self.assertEqual(
            labeled,
            {
                ("Lifecycle base", "Leaf family", "extends"),
                ("Specialized companions", "Services + messages", "injects / posts"),
            },
        )
        self.assertEqual(
            lifecycle_targets,
            {
                "Leaf family",
                "Selectable containers",
                "Fixed-arity containers",
                "Forwarding decorators",
            },
        )
        self.assertEqual(
            boxes["Specialized companions"].lines,
            (
                "Modal VM: ModalVM",
                "Coordinators: Form / Discriminator",
                "Notification / Confirmation",
            ),
        )

    def test_commands_map_includes_sync_and_async_command_contracts(self) -> None:
        diagram = self.generator.commands_capabilities()
        rendered_text = {text for box in diagram.boxes for text in (box.title, *box.lines)}

        self.assertIn("ICommand / ICommand<T>", rendered_text)
        self.assertIn("IAsyncCommand", rendered_text)
        self.assertIn("RelayCommand", rendered_text)
        self.assertIn("AsyncRelayCommand", rendered_text)


class PngFreshnessTests(unittest.TestCase):
    """A PNG records the digest of the SVG it was rendered from (#1477)."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.generator = load_generator_module()
        cls.registry = json.loads(cls.generator.REGISTRY_PATH.read_text(encoding="utf-8"))

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="vmx-diagram-test-")
        self.root = Path(self._tmp.name)
        self.addCleanup(self._tmp.cleanup)

    def _copy_committed(self, destination: Path) -> None:
        destination.mkdir(parents=True, exist_ok=True)
        for item in self.registry:
            for key in ("svg", "html", "png"):
                shutil.copyfile(self.generator.DIAGRAM_DIR / item[key], destination / item[key])

    def _pngs(self, directory: Path) -> dict[str, bytes]:
        return {item["png"]: (directory / item["png"]).read_bytes() for item in self.registry}

    def _refuse_rsvg(self):
        real_run = self.generator.subprocess.run

        def guarded_run(args, *rest, **kwargs):
            if args and args[0] == "rsvg-convert":
                raise AssertionError(f"unexpected rsvg-convert call: {args}")
            return real_run(args, *rest, **kwargs)

        return mock.patch.object(self.generator.subprocess, "run", guarded_run)

    def test_generation_keeps_current_pngs_without_rendering(self) -> None:
        self._copy_committed(self.root)
        before = self._pngs(self.root)
        rendered: list[Path] = []

        with self._refuse_rsvg():
            self.generator.generate(self.root, rendered=rendered)

        self.assertEqual(len(self.registry), 27)
        self.assertEqual(rendered, [])
        self.assertEqual(self._pngs(self.root), before)

    def test_generation_renders_only_the_png_of_a_changed_svg(self) -> None:
        self._copy_committed(self.root)
        before = self._pngs(self.root)
        changed = self.registry[0]
        original_svg_doc = self.generator.svg_doc

        def changed_svg_doc(diagram):
            svg = original_svg_doc(diagram)
            return svg + "<!-- changed -->\n" if diagram.title == changed["title"] else svg

        calls: list[Path] = []

        def fake_rasterize(svg_path: Path, png_path: Path) -> None:
            calls.append(png_path)
            png_path.write_bytes(before[changed["png"]])

        rendered: list[Path] = []
        with (
            mock.patch.object(self.generator, "svg_doc", changed_svg_doc),
            mock.patch.object(self.generator, "rasterize_png", fake_rasterize),
        ):
            self.generator.generate(self.root, rendered=rendered)

        png = self.root / changed["png"]
        self.assertEqual(calls, [png])
        self.assertEqual(rendered, [png])
        svg = (self.root / changed["svg"]).read_bytes()
        self.assertEqual(
            self.generator.png_source_digest(png), self.generator.svg_render_digest(svg)
        )
        after = self._pngs(self.root)
        self.assertEqual({name for name in before if after[name] != before[name]}, {changed["png"]})

    def test_check_reports_a_png_rendered_from_an_older_svg(self) -> None:
        committed = self.root / "diagrams"
        self._copy_committed(committed)
        stale = committed / self.registry[0]["png"]
        self.generator.stamp_png(
            stale, self.generator.svg_render_digest(b"<svg><!-- older --></svg>")
        )
        output = io.StringIO()

        with (
            mock.patch.object(self.generator, "DIAGRAM_DIR", committed),
            self._refuse_rsvg(),
            contextlib.redirect_stdout(output),
        ):
            status = self.generator.main(["--check"])

        self.assertEqual(status, 1)
        self.assertEqual(
            output.getvalue().splitlines(),
            [
                f"stale generated diagram: {stale}",
                "run: python docs/assets/diagrams/generate_diagrams.py",
            ],
        )

    def test_check_passes_the_committed_diagrams(self) -> None:
        output = io.StringIO()
        with self._refuse_rsvg(), contextlib.redirect_stdout(output):
            status = self.generator.main(["--check"])

        self.assertEqual(status, 0, output.getvalue())


if __name__ == "__main__":
    unittest.main()
