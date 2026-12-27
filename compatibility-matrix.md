# Spec ↔ language compatibility matrix

Updated alongside spec and flavor releases.

## 1. Matrix

| spec  | python          | csharp          | typescript      | swift           | rust          |
| ----- | --------------- | --------------- | --------------- | --------------- | ------------- |
| 3.30.x | 3.30.0[^current] <!-- x-release-please-version --> | 3.30.0[^current] | 3.31.0[^current] | 4.0.0[^current] | 0.36.0–0.37.0[^rust] |
| 3.29.x | —[^source-3-29] | —[^source-3-29] | 3.30.0 (installable)[^typescript-3-30] | —[^source-3-29] | 0.35.0[^source-3-29] |
| 3.28.x | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | 0.34.0[^source-3-24-28] |
| 3.27.x | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | 0.33.0[^source-3-24-28] |
| 3.26.x | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | 0.32.0[^source-3-24-28] |
| 3.25.x | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | 0.31.0[^source-3-24-28] |
| 3.24.x | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | —[^source-3-24-28] | 0.30.0[^source-3-24-28] |
| 3.23.x | 3.23.0–3.23.1 (3.23.0 installable)[^python-3-23-1] | —[^source-3-23] | —[^source-3-23] | 3.24.0 (installable)[^swift] | 0.27.0–0.29.0[^source-3-23] |
| 3.22.x[^source-only] | 3.22.0–3.22.1 | 3.22.0–3.22.1 | 3.23.0–3.23.1 | 3.22.0–3.23.0 | 0.24.0–0.26.0 |
| 3.21.x[^source-only] | 3.21.0 | 3.21.0 | 3.22.0 | 3.21.0 | 0.23.0[^rust-source] |
| 3.20.x[^legacy-semantic-tag-only] | —[^source-3-20] | —[^source-3-20] | —[^source-3-20] | 3.20.0 (installable) | 0.20.0–0.22.0[^rust-source] |
| 3.19.x[^source-only] | 3.19.0 | 3.19.0 | 3.19.0 | 3.19.0 | 0.19.0[^rust-source] |
| 3.18.x[^source-only] | 3.18.0 | 3.18.0 | 3.18.0 | 3.18.0 | 0.18.0[^rust-source] |
| 3.17.x[^source-only] | 3.17.0 | 3.17.0 | 3.17.0 | 3.17.0 | 0.17.0[^rust-source] |
| 3.16.x[^source-only] | 3.16.0 | 3.16.0 | 3.16.0 | 3.16.0 | 0.16.0[^rust-source] |
| 3.15.x[^source-only] | 3.15.0 | 3.15.0 | 3.15.0 | 3.15.0 | 0.15.0[^rust-source] |
| 3.14.x[^source-only] | 3.14.0 | 3.14.0 | 3.14.0 | 3.14.0 | 0.14.0[^rust-source] |
| 3.13.x[^source-only] | 3.13.0 | 3.13.0 | 3.13.0 | 3.13.0 | 0.13.0[^rust-source] |
| 3.12.x[^source-only] | 3.12.0 | 3.12.0 | 3.12.0 | 3.12.0 | 0.12.0[^rust-source] |
| 3.11.x[^source-only] | 3.11.0 | 3.11.0 | 3.11.0 | 3.11.0 | 0.11.0[^rust-source] |
| 3.10.x[^source-only] | 3.10.0 | 3.10.0 | 3.10.0 | 3.10.0 | 0.10.0[^rust-source] |
| 3.9.x[^source-only] | 3.9.0 | 3.9.0 | 3.9.0 | 3.9.0 | 0.9.0[^rust-source] |
| 3.8.x[^source-only] | 3.8.0 | 3.8.0 | 3.8.0 | 3.8.0 | 0.8.0[^rust-source] |
| 3.7.x[^source-only] | 3.7.0 | 3.7.0 | 3.7.0 | 3.7.0 | 0.7.0[^rust-source] |
| 3.6.x[^source-only] | 3.6.0 | 3.6.0 | 3.6.0 | 3.6.0 | 0.6.0[^rust-source] |
| 3.5.x[^source-only] | 3.5.0 | 3.5.0 | 3.5.0 | 3.5.0 | 0.5.0[^rust-source] |
| 3.4.x[^source-only] | 3.4.0 | 3.4.0 | 3.4.0 | 3.4.0 | 0.4.0[^rust-source] |
| 3.3.x[^source-only] | 3.3.0 | 3.3.0 | 3.3.0 | 3.3.0 | 0.3.0[^rust-source] |
| 3.2.x[^source-only] | 3.2.0 | 3.2.0 | 3.2.0 | 3.2.0 | 0.2.0[^rust-source] |
| 3.1.x | 3.1.0 (installable) | —[^source-3-1] | —[^source-3-1] | —[^source-3-1] | 0.1.0[^rust-source] |
| 3.0.x[^source-only] | 3.0.0 | 3.0.0 | 3.0.0 | 3.0.0 | — |
| 2.6.x | 2.6.0–2.6.1 (installable) | 2.6.0[^tag-only] | 2.6.0[^tag-only] | 2.6.0 (subset)[^swift-subdir] | —             |
| 2.5.x[^source-only] | 2.5.0 | 2.5.0 | 2.5.0 | 2.5.0 | — |
| 2.4.x | 2.4.0[^tag-only] | 2.4.0[^tag-only] | 2.4.0[^tag-only] | 2.4.0 (subset)[^swift-subdir] | —             |
| 2.3.x | 2.3.0[^tag-only] | 2.3.0[^tag-only] | 2.3.0[^tag-only] | —               | —             |
| 2.2.x | 2.2.0[^tag-only] | 2.2.0[^tag-only] | 2.2.0[^tag-only] | —               | —             |
| 2.1.x | 2.1.0[^tag-only] | 2.1.0[^tag-only] | 2.1.0[^tag-only] | —               | —             |
| 2.0.x | 2.0.0[^tag-only] | 2.0.0[^tag-only] | 2.0.0[^tag-only] | —               | —             |
| 1.1.x[^source-only] | 1.1.0–1.2.0 | 1.1.0–1.2.0 | 1.1.0–1.2.0 | — | — |
| 1.0.x | 1.0.0[^tag-only] | 1.0.0[^tag-only] | —               | —               | —             |

## 2. Notes

A bare `—` cell indicates that this flavor has no version for that spec line. A
`—` cell with a source footnote names source versions of that flavor that were
never tagged or published. A cell shows the version range of the flavor that
implements the spec line (e.g. `1.0.0` or `1.0.0–1.2.x` once minor/patch
releases follow). A row marked `[^source-only]` lists source versions only.

A cell with the
`[^tag-only]` footnote names a tagged version that was never published to its
registry. A cell with the `[^swift-subdir]` footnote names a tagged Swift
version that SwiftPM cannot resolve from the repository URL. The mark
`(installable)` names a version that a user can install today from PyPI, npm,
or SwiftPM; in a range, the mark names the installable version.

Every flavor covers every library conformance ID in `spec/12-conformance.md`.
The `THEME-00x` scenario IDs live in the flagship example apps. `spec/HISTORY.md` records the
release and ADR that added each group of IDs. Swift has member-level parity with C#,
Python, and TypeScript. Rust's recorded public-surface and behavior
differences and its open items are listed in the disposition of the parity
ledger, `docs/maintenance/2026-07-16-rust-capability-parity.md` §12.6.

[^current]: C# 3.30.0, Python 3.30.0, TypeScript 3.31.0, and Swift 4.0.0 are
the unreleased source lines implementing spec 3.30.0. Swift 3.31.0 also
implemented spec 3.30.0 as a source version; Swift 4.0.0 superseded it before
any tag. Swift 4.0.0 is a major version because its tree walks now throw; the
Swift CHANGELOG records why.

    Python 3.23.0 is publicly installable from PyPI, Swift 3.24.0 through
    SwiftPM, and TypeScript 3.30.0 from npm. The C# public package remains
    pending; its release job refuses to green-skip a publish without configured
    credentials.

[^typescript-3-30]: TypeScript 3.30.0 implements spec 3.29.0 and is published on
npm as `@thekaveh/vmx` (`typescript-v3.30.0`, 2026-10-16).

[^source-3-29]: C# 3.29.0, Python 3.29.0, Swift 3.30.0, and Rust 0.35.0
implemented spec 3.29.x as validated source lines but were never tagged or
published. The Rust cell records source history, as for earlier Rust rows.

[^swift]: Swift 3.24.0 is publicly installable from the repository root through
the immutable `v3.24.0` semantic tag. The matching `swift-v3.24.0` operational
tag and [GitHub Release](https://github.com/thekaveh/VMx/releases/tag/swift-v3.24.0)
point to the same verified `main` commit.

[^rust]: Rust is a source-tree, catalog-complete flavor promoted by ADR-0081.
Source versions 0.36.0 and 0.37.0 implement spec 3.30.0; the current one is
0.37.0, which declares `MIN_SPEC_VERSION = "3.30.0"` and carries behavioral
tests for every library conformance ID. The parity ledger
`docs/maintenance/2026-07-16-rust-capability-parity.md` records its member
evidence, recorded differences, and open items. Rust is not published to
crates.io.

[^rust-source]: Rust `0.1.0` through `0.23.0` are source-tree versions that
record historical parity for spec 3.1.x through 3.21.x. They were not published
to crates.io and do not imply corresponding `rust-v*` tags or releases. Rust
`0.20.0` through `0.22.0` record spec 3.20.x, and Rust `0.23.0` records spec
3.21.x.

[^source-3-23]: C# 3.23.0, Python 3.23.2–3.23.3, TypeScript 3.24.0–3.24.1,
and Rust 0.27.0–0.29.0 implemented spec 3.23.x as validated source lines but
were never tagged or published, so the row lists only the tagged Python and
Swift releases. The Rust versions are recorded as source history, as for
earlier Rust rows.

[^source-3-24-28]: Spec 3.24.x to 3.28.x exist only as validated source lines.
They were never tagged or published, so these rows list no releases. The Rust
cells record source history, as for earlier Rust rows. The other flavors'
source versions per spec line are:

    - 3.24.x: C# 3.24.0, Python 3.24.0, TypeScript 3.25.0, Swift 3.25.0.
    - 3.25.x: C# 3.25.0, Python 3.25.0, TypeScript 3.26.0, Swift 3.26.0.
    - 3.26.x: C# 3.26.0, Python 3.26.0, TypeScript 3.27.0, Swift 3.27.0.
    - 3.27.x: C# 3.27.0, Python 3.27.0, TypeScript 3.28.0, Swift 3.28.0.
    - 3.28.x: C# 3.28.0, Python 3.28.0, TypeScript 3.29.0, Swift 3.29.0.

[^source-3-20]: C# 3.20.0–3.20.1, Python 3.20.0–3.20.1, and TypeScript
3.20.0–3.21.1 implemented spec 3.20.x as source lines that were never tagged or
published. The untagged Swift 3.20.1 source line is not listed in this row.

[^source-3-1]: C# 3.1.0, TypeScript 3.1.0, and Swift 3.1.0 implemented spec
3.1.x as source lines that were never tagged or published. Python 3.1.0 is
tagged and on PyPI, so it is the installable version in this row.

[^tag-only]: These versions are tagged (`csharp-v*`, `typescript-v*`, and
`python-v*`) but were never published: C# 1.0.0, 2.0.0 to 2.4.0, and 2.6.0,
TypeScript 2.0.0 to 2.4.0 and 2.6.0, and Python 1.0.0 and 2.0.0 to 2.4.0. NuGet,
npm, and PyPI do not serve these versions, and none of these tags has a GitHub
Release. At the 2.x tags, the release workflow published to NuGet and npm only
when a `NUGET_API_KEY` or `NPM_TOKEN` secret was set. `csharp-v1.0.0` and
`python-v1.0.0` predate the release workflow, and GitHub Actions lists no
release run for the Python 2.0.0 to 2.4.0 tags. TypeScript 2.0.0 to 2.3.0 used
the npm package name `vmx`, which a different project owns; TypeScript 2.4.0
renamed the package to `@thekaveh/vmx`. Python 2.6.0, 2.6.1, and 3.1.0 are on
PyPI.

[^source-only]: The listed flavor versions of a row marked with this footnote
were validated source lines but were never tagged or published. They remain
compatibility history, not release claims.

[^swift-subdir]: Swift 2.4.0 and 2.6.0 are tagged (`v2.4.0`, `swift-v2.4.0`,
`v2.6.0`, and `swift-v2.6.0`), but at those tags `Package.swift` exists only
under `langs/swift`. SwiftPM reads the manifest at the repository root, so it
cannot resolve these versions from the repository URL.

[^legacy-semantic-tag-only]: Spec 3.20.0 predates the canonical `spec-v*`
namespace and has no `spec-v3.20.0` tag. The existing immutable `v3.20.0` tag
belongs to the Swift 3.20.0 package for SwiftPM; it is historical evidence, not
a namespace future specification releases reuse.

[^python-3-23-1]: Python 3.23.1 is tagged (`python-v3.23.1`) and has a GitHub
Release, but it never reached PyPI. Nobody approved its `pypi-python`
deployment, and GitHub failed the job after 30 days. PyPI's latest Python
release is 3.23.0.

## 3. React adapter compatibility

| Adapter | VMx TypeScript | React | RxJS | Registry status |
| --- | --- | --- | --- | --- |
| 0.2.0 | ^3.31.0 | ^18.3.1 or ^19.0.0 | ^7.8.0 | source version, not yet published |
| 0.1.2 | ^3.24.1 | ^18.3.1 or ^19.0.0 | ^7.8.0 | tagged (`react-v0.1.2`), not published on npm |
| 0.1.1 | ^3.24.1 | ^18.3.1 or ^19.0.0 | ^7.8.0 | published on npm (`react-v0.1.1`, 2026-10-16) |

`@thekaveh/vmx-react` uses independent SemVer and `react-v*` release tags. A
core release requires an adapter release only when the supported API or peer
range changes.

## 4. C# companion packages

The C# core package `VMx` ships with two opt-in companion assemblies. Each
versions independently, starting from 1.0.0 (ADR-0013), and declares the spec
version that its own feature surface implements.

| Package                                | Current | Spec   |
| -------------------------------------- | ------- | ------ |
| `VMx.Extensions.DependencyInjection`   | 2.1.1   | 2.1.x  |
| `VMx.Notifications`                    | 1.2.0   | 3.30.x |

The **Spec** column is the spec revision that each companion's own feature
surface implements. It is not the core dependency: both companions reference
the `VMx` 3.30.0 core project. `VMx.Extensions.DependencyInjection` packs with
the minimum `VMx >= 3.30.0`. `VMx.Notifications` calls `VMx` internals, so it
packs with `VMx` `[3.30.0, 4.0.0)` and accepts only the VMx major it was built
against. Each VMx major needs a `VMx.Notifications` release (ADR-0411).

The DI companion is at packaging-only patch 2.1.1 because the historical core
tag `csharp-v2.1.0` is immutable. Companion releases now use the
package-specific `csharp-notifications-v*` and `csharp-dependency-injection-v*`
tags, so that collision cannot recur. The DI version is not rewound.

The package names become registry links only after their first NuGet
publication. These source versions do not claim that the packages are
published.

## 5. Vue adapter compatibility

| Adapter | VMx TypeScript | Vue | RxJS | Registry status |
| --- | --- | --- | --- | --- |
| 0.1.0 | ^3.30.0 | ^3.5.0 | ^7.8.0 | source version, not yet published |

`@thekaveh/vmx-vue` uses independent SemVer and `vue-v*` release tags
([ADR-0428](spec/ADRs/0428-vue-adapter-package.md)). A core release requires an
adapter release only when the supported API or peer range changes.
