# ADR 0463 — Flavor admission gates, a candidate ranking and maturity stages

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (one wording change in chapter 12, no normative change)
- **Extends:** [ADR-0002](0002-rx-as-reactive-primitive.md) §4
- **Clarifies:** [ADR-0080](0080-rust-flavor-feasibility.md) §2 and
  [ADR-0081](0081-rust-full-parity-cutover.md) §2
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0103](0103-rust-owned-hot-stream-facade.md),
  [ADR-0462](0462-conformance-catalog-has-no-export-or-profiles.md), #56, #67, #414, #1716,
  #1726, #1727, #1728.

## 1. Context

#414 asked for a Kotlin flavor and #1727 for a Dart flavor. The only rule for a new flavor is
ADR-0002 §4: the language needs a comparable Rx port, or an ADR that maps the semantics.
Nothing says what else a candidate needs, or which candidate comes first.

- **No demand is on record.** Before this ADR, no tracked file named Dart, Flutter, Android,
  Unreal or Godot. Kotlin appeared in ADR-0002 and, as an unknown flavor, in two test files.
  Qt appeared in ADR-0444, as an example of a file dialog. The known consumer applications use
  existing flavors.
- **Two flavors are not published.** C# and Rust are complete in source, but NuGet and
  crates.io serve no version (#56, #67).
- **The cost grows.** The catalog had 281 library IDs when ADR-0081 promoted Rust. It has 611
  now, and a new flavor implements all of them.

The words for the maturity of a flavor also have no order. The repository uses "planned",
"experimental", "stable", "full-parity", "catalog-complete", "member-aligned" and
"source-tree".

## 2. Decision

### 2.1 Admission gates

VMx admits a candidate only when all four gates hold and an admission ADR records the evidence:

- **G1, demand.** Two consumer applications commit to the flavor. The repository owner records
  both in a comment on the issue of the candidate.
- **G2, maintenance.** Such an owner comment names a maintainer, the CI runners and toolchain
  versions, and the registry and package name.
- **G3, reactive mapping.** This is the rule of ADR-0002 §4. The stream type of the language
  meets [chapter 03 §3](../03-messages.md): a synchronous `Send`, no replay, and completion on
  dispose. Otherwise, the admission ADR maps a VMx-owned hot stream, as ADR-0103 does for Rust.
- **G4, release readiness.** Every catalog-complete flavor is published. Today, this needs both
  commands to print `200`. Both print `404` on 2026-12-23.

```bash
curl -s -o /dev/null -w '%{http_code}\n' https://api.nuget.org/v3-flatcontainer/vmx/index.json
curl -s -o /dev/null -w '%{http_code}\n' -A 'VMx-release-verifier/1.0 (https://github.com/thekaveh/VMx)' https://crates.io/api/v1/crates/vmx-rs
```

### 2.2 Ranking

Scores run from 0 to 3, and higher is better. They are the judgement of the owner. They order
the candidates that pass every gate, and they never admit one.

| Candidate                 | UI reach | Native hot stream | Language fit | Registry and CI | Low overlap | 3D host reach | Low upkeep | Demand | Total |
| ------------------------- | -------- | ----------------- | ------------ | --------------- | ----------- | ------------- | ---------- | ------ | ----- |
| Dart (Flutter)            | 3        | 3                 | 2            | 3               | 1           | 1             | 3          | 0      | 16    |
| Kotlin (Android, Compose) | 3        | 1                 | 3            | 1               | 1           | 1             | 1          | 0      | 11    |
| C++ (Unreal, Qt)          | 3        | 0                 | 2            | 0               | 2           | 3             | 0          | 0      | 10    |

GDScript (9), Go (8) and Java (7) were judged below C++ and have no score per column.

| Column            | 0                                               | 3                                                                      |
| ----------------- | ----------------------------------------------- | ---------------------------------------------------------------------- |
| UI reach          | No mainstream toolkit                           | Ships apps on mobile and desktop                                       |
| Native hot stream | No common stream type                           | The standard stream meets chapter 03 §3.1 (1: VMx must own the stream) |
| Language fit      | Most primitives need a divergence ADR           | Classes, closures, async cancellation and explicit disposal need none  |
| Registry and CI   | No single public registry                       | One registry, with publishing from GitHub Actions on Linux             |
| Low overlap       | An official MVVM library covers the same ground | No incumbent (1: a widely used one)                                    |
| 3D host reach     | None                                            | A major 3D engine uses the language for its UI                         |
| Low upkeep        | A new threading and ownership model per host    | An existing flavor ports nearly one to one                             |
| Demand            | No commitment on record                         | Two commitments (G1)                                                   |

The sources of the cells follow. Every page was read on 2026-12-23. The source of each Demand
cell is §1. The sources do not settle the 3D host reach of Dart and Kotlin: they name no 3D
engine, and the score of 1 is a judgement.

**Dart**

- UI reach: <https://docs.flutter.dev/reference/supported-platforms> lists Android, iOS, macOS,
  Windows, Linux and web.
- Native hot stream:
  <https://api.dart.dev/dart-async/StreamController/StreamController.broadcast.html>. A
  broadcast stream keeps no event without a listener, and `sync: true` delivers during `add`.
- Language fit: <https://dart.dev/language>.
- Registry and CI: <https://dart.dev/tools/pub/automated-publishing>.
- Low overlap: <https://docs.flutter.dev/app-architecture/recommendations> strongly recommends
  MVVM. `https://pub.dev/api/packages/<name>/score` gives these downloads in 30 days:
  `flutter_riverpod` 4,896,785, `flutter_bloc` 2,595,877 and `provider` 1,645,579.
- 3D host reach: the supported-platforms page.
- Low upkeep: `langs/typescript/src/services/messageHub.ts` has the shape that a Dart hub would
  copy.

**Kotlin**

- UI reach: <https://developer.android.com/topic/architecture/ui-layer> and
  <https://kotlinlang.org/compose-multiplatform/> (Android, iOS, desktop and web).
- Native hot stream:
  <https://kotlinlang.org/api/kotlinx.coroutines/kotlinx-coroutines-core/kotlinx.coroutines.flow/-shared-flow/>.
- Language fit: <https://kotlinlang.org/docs/coroutines-overview.html>.
- Registry and CI:
  <https://kotlinlang.org/docs/multiplatform/multiplatform-publish-libraries-to-maven.html>
  (PGP signatures) and
  <https://kotlinlang.org/docs/multiplatform/multiplatform-publish-lib-setup.html> (final Apple
  binaries need a Mac to build and test).
- Low overlap: <https://developer.android.com/jetpack/androidx/releases/lifecycle> (`ViewModel`
  supports Kotlin Multiplatform from 2.8.0), <https://github.com/arkivanov/Decompose> and
  <https://github.com/arkivanov/MVIKotlin>.
- 3D host reach: the UI-layer page.
- Low upkeep: ADR-0103. Rust needed its own stream, and Kotlin would too.

**C++**

- UI reach: <https://doc.qt.io/qt-6/supported-platforms.html> and
  <https://dev.epicgames.com/documentation/en-us/unreal-engine/umg-viewmodel-for-unreal-engine>.
- Native hot stream: <https://doc.qt.io/qt-6/signalsandslots.html> and
  <https://dev.epicgames.com/documentation/en-us/unreal-engine/delegates-and-lambda-functions-in-unreal-engine>.
  Qt signals and Unreal delegates share no stream type.
- Language fit: <https://en.cppreference.com/w/cpp/language/raii>.
- Registry and CI: <https://vcpkg.io/en/> and <https://conan.io/center> are two registries.
- Low overlap: the Unreal page above (the UMG Viewmodel plugin, in beta) and
  <https://doc.qt.io/qt-6/qtqml-syntax-propertybinding.html>.
- 3D host reach: the Unreal page above.
- Low upkeep: the stream and registry sources above.

### 2.3 Decisions

VMx declines Dart, Kotlin, C++, GDScript, Go and Java for now. G1, G2 and G4 hold for none
of them.

Reopen a candidate when an owner comment on its issue meets G1 and G2, and both commands of G4
print `200`. A closed issue can take that comment, and a candidate without an issue gets one. A
new admission ADR then checks G3.

**Kotlin.** A bare `SharedFlow` cannot be the message hub. Without a buffer, `emit` suspends
until every subscriber receives the value. A shared flow never completes and cannot represent a
failure. Chapter 03 §3.1 needs a synchronous `Send`, and §3.3 needs a hub that is disposed
during a transaction to complete its stream. So G3 needs a VMx-owned hot stream, as Rust has.
AndroidX `ViewModel`, Decompose and MVIKotlin are incumbents, so an admission ADR also states
what VMx adds: one specification with conformance tests in each language. A staged prototype
would have a subset manifest for the coverage check, but the execution check has no subset
option (#1728).

**Dart.** `StreamController.broadcast(sync: true)` meets chapter 03 §3.1. The SDK refuses an
`add` while another `add` runs, so a hub needs its own first-in, first-out queue, as the
TypeScript hub has. One isolate is one thread, so the wait-for graph of ADR-0172 does not apply.

### 2.4 Maturity stages

| Stage            | Meaning                                                                                                                                               | Check to reach the next stage                                                                                                                                                                                                   |
| ---------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| candidate        | An open assessment issue, and no code under `langs/`                                                                                                  | An admission ADR records that G1 to G4 hold                                                                                                                                                                                     |
| planned          | Code under `langs/<flavor>/`. CI runs its tests, and a subset manifest tracks its progress (ADR-0462). CI does not yet require the full catalog of it | With the subset manifest removed, `python3 tools/check-conformance-coverage.py --require <flavor>` exits 0 and the execution check passes. A promotion ADR then makes CI require the full catalog, as ADR-0065 and ADR-0081 did |
| catalog-complete | CI requires the flavor in the coverage and execution checks                                                                                           | No member-parity item is open, and an ADR records each remaining difference                                                                                                                                                     |
| member-aligned   | Catalog-complete, with the same public members as the other member-aligned flavors in its own idiom (ADR-0006)                                        | None: this is the last stage                                                                                                                                                                                                    |

Publication is separate from the stage. A flavor is **published** when its registry serves a
version, and **source-tree** before that. The registry of Swift is the set of `vX.Y.Z` Git tags,
which SwiftPM resolves. `docs/versions.yaml` holds the published versions.

| Flavor                    | Stage            | Publication |
| ------------------------- | ---------------- | ----------- |
| Python, TypeScript, Swift | member-aligned   | published   |
| C#                        | member-aligned   | source-tree |
| Rust                      | catalog-complete | source-tree |

The stages are those of `AGENTS.md` §1. Rust still has open member items, such as #1840 and
#1843.

New text uses these names. Read the older words like this:

- "experimental" means planned;
- "stable" and "full-parity", said of a flavor, mean catalog-complete;
- "full-parity source flavor" means catalog-complete and source-tree.

### 2.5 Foreign-function bindings

A core in one language that another language calls through a foreign-function interface, such as
a Rust core with Kotlin bindings, is not a flavor. ADR-0006 asks for an idiomatic API in each
language, and a binding inherits the threading and ownership of its core. It can ship only as a
package of the flavor that holds the core. Such a package needs G1 and G2.

## 3. Consequences

- No flavor, package, version, conformance ID or library behavior changes.
- The introduction of chapter 12 says "catalog-complete" where it said "marked stable".
- This ADR answers #414 and #1727, so neither needs work of its own.
- The scaffold for a new flavor (#1728) has value only after an admission.

## 4. Rejected alternatives

- **Admit the candidate with the top score, Dart.** No consumer stands behind a score.
- **Build a Dart or Kotlin prototype first.** G1 fails before the evidence of a prototype could
  matter.
- **Start a new flavor while C# or Rust is unpublished.** It splits the release work that #56
  and #67 still need.
- **Count a shared core behind a foreign-function interface as a flavor.** §2.5 gives the
  reason.
