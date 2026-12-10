# ADR 0326 — Consumer view-models use their own constructors

- **Status:** Accepted
- **Date:** 2026-12-10
- **Spec version:** 3.30.0 (no chapter text and no conformance ID)
- **Clarifies:** [ADR-0035](0035-builder-audit-followthrough.md) §2, deferred item MT1.
  Related: [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0055](0055-v3-positional-options-construction.md),
  [ADR-0235](0235-commands-created-and-owned-with-tracked-predicates.md),
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md),
  #1583, #1585 and #1593.

## 1. Context

A flavor is one of the five implementations: C#, Python, TypeScript, Swift and Rust.
A view-model (VM) that adds its own options or commands is a subclass of a library
VM. The library builders construct only the shipped classes, so a consumer subclass
gets a builder only when the consumer writes one.

The four notes-showcase flagships under `examples/` each hand-write a builder for each
subclass. They hold 43 builders and 2,744 lines in total. In Python and
TypeScript the `NoteVM` constructor is public, and its builder copies the constructor's
fields into it. In C# and Swift the constructor is private, so the builder is the only
public way in.

| Flavor     | `NoteVM` file                                                                     | Constructor                                      | Builder lines                                |
| ---------- | --------------------------------------------------------------------------------- | ------------------------------------------------ | -------------------------------------------- |
| Python     | `examples/python/textual/notes_showcase/src/notes_showcase/viewmodels/note_vm.py` | public, keyword-only (line 50), `hint` required  | `builder()` 227-231, `NoteVMBuilder` 243-312 |
| TypeScript | `examples/typescript/react/notes-showcase/src/viewmodels/noteVM.ts`               | public options object (line 48), `hint` required | `builder()` 225-227, `NoteVMBuilder` 230-337 |
| C#         | `examples/csharp/avalonia/NotesShowcase/ViewModels/NoteVM.cs`                     | private (line 125)                               | `Builder()` 203-204, `NoteVMBuilder` 206-281 |
| Swift      | `examples/swift/notes-showcase/Sources/NotesShowcaseCore/ViewModels/NoteVM.swift` | private (line 157)                               | `builder()` 242-247, `NoteVMBuilder` 249-348 |

Line numbers are at `38e86db7`.

The library base constructors do not check for a missing hub at run time in any flavor
(for example `langs/csharp/src/VMx/Components/ComponentVMBase.cs:828-849`). Their
parameter types require it.

A subclass inherits the static `builder()` and `create()` of `ComponentVMOf` in Python.
They build the base class, not the subclass. The Python `NoteVM` hides `builder()` with
an override and `# type: ignore[override]`.

## 2. Decision

A consumer VM subclass is constructed by its own constructor (path (a)). The
constructor takes the library option names (`name`, `hint`, `model`, `hub`,
`dispatcher`) and its own options, and passes the library options to the base
constructor. Its parameter types make `name`, `model`, `hub` and `dispatcher` required,
so a missing one is a compile or type error. The C# constructor also calls
`BuilderValidationException.Require` for each of them, because a null reference still
compiles there. VMx adds no factory setter to the component, composite, group or
aggregate builders (path (b)) and no builder base class (path (c)). ADR-0035 deferred
item MT1 (a TypeScript builder base class) is closed as not adopted. Rust is unchanged:
it has no subclassing, and its flagship `NoteVm` composes a `ComponentVm` field.

The reasons are these.

- ADR-0236 §2.3 rule 1 constructs a member through the consumer type's constructor:
  `new Type({ ...options, hub: owner.hub, dispatcher: ... })` in TypeScript. That is
  path (a). Paths (b) and (c) would add a second construction vocabulary beside it.
- ADR-0235 §2.1 keeps plan D13 declined: builders get no owner method. A builder step
  cannot register ownership, so a consumer builder adds no capability that a
  constructor lacks.
- The flagship builders copy constructor fields. The TypeScript `NoteVM` already has a
  public options constructor, and `NoteVMBuilder` stores the same ten fields and calls
  it. Python, C# and Swift have the same shape.
- The copies break spec 10 §3. The Python builder raises `ValueError` and creates a
  private hub and dispatcher when none is set, and the TypeScript builder throws a plain
  `Error`. A constructor with required parameters has no such second path.
- The Python and TypeScript pilots were prototyped at `38e86db7`. In TypeScript,
  `noteVM.ts` shrinks by 116 lines, the two callers in `src` shrink by 2 lines, and the
  flagship passes `tsc`, ESLint and 323 tests. In Python, `note_vm.py` shrinks by 81
  lines, and the flagship passes ruff, `mypy --strict` and 371 tests. The NiceGUI
  example that imports it passes 23 tests.
- Consumers already work this way. A private TypeScript client has 54 subclasses built
  with constructors, and aws-tui composes a builder-built `ComponentVM` in a plain class.
- The readiness revisions of #399 and #400 also choose hand-written API over generated
  builders.

## 3. Consequences

- No library API, baseline or conformance ID changes, and no chapter text changes.
- The Python and TypeScript flagships drop their `NoteVM` builders. The C# and Swift
  flagships follow in a sub-issue of #1583.
- ADR-0035 deferred item MT1 is closed as not adopted. ADR-0035 carries the back-link
  in its Status and in its registry row.
- #1585 names the constructor as the recommended path for subclasses.

## 4. Rejected alternatives

- **(b) A factory setter (`vmFactory`) on every library builder.** It adds a type
  parameter and a setter to about ten builders in five flavors. The consumer's own
  options still need a closure, and the Python precedent returns the wrong type (#1592).
- **(c) A builder base class that consumer builders extend.** It saves only the `name`,
  `hint`, `model` and `services` setters, still needs one setter per consumer option,
  and needs a generic self type in each flavor.
- **Keep `NoteVMBuilder` as the documented pattern.** It is 69 to 109 lines per VM with
  no behavior of its own.
