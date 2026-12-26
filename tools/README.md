# tools/

Cross-cutting scripts that operate across `spec/` and `langs/`.

## 1. Current

- `generate-doc-diagrams.py` — derives the root architecture and class-diagram
  HTML/SVG/PNG triplets from repository facts. Run it without arguments to
  regenerate or with `--check` to verify byte-for-byte drift.

- `docs/validate_diagrams.py` — validates the diagram registry and every
  diagram link and PNG asset that the documentation references. Run it with
  `python3 tools/docs/validate_diagrams.py`; `make docs-check` includes it.

- `check-conformance-coverage.py` — parses `spec/12-conformance.md` for the catalog
  of `XXX-NNN` conformance IDs and walks each active language's registered conformance
  test directory for matching tests. The exact directories are registered in the
  `_SCRAPERS` dictionary at the top of `tools/check-conformance-coverage.py`; running
  the tool prints the discovered paths per language. Reports gaps to stdout and exits
  1 if any language passed via `--require` has gaps. A missing catalog or an ID
  declared under more than one heading exits 2, with or without `--require`. Used by
  the `conformance` CI workflow.

  ```bash
  # report-only
  python3 tools/check-conformance-coverage.py

  # CI mode — require all five catalog-complete flavors at 100% coverage (matches
  # .github/workflows/conformance.yml)
  python3 tools/check-conformance-coverage.py \
      --require csharp --require python --require typescript --require swift --require rust
  ```

  Rust conformance coverage uses an attached doc-comment marker:

  ```rust
  /// LIFE-001 — construct transitions
  #[test]
  fn life_001_constructs() {}
  ```

  The ID must be the first token after `///`, followed by an em dash on the same
  line, and the doc block must attach to a live `#[test]` function. Additional
  doc-comment and attribute lines may appear between the marker and function.
  Ordinary comments, file summaries, unattached markers, and markers inside
  block-commented tests do not count. Repeated IDs are deduplicated as one
  coverage claim; `--require rust` reports each missing catalog ID and exits 1.

  Unit tests live in `tools/tests/`. Run with:

  ```bash
  uv --project langs/python sync --locked --all-groups
  uv --project langs/python run python -m pytest tools/tests/
  ```

  The sync installs the `test` and `tools` dependency groups. The tests stop with a usage
  error when the installed `markdown-it-py` differs from the `tools` group pin.

- `check-fixture-sync.py` — verifies every tracked copy of `spec/fixtures/*.json` is
  byte-identical to its source: the Python runtime and sdist conformance copies, the
  Rust crate's packaged copies and Swift's bundled JSON resources. The inventory is read
  from `spec/fixtures/` at run time. A fixture with no copy fails, and so does an extra
  JSON file in a copy directory, unless `_NOT_COPIED` exempts the fixture for that
  directory. The packaged-consumer smoke then runs the extracted Rust crate's own tests.

- `check-release-please-state.py` — compares the Python source version with the
  truthful last-published release-please manifest. The `release-please` workflow uses
  its output to pause automation when a bootstrap release is pending, preventing a
  generated version downgrade.

- `swift-test-watchdog.py` — runs a SwiftPM test command and watches the
  `xctest` process that `swift test --parallel` starts for each case. A case
  that outlives `--per-test-timeout` is sampled, killed, and reported by name,
  so a hang fails within minutes instead of at the job timeout. For a
  single-process `swift test`, it reads XCTest's `Test Case '...' started.`
  lines instead, and kills the whole run when a case does not finish in time.
  A `--parallel` command skips that output check, because SwiftPM replays a
  crashed case's `started` line with no finish line after it. `--timeout`
  bounds the whole command. The Swift `examples`, `coverage floor` and `thread
  sanitizer` jobs run their tests through it.

- `ci-retry.mjs` — runs a CI command up to three times, 20 s apart, and kills
  each attempt after 240 s. With `--retry-on=npm-network` it retries only a
  registry or network error, so an `npm audit` advisory fails after one
  attempt. Every workflow `npm ci` and `npm audit` runs through it;
  `tools/tests/test_ci_retry.py` checks that each retried step fits inside its
  job timeout.

- `select-csharp-release.py` — maps the three collision-free stable C# tag
  namespaces to exactly one package ID, verifies that package's project version,
  and writes the single-entry artifact manifest consumed by `release.yml`.

### 1.1 Release, package, and coverage checks

- `check-cobertura-threshold.py` — Fails when aggregate Cobertura line or branch coverage drops below a floor (C# coverage gate).
- `check-conformance-catalog.py` — Checks the catalog structure that the coverage tool does not read: each library ID appears in a chapter Conformance table, each `§N` and "Chapter 12 §N holds the `X` IDs" clause names a real section, each `###` ID heading is well formed, each entry has Given, When and Then clauses, each `> Exemptions:` line has the form of catalog §2.1, and the §1 primitive table names real IDs. Exits 1 on a problem and 2 when a file cannot be read.
- `check-conformance-execution.py` — Checks that every library conformance ID has a passing executed test case, not only a marker. It copies the catalog's exemption kinds for the flavor into the evidence.
- `check-coverage-floor.py` — Checks an llvm-cov coverage export against a flavor's recorded floor in `coverage-floors.json` (Rust and Swift).
- `check-dependency-locks.py` — Regenerates every tracked `uv.lock` and `docs/requirements.txt` with the uv that CI pins, compares the bytes with the committed files, and restores them. It needs network access to the package index. `docs/maintenance/2026-11-09-dependency-lock-regeneration.md` lists the regeneration commands.
- `check-fixture-contracts.py` — Validates each canonical fixture in `spec/fixtures/` against its published JSON Schema in `spec/schemas/fixtures/` (ADR-0243), and checks the inventory and cross-field rules that a schema cannot express. Fails on a `spec/fixtures/*.json` file that has no contract entry, and on a published fixture schema that has no fixture.
- `check-nuget-package.py` — Validates the VMx NuGet main and symbol packages against an exact contract.
- `check-python-interpreter.py` — Asserts the interpreter identity, then runs Python arguments with that executable.
- `check-python-api.py` — Compares the public API of the `vmx` Python package with `langs/python/api/vmx.api.txt` on Python 3.12; `--update` rewrites the baseline.
- `check-python-package.py` — Validates the exact VMx Python wheel and sdist contents before publication.
- `check-react-package.py` — Checks the React adapter manifest name and peer dependencies, then fails on any missing or unexpected file in its npm payload (an exact allowlist).
- `check-rust-api-baseline.py` — In a pull request, checks that the Rust API baseline revision declares the same `Cargo.toml` version as the base commit, so `cargo semver-checks` cannot accept a break against a stale baseline.
- `check-rust-doc-snippets.py` — Compiles every Rust fence in the public Rust getting-started guide.
- `check-type-doc-comments.py` — Reports public TypeScript or Swift types without an attached doc comment (`--flavor`).
- `check-rust-package.py` — Verifies that the Rust crate package holds exactly the fixed top-level and generated files plus each file Git tracks under `langs/rust/src` and `langs/rust/tests`. A new tracked file needs no edit to the tool.
- `check-spec-adr.py` — Enforces the spec-discipline ADR rule for one pull request: a spec text change needs a numbered ADR in `spec/ADRs/`, or the `no-adr-needed` label. It diffs from the merge base of the base and head commits, so a base that moved after the branch point adds no changes. Standard library only, because the workflow runs it on the runner's `python3`.
- `check-swift-package-sync.py` — Verifies that the root and nested SwiftPM manifests stay equivalent.
- `check-swift-subscript-chains.py` — Rejects `]?.` (optional chaining on a subscript result), also split over two lines, in the repository's Swift files; Swift 6.4 at `-Onone` can return a non-nil member for a missing dictionary key there (#1462).
- `check-swift-forwarding-overrides.py` — Fails when a Swift base view-model member has no override in a forwarding decorator and no reviewed allowlist entry (#1933).
- `check-swift-debug-seams.py` — Fails when a Swift member named `...ForTesting` is declared or used outside `#if DEBUG` in `langs/swift/Sources/VMx` (#1934).
- `check-typescript-api.py` — Compares the built `@thekaveh/vmx` declarations, with chunk hashes and comments removed, with `langs/typescript/api/vmx.api.txt`; `--update` rewrites the baseline.
- `check-typescript-package.py` — Verifies the exact allowlisted contents of the TypeScript npm package.
- `check-typescript-schema-sync.py` — Asserts that TypeScript's tracked conformance schema copies match the spec.
- `check-version-consistency.py` — Cross-checks manifest versions, the compatibility matrix, changelog sections, and git tags; `--release-tag` adds the release preflight.
- `check-vue-package.py` — Checks the Vue adapter manifest name and peer dependencies, then fails on any missing or unexpected file in its npm payload (an exact allowlist).
- `check-workflow-pins.py` — Verifies immutable GitHub Action pins and their maintenance-ledger inventory.
- `compare-benchmarks.py` — Compares two benchmark reports and flags cases outside the noise band.
- `compare-coverage-runs.py` — Compares llvm-cov exports of repeated runs and lists where their coverage differs.
- `conformance_markers.py` — Shared conformance-ID vocabulary for the conformance checkers: the parsers for the `### XXX-NNN` headings and `> Exemptions:` lines of `spec/12-conformance.md`, each flavor's marker pattern, comment masking, and the marker readers. It is a module, not a command, and the checkers import it by name.
- `coverage-floors.json` — Recorded Rust and Swift coverage floors read by `check-coverage-floor.py`.
- `create-starter.py` — Generates an application starter from `starters/<channel>/` outside the checkout, installs the exact public package and runs its smoke test (channels: `typescript-node`, `python-console`, `swift-package`, `react-vite`). Each template directory has a file allowlist, so any stray file fails generation, including `__pycache__`, `.mypy_cache`, `node_modules` and `.build`. Remove ignored files with `git clean -fdX starters/` (list them first with `-n`). Run the Python channel with an interpreter outside the checkout, not `langs/python/.venv`.
- `differential-pilot.py` — The differential pilot (ADR-0352): `pilot --seed N --count C --budget-seconds B` generates lifecycle and collection traces, replays them on Python and TypeScript, and compares each step with the oracle and across flavors. The `generate`, `run-python`, `compare` and `shrink` subcommands run each stage alone.
- `differential/` — The pilot package: SplitMix64 generator, oracle, normalization table, Python and TypeScript runners, comparator, shrinker, `known.json` and the `traces/` folder of shrunk regression traces.
- `ensure-release-changelog-unreleased.py` — Restores the canonical Unreleased section after Release Please runs, and rewrites Release Please's `*` bullets and blank-line runs into the mdformat-clean form.
- `extract-release-notes.awk` — Extracts one changelog section for a flavor's GitHub Release (Python, TypeScript, React, Rust, Swift).
- `mypy.ini` — mypy configuration for the type check of `tools/` and `scripts/docs`; the `coverage` job of `conformance.yml` passes it with `--config-file` (#2577).
- `release-please-labels.py` — Moves a merged Python release PR to `autorelease: tagged` after its GitHub Release (`relabel`), and fails on one left at `autorelease: pending` (`check`).
- `render-conformance-matrix.py` — Renders a flavor's release conformance evidence as one per-ID Markdown matrix.
- `render-csharp-release-notes.py` — Renders C# GitHub Release notes from a selected-package manifest.
- `smoke-npm-consumer.py` — Installs and verifies `@thekaveh/vmx` from a local tarball or the public npm registry.
- `smoke-nuget-consumer.py` — Builds clean VMx consumers from local packages or the public NuGet feed.
- `smoke-react-consumer.py` — Packs core and the React adapter and verifies a fresh ESM/CJS SSR consumer.
- `smoke-rust-consumer.py` — Builds and runs VMx from a local `.crate` or the public crates.io registry.
- `smoke-swiftpm-consumer.py` — Resolves and runs VMx from a fresh public SwiftPM consumer package.
- `smoke-vue-consumer.py` — Packs core and the Vue adapter, checks one installed copy of each peer, and verifies a fresh ESM/CJS SSR consumer.

## 2. Pure-VM contract checks (notes-showcase)

Four lint-style scripts that lock in the Pure-VM contract and the
cross-flavor parity of the flagship notes-showcase apps under
`examples/<lang>/`. Each is
self-contained, runs from the repo root with no required arguments, and
exits 0 on success / non-zero with a per-line violation report on failure.

- `check-axaml-codebehind.py` — Avalonia view code-behind (`*.axaml.cs`)
  may only call `InitializeComponent()` or `AvaloniaXamlLoader.Load(this)`.
  A view is a partial class, so every other `.cs` file of the same app
  project that declares the view's `partial class` is checked the same way.
  Excludes `Views/Adapter/` (binding helpers, not views) and `bin/` / `obj/`.

- `check-textual-views.py` — Textual widget classes may define only
  `__init__` / `compose` / `on_mount` / `render`, `action_*` methods
  (≤ 1 statement each), and `on_*` event handlers (≤ 1 statement, no
  direct hub subscriptions). Statements inside `if`, `with`, `for`,
  `while`, `try` and `match` blocks count toward that limit. A hub
  subscription is any `subscribe(...)` call whose receiver chain reaches a
  hub, including one nested in an argument or made through a local alias.
  Excludes `views/adapter/**`.

- `check-layer-imports.py` — enforces the layered import direction for
  the C#, Python, and TypeScript flagship examples:

  Models → Models only
  ViewModels → Models + ViewModels (plus the `Views.Adapter` sub-layer,
  which is treated as a peer because frameworks like Avalonia need
  INPC-aware sidecars co-located with the VM).
  Views → anywhere.

  Every reference to another layer is checked, including Python relative
  and `from notes_showcase import views` imports, C# alias, `global using`
  and qualified names, and TypeScript `export ... from`, dynamic `import()`
  and multi-line imports. Comments are ignored. A Python file that does not
  parse is reported as a violation.

  The Swift flagship is intentionally outside this script: its core/view split
  is enforced by SwiftPM target boundaries (`NotesShowcaseCore` vs
  `NotesShowcase`) plus Swift compile checks.

- `check-showcase-parity.py` — verifies each flavor ships the eleven
  canonical VM test files (`workspace_vm`, `notebooks_root_vm`,
  `notebook_vm`, `notes_view_vm`, `note_vm`, `note_form_vm`,
  `status_bar_vm`, `notifications_vm`, `capability_actions_vm`,
  `theme_vm`, `in_memory_repository`) and a test marker for every
  `THEME-NNN` scenario ID that `spec/12-conformance.md` declares.

A fifth check is the React ESLint rule under
`examples/typescript/react/notes-showcase/eslint.config.js` —
`no-restricted-imports` on `src/views/components/**/*.{ts,tsx}` blocks
`useState` and `useReducer`, steering authors to the adapter hooks
(`useVm`, `useCommand`, `useDerivedProperty`).

Run all five from the repo root:

```bash
python3 tools/check-axaml-codebehind.py
python3 tools/check-textual-views.py
python3 tools/check-layer-imports.py
python3 tools/check-showcase-parity.py
( cd examples/typescript/react/notes-showcase && npm exec --no -- eslint src/views/components )
```

<!-- Future tooling ideas (matrix generator, spec-to-docs renderer) are tracked as
GitHub issues rather than carried inline here, so this README stays a description
of what exists rather than what might exist someday. -->
