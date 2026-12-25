"""Unit tests for tools/check-layer-imports.py."""

import textwrap
from pathlib import Path

import check_layer_imports as cli
import pytest


def _write(path: Path, body: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(textwrap.dedent(body), encoding="utf-8")


def test_layer_of_finds_layer_by_path_part() -> None:
    layers = ["Models", "ViewModels", "Views"]
    assert cli._layer_of(("examples", "csharp", "Models", "Foo.cs"), layers) == "Models"
    assert cli._layer_of(("Views", "Adapter", "Bridge.cs"), layers) == "Views"
    assert cli._layer_of(("Program.cs",), layers) is None


def test_python_layer_from_import_picks_head() -> None:
    layers = ["models", "viewmodels", "views"]
    assert cli._python_layer_from_import("models.note", layers) == "models"
    assert cli._python_layer_from_import("views.adapter.property", layers) == "views"
    assert cli._python_layer_from_import("external.lib", layers) is None


def test_check_flavor_flags_viewmodel_importing_view(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["python"]
    repo_root = tmp_path
    base = repo_root / cfg["root"]
    _write(
        base / "models" / "note.py",
        """\
        class NoteModel: pass
        """,
    )
    _write(
        base / "viewmodels" / "note_vm.py",
        """\
        from notes_showcase.views.app import App  # forbidden: VM -> View
        """,
    )
    violations = cli.check_flavor("python", cfg, repo_root)
    assert any("forbidden import of views from viewmodels" in v for v in violations)


def test_main_exits_zero_with_empty_flavor_roots(tmp_path: Path, monkeypatch, capsys) -> None:
    """main() returns 0 when each flavor root exists but contains no source."""
    for cfg in cli.FLAVORS.values():
        (tmp_path / cfg["root"]).mkdir(parents=True, exist_ok=True)
    monkeypatch.setattr("sys.argv", ["check-layer-imports.py", "--root", str(tmp_path)])
    assert cli.main() == 0
    assert "[OK]" in capsys.readouterr().out


def test_main_exits_one_on_violation(tmp_path: Path, monkeypatch, capsys) -> None:
    cfg = cli.FLAVORS["python"]
    base = tmp_path / cfg["root"]
    _write(base / "models" / "note.py", "class N: pass\n")
    _write(
        base / "viewmodels" / "vm.py",
        "from notes_showcase.views.app import App\n",
    )
    monkeypatch.setattr("sys.argv", ["check-layer-imports.py", "--root", str(tmp_path)])
    assert cli.main() == 1
    assert "[FAIL]" in capsys.readouterr().err


def test_check_flavor_rejects_views_adapter_import_for_csharp(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(
        base / "ViewModels" / "Vm.cs",
        """\
        using NotesShowcase.Views.Adapter;  // no adapter exception for C#
        public class Vm { }
        """,
    )
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert len(violations) == 1


# --- Python: relative imports, package-name imports, syntax errors -----------


@pytest.mark.parametrize(
    "body",
    [
        "from ..views.note_widget import NoteWidget\n",
        "from notes_showcase import views\n",
        "from .. import views\n",
    ],
    ids=["relative-module", "package-name-import", "relative-package-name-import"],
)
def test_python_forms_flag_viewmodel_importing_view(tmp_path: Path, body: str) -> None:
    cfg = cli.FLAVORS["python"]
    _write(tmp_path / cfg["root"] / "models" / "note.py", "class N: pass\n")
    _write(tmp_path / cfg["root"] / "viewmodels" / "vm.py", body)
    violations = cli.check_flavor("python", cfg, tmp_path)
    assert len(violations) == 1
    assert "forbidden import of views from viewmodels" in violations[0]


def test_python_adapter_exception_passes_relative_and_absolute(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["python"]
    _write(
        tmp_path / cfg["root"] / "viewmodels" / "vm.py",
        """\
        from notes_showcase.views.adapter import bind_command
        from ..views.adapter.property import bind_derived_property
        """,
    )
    assert cli.check_flavor("python", cfg, tmp_path) == []


def test_python_syntax_error_is_a_violation_not_a_traceback(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["python"]
    _write(tmp_path / cfg["root"] / "models" / "note.py", "class NoteModel(:\n    pass\n")
    violations = cli.check_flavor("python", cfg, tmp_path)
    assert len(violations) == 1
    assert "syntax error" in violations[0]


# --- C#: alias, global, namespace-qualified and bare qualified references ----


@pytest.mark.parametrize(
    "body",
    [
        "using V = NotesShowcase.Views.MainWindow;\npublic class Vm { }\n",
        "global using NotesShowcase.Views;\npublic class Vm { }\n",
        "public class Vm { object W = new NotesShowcase.Views.MainWindow(); }\n",
        "public class Vm { object W = typeof(Views.MainWindow); }\n",
    ],
    ids=["alias-using", "global-using", "qualified-name", "bare-qualified-name"],
)
def test_csharp_forms_flag_viewmodel_referencing_view(tmp_path: Path, body: str) -> None:
    cfg = cli.FLAVORS["csharp"]
    _write(tmp_path / cfg["root"] / "ViewModels" / "Vm.cs", body)
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert len(violations) == 1
    assert "forbidden import of Views from ViewModels" in violations[0]


def test_csharp_member_access_named_views_passes(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    _write(
        tmp_path / cfg["root"] / "ViewModels" / "Vm.cs",
        """\
        public class Vm {
            public int Count => this.Views.Count;
            public int Other => provider.Views.Count;
        }
        """,
    )
    assert cli.check_flavor("csharp", cfg, tmp_path) == []


def test_csharp_comments_and_strings_do_not_count(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    _write(
        tmp_path / cfg["root"] / "ViewModels" / "Vm.cs",
        """\
        // using NotesShowcase.Views.MainWindow;
        /* global using NotesShowcase.Views; */
        public class Vm { string s = "NotesShowcase.Views.MainWindow"; }
        """,
    )
    assert cli.check_flavor("csharp", cfg, tmp_path) == []


@pytest.mark.parametrize(
    "body",
    [
        "global using NotesShowcase.Views.Adapter;\n",
        "using T = NotesShowcase.Views.Adapter.ThemeAdapter;\n",
        "public class Vm { object A = new NotesShowcase.Views.Adapter.ThemeAdapter(); }\n",
    ],
    ids=["global-using", "alias", "qualified-name"],
)
def test_csharp_views_adapter_reference_is_a_violation(tmp_path: Path, body: str) -> None:
    cfg = cli.FLAVORS["csharp"]
    _write(tmp_path / cfg["root"] / "ViewModels" / "Vm.cs", body)
    assert cli.check_flavor("csharp", cfg, tmp_path)


# --- TypeScript: re-exports, dynamic imports, multi-line, comments ----------


@pytest.mark.parametrize(
    "body",
    [
        'export { X } from "../views/a.js";\n',
        'export * from "../views/a.js";\n',
        'export * as ns from "../views/a.js";\n',
        'const m = import("../views/a.js");\n',
        'import "../views/a.js";\n',
        'import {\n  Alpha,\n  Beta } from "../views/a.js";\n',
    ],
    ids=[
        "re-export",
        "re-export-star",
        "re-export-namespace",
        "dynamic",
        "side-effect",
        "multi-line",
    ],
)
def test_typescript_forms_flag_viewmodel_importing_view(tmp_path: Path, body: str) -> None:
    cfg = cli.FLAVORS["typescript"]
    _write(tmp_path / cfg["root"] / "viewmodels" / "vm.ts", body)
    violations = cli.check_flavor("typescript", cfg, tmp_path)
    assert len(violations) == 1
    assert "forbidden import of views from viewmodels" in violations[0]


def test_typescript_commented_import_passes(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["typescript"]
    _write(
        tmp_path / cfg["root"] / "viewmodels" / "vm.ts",
        """\
        // import { X } from "../views/a.js";
        /* export * from "../views/b.js"; */
        /*
        import("../views/c.js");
        */
        export const ok = 1;
        """,
    )
    assert cli.check_flavor("typescript", cfg, tmp_path) == []


def test_typescript_adapter_exception_passes_and_is_anchored(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["typescript"]
    _write(
        tmp_path / cfg["root"] / "viewmodels" / "vm.ts",
        """\
        import { useX } from "../views/adapter/x.js";
        export { y } from "../views/adapter/index.js";
        """,
    )
    assert cli.check_flavor("typescript", cfg, tmp_path) == []

    _write(
        tmp_path / cfg["root"] / "viewmodels" / "vm2.ts",
        'import { z } from "../views/adapterx/z.js";\n',
    )
    violations = cli.check_flavor("typescript", cfg, tmp_path)
    assert len(violations) == 1
    assert "vm2.ts" in violations[0]


def test_typescript_violation_reports_line_of_import_statement(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["typescript"]
    _write(
        tmp_path / cfg["root"] / "viewmodels" / "vm.ts",
        """\
        // header
        import {
          Alpha,
          Beta } from "../views/a.js";
        """,
    )
    violations = cli.check_flavor("typescript", cfg, tmp_path)
    assert len(violations) == 1
    assert "vm.ts:2:" in violations[0]


# --- Messages layer and modules outside every layer (CI-3) -----------------


def test_python_models_importing_messages_is_flagged(tmp_path: Path) -> None:
    base = tmp_path / cli.FLAVORS["python"]["root"]
    _write(base / "messages" / "note_changed.py", "class NoteChanged: pass\n")
    _write(base / "models" / "note.py", "from notes_showcase.messages import NoteChanged\n")
    violations = cli.check_flavor("python", cli.FLAVORS["python"], tmp_path)
    assert any("forbidden import of messages from models" in v for v in violations)


def test_python_viewmodel_may_import_messages(tmp_path: Path) -> None:
    base = tmp_path / cli.FLAVORS["python"]["root"]
    _write(base / "messages" / "note_changed.py", "class NoteChanged: pass\n")
    _write(base / "viewmodels" / "note_vm.py", "from notes_showcase.messages import NoteChanged\n")
    assert cli.check_flavor("python", cli.FLAVORS["python"], tmp_path) == []


def test_python_viewmodel_importing_root_module_is_flagged(tmp_path: Path) -> None:
    base = tmp_path / cli.FLAVORS["python"]["root"]
    _write(base / "viewmodels" / "note_vm.py", "from notes_showcase.composition import build\n")
    # The composition root (a module at the package root) may import views.
    _write(base / "composition.py", "from notes_showcase.views.app import App\n")
    violations = cli.check_flavor("python", cli.FLAVORS["python"], tmp_path)
    assert any("outside every layer from viewmodels" in v for v in violations)
    assert not any("composition.py" in v for v in violations)


def test_python_views_may_import_root_module(tmp_path: Path) -> None:
    base = tmp_path / cli.FLAVORS["python"]["root"]
    _write(base / "views" / "app.py", "from notes_showcase.composition import build\n")
    assert cli.check_flavor("python", cli.FLAVORS["python"], tmp_path) == []


def test_typescript_viewmodel_importing_root_module_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["typescript"]
    base = tmp_path / cfg["root"]
    _write(base / "viewmodels" / "vm.ts", 'import { build } from "../composition";\n')
    _write(base / "composition.ts", 'import { Adapter } from "./views/adapter";\n')
    violations = cli.check_flavor("typescript", cfg, tmp_path)
    assert any("outside every layer from viewmodels" in v for v in violations)
    assert not any("composition.ts" in v for v in violations)


def test_typescript_models_importing_messages_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["typescript"]
    base = tmp_path / cfg["root"]
    _write(base / "messages" / "changed.ts", "export const changed = 1;\n")
    _write(base / "models" / "note.ts", 'import { changed } from "../messages/changed";\n')
    violations = cli.check_flavor("typescript", cfg, tmp_path)
    assert any("forbidden import of messages from models" in v for v in violations)


def test_csharp_models_importing_messages_is_flagged_and_viewmodels_may(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(base / "Models" / "Note.cs", "using NotesShowcase.Messages;\n")
    _write(base / "ViewModels" / "ThemeVM.cs", "using NotesShowcase.Messages;\n")
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert any("forbidden import of Messages from Models" in v for v in violations)
    assert not any("ThemeVM.cs" in v for v in violations)


def test_csharp_models_importing_unlayered_namespace_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(base / "Models" / "Note.cs", "using NotesShowcase.Infrastructure;\n")
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert any("outside every layer from Models" in v for v in violations)


def test_csharp_global_using_of_views_outside_layers_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(base / "Program.cs", "global using NotesShowcase.Views;\n")
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert any("global using of NotesShowcase.Views" in v for v in violations)


def test_csharp_csproj_using_include_of_viewmodels_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(
        base / "NotesShowcase.csproj",
        """\
        <Project>
          <ItemGroup>
            <Using Include="NotesShowcase.ViewModels" />
          </ItemGroup>
        </Project>
        """,
    )
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert any(
        "NotesShowcase.csproj:3:" in v and "NotesShowcase.ViewModels" in v for v in violations
    )


def test_csharp_commented_global_using_and_root_using_pass(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(
        base / "Program.cs",
        """\
        // global using NotesShowcase.Views;
        using NotesShowcase.Views;
        namespace NotesShowcase;
        """,
    )
    assert cli.check_flavor("csharp", cfg, tmp_path) == []


def test_csharp_global_using_of_views_in_a_views_file_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    _write(
        tmp_path / cfg["root"] / "Views" / "CapabilityActionsView.axaml.cs",
        "global using NotesShowcase.Views;\npublic class V { }\n",
    )
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert len(violations) == 1
    assert "global using of NotesShowcase.Views" in violations[0]


def test_csharp_global_using_of_viewmodels_in_a_viewmodels_file_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    _write(
        tmp_path / cfg["root"] / "ViewModels" / "ThemeVM.cs",
        "global using NotesShowcase.ViewModels;\npublic class Vm { }\n",
    )
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert len(violations) == 1
    assert "global using of NotesShowcase.ViewModels" in violations[0]


def test_csharp_global_using_with_global_alias_qualifier_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    _write(tmp_path / cfg["root"] / "Program.cs", "global using global::NotesShowcase.Views;\n")
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert len(violations) == 1
    assert "global using of NotesShowcase.Views" in violations[0]


def test_csharp_global_using_of_messages_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    _write(tmp_path / cfg["root"] / "Program.cs", "global using NotesShowcase.Messages;\n")
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert len(violations) == 1
    assert "global using of NotesShowcase.Messages" in violations[0]


_CSHARP_ROOT_APP = """\
    namespace NotesShowcase;
    public class App { }
    """


def test_csharp_viewmodel_naming_a_root_namespace_type_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(base / "App.axaml.cs", _CSHARP_ROOT_APP)
    _write(
        base / "ViewModels" / "Vm.cs",
        """\
        namespace NotesShowcase.ViewModels;
        public class Vm { public object Owner => App.Current; }
        """,
    )
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert any("Vm.cs:2: forbidden import of a module outside every layer" in v for v in violations)


def test_csharp_root_namespace_type_in_block_namespace_is_found(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(
        base / "Program.cs", "namespace NotesShowcase\n{\n    public static class Program { }\n}\n"
    )
    _write(base / "Models" / "Note.cs", "public class Note { string N => nameof(Program); }\n")
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert any("outside every layer from Models" in v for v in violations)


def test_csharp_views_may_name_a_root_namespace_type(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(base / "App.axaml.cs", _CSHARP_ROOT_APP)
    _write(
        base / "Views" / "MainWindow.cs", "public class MainWindow { object A => App.Current; }\n"
    )
    assert cli.check_flavor("csharp", cfg, tmp_path) == []


def test_csharp_root_namespace_type_in_member_access_or_comment_passes(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(base / "App.axaml.cs", _CSHARP_ROOT_APP)
    _write(
        base / "ViewModels" / "Vm.cs",
        """\
        /// <see cref="App"/> sets the DataContext.
        public class Vm { object Read(Settings s) => s.App; string Name => "App"; }
        """,
    )
    assert cli.check_flavor("csharp", cfg, tmp_path) == []


def test_csharp_viewmodel_naming_a_root_namespace_delegate_is_flagged(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(base / "Hooks.cs", "namespace NotesShowcase;\npublic delegate void AppHook();\n")
    _write(
        base / "ViewModels" / "Vm.cs",
        "namespace NotesShowcase.ViewModels;\npublic class Vm { AppHook? Hook; }\n",
    )
    violations = cli.check_flavor("csharp", cfg, tmp_path)
    assert any("Vm.cs:2: forbidden import of a module outside every layer" in v for v in violations)


def test_csharp_layer_file_may_use_its_own_type_named_like_a_root_type(tmp_path: Path) -> None:
    cfg = cli.FLAVORS["csharp"]
    base = tmp_path / cfg["root"]
    _write(base / "App.axaml.cs", _CSHARP_ROOT_APP)
    own = "namespace NotesShowcase.ViewModels;\npublic class App { }\npublic class Vm { App? A; }\n"
    _write(base / "ViewModels" / "Vm.cs", own)
    assert cli.check_flavor("csharp", cfg, tmp_path) == []
