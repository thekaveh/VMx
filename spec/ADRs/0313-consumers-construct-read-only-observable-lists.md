# ADR 0313 — Consumers construct read-only observable lists

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 21 §3.7, chapter 12 `COL-093`)
- **Related:** [ADR-0026](0026-granular-observable-list.md),
  [ADR-0193](0193-collection-views-positions-and-python-reverse.md),
  [ADR-0208](0208-rust-collection-local-events-and-paging-notifications.md), #1861.

## 1. Context

VMx is one specification with five flavors. `ReadOnlyObservableList<T>` is a live
facade over one `ObservableList<T>`: it has every read and subscribe member, no
mutator and no batch member (chapter 21 §4.2). Until now the spec introduced the
type only as the type of the `ObservableDictionary` key views `Keys1` and `Keys2`,
and it did not say who may construct one.

The five flavors differ at `38e86db7`:

| Flavor     | File                                                               | Constructor                                                 |
| ---------- | ------------------------------------------------------------------ | ----------------------------------------------------------- |
| C#         | `langs/csharp/src/VMx/Collections/ReadOnlyObservableList.cs`       | `internal ReadOnlyObservableList(ObservableList<T> source)` |
| Python     | `langs/python/src/vmx/collections/observable_list.py`              | public `__init__(self, source)`                             |
| TypeScript | `langs/typescript/src/collections/readOnlyObservableList.ts`       | `constructor(source)`, tagged `@internal`                   |
| Swift      | `langs/swift/Sources/VMx/Collections/ReadOnlyObservableList.swift` | `init(_ source:)`, module-internal                          |
| Rust       | `langs/rust/src/collections.rs`                                    | private `fn new(list: ObservableList<T>) -> Self`           |

No example or consumer constructs a facade today. The need, a view-model that
exposes an owned list without mutators, is inferred from the Python docstring "A
consumer handed this view". A consumer who ports such a Python view-model finds no
way to build the facade in C#, Swift or Rust.

## 2. Decision

1. A consumer can construct a `ReadOnlyObservableList<T>` over an `ObservableList<T>`
   that it owns, in all five flavors, through the source-taking constructor:
   `new ReadOnlyObservableList<T>(list)` in C#, `ReadOnlyObservableList(list)` in
   Python and Swift, `new ReadOnlyObservableList(list)` in TypeScript, and
   `ReadOnlyObservableList::new(list)` in Rust.
1. Chapter 21 §3.7 states the rule. A view-model that exposes an owned list read-only
   creates one facade per list and returns that facade on every read.
1. `COL-093` tests the rule in each flavor.

The decision was settled in the readiness revision of 2026-12-03 (#1861).

**Why:**

- Python's constructor is already public, and it predates the key views (ADR-0193).
  TypeScript's `.d.ts` already exports its constructor. Making construction
  library-only would remove released API in both flavors and force major versions.
- C#, Swift and Rust only add a member. C# lists the type in
  `PublicAPI.Unshipped.txt` because it is new in 3.30.0, and Rust has no released crate.
- One constructor shape in all five flavors keeps one rule. The private Rust
  `new(list)` already takes the source.
- The C# facade attaches six handlers to its source (`ReadOnlyObservableList.cs`
  L35–L47 at `38e86db7`). Creating a facade per read would attach handlers per read,
  so the spec asks for one facade per list.

## 3. Consequences

- C#, Swift and Rust add a public constructor. The change is additive, and no
  existing call changes. C# records the new member in `PublicAPI.Unshipped.txt`.
- TypeScript drops the `@internal` tag from its constructor, so the tag no longer
  contradicts the published declaration.
- Python makes no code change. Its class docstring gains a sentence that names
  chapter 21 §3.7.
- The facade reads through to its source and stays attached to it for the source's
  lifetime. A view-model that exposes an owned list read-only creates one facade per
  list.
- No version moves. The spec stays at 3.30.0, and each package keeps its unreleased
  source version in its CHANGELOG.

## 4. Rejected alternatives

- **Library-only construction.** It breaks Python and TypeScript, which already expose
  the constructor, for no evidenced gain. The facade is read-only whoever builds it.
- **A Rust `ObservableList::read_only()` method.** It adds a second entry-point shape
  that no other flavor has. Rust keeps the source-taking constructor, as the other
  four flavors do.
