# 12 — Conformance test catalog

This document enumerates every stable conformance test identifier in the form
`XXX-NNN`. Each of the five language flavors MUST implement every library ID
in its conformance suite before it counts as catalog-complete (ADR-0463).
[`README.md`](README.md) names the suite directory of each flavor. The
`THEME-00x` IDs are application-level scenarios implemented by the four
UI-backed flagship examples.

CI runs two checks on the library IDs. `tools/check-conformance-coverage.py`
finds a test marker for each ID in each flavor's test sources.
`tools/check-conformance-execution.py` reads each flavor's test-runner report
and requires a passing executed test for each ID. The example suites verify
the THEME IDs.

## 1. Identifier prefixes

| Prefix       | Area                                                   | File                                                                                             |
| ------------ | ------------------------------------------------------ | ------------------------------------------------------------------------------------------------ |
| `LIFE-NNN`   | Lifecycle state machine                                | `02-lifecycle.md`                                                                                |
| `DISP-NNN`   | Cross-cutting disposal invariant                       | `01-concepts.md` and the owning chapters                                                         |
| `HUB-NNN`    | Message hub                                            | `03-messages.md`                                                                                 |
| `PROP-NNN`   | Property change notifications                          | `03-messages.md`                                                                                 |
| `SUBV-NNN`   | SubscribeValue selected-state subscription             | `03-messages.md`                                                                                 |
| `CMD-NNN`    | Commands                                               | `04-commands.md`                                                                                 |
| `CVM-NNN`    | ComponentVM (incl. modeled, readonly)                  | `05-component-vm.md`                                                                             |
| `COMP-NNN`   | CompositeVM                                            | `06-composite-vm.md`                                                                             |
| `GRP-NNN`    | GroupVM                                                | `07-group-vm.md`                                                                                 |
| `AGG-NNN`    | AggregateVM                                            | `08-aggregate-vm.md`                                                                             |
| `FWD-NNN`    | Forwarding decorators                                  | `09-forwarding.md`                                                                               |
| `BLD-NNN`    | Builders                                               | `10-builders.md`                                                                                 |
| `THR-NNN`    | Threading & schedulers                                 | `11-threading.md`                                                                                |
| `DLY-NNN`    | Delayed work: scheduler and `DelayedTask`              | `11-threading.md`                                                                                |
| `UTIL-NNN`   | Tree utilities (spec v1.1)                             | `13-tree-utilities.md`                                                                           |
| `CAP-NNN`    | Capability micro-interfaces                            | `14-capabilities.md`                                                                             |
| `NULL-NNN`   | Null-object service variants                           | `03-messages.md` + `11-threading.md` (covered contracts); `16`, `17`, `19` (other null variants) |
| `DPROP-NNN`  | Derived properties                                     | `15-derived-properties.md`                                                                       |
| `CMDD-NNN`   | Command decorators (spec v2.0)                         | `04-commands.md`                                                                                 |
| `NOTIF-NNN`  | Notification sub-package (hub v2.0; render VMs v2.1)   | `16-notifications.md`                                                                            |
| `EXP-NNN`    | Expand / collapse state                                | `05-component-vm.md` + `13-tree-utilities.md`                                                    |
| `LOC-NNN`    | Localization hooks                                     | `17-localization.md`                                                                             |
| `COL-NNN`    | Collection primitives (spec v2.1)                      | `21-collections.md`                                                                              |
| `AGCH-NNN`   | Dynamic aggregate change stream (spec v3.18)           | `21-collections.md`                                                                              |
| `SRCH-NNN`   | SearchableState source reactivity, timing and failures | `06-composite-vm.md`                                                                             |
| `HIER-NNN`   | HierarchicalVM (recursive tree VM, spec v2.1)          | `18-hierarchical-vm.md`                                                                          |
| `DIA-NNN`    | IDialogService (host modal interactions, v2.1)         | `19-dialogs.md`                                                                                  |
| `FORM-NNN`   | FormVM (snapshot/revert lifecycle, v2.1)               | `20-form-vm.md`                                                                                  |
| `DISC-NNN`   | DiscriminatorVM (single active-key coordinator)        | `22-discriminator-vm.md`                                                                         |
| `ARES-NNN`   | AsyncResourceVM (single async value, spec v3.20)       | `23-async-resource-vm.md`                                                                        |
| `CHOICE-NNN` | ChoiceState (one value among N, spec v3.30)            | `14-capabilities.md`                                                                             |
| `KEYED-NNN`  | KeyedCompositeVM (one child per key, spec v3.30)       | `06-composite-vm.md`                                                                             |
| `THEME-NNN`  | Theme as a VM concern (scenario contract, v2.4)        | `proposals/2026-06-02-theme-vm-scenario.md`                                                      |

Each source chapter (e.g., `02-lifecycle.md`) has a Conformance section that
maps its IDs to the sections that state the rules. The Given/When/Then behavior
of an ID is stated only in this catalog. When you add an ID, add its entry here
and add the ID to the source chapter's Conformance section.

Every library ID tests the area that its prefix names above. The primitives
below are also tested under other prefixes; each row lists those IDs. The
`LIFE`, `BLD`, `THR`, `CAP`, `NULL` and `DISP` areas cut across the primitives,
so their IDs get no row.

| Primitive                                                              | Own prefix    | IDs under other prefixes                                             |
| ---------------------------------------------------------------------- | ------------- | -------------------------------------------------------------------- |
| `SearchableState<T>`                                                   | `SRCH`        | `COMP-014`..`COMP-018`, `GRP-007`..`GRP-010`, `COL-021`, `HIER-013`  |
| `ModeledCrudCommands<VM>`                                              | —             | `COMP-019`..`COMP-024`, `COMP-056`, `HIER-014`                       |
| `FilteredCompositeVM<VM>`, `ScoredFilteredCompositeVM<VM>`             | —             | `COMP-028`..`COMP-037`, `COMP-059`..`COMP-065`, `COL-084`, `COL-085` |
| `CompositeVM<VM>`, `GroupVM<VM>` (shared VM collection, ch. 01 §1.4)   | `COMP`, `GRP` | `COL-032`..`COL-039`                                                 |
| `GroupVM<VM>` (ownership transfer and disposal, ch. 07 §1)             | `GRP`         | `COMP-038`..`COMP-041`, `COMP-049`, `COMP-057`                       |
| `CompositeCommand`, `DecoratorCommand`, `ConfirmationDecoratorCommand` | `CMDD`        | `CMD-008`..`CMD-011`, `DIA-008`                                      |
| `SubscribeValue`                                                       | `SUBV`        | `FWD-007`                                                            |
| `ExpandableState`, `walk_expanded`                                     | `EXP`         | `UTIL-004`, `UTIL-006`, `HIER-012`                                   |
| `IDialogService`                                                       | `DIA`         | `FORM-010`                                                           |
| `TreeSelection` (ch. 18 §10)                                           | —             | `HIER-033`..`HIER-040`, `HIER-046`                                   |
| `ChangeSet<TKey>` (ch. 21 §10)                                         | —             | `COL-088`..`COL-092`, `COL-098`                                      |
| `SelectionSet<TKey>` (ch. 21 §11)                                      | —             | `COL-095`..`COL-098`                                                 |

A new public primitive that has its own chapter or chapter section gets a new
prefix and a row in the prefix table. An addition to an existing primitive keeps
that primitive's prefix. A primitive tested under another prefix gets a row in
the table above. A primitive added before this rule keeps its IDs, as
`TreeSelection`, `ChangeSet` and `SelectionSet` do (ADR-0164, ADR-0309,
ADR-0324).

## 2. Reading entries

Each entry below follows Given/When/Then. Implementers map Given to test setup, When
to the operation under test, and Then to assertions.

### 2.1 Notation conventions

Within Given/When/Then prose:

- `Status == Constructed` is a state assertion (equality).
- `Status = Constructed` (single `=`) appears only as the *value* of a
  `ConstructionStatusChangedMessage` — i.e., shorthand for "the message whose `Status`
  field equals `Constructed`".
- An entry with no operation under test has the line `**When** (setup only)` between
  its **Given** and **Then** lines. Its **Then** clauses hold right after the **Given**
  setup.
- An entry whose body starts with the line `` > Alias of `XXX-NNN` (§2.1). `` states
  no rule beyond the named entry. The alias keeps its ID, its Given/When/Then text and
  its test markers, because IDs are stable keys. Its tests check the rule of the named
  entry, in full or in part. An alias never names another alias.
- An entry that exempts a flavor ends with one line
  `> Exemptions: <Flavor> <kind>[, <kind>]; <Flavor> <kind>.` Flavors are written
  `C#`, `Python`, `TypeScript`, `Swift` and `Rust`, in that order. The prose of the
  entry explains each exemption. The kinds are:
  - `structural`: the failure or state that a clause needs cannot occur in that
    flavor, and its test asserts that structure or the clauses that remain.
  - `single-thread`: the flavor runs on one thread, so a cross-thread clause does
    not apply, or the test checks it on that thread.
  - `not-applicable`: the flavor has no member that a clause names, so its test
    skips that clause.
  - `variant`: the flavor checks a clause through another member or observable that
    the entry names.
  - `debug-only`: the flavor's test, or its assertions, compile only in debug
    builds.
- These are not exemptions: per-flavor error types, idiomatic member names, and
  propagation outcomes that a clause states as expected results. A clause that adds
  a rule for one flavor's own member or type, such as Python slices in `COL-062`,
  does not exempt the other flavors.

Type and method names follow the spec convention (PascalCase for types/properties/builder
methods; lowercase for primitive operations like `construct()` / `select()`). Each
language flavor adapts to its native conventions per ADR-0006.

Where pseudo-lambdas appear in Given/When/Then (e.g., `m => …`), they are illustrative —
each language flavor uses its native syntax.

______________________________________________________________________

## 3. Lifecycle (`LIFE-NNN`)

### LIFE-001 — construct from Destructed transitions through Constructing to Constructed

**Given** a freshly built VM in state `Destructed`
**And** a subscriber to the hub filtered on `ConstructionStatusChangedMessage`
**When** `construct()` is called
**Then** the subscriber observes exactly two messages, with `Status` values
`Constructing` then `Constructed` in that order
**And** `vm.IsConstructed` is true after `construct()` returns

### LIFE-002 — destruct from Constructed transitions through Destructing to Destructed

**Given** a VM in state `Constructed`
**And** a subscriber filtered on `ConstructionStatusChangedMessage`
**When** `destruct()` is called
**Then** the subscriber observes exactly two messages with `Status` values
`Destructing` then `Destructed`
**And** `vm.IsConstructed` is false after `destruct()` returns

### LIFE-003 — reconstruct emits the full Destruct then Construct sequence

**Given** a VM in state `Constructed`
**And** a subscriber filtered on `ConstructionStatusChangedMessage`
**When** `reconstruct()` is called
**Then** the subscriber observes exactly four messages with `Status` values
`Destructing`, `Destructed`, `Constructing`, `Constructed`, in that order

### LIFE-004 — dispose transitions to Disposed from any state

**Given** a VM in any state ∈ `{Destructed, Constructing, Constructed, Destructing}`
**When** `dispose()` is called
**Then** `vm.Status` equals `Disposed`
**And** a `ConstructionStatusChangedMessage` with `Status = Disposed` is observed
on the hub

### LIFE-005 — construct from Disposed raises

**Given** a VM in state `Disposed`
**When** `construct()` is called
**Then** a `StatusTransitionError` / `StatusTransitionException` is raised
**And** the exception message contains the current state ("Disposed") and the
attempted operation ("construct")

### LIFE-006 — destruct from Disposed raises

**Given** a VM in state `Disposed`
**When** `destruct()` is called
**Then** a `StatusTransitionError` / `StatusTransitionException` is raised
**And** the exception message contains the current state ("Disposed") and the
attempted operation ("destruct")

### LIFE-007 — IsConstructed equals Status == Constructed

**Given** a VM in any state
**When** `vm.IsConstructed` is read
**Then** the value equals `(vm.Status == Constructed)`

### LIFE-008 — Concurrent operation while transitioning raises

**Given** a VM whose `construct()` or `destruct()` is in progress (state `Constructing` or
`Destructing`, has not yet reached the corresponding terminal state)
**When** the same operation is invoked again concurrently
**Then** the second call raises `StatusTransitionError` / `StatusTransitionException`

### LIFE-009 — construct from Constructed is idempotent (no-op)

**Given** a VM in state `Constructed`
**And** a subscriber filtered on `ConstructionStatusChangedMessage`
**When** `construct()` is called
**Then** the subscriber observes NO new messages
**And** `vm.Status` remains `Constructed`

### LIFE-010 — destruct from Destructed is idempotent (no-op)

**Given** a VM in state `Destructed`
**And** a subscriber filtered on `ConstructionStatusChangedMessage`
**When** `destruct()` is called
**Then** the subscriber observes NO new messages
**And** `vm.Status` remains `Destructed`

### LIFE-011 — Lifecycle transition table matches fixture

**Given** the JSON fixture `spec/fixtures/lifecycle-transitions.json`
**When** each row is exercised against a freshly-built VM, where rows with `from == Constructing`
or `from == Destructing` are reached by starting an asynchronous `construct()` or `destruct()`
and pausing the dispatcher mid-transition (e.g., via a test scheduler or controllable hook)
**Then** rows with `legal: true` complete with the expected `to_final` state
**And** rows with `legal: false` raise `StatusTransitionError` / `StatusTransitionException`
**And** the fixture's `to_intermediate` field captures only the first transient state of
non-trivial transitions; the full `reconstruct` sequence is normatively defined in
`02-lifecycle.md` and tested by LIFE-003

### LIFE-012 — dispose from Disposed emits no message

**Given** a VM in state `Disposed`
**And** a subscriber filtered on `ConstructionStatusChangedMessage`
**When** `dispose()` is called
**Then** the subscriber observes NO new messages
**And** `vm.Status` remains `Disposed`

### LIFE-013 — dispose on a parent disposes every child depth-first

**Given** a container VM (`CompositeVM<VM>`, `GroupVM<VM>`, or `AggregateVMN<…>`)
in `Constructed` state with all children/component slots themselves `Constructed`,
each child itself a container with grand-children all `Constructed`
**When** `parent.dispose()` is called
**Then** when it returns, every child and every grand-child has `Status == Disposed`
**And** the disposal order is depth-first (grand-children before children before parent)
**And** if one child or parent disposal hook fails, all later siblings and the
parent's mandatory teardown still complete before the first failure is
propagated in flavors with a throwing/result-based disposal surface

### LIFE-014 — A throwing construct/destruct hook rolls Status back (transactional)

**Given** a VM whose `OnConstruct` (`_on_construct` / `_onConstruct`) hook raises
**When** `construct()` is called
**Then** the call propagates the hook's exception
**And** `vm.Status` is `Destructed` (rolled back from the transient `Constructing`),
not `Constructing`
**And** the VM is recoverable: a subsequent `construct()` with a non-throwing hook
reaches `Constructed`
**And** symmetrically, for a VM in `Constructed` whose `OnDestruct` hook raises,
`destruct()` propagates the exception, `vm.Status` rolls back to `Constructed`
(not `Destructing`), and a subsequent `destruct()` with a non-throwing hook reaches
`Destructed`

> Normatively defined in `02-lifecycle.md §2.5`.

### LIFE-015 — Disposal coordinates with an admitted lifecycle hook

**Given** a construct or destruct hook that has been admitted and has not returned
**When** disposal is requested during that hook
**Then** terminal cleanup does not overlap the admitted hook
**And** cleanup completes exactly once after the hook releases its lease
**And** terminal supersession prevents any post-hook container lifecycle work
**And** a container whose construct hook an admitted `dispose()` superseded, foreign
or from the hook's own body, does not call its children factory, and its
`construct()` returns without an error (ADR-0218, ADR-0252)
**And** a `dispose()` that a membership transaction or current publication of the
container defers during that hook does not supersede it. For a container whose
population has not run, population runs, its attach is refused with the disposing
error, and `construct()` reports that error (ADR-0252; in Rust, a composite's and a group's
deferral by a membership transaction both report `VmxError::Disposed`). For a container
that is already populated, population does not run again, its walk constructs the
children that exist, and `construct()` returns without an error (ADR-0252 §2.5)
**And** opposing foreign hook waits cannot deadlock

### LIFE-016 — The child-transition helper waits for a background child

**Given** a leaf VM whose construct hook passes children `a` and `b` to the
child-transition helper with an `after` callback (in Rust, a type that drives a
`ComponentVm` through `construct_with_children` and `then`)
**And** `a` runs its lifecycle on a background scheduler that has not run yet
**When** `parent.construct()` is called
**Then** `parent.Status == Constructing`, `a.Status == Constructing`,
`b.Status == Destructed`, and `after` has not run
**And** after the background and foreground work drains, `a` and then `b`
reach `Constructed`, `after` runs exactly once, and only then does the parent
publish `Constructed`

> Normatively defined in `02-lifecycle.md §6.1`.

### LIFE-017 — A child failure in the helper rolls the parent back

**Given** a leaf VM whose construct hook passes children `a`, `b` and `c` to
the child-transition helper
**And** `b`'s construct hook raises
**When** `parent.construct()` is called
**Then** the failure surfaces from the call (the flavor's raised error or `Err`)
**And** `parent.Status == Destructed`
**And** `a.Status == Constructed`: the helper does not undo a sibling that
already constructed
**And** `b.Status == Destructed` and `c.Status == Destructed` (the helper never
started `c`)

> Normatively defined in `02-lifecycle.md §6.1`.

### LIFE-018 — Registered members are disposed depth-first before the parent

**Given** a `Constructed` leaf VM with two member VMs registered through the
member-disposal helper (`OwnMember` / `_own_member` / `ownMember` /
`own_member`), where the first member is a container with one `Constructed`
child
**And** a hub subscriber that records each `ConstructionStatusChangedMessage`
whose status is `Disposed`
**When** `parent.dispose()` is called
**Then** the recorded senders are, in order: the first member's child, the
first member, the second member, and the parent
**And** when the first member's disposal hook raises, the second member and
the parent still reach `Disposed`, and the first failure surfaces from the
call in flavors with a throwing or result-based disposal surface
**And** a member registered after the parent reached `Disposed` is disposed
when it is registered

> Normatively defined in `02-lifecycle.md §7.1`.

### LIFE-019 — The helper destructs children in the order the caller passes

**Given** a `Constructed` leaf VM with `Constructed` children `a`, `b` and `c`
**And** a destruct hook that passes `c`, `b`, `a` (the reversed list) to the
child-transition helper
**When** `parent.destruct()` is called
**Then** the hub records `Destructing` and `Destructed` for `c`, then for `b`,
then for `a`, and no child starts `Destructing` before the previous child is
`Destructed`
**And** the parent publishes `Destructed` after `a`

> Normatively defined in `02-lifecycle.md §6.1`.

### LIFE-020 — The helper joins a child that is already in transit

**Given** a leaf VM whose construct hook passes child `a` to the
child-transition helper
**And** `a` runs its lifecycle on a background scheduler, and `a.construct()`
was called before the parent's, so `a.Status == Constructing`
**When** `parent.construct()` is called
**Then** the call does not raise the concurrent-operation error, and `a`'s
construct hook runs exactly once
**And** `parent.Status == Constructing` until `a` reaches `Constructed`, and the
parent then publishes `Constructed`

> Normatively defined in `02-lifecycle.md §6.1`.

### LIFE-021 — A lifecycle call during the inline dispose cascade fails

**Given** a container `box` (`CompositeVM`, `GroupVM`, and `AggregateVM1`, each
in turn) on an inline dispatcher that holds child `c1`, with no hook running on
another thread (an aggregate is constructed once first, so that `c1` exists)
**And** `c1`'s dispose hook calls `box.construct()` while
`box.Status == Destructed`, or `box.destruct()` while
`box.Status == Constructed`, and records the error it catches
**And** a hub subscriber records each `ConstructionStatusChangedMessage` of
`box`
**When** `box.dispose()` is called
**Then** the recorded error is the one that the same call raises on a
`Disposed` VM: a `StatusTransitionError` / `StatusTransitionException` that
names `Disposed` and the attempted operation, or
`VmxError::InvalidLifecycleTransition` from `Disposed` in Rust
**And** no construct or destruct hook of `box` runs, and the aggregate's slot
factory is not called again
**And** the subscriber records only `Disposed` for `box`
**And** when `dispose()` returns, `box` and every child or slot it holds are
`Disposed`, and each child publishes `Disposed` once
**And** `box.construct()` from `Constructed` and `box.reconstruct()` from
`Constructed`, called from `c1`'s dispose hook, fail in the same way
**And** for a leaf VM with one member registered through the member-disposal
helper, a `construct()` of the leaf from the member's dispose hook fails in the
same way, runs no leaf hook, and the leaf publishes only `Disposed`
**And** for a background leaf VM with one member, whose construct hook has run
and whose `Constructed` commit is queued on a manual foreground scheduler,
draining that scheduler from the member's dispose hook publishes no
`Constructed`: after its `Constructing`, the leaf publishes only `Disposed`

> Normatively defined in `02-lifecycle.md §7.2`. See ADR-0175.

### LIFE-022 — A container walk skips a child that was disposed directly

**Given** a container `box` (`CompositeVM`, `GroupVM` and `AggregateVM2`, each
in turn) on an inline dispatcher, in `Constructed`, holding children (or slots)
`a` and `b`
**When** `b.dispose()` is called and then `box.destruct()`
**Then** the call raises nothing, `box` and `a` are `Destructed`, and `b` is
still `Disposed`
**And** the composite and the group still hold `b` as a member
**And** a following `box.construct()` raises nothing: the composite and the
group reach `Constructed` with `a` `Constructed` and `b` `Disposed`, and the
aggregate reaches `Constructed` with new slots from its factories
**And** for the composite and the group, `b.dispose()` while `box` is
`Destructed`, followed by `box.construct()`, gives the same result
**And** `box.reconstruct()` from `Constructed`, with a `Disposed` child or
slot, raises nothing and ends in `Constructed`
**And** a leaf VM whose construct and destruct hooks walk members `m1` and `m2`
with the child-transition helper skips a `Disposed` `m2` in both walks and
reaches the target status
**And** no lifecycle operation is called on a `Disposed` child: no
`StatusTransitionError` / `StatusTransitionException` (or `VmxError` in Rust)
is raised or recorded

> Normatively defined in `02-lifecycle.md §6` and §6.1. See ADR-0189.

### LIFE-023 — A walk that lists its own view-model fails and starts no child

**Given** a leaf VM `walker` whose construct hook passes `[walker, sibling]` to
the child-transition helper, where `sibling` is a leaf VM on an inline
dispatcher, in `Destructed`
**When** `walker.construct()` is called
**Then** the call raises a usage error before any child starts or joins: the
flavor's usage error (`InvalidOperationException`, `RuntimeError`, `Error`,
`ChildTransitionError`, or `VmxError::OwnershipCycle` in Rust). The error's
category is required, not its message text
**And** `walker` and `sibling` are `Destructed`, and `sibling`'s construct hook
runs zero times

> Normatively defined in `02-lifecycle.md §6.1`. See ADR-0255.

### LIFE-024 — A walk that would close a cycle fails, and its view-models settle

**Given** two leaf VMs `p` and `q` on an inline dispatcher, where the construct
hook of `p` passes `[q]` and the construct hook of `q` passes `[p]`
**When** `p.construct()` is called
**Then** the call raises a usage error (the category of `LIFE-023`), and `q` is
refused at the join of `p`, so the walk of `q` fails and `q` rolls back
**And** `p` and `q` are both `Destructed`, so neither is left transient
**And** a leaf VM `leaf` whose construct hook passes its own group `g`, where
`g` is a `GroupVM` whose children are `[leaf]`, makes `g.construct()` raise a
usage error, with `g` and `leaf` both `Destructed`
**And** in Rust, dropping the two components after the refused cycle frees both
(no walk stores a reference that keeps them alive)

> Normatively defined in `02-lifecycle.md §6.1`. See ADR-0255.

### LIFE-025 — Member registration refuses a view-model that has an owner

**Given** a constructed composite `container` with a child `child`, and leaf VMs
`leaf`, `other` and `shared`, where `other` registered `shared` twice
**When** `leaf` registers `child`, `leaf` registers `shared`, `child` registers
`container`, and `shared` registers `other`
**Then** the first two raise the owned-member error and the last two the
self-registration error (Swift: the refusal check reports each); none registers
**And** after `leaf.dispose()`, `child` is `Constructed` in `container` and
`shared` keeps its status; `child.dispose()` leaves `container` `Constructed`
**And** `other.dispose()` disposes `shared`
**And** in Rust, dropping a child and its container after the refused cycle
frees both

> Normatively defined in `02-lifecycle.md §7.1`. See ADR-0403.

> Exemptions: Swift variant.

### LIFE-026 — A lifecycle call while a settled status is delivered

**Given** a leaf VM `vm` on an inline dispatcher, and a hub subscriber that acts once
while it receives the first `Constructed` of `vm`
**When** `vm.construct()` is called and the subscriber calls `vm.destruct()` or
`vm.reconstruct()`
**Then** the subscriber's call raises the transition error, as in `LIFE-008`, and the
hub delivers only `Constructing` and `Constructed`
**And** when the subscriber calls `vm.construct()` instead, the call raises nothing and
publishes nothing
**And** after the outer `construct()` returned, `vm.destruct()` succeeds
**And** in C#, Python, Swift and Rust, when the subscriber lets another thread call
`vm.destruct()`, that call waits: `vm.Status` stays `Constructed` until the delivery
ends. The call then raises nothing, and the hub delivers `Constructing`,
`Constructed`, `Destructing` and `Destructed`

> Normatively defined in `02-lifecycle.md §2.4`. See ADR-0487.

> Exemptions: TypeScript single-thread.

### LIFE-027 — A container add refuses an owner that sits under its member

**Given** a leaf VM `owner` that registers a composite `member` as a member (`owner` owns
`member`), and a composite `inner`, which is added to `member`
**When** `owner` is added to `inner`
**Then** the add raises the ownership-cycle error (`ValueError` in Python, a cycle error in each
flavor) before it changes anything
**And** `owner` is in no container afterward, and `inner` does not contain `owner`

> Normatively defined in `02-lifecycle.md §7.1`. See ADR-0510.

______________________________________________________________________

## 4. Message hub (`HUB-NNN`)

### HUB-001 — Send delivers to current subscribers

**Given** an `IMessageHub` with one subscriber to `hub.Messages`
**When** `hub.Send(message)` is called
**Then** the subscriber receives `message` synchronously before `Send` returns

### HUB-002 — Late subscribers do not see prior messages

**Given** an `IMessageHub`
**When** `hub.Send(messageA)` is called
**And** a subscriber subscribes to `hub.Messages`
**And** `hub.Send(messageB)` is called
**Then** the subscriber observes only `messageB`

### HUB-003 — Single-producer FIFO order

**Given** an `IMessageHub` with one subscriber
**When** the producer calls `hub.Send(A)`, `hub.Send(B)`, `hub.Send(C)` from the
same thread in that order
**Then** the subscriber observes `A`, `B`, `C` in that order

### HUB-004 — Subscriber dispose during emit does not crash

**Given** an `IMessageHub` with one subscriber whose handler disposes the
subscription on the first message
**When** `hub.Send(A)` then `hub.Send(B)`
**Then** the subscriber observes only `A`
**And** no exception is raised by the hub

### HUB-005 — Multiple subscribers each observe every post-subscribe message

**Given** an `IMessageHub` with N subscribers (N ≥ 2)
**When** the producer calls `hub.Send(message)` once
**Then** every subscriber observes `message` exactly once

### HUB-006 — Hub matches message-ordering fixture

**Given** the JSON fixture `spec/fixtures/message-ordering.json`
**When** every scenario in the fixture is exercised against a fresh hub
**Then** the observed messages match each scenario's expected-output field:

- single-subscriber scenarios use `expected_observed` (a list of message identifiers)
- the `multiple-subscribers-same-message` scenario uses `expected_observed_per_subscriber`
  (each of the `subscriber_count` subscribers observes that same list)
- the `unsubscribe-during-emit` scenario has one subscriber, which disposes its own
  subscription after the first message when `unsubscribe_after_first` is true; it uses
  `expected_observed`

### HUB-007 — Subscriber handler that raises does not break the hub

**Given** an `IMessageHub` with subscriber A whose handler raises on every message
**And** subscriber B whose handler records every message
**When** `hub.Send(message1)` then `hub.Send(message2)` is called
**Then** subscriber B observes both `message1` and `message2`
**And** subscriber A stays attached: its handler runs for both `message1` and
`message2` (spec v3.30, ADR-0191)
**And** no exception propagates to the caller of `Send`

### HUB-008 — Nested transactions defer and preserve every message

**Given** a hub with a current subscriber
**When** an outer transaction sends `A`, an inner transaction sends `B`, and the
outer transaction then sends `C`
**Then** the subscriber observes nothing until the outer transaction exits
**And** it then observes `A`, `B`, `C`, each exactly once

### HUB-009 — Transaction error drains then rethrows the original error

**Given** a hub with a current subscriber
**When** a transaction sends `A` and then raises a sentinel error
**Then** the subscriber observes `A` before control returns to the caller
**And** the same sentinel error is rethrown

### HUB-010 — Re-entrant send joins the iterative FIFO drain

**Given** two current subscribers and subscriber A sends `B` while handling `A`
**When** the producer sends `A`
**Then** both subscribers observe `A` before either observes `B`
**And** the outer send returns only after both have observed `B`
**And** delivery uses an iterative queue rather than recursive dispatch

The one exception is the wait-for cycle of chapter 03 §4.2 rule 5, where a
drainer with queued messages releases the drain to a borrowed scope's exit
(ADR-0172). No `HUB-010` test forms that cycle.

### HUB-011 — Subscriber failure does not abort a transaction drain

**Given** subscriber A raises for every message and subscriber B records messages
**When** a transaction sends `A` and `B`
**Then** subscriber B observes both messages in order
**And** no subscriber error escapes the transaction

### HUB-012 — Disposing during a transaction drops queued messages

**Given** a hub with a current subscriber
**When** a transaction sends `A`, disposes the hub, and sends `B`
**Then** neither queued message is delivered
**And** the stream completes and future sends remain no-ops

### HUB-013 — Ordinary sends remain synchronous outside transactions

**Given** a hub with a current subscriber and no active transaction
**When** the producer calls `Send(A)`
**Then** the subscriber observes `A` before `Send` returns
**And** no transaction callback or explicit flush is required
**And** a callback sending to an unrelated busy hub waits for that target and
preserves the same synchronous guarantee
**And** opposing cross-hub send, disposal, or batch callbacks complete without
deadlock by escaping only the actual wait cycle

The two cross-hub clauses apply to the multi-threaded flavors (C#, Python,
Swift, Rust). TypeScript runs on one thread, so only the same-hub clauses apply.

> Exemptions: TypeScript single-thread.

### HUB-014 — The development drain bound reports a publish cycle

Per spec/03-messages.md §3.3 and ADR-0268.

**Given** a hub with the development drain bound on, and a subscriber that
sends every message it receives back to the hub
**When** the producer sends one message
**Then** the hub reports an overflow once 10,000 messages are delivered
**And** the report names the message type
(C# and Swift: a `DEBUG` build; Rust: `debug_assertions`; Python: a hub built
with `development_diagnostics=True`; TypeScript: a hub built with
`developmentDiagnostics: true`. Swift reports through its diagnostic handler.)

> Exemptions: C# debug-only; Swift debug-only; Rust debug-only.

### HUB-015 — A hub with development diagnostics off delivers a long finite drain

Per spec/03-messages.md §3.3 and ADR-0317.

**Given** a hub built with development diagnostics off, and one subscriber
**When** one batch sends 10,001 messages
**Then** the subscriber receives all 10,001 messages, in any build configuration

### HUB-016 — A sender-keyed route delivers each message to its sender's keyed subscribers only

Per spec/03-messages.md §3.7 and ADR-0323.

**Given** a library hub with keyed subscribers for senders A and B and one
`Messages` subscriber
**And** a `NullMessageHub` with a keyed subscriber for A
**When** A sends a message to the library hub
**Then** each keyed subscriber for A and the `Messages` subscriber receive the
message once
**And** the keyed subscribers for B receive nothing
**And** a keyed subscriber for A that throws does not stop a second keyed
subscriber for A
**And** a keyed subscriber added during a delivery, and a `Messages` subscriber
that a keyed subscriber adds during a delivery, do not receive that message
**And** the keyed subscriber of the `NullMessageHub` receives nothing

### HUB-017 — Keyed subscriptions release their entries and complete with the hub

Per spec/03-messages.md §3.7 and ADR-0323.

**Given** a library hub with keyed subscriptions for senders A and B
**When** the last keyed subscription of A is disposed
**Then** the route removes the entry of A
**And** the router stays attached, because B still has a keyed subscription
**When** the last keyed subscription of B is disposed
**Then** no entry remains, and the router detaches from the hub
**When** the hub is disposed while a keyed subscription is active
**Then** each keyed subscriber completes, as a `Messages` subscriber does

### HUB-018 — Disposing during a delivery delivers the current message first

Per spec/03-messages.md §3.8 and ADR-0473.

**Given** a library hub with two `Messages` subscribers and a keyed subscriber
for sender S
**And** the first `Messages` subscriber to receive a message disposes the hub and
then sends `C`
**When** S sends `A` and `B` in one transaction
**Then** all three subscribers receive `A`, and none receives `B` or `C`
**And** each `Messages` subscriber then completes once

______________________________________________________________________

## 5. Property change and selected-state subscription (`PROP-NNN`, `SUBV-NNN`)

### PROP-001 — Setting a property to a different value publishes PropertyChangedMessage

**Given** a modeled `ComponentVM<M>` with `Model = m1`
**And** a subscriber filtered on `PropertyChangedMessage`
**When** `vm.Model = m2` where `m2 != m1`
**Then** the subscriber observes exactly one `PropertyChangedMessage` with
`PropertyName = "Model"` and `Sender = vm`

### PROP-002 — Setting a property to the same value does NOT publish

**Given** a modeled `ComponentVM<M>` with `Model = m1`
**And** a subscriber filtered on `PropertyChangedMessage`
**When** `vm.Model = m1` (same instance)
**Then** the subscriber observes zero `PropertyChangedMessage` emissions

### PROP-003 — Sender identity equals the VM instance

**Given** a modeled `ComponentVM<M>` named "vm1"
**And** a subscriber filtered on `PropertyChangedMessage`
**When** `vm.Model = m2`
**Then** the observed message's `Sender` is identical to (referentially equal to)
the `vm` instance

### PROP-004 — PropertyName equals the property's name

**Given** a modeled `ComponentVM<M>` with `Name = "n1"`
**And** a subscriber filtered on `PropertyChangedMessage`
**When** `vm.Model = m2`
**Then** the observed message's `PropertyName` is exactly `"Model"`
**And** the message's `SenderName` is `"n1"`

### SUBV-001 — Fixed-source selection uses initial/current/previous values and default equality

**Given** one source VM and another sender share a message hub
**And** `subscribeValue` selects an initial value from the source with immediate
delivery enabled
**When** the hub delivers non-property messages, property messages from the other
sender, and property messages from the source whose selected values are unchanged
and then changed twice
**Then** the initial callback receives `(initial, initial)` before attachment
**And** messages outside the fixed source's property-message channel do not
evaluate the selector
**And** default equality suppresses the unchanged selected value
**And** the changed callbacks receive `(first, initial)` and `(second, first)` in
order

### SUBV-002 — Custom equality evaluates selector and comparator exactly once per matching message

**Given** a `subscribeValue` bridge with a custom equality function
**When** the source publishes matching property messages whose selected values
are custom-equal and then custom-unequal to the retained value
**Then** the selector is evaluated exactly once per matching message
**And** custom equality is evaluated exactly once per successfully selected value
**And** only the custom-unequal value invokes the callback
**And** the custom-comparator shape does not require the selected type to support
the flavor's default equality

### SUBV-003 — Re-entrant delivery, batch suppression, and disposal are deterministic

**Given** a `subscribeValue` callback that changes its fixed source re-entrantly
**When** a source property message invokes that callback
**Then** the re-entrant message is delivered later in the hub's iterative FIFO
drain and compares against the baseline updated before the callback
**And** a lossless hub batch whose messages all observe one final selected value
invokes the callback once and equality-suppresses the remaining deliveries
**And** disposing the returned handle prevents all later selector, equality, and
callback work
**And** disposal during a callback allows that callback to finish but prevents
subsequent queued or re-entrant delivery to the bridge

### SUBV-004 — Setup failures propagate and delivery failures remain subscriber-isolated

**Given** a `subscribeValue` bridge whose selector, equality function, or callback
can fail
**When** the initial selector or immediate callback fails during setup
**Then** that failure propagates synchronously and no subscription is attached
**When** selector, equality, or callback work fails during message delivery
**Then** the existing `HUB-007` subscriber-error route isolates the failure from
the hub and other subscribers
**And** a delivery callback failure retains the already-updated selected baseline
for the next matching message

______________________________________________________________________

## 6. Commands (`CMD-NNN`)

### CMD-001 — execute invokes the configured task

**Given** a `RelayCommand` built with `.Task(t)` where `t` is a no-op recorder
**When** `command.Execute()` is called
**Then** `t` is invoked exactly once

### CMD-002 — can_execute with no predicate returns true

**Given** a `RelayCommand` built without `.Predicate(...)`
**When** `command.CanExecute()` is called
**Then** it returns `true`

### CMD-003 — can_execute returns the predicate result

**Given** a `RelayCommand` built with `.Predicate(() => false)`
**When** `command.CanExecute()` is called
**Then** it returns `false`

### CMD-004 — Trigger emission fires CanExecuteChanged

**Given** a `RelayCommand` built with a single trigger `Subject<Unit>`
**And** a subscriber to `CanExecuteChanged`
**When** the trigger emits one `Unit`
**Then** the subscriber observes exactly one `CanExecuteChanged` fire

### CMD-005 — Parameterized variant passes parameter

**Given** a `RelayCommand<int>` built with `.Task(p => recorder.Record(p))`
**When** `command.Execute(42)` is called
**Then** the recorder receives the value `42`

### CMD-006 — execute with null task is a no-op

**Given** a `RelayCommand` built without `.Task(...)`
**When** `command.Execute()` is called
**Then** no exception is raised
**And** no observable side effect occurs

### CMD-007 — Command truth-table matches fixture

**Given** the JSON fixture `spec/fixtures/command-truthtable.json`
**When** every row is exercised against a freshly built `RelayCommand`
**Then** the row's expected `can_execute`, `execute_invokes_task`, and
`can_execute_changed_fires` results all hold

### CMD-008 — `Confirm(delegate)` is equivalent to explicit `ConfirmationDecoratorCommand`

**Given** an `ICommand` `cmd`
**And** a `confirm` delegate of shape `() -> Task<bool>`
**When** `cmd.Confirm(confirm)` is called
**Then** the returned command's `CanExecute` and `Execute` graph is identical to
`new ConfirmationDecoratorCommand(cmd, confirm)` — i.e., `CanExecute` delegates to
`cmd.CanExecute`, and `Execute` invokes `confirm()` then `cmd.Execute()` only when
`confirm` resolves to `true`

### CMD-009 — `PrecedeWith(other)` is equivalent to `CompositeCommand(other, receiver)`

**Given** two commands `cmd` and `other`
**When** `cmd.PrecedeWith(other)` is called
**Then** the returned command is equivalent to `new CompositeCommand(other, cmd)` —
i.e., `other.Execute()` is invoked before `cmd.Execute()` when both are executable

### CMD-010 — `SucceedWith(other)` is equivalent to `CompositeCommand(receiver, other)`

**Given** two commands `cmd` and `other`
**When** `cmd.SucceedWith(other)` is called
**Then** the returned command is equivalent to `new CompositeCommand(cmd, other)` —
i.e., `cmd.Execute()` is invoked before `other.Execute()` when both are executable

### CMD-011 — `WrapWith(predicate?, pre?, post?)` is equivalent to explicit `DecoratorCommand`

**Given** an `ICommand` `cmd`
**And** optional extra predicate, pre-action, and post-action arguments
**When** `cmd.WrapWith(predicate, pre, post)` is called
**Then** the returned command is equivalent to
`new DecoratorCommand(cmd, pre, post, predicate)` (the shipped C# / Python
constructor takes `(inner, preExecute, postExecute, extraPredicate)`) —
including the case where all three arguments are null/absent, which yields a
transparent decorator

### CMD-012 — `AsyncRelayCommand.Cancel()` cancels an in-flight async task, non-throwing by default

**Given** an `AsyncRelayCommand` built with a long-running cancellable async task
**And** the task has started (an execution is in flight)
**When** `command.Cancel()` is called and the awaited `ExecuteAsync` completes
**Then** the awaited execution completes **without** surfacing a cancellation
exception (non-throwing default, aligned with `DIA-007`)
**And** the command returns to a non-executing state — `IsExecuting` is `false`
and `CanExecute` returns `true`
**And** while the task was in flight `CanExecute` returned `false` (the command
cannot double-run)

> Spec: `04-commands.md §10`, ADR-0056, ADR-0076. Full-parity
> (C#/Python/TypeScript/Swift/Rust).

### CMD-013 — disposed relay commands are inert

**Given** a `RelayCommand` or parameterized `RelayCommand<T>` built with a task
**And** the command has been disposed
**When** `CanExecute` is queried
**Then** it returns `false`
**And when** `Execute` is invoked
**Then** the configured task is not invoked and no exception is raised

> Spec: `04-commands.md §5`, ADR-0068.

### CMD-014 — imperative raise emits exactly once without invoking delegates

**Given** a live `RelayCommand` with a predicate and task
**And** a subscriber to `CanExecuteChanged`
**When** the flavor-idiomatic imperative raise method is called once
**Then** the subscriber observes exactly one notification
**And** neither the predicate nor the task is invoked

### CMD-015 — repeated imperative raises and triggers are additive

**Given** a live `RelayCommand` with one trigger
**And** a subscriber to `CanExecuteChanged`
**When** the imperative raise method is called twice and the trigger emits once
**Then** the subscriber observes exactly three notifications

### CMD-016 — imperative raise after disposal is inert

**Given** disposed synchronous, parameterized, and async relay commands
**When** the imperative raise method is called on each command
**Then** no notification is published and no exception is raised

### CMD-017 — parameterized relay supports imperative raise

**Given** a live parameterized relay command
**And** a subscriber to `CanExecuteChanged`
**When** the imperative raise method is called once
**Then** the subscriber observes exactly one notification

### CMD-018 — async relay supports imperative raise while idle

**Given** a live idle `AsyncRelayCommand`
**And** a subscriber to `CanExecuteChanged`
**When** the imperative raise method is called once
**Then** the subscriber observes exactly one notification
**And** no execution starts

### CMD-019 — async in-flight imperative raise is additive

**Given** an `AsyncRelayCommand` whose execution is in flight
**And** a subscriber that observed the execution-start notification
**When** the imperative raise method is called once and the execution completes
**Then** the subscriber observes exactly three notifications in total: start,
imperative raise, and completion

> Spec: `04-commands.md §4.3` and §10.2, ADR-0086.

### CMD-020 — a fire-and-forget fault reaches `errors` after the completion notification

**Given** an `AsyncRelayCommand` whose task fails with error `e`
**And** a `CanExecuteChanged` subscriber that appends each notification to a
shared log
**And** an `errors` subscriber that appends `e` and the current `IsExecuting`
value to the same log
**When** `Execute()` is called and the test waits a bounded time for `e`
**Then** the log holds the start notification, the completion notification,
and `e`, in that order
**And** the `errors` subscriber read `IsExecuting == false`

> Spec: `04-commands.md §10.2/§10.4`, ADR-0195.

### CMD-021 — a failing `CanExecuteChanged` handler stops neither other handlers nor a trigger

**Given** a `RelayCommand` with one trigger built through an operator, such as
a mapped stream
**And** two `CanExecuteChanged` handlers, A then B, where A fails on every
notification
**When** the trigger emits twice
**Then** A and B each observe two notifications
**And** no failure reaches the code that made the trigger emit
**When** the imperative raise method is called once
**Then** A and B each observe one more notification
**And** C# and Python rethrow A's failure from the raise call after B has run,
while TypeScript and Rust return normally
**When** the command is disposed
**Then** A and B each observe one more notification
**And** C# and Python rethrow A's failure from the dispose call after the
triggers are released, while TypeScript and Rust return normally
**And** Rust, whose triggers are hubs, uses a hub trigger, and the operator
form does not apply
**And** Swift, whose handlers cannot fail, asserts that structure

> Spec: `04-commands.md` §4 and §4.3, `03-messages.md` §3.6, ADR-0191.

> Exemptions: Swift structural; Rust variant.

### CMD-022 — An externally cancelled async execution stays in flight until its body ends

**Given** an `AsyncRelayCommand` whose body, once cancelled, waits for a release signal before it ends
**When** the execution is cancelled from outside the command, before the release
**Then** `IsExecuting` is `true`, `CanExecute` is `false`, and a second `Execute`/`ExecuteAsync` starts no body
**And** after the release, the completion `CanExecuteChanged` is raised once, `IsExecuting` is `false`, and the awaiter receives the cancellation

> Spec: `04-commands.md §10.2`, ADR-0267, #1618. External cancellation per flavor: Python cancels the
> awaiting task; C# cancels the token passed to `ExecuteAsync`; TypeScript aborts the signal passed to
> `executeAsync`; Swift cancels the `Task` that awaits `executeAsync()`; Rust has no external cancellation
> and tests the drop of the `JoinHandle` that `execute_async` returns.

> Exemptions: Rust variant.

### CMD-023 — a failing start observer does not cancel the run

**Given** an `AsyncRelayCommand` whose task counts its calls, and one
`CanExecuteChanged` observer that fails only on the first notification
**When** `ExecuteAsync` is awaited
**Then** the task ran once, the call completes without the observer's failure,
`IsExecuting` is `false`, and a second observer saw both notifications
(not Swift: its change publisher has the failure type `Never`, so no start observer
can fail. The Swift test asserts that type, the one run and both notifications.)

> Spec: `04-commands.md §10.2`, `03-messages.md §3.6`, ADR-0276.

> Exemptions: Swift structural.

### CMD-024 — a raising predicate makes `CanExecute` return false

**Given** a `RelayCommand` built with a predicate that raises (Rust: panics)
**When** `command.CanExecute()` is called
**Then** it returns `false`
**And** the caller receives no exception
**And** Swift, whose predicate is `() -> Bool` and cannot throw, asserts that
structure

> Spec: `04-commands.md` §2, ADR-0293.

> Exemptions: Swift structural.

### CMD-025 — disposing a live concrete command notifies `CanExecuteChanged` once

**Given** an idle `RelayCommand`, `RelayCommand<T>` and `AsyncRelayCommand`,
each with no predicate and one `CanExecuteChanged` subscriber
**When** each command is disposed twice
**Then** each subscriber observes exactly one notification
**And** `CanExecute` read inside that notification returns `false`
**And** an `AsyncRelayCommand` disposed while in flight sends exactly one
notification after its start notification, and none when the cancelled run ends

> Spec: `04-commands.md` §5 and §10.2, ADR-0311.

### CMD-026 — `WithParameter` reads its source at call time

**Given** a parameterized relay command `remove` whose predicate rejects
`"locked"` and whose task records its parameter
**And** `bound`, made by `WithParameter` on `remove` with a source that returns
a variable `selected`
**When** `selected` is `"locked"`
**Then** `bound.CanExecute()` is false
**When** `bound` executes with `selected` = `"beta"`, and a `Confirm` over
`bound` whose confirmation returns true runs with `selected` = `"gamma"`
**Then** the task records `"beta"`, then `"gamma"`
**When** `remove` raises `CanExecuteChanged`
**Then** a subscriber of `bound` observes one notification
**When** `bound` is disposed
**Then** `bound.CanExecute()` is false and `remove` still executes

> Spec: `04-commands.md` §9.5, ADR-0329.

### CMD-027 — A reason function gates `CanExecute` and reports the reason

**Given** a `RelayCommand` with no predicate and a reason function that returns
`"busy"`
**When** `CanExecute()` and `BlockedReason()` are read, and `Execute()` is called
**Then** `CanExecute()` is `false`, `BlockedReason()` is `"busy"`, and the task
does not run
**When** the reason function returns null and `RaiseCanExecuteChanged()` is called
**Then** a subscriber observes exactly one notification
**And** `CanExecute()` is `true` and `BlockedReason()` is null
**Given** a `RelayCommand` whose predicate returns false and whose reason function
returns null
**Then** `CanExecute()` is `false` and `BlockedReason()` is null
**And** a parameterized relay command passes its parameter to the reason function

> Spec: `04-commands.md §5.1`, ADR-0330.

### CMD-028 — Disposed and in-flight commands report no reason

**Given** a `RelayCommand` whose reason function returns `"busy"` and counts its calls
**When** the command is disposed, and then `BlockedReason()` is read
**Then** `BlockedReason()` is null
**And** the reason function is not called after disposal
**Given** an `AsyncRelayCommand` whose reason function returns null until its task
has started, and then returns `"busy"`, and whose task waits for a release
**When** `BlockedReason()` is read while the execution is in flight
**Then** `BlockedReason()` is null
**When** the execution completes, and `BlockedReason()` is read again
**Then** `BlockedReason()` is `"busy"`

> Spec: `04-commands.md §5.1` and §10.2, ADR-0330.

### CMD-029 — The settlement awaitable completes after the cancelled run has settled

**Given** an `AsyncRelayCommand` whose run is in flight, and whose body, once
cancelled, waits for a release in its cancellation handler
**When** `Cancel()` is called and then `WhenIdleAsync()`, before the release
**Then** the wait has not completed, and `IsExecuting` is `true`
**When** the release is given
**Then** the wait completes, and raises no cancellation
**And** by then the handler has finished, `IsExecuting` is `false`, and the
completion `CanExecuteChanged` has been raised

> Spec: `04-commands.md §10.7`, ADR-0468. The member is `when_idle` in Python and Rust,
> and `whenIdle` in TypeScript and Swift.

### CMD-030 — The settlement awaitable completes at once on an idle command

**Given** an `AsyncRelayCommand` that has never run and one whose run has
completed, each with a `CanExecuteChanged` subscriber
**When** `WhenIdleAsync()` is called
**Then** the wait completes at once, and the subscriber observes no notification
**When** the command is disposed, and then `WhenIdleAsync()` is called
**Then** the wait completes at once, and the subscriber has observed only the one
disposal notification (ADR-0311)

> Spec: `04-commands.md §10.7`, ADR-0468.

______________________________________________________________________

## 7. ComponentVM (`CVM-NNN`)

### CVM-001 — Construct emits ConstructionStatusChangedMessage(Constructed)

**Given** a `ComponentVM<M>` in `Destructed` state
**And** a subscriber to the hub filtered on `ConstructionStatusChangedMessage`
**When** `construct()` is called
**Then** the subscriber observes exactly two messages, with `Status` values
`Constructing` then `Constructed` in that order
**And** `vm.IsConstructed` is true after the call

### CVM-002 — Modeled component fires PropertyChanged("Model") on set

> Alias of `PROP-001` (§2.1).

**Given** a modeled `ComponentVM<M>` with `Model = m1`
**And** a subscriber filtered on `PropertyChangedMessage`
**When** `vm.Model = m2` where `m2 != m1`
**Then** the subscriber observes a message with `PropertyName = "Model"`

### CVM-003 — ReadonlyComponentVM has no Model setter

**Given** a `ReadonlyComponentVM<M>` built with `Model(m1)`
**When** the API surface of the VM is inspected
**Then** there is no public way to set `Model` (no setter property, no method)
**And** `vm.Model == m1`

### CVM-004 — ModeledHint recomputes when Model changes

**Given** a modeled `ComponentVM<M>` built with a `ModeledHinter` that returns `"hint:" + m.Id`
**And** `Model = m1` where `m1.Id == 7`
**When** `vm.Model = m2` where `m2.Id == 8`
**Then** `vm.ModeledHint == "hint:8"`
**And** a `PropertyChangedMessage("ModeledHint")` is observed on the hub

### CVM-005 — Name and Hint are immutable post-construction

**Given** a `ComponentVM<M>` built with `Name("orig")` and `Hint("h")`
**When** the API surface is inspected
**Then** there is no public setter for `Name` or `Hint`
**And** `vm.Name == "orig"` and `vm.Hint == "h"` for the VM's lifetime

### CVM-006 — SelectCommand can_execute reflects selection state

**Given** a `ComponentVM<M>` in `Constructed` state whose parent has `Current = null`
**When** `SelectCommand.CanExecute()` is called
**Then** it returns `true`
**And** after `vm.select()`, `SelectCommand.CanExecute()` returns `false`

### CVM-007 — Notification helper emits both channels exactly once

**Given** a component subclass with an equality-gated settable property
**And** subscribers recording both the shared hub and VM-local property-change
channels
**When** the setter assigns a different value and calls the dual-channel helper
once
**Then** both subscribers can read the assigned value
**And** exactly one `PropertyChangedMessage` and one VM-local notification are
observed
**And** for an ordinary top-level hub send the hub observer runs before the
local observer
**And** both notifications use the flavor-idiomatic public property name
**And** a hub transaction may defer its observer until after the local observer
while retaining hub-enqueue-before-local invocation order
**And** if the hub observer disposes the VM re-entrantly, the admitted local
notification still occurs before its local surface completes

### CVM-008 — Notification helper leaves equality to the caller

**Given** the equality-gated property from CVM-007
**When** the setter receives its current value
**Then** the caller does not invoke the helper
**And** neither the hub nor the VM-local channel emits

### CVM-009 — Notification helper is inert after disposal

Per spec/05-component-vm.md §2.3 and ADR-0223.

**Given** a disposed component
**When** its dual-channel property notification helper is invoked
**Then** neither the hub nor the VM-local channel emits
**When** its local-only raise primitive is invoked (not Rust, which has no such
primitive)
**Then** the VM-local channel does not emit

> Exemptions: Rust not-applicable.

### CVM-010 — Modeled components explicitly republish the retained model

**Given** a writable modeled component with a reference-shaped model, modeled
hinter, model-changed callback where the flavor exposes one, and subscribers to
the hub and local property-change channels
**When** its explicit model-republish operation is called
**Then** the exact model reference/value and observable modeled hint value are
retained
**And** republish does not run equality, assignment, hinter, or model-changed
callback work
**And** exactly one flavor-idiomatic model `PropertyChangedMessage` and one local
model notification are observed in ordinary hub-before-local order
**And** a read-only modeled component exposes the same publication operation
without exposing model replacement
**And** a forwarding modeled component delegates to the wrapped sender, hub,
local stream, and disposal boundary
**And** a null/default hub remains safe while the local channel emits once
**And** a call beginning after disposal emits on neither channel
**And** one guarded re-entrant call contributes a second complete pair through
the existing iterative hub queue without recursive loss
**And** ordinary equal assignment remains silent while ordinary unequal
assignment retains its existing behavior

### CVM-011 — Selection commands re-raise CanExecuteChanged on selection inputs

Per spec/05-component-vm.md §5 and §6.1, and ADR-0242.

**Given** a composite `P` with constructed children `A` and `B`, and `P.Current` is null
**And** subscribers to `A.SelectCommand` and `A.DeselectCommand` `CanExecuteChanged`, each
reading `CanExecute` when it fires
**When** `A.select()` is called
**Then** both commands notify
**And** the `SelectCommand` subscriber reads `false`, and the `DeselectCommand` subscriber reads `true`
**When** `Current` moves to `B` (`B.select()`)
**Then** `A.DeselectCommand` notifies, and its subscriber reads `false`
**Given** a constructed component `C` that is in no container
**And** a subscriber to `C.SelectCommand` `CanExecuteChanged`, reading `CanExecute` when it fires
**When** `P.add(C)` is called
**Then** `C.SelectCommand` notifies, and its subscriber reads `true`
**And** the subscriber can read or change `P` while it runs, because no membership gate or
transaction of `P` is held (ADR-0242)
**When** `P.remove(C)` is called
**Then** `C.SelectCommand` notifies, and its subscriber reads `false`
**And** the subscriber can read or change `P` while it runs, as above

### CVM-012 — A failed reconstruct is reported once on the command's channel

Per spec/05-component-vm.md §5, and ADR-0263.

**Given** a constructed component `V` whose `onConstruct` hook raises on its second call
**When** `V.ReconstructCommand` is executed
**Then** in C#, Python and TypeScript the hook's error leaves `Execute`
**And** in Swift and Rust, `Execute` returns normally, and a subscriber to the command's
error channel (Swift `errors`, Rust `error_stream()`) receives the hook's error exactly once
**And** `V.Status` is `Destructed`
**Given** a composite `P` with a constructed child `A` whose `onConstruct` hook raises on its second call
**When** `P.ReconstructCommand` is executed
**Then** the same outcome holds for `P`, with the error reported once for that execution
**Given** a constructed component `W` whose hooks succeed
**When** `W.ReconstructCommand` is executed
**Then** no error leaves `Execute` and the command's error channel reports nothing

### CVM-013 — A modeled setter commits Model and ModeledHint together, then notifies

**Given** a modeled leaf whose hinter returns `"hint:n"` for model `n`
**When** a `"Model"` observer reads the model and the hint during an assignment of `2`
**Then** it reads `(2, "hint:2")`
**Given** the hinter fails for `3`
**When** `Model` is assigned `3` from `2`
**Then** the assignment raises, `Model` stays `2`, and `ModeledHint` stays `"hint:2"`
**Given** a `"Model"` observer that assigns `3` when the model is `2`
**When** `Model` is assigned `2` from `1`
**Then** `Model` is `3`, `ModeledHint` is `"hint:3"`, and `OnModelChanged` ran once, with `3`
**Given** a local `"Model"` handler that fails
**When** `Model` is assigned `2`
**Then** the assignment raises that failure after `ModeledHint` and `OnModelChanged`
have run, and `OnModelChanged` ran with `2`

TypeScript reports a local-handler failure through rxjs and does not raise it. Swift
and Rust are unaffected.

**Given** a modeled leaf whose model is a pair `(title, body)` and whose hinter returns
the title, and a `"Model"` observer that trims the body
**When** `Model` is assigned `("b", "y ")` from `("a", "x")`
**Then** `Model` is `("b", "y")`, `ModeledHint` is `"b"`, and `"ModeledHint"` was
published exactly once

> Spec: `05-component-vm.md` §3, `05-component-vm.md` §3.2, ADR-0282, ADR-0396.

> Exemptions: Swift structural.

### CVM-014 — A typed property stream emits the current value during subscribe

**Given** a constructed component `V` whose `Count` is `1`
**When** a subscriber attaches to the typed stream of `Count`
**Then** the subscriber receives `1` before the subscribe call returns
**Given** the same subscriber
**When** `V.Count` is set to `2`
**Then** the subscriber receives `2`
**Given** the same subscriber
**When** the property `Name` of `V` changes
**Then** the subscriber receives nothing, and `Count` is not read again

> Spec: `05-component-vm.md` §2.4, ADR-0335.

### CVM-015 — A typed property stream emits changed values and keeps one baseline per subscriber

**Given** a constructed component `V` whose `Count` is `1`, and a typed stream of `Count` with default equality that has emitted `1`
**When** `V.Count` is set to `1` again
**Then** the stream emits nothing
**Given** a typed stream of `Count` with a custom equality that treats `1` and `3` as equal, which has emitted `1`
**When** `V.Count` is set to `3`
**Then** the custom equality suppresses it, and the stream emits nothing
**And** a later change of `V.Count` to `2` emits `2`
**Given** a second subscriber attached while `V.Count` is `2`
**When** `V.Count` is set to `4`
**Then** the second subscriber receives `2` during its subscribe call and then `4`

> Spec: `05-component-vm.md` §2.4, ADR-0335.

### CVM-016 — A typed property stream completes with its source and detaches on dispose

**Given** a constructed component `V` and a typed stream of `IsConstructed`
**When** `V` is disposed
**Then** the stream receives `false`, then completes
**Given** a disposed component `V`
**When** a typed stream of `Count` is subscribed
**Then** the stream emits nothing and completes at once
**Given** a live component `V` and a typed stream of `Count` whose subscription is disposed
**When** `V.Count` is set to `2`
**Then** the disposed subscription receives nothing

> Spec: `05-component-vm.md` §2.4, ADR-0335.

### CVM-017 — A modeled setter asks the configured model equality before it assigns

**Given** a writable modeled component whose equality compares only `id`
**When** a new object with the same `id` and changed content is assigned
**Then** neither channel emits, and the model, hint and callback stay unchanged
**When** a model with a different `id` is assigned
**Then** one model notification per channel and one callback run occur
**And** the function receives `(current, candidate)`

> Spec: `05-component-vm.md` §3 and §3.4, ADR-0338.

______________________________________________________________________

## 8. CompositeVM (`COMP-NNN`)

### COMP-001 — Add emits CollectionChanged(action=Add)

**Given** an empty `CompositeVM<VM>` in `Constructed` state
**And** a subscriber to `CollectionChanged`
**When** `composite.Add(vm)` is called
**Then** the subscriber observes a `CollectionChanged` event with
`action == Add`, `newItems == [vm]`, `newIndex == 0`

### COMP-002 — Remove emits CollectionChanged(action=Remove)

**Given** a `CompositeVM<VM>` containing one VM
**And** a subscriber to `CollectionChanged`
**When** `composite.Remove(vm)` is called
**Then** the subscriber observes a `CollectionChanged` event with
`action == Remove`, `oldItems == [vm]`, `oldIndex == 0`

### COMP-003 — select_component sets Current

**Given** a `CompositeVM<VM>` containing `vm` in `Constructed` state with
`Current == null`
**When** `composite.select_component(vm)` is called
**Then** `composite.Current == vm`
**And** `vm.IsCurrent == true`
**And** a `PropertyChangedMessage("Current")` is observed on the hub
**And** a `PropertyChangedMessage("IsCurrent")` is observed on the hub with
`Sender == vm`

### COMP-004 — Construct waits until all children reach Constructed

**Given** a `CompositeVM<VM>` in `Destructed` state with N children all in
`Destructed`
**When** `composite.construct()` is called
**Then** when it returns (or its awaiter resumes), every child has `Status == Constructed`
**And** the composite has `Status == Constructed`

### COMP-005 — Destruct waits until all children reach Destructed

**Given** a `CompositeVM<VM>` in `Constructed` state with N children all in
`Constructed` and `Current = c0`
**When** `composite.destruct()` is called
**Then** when it returns, `composite.Current == null`
**And** every child has `Status == Destructed`
**And** the composite has `Status == Destructed`

### COMP-006 — IsCurrent change on the previously-Current child dispatches on foreground

**Given** a `CompositeVM<VM>` in `Constructed` state with children `[vmA, vmB]` and
`Current = vmA`, built with a dispatcher whose `Foreground` is a `TestScheduler`-equivalent
**And** a subscriber to `PropertyChangedMessage("IsCurrent")` filtered on `Sender == vmA`,
using `ObserveOn(dispatcher.Foreground)`
**When** `composite.Current = vmB` (or `composite.deselect_component(vmA)`)
**Then** the subscriber's handler is invoked on the foreground scheduler with `vmA` as sender

### COMP-007 — Modeled composite maps model factory output to children

**Given** a `CompositeVM<M, VM>` built with `ChildrenModels(() => [m1, m2])` and
`ChildModelToChildViewModel(m => MakeVM(m))`
**When** `composite.construct()` is called
**Then** `composite.Count == 2`
**And** `composite[0].Model == m1` and `composite[1].Model == m2`

### COMP-008 — can_select_component returns false for non-children

**Given** a `CompositeVM<VM>` containing only `vmA`
**And** a foreign `vmB` (not in the composite)
**When** `composite.can_select_component(vmB)` is called
**Then** it returns `false`
**And** `composite.select_component(vmB)` raises

### COMP-009 — Current setter raises when assigned a non-child

**Given** a `CompositeVM<VM>` containing `vmA` in `Constructed` state with `Current == null`
**And** a foreign `vmB` (not in the composite)
**When** `composite.Current = vmB` is attempted
**Then** the operation raises (e.g., `InvalidOperationException` / `ValueError`)
**And** `composite.Current` is still `null`

### COMP-010 — AsyncSelection dispatches Current change via foreground scheduler

**Given** a `CompositeVM<VM>` built with `AsyncSelection(true)` and a dispatcher whose
`Foreground` is a `TestScheduler`-equivalent
**And** the composite contains `vmA` and `Current == null`
**When** `composite.select_component(vmA)` is called
**Then** `composite.Current` does NOT change synchronously
**And** advancing the test scheduler completes the dispatch, making `composite.Current == vmA`
**And** the composite publishes `PropertyChangedMessage("Current")` for the change only when
the dispatcher delivers it, not at call time (`06-composite-vm.md §3`: the new `Current` is
observable only after the dispatcher delivers)

### COMP-011 — deselect_component raises when vm is not Current

**Given** a `CompositeVM<VM>` containing `vmA` and `vmB`, with `Current == vmA`
**When** `composite.deselect_component(vmB)` is called
**Then** the operation raises
**And** `composite.Current` is still `vmA`

### COMP-012 — AutoConstructOnAdd(true) auto-constructs late children (spec v1.1)

**Given** a `CompositeVM<VM>` built with `.AutoConstructOnAdd(true)` and already in `Constructed` state
**And** `child` is a fresh `IComponentVM` in `Destructed` state
**And** a subscriber to `CollectionChanged`
**When** `composite.Add(child)` is called
**Then** `child.Status == Constructed` BEFORE the `CollectionChanged(Add)` event is observed
**And** when the subscriber receives the event, the child reads as `Constructed`

### COMP-013 — BatchUpdate suppresses per-mutation events and emits one Reset (spec v1.1)

**Given** a `CompositeVM<VM>` in `Constructed` state
**And** a subscriber to `CollectionChanged`
**When** the composite's batch API is entered as `using`/`with`, or its
callback-scoped equivalent is invoked
**And** N (≥1) mutations are applied (Add / Insert / Remove / Clear)
**And** the batch handle is disposed, the context exits, or the callback returns
**Then** the subscriber observes exactly ONE `CollectionChanged(action=Reset)` event
**And** the subscriber observes NO per-mutation events from within the batch
**And** the composite's children reflect the post-batch state

______________________________________________________________________

## 9. GroupVM (`GRP-NNN`)

### GRP-001 — Add emits CollectionChanged(action=Add)

**Given** an empty `GroupVM<VM>` in `Constructed` state
**And** a subscriber to `CollectionChanged`
**When** `group.Add(vm)` is called
**Then** the subscriber observes a `CollectionChanged` event with
`action == Add`, `newItems == [vm]`, `newIndex == 0`

### GRP-002 — Group lacks child-navigation and child-selection members

**Given** a `GroupVM<VM>` instance
**When** the API surface is inspected
**Then** there is no `Current` property
**And** there is no `select_component`, `deselect_component`, or `can_select_component` method
**And** `SelectCommand` and `DeselectCommand` ARE present (they operate on the group's own
selection within its parent, not on the children — see `07-group-vm.md`)
**And** `SelectNextCommand` and `SelectPreviousCommand` ARE present (inherited from
the `IComponentVM` baseline) but their predicates always return `false`, since the group
exposes no internal navigation slot

### GRP-003 — Construct waits until all children reach Constructed

**Given** a `GroupVM<VM>` in `Destructed` state with N children in `Destructed`
**When** `group.construct()` is called
**Then** when it returns, every child has `Status == Constructed`
**And** the group has `Status == Constructed`

### GRP-004 — Destruct waits until all children reach Destructed

**Given** a `GroupVM<VM>` in `Constructed` state with N children in `Constructed`
**When** `group.destruct()` is called
**Then** when it returns, every child has `Status == Destructed`
**And** the group has `Status == Destructed`

### GRP-005 — AutoConstructOnAdd(true) auto-constructs late children (spec v1.1)

**Given** a `GroupVM<VM>` built with `.AutoConstructOnAdd(true)` and already in `Constructed` state
**And** `child` is a fresh `IComponentVM` in `Destructed` state
**And** a subscriber to `CollectionChanged`
**When** `group.Add(child)` is called
**Then** `child.Status == Constructed` BEFORE the `CollectionChanged(Add)` event is observed

### GRP-006 — BatchUpdate suppresses per-mutation events and emits one Reset (spec v1.1)

**Given** a `GroupVM<VM>` in `Constructed` state
**And** a subscriber to `CollectionChanged`
**When** the group's batch API is entered as `using`/`with`, or its
callback-scoped equivalent is invoked
**And** N (≥1) mutations are applied (Add / Insert / Remove / Clear)
**And** the batch handle is disposed, the context exits, or the callback returns
**Then** the subscriber observes exactly ONE `CollectionChanged(action=Reset)` event
**And** the subscriber observes NO per-mutation events from within the batch

______________________________________________________________________

## 10. AggregateVM (`AGG-NNN`)

### AGG-001 — Arity-1 ComponentN factory invoked on construct

**Given** an `AggregateVM1<VM1>` in `Destructed` built with `.Component1(() => makeVm1())`
**When** `agg.construct()` is called
**Then** `agg.Component1` is populated with the result of `makeVm1()`
**And** `agg.Component1.Status == Constructed`

### AGG-002 — Arity-2 both components reach Constructed

**Given** an `AggregateVM2<VM1, VM2>` in `Destructed`
**When** `agg.construct()` is called
**Then** when it returns, both `agg.Component1.Status` and `agg.Component2.Status`
equal `Constructed`
**And** the aggregate's `Status == Constructed`

### AGG-003 — Arity-5 all five components reach Constructed before parent

**Given** an `AggregateVM5<VM1..VM5>` in `Destructed`
**And** a subscriber filtered on `ConstructionStatusChangedMessage` where
`Sender == agg`
**When** `agg.construct()` is called
**Then** the message with `Status = Constructed` and `Sender == agg` is observed
ONLY AFTER every `ComponentI.Status` has reached `Constructed`

### AGG-004 — ComponentN property change fires on construct

**Given** an `AggregateVM3<VM1, VM2, VM3>` in `Destructed`
**And** a subscriber filtered on `PropertyChangedMessage`
**When** `agg.construct()` is called
**Then** three `PropertyChangedMessage` events with `PropertyName ∈ {"Component1", "Component2", "Component3"}` are observed

### AGG-005 — Destruction waits for all children Destructed

**Given** an `AggregateVM2<VM1, VM2>` in `Constructed`
**When** `agg.destruct()` is called
**Then** when it returns, `agg.Component1.Status == Destructed` AND
`agg.Component2.Status == Destructed`
**And** `agg.Status == Destructed`

### AGG-006 — Arity-6 all six components reach Constructed; destruction waits for all

**Given** an `AggregateVM6<VM1, VM2, VM3, VM4, VM5, VM6>` in `Destructed`
**And** a subscriber filtered on `ConstructionStatusChangedMessage` where
`Sender == agg`
**When** `agg.construct()` is called
**Then** when it returns, every `ComponentI.Status` (I ∈ {1..6}) equals `Constructed`
**And** the aggregate's `Status == Constructed`
**When** `agg.destruct()` is then called
**Then** when it returns, every `ComponentI.Status` equals `Destructed`
**And** `agg.Status == Destructed`

(Added in spec 2.2.0 per ADR-0034.)

### AGG-007 — Fixed-slot reconstruction is transactional under failure and disposal

**Given** a constructed fixed-slot aggregate whose replacement factories
produce valid unowned candidates
**When** `reconstruct()` encounters a previous-slot cleanup failure
**Then** every previous slot is offered cleanup and the first cleanup failure
is retained where disposal can report failures
**And** if the aggregate remains viable, all candidates commit together in
`Destructed`, acquire the aggregate parent, and publish their slot changes
before that failure is propagated
**And** a factory or ownership-preflight failure instead preserves every old
slot and parent link exactly
**And** if re-entrant or concurrent disposal makes the aggregate terminal, all
candidates are disposed, no candidate commits, and terminal disposal observes
one stable slot snapshot

(Clarified in spec 3.22.0 per ADR-0125.)

### AGG-008 — A refused fixed-slot population disposes its unowned candidates

**Given** a fixed-slot `AggregateVM2` whose first factory returns a fresh
component and whose second factory returns a component that a constructed
composite owns
**When** `construct()` is called
**Then** the ownership preflight refuses the population and its failure
propagates
**And** the fresh candidate is `Disposed`
**And** the owned component keeps its `Constructed` status and its parent, and
the composite still holds it
**And** both slots stay empty
**And** given a constructed aggregate whose replacement factories return a
fresh first candidate and the owned component
**When** `reconstruct()` is called
**Then** the preflight failure propagates, the old slots and parent links stay
unchanged, the fresh candidate is `Disposed`, and the owned component keeps
its status and parent

(Added in spec 3.30.0 per ADR-0224 and ADR-0226.)

### AGG-009 — An aggregate refuses a registered member, and no failed population disposes it

**Given** a leaf VM `holder` that registered a leaf VM `member` with the
member-disposal helper, and a fresh leaf VM `fresh`
**When** an `AggregateVM2` whose factories return `member` and `fresh` is
constructed
**Then** the ownership preflight refuses the population with the error for an
owned component, `member` keeps its status, and `fresh` is `Disposed`
**And** in C#, Python, TypeScript and Rust, when the first factory returns
`member` and the second fails (a throw, or a panic in Rust), the failure
propagates and `member` keeps its status
**And** `holder.dispose()` disposes `member`

(Added in spec 3.30.0 per ADR-0407.)

> Exemptions: Swift structural.

### AGG-010 — construct after destruct disposes the slot instances it replaces

**Given** a constructed `AggregateVM2` whose factories return a fresh component
on each call, and `old1 = agg.Component1`
**When** `agg.destruct()` and then `agg.construct()` are called
**Then** `old1.Status == Disposed`
**And** `agg.Component1` is a different instance whose `Status == Constructed`
**And** in Rust the slots come from the builder (lazy slots, ADR-0226)

(Added in spec 3.30.0 per ADR-0493.)

______________________________________________________________________

## 11. Forwarding (`FWD-NNN`)

### FWD-001 — ForwardingComponentVM delegates every member to wrapped

**Given** a concrete no-op subclass of `ForwardingComponentVM<M>` wrapping `inner` (no member overridden)
**When** each public member of the forwarding VM is read or invoked
**Then** the result equals the value/effect of the same member on `inner`
**And** when the decorator is added to a composite and that composite is
constructed, invoking the decorator's selection command selects the decorator
as `Current` and the wrapped component reports the same current flag

### FWD-002 — Selective override replaces a single behavior

**Given** a subclass of `ForwardingComponentVM<M>` that overrides `Hint` to return
`"OVERRIDE"`
**And** the wrapped VM has `Hint == "inner-hint"`
**When** the forwarding VM's `Hint` is read
**Then** the result is `"OVERRIDE"`
**And** all other members still delegate to the wrapped VM unchanged

### FWD-003 — ForwardingCompositeVM forwards iteration

**Given** a `ForwardingCompositeVM<VM>` wrapping a composite containing `[vm1, vm2]`
**When** the forwarding composite is iterated
**Then** the iteration yields `vm1, vm2` in order

### FWD-004 — Forwarding decorators preserve one canonical owner

**Given** component `inner` belongs to composite `old`
**And** decorator `first` wraps `inner`
**When** `first` is added to group `group`
**Then** `old` is empty and `group` retains exactly `first`
**When** a second decorator `alternate` around the same `inner` is added to
composite `destination`
**Then** `group` is empty and `destination` retains exactly `alternate`
**And** selecting `alternate` makes it `destination.Current` and makes `inner`
current
**When** `first` is then added back to `group`
**Then** `destination` is empty with no current child and `group` retains
exactly `first`
**And** at every step the canonical wrapped identity belongs to one container

### FWD-005 — Forwarding decorators register owned resources on the wrapped component

**Given** decorator `first` wraps component `inner` and decorator `second`
wraps `first`
**And** resource `r1` is registered through `first` and then `r2` through
`second` with the owned-resource helper
**When** `second` is disposed
**Then** `inner` is disposed and `r2` then `r1` are released, each exactly once
**When** resource `r3` is then registered through `first`
**Then** `r3` is released immediately, exactly once
**And** disposing `first`, `second`, or `inner` again releases nothing more
**And** a resource registered through a decorator is also released when
`inner` itself is disposed

### FWD-006 — Decorator notification helpers emit through the wrapped component

Per spec/09-forwarding.md §1, ADR-0221 and ADR-0223.

**Given** a component decorator around component `inner`, and a composite
decorator around composite `inner`, each `inner` with a hub
**And** a hub subscriber that records each `PropertyChangedMessage`, and a
subscriber of the decorator's property-changed stream
**When** a decorator subclass calls the dual-channel helper once
**Then** the decorator's property-changed stream emits the name once
**And** the hub receives one `PropertyChangedMessage` whose sender is `inner`
**When** the subclass calls the local-only raise primitive once (not Rust,
which has no such primitive)
**Then** the property-changed stream emits that name once, and the hub
receives no message
**When** `inner` is disposed and the subclass calls the dual-channel helper
and the local-only raise primitive again
**Then** neither channel emits

> Exemptions: Rust not-applicable.

### FWD-007 — Sender-filter helpers match a decorator by its canonical identity

Per spec/03-messages.md §7.1, §7.2 and §7.4, spec/09-forwarding.md §1 and ADR-0233.

**Given** a component `inner` with a hub, a decorator `first` around `inner`, and a
decorator `outer` around `first`, and a second component `other` on the same hub
**When** the model of `outer` is written
**Then** each hub subscription helper given `outer` (`whenPropertyChanged`,
`PropertyValueChangedMessagesFor` and `subscribeValue`) emits once: the message
names `inner` as its sender, the property value is the new value, and the selected
value calls back once with the new value (Rust: `subscribe_value` given `outer`'s
`id()` calls back once)
**When** the model of `other` is written
**Then** no helper given `outer` emits for that message

> Exemptions: Rust not-applicable.

______________________________________________________________________

## 12. Builders (`BLD-NNN`)

### BLD-001 — Setter returns a new builder instance

**Given** a freshly created builder `b1`
**When** `b2 = b1.Name("x")` is called
**Then** `b1` and `b2` are different instances (`b1 is not b2` in Python; reference
inequality in C#)
**And** `b1.Name == null` (or default) while `b2.Name == "x"`

### BLD-002 — Required fields validated on Build

**Given** a builder missing one required field (e.g., no `Services` call)
**When** `.Build()` is called
**Then** a `BuilderValidationError` (Python / TS / Swift) / `BuilderValidationException` (C#) is raised,
or `Err(VmxError::BuilderValidation(..))` is returned (Rust)
**And** the message identifies which field is missing

### BLD-003 — Repeated identical Build calls produce equivalent VMs

**Given** a fully-configured builder `b`
**When** `vmA = b.Build()` and `vmB = b.Build()` are called
**Then** `vmA` and `vmB` are different instances
**And** `vmA.Name == vmB.Name`, `vmA.Hint == vmB.Hint`, `vmA.Type == vmB.Type`,
and (for modeled variants) `vmA.Model == vmB.Model`

### BLD-004 — Field defaults applied when not set

**Given** a builder configured with only the required fields
**When** `.Build()` is called
**Then** `vm.Hint == ""`, `vm.Parent == null`, `vm.Type ==` the type derived from
the VM class

### BLD-005 — Additive setters retain prior values across repeated calls

**Given** a `RelayCommand.Builder()` `b1`
**And** two distinct observables `o1` and `o2`
**When** `b2 = b1.Triggers(o1)` and `b3 = b2.Triggers(o2)` are called
**Then** `b3.Build().Triggers` contains BOTH `o1` and `o2` (cumulative)
**And** the order matches insertion order (`o1` precedes `o2`)
**And** other (non-additive) setters such as `Name` and `Task` continue to overwrite
on repeated calls per BLD-001's standard semantics

The order clause does not apply to Rust: the command builder keeps its trigger list
private, and each trigger raises the same notification, so no member shows the order.

> Exemptions: Rust not-applicable.

### BLD-006 — Common VM options factories match builder semantics

**Given** the common VM types `ComponentVM`, modeled `ComponentVM<M>`,
`CompositeVM<VM>`, and `GroupVM<VM>`
**When** each type is constructed through its additive positional-options form
(`Create`, `create`, `create(options)`, or Swift `create(_:)`)
**Then** the produced VM has the same observable defaults and field values as the
equivalent fluent builder path
**And** missing required fields are validated through the same
`BuilderValidationError` / `BuilderValidationException` /
`VmxError::BuilderValidation` path as `Build()`
**And** where the options type can represent a partial service pair, each
supplied service is retained until normal builder validation, preserving the
builder's validation order and missing-field diagnostic

> Exemptions: Rust structural.

______________________________________________________________________

## 13. Threading (`THR-NNN`)

### THR-001 — PropertyChanged reaches an ObserveOn subscriber on the foreground scheduler

**Given** a modeled `ComponentVM<M>` built with a dispatcher whose `Foreground` is
a `TestScheduler`-equivalent
**And** a subscriber to the hub's `Messages` filtered on `PropertyChangedMessage`
that uses `ObserveOn(dispatcher.Foreground)`
**When** `vm.Model = m2`
**Then** the subscriber's handler is invoked on the foreground scheduler

### THR-002 — Background construct dispatches on background scheduler

**Given** a `ComponentVM<M>` built with `.Background(true)` and a dispatcher whose
`Background` is a `TestScheduler`-equivalent
**When** `construct()` is called
**Then** the construction work is scheduled on `dispatcher.Background`
**And** the test scheduler advancing time advances the construction

### THR-003 — CollectionChanged reaches an ObserveOn subscriber on the foreground scheduler

**Given** a `CompositeVM<VM>` built with a foreground `TestScheduler` and a
subscriber to `CollectionChanged` with `ObserveOn(dispatcher.Foreground)`
**When** `composite.Add(vm)` is called
**Then** the subscriber's handler is invoked on the foreground scheduler

### THR-004 — Subscriber observes on chosen scheduler via ObserveOn

**Given** a subscriber to `hub.Messages.ObserveOn(scheduler)` for any scheduler
**When** `hub.Send(message)` is called
**Then** the subscriber's handler is invoked on `scheduler`

______________________________________________________________________

## 14. Tree utilities (`UTIL-NNN`) — spec v1.1

### UTIL-001 — walk yields root then descendants in DFS pre-order

**Given** a tree:

```
root: CompositeVM
  ├── a: ComponentVM
  └── b: CompositeVM
        ├── b1: ComponentVM
        └── b2: ComponentVM
```

**When** `list(walk(root))` is materialized
**Then** the sequence is `[root, a, b, b1, b2]`

### UTIL-002 — walk skips empty aggregate slots

**Given** an `AggregateVM3` built with three component factories and not yet constructed
**When** `list(walk(agg))` is materialized
**Then** the sequence is exactly `[agg]`, with no entry for an empty slot
**When** `agg.construct()` runs and `list(walk(agg))` is materialized again
**Then** the sequence is `[agg, agg.Component1, agg.Component2, agg.Component3]`

### UTIL-003 — find returns first matching node and short-circuits

**Given** a tree as in UTIL-001
**And** a predicate `vm => vm.Name == "b1"`
**When** `find(root, predicate)` is called
**Then** the result is `b1`
**And** the predicate was invoked at most for `root`, `a`, `b`, `b1` — never for `b2`

### UTIL-004 — Tree walks report invalid factory output as a recoverable error

**Given** a hierarchy root with a materialized child `A` and a lazy child `B`
**And** `B`'s children factory returns one detached child `C` twice
**When** `walk(root)`, `walk_expanded(root)` and `find(root, _ => false)` each
run to completion
**Then** each raises the flavor's recoverable hydration error (C#
`InvalidOperationException`, Python `ValueError`, TypeScript `Error`, Swift
`HierarchyError.invalidFactoryOutput`, Rust `Err(VmxError::InvalidArgument)`)
and never stops the process
**And** `C` has no parent and `B` keeps no children cache
**And** each walk invokes `B`'s factory again, so the three walks invoke it
three times
**When** `find(root, n => n == A)` runs
**Then** it returns `A` and does not invoke `B`'s factory
**When** the factory then returns a valid snapshot
**Then** `walk(root)` yields `root`, `A`, `B` and the new children

### UTIL-005 — `walk` yields a node once per path that reaches it

**Given** a tree `root` with child `n`, both materialized, a `CompositeVM` `favorites` that holds `n`, and a `CompositeVM` `app` with children `[root, favorites]`
**When** `walk(app)` is materialized
**Then** the sequence is `[app, root, n, favorites, n]`
**And** `find(app, x => x is n)` returns `n`

> Spec: `13-tree-utilities.md` §2, ADR-0401. Rust refuses to add `n` to
> `favorites` with `InconsistentParent` (ADR-0009 §2.46), so `n` has one path.

> Exemptions: Rust structural.

### UTIL-006 — A view-model contributes children through its tree-children hook

**Given** a view-model `Panel` that is not a container, aggregate or `HierarchicalVM` and whose
tree-children hook yields `A` then `B`, where `A`'s hook yields `C`, and a plain view-model `D`
**When** `walk(Panel)`, `find(Panel, name == "C")`, `walk_expanded(Panel)` and `walk(D)` run
**Then** `walk` yields `Panel, A, C, B`; `find` returns `C`; `walk_expanded` yields the same as `walk`;
and `walk(D)` yields only `D`

> Spec: `13-tree-utilities.md` §2 and §5, ADR-0402. The hook is C#
> `IEnumerable<IComponentVM>`, Python `__iter__`, TypeScript `[Symbol.iterator]`,
> Swift `TreeChildrenProviding` and Rust `TreeNode::try_children_nodes`.

### UTIL-007 — `children_of` lists the children that `walk` visits

**Given** a `CompositeVM` `root` with children: leaf `a`, a `GroupVM` `group` (children `g1`, `g2`),
an `AggregateVM3` `agg` (components `s1`, `s2`, `s3`), a `HierarchicalVM` node `t` (one child `c`)
and a view-model `panel` whose tree-children hook (`UTIL-006`) yields leaf `p`
**And** an `AggregateVM3` built with three component factories and not yet constructed
**When** `children_of` is read for that aggregate
**Then** it yields nothing
**When** `root` is constructed and `children_of` is read for each node of `root`
**Then** it yields `[a, group, agg, t, panel]` for `root`, `[g1, g2]` for `group`, `[s1, s2, s3]` for
`agg`, `[c]` for `t`, `[p]` for `panel`, and nothing for `a`
**And** `root` followed by the pre-order closure of `children_of` equals `walk(root)`
**When** `children_of` is read for a `HierarchicalVM` node whose children factory returns `[c2, c2]`
**Then** the read reports the hydration error that `UTIL-004` names

> Spec: `13-tree-utilities.md` §2.1, ADR-0464. The accessor is C# `Tree.ChildrenOf`,
> Python `children_of`, TypeScript and Swift `childrenOf`, and Rust
> `TreeNodeRef::try_children_nodes`.

______________________________________________________________________

## 15. Capability micro-interfaces (`CAP-NNN`) — spec v2.0 / v2.1

Each CAP-NNN test verifies (a) the capability interface is present in the
flavor's public surface with the documented signature, and (b) a fixture class
implementing the capability satisfies the per-interface semantic contract.

### CAP-001 — ISelectable contract

**Given** a fixture class `F` that implements `ISelectable` with
`can_select() -> true` and `select()` recording one invocation
**When** `f.select()` is called after asserting `f.can_select()` returns true
**Then** the recorder has exactly one invocation

### CAP-002 — IDeselectable contract

**Given** a fixture class `F` that implements `IDeselectable` with
`can_deselect() -> true` and `deselect()` recording one invocation
**When** `f.deselect()` is called after asserting `f.can_deselect()` returns true
**Then** the recorder has exactly one invocation

### CAP-003 — ISelectionTogglable contract

**Given** a fixture class `F` that implements `ISelectionTogglable` with
`can_toggle_selection() -> true` and `toggle_selection()` flipping an internal
`selected` flag
**When** `f.toggle_selection()` is called twice, asserting `can_toggle_selection()` first
**Then** the internal flag has returned to its initial value

### CAP-004 — IExpandable contract

**Given** a fixture class `F` that implements `IExpandable` with
`IsExpanded == false`, `can_expand() -> true`, and `expand()` flipping
`IsExpanded` to true
**When** `f.expand()` is called after asserting `f.can_expand()` returns true
**Then** `f.IsExpanded == true`

### CAP-005 — ICollapsible contract

**Given** a fixture class `F` that implements `ICollapsible` with
`can_collapse() -> true` and `collapse()` recording one invocation
**When** `f.collapse()` is called after asserting `f.can_collapse()` returns true
**Then** the recorder has exactly one invocation

### CAP-006 — IExpansionTogglable contract

**Given** a fixture class `F` that implements `IExpansionTogglable` with
`can_toggle_expansion() -> true` and `toggle_expansion()` flipping an internal
`expanded` flag
**When** `f.toggle_expansion()` is called twice, asserting `can_toggle_expansion()` first
**Then** the internal flag has returned to its initial value

### CAP-007 — IClosable contract

**Given** a fixture class `F` that implements `IClosable` with
`can_close() -> true` and `close()` recording one invocation
**When** `f.close()` is called after asserting `f.can_close()` returns true
**Then** the recorder has exactly one invocation

### CAP-008 — ISearchable contract

**Given** a fixture class `F` that implements `ISearchable` with `SearchTerm = ""`
**When** `f.SearchTerm = "abc"` is set, then `f.search()` is called after
asserting `f.can_search()` returns true
**Then** `f.SearchTerm == "abc"`
**And** the search recorder records the term `"abc"`

### CAP-009 — IApprovable contract

**Given** a fixture class `F` that implements `IApprovable` with
`can_approve() -> true` and `approve()` recording one invocation
**When** `f.approve()` is called after asserting `f.can_approve()` returns true
**Then** the recorder has exactly one invocation

### CAP-010 — ICancelable contract

**Given** a fixture class `F` that implements `ICancelable` with
`can_cancel() -> true` and `cancel()` recording one invocation
**When** `f.cancel()` is called after asserting `f.can_cancel()` returns true
**Then** the recorder has exactly one invocation

### CAP-011 — ISavable<T> contract

**Given** a fixture class `F` that implements `ISavable<T>` for some `T`
with `can_save(item) -> true` and `save(item)` recording the item
**When** `f.save(item_a)` is called after asserting `f.can_save(item_a)` returns true
**Then** the recorder records `item_a`

### CAP-012 — IManagable<T> contract

**Given** a fixture class `F` that implements `IManagable<T>` for some `T`
with `can_manage(item) -> true` and `manage(item)` recording the item
**When** `f.manage(item_a)` is called after asserting `f.can_manage(item_a)` returns true
**Then** the recorder records `item_a`

### CAP-013 — INewCreatable contract

**Given** a fixture class `F` that implements `INewCreatable` with
`can_create_new() -> true` and `create_new()` recording one invocation
**When** `f.create_new()` is called after asserting `f.can_create_new()` returns true
**Then** the recorder has exactly one invocation

### CAP-014 — IDeletable<T> contract

**Given** a fixture class `F` that implements `IDeletable<T>` for some `T`
with `can_delete(item) -> true` and `delete(item)` recording the item
**When** `f.delete(item_a)` is called after asserting `f.can_delete(item_a)` returns true
**Then** the recorder records `item_a`

### CAP-015 — IUpdatable<T> contract

**Given** a fixture class `F` that implements `IUpdatable<T>` for some `T`
with `can_update(item) -> true` and `update(item)` recording the item
**When** `f.update(item_a)` is called after asserting `f.can_update(item_a)` returns true
**Then** the recorder records `item_a`

### CAP-016 — ICurrentDeletable contract

**Given** a fixture class `F` that implements `ICurrentDeletable` with
`can_delete_current() -> true` and `delete_current()` recording one invocation
**When** `f.delete_current()` is called after asserting `f.can_delete_current()` returns true
**Then** the recorder has exactly one invocation

### CAP-017 — ICurrentUpdatable contract

**Given** a fixture class `F` that implements `ICurrentUpdatable` with
`can_update_current() -> true` and `update_current()` recording one invocation
**When** `f.update_current()` is called after asserting `f.can_update_current()` returns true
**Then** the recorder has exactly one invocation

### CAP-018 — Lifecycle capability set

**Given** a fixture class `F` that implements all three of `IConstructable`,
`IDestructable`, and `IReconstructable`
**When** the API surface is inspected
**Then** `F` has `can_construct`, `construct`, `can_destruct`, `destruct`,
`can_reconstruct`, and `reconstruct` members at the documented signatures

### CAP-019 — A single VM may implement multiple capabilities

**Given** a fixture class `F` declared as implementing
`ISelectable, IExpandable, IClosable, IApprovable, ICancelable` simultaneously
**When** the type is queried for each interface
**Then** the answer is `true` for all five interfaces
**And** invoking each interface's verb (after asserting its can\_-predicate)
records an invocation on the correct recorder

### CAP-020 — Core VM types do NOT implement non-baseline capabilities by default

**Given** a default-built `ComponentVM` (non-modeled, base type)
**When** the type is queried for `ISelectable`, `IExpandable`, `IClosable`,
`INewCreatable`, `ICurrentDeletable`, `ISearchable`
**Then** the answer is `false` for every one of those six
**And** the base VM does still report `true` for `IConstructable`,
`IDestructable`, and `IReconstructable` (lifecycle capabilities are baseline)

### CAP-021 — `IFilterable<TItem>` capability contract surface and opt-in behavior

**Given** a fixture class `F` that implements `IFilterable<TItem>` and a minimal
`CompositeVM` wrapper that opts in by declaring the capability
**When** the API surface is inspected
**Then** `F` exposes a settable `Filter` predicate and a `can_filter()` decision
**And** setting `Filter` to `null`/`None` clears the filter (no predicate applied)
**And** a VM that does NOT opt in reports `false` for `IFilterable<TItem>`

### CAP-022 — `IPageable` capability contract surface and clamping/navigation behavior

**Given** a fixture class `F` that implements `IPageable` with a minimal opt-in
implementer
**When** the API surface is inspected
**Then** `F` exposes mutable `PageSize` and `CurrentPageIndex`, derived `PageCount`
and `IsPagingEnabled`
**And** setting `PageSize = 0` means "all items in one page" and disables paging
(`IsPagingEnabled == false`)
**And** `move_to_first_page()`, `move_to_previous_page()`, `move_to_next_page()`,
and `move_to_last_page()` are present and behave as no-ops at their respective
bounds
**And** `CurrentPageIndex` is clamped to `[0, PageCount-1]` when `PageSize > 0`

______________________________________________________________________

## 16. Null-object service variants (`NULL-NNN`) — spec v2.0

Each NULL-NNN test verifies a null-object variant satisfies its service
contract as a safe no-op per ADR-0017.

### NULL-001 — NullMessageHub is a safe no-op

**Given** a `NullMessageHub` instance
**And** a subscriber to `Messages` that records every emission and counts completion
**When** `Send(message)` is called any number of times
**Then** the subscriber records zero emissions
**And** the subscription completes immediately upon subscribe (no values, no error)
**And** no exception is raised by any of the calls

### NULL-002 — NullDispatcher schedules synchronously on the calling thread

**Given** a `NullDispatcher` instance
**When** an action is scheduled on `Foreground` or on `Background`
**Then** the action executes synchronously on the calling thread
**And** by the time the schedule call returns, the action has completed

### NULL-003 — Null-object convention is satisfied for the base core service contracts

**Given** the base-package core service contracts that this ID tests:
`IMessageHub` and `IDispatcher` (the core contracts `ILocalizer` and
`IDialogService` are covered by LOC-002 and DIA-005, and the sub-package
contract `INotificationHub` by NOTIF-009, not by this ID)
**When** the flavor's public surface is inspected
**Then** each contract has a paired null variant (`NullMessageHub`,
`NullDispatcher`) reachable from the public surface
**And** the null variant satisfies the contract (its operations are total —
they do not raise on any input)

______________________________________________________________________

## 17. Derived properties (`DPROP-NNN`) — spec v2.0

Each DPROP-NNN test verifies the `DerivedProperty<TValue>` contract from
spec/15-derived-properties.md.

### DPROP-001 — Single-source derived value computes on construction

**Given** a single source observable `s1` whose latest value is `10`
**And** a `DerivedProperty<int>` built from `s1` with transform `x => x * 2`
**When** `Value` is read after the derived property is constructed
**Then** `Value == 20`

### DPROP-002 — Source change triggers recompute

**Given** a `DerivedProperty<int>` built from source `s1` (initial `10`) with
transform `x => x * 2`
**When** `s1` emits the value `5`
**Then** `Value == 10`

### DPROP-003 — Two-source derived value

**Given** sources `s1` (initial `3`) and `s2` (initial `4`)
**And** a `DerivedProperty<int>` built from `(s1, s2)` with transform `(a, b) => a + b`
**When** `Value` is read after construction
**Then** `Value == 7`
**When** `s2` emits `6`
**Then** `Value == 9`

### DPROP-004 — Five-source derived value (spec minimum)

**Given** sources `s1..s5` with initial values `(1, 2, 3, 4, 5)`
**And** a `DerivedProperty<int>` built from all five with transform `sum`
**When** `Value` is read after construction
**Then** `Value == 15`

### DPROP-005 — Mutation of any source recomputes

**Given** the five-source setup from DPROP-004
**When** `s3` emits the value `30`
**Then** `Value == 1 + 2 + 30 + 4 + 5 == 42`

### DPROP-006 — Default-built derived property is read-only

**Given** a `DerivedProperty<int>` built without a validator or write-back
**When** `CanSet(any_value)` is queried
**Then** the result is `false` for every input

### DPROP-007 — Validator + write-back enables SetValue

**Given** a `DerivedProperty<int>` built with validator `v => v > 0` and a
recording write-back action
**When** `SetValue(5)` is called
**Then** the write-back action records `5`
**And** when `SetValue(-1)` is called, the operation raises and the write-back
is NOT invoked

### DPROP-008 — Write-back action receives the value

**Given** a `DerivedProperty<int>` built with validator `_ => true` and
write-back action `v => recorder.Add(v)`
**When** `SetValue(7)` is called
**Then** the recorder has exactly one entry, equal to `7`

### DPROP-009 — ValueChanged emits on recompute

**Given** a `DerivedProperty<int>` from `s1` (initial `1`) and a subscriber
to `ValueChanged`
**When** `s1` emits `2`, then `3`
**Then** the subscriber observes the sequence `[2, 3]`
**And** the subscriber did NOT observe the initial value as an emission
(only post-construction changes count)

### DPROP-010 — ValueChanged does not emit when transform output is unchanged

**Given** a `DerivedProperty<int>` from `(s1, s2)` with transform `(a, b) => a + b`
and a subscriber to `ValueChanged`
**And** initial values `s1=5, s2=5` so `Value == 10`
**When** `s1` emits `3` (so the transform produces `3 + 5 == 8`) then `s2` emits `7`
(so the transform produces `3 + 7 == 10` again)
**Then** the subscriber observes exactly `[8, 10]` — the second mutation
re-produces `10` and is not suppressed because the previous value was `8`
**When** continuing with `s1` emits `3` again (same source value)
**Then** no additional emission (transform output stays `10`)

### DPROP-011 — Dispose ends subscriptions and ValueChanged completes

**Given** a `DerivedProperty<int>` from `s1` (initial `1`) with a subscriber
to `ValueChanged` that records completion
**When** the derived property's `Dispose` is called
**Then** the subscriber's `complete` (or equivalent) callback is invoked
**And** subsequent emissions from `s1` do NOT update `Value` further

### DPROP-012 — Derived-property scenarios match fixture

**Given** the JSON fixture `spec/fixtures/derived-properties.json`
**When** each scenario is exercised — initial values populate sources, the
named transform is resolved, a subscriber to `ValueChanged` is attached before
the first mutation, and the mutation sequence is replayed
**Then** the sequence of `Value` reads (one initial, one after each mutation)
matches `expected_values` exactly
**And** the sequence of values published on `ValueChanged` matches
`expected_emissions` exactly

### DPROP-013 — a failing `ValueChanged` subscriber stops neither the property nor the other subscribers

**Given** a `DerivedProperty` over one source
**And** two `ValueChanged` subscribers, A then B, where A records each value
and then fails on every delivery
**When** the source emits two values whose transforms differ from each other
and from the current value
**Then** `Value` equals the second transformed value
**And** A and B each record both changed values, once each
**And** no failure reaches the code that made the source emit (C# discards it,
Python logs it, TypeScript reports it through rxjs, and Rust catches the
panic)
**And** Swift, whose `ValueChanged` has the failure type `Never`, asserts that
structure and the delivery to both subscribers

> Spec: `15-derived-properties.md` §4.1, `03-messages.md` §3.6, ADR-0191.

> Exemptions: Swift structural.

### DPROP-014 — `Value` raises until every source has emitted, and the first value is silent

**Given** a `DerivedProperty<int>` from two sources `s1` and `s2` that hold no
value, with transform `(a, b) => a + b`, and a subscriber to `ValueChanged`
**When** only `s1` emits `1`
**Then** a read of `Value` raises the flavor's no-value error (C#
`InvalidOperationException`, Python `RuntimeError`, TypeScript `Error`, Swift
`DerivedPropertyError.noValueYet`)
**When** `s2` emits `2`
**Then** `Value` is `3`
**And** the subscriber observed no emission
**And** Rust, whose properties always have a value, asserts that
`DerivedProperty::new(5).value()` is `5` and that a `from_one` property has its
computed value at construction without an emission

> Spec: `15-derived-properties.md` §2.1, ADR-0272.

> Exemptions: Rust structural.

______________________________________________________________________

### DPROP-015 — A failing transform stops one recompute, and the property recovers

**Given** a `DerivedProperty` from one source whose transform fails for input `2`
**When** the source emits `1`, then `2`
**Then** `Value` is the value for `1`, `ValueChanged` published nothing, and the failure
did not reach the code that emitted `2`
**When** the source emits `3`
**Then** `Value` is the value for `3`, and `ValueChanged` published it once
**And** a failing first computation leaves no value until a later computation succeeds,
and that first value is stored without a `ValueChanged` emission. Rust asserts that a
panicking first computation panics out of the factory. Swift asserts that its sources have
the failure type `Never`.

> Spec: `15-derived-properties.md` §4.2, ADR-0358.

> Exemptions: Swift structural; Rust variant.

______________________________________________________________________

### DPROP-016 — A failing or completing source keeps the last value

**Given** a `DerivedProperty` from one source, after the source emitted `1`
**When** the source fails (C#, Python, TypeScript), or completes (all five flavors)
**Then** `Value` keeps the value for `1`, and `ValueChanged` has not completed
**When** `Dispose()` is called
**Then** `ValueChanged` completes
**And** the failure does not reach the code that failed the source.

> Spec: `15-derived-properties.md` §4.2, ADR-0358.

> Exemptions: Swift structural; Rust structural.

______________________________________________________________________

### DPROP-017 — Equality follows the flavor's comparison

**Given** an identity `DerivedProperty` whose source emits `1`, `NaN`, `NaN`, `0`, `-0`
**When** each value is emitted
**Then** the published values are `NaN`, `0` in C#, `NaN`, `NaN`, `0` in Python, Swift and
Rust, and `NaN`, `0`, `-0` in TypeScript
**And** a second instance equal by value is published in TypeScript only.

> Spec: `15-derived-properties.md` §6, ADR-0358.

______________________________________________________________________

### DPROP-018 — `Values` replays the current value, then delivers each later value

**Given** a `DerivedProperty<int>` over one source that has not emitted (in Rust, a source that
holds `0`), a `Values` subscriber A that fails after it records each value, and a
`ValueChanged` subscriber C
**When** the source emits `1` twice, a `Values` subscriber B attaches, and the source emits `2`
**Then** B receives `1` during its subscribe call
**And** A and B each receive `1` and then `2`, once each (in Rust, A first receives `0`)
**And** C receives `2` only (in Rust, `1` and `2`)
**And** C receives `2` before A and B do, and `Value` is `2` in each of these callbacks
**And** no failure reaches the code that made the source emit
**And** Swift, whose `values` has the failure type `Never`, asserts that structure.

> Spec: `15-derived-properties.md` §4.3, ADR-0450.

> Exemptions: Swift structural.

______________________________________________________________________

### DPROP-019 — `Values` completes at disposal and adds no source subscription

**Given** a `DerivedProperty<int>` over one source, whose `Value` is `7`, and two `Values`
subscribers
**When** the source completes
**Then** neither subscriber has completed, and a new `Values` subscriber receives `7`
**When** `Dispose()` is called twice
**Then** each subscriber receives completion once, after its last value
**And** a `Values` subscriber made after disposal receives completion only
**And** the source was subscribed once in total. A Rust source does not report its
subscriptions, so Rust asserts that the `values()` subscriptions ran no transform.
**When** the first of two `Values` subscribers of another property disposes that property while
it receives a value
**Then** both subscribers receive that value and then completion, once each.

> Spec: `15-derived-properties.md` §4.3, ADR-0450.

> Exemptions: Rust variant.

______________________________________________________________________

### DPROP-020 — `Values` keeps the stored order when a subscriber changes a source

**Given** a `DerivedProperty<int>` over one source, whose `Value` is `1`, two `Values`
subscribers A and B, and a `ValueChanged` subscriber C
**When** the source emits `2`, and A makes it emit `3` while A receives `2`
**Then** A and B each receive `1`, `2` and `3` in that order, and C receives `2` and `3`
**And** A receives `3` only after its callback for `2` has returned
**When** the source emits `4`, and C makes it emit `5` while C receives `4`
**Then** A and B each receive `4` and then `5`
**When** the source emits `6`, and C and A each add a `Values` subscriber while they receive `6`
**Then** each new subscriber receives `6` once
**When** a new `Values` subscriber makes the source emit `7` while it receives the replayed `6`
**Then** it receives `6` and then `7`, and A and B each receive `7` once.

> Spec: `15-derived-properties.md` §4.3, ADR-0450.

### DPROP-021 — `ValueChanged` delivers the changes in order, and disposal drops the waiting change

**Given** a `DerivedProperty<int>` over one source, whose `Value` is `1`, and two `ValueChanged`
subscribers A and B
**When** the source emits `2`, and A makes it emit `3` while A receives `2`
**Then** A and B each receive `2` and then `3`, and `Value` is `3`
**Given** a `DerivedProperty<int>` over one source, whose `Value` is `1`, and two `ValueChanged`
subscribers A and B
**When** the source emits `2`, and A makes it emit `3` and then disposes the property while A
receives `2`
**Then** B does not receive `3`, and B receives its completion once

> Spec: `15-derived-properties.md` §4.3, ADR-0509.
> (Added in spec 3.30.0 per ADR-0509.)

______________________________________________________________________

## 18. Command decorators (`CMDD-NNN`) — spec v2.0

Each CMDD-NNN test verifies the behavior of the three decorators of
`04-commands.md` §8. Chapter 04 §11 maps each ID to its rule and ADR.

### CMDD-001 — CompositeCommand.CanExecute is OR over inner commands

**Given** a `CompositeCommand` aggregating inner commands `c1` (`CanExecute() == false`)
and `c2` (`CanExecute() == true`)
**When** `composite.CanExecute()` is called
**Then** the result is `true`
**And** when both inners return false, the result is `false`

### CMDD-002 — CompositeCommand.Execute invokes only enabled inner commands

**Given** a `CompositeCommand` aggregating `c1` (`CanExecute() == true`, records),
`c2` (`CanExecute() == false`, records), and `c3` (`CanExecute() == true`, records)
**When** `composite.Execute()` is called
**Then** `c1` and `c3` each record one invocation, `c1` before `c3`
**And** `c2` records zero invocations

### CMDD-003 — CompositeCommand propagates inner CanExecuteChanged

**Given** a `CompositeCommand` aggregating `c1` with a trigger, and a subscriber to
the composite's `CanExecuteChanged`
**When** `c1`'s trigger fires
**Then** the subscriber observes a `CanExecuteChanged` emission

### CMDD-004 — DecoratorCommand.CanExecute is inner AND extra-predicate

**Given** a `DecoratorCommand` wrapping `inner` (`CanExecute() == true`) with extra
predicate returning `false`
**When** `decorator.CanExecute()` is called
**Then** the result is `false`
**And** when the extra predicate returns `true`, the result is `true`
**And** when `inner.CanExecute()` is `false`, the result is `false` regardless of
the extra predicate

### CMDD-005 — DecoratorCommand.Execute invokes pre, inner, post in order

**Given** a `DecoratorCommand` wrapping `inner` (records) with pre-action `pre`
(records) and post-action `post` (records)
**When** `decorator.Execute()` is called (and `CanExecute` is true)
**Then** the recorded order is `[pre, inner, post]`

### CMDD-006 — DecoratorCommand.Execute is no-op when CanExecute is false

**Given** a `DecoratorCommand` wrapping `inner` (records) with extra predicate
returning `false`
**When** `decorator.Execute()` is called
**Then** `inner`, `pre`, and `post` all record zero invocations

### CMDD-007 — ConfirmationDecoratorCommand invokes inner only when confirmed

**Given** a `ConfirmationDecoratorCommand` wrapping `inner` (records) with a confirm
delegate that resolves `true`
**When** `decorator.ExecuteAsync()` (the awaitable entry point; spec/04 §8.3.1) is
called and the resulting task is awaited
**Then** `inner` records one invocation
**And** when the confirm delegate resolves `false`, `inner` records zero invocations

### CMDD-008 — ConfirmationDecoratorCommand.CanExecute delegates to inner

**Given** a `ConfirmationDecoratorCommand` wrapping `inner` with no extra gating
**When** `decorator.CanExecute()` is called
**Then** the result equals `inner.CanExecute()` for any state of `inner`

### CMDD-009 — Decorators compose (decorator of confirmation of relay)

**Given** a `RelayCommand` `relay` (records) wrapped by `ConfirmationDecoratorCommand`
`conf` (confirm returns `true`) wrapped by `DecoratorCommand` `dec` (no pre/post,
no extra predicate)
**When** `dec.Execute()` is called (and its completion awaited where the
flavor's confirmation runs asynchronously)
**Then** `relay` records exactly one invocation

### CMDD-010 — ConfirmationDecoratorCommand surfaces fire-and-forget errors on `errors`

Per spec/04-commands.md §8.3.1 and ADR-0049. Full-parity in every flavor that
ships `ConfirmationDecoratorCommand` (C#, Python, TypeScript, Swift, Rust).

**Given** a `ConfirmationDecoratorCommand` wrapping `inner`, and a subscriber to its
`errors` observable
**When** the fire-and-forget `Execute()` runs with a `confirm` delegate that
rejects/raises
**Then** the subscriber observes that exception on `errors` (it is NOT swallowed)
**And** when instead `confirm` resolves `true` and `inner.Execute()` throws, the
subscriber observes the inner exception on `errors` (not Swift: a Swift
`Command.execute()` cannot throw, so Swift tests the throwing-`confirm` clause
only; ADR-0184)

> Exemptions: Swift structural.

### CMDD-011 — Disposed composite and decorator commands are inert

Per spec/04-commands.md §8.4 and ADR-0134.

**Given** a `CompositeCommand` over recording inner commands and a
`DecoratorCommand` with a recording extra predicate, pre-action, post-action, and
inner command
**When** each wrapper is disposed twice and then queried and executed
**Then** `CanExecute()` returns `false`
**And** `Execute()` records no predicate, pre-action, post-action, or inner
invocation
**And** the inner commands are not disposed and still execute directly

### CMDD-012 — Disposed confirmation decorators are inert, including a pending confirmation

Per spec/04-commands.md §8.4 and ADR-0134.

**Given** a `ConfirmationDecoratorCommand` wrapping a recording inner command, and
a subscriber to its `errors`
**When** it is disposed, then queried and executed
**Then** `CanExecute()` returns `false` and the `confirm` delegate is not invoked
**And** when instead disposal lands while a confirmation is pending, and that
confirmation then resolves `true`, `false`, or faulted, the inner command
records no invocation and `errors` emits nothing
**And** the inner command is not disposed

### CMDD-013 — Disposal during execution admits no later inner work

Per spec/04-commands.md §8.4 and ADR-0134.

**Given** a `CompositeCommand` whose first child disposes the composite, and a
`DecoratorCommand` whose extra predicate (in a second case, whose pre-action)
disposes the decorator
**When** each wrapper is executed
**Then** the composite invokes no later child
**And** the decorator does not invoke its inner command
**And** the decorator whose pre-action ran invokes its post-action exactly once
**And** a decorator whose inner command throws still invokes its post-action once
and the exception propagates (not Swift: a Swift `Command.execute()` cannot
throw; ADR-0184)

> Exemptions: Swift structural.

### CMDD-014 — Awaited confirmation completes when an async inner completes

Per spec/04-commands.md §8.3.2 and ADR-0145.

**Given** a `ConfirmationDecoratorCommand` over an async inner command whose
body blocks until released, with a `confirm` delegate that resolves `true`
**When** `ExecuteAsync()` is awaited
**Then** the awaiter has not completed while the inner body is blocked
**And** it completes after the body is released
**And** the inner's awaitable entry point ran exactly once and its synchronous
`Execute()` never ran for this call

**When** `confirm` resolves `false`
**Then** the awaiter completes and the inner command is not invoked

**Given** a synchronous inner command
**When** `ExecuteAsync()` is awaited with `confirm` resolving `true`
**Then** `inner.Execute()` runs exactly once and the awaiter completes after it
returns

### CMDD-015 — Failures reach exactly one channel

Per spec/04-commands.md §8.3.1/§8.3.2 and ADR-0145.

**Given** a `ConfirmationDecoratorCommand` over an async inner command whose
body fails after being released
**When** `ExecuteAsync()` is awaited
**Then** the failure propagates to the awaiter
**And** nothing is emitted on the decorator's `errors` or the inner's error
channel

**When** the same decorator is run through the fire-and-forget `Execute()`
**Then** the inner's error channel emits the failure exactly once
**And** the decorator's `errors` emits nothing

**When** `confirm` itself fails on the fire-and-forget path
**Then** the decorator's `errors` emits that failure exactly once and the inner
is not invoked

### CMDD-016 — The inner keeps its own admission and cancellation

Per spec/04-commands.md §8.3.2 and ADR-0145.

**Given** a `ConfirmationDecoratorCommand` over an `AsyncRelayCommand`, with an
awaited `ExecuteAsync()` whose confirmation is pending
**When** the inner starts executing elsewhere and `confirm` then resolves `true`
**Then** the inner drops the decorator's call, its body runs no second time,
and the awaiter completes
**And** an inner already executing before the call disables the decorator
through `CanExecute`, so `confirm` is not invoked

**Given** an async inner whose body observes cancellation
**When** the inner's `Cancel` is called while an awaited decorator call is in
flight
**Then** the awaiter completes with the inner's own cancellation outcome,
unchanged by the decorator

### CMDD-017 — Nested wrappers are awaited; disposal does not own the inner

Per spec/04-commands.md §8.3.2/§8.4 and ADR-0145.

**Given** an outer `ConfirmationDecoratorCommand` over an inner
`ConfirmationDecoratorCommand` over an async command whose body blocks
**When** the outer `ExecuteAsync()` is awaited and both confirmations resolve
`true`
**Then** the outer awaiter completes only after the body is released, and the
body ran exactly once

**When** a decorator is disposed while its async inner body is blocked
**Then** the inner is neither cancelled nor disposed
**And** the awaiter completes when the body is released

**When** a decorator is disposed while its confirmation is pending
**Then** resolving the confirmation `true` starts no inner work

### CMDD-018 — `Execute()` never runs the inner command inside its own call

Per spec/04-commands.md §8.3.1 and ADR-0195.

**Given** a `ConfirmationDecoratorCommand` over a synchronous inner command
**And** a `confirm` delegate that returns a `true` result that is already
complete
**And** the test marks its own thread as inside `Execute()` for the duration
of the call (a thread-local mark where the flavor has threads)
**When** `Execute()` is called and the test then waits a bounded time for the
inner command
**Then** the inner command ran exactly once
**And** the inner command did not see the mark, so it did not run inside the
`Execute()` call

### CMDD-019 — Disposing a live wrapper notifies its own subscribers once

Per spec/04-commands.md §8.4 and ADR-0222.

**Given** a `CompositeCommand`, a `DecoratorCommand`, and a
`ConfirmationDecoratorCommand`, each over its own inner relay command
**And** a subscriber of the wrapper's `CanExecuteChanged` and a subscriber of
the inner command's `CanExecuteChanged`
**When** each wrapper is disposed twice
**Then** the wrapper subscriber receives exactly one notification
**And** the wrapper's `CanExecute()` returns `false`
**And** the inner subscriber receives nothing

**Given** a `CompositeCommand`, a `DecoratorCommand`, or a
`ConfirmationDecoratorCommand`, each over an inner `AsyncRelayCommand`
**When** the inner command is disposed
**Then** in Python and TypeScript, the wrapper's change stream completes once, because
it passes the inner completion through
**And** in Rust, a decorator's change hub completes when the inner hub completes
**And** in Swift, the wrapper's change publisher does not complete
**And** whether the wrapper's own change stream completes when the wrapper is disposed
is flavor-defined (spec/04 §8.4)

The clauses on the inner disposal do not apply to C#: `CanExecuteChanged` is an event,
and an event has no completion.

> Exemptions: C# not-applicable.

### CMDD-020 — CompositeCommand stops at a child whose Execute throws

Per spec/04-commands.md §8.1 and ADR-0269.

**Given** a `CompositeCommand` aggregating `c1`, `c2` and `c3`, all enabled and
recording, where `c2`'s task throws (Rust: panics)
**When** `composite.Execute()` is called
**Then** the exception of `c2` reaches the caller
**And** `c1` records one invocation and `c3` records zero
(not Swift: a Swift `Command.execute()` cannot throw; ADR-0184. The Swift test
asserts that `c1`, `c2` and `c3` run in that order.)

> Exemptions: Swift structural.

### CMDD-021 — A decorator reports its inner command's blocked reason

Per spec/04-commands.md §8.2, §8.3 and ADR-0331.

**Given** a relay command `c` whose reason function returns `"locked"`, and a
`DecoratorCommand` `d` and a `ConfirmationDecoratorCommand` `k`, each wrapping `c`
**When** `BlockedReason()` is read on `d` and on `k`
**Then** each returns `"locked"`
**When** `d` and `k` are disposed, and `BlockedReason()` is read on each
**Then** each returns null

### CMDD-022 — A composite reports a blocked reason only when every child is blocked

Per spec/04-commands.md §8.1 and ADR-0331.

**Given** a `CompositeCommand` over children `A` and `B`, whose reason functions
return `"a"` and `"b"`
**When** `BlockedReason()` is read on the composite
**Then** it returns `"a"`, the first non-null child reason in child order
**When** the reason function of `B` returns null, and `RaiseCanExecuteChanged()`
is called on `B`
**Then** the composite's `CanExecute()` is `true` and its `BlockedReason()` is null

### CMDD-023 — A decorator keeps the inner failure when its post-action also fails

Per spec/04-commands.md §8.4 and ADR-0354.

**Given** a `DecoratorCommand` with a pre-action and a post-action
**When** it executes, its inner command throws error A, and its post-action throws error B
**Then** the post-action runs exactly once
**And** the caller receives error A
**When** instead only the post-action throws error B
**Then** the caller receives error B
(Rust: a panic plays the role of a throw, and the caller's `catch_unwind` receives
the inner panic payload. Swift: neither the inner command nor the post-action can
throw (ADR-0184); the Swift test asserts that the post-action runs exactly once,
after the inner command.)

> Exemptions: Swift structural.

______________________________________________________________________

## 19. Notification sub-package (`NOTIF-NNN`) — spec v2.0 / v2.1

Each NOTIF-NNN test verifies the `INotificationHub` contract from
spec/16-notifications.md and ADR-0013.

### NOTIF-001 — Post returns an awaitable that completes when Resolve is called

**Given** a `NotificationHub` instance and a notification
`n = Notification(Notification, "info")`
**When** `task = hub.Post(n)` is called, then `hub.Resolve(n, Approve)` is called
**Then** awaiting `task` yields `Approve`

### NOTIF-002 — Post adds the notification to Pending

**Given** a `NotificationHub` with a subscriber to `Pending`
**When** `hub.Post(n)` is called
**Then** the subscriber observes a new `Pending` snapshot whose contents include `n`

### NOTIF-003 — Resolve removes the notification from Pending

**Given** a `NotificationHub` with `n` posted and pending
**And** a subscriber to `Pending` that captures every snapshot
**When** `hub.Resolve(n, Approve)` is called
**Then** the final observed `Pending` snapshot does NOT include `n`

### NOTIF-004 — NotificationType has Error / Notification / Confirmation values

**Given** the `NotificationType` enum
**When** its values are enumerated
**Then** the set is exactly `{Error, Notification, Confirmation}`

### NOTIF-005 — NotificationReaction has Pending / Approve / Reject values

**Given** the `NotificationReaction` enum
**When** its values are enumerated
**Then** the set is exactly `{Pending, Approve, Reject}`

### NOTIF-006 — The resolved task carries the reaction value

**Given** a `NotificationHub` with `n` posted and `task = hub.Post(n)`
**When** `hub.Resolve(n, Reject)` is called
**Then** awaiting `task` yields `Reject`

### NOTIF-007 — Confirmation notifications can be resolved Approve or Reject

**Given** a `NotificationHub`
**And** `nApprove = Notification(Confirmation, "x")` posted via `taskA = hub.Post(nApprove)`
**And** `nReject  = Notification(Confirmation, "y")` posted via `taskR = hub.Post(nReject)`
**When** `hub.Resolve(nApprove, Approve)` and `hub.Resolve(nReject, Reject)`
**Then** `taskA` yields `Approve`
**And** `taskR` yields `Reject`

### NOTIF-008 — Resolving a notification not in Pending is a no-op

**Given** a `NotificationHub` and a fresh notification `n` that was never posted
**When** `hub.Resolve(n, Approve)` is called
**Then** no exception is raised
**And** `Pending` is unchanged

### NOTIF-009 — NullNotificationHub.Post resolves to Approve immediately

**Given** a `NullNotificationHub` instance and a notification
`n = Notification(Confirmation, "x")`
**When** `task = hub.Post(n)` is called
**Then** awaiting `task` yields `Approve`
**And** the wait completes immediately (does not block on user input)

### NOTIF-010 — make_confirm helper returns true iff resolved Approve

**Given** a `NotificationHub` and the helper `confirm = make_confirm(hub, "ok?")`
**When** the call `confirm()` is initiated and the next pending notification
is resolved Approve
**Then** awaiting `confirm()` yields `true`
**And** when the next pending notification is resolved Reject instead, awaiting
yields `false`

### NOTIF-011 — `NotificationVM` opacity decays linearly from 1.0 to 0.0 over `Lifespan` — spec v2.1

**Given** a `NotificationVM` with `Lifespan = 10 s` constructed under a `TestScheduler`
**When** `Opacity` is read at construction time
**Then** `Opacity` is `1.0`
**When** the scheduler is advanced by 5 s
**Then** `Opacity` is approximately `0.5` (±0.01)
**When** the scheduler is advanced to the full 10 s mark
**Then** `Opacity` is approximately `0.0` (±0.01)

### NOTIF-012 — `NotificationVM` auto-dismisses (resolves Approve) when `RemainingTime` reaches 0 — spec v2.1

**Given** a `NotificationVM` with `Lifespan = 10 s` under a `TestScheduler`
**And** the notification has been posted to a `NotificationHub`
**When** the scheduler is advanced by 10 s
**Then** `IsResolved` is `true`
**And** the hub notification is resolved with `NotificationReaction.Approve`

### NOTIF-013 — `ConfirmationVM` exposes `ApproveCommand` and `RejectCommand`; each resolves with the corresponding `NotificationReaction` — spec v2.1

**Given** a `ConfirmationVM` wrapping a posted notification
**When** `ApproveCommand.Execute()` is called
**Then** the hub notification is resolved with `NotificationReaction.Approve`
**And** `IsResolved` is `true`

**Given** a second `ConfirmationVM` wrapping a different posted notification
**When** `RejectCommand.Execute()` is called
**Then** the hub notification is resolved with `NotificationReaction.Reject`
**And** `IsResolved` is `true`

### NOTIF-014 — Manual `DismissCommand` cancels the lifespan timer; subsequent timer ticks have no effect — spec v2.1

**Given** a `NotificationVM` with `Lifespan = 10 s` under a `TestScheduler`
**And** the notification has been posted to a `NotificationHub`
**When** `DismissCommand.Execute()` is called at time 0
**And** the scheduler is advanced past the full 10 s lifespan
**Then** the hub notification is resolved exactly once (not twice)
**And** `IsResolved` is `true`

### NOTIF-015 — Hub-side `Resolve()` on the notification propagates to VM `IsResolved` state — spec v2.1

**Given** a `NotificationVM` wrapping a posted notification
**And** `IsResolved` is initially `false`
**When** `hub.Resolve(notification, NotificationReaction.Approve)` is called externally
(not through the VM's own commands)
**Then** `IsResolved` becomes `true`
**And** the lifespan timer is cancelled (no further auto-dismiss effects)

### NOTIF-016 — Deterministic behavior under injected `TestScheduler` / fake clock — spec v2.1

**Given** a `NotificationVM` with `Lifespan = L` under a `TestScheduler` starting at
virtual time 0
**When** the scheduler is advanced to exactly `L`
**Then** `RemainingTime` is 0
**And** `Opacity` is 0.0
**And** auto-dismiss fires exactly once
**And** no further effects occur when the scheduler advances beyond `L`

### NOTIF-017 — Hub dispose resolves in-flight waiters with `Pending` — spec v2.5.0

**Given** a `NotificationHub` with one or more posted-but-unresolved notifications
**And** a subscriber to `Pending`
**When** the hub is disposed
**Then** every in-flight awaitable returned by `Post` resolves with
`NotificationReaction.Pending`
**And** the `Pending` observable completes once
**And** the subscriber receives no value from the dispose (no final empty
snapshot; ADR-0197)
**And** a subsequent `Post` resolves immediately with `Pending` and does not enqueue
**And** a subsequent `Resolve` is a no-op
**And** disposing again is a no-op (idempotent)

### NOTIF-018 — commands report `CanExecute == false` during VM disposal

**Given** a posted confirmation and a `ConfirmationVM` for it
**And** a handler on the `CanExecuteChanged` of each of `DismissCommand`,
`ApproveCommand`, and `RejectCommand`
**And** each handler reads `CanExecute()` of all three commands and then calls
`RejectCommand.Execute()`
**When** `Dispose()` is called
**Then** the handlers ran at least once
**And** every read returned `false`
**And** the notification is still pending in the hub, and the awaitable that
`Post` returned has not resolved
**When** `Dispose()` is called again
**Then** no handler runs, and the notification is still pending

**Given** a `NotificationVM` with a handler on `DismissCommand.CanExecuteChanged`
that reads `DismissCommand.CanExecute()`
**When** `Dispose()` is called
**Then** every read returned `false`

> Spec: `16-notifications.md §6.2`, ADR-0196.

### NOTIF-019 — `NotificationVM` remaining time and opacity stop at resolution or disposal — spec v3.30.0

**Given** a `NotificationVM` with `Lifespan = 10 s` over a posted notification,
under a `TestScheduler` or fake clock at virtual time 0
**When** `DismissCommand.Execute()` is called at 0 s and the clock advances by
10 s
**Then** `RemainingTime` is 10 s and `Opacity` is `1.0`
**Given** a second such `NotificationVM`
**When** it is disposed at 0 s and the clock advances by 10 s
**Then** `RemainingTime` is 10 s and `Opacity` is `1.0`
**Given** a third such `NotificationVM`
**When** the clock advances by 4 s, `DismissCommand.Execute()` is called, and
the clock advances by 6 s more
**Then** `RemainingTime` is 6 s and `Opacity` is approximately `0.6` (±0.01)

### NOTIF-020 — A `Pending` subscription made after hub dispose receives completion only — spec v3.30.0

**Given** a `NotificationHub` with one posted notification
**And** the hub has been disposed
**When** a new subscriber subscribes to `Pending`
**Then** the subscribe call does not raise
**And** the subscriber receives completion once
**And** it receives no value: neither the posted notification nor an empty list
**And** it receives no error

### NOTIF-021 — A timer or decay-tick failure is contained, and the decay keeps running — spec v3.30.0

**Given** a `NotificationVM` with `Lifespan = 10 s` over a posted notification,
under a `TestScheduler` or fake clock at virtual time 0, and a `Pending`
subscriber that fails when the list is empty
**When** the clock advances by 10 s
**Then** the advance does not raise into the caller
**And** `IsResolved` is true, the awaitable returned by `Post` has completed,
and the `IsResolved` change is raised
**Given** a `NotificationVM` with `Lifespan = 10 s` and tick interval 1 s, and a
`PropertyChanged` handler that fails on its first `RemainingTime` change
**When** the clock advances by 1 s, then by 1 s more
**Then** neither advance raises into the caller
**And** the second tick raises `RemainingTime`, and `IsResolved` stays false
**Given** a `NotificationVM` over a hub whose resolve fails
**When** auto-dismiss runs
**Then** the `IsResolved` change is raised, and the failure does not reach the
scheduler

An override of the expiry hook is not contained: a failure that it raises reaches
the scheduler, as chapter 16 §6 states.

A flavor whose subscribers cannot throw (Swift, chapter 03 §3.6) asserts the
same timeline with no failing subscriber or handler.

> Exemptions: Swift structural.

### NOTIF-022 — A failing `Pending` subscriber drops no snapshot

**Given** a hub with `n1` posted and `Pending` subscribers S0, S1 (resolves `n1` when
it sees `n2`), S2 (fails on its first armed delivery of `[n1, n2]`), and S3
**When** `n2` is posted
**Then** S0 and S3 each receive `[n1, n2]` then `[n2]`
**And** the `n1` awaitable has completed
**And** a subscriber that subscribes afterwards receives `[n2]`

A flavor whose subscribers cannot fail (Swift) asserts that every subscriber
receives the same snapshots in the same order. Whether the post raises is the
call-fed route of §3.6 (C# and Python raise, TypeScript and Rust return normally).

> Spec: `03-messages.md` §3.6, `16-notifications.md` §2.3, ADR-0274.

> Exemptions: Swift structural.

### NOTIF-023 — A failing `Pending` subscriber takes the call-fed route of `Post`, `Resolve` and `Dispose` — spec v3.30.0

**Given** a `NotificationHub` with one posted notification and two `Pending`
subscribers, A then B, where A fails on every snapshot after its first
**When** `Resolve` is called for the notification
**Then** B receives the empty list
**And** C# and Python raise A's failure from `Resolve`, while TypeScript and
Rust return normally
**And** the awaitable returned by `Post` has completed with the reaction
**Given** a `ConfirmationVM` over that hub
**When** its approve command runs
**Then** the `IsResolved` change is raised, whether or not the call raises
**Given** a `Pending` subscriber whose completion fails
**When** the hub is disposed
**Then** every open awaitable has completed with `Pending`, and C# and Python
raise the failure from `Dispose`

A flavor whose subscribers cannot throw (Swift, chapter 03 §3.6) asserts the
same timeline with no failing subscriber.

> Spec: `03-messages.md` §3.6, `16-notifications.md` §2.3, ADR-0278.

> Exemptions: Swift structural.

### NOTIF-024 — A cross-thread notification-hub wait joins the wait-for graph — spec v3.30.0

**Given** a `NotificationHub` with `n1` and `n2` posted, a `MessageHub` M, and a
`Pending` subscriber that sends on M on thread A when the snapshot is `[n2]`
**When** thread B holds a batch on M and resolves `n2` while thread A resolves `n1`
**Then** both threads finish within a bound, and `Pending` delivers `[n2]` and
then `[]` in order
**And** a cross-thread `Post` that closes no cycle returns only after its snapshot
is delivered

TypeScript is single-threaded: it asserts that a `Post` from inside a `Pending`
subscriber returns before its snapshot is delivered, and that the snapshot follows
the current one.

> Spec: `03-messages.md` §4.1, `16-notifications.md` §2, ADR-0280.

> Exemptions: TypeScript single-thread.

### NOTIF-025 — A `NotificationVM` decay tick raises `RemainingTime`, then `Opacity` — spec v3.30.0

**Given** a `NotificationVM` with `Lifespan = 10 s` and tick interval 1 s over a
posted notification, under a `TestScheduler` or fake clock at virtual time 0,
and a subscriber to its change stream
**When** the clock advances by 1 s
**Then** the subscriber received the `RemainingTime` name, then the `Opacity`
name, and nothing else
**Given** the same VM built with no tick interval
**When** the clock advances by 1 s
**Then** the subscriber received nothing

> Spec: `16-notifications.md` §6, ADR-0316.

### NOTIF-026 — A no-expiry `NotificationVM` never auto-dismisses and keeps full opacity — spec v3.30.0

**Given** a posted notification and a `NotificationVM` built with the no-expiry
factory over a virtual-time scheduler at time 0
**When** the clock advances by 120 s
**Then** the notification is still pending, `IsResolved` is false,
`RemainingTime` equals `Lifespan` (60 s) and `Opacity` is 1.0
**When** `DismissCommand` executes
**Then** the hub resolves the notification with `Approve`, `IsResolved` is true,
and `RemainingTime` and `Opacity` are still 60 s and 1.0

> Spec: `16-notifications.md` §6, ADR-0320.

### NOTIF-027 — A post from synchronous code needs no event loop or async runtime — spec v3.30.0

**Given** a `NotificationHub` with a `Pending` subscriber, and a calling thread
with no running event loop or async runtime
**When** a synchronous function posts a `Notification` `n`
**Then** the call returns without raising
**And** the latest `Pending` value contains `n`
**And** a post of `n` to `NullNotificationHub` from the same function returns
without raising

Swift posts with `postWithoutWaiting(_:)`.

> Spec: `16-notifications.md` §2.1 and §3, ADR-0406.

### NOTIF-028 — A duplicate `Post` of a pending notification joins the first waiter — spec v3.30.0

**Given** a `NotificationHub` with a `Pending` subscriber and a notification `n`
**When** `n` is posted twice before any `Resolve`
**Then** the pending list holds `n` once, and the second post emits no `Pending`
value
**When** `n` is resolved with `Reject`
**Then** both awaitables complete with `Reject`

> Spec: `16-notifications.md` §2.1, ADR-0499.

______________________________________________________________________

## 20. CompositeVM additions and SearchableState (`COMP-NNN`, `SRCH-NNN`)

This section holds the `COMP` IDs added after §8 and the `SRCH` IDs. Their
subjects are search and filtering, modeled CRUD commands, builder hooks,
filtered views, ownership transfer, and hub publication. Others are construct
walks, selection during membership changes, and `SearchableState` source
changes and failures. Chapter 06 §11 maps each ID to its rule.

### COMP-014 — SearchableState defaults to empty search term

**Given** a `SearchableState` over a list of items
**When** `SearchTerm` is read after construction
**Then** the value is `""`
**And** `Filtered` initially emits every item (predicate matches everything)

### COMP-015 — Setting SearchTerm triggers a debounced recompute

**Given** a `SearchableState` over `["apple", "banana", "cherry"]` with predicate
"case-insensitive substring match" and debounce 0 (no delay, for the test)
**And** a subscriber to `Filtered`
**When** `SearchTerm = "an"` is set
**Then** the subscriber observes a snapshot `["banana"]`

### COMP-016 — search() forces immediate recompute, bypassing debounce

**Given** a `SearchableState` over `["one", "two"]` with predicate "exact match"
and a large debounce (1 second)
**And** a subscriber to `Filtered`
**When** `SearchTerm = "two"` is set, then `search()` is called immediately
**Then** the subscriber observes a snapshot `["two"]` before the debounce window
elapses

### COMP-017 — Predicate is user-supplied

**Given** a `SearchableState` constructed with predicate
`(item, term) => item.length > term.length` over `["a", "bb", "ccc"]`
**When** `SearchTerm = "bb"` is set and `search()` is called
**Then** `Filtered` emits `["ccc"]`

### COMP-018 — Filtered recomputes when Items source changes

**Given** a `SearchableState` over an initial list `["one"]` with predicate
"any match" and a search term of `"x"`
**And** a subscriber to `Filtered`
**And** no optional source-change signal was supplied
**When** the items source is updated to `["one", "two"]` and `search()` is
called explicitly
**Then** the subscriber observes a snapshot containing two items

### COMP-019 — CreateNewCommand invokes create-new action

**Given** a `ModeledCrudCommands` built with a recording `create_new` action
**When** `CreateNewCommand.Execute()` is called
**Then** the recorder has exactly one invocation

### COMP-020 — UpdateCurrentCommand invokes update with current VM

**Given** a `ModeledCrudCommands` with `current` returning `vm1` and a
recording `update_current(vm)` action
**When** `UpdateCurrentCommand.Execute()` is called
**Then** the recorder records `vm1` once

### COMP-021 — UpdateCurrentCommand.CanExecute false when current is null

**Given** a `ModeledCrudCommands` with `current` returning `null`
**When** `UpdateCurrentCommand.CanExecute()` is called
**Then** the result is `false`

### COMP-022 — DeleteCurrentCommand invokes delete with current VM

**Given** a `ModeledCrudCommands` with `current = vm1` and a recording
`delete_current(vm)` action
**When** `DeleteCurrentCommand.Execute()` is called
**Then** the recorder records `vm1` once

### COMP-023 — DeleteCurrentCommand.CanExecute false when current is null

**Given** a `ModeledCrudCommands` with `current` returning `null`
**When** `DeleteCurrentCommand.CanExecute()` is called
**Then** the result is `false`

### COMP-024 — DeleteCurrentCommand confirm gate

**Given** a `ModeledCrudCommands` with `current = vm1`, a recording
`delete_current` action, and a confirm delegate that resolves `false`
**When** `DeleteCurrentCommand.Execute()` is awaited
**Then** the recorder is empty
**And** when the confirm delegate resolves `true`, the recorder records `vm1`

### COMP-025 — `Current(selector)` builder hook drives selection during every construct

**Given** a `CompositeVM<VM>` built with three children `a`, `b`, `c` and
`.Current(xs => xs.Skip(1).First())` (idiomatic per flavor) in `Destructed` state
**When** `composite.construct()` is called
**Then** after `construct()` returns, `composite.Current == b`
**And** the selector ran exactly once, after every child reached `Constructed` and
before the composite reached `Constructed`
**And** after `selectComponent(c)`, `destruct()` (which sets `Current` to `null`)
and `construct()`, the selector has run twice and `composite.Current == b`
**And** after `reconstruct()` of the constructed composite, the selector has run
three times and `composite.Current == b`
**And** when the same composite is instead built with `.Current(_ => null)`,
after `construct()` returns `composite.Current` is `null` and no
`PropertyChangedMessage("Current")` is published

### COMP-026 — `OnCurrentChanged(callback)` fires synchronously after each `Current` change

**Given** a `CompositeVM<VM>` built with three children `a`, `b`, `c` and
`.OnCurrentChanged(vm => observed.Add(vm))` where `observed` is an empty list
**And** the composite is in `Constructed` state with `Current == null`
**When** `composite.select_component(b)` then `composite.deselect_component(b)` are called
**Then** `observed` equals `[b, null]` (exactly two invocations)
**And** each invocation is observed after the corresponding
`PropertyChangedMessage("Current")` is published on the hub
**And** when the composite is instead built with both
`.Current(xs => xs.First())` and `.OnCurrentChanged(vm => observed.Add(vm))`,
after `construct()` returns `observed` equals `[a]` (exactly one invocation
from the initial-selector assignment)
**And** if the callback disposes the same composite, selection and synchronous
publication return without deadlock, the callback observes the selected child
still `Constructed`, and deferred disposal completes after the callback returns
**And** opposing callbacks that synchronously select children in two composites
complete without deadlock
**And** a collection-change callback that initiates a current change while a
current callback initiates collection work completes without deadlock because
consumer callbacks do not retain the shared cross-composite coordinator
**And** if one child's current-flag notification is blocked while another thread
selects a different child, the later assignment completes and exactly the final
current child has its current flag set

The last two clauses do not apply to TypeScript, which has one thread (`11-threading.md`).

> Exemptions: TypeScript single-thread.

### COMP-027 — Adding a child sets its `Parent`; removing clears it

**Given** a `Constructed` `CompositeVM<VM>` `composite` and a separately-built,
`Constructed` child `c` that has not yet been added to any container
**Then** `c.can_select()` is `false` (a VM with no `Parent` is not selectable)
**When** `composite.Add(c)` is called
**Then** `c.can_select()` is `true` (the container set `c`'s `Parent` to itself on add,
and `c` is `Constructed` and not yet `Current`)
**And** `c.select()` makes `composite.Current` equal `c` and `c.IsCurrent` `true`
(the predicate and `select()` delegate through the newly-wired `Parent`)
**When** `c.deselect()` then `composite.Remove(c)` are called
**Then** `c.can_select()` is `false` again (removal cleared `c`'s `Parent` to `null`)
**And** a subsequent `c.select()` is a no-op — `composite.Current` stays `null` —
because `c` no longer has a `Parent` to delegate to

### COMP-028 — FilteredCompositeVM visible projection

**Given** a source `CompositeVM<VM>` and a predicate
**When** a `FilteredCompositeVM<VM>` is created over the source
**Then** `Visible` contains only source children accepted by the predicate
**And** source order is preserved

### COMP-029 — FilteredCompositeVM visible count

**Given** a filtered composite view
**When** `VisibleCount` is queried
**Then** it equals the current visible projection length

### COMP-030 — FilteredCompositeVM current maps to visible domain

**Given** a filtered composite view with at least one visible item
**When** `Current` is set to a visible item
**Then** `Current` returns that same source child

### COMP-031 — predicate change recomputes projection

**Given** a filtered composite view
**When** its predicate is replaced
**Then** the visible projection is recomputed immediately

### COMP-032 — source mutation reconciles projection

**Given** a filtered composite view subscribed to its source composite
**When** the source composite is mutated
**Then** the visible projection is recomputed

### COMP-033 — filtered cursor policies

**Given** a filtered composite view with a visible current item
**When** a recompute keeps that item visible
**Then** `Current` is unchanged under every cursor policy
**When** a recompute filters that item out
**Then** under snap-to-first `Current` moves to the first visible item
**And** under clear and under preserve-if-visible (a deprecated alias of clear)
`Current` becomes null
**When** a snap-to-first view's `Current` is set to null and a recompute follows
**Then** `Current` is the first visible item

> Spec: `06-composite-vm.md` §9, ADR-0443.

### COMP-034 — visible navigation

**Given** a filtered composite view with multiple visible items
**When** next and previous visible navigation methods are invoked
**Then** `Current` moves within the visible projection and clamps at bounds

### COMP-035 — filtered view disposal

**Given** a filtered composite view
**When** it is disposed
**Then** later source mutations no longer update that view

### COMP-036 — scored filter orders by score with stable ties

**Given** a scored filtered composite view
**When** scores are computed
**Then** items with null/absent scores are excluded
**And** remaining items are ordered by descending score
**And** equal scores preserve source order

### COMP-037 — scored filter can recompute ordering

**Given** a scored filtered composite view whose scorer reads external score state
**When** that score state changes and `RefreshScores()` is called
**Then** the visible projection is reordered from the latest scores

### COMP-038 — Adding to a new parent transfers exclusive ownership

**Given** two mutable containers `old` and `new`, covering both `CompositeVM`
and `GroupVM` as source and destination
**And** the same child identity `c` occurs once in `old` and is `Constructed`
**When** `new.Add(c)` is called
**Then** `old` no longer contains `c` and `new` contains it exactly once
**And** `c.Parent` denotes only `new`, including parent-derived selection behavior
**And** `c.Status` remains `Constructed`
**And** a later removal attempt against `old` cannot clear `c`'s new parent

### COMP-039 — Duplicate and cycle rejection is mutation-free

**Given** a mutable composite or group `parent` containing child `c`
**When** `parent.Add(c)` is attempted again
**Then** the flavor-standard ownership error is returned or raised
**And** membership, parent link, selection state, lifecycle state, and
collection notifications are unchanged
**And** attaching a container to itself or beneath one of its descendants is
rejected with the same mutation-free guarantee

### COMP-040 — Failed ownership transfer isolates and restores container state

**Given** child `c` at index `i` in `old`, with `old.Current == c` when `old` is
a composite
**And** destination `new` is configured to auto-construct added children
**And** `c` is `Destructed` and its construct hook fails
**When** `new.Add(c)` is attempted
**Then** the original construction error is returned or raised
**And** `c` is restored at index `i` in `old` with the original `Parent`,
`Current`, `IsCurrent`, and `Destructed` state
**And** `new` has its exact pre-call membership and selection state
**And** lazy or bulk population remains retryable after the failing child is fixed
**And** when construction succeeds but its hook disposes `new`, add, insert,
replacement, and factory or bulk population reject admission and restore the
exact pre-call state
**And** re-entrant structural mutation of either protected container is rejected
before mutation
**And** an old-parent disposal request made from the transfer hook is deferred
until commit or rollback reaches stable membership
**And** on success that old-parent disposal excludes `c` after committed removal
**And** on failure rollback restores `c` before old-parent disposal includes it
in the terminal child cascade
**And** replacement rollback restores the displaced member before a deferred
destination disposal takes its terminal membership snapshot
**And** a deferred disposal failure after a successful transfer is surfaced only
after committed `old:Remove(c)` and `new:Add(c)` notifications
**And** a committed lazy or bulk population remains materialized and is not
evaluated again merely because deferred disposal then fails
**And** when attachment has already failed, that earlier failure is retained
after deferred disposal completes even if disposal also fails
**And** a concurrent old-parent disposal request waits for the same stable
membership boundary
**And** if required lifecycle compensation itself raises, the rollback failure
is surfaced rather than swallowed; exact lifecycle restoration is then not claimed
**And** the reported failure gives access to the original failure and to the
first compensation failure, in the shape that `06-composite-vm.md §4.2` gives
for the flavor (ADR-0218)

### COMP-041 — Transfer notifications commit removal before addition

**Given** collection-change recorders on `old` and `new`
**And** child `c` belongs to `old`
**When** `new.Add(c)` succeeds
**Then** the global observation order is `old:Remove(c)` followed by `new:Add(c)`
**And** each callback observes committed membership and the new parent link
**And** when destination attachment or construction fails, neither recorder
observes a membership event

### COMP-042 — Composite collection changes publish on the hub

**Given** a composite `p` named `people` with hub `H`, a recorder of
`CollectionChangedMessage`
on `H`, and a local collection-change recorder on `p`
**When** `p` adds, inserts, removes, removes by index, replaces, moves, and
clears children, one effective mutation at a time
**Then** each local event is followed by exactly one `CollectionChangedMessage`
on `H` whose sender is `p`
**And** each message's sender name equals `p`'s `Name` (ADR-0194)
**And** each message carries the local event's action, positions, and (in typed
flavors) items; a replacement is a `Remove`, then an `Add` (chapter 06 §4)
**And** the local event is delivered before its hub message, and both observe
the committed membership
**And** `Clear()` on an empty composite raises no local event and publishes nothing

> Exemptions: Rust not-applicable.

### COMP-043 — Composite batches publish one hub Reset

**Given** a composite `p` with hub `H` and a recorder on `H`
**When** a batch performs several mutations, including a nested batch
**Then** no `CollectionChangedMessage` from `p` reaches `H` while any batch
scope is active
**And** exactly one `Reset` message from `p` follows the local `Reset` when the
outermost scope completes
**And** a batch that performs no mutation, a same-index move, or only `Clear()` of an
empty composite, publishes nothing

### COMP-044 — Transfers publish removal before addition; failures publish nothing

**Given** composites `old` and `new` sharing hub `H`, and child `c` in `old`
**When** `new.Add(c)` succeeds
**Then** `H` receives `old`'s `Remove(c)` message before `new`'s `Add(c)` message
**And** a rejected duplicate add, a cycle, an invalid index, a transfer that
rolls back after a failing attachment hook, and a same-index move each publish
no `CollectionChangedMessage`

### COMP-045 — Hub transactions, disposal, and forwarding

**Given** a composite `p` whose hub supports transactions
**When** `p` is mutated inside a hub transaction
**Then** its messages are delivered in mutation order when the outermost
transaction completes, and none is delivered inside it
**And** after `p` is disposed, no further `CollectionChangedMessage` from `p`
reaches the hub
**And** mutating through a forwarding composite wrapper publishes each change
once, sent by the wrapped composite

### COMP-046 — Reverse destruct order tears down children last first

**Given** a `CompositeVM<VM>` `p` built with `DestructOrder(ChildOrder.Reverse)`
and children `a`, `b`, `c` in that order
**When** `p` is constructed, destructed, constructed again, reconstructed and
disposed
**Then** destruct, including the destruct phase of `reconstruct()`, settles
`c`, `b`, `a` in that order
**And** dispose disposes `c`, `b`, `a` in that order, before `p` publishes
`Disposed`
**And** construct, including the construct phase of `reconstruct()`, settles
the children in the same order as a composite built without the option
**And** the modeled composite builder and the options form give the same order

### COMP-047 — The construct walk counts members only

**Given** a `CompositeVM<VM>` `p` built with `AutoConstructOnAdd(true)`, a
member `a` whose construction completes in the background, and children whose
construct hook fails
**When** each of these runs in its own `construct()` of `p`, and the removed
child's hook fails after the removal:

- a snapshot child `s` is removed before the walk reaches it;
- the snapshot child `a` is removed while the walk waits on it;
- a late child `l`, added and started while `p` is `Constructing`, is removed
  while the walk waits on it;
- a late child `l` is removed before the walk reaches it

**Then** each `construct()` of `p` succeeds and `p` reaches `Constructed`
**And** `s` stays `Destructed`, because the walk never starts it
**And** each removed child that was started settles at `Destructed` after its
own rollback, and is not in `p`
**And** a late child whose own add fails during its construction makes that
add fail and be undone, and `p` still reaches `Constructed`

### COMP-048 — A membership change fails at once during another thread's transaction

**Given** a `CompositeVM<VM>` `p` whose membership transaction is open on
another thread, held inside an attachment or construct hook of an add
(TypeScript: on the call chain of that add)
**When** an add, an insert, an index replacement, a population and a transfer
out of `p` are attempted, and `remove`, `removeAt` and `clear` are called on
`p`
**Then** each call returns or raises at once, without waiting for the open
transaction, with the flavor's "membership transaction in progress" error
(Swift `remove(_:)` returns `false`; Swift `removeAt(_:)` and `clear()` return
with no change)
**And** the membership, the parent links, `Current` and the collection-change
stream of `p`, and of the destination of the transfer, are unchanged by the
refused calls
**And** after the open transaction ends, the same calls succeed

> Exemptions: TypeScript single-thread.

### COMP-049 — A disposal requested during a change suppresses its hub message

**Given** composites `old` and `new` sharing hub `H`, a recorder of
`CollectionChangedMessage` on `H`, and child `x` that is current in `old`
**And** `old`'s `OnCurrentChanged` callback disposes `old` when it receives
null
**When** `new.Add(x)` succeeds
**Then** `H` receives only `new`'s `Add(x)`, and `old` is `Disposed` after the
call
**And** `old`'s local `Remove(x)` event is still delivered

**Given** a composite `p` whose local collection-change subscriber disposes `p`
**When** `p.Add(c)` commits
**Then** the local `Add(c)` event is delivered, `H` receives no message from
`p`, and `p` is `Disposed` after the call

**Given** a composite `p` with two children whose local subscriber disposes `p`
**When** `p.Move(0, 1)` commits
**Then** the local `Move` event is delivered, `H` receives no message from `p`,
and `p` is `Disposed` after the call

**And** a `GroupVM` gives the same results for the `Add` and `Move` cases

In Rust, the local subscriber is `ObservableMembershipSource::subscribe_membership`.

> Spec: `01-concepts.md §1.4`, `06-composite-vm.md §4/§4.2/§4.3`,
> `07-group-vm.md §1`, ADR-0190.

### COMP-050 — Disposing the current child clears `Current`

**Given** a `CompositeVM<VM>` `p` in `Constructed` with children `a` and `b`
and `Current = a`
**And** an `OnCurrentChanged` recorder and a hub subscriber that records each
`PropertyChangedMessage` from `p` and from `a`
**When** `a.dispose()` is called
**Then** when it returns, `p.Current` is null and `a.IsCurrent` is false
**And** `p` published `PropertyChangedMessage("Current")` once, and
`OnCurrentChanged` received null once
**And** `a` published no `PropertyChangedMessage("IsCurrent")` after its
`Disposed` message
**And** `can_select_component(a)` is false, and `p.Current = a` raises the
non-member error (Swift `setCurrent(_:)` throws `CompositeMembershipError`;
Rust returns `VmxError::NonChild`) and leaves `Current` null
**And** with `Current = b`, `p.dispose()` disposes `b` and publishes no
`PropertyChangedMessage("Current")` from `p`

> Normatively defined in `06-composite-vm.md §3` and §4.3 rules 2 and 9. See
> ADR-0189.

### COMP-051 — A selection while the composite is `Destructing` changes nothing

**Given** a `CompositeVM<VM>` `p` in `Constructed` on an inline dispatcher,
with children `a`, `b` and `c` in that order and `Current = a`
**And** an `OnCurrentChanged` callback that, when it receives null while `p`
is `Destructing`, sets `Current = b` and calls `p.select_component(b)` and
`b.select()`, and records any error
**And** a destruct hook on `b` that sets `Current = c`, calls `c.select()`,
records `p.can_select_component(c)`, sets `Current = a` (already
`Destructed`), and then sets `Current = null`, recording any error
**When** `p.destruct()` is called
**Then** it raises nothing, and no error is recorded
**And** when it returns, `p` and every child are `Destructed`, and `Current`
is null
**And** the recorded `can_select_component(c)` is false
**And** `p` published `PropertyChangedMessage("Current")` once, and
`OnCurrentChanged` received null once
**And** after `p.construct()` and `Current = a`, `p.reconstruct()` gives the
same result for its destruct phase, and `p` ends in `Constructed` with
`Current` null
**And** Swift runs the setter cases through `setCurrent(_:)` and the `current`
property setter; neither traps or throws

> Normatively defined in `06-composite-vm.md §4.3` rule 8 and §5. See
> ADR-0188.

### COMP-052 — A refused child `select()` or `deselect()` changes nothing

**Given** a `CompositeVM<VM>` `p` built with `AutoConstructOnAdd(true)`, in
`Constructed`, with members `a` and `c` (`Constructed`) and `b`
(`Destructed`), and `Current = null`
**And** a hub subscriber that records each `PropertyChangedMessage("Current")`
from `p`
**When** `b.select()` is called
**And** `a.deselect()` is called while `a` is not `Current`
**And** `p.Add(d)` is called, and `d`'s construct hook calls `a.select()`
inside the caller's own uncommitted membership transaction of `p`
**And** `Current = c` is set, and the `OnCurrentChanged(c)` callback calls
`p.dispose()`, which is deferred, and then `a.select()`
**Then** no call raises
**And** each refused call changes nothing: `Current` is null after the first
three calls and `c` after the callback returns, and `p` publishes
`PropertyChangedMessage("Current")` only for `Current = c`
**And** the deferred disposal then disposes `p`

> Normatively defined in `05-component-vm.md §6` and `06-composite-vm.md §3.1`.
> See ADR-0188.

### COMP-053 — The `Current(selector)` input is the live membership

**Given** a `CompositeVM<VM>` `p` built with `AutoConstructOnAdd(true)` and a
`Current(selector)` hook, with one member `a` whose construction completes in
the background
**And** the selector records its input and returns child `l` when `l` is in
that input
**When** `p.construct()` is called, and `l` is added while `p` is
`Constructing` and the walk waits on `a`
**And** the background work then runs
**Then** `p` reaches `Constructed`
**And** the selector ran once, and its input contained `a` and `l`
**And** `p.Current == l`, and `l.IsCurrent` is true

> Normatively defined in `06-composite-vm.md §3.2`. See ADR-0218.

### COMP-054 — A failed add returns a background child to `Destructed`

**Given** a `CompositeVM<VM>` `p` built with `AutoConstructOnAdd(true)`, and a
queued background scheduler that has not run yet
**And** a `Destructed` child `c` whose construction completes in the
background, and a subscriber that calls `p.dispose()` when `c` publishes
`Constructing`
**When** `p.Add(c)` is called while `p` is `Constructed`, and again on a fresh
`p` and `c` while `p` is `Constructing`
**Then** each add fails with the flavor's disposal error, and `c` has no parent
**And** after the background and foreground work drains, `c` is `Destructed`,
with no parent
**And** the same holds for `Insert` and for a replacement at an index
**And** a synchronous child in the same steps makes the add fail, and the
child ends `Destructed` with no parent

> Normatively defined in `06-composite-vm.md §4.2`. See ADR-0218.

### COMP-055 — A nested structural call during publication is refused, and a batch Reset waits

Per spec/06-composite-vm.md §4.1 and §4.2, and ADR-0264 and ADR-0266.

**Given** a `CompositeVM<VM>` `p` with constructed children `X`, `Y` and `W`, in that order
**And** a subscriber to `p.CollectionChanged` that, on the first event of `p.Move(0, 2)`,
calls `p.Remove(W)` and records the error
**When** `p.Move(0, 2)` is called
**Then** the nested `Remove` fails with the flavor's "membership transaction in progress"
error, and `p` is unchanged
**And** the hub receives one `Move` message, and a mirror that applies the hub messages in
arrival order ends equal to `p`
**Given** a batch scope on `p` with one `Move`, and a subscriber to the batch's `Reset`
that calls `p.Remove(W)` and records the error
**When** the batch is disposed while no membership transaction is open
**Then** the `Reset` and its hub message are published under the transaction, and the nested
`Remove` fails with the re-entrant error
**Given** the same batch scope, and an added child `V` whose auto-construct hook disposes the batch
**When** `p.Add(V)` is called
**Then** the batch's `Reset` and its hub message wait until the add's transaction ends, and are
published after the add's own `CollectionChanged` and hub message

### COMP-056 — A confirmed Update or Delete runs only on the confirmed item

**Given** a `ModeledCrudCommands` whose `current` returns `A`, with a confirm
delegate for Update or for Delete that records `current()` and waits on a gate
**When** the awaited action starts, the selection changes to `B`, and the gate
resolves `true`
**Then** the delegate recorded `A`, and the action did not run
**And** with an unchanged selection, an approved Delete runs on `A` (`COMP-024`)

TypeScript reports a failing confirm delegate through rxjs; the confirmed item is
still the one named when the prompt opened.

> Spec: `06-composite-vm.md` §7, ADR-0283.

### COMP-057 — A disposed composite or group refuses membership changes

**Given** a `CompositeVM<VM>` with children `a` and `b`, `a` current, and a `GroupVM<VM>` with children `x` and `y`, both disposed, and a hub recorder
**When** `Add(c)`, `Remove(a)`, `Clear()` and `Move(0, 1)` are called on the composite, and the same calls on the group
**Then** each call refuses on the flavor's channel of chapter 06 §4.4
**And** the composite holds `[a, b]` and the group holds `[x, y]`, in that order, and `c` has no parent
**And** the recorder holds no message after the disposals

> Normatively defined in `06-composite-vm.md` §4.4 and `07-group-vm.md` §1.2. See ADR-0285.

### COMP-058 — A refused `CompositeVMOf` projection disposes its unowned candidates

**Given** a `CompositeVMOf` whose projector maps the models `fresh`, `borrowed`, `fresh` to a fresh child `f` and a child `b` that a constructed composite `owner` owns
**When** `construct()` is called
**Then** the duplicate-identity refusal propagates
**And** `f` is `Disposed`
**And** `b` keeps its `Constructed` status and its parent, and `owner` still holds it
**And** the modeled composite has no children
**And** given a `CompositeVMOf` that projects two parentless children whose second construct hook fails
**When** `construct()` is called
**Then** the hook failure propagates, both children are `Destructed`, and the composite has no children
**And** after the hook is fixed, a second `construct()` attaches and constructs both children

> Normatively defined in `06-composite-vm.md §6`. See ADR-0224 and ADR-0286.

### COMP-059 — A comparer orders `Visible` with stable ties

**Given** a `FilteredCompositeVM` over the source `[b1, a, b2, c]`, with no comparer, a predicate that matches every item, and `Current` set to `a`, where `b1` and `b2` both have the name `"b"`
**When** a comparer that orders by name is set
**Then** `Visible` is `[a, b1, b2, c]`, the setter fires one `Changed`, and `Current` is still `a`
**When** the comparer is cleared
**Then** `Visible` is `[b1, a, b2, c]`
**And** after `Dispose()`, setting a comparer fires nothing
**And** in C#, Python, TypeScript and Rust, when a comparer that throws (Rust: panics) is set, the error propagates and `Visible` is unchanged

> Spec: `06-composite-vm.md` §9, ADR-0306, ADR-0477.

> Exemptions: Swift structural.

### COMP-060 — A comparer breaks score ties on a scored view

**Given** a `ScoredFilteredCompositeVM` over the source `p(1, "d")`, `q(2, "c")`, `r(2, "a")` and `s(1, "b")`, each given as (score, name), with no comparer
**Then** `Visible` is `[q, r, p, s]`
**When** a comparer that orders by name is set
**Then** `Visible` is `[r, q, s, p]`

> Spec: `06-composite-vm.md` §9, ADR-0306.

### COMP-061 — `Refresh()` reruns the predicate without a source change

**Given** a `FilteredCompositeVM` with the `SnapToFirst` cursor policy over the source `[a, b, c]`, whose predicate accepts an item unless its name is in a `hidden` set that the test owns, with `hidden` empty, `Current` on `a`, and a `Changed` recorder
**When** `"a"` is added to `hidden`, with no source change
**Then** `Visible` is still `[a, b, c]`, and the recorder holds no `Changed`
**When** `Refresh()` is called
**Then** `Visible` is `[b, c]`, `Current` is `b` (the first visible item, by `SnapToFirst`), and `Changed` fired once
**And** after `Dispose()`, with `"b"` added to `hidden`, `Refresh()` leaves `Visible` as `[b, c]` and fires nothing

> Spec: `06-composite-vm.md` §9, ADR-0307.

### COMP-062 — A visible move with no current item starts at the first item

**Given** a `Clear` `FilteredCompositeVM` with three visible items `a`, `b` and `c` and no current item
**When** `MoveToNextVisible()` is called
**Then** `Current` is `a`
**And** on a fresh view with the same items, `MoveToPreviousVisible()` also makes `a` current
**And** on a view whose projection is empty, each of the four moves leaves `Current` null

> Spec: `06-composite-vm.md` §9, ADR-0333.

### COMP-063 — First and last visible moves

**Given** a `FilteredCompositeVM` with visible items `a`, `b` and `c`, and each of them in turn as the current item
**When** `MoveToFirstVisible()` is called
**Then** `Current` is `a`, from any current item
**When** `MoveToLastVisible()` is called
**Then** `Current` is `c`, from any current item
**And** on a view whose comparer orders `Visible` differently from the source,
first and last select the first and last items of `Visible`

> Spec: `06-composite-vm.md` §9, ADR-0333.

### COMP-064 — Wrap at the ends

**Given** a `FilteredCompositeVM` with visible items `a`, `b` and `c`, `Wrap` false, and `c` current
**When** `MoveToNextVisible()` is called
**Then** `Current` stays `c`
**When** `a` is current and `MoveToPreviousVisible()` is called
**Then** `Current` stays `a`
**When** `Wrap` is set to true
**Then** next on `c` selects `a`, and previous on `a` selects `c`
**And** on a view with the single visible item `a` as current and `Wrap` true, next and previous leave `Current` as `a`

> Spec: `06-composite-vm.md` §9, ADR-0333.

### COMP-065 — A move fires Changed once per effective change

**Given** a `FilteredCompositeVM` with visible items `a`, `b` and `c`, `Wrap` false, `a` current, and a counting `Changed` subscriber
**When** `MoveToNextVisible()` is called
**Then** `Current` is `b` and the subscriber has counted one `Changed`
**When** `MoveToLastVisible()` is called twice
**Then** `Current` is `c` and the subscriber has counted two `Changed` in total
**When** `MoveToNextVisible()` is called on `c` without `Wrap`
**Then** the subscriber counts no `Changed`
**When** `MoveToFirstVisible()` is called twice
**Then** `Current` is `a` and the subscriber has counted three `Changed` in total
**When** `Wrap` is set to true
**Then** the subscriber still counts three `Changed`

> Spec: `06-composite-vm.md` §9, ADR-0333.

### COMP-066 — A deferred batch Reset failure after a failed operation takes the stream-fed route

Per spec/06-composite-vm.md §4.1, spec/03-messages.md §3.6 rule 4, and ADR-0266 and ADR-0408.

**Given** a `CompositeVM<VM>` `p` built with `AutoConstructOnAdd(true)`, with constructed
children `X` and `Y`, and a batch scope on `p` with one `Move`
**And** a publication of `p`'s `Reset` that fails: a local `Reset` subscriber that raises in
C# and Python, a hub `Send` of the `Reset` message that throws in TypeScript, and a publish
cycle that makes the hub panic in Rust
**And** a child `V` whose construct hook disposes the batch and then fails
**When** `p.Add(V)` is called
**Then** the add fails with the construct hook's failure, and `V` is not a child of `p`
**And** the deferred `Reset` is delivered once
**And** the `Reset` failure takes the stream-fed route: C# discards it, Python logs one
`ERROR` record whose `vmx_channel` is `CompositeVM.collection_changed`, TypeScript reports it
through `config.onUnhandledError`, and Rust re-raises the panic after the transaction window
closes
**And** in Swift, where subscribers cannot fail, the failed add delivers the deferred `Reset`
once

> Exemptions: Swift structural.

### COMP-067 — Reconcile adds, updates in place, moves and removes by key, with one Reset

**Given** a constructed `CompositeVM<VM>` with `AutoConstructOnAdd(true)` and the children `a`, `b` and `c`,
and items whose key is the name of a child
**When** it is reconciled with the items `c`, `b`, `d`
**Then** the children are `c`, `b`, `d`, all `Constructed`, and `c` and `b` are the same instances as before
**And** `update` ran for `c` and then `b`, and `create` ran only for `d`
**And** the composite publishes one local `Reset` and then one hub `Reset`, after the last `update` or `create`
**And** `a` is `Disposed`
**When** another such composite is reconciled with `a`, `b`, `c`
**Then** `update` runs for each child, and the composite publishes nothing
**When** another such composite is reconciled with `a`, `c`, `b`
**Then** the children are the same instances in that order, none was destructed or disposed, and the composite
publishes one `Reset`
**When** another such composite is reconciled with no items, twice
**Then** the first call removes and disposes every child with one `Reset`, and the second publishes nothing

> Spec: `06-composite-vm.md` §4.5, ADR-0451.

### COMP-068 — Reconcile keeps Current and disposes removed children after the batch

**Given** the composite of `COMP-067` with `b` as `Current`, and one record of the messages of the composite and
of the destruct and dispose hooks of the children
**When** it is reconciled with `c`, `b`, `a`
**Then** `Current` is still `b`, and the composite published no `Current` message
**When** it is reconciled with `c`, `a`
**Then** `Current` is null
**And** the record is, in order: the `Current` message, the updates of `c` and `a`, the local `Reset`, the hub
`Reset`, the destruct of `b` and the dispose of `b`
**When** another such composite, whose child `a` is `Destructed` and whose child `b` fails in its destruct hook, is
reconciled with no items
**Then** `a` is disposed with no destruct, `b` and `c` are destructed and disposed, and the call raises the
failure of `b`
**When** another such composite is reconciled with `b`, `z`, and `create` returns the removed child `a`
**Then** the children are `b` and `a`, and `a` was neither destructed nor disposed

> Spec: `06-composite-vm.md` §4.5, ADR-0451.

### COMP-069 — Reconcile refuses duplicate keys and stops at a failure

**Given** the composite of `COMP-067`
**When** it is reconciled with two items of one key, or with a `childKey` that gives two children one key
**Then** the call raises the duplicate-key error, `create` and `update` do not run, and nothing changes
**When** it is reconciled with `b`, `x`, `y`, `c`, and `create` fails for `y`
**Then** the children are `b`, `x`, `c`, the composite publishes one `Reset`, `a` is disposed, and the call raises
the failure of `create`
**When** another such composite is reconciled with `a`, `b`, `x`, and the construct hook of the new child fails
**Then** the children are `a` and `b`, `c` is disposed, the new child is `Destructed` and not disposed, and the call
raises the failure of the insert
**When** `update` reconciles the same composite
**Then** that nested call raises the re-entrant error before it reads a key, and the outer call completes
**When** `update` adds a child to the composite
**Then** the outer call raises the changed-collection error
**When** a disposed composite is reconciled
**Then** the call raises the disposed error, and no callback runs

> Spec: `06-composite-vm.md` §4.5, ADR-0451.

### COMP-070 — An index replacement is a Remove, then an Add, at the same index

**Given** a composite `p` with children `[a, b]` and a group `g` with
children `[x, y]` on hub `H`, with recorders on each local stream and on `H`
**When** `a` at index 0 of `p` is replaced by `c`, and `x` at index 0 of `g`
is replaced by `z`
**Then** each container raises `Remove` of the old child at old index 0, then
`Add` of the new child at new index 0, in every flavor
**And** each local event is followed by its hub message sent by the
container, with the same action, positions, and (in typed flavors) items

> Spec: `06-composite-vm.md` §4, ADR-0496.

### COMP-071 — A composite calls its children factory once per committed population

**Given** a `CompositeVM<VM>` built with a `Children` factory, and a
`CompositeVM<M, VM>` built with `ChildrenModels` and
`ChildModelToChildViewModel`, each factory counting its calls
**When** each composite is constructed, destructed, constructed and
reconstructed
**Then** each factory was called once
**And** the children are the same instances as after the first construct

> Spec: `06-composite-vm.md` §1 and §6, ADR-0505.

### SRCH-001 — source signal refreshes an unchanged search term

**Given** a `SearchableState` over `["one"]` with an optional source-change
signal, an empty unchanged term, and a subscriber to the filtered output
**When** `"two"` is added to the supplier's collection and the source emits one
signal
**Then** exactly one new filtered notification is observed
**And** its latest projection is `["one", "two"]`

### SRCH-002 — remove, replace, reset, and reorder read the latest source

**Given** a signaled `SearchableState` over an ordered mutable source and a term
that matches every item
**When** the source is removed from, replaced in place, reset to a different
sequence, and reordered, with one signal after each committed mutation
**Then** each notification contains or exposes the exact latest ordered supplier
snapshot
**And** no removed or replaced value remains in a later projection

### SRCH-003 — source pulses are transparent to equality and upstream batching

**Given** a signaled `SearchableState` whose supplier result is value-equal to
its previous result
**When** the source emits two separate pulses
**Then** two filtered notifications are observed
**When** several committed mutations are represented by one upstream-coalesced
pulse
**Then** exactly one additional filtered notification is observed

### SRCH-004 — source refresh is independent of pending term work

**Given** a signaled `SearchableState` with a non-zero term debounce
**When** a new term is set and, before its debounce window elapses, the source is
mutated and emits a pulse
**Then** the source pulse immediately refreshes using the current new term
**And** the pending term delivery is neither canceled nor restarted and remains
eligible at its original deadline

### SRCH-005 — source completion or failure is isolated

**Given** a signaled `SearchableState` with an active filtered subscriber
**When** an error-capable source signal fails, or a non-failing signal completes
or is disposed
**Then** automatic source refresh stops without failing the filtered output
**When** the supplier changes and explicit `search()` is invoked
**Then** the latest projection remains available and a new filtered notification
is produced where the flavor exposes a pushed filtered output

> Exemptions: Swift structural; Rust structural.

### SRCH-006 — disposal cancels source observation exactly once

**Given** a signaled `SearchableState` and an observer of its filtered output
**When** the helper is disposed twice and the source later emits
**Then** the source subscription has been canceled exactly once
**And** no post-disposal filtered notification occurs
**And** the source signal and supplied items have not been disposed by the helper

### SRCH-007 — omitting the signal preserves explicit-refresh compatibility

**Given** a `SearchableState` constructed without a source-change signal
**When** its supplier's collection changes while the term is unchanged
**Then** no automatic filtered notification occurs
**When** `search()` is called
**Then** the latest supplier projection is returned or emitted
**And** the helper owns neither the supplier collection nor its items

### SRCH-008 — construction starts no term debounce

**Given** a `SearchableState` over `["one"]` with a non-zero term debounce, no
source-change signal, and a subscriber to the filtered output
**When** `"two"` is added to the supplier's collection and the clock passes
the first debounce window with no term change and no `search()` call
**Then** no filtered notification occurs after construction (a replaying
output delivers only its initial value on subscribe; ADR-0198)
**When** `search()` is called
**Then** one filtered notification occurs, and its projection is
`["one", "two"]`
**When** a new term is set
**Then** one filtered notification occurs after its debounce window

### SRCH-009 — a failing predicate or `Filtered` subscriber keeps the helper live

**Given** a `SearchableState` with no debounce over `["apple", "banana"]`
**And** a predicate that fails for the term `"boom"` and otherwise matches
items that contain the term
**And** two `Filtered` subscribers, A then B, where A fails on every delivery
**When** the search term is set to `"boom"`
**Then** the call returns normally, and `Filtered` emits nothing
**When** the search term is set to `"an"`
**Then** A and B each receive `["banana"]` once
**When** `search()` is called
**Then** A and B each receive `["banana"]` again
**And** Rust, which is pull-based, instead checks that `filtered()` panics
while the term is `"boom"` and returns `["banana"]` after the term is `"an"`
**And** Swift, whose predicate and subscribers cannot fail, asserts that
structure

> Spec: `06-composite-vm.md` §8.2, `03-messages.md` §3.6, ADR-0191.

> Exemptions: Swift structural; Rust variant.

### SRCH-010 — a failed post-subscribe reconcile releases the source signal

**Given** a `SearchableState` whose item supplier succeeds on its first read and
fails on its second read, and a source-change signal
**When** construction runs and its post-subscribe reconcile, the second read,
fails
**Then** the caller receives the original failure
**And** the signal has no subscriber from the helper
**When** the signal emits one value after the failed construction
**Then** the item supplier is not read

> Spec: `06-composite-vm.md` §8.2, ADR-0232. Rust, which pulls `filtered()`,
> checks that the panic reaches the caller and that a later source message
> does not read the supplier. Swift, whose reconcile cannot fail, checks that a
> released helper stops listening to the signal.

> Exemptions: Swift structural; Rust variant.

______________________________________________________________________

## 21. GroupVM additions (`GRP-NNN`)

This section holds the `GRP` IDs added after §9. `GRP-007` to `GRP-010` are
aliases of `COMP-014` to `COMP-017` (§2.1). `SearchableState<TItem>` cannot see
where its items come from, so group children add no rule (ADR-0014 §4, ADR-0064
§2.3). The later IDs cover peer selection, hub publication, destruct order,
construct walks and membership changes. Chapter 07 §7 maps each ID to its rule.

### GRP-007 — SearchableState defaults to empty search term (group context)

> Alias of `COMP-014` (§2.1).

**Given** a `SearchableState` over a list of group children
**When** `SearchTerm` is read after construction
**Then** the value is `""`

### GRP-008 — Setting SearchTerm triggers debounced recompute (group context)

> Alias of `COMP-015` (§2.1).

**Given** a `SearchableState` over `["x", "yx", "z"]` with predicate
"case-insensitive substring match" and debounce 0
**And** a subscriber to `Filtered`
**When** `SearchTerm = "x"` is set
**Then** the subscriber observes a snapshot `["x", "yx"]`

### GRP-009 — search() forces immediate recompute (group context)

> Alias of `COMP-016` (§2.1).

**Given** a `SearchableState` with a large debounce
**When** `SearchTerm` is set then `search()` is called immediately
**Then** the subscriber observes the filtered snapshot before the debounce
window elapses

### GRP-010 — Predicate is user-supplied (group context)

> Alias of `COMP-017` (§2.1).

**Given** a `SearchableState` with a custom predicate
**When** `SearchTerm` is set and `search()` is called
**Then** the filtered snapshot reflects the custom predicate's matches

### GRP-011 — Group children are not selectable peers

**Given** a constructed `GroupVM<VM>` containing `child`
**And** `child` has reached `Constructed`
**When** `child.can_select` / `child.CanSelect()` / `child.canSelect()` is queried
**Then** the result is `false`
**And** the inherited child select command's predicate is disabled
**And** calling `child.select()` / `child.Select()` does not make the child current

### GRP-012 — Group collection changes publish on the hub

**Given** a group `g` named `team` with hub `H` and a recorder of
`CollectionChangedMessage`
on `H`
**When** `g` adds, inserts, removes, replaces, moves, and clears children
**Then** each local event is followed by exactly one message on `H` whose sender
is `g`, carrying the local event's action and positions
**And** each message's sender name equals `g`'s `Name` (ADR-0194)
**And** the local event is delivered first
**And** a mutation that raises no local event, such as `Clear()` on an empty group, and
any mutation after `g` is disposed, publishes nothing

### GRP-013 — Group batches publish one hub Reset

**Given** a group `g` with hub `H`
**When** a batch, including a nested batch, performs several mutations
**Then** nothing from `g` reaches `H` inside the batch and exactly one `Reset`
message follows the local `Reset` on outermost completion
**And** an empty batch, or one whose only mutation is `Clear()` of an empty group,
publishes nothing

### GRP-014 — Reverse destruct order tears down children last first

**Given** a `GroupVM<VM>` `g` built with `DestructOrder(ChildOrder.Reverse)`
and children `a`, `b`, `c` in that order
**When** `g` is constructed, destructed, constructed again, reconstructed and
disposed
**Then** destruct, including the destruct phase of `reconstruct()`, settles
`c`, `b`, `a` in that order
**And** dispose disposes `c`, `b`, `a` in that order, before `g` publishes
`Disposed`
**And** construct, including the construct phase of `reconstruct()`, settles
the children in the same order as a group built without the option
**And** the options form gives the same order

### GRP-015 — The group construct walk counts members only

**Given** a `GroupVM<VM>` `g` built with `AutoConstructOnAdd(true)`, a member
`a` whose construction completes in the background, and children whose
construct hook fails
**When** the four removal cases of `COMP-047` run against `g`
**Then** each `construct()` of `g` succeeds and `g` reaches `Constructed`
**And** a snapshot child removed before the walk reaches it stays
`Destructed`
**And** each removed child that was started settles at `Destructed` after its
own rollback, and is not in `g`
**And** a late child whose own add fails makes that add fail and be undone,
and `g` still reaches `Constructed`

### GRP-016 — A group membership change fails at once during another thread's transaction

**Given** a `GroupVM<VM>` `g` whose membership transaction is open on another
thread, held inside an attachment or construct hook of an add (TypeScript: on
the call chain of that add)
**When** an add, an insert, an index replacement, a population and a transfer
out of `g` are attempted, and `remove`, `removeAt` and `clear` are called on
`g`
**Then** each call returns or raises at once, without waiting, with the errors
that `COMP-048` lists
**And** the membership, the parent links and the collection-change stream of
`g` are unchanged by the refused calls
**And** after the open transaction ends, the same calls succeed

> Exemptions: TypeScript single-thread.

### GRP-017 — A failed group add returns a background child to `Destructed`

**Given** a `GroupVM<VM>` `g` built with `AutoConstructOnAdd(true)`, and a
queued background scheduler that has not run yet
**When** the steps of `COMP-054` run against `g`
**Then** each add, insert and replacement fails, and the child has no parent
**And** after the background and foreground work drains, the child is
`Destructed`, with no parent

> Normatively defined in `07-group-vm.md §1.1`. See ADR-0218.

### GRP-018 — A nested structural call during publication is refused, and a batch Reset waits

Per spec/07-group-vm.md §1.1 and §5, and ADR-0264 and ADR-0266.

**Given** a `GroupVM<VM>` `g` with constructed children `X`, `Y` and `W`
**And** a subscriber to `g.CollectionChanged` that, on the first event of each of `g.Remove(X)`,
`g.RemoveAt(0)`, `g.Clear()` and `g.Move(0, 2)`, calls `g.Remove(W)` and records the error
**When** each of those four mutators is called, on a fresh `g` each time
**Then** each nested `Remove` fails with the flavor's "membership transaction in progress" error,
and `g` is unchanged by it
**And** the hub receives the outer change's message only, and a mirror that applies the hub
messages in arrival order ends equal to `g`
**Given** a batch scope on `g` with one `Move`, and a subscriber to the batch's `Reset`
that calls `g.Remove(W)` and records the error
**When** the batch is disposed while no membership transaction is open
**Then** the `Reset` and its hub message are published under the transaction, and the nested
`Remove` fails with the re-entrant error
**Given** the same batch scope, and an added child `V` whose auto-construct hook disposes the batch
**When** `g.Add(V)` is called
**Then** the batch's `Reset` and its hub message wait until the add's transaction ends, and are
published after the add's own `CollectionChanged` and hub message

### GRP-019 — A deferred batch Reset failure after a failed operation takes the stream-fed route

Per spec/07-group-vm.md §5, spec/03-messages.md §3.6 rule 4, and ADR-0266 and ADR-0408.

**Given** a `GroupVM<VM>` `g` built with `AutoConstructOnAdd(true)`, with constructed children
`X` and `Y`, and a batch scope on `g` with one `Move`
**And** the failing `Reset` publication of `COMP-066`, on `g`
**And** a child `V` whose construct hook disposes the batch and then fails
**When** `g.Add(V)` is called
**Then** the add fails with the construct hook's failure, and `V` is not a child of `g`
**And** the deferred `Reset` is delivered once
**And** the `Reset` failure takes the stream-fed route of `COMP-066`; the Python record's
`vmx_channel` is `GroupVM.collection_changed`
**And** in Swift, where subscribers cannot fail, the failed add delivers the deferred `Reset`
once

> Exemptions: Swift structural.

______________________________________________________________________

## 22. Expand / collapse (`EXP-NNN`) — spec v2.0 / v3.30

Each EXP-NNN test verifies the `ExpandableState` helper, its expansion
commands, and `walk_expanded` tree traversal from spec/05-component-vm.md and
spec/13-tree-utilities.md.

### EXP-001 — ExpandableState defaults to collapsed

**Given** a freshly built `ExpandableState`
**When** `IsExpanded` is read
**Then** the value is `false`
**And** `CanExpand()` returns `true`, `CanCollapse()` returns `false`

### EXP-002 — Expand flips state and emits IsExpandedChanged

**Given** an `ExpandableState` with `IsExpanded == false`
**And** a subscriber to `IsExpandedChanged`
**When** `Expand()` is called
**Then** `IsExpanded == true`
**And** the subscriber observes exactly one emission with value `true`
**And** subsequent `Expand()` calls are no-ops (`IsExpanded` stays `true`, no
additional emissions)

### EXP-003 — Collapse flips state back

**Given** an `ExpandableState` with `IsExpanded == true`
**And** a subscriber to `IsExpandedChanged`
**When** `Collapse()` is called
**Then** `IsExpanded == false`
**And** the subscriber observes exactly one emission with value `false`

### EXP-004 — ToggleExpansion alternates state

**Given** an `ExpandableState` with `IsExpanded == false`
**When** `ToggleExpansion()` is called twice
**Then** `IsExpanded == false`
**And** when called a third time, `IsExpanded == true`

### EXP-005 — walk_expanded skips descendants of collapsed nodes

**Given** a tree:

```
root: CompositeVM with IExpandable wrapper, expanded
  ├── a: ComponentVM (no IExpandable)
  └── b: CompositeVM with IExpandable wrapper, COLLAPSED
        ├── b1: ComponentVM
        └── b2: ComponentVM
```

**When** `list(walk_expanded(root))` is materialized
**Then** the sequence is `[root, a, b]` — b's children are NOT visited

### EXP-006 — Expansion command predicates track the can checks

**Given** a collapsed `ExpandableState`
**And** a subscriber to `CanExecuteChanged` on each of `ExpandCommand`,
`CollapseCommand`, and `ToggleExpansionCommand`
**Then** `ExpandCommand.CanExecute()` is `true`, `CollapseCommand.CanExecute()`
is `false`, and `ToggleExpansionCommand.CanExecute()` is `true`
**When** `Expand()` is called on the helper
**Then** each subscriber observes exactly one `CanExecuteChanged`
**And** each `CanExecute()` returns the matching `can*` result
**And** a second `Expand()` raises no further `CanExecuteChanged`
**And** a later `Collapse()` raises exactly one more on each command
**And** a second read of each command returns the same command

### EXP-007 — Executing an expansion command performs its verb

**Given** a collapsed `ExpandableState` and a subscriber to `IsExpandedChanged`
**When** `ExpandCommand.Execute()` is called twice
**Then** `IsExpanded == true` and the subscriber observes one `true`
**When** `CollapseCommand.Execute()` is called twice
**Then** `IsExpanded == false` and the subscriber observes one `false`
**When** `ToggleExpansionCommand.Execute()` is called twice
**Then** `IsExpanded` is `true` after the first call and `false` after the
second

### EXP-008 — Disposing the helper makes its expansion commands inert

**Given** a collapsed `ExpandableState` whose three commands were read
**And** a subscriber to `IsExpandedChanged`
**When** the helper's `dispose()` is called
**Then** each command's `CanExecute()` returns `false`
**And** each command's `Execute()` does nothing: `IsExpanded` stays `false`
and the subscriber observes no value
**And** on a second helper that is disposed before any command is read, each
command read after disposal is also inert (ADR-0068, ADR-0159)

### EXP-009 — A failing change subscriber does not stop the expansion command triggers

**Given** an `ExpandableState` with a subscriber to `IsExpandedChanged` that
fails on every value, a second subscriber attached after it, and its
`ExpandCommand` read after both
**When** `Expand()` and then `Collapse()` are called
**Then** each call returns normally, and `IsExpanded` is `true` and then
`false`
**And** the second subscriber observes `true` and then `false`
**And** `ExpandCommand` raises `CanExecuteChanged` once per call
**And** each failure takes the stream-fed route of chapter 03 §3.6; Swift
subscribers cannot fail, so Swift attaches an ordinary first subscriber

> Spec: `05-component-vm.md` §8.1, `03-messages.md` §3.6, ADR-0275.

> Exemptions: Swift structural.

### EXP-010 — SetExpanded sets the expansion to a given value

**Given** a collapsed `ExpandableState`, a subscriber to `IsExpandedChanged`, and a subscriber to `CanExecuteChanged` on `ExpandCommand`
**When** `SetExpanded(true)` is called twice
**Then** `IsExpanded == true`, the stream subscriber observes one `true`, and `ExpandCommand` raised `CanExecuteChanged` once
**When** `SetExpanded(false)` is called twice
**Then** `IsExpanded == false` and the stream subscriber observes one more value, `false`
**When** the helper is disposed and `SetExpanded(true)` is called
**Then** `IsExpanded` stays `false` and the subscriber observes no new value

### EXP-011 — ExpandableState delivers a nested change after the first one

**Given** a collapsed `ExpandableState` and two subscribers to `IsExpandedChanged`
**When** `Expand()` is called, and the subscriber that receives `true` first calls
`Collapse()` during that delivery
**Then** `IsExpanded` is `false` as soon as the nested call returns, and no
subscriber has received `false` by then
**And** each subscriber received `true` and then `false`, and `IsExpanded` is `false`

> Spec: `05-component-vm.md` §8, ADR-0474.

______________________________________________________________________

## 23. Localization (`LOC-NNN`) — spec v2.0

Each LOC-NNN test verifies the `ILocalizer` contract and `NullLocalizer`
null-default from spec/17-localization.md.

### LOC-001 — ILocalizer.Localize returns a string

**Given** a concrete `ILocalizer` implementation that returns `"hello"` for
key `"greeting"`
**When** `localizer.Localize("greeting")` is called
**Then** the result is the string `"hello"`

### LOC-002 — NullLocalizer.Localize returns the key verbatim

**Given** a `NullLocalizer` instance
**When** `localizer.Localize("some-key")` is called
**Then** the result is `"some-key"` (the key is returned unchanged)
**And** `localizer.Localize("some-key", [arg1, arg2])` also returns
`"some-key"` (no formatting)

### LOC-003 — Custom localizer can be substituted

**Given** a fixture localizer that returns `"X:" + key` for every key
**When** the fixture localizer is used in place of the null variant
**Then** calling `Localize("foo")` returns `"X:foo"`
**And** the framework's `ILocalizer` contract accepts the fixture without
type errors

______________________________________________________________________

## 24. Collection primitives (`COL-NNN`) — spec v2.1

Each COL-NNN test verifies a collection primitive from `spec/21-collections.md`.
See ADR-0024 (`ServicedObservableCollection<T>`), ADR-0025 (`ObservableDictionary`),
ADR-0026 (`ObservableList<T>`), ADR-0023 (`PagedComposition<TVM>`), and
ADR-0096 (serviced collection parity), ADR-0097 (keyed serviced
collection), ADR-0171 (failing local subscribers), ADR-0177 (dictionary
key-view order), ADR-0193 (read-only key views and dictionary positions), and
ADR-0220 (failing subscribers skip no notification step).

### COL-001 — `ServicedObservableCollection<T>` publishes to hub after local event on add

**Given** a `ServicedObservableCollection<T>` constructed with a hub
**And** subscribers that record the order of local collection-change and
external-hub `CollectionChangedMessage` receipts
**When** an item is added
**Then** the local collection-change channel fires before the external-hub
message is published
**And** in C#, Python, TypeScript, and Swift the hub message carries Add, the
added item, `index == newIndex == insertion`, and `oldIndex == -1`
**And** in Rust it carries Add, `old_index == None`, and
`new_index == Some(insertion)`, with no legacy `index` or typed item payload

### COL-002 — `ServicedObservableCollection<T>` publishes on remove and replace

**Given** a `ServicedObservableCollection<T>` constructed with a hub and containing items
**When** an item is removed, then another is replaced
**Then** each mutation publishes exactly one `CollectionChangedMessage` to the hub
**And** the `Action` field equals `Remove` for the removal and `Replace` for the replacement
**And** in C#, Python, TypeScript, and Swift the removal carries its old item,
`index == oldIndex`, and `newIndex == -1`, while replacement carries both items
and equal present integer positions
**And** in Rust removal carries a present `old_index` and absent `new_index`,
while replacement carries equal present optional positions; neither message has
a legacy `index` or typed item payload

### COL-003 — Null-hub fallback: no hub means no publication, no error

**Given** a `ServicedObservableCollection<T>` constructed with no hub (or an explicit null)
**When** items are added, removed, and replaced
**Then** all mutations complete without raising any exception
**And** local `CollectionChanged` events fire normally for each mutation
**And** no hub message is published (no hub is present)

### COL-004 — `ServicedObservableCollection<T>` does not marshal; fires on caller thread

**Given** a `ServicedObservableCollection<T>` with a hub
**And** a subscriber that records the thread ID of each hub `CollectionChangedMessage` receipt
**When** an item is added on thread T
**Then** the hub message is received on thread T
**And** no scheduler or dispatcher is involved in the delivery

TypeScript runs on one thread, so its test checks that the hub message is received
before `push()` returns.

> Exemptions: TypeScript single-thread.

### COL-005 — `ObservableList<T>` `ItemAdded` payload shape

**Given** an `ObservableList<T>` with a subscriber to `ItemAdded`
**When** `Add(item)` is called
**Then** `ItemAdded` emits exactly once with `item` equal to the added item
**And** the `index` in the payload equals the position at which the item was inserted (zero-based)

### COL-006 — `ObservableList<T>` `ItemRemoved` payload shape

**Given** an `ObservableList<T>` containing `[a, b, c]` with a subscriber to `ItemRemoved`
**When** `RemoveAt(1)` is called (removing `b`)
**Then** `ItemRemoved` emits with `item == b` and `index == 1` (position before removal)

### COL-007 — `ObservableList<T>` `ItemReplaced` payload shape

**Given** an `ObservableList<T>` containing `[a, b]` with a subscriber to `ItemReplaced`
**When** `Replace(0, c)` is called (replacing `a` with `c`)
**Then** `ItemReplaced` emits with `newItem == c`, `oldItem == a`, and `index == 0`

### COL-008 — `ObservableList<T>` `Count` / `PropertyChanged` ordering after add

**Given** an `ObservableList<T>` with a subscriber that records the sequence of `ItemAdded` and `PropertyChanged("Count")` events
**When** `Add(item)` is called
**Then** `ItemAdded` fires before `PropertyChanged("Count")`
**And** `Count` reflects the new value by the time `PropertyChanged("Count")` fires

### COL-009 — `ObservableList<T>` batch suppression: only `Reset` fires inside `BatchUpdate`

**Given** a VM with an `ObservableList<T>` and a subscriber recording `ItemAdded`, `ItemRemoved`, and `Reset` events
**When** a `BatchUpdate()` scope is entered and three items are added and one removed inside the batch
**Then** no `ItemAdded` or `ItemRemoved` events fire during the batch
**And** exactly one `Reset` event fires when the batch completes

### COL-010 — `ObservableDictionary` insert and retrieve

**Given** an `ObservableDictionary<TKey1, TKey2, TValue>` (empty)
**When** `Add(k1, k2, v)` is called
**Then** `ContainsKey(k1, k2)` returns true
**And** the indexer `[k1, k2]` returns `v`
**And** `Count == 1`

### COL-011 — `ObservableDictionary` remove

**Given** an `ObservableDictionary` containing `(k1, k2) → v`
**When** `Remove(k1, k2)` is called
**Then** `ContainsKey(k1, k2)` returns false
**And** `Count == 0`

### COL-012 — `ObservableDictionary` replace

**Given** an `ObservableDictionary` containing `(k1, k2) → v1`
**When** the entry is replaced with `v2` (via indexer or `Add` after remove)
**Then** `[k1, k2]` returns `v2`
**And** `Count` remains unchanged

### COL-013 — `ObservableDictionary` distinct-key observable views stay in sync

**Given** an `ObservableDictionary<string, int, string>` with subscribers to `Keys1` (`ItemAdded`, `ItemRemoved`) and `Keys2`
**When** `Add("a", 1, "x")` then `Add("a", 2, "y")` then `Remove("a", 1)` are called
**Then** `Keys1` contains `["a"]` (only one entry; "a" appeared once and survives while any (a,?) entry exists)
**And** `Keys2` contains `[2]` (1 was removed because no other entry uses key2=1)

### COL-014 — `ObservableDictionary` enumeration order is insertion order

**Given** an `ObservableDictionary` with entries inserted in order `(k1, k2a)`, `(k2, k2b)`, `(k3, k2c)`
**When** the dictionary is enumerated
**Then** entries appear in insertion order: `(k1, k2a)`, `(k2, k2b)`, `(k3, k2c)`

### COL-015 — `ObservableDictionary` clear empties keys views

**Given** an `ObservableDictionary` containing multiple entries and subscribers to `Keys1` and `Keys2`
**When** `Clear()` is called
**Then** `Count == 0`
**And** `Keys1` and `Keys2` are both empty
**And** `Keys1` and `Keys2` each emitted the appropriate removal events

### COL-016 — `PagedComposition<TVM>` clamps `CurrentPageIndex` when source shrinks

**Given** a `PagedComposition<TVM>` wrapping a 10-item source with `PageSize == 3` and `CurrentPageIndex == 2` (last page)
**When** items are removed from the source until 4 items remain (2 full pages)
**Then** `PageCount == 2`
**And** `CurrentPageIndex` is clamped to `1` (the new upper bound)
**And in TypeScript** non-finite or fractional page sizes and indexes raise
`RangeError` before retained state or property notifications change, while
negative finite integers retain zero clamping

### COL-017 — `PagedComposition<TVM>` `PageCount` derivation under add and remove

**Given** a `PagedComposition<TVM>` wrapping a source with `PageSize == 5`
**When** the source starts empty, then 5 items are added, then 1 more is added
**Then** `PageCount` transitions: `0` → `1` → `2`
**And** when 1 item is removed, `PageCount` drops back to `1`

### COL-018 — `PagedComposition<TVM>` navigation no-ops at bounds

**Given** a `PagedComposition<TVM>` with `PageSize == 3` over an 8-item source (`PageCount == 3`)
**When** `move_to_first_page()` is called while `CurrentPageIndex == 0`
**Then** `CurrentPageIndex` remains `0`
**When** `move_to_last_page()` is called while `CurrentPageIndex == PageCount - 1`
**Then** `CurrentPageIndex` remains unchanged

### COL-019 — `PagedComposition<TVM>` `PageSize == 0` passes through all items

**Given** a `PagedComposition<TVM>` wrapping a 7-item source with `PageSize == 0`
**When** the composition's paging state and `Items` are queried
**Then** `IsPagingEnabled == false`
**And** `PageCount == 1`
**And** `CurrentPageIndex == 0`
**And** `Items` yields all 7 items

### COL-020 — `PagedComposition<TVM>` empty-source behavior

**Given** a `PagedComposition<TVM>` wrapping an empty source with `PageSize == 5`
**When** the composition's paging state, `Items`, and navigation verbs are exercised
**Then** `PageCount == 0`
**And** `CurrentPageIndex == 0`
**And** `Items` yields no items
**And** all four navigation verbs are no-ops (no exception raised)

### COL-021 — `PagedComposition<TVM>` composition with `SearchableState<T>`

**Given** a source composition of 10 items
**And** a `SearchableState<ItemVM>` wrapping the source that filters to 4 items
**And** a `PagedComposition<ItemVM>` wrapping the `SearchableState` filtered view with `PageSize == 3`
**When** the filter is applied
**Then** `PagedComposition.PageCount == 2` (ceil(4 / 3))
**And** the first page yields the first 3 filtered items
**And** `Items` does NOT include any items filtered out by `SearchableState`

### COL-022 — `ObservableDictionary` hub publication

**Given** an `ObservableDictionary<TKey1, TKey2, TValue>` constructed with an `IMessageHub`
**And** a subscriber recording `CollectionChangedMessage` receipts from the hub
**When** an entry is inserted, then a different entry is removed, then an existing entry is
replaced, then `Clear()` is called
**Then** each mutation publishes exactly one `CollectionChangedMessage` to the hub after
the dictionary's last local event (C# `CollectionChanged`; the granular or `Reset`
event in Python, TypeScript and Swift; the `collection_changed()` message in Rust)
**And** the `Action` field carries the correct value (`Add`, `Remove`, `Replace`,
`Reset`) for each mutation
**And** `Clear()` on an empty dictionary raises no local event and publishes no hub message

**Given** an `ObservableDictionary` constructed with no hub (or an explicit null)
**When** the same four mutations are performed
**Then** all mutations complete without raising any exception
**And** no hub message is published

### COL-023 — `ObservableList` batch-end `Count` notification

**Given** an `ObservableList<T>` with at least one item already present
**And** a subscriber recording `Reset` events and `PropertyChanged("Count")` events

**When** a `batch_update`/`withBatch`/`BatchUpdate()` block contains mutations
that change the collection's `Count` (e.g., at least one add or remove)
**Then** the batch-end `Reset` is emitted first
**And** a `PropertyChanged("Count")` notification is emitted immediately after
**And** the `Count` value is already updated when the `PropertyChanged` fires

**When** a `batch_update`/`withBatch`/`BatchUpdate()` block is empty (no mutations)
**Then** no `Reset` is emitted
**And** no `PropertyChanged("Count")` is emitted

**When** a `batch_update`/`withBatch`/`BatchUpdate()` block contains only
count-preserving mutations (e.g., only replace operations)
**Then** a `Reset` is emitted (mutations occurred)
**And** no `PropertyChanged("Count")` is emitted (count unchanged)

### COL-024 — `TokenPagedComposition<TVM,TToken>` initial state

**Given** a token-paged composition with an async `fetch_next` function
**When** the composition is created before any fetch
**Then** `Items` is empty
**And** `CurrentToken` is terminal/null
**And** `HasMore` is true
**And** `LoadMoreCommand.CanExecute` is true

### COL-025 — token load-more appends items and advances token

**Given** a token-paged composition whose first fetch returns items and a next token
**When** `LoadMoreCommand` is executed
**Then** the returned items are appended to `Items`
**And** `CurrentToken` becomes the returned next token
**And** a later load passes that token to `fetch_next`

### COL-026 — terminal token disables load-more

**Given** a token-paged composition whose fetch returns a terminal/null next token
**When** the load completes
**Then** `HasMore` is false
**And** `LoadMoreCommand.CanExecute` is false

### COL-027 — refresh refetches from the initial token

**Given** a token-paged composition with previously loaded items
**When** `RefreshCommand` is executed
**Then** `fetch_next` is called with the initial terminal/null token
**And** the accumulator reflects the refreshed first page
**And** when the refresh replaces the accumulator, token state reflects the
refreshed next token (COL-065 covers the branches that retain it)

### COL-028 — refresh dedup suppresses redundant mutation

**Given** a token-paged composition whose refreshed first page matches the current accumulator
head and is as long as the accumulator, or is shorter, non-empty and has a non-terminal next
token (chapter 21 §6.2 rules 1 and 2)
**When** `RefreshCommand` is executed
**Then** the accumulator is not mutated
**And** no `CollectionChanged` event is emitted for the redundant refresh
**And** a shorter matching page that is empty or has a terminal next token replaces the
accumulator instead (`COL-065`)

### COL-029 — token-paged collection changes use reset semantics

**Given** a token-paged composition with a `CollectionChanged` subscriber
**When** a load effectively mutates the accumulator
**Then** exactly one coarse `Reset` collection event is emitted

### COL-030 — token-paged auto-construct-on-add

**Given** a token-paged composition created with auto-construct-on-add enabled
**And** a fetched page contains VMx component VMs
**When** the load completes
**Then** the added component VMs are constructed before subscribers observe the reset event

### COL-031 — `PagedComposition<TVM>` observes composite collection changes

**Given** a finite `PagedComposition<TVM>` wrapping a `CompositeVM<TVM>` source
**And** a property-changed subscriber
**When** the composite source is mutated
**Then** the paged composition recomputes page state
**And** emits an `Items` property notification

### COL-032 — shared VM collection capability keeps selection separate

**Given** one `CompositeVM<VM>` and one `GroupVM<VM>`
**When** (setup only)
**Then** both satisfy the shared VM collection capability, including count,
indexed/iterable reads, observation, mutation, move, and batching
**And** only the composite satisfies the selectable collection capability
**And** the group exposes no `Current` child slot

### COL-033 — forward move is one precise collection mutation

**Given** a VM collection containing `[a, b, c]`
**When** `move(0, 2)` is called
**Then** its order is `[b, c, a]`
**And** exactly one `Move` event names `a`, old index `0`, and new index `2`

### COL-034 — backward move applies to non-selecting groups

**Given** a `GroupVM` containing `[a, b, c]`
**When** `move(2, 0)` is called
**Then** its order is `[c, a, b]`
**And** exactly one `Move` event names old index `2` and new index `0`

### COL-035 — same-index move is a true no-op

**Given** a VM collection containing `[a, b, c]`
**When** `move(1, 1)` is called
**Then** order and child state are unchanged
**And** no collection event is emitted
**And** an enclosing batch is not dirtied by that call

### COL-036 — invalid move bounds fail atomically

**Given** a VM collection of count three
**When** either move index is outside `[0, 3)`
**Then** a flavor-idiomatic catchable bounds error is raised
**And** no item, state, or event changes

### COL-037 — move preserves child and selection invariants

**Given** a constructed composite whose current child is `a`
**When** `a` is moved to another valid index
**Then** the child at the destination is the identical `a` instance
**And** its parent, lifecycle status, subscriptions, and `IsCurrent` stay unchanged
**And** the composite's `Current` remains the identical `a` instance

### COL-038 — batched move coalesces to reset

**Given** a VM collection with an open batch
**When** a non-no-op move occurs and the outer batch closes
**Then** no granular move event escapes the batch
**And** exactly one `Reset` event is emitted

### COL-039 — move does not trigger auto-construction

**Given** a constructed VM collection with auto-construct-on-add enabled
**And** an added child has already been constructed exactly once
**When** that child is moved
**Then** its construct hook is not called again
**And** the identical constructed instance occupies the destination

### COL-040 — whole-list replacement growth

**Given** a one-item `ObservableList<T>` with every notification channel observed
**When** `ReplaceAll` replaces it with three items
**Then** the final contents are exactly the three input items
**And** no granular item event fires
**And** exactly one Reset followed by one `PropertyChanged("Count")` fires

### COL-041 — whole-list replacement shrink

**Given** a three-item `ObservableList<T>`
**When** `ReplaceAll` replaces it with one item
**Then** the final contents contain only that item
**And** exactly one Reset followed by one `PropertyChanged("Count")` fires

### COL-042 — equal-count and identical replacement

**Given** an `ObservableList<T>` whose element type has no equality constraint
**When** `ReplaceAll` receives different contents of the same count
**And** it later receives the element-for-element identical non-empty contents
**Then** each call emits exactly one Reset and no `Count` notification
**And** VMx does not compare elements to suppress either call

### COL-043 — empty replacement cases

**Given** an empty `ObservableList<T>`
**When** `ReplaceAll` receives an empty input
**Then** no content or event changes
**But given** a non-empty list receives an empty input
**Then** it becomes empty and emits Reset followed by `PropertyChanged("Count")`

### COL-044 — replacement input snapshot

**Given** a non-empty `ObservableList<T>`
**When** `ReplaceAll` receives the list itself or a live view over it
**Then** the input is fully materialized before the backing list changes
**And** the final contents equal the input snapshot
**And** exactly one Reset fires

### COL-045 — replacement inside an existing batch

**Given** an `ObservableList<T>` with an open batch
**When** `ReplaceAll` performs an effective replacement
**Then** nothing is emitted before the outermost batch exits
**And** outermost exit emits exactly one Reset and `Count` only if cardinality changed

### COL-046 — exceptional batch exit

**Given** a batch body performs `ReplaceAll` and then fails
**And** notification observers do not throw
**When** the original failure propagates
**Then** every entered batch scope has closed
**And** the completed mutation emits the usual one Reset and optional `Count`
**And** a later replacement publishes normally outside the former batch

### COL-047 — replacement notification ordering and visibility

**Given** Reset and `PropertyChanged("Count")` observers read the list in their handlers
**When** `ReplaceAll` changes cardinality
**Then** Reset fires before `PropertyChanged("Count")`
**And** both handlers observe the complete final snapshot

### COL-048 — serviced value removal targets the first duplicate

**Given** a `ServicedObservableCollection<T>` containing `[a, b, a]`
**When** value removal is requested for `a`
**Then** only the first `a` is removed and the final contents are `[b, a]`
**And** in C#, Python, TypeScript, and Swift exactly one Remove message carries
`a`, `index == oldIndex == 0`, and `newIndex == -1`
**And** in Rust exactly one Remove message has `old_index == Some(0)` and
`new_index == None`, with no legacy `index` or typed item payload
**When** removal is requested for a missing value
**Then** contents and notification channels stay unchanged
**And** C#, TypeScript, Swift, and Rust return false, while Python raises its
documented list-style `ValueError`

### COL-049 — serviced indexed removal resolves or rejects before mutation

**Given** a `ServicedObservableCollection<T>` containing `[a, b, c]`
**When** the item at index `1` is removed
**Then** the operation returns according to the flavor idiom
**And** in C#, Python, TypeScript, and Swift exactly one Remove message carries
`b`, `index == oldIndex == 1`, and `newIndex == -1`
**And** in Rust exactly one Remove message has `old_index == Some(1)` and
`new_index == None`, with no legacy `index` or typed item payload
**And** each in-range negative Python index resolves to its nonnegative message
position, including `remove_at(-2)` resolving to `1`
**And** Python rejects excessively negative indices, while C#, TypeScript, and
Swift reject every negative index
**And** Rust's `usize` index type makes negative values unrepresentable
**And** all flavors reject indices at or above the count according to their
documented bounds behavior without partial mutation or publication

> Exemptions: Rust structural.

### COL-050 — serviced replacement is explicit and atomic

**Given** a `ServicedObservableCollection<T>` containing `[a, b]`
**When** index `1` is replaced by `c`
**Then** in C#, Python, TypeScript, and Swift exactly one Replace message carries
old item `b`, new item `c`, and `index == oldIndex == newIndex == 1`
**And** in Rust exactly one Replace message has
`old_index == new_index == Some(1)`, with no legacy `index` or typed item
payload
**When** the replacement item is identical or equal to the current item
**Then** exactly one Replace is still emitted without an equality precheck
**And** an invalid index follows the documented flavor bounds behavior without
changing contents or either notification channel

### COL-051 — serviced whole-list replacement uses one snapshot Reset

**Given** a `ServicedObservableCollection<T>` whose notification channels are
observed
**When** `ReplaceAll` receives the collection itself, a live view, or new input
**Then** the input is fully materialized before mutation and the final contents
equal that snapshot
**And** in C#, Python, TypeScript, and Swift every effective call emits exactly
one Reset with empty item payloads and `index == oldIndex == newIndex == -1`
**And** in Rust every effective call emits exactly one Reset with
`old_index == new_index == None`, no legacy `index`, and no typed item payload
**And** no flavor emits a granular message
**And** identical non-empty input remains effective, while empty-to-empty emits
nothing
**And** input iteration failure leaves contents and both channels unchanged

### COL-052 — serviced move preserves identity and precise positions

**Given** a `ServicedObservableCollection<T>` containing `[a, b, c]`
**When** `move(0, 2)` and, on a fresh collection, `move(2, 0)` are called
**Then** the final orders are `[b, c, a]` and `[c, a, b]`, respectively
**And** in C#, Python, TypeScript, and Swift each call emits exactly one Move
whose `index` equals the destination, whose integer `oldIndex` and `newIndex`
name the source and destination, and whose old/new payloads carry the identical
moved item
**And** in Rust each call emits exactly one Move whose present `old_index` and
`new_index` name the source and destination, with no legacy `index` or typed
item payload

### COL-053 — serviced move no-ops and bounds are strict

**Given** a `ServicedObservableCollection<T>` containing `[a, b, c]`
**When** `move(1, 1)` is called
**Then** contents and both notification channels remain unchanged
**When** either representable index is outside `[0, 3)`, including a negative
Python index
**Then** a flavor-idiomatic catchable bounds error is raised before mutation
and neither channel publishes

### COL-054 — serviced delivery is local-before-hub with final-state visibility

**Given** a `ServicedObservableCollection<T>` with local and hub subscribers
that inspect contents and record delivery order
**When** each effective add, remove, replace, ReplaceAll, move, and clear
operation is performed
**Then** backing state changes before notification, local delivery precedes the
equivalent hub message, and both subscribers observe the complete final state
**And** each operation delivers immediately without a serviced batch mechanism

### COL-055 — serviced clear and mutations preserve caller ownership

**Given** an empty serviced collection and lifecycle-observable item fixtures
**When** the empty collection is cleared
**Then** no local or hub notification is emitted
**When** a non-empty collection is cleared
**Then** C#, Python, TypeScript, and Swift emit exactly one Reset with empty item
payloads and `index == oldIndex == newIndex == -1`
**And** Rust emits exactly one Reset with `old_index == new_index == None`, no
legacy `index`, and no typed item payload
**And** value/index removal, replacement, ReplaceAll, move, and clear never
construct, dispose, reparent, or otherwise manage any contained item

### COL-056 — keyed serviced lookup uses captured keys and preserves order

**Given** a `KeyedServicedObservableCollection` containing items `a`, `b`, and
`c` in that insertion order
**And** an instrumented projector records every projection
**When** lookup and membership are queried repeatedly for all three keys
**Then** each lookup returns the corresponding stored value
**And** lookup and membership do not invoke the projector again
**And** indexed reads, iteration, and snapshots remain `[a, b, c]`
**When** `b`'s key-like property is mutated without replacing its membership
**Then** the old captured key still resolves to `b`, the newly projectable key
misses, and no collection or hub message is emitted
**And** a C# miss returns `false` through
`[MaybeNullWhen(false)] out TItem item`, while the other flavors return their
specified `None` / `undefined` / optional miss value

### COL-057 — keyed serviced insert uniqueness and projection failure are atomic

**Given** a keyed serviced collection with its local and hub channels observed
**And** snapshots of its items, captured-key behavior, and lookup results
**When** append or a flavor-exposed insert receives an item whose projected key
is already captured
**Then** C# throws `ArgumentException`, Python raises `ValueError`, TypeScript
throws `Error`, Swift throws
`KeyedServicedCollectionError.duplicateKey`, and Rust returns
`Err(VmxError::InvalidArgument(_))`
**And** the same exact error mapping applies when indexed replacement,
whole-list replacement, or slice/splice final-result validation discovers a
duplicate
**And** items, lookup results, captured keys, and both notification channels
remain unchanged
**When** a projector throws or returns its documented failure for a candidate
item
**Then** the failure propagates according to the flavor idiom with the same
unchanged-state and no-notification guarantees
**And** Swift's append, replace/setAt, replaceAll, and upsert have their exact
throwing signatures, while Rust's `new(owner_id, key_of)` /
`with_hub(owner_id, hub, key_of)` compile and push, replace, replace_all, and
upsert return their specified `VmxResult`

### COL-058 — keyed serviced upsert distinguishes Add from stable-position Replace

**Given** a keyed serviced collection containing `[a, b]`
**When** `upsert(c)` projects a missing key
**Then** it returns the Add outcome, appends `c` at index `2`, and emits exactly
one Add with the ordinary serviced item and position payload
**When** `upsert(b2)` projects `b`'s existing key
**Then** it returns the Replace outcome, leaves that membership at index `1`,
and emits exactly one Replace carrying the ordinary serviced old/new item and
stable-position payload
**When** upsert receives the identical instance currently stored for a present
key
**Then** it still emits one Replace at that stable position
**And** after every notification the captured-key lookup and ordered snapshot
already reflect the complete mutation

### COL-059 — keyed deletion reports success and the pre-removal position

**Given** a keyed serviced collection containing `[a, b, c]`
**When** deletion is requested for `b`'s captured key
**Then** the final order is `[a, c]`, the key no longer resolves, and exactly
one Remove names pre-removal index `1` using the flavor's ordinary serviced
message payload
**And** C#, Python, TypeScript, and Swift report success, while Rust returns the
removed `b` value
**When** deletion is requested for a missing key
**Then** it reports false / `None`, changes nothing, and emits no local or hub
message

### COL-060 — every removal and explicit rekey keeps the captured index synchronized

**Given** keyed serviced collections with mutable-key item fixtures
**When** first-equal value removal and indexed removal are exercised
**Then** each removes the targeted membership's captured key without
reprojecting stored items
**And** all later key lookups resolve the shifted ordered positions correctly
**When** an item's key-like property changes and indexed replacement installs
that same item at its existing position
**Then** the old captured key stops resolving, the newly projected key resolves
at that position, and exactly one Replace is emitted
**And** attempting that rekey to a key owned by another position fails
atomically
**But given** a fresh collection containing one item whose key-like property is
mutated after insertion
**When** that same instance is upserted under its now-missing projected key
**Then** a second membership is appended and both old and new captured keys
resolve to the identical item instance

### COL-061 — keyed whole-list replacement preflights keys and self input

**Given** a non-empty keyed serviced collection with both channels observed
**When** whole-list replacement receives new unique-key items
**Then** it materializes and projects every item before commit, installs the
new ordered items and captured keys atomically, and emits exactly one Reset
**When** whole-list replacement receives the collection itself
**Then** self input is safe and exactly one Reset is emitted for the valid
non-empty replacement
**When** replacement input contains duplicate projected keys or projection /
input iteration fails
**Then** the failure occurs before mutation and preserves the former items,
captured-key lookups, and silent channels
**And** empty-to-empty is the only valid replacement no-op

### COL-062 — keyed move, clear, and convenience mutations preserve invariants and ownership

**Given** a keyed serviced collection containing caller-owned,
lifecycle-observable items
**And** Python / TypeScript fixtures containing captured keys `[a, b, c]`
**When** Python slice assignment or TypeScript `splice` removes `b` and inserts
a replacement that projects key `b` in the same operation
**Then** inserted input is materialized/projected, the removed key is reusable,
the final order and lookup index commit atomically, and the ordinary Reset
notification is emitted
**When** the same operation inserts duplicate keys or a key retained outside
the removed range, or its input/projector fails
**Then** the former ordered items, captured keys, lookup index, and both
notification channels remain unchanged
**When** Python slice deletion or a TypeScript splice deletion succeeds
**Then** the deleted memberships' captured keys stop resolving and later
positions resolve correctly without reprojecting retained items
**And** TypeScript returns the removed items and uses Remove only for exactly
one removal with no insertion, Reset for every other effective splice, and no
message for removal/insertion of nothing; Python slice mutation uses Reset
**When** Python reverse is called for zero or one membership
**Then** it is a silent no-op without reprojection
**When** Python reverse is called for two or more memberships
**Then** items and captured keys reverse atomically without reprojection and
exactly one Reset is emitted
**When** a valid move, pop/removeLast, and the remaining flavor conveniences
are exercised
**Then** each ordinary serviced message has its specified action and old/new
position, and every post-mutation lookup matches the ordered snapshot
**When** equal-index move, empty clear, or another documented convenience no-op
is exercised
**Then** items, captured keys, and both channels remain unchanged
**When** a non-empty collection is cleared
**Then** all key lookups miss and exactly one Reset is emitted
**And** no move, removal, replacement, reset, or clear constructs, disposes,
destructs, reparents, or otherwise manages any item

### COL-063 — keyed delivery is local-before-hub and respects an existing hub transaction

**Given** a keyed serviced collection with local and hub observers that inspect
ordered items and key lookups
**When** an effective mutation occurs outside a hub transaction
**Then** all item/key/index state commits first, local delivery precedes the
equivalent hub message, and both observers see consistent final state
**Given** the injected hub is already inside its transaction/batch
**When** multiple keyed mutations occur
**Then** local notifications remain immediate and granular while hub delivery
is deferred
**And** transaction completion delivers the same hub messages in original hub
order without collapsing them into Reset
**And** the collection exposes no independent collection batch scope

### COL-064 — reentrant keyed mutation preserves index consistency and per-operation ordering

**Given** a keyed serviced local observer that performs a second keyed mutation
while handling the first
**And** local and hub deliveries are tagged by their originating operation
**When** the outer mutation triggers the reentrant mutation
**Then** every observer invocation sees ordered items, captured-key lookup, and
key-to-index state in one consistent committed state
**And** for each individual operation its local delivery precedes its hub
delivery
**And** no portable assertion requires one global interleaving order across the
outer and nested operations

### COL-065 — token refresh keeps the cursor aligned with the retained accumulator

**Given** a token-paged composition that has loaded more than one page
**When** `RefreshCommand` returns a first page whose items match the accumulator
head under the flavor's equality hook
**Then** a page as long as the accumulator leaves the accumulator unmutated and
sets `CurrentToken` to the refreshed next token
**And** a shorter, non-empty page with a non-terminal next token leaves the
accumulator unmutated and keeps the prior `CurrentToken`, so a later
`LoadMoreCommand` continues after the last retained item without refetching or
duplicating a retained page
**And** an empty page, or a page with a terminal next token, that is shorter
than the accumulator replaces the accumulator, sets `CurrentToken` to the
refreshed next token, and emits one `Reset`
**And** a refresh that does not mutate the accumulator publishes no
`CollectionChanged`, then `Items`, `CurrentToken`, and `HasMore` property
notifications in that order, then re-signals command eligibility; a replacing
refresh publishes one `Reset` before that same sequence
**And** a load or refresh that completes after a later load or refresh started
commits nothing and publishes nothing

### COL-066 — a failing local subscriber does not suppress the hub message

**Given** a `ServicedObservableCollection<T>`, a keyed serviced collection, or
an `ObservableDictionary` with a hub
**And** a local collection-change subscriber that fails on every delivery
**When** an effective mutation occurs
**Then** the change is committed
**And** exactly one hub `CollectionChangedMessage` with the mutation's action
is sent after the local delivery
**And** C# and Python rethrow the local failure after publication, while
TypeScript, Swift, and Rust return normally (Swift subscribers cannot fail;
Swift asserts this structurally)

> Exemptions: Swift structural.

### COL-067 — dictionary events and the hub message follow the key-view updates

**Given** an `ObservableDictionary` with a hub and the entries `("a", 1)` and
`("b", 2)`
**And** subscribers on `Keys1`, `Keys2`, the dictionary's own events, and the
hub, each of which records the entries, `Count`, `Keys1`, and `Keys2`
**When** one of these mutations occurs:

- `Add`, an indexer or `set` insert of `("c", 3)`, `Remove` of `("a", 1)`, or
  `Clear`, each of which changes both key views
- `Add` of `("a", 3)`, which changes only `Keys2`
- `Remove` of `("a", 1)` when the dictionary also holds `("a", 3)`, which
  changes only `Keys2`
- `Add` of `("a", 2)`, which changes no key view

**Then** only the key views that change notify, and each key-view subscriber
sees the updated entries, the updated `Count`, and its own updated view
**And** the dictionary events and the hub message arrive after the
notification of each key view that changes
**And** the dictionary-event and hub subscribers see the updated entries,
`Count`, `Keys1`, and `Keys2`, and a key view that does not change keeps its
content
**And** the test does not check the order of two key-view notifications

### COL-068 — dictionary Remove and Replace hub messages carry the entry position

**Given** an `ObservableDictionary` with a hub and the entries `("a", 1)`,
`("b", 2)`, and `("c", 3)`, inserted in that order
**And** a hub subscriber that records each `CollectionChangedMessage`
**When** the value of `("c", 3)` is replaced through the indexer or `set`
**Then** the message has action Replace, and `Index`, `OldIndex`, and
`NewIndex` all equal 2
**When** `("b", 2)` is then removed
**Then** the message has action Remove, `Index` and `OldIndex` equal 1, and
`NewIndex` equals -1
**And** Rust, for `ObservableMultiDictionary`, checks Replace as
`old_index == Some(2)` and `new_index == Some(2)`, and Remove as
`old_index == Some(1)` and `new_index == None`

### COL-069 — a failing local subscriber does not stop the later local subscribers

**Given** a `ServicedObservableCollection<T>`, a keyed serviced collection, or
an `ObservableDictionary` with a hub
**And** two local collection-change subscribers, A then B, where A fails on
every delivery
**When** two effective mutations occur
**Then** B receives each change exactly once
**And** A stays attached and receives both changes
**And** the hub receives exactly one `CollectionChangedMessage` for each change
**And** C# and Python rethrow A's failure after the hub send, while
TypeScript and Rust return normally
**And** in the dictionary, the same holds for two handlers of one granular
event
**And** Swift, whose local subscribers cannot fail, asserts that structure

> Spec: `21-collections.md` §2.5, `01-concepts.md` §1.4, `03-messages.md` §3.6,
> ADR-0191.

> Exemptions: Swift structural.

### COL-070 — dictionary key views give callers no mutator

**Given** an `ObservableDictionary` with the entries `("a", 1)` and `("b", 2)`
**When** a caller reads `Keys1` and `Keys2`
**Then** each view lists the distinct keys in first-appearance order
**And** the view's type is `ReadOnlyObservableList<T>`, which has no add,
insert, remove, replace, clear, or batch member: C# checks the type by
reflection, TypeScript with `@ts-expect-error` lines, and Python by the absence
of each attribute; Swift binds each view to the declared type and has no
runtime check for an absent member
**And** in C#, the view cannot be cast to `ObservableList<T>`, and its
`CollectionChanged` sender is the view itself
**And** Rust binds each view to the declared `ReadOnlyObservableList` type,
which has no mutator, and checks that an edit to a `to_vec()` snapshot leaves
`keys1()`, `keys2()`, and `entries()` unchanged

> Exemptions: Swift variant; Rust variant.

### COL-071 — a duplicate dictionary `Add` fails and changes nothing

**Given** an `ObservableDictionary` with a hub and the entries `("a", 1)` and
`("b", 2)`
**And** subscribers on the dictionary's own events, both key views, and the hub
**When** `Add("a", 1, value)` is called with a new value
**Then** the call fails with C# `ArgumentException`, Python `ValueError`,
TypeScript `Error`, Swift `ObservableDictionaryError.duplicateKey`, or Rust
`Err(VmxError::InvalidArgument(_))`
**And** the stored value at `("a", 1)`, the entries, both key views, and
`Count` do not change
**And** no local event and no hub message is sent

### COL-072 — a failing subscriber skips no later notification step

**Given** an `ObservableList<T>` with a subscriber that fails on every
delivery of `ItemAdded`, `ItemRemoved`, or `Reset`, and a later subscriber of
the same event
**When** an add, insert, remove, remove-at, clear, whole-list replacement, or
batch with one add occurs
**Then** the change is committed, and the later subscriber receives the event
once
**And** `PropertyChanged("Count")` is emitted once, and in C# the
`CollectionChanged` event is raised once
**And** in C#, a throwing `ItemReplaced` handler does not skip the
`CollectionChanged` event of a replace
**Given** an `ObservableDictionary` with a hub and a `Keys1` or `Keys2`
subscriber that fails on every delivery
**When** an `Add`, an indexer or `set` insert, a `Remove`, or a `Clear`
changes that key view
**Then** the dictionary raises its granular event once, and in C# its
`CollectionChanged` event once, and sends one hub `CollectionChangedMessage`
**And** both key views match the entries when the call returns
**And** after a failed `Keys2` notification on the add of a new key pair,
`Keys1` lists the new key
**And** in C#, a throwing `PropertyChanged("Count")` or
`PropertyChanged("Item[]")` handler on a serviced or keyed serviced collection
skips neither the single `CollectionChanged` event nor the single hub message
of an add, remove, clear, or whole-list replacement, nor, for `Item[]`, of a
replace or move
**And** in C#, a `PropertyChanged` raised outside a mutation, such as a subclass's
own property, runs every handler and rethrows the first failure at once
**And** C# and Python rethrow the failure after the last step, TypeScript and
Rust return normally, and Swift, whose subscribers cannot fail, asserts that
structure

> Spec: `21-collections.md` §2.5, §3.3, §4.6, `03-messages.md` §3.6,
> ADR-0220.

> Exemptions: Swift structural.

### COL-073 — a failing token-paging subscriber skips no later notification step

**Given** a `TokenPagedComposition` with a `Reset` subscriber that fails on every
delivery, and a later `Reset` subscriber
**When** a load that appends items, or a refresh that replaces the accumulator,
completes
**Then** the later `Reset` subscriber receives the event once
**And** `Items`, `CurrentToken` and `HasMore` are notified once each, in that
order, and then both commands re-signal `CanExecuteChanged`
**And** a failing `PropertyChanged` subscriber skips no later property
notification and no command re-signal
**And** a `Reset` subscriber that disposes the composition stops the later
property notifications and the command re-signal
**And** C# and Python rethrow the first failure after the last step, TypeScript,
Swift and Rust return normally, and Swift, whose subscribers cannot fail, asserts
that structure

> Spec: `21-collections.md` §6.2, §8, `03-messages.md` §3.6, ADR-0239.

> Exemptions: Swift structural.

### COL-074 — a page move clamps a stale index before it picks its target

**Given** a `PagedComposition` over a source that no change stream observes (a
plain list or array), with page size 3 and `CurrentPageIndex` 3 over 10 items
**When** the source shrinks to 5 items without the pager seeing it, and then one
page move runs
**Then** the move leaves `CurrentPageIndex` in `[0, max(0, PageCount - 1)]` and
shows that page's items: `move_to_first_page` and `move_to_previous_page` land on
page 0, and `move_to_next_page` and `move_to_last_page` land on page 1
**And** `CurrentPageIndex` and then `Items` are each notified once

> Spec: `21-collections.md` §5.1, §5.2 and §8, `14-capabilities.md` §2.10, ADR-0251.

### COL-075 — a failed auto-construct load or refresh rolls the page back

**Given** a `TokenPagedComposition` with auto-construct-on-add enabled, and a
fetched page of three component VMs whose second construct hook throws
**When** a load runs, or a refresh that replaces the accumulator runs
**Then** the command fails with the construct failure, and `Items`,
`CurrentToken` and `HasMore` are unchanged
**And** the first item, which the operation constructed, is `Destructed` again,
and the third item is never constructed
**And** no `Reset` and no property notification is published
**And** an item that was `Constructed` before the operation keeps its status
**And** when a compensating `destruct()` also fails, the command fails once with
the rollback failure, which carries both the construct failure and the destruct
failure

> Spec: `21-collections.md` §6.2 and §8, ADR-0261.

### COL-076 — each paging trigger publishes its property sequence in order

**Given** a `PagedComposition<TVM>` over a six-item source that it observes (Swift
and Rust: a stored array updated by the §5.2 calls), with `PageSize` 2, and a
recorder of its property-change names
**When** the same `PageSize` is written and a previous-page move runs on the
first page
**Then** nothing is recorded
**And** setting `PageSize` to 3 records `PageSize`, `IsPagingEnabled`,
`PageCount`, `CurrentPageIndex`, `Items`
**And** a next-page move records `CurrentPageIndex`, `Items`
**And** a delivered source change that keeps the page count records
`PageCount`, `Items`
**And** a delivered source change that clamps the index records `PageCount`,
`CurrentPageIndex`, `Items`
**And** `Count` is never recorded; names follow the flavor idiom (chapter 21 §5.7)

> Exemptions: Swift variant; Rust variant.

### COL-077 — a token pager never disposes the items it holds or drops

**Given** a `TokenPagedComposition` with auto-construct-on-add enabled that
loaded a page of two component VMs
**When** a refresh replaces the accumulator with a page of two other VMs
**Then** the two replaced VMs stay `Constructed`
**And** after `dispose()`, and after a second `dispose()`, all four VMs stay
`Constructed`

> Spec: `21-collections.md` §6.2 and §8, ADR-0273.

### COL-078 — a token-paged load of an empty page publishes no Reset

**Given** a token-paged composition with collection-changed and
property-changed subscribers
**When** a load returns a page with no items and a terminal token
**Then** no collection event is emitted
**And** the `Items`, `CurrentToken` and `HasMore` property notifications are
emitted in that order, and `HasMore` is false

> Spec: `21-collections.md` §6.2 and §8, ADR-0287.

### COL-079 — cleanupItem runs once for each displaced and each held item

**Given** a `TokenPagedComposition` with a `cleanupItem` callback that records each
item it receives, and an accumulator of `[a1, a2]`
**When** a refresh returns `[b1, b2]`, which replaces the accumulator, and the
re-signal step runs
**Then** the recorder holds `a1` and `a2`, each once
**And** `dispose()` adds `b1` and `b2`, each once
**And** a second `dispose()` adds nothing

> Spec: `21-collections.md` §6.2 and §8, ADR-0301.

### COL-080 — cleanupItem runs once for each fetched item that is not committed

**Given** a `TokenPagedComposition` with auto-construct-on-add enabled and a
`cleanupItem` callback that records each item it receives
**When** these fetched pages are not committed: a refresh page while the accumulator
is retained; a load page that completes after a later refresh started; a page that
completes after `dispose()`; and an auto-construct page whose second construct fails
**Then** the recorder holds each item of those pages exactly once
**And** `Items`, `CurrentToken` and `HasMore` do not change in any of these cases
**And** for the failed construct, the callback runs after the rollback, and every
item of that page is `Destructed`

> Spec: `21-collections.md` §6.2 and §8, ADR-0301.

### COL-081 — a failing cleanupItem skips no later cleanup

**Given** a `TokenPagedComposition` with an accumulator of `[a1, a2]` and a
`cleanupItem` callback that fails when it receives `a1`
**When** a refresh returns `[b1, b2]`, which replaces the accumulator
**Then** the callback still receives `a2`
**And** every notification step of the refresh runs, and the refresh command succeeds

> Swift's callback cannot throw, so its test asserts the order of the calls only.
> Spec: `21-collections.md` §6.2 and §8, ADR-0301.

> Exemptions: Swift structural.

### COL-082 — the collection-changed stream fires once for each effective change, after the granular event and before Count

**Given** an `ObservableList` and a `ReadOnlyObservableList` over it, each observed by a recorder that logs the granular events, the collection-changed stream and the `Count` notification in order
**When** the list receives, in turn, an `Add`, an `Insert`, a `Remove` of a present item, a `Replace`, an effective `Clear` and an effective `ReplaceAll` with a non-empty input; then a `Clear` of an empty list and an empty `ReplaceAll` on an empty list
**Then** the stream fires once for each of the first six mutations, after that mutation's granular event and before its `Count` notification, if it has one
**And** the two no-op calls fire nothing on any stream
**And** the read-only facade delivers the same emissions, in the same order, as its source

> Spec: `21-collections.md` §3.1, §3.2, §3.3 and §3.6, ADR-0304.

### COL-083 — a batch fires the stream once at its outermost exit, and a failing subscriber skips no later step

**Given** an `ObservableList` with a recorder of the granular events, the collection-changed stream and the `Count` notification, and a stream subscriber that fails on its first emission
**When** a batch scope mutates the list three times and exits, a second batch scope that changes nothing exits, and then an `Add` is made
**Then** the stream fires once for the first batch, at its outermost exit, after the batch-exit `Reset` and before `Count`, and nothing fires on it inside the batch
**And** the second batch fires nothing on any stream
**And** the failing subscriber skips no later step: the `Count` notification and each later stream subscriber run once for the batch exit and once for the `Add`, and the failure is reported as chapter 21 §3.3 states

> Swift subscribers cannot fail (`21-collections.md` §3.3), so the Swift test covers the batch part only and says so in its comment.
> Spec: `21-collections.md` §3.3, §3.5 and §8, ADR-0220 and ADR-0304.

> Exemptions: Swift structural.

### COL-084 — a filtered view publishes a collection Reset after each recompute

**Given** a `FilteredCompositeVM` over a source of items, a `ScoredFilteredCompositeVM` with a scorer, and a recorder of the view's collection-changed stream and its `Changed` event, each logging in order
**When** a predicate change runs, then a source add, then a scored `RefreshScores`, then `SetCurrent` to another visible item, and then `Dispose` followed by `SetPredicate`
**Then** each of the first three recomputes publishes exactly one `Reset` on the collection-changed stream, before its `Changed`
**And** the `SetCurrent` publishes no `Reset`, and its `Changed` fires as before
**And** after `Dispose`, `SetPredicate` publishes nothing, and the collection-changed stream has completed

> Spec: `06-composite-vm.md` §9, `21-collections.md` §5.5, ADR-0305.

### COL-085 — a pager over a filtered view follows Visible

**Given** a `CompositeVM` of 10 items, a `FilteredCompositeVM` over it with a predicate that keeps all 10, a `PagedComposition` over the view with page size 3 and page index 3, and a source `Current` set to one of the items before the change
**When** the predicate changes so that 4 items are visible
**Then** `PageCount` is 2, `CurrentPageIndex` is 1, and `Items` is the last visible item
**And** the source composite's `Current` is unchanged
**And** after the view is disposed, an add to the source leaves `Items` unchanged

> Spec: `21-collections.md` §5.5 and §8, `06-composite-vm.md` §9, ADR-0305.

### COL-086 — a page command is enabled by its predicate and re-evaluates on each page change

**Given** a `PagedComposition` over 10 items with page size 3, its four page commands, and a recorder of each command's `CanExecuteChanged` event
**When** the pager moves to the last page, then to the first page, then changes `PageSize` to 4, then delivers a source change that leaves 4 items, then (C#, Python and TypeScript) runs `Refresh()` after an unobserved source change that leaves 2 items, and then is disposed
**Then** after each step, each command's `CanExecute` matches its predicate in chapter 21 §5.1: `CurrentPageIndex > 0` for the first and previous commands, and `CurrentPageIndex < PageCount - 1` for the next and last commands
**And** `CanExecuteChanged` fires at least once after each step that changes `CurrentPageIndex` or `PageCount`
**And** after `Dispose`, a read of each command returns a disposed command, and executing it changes no state and publishes nothing

> Spec: `21-collections.md` §5.1, §5.6 and §8, ADR-0308. In Swift and Rust, the source change is a `setSource(_:)` or `set_source` call (§5.2).

> Exemptions: Swift not-applicable, variant; Rust not-applicable, variant.

### COL-087 — Refresh re-reads an unobserved source, and a refresh after disposal changes nothing

**Given** a `PagedComposition` over a factory source of 10 items with page size 3 and page index 3, and a recorder of the `PageCount`, `CurrentPageIndex` and `Items` notifications
**When** the source shrinks to 4 items with no change signal, and then `Refresh()` runs (`refresh()` in Python and TypeScript)
**Then** `PageCount` is 2, `CurrentPageIndex` is 1, and `Items` is the last page of the shrunk source
**And** the notifications are `PageCount`, then `CurrentPageIndex`, then `Items`
**And** after `Dispose`, a further `Refresh()` changes no state and publishes nothing

> Spec: `21-collections.md` §5.2, §5.6 and §5.7, ADR-0308. In Swift and Rust, the same shrink is made in the stored copy with `setSource(_:)` or `set_source`, and the same notifications fire.

> Exemptions: Swift variant; Rust variant.

### COL-088 — change-set marks coalesce per key

**Given** an empty `ChangeSet`
**When** keys get these marks: a (added, changed), b (added, removed), c (removed, added), d (changed, removed), e (removed, changed), f (changed, added), then b (added)
**Then** `Count` is 6 and `Take()` returns `Added` [a, b], `Changed` [c, f] and `Removed` [d, e]

> Spec: `21-collections.md` §10.1 and §8, ADR-0309.

### COL-089 — `Take` returns the set's order and empties the set

**Given** a `ChangeSet` with keys marked changed in the order x, y, z, then x marked removed
**When** `Take()` runs twice
**Then** the first take returns `Changed` [y, z] and `Removed` [x], `IsEmpty` is then true, and the second take returns three empty lists

> Spec: `21-collections.md` §10.2 and §8, ADR-0309.

### COL-090 — `Pending` emits once per empty-to-non-empty mark

**Given** a subscriber to `Pending`
**When** keys 1, 2 and 1 are marked changed, `Take()` runs, and key 3 is marked changed
**Then** the subscriber saw two emissions, one at the first mark and one at the last
**And** a subscriber added after an emission receives no replay

> Spec: `21-collections.md` §10.3 and §8, ADR-0309.

### COL-091 — a mark made during a flush belongs to the next take

**Given** a `Pending` subscriber that calls `Take()` and records the result, and on its first call then marks key b changed
**When** key a is marked changed
**Then** the recorded takes are `Changed` [a], then `Changed` [b]

> Spec: `21-collections.md` §10.2 and §8, ADR-0309.

### COL-092 — disposal clears the set and completes `Pending`

**Given** a `ChangeSet` with one pending key and a `Pending` subscriber
**When** `Dispose()` runs twice and a key is then marked
**Then** `Pending` completed once and emitted nothing more, `Count` is 0, and `Take()` returns three empty lists

> Spec: `21-collections.md` §10.4 and §8, ADR-0309.

### COL-093 — a consumer wraps its own list in a read-only facade

**Given** a consumer-owned `ObservableList` that holds `"a"`
**When** the consumer constructs a `ReadOnlyObservableList` over it with the
public entry point of chapter 21 §3.7, subscribes to the facade's item-added
stream, and appends `"b"` to the list
**Then** the item-added stream emits once, with item `"b"` at index 1
**And** the facade's count is 2, and it lists `"a"` then `"b"`

> Spec: `21-collections.md` §3.7 and §8, ADR-0313.

### COL-094 — a failed fetch changes nothing and reaches the caller

**Given** a token pager with one loaded page and token `t1`
**When** the next fetch fails, through the load command and through the refresh
command
**Then** `Items`, `CurrentToken` and `HasMore` are unchanged, and the pager
publishes no message
**And** the failure reaches the command's error route: C#, Python and
TypeScript reject the awaited execute; Swift's throwing execute throws; Rust's
`execute_async()` joins `Err`, `execute()` sends it once to `error_stream()`,
and `refresh()` and `load_next()` return it
**And** a later successful load commits normally

> Spec: `21-collections.md` §6.2, ADR-0321.

### COL-095 — each selection-set operation emits once, and nothing when unchanged

**Given** an empty `SelectionSet` with a `Changed` subscriber
**When** these run in order: add a, add a, toggle b, toggle a, add range
[c, b, d], add range [c], replace [d, c, d], replace [d, c], retain keys other
than c, retain all keys, clear, clear
**Then** the subscriber received exactly [a], [a, b], [b], [b, c, d], [d, c],
[d] and []
**And** the two adds returned true and false, the toggles true and false, and
`Items`, `Count` and `Contains` show an empty set at the end

> Spec: `21-collections.md` §11.1, §11.2 and §8, ADR-0324.

### COL-096 — a change made during delivery reaches every subscriber in order

**Given** two `Changed` subscribers, the first of which adds key 2 when it
receives [1]
**When** key 1 is added
**Then** each subscriber received [1] and then [1, 2]

> Spec: `21-collections.md` §11.2 and §8, ADR-0324.

### COL-097 — disposal empties the set and completes `Changed`

**Given** a `SelectionSet` with a `Changed` subscriber, after key 1 is added
**When** `Dispose()` runs twice and key 2 is then added
**Then** `Changed` completed once and emitted nothing after [1], `Add`
returned false, and `Items` is empty and `Count` is 0

> Spec: `21-collections.md` §11.4 and §8, ADR-0324.

### COL-098 — a failing ChangeSet or SelectionSet subscriber does not stop the others

**Given** a `ChangeSet` with two `Pending` subscribers A then B, where A fails on its
first signal, and a `SelectionSet` with two `Changed` subscribers C then D, where C
fails on its first value
**When** key 1 is marked added, the set is taken, and key 2 is marked added
**And** key 1 is added to the selection set, then key 2
**Then** A and B each received two signals, and C and D each received two values
**And** C# and Python raised the first failure from the first mark and the first add,
after both subscribers ran, while TypeScript and Rust returned normally

A flavor whose subscribers cannot fail (Swift) asserts that every subscriber receives
each signal and value.

> Spec: `03-messages.md` §3.6, `21-collections.md` §10.3 and §11.2, ADR-0398.

> Exemptions: Swift structural.

### COL-099 — restore installs a saved prefix without a fetch

**Given** a token-paged composition that has loaded a page, and recorders on its
collection, property and command signals
**When** `Restore([x1, x2], "t2")` is called
**Then** `fetch_next` is not called, `Items` is `[x1, x2]`, `CurrentToken` is
`"t2"` and `HasMore` is true
**And** one `Reset` is published, then the `Items`, `CurrentToken` and `HasMore`
property notifications in that order, and then both commands re-signal
`CanExecuteChanged`; a second call with equal values publishes the same sequence
**And** the next load calls `fetch_next("t2")` and appends its page
**And** after `Restore([x1], null)`, `HasMore` is false and
`LoadMoreCommand.CanExecute` is false
**And** on an empty accumulator, `Restore([], "t5")` publishes that sequence
without the `Reset`, and the next load calls `fetch_next("t5")`
**And** a refresh compares its first page with the restored items, as `COL-065`
states for loaded items
**And** with auto-construct-on-add enabled, a restored component VM keeps its status
**And** in C#, Python and TypeScript, a collection that fails while it is copied
changes nothing and publishes nothing, and a load in flight still commits

> Spec: `21-collections.md` §6.2 and §8, ADR-0454.

### COL-100 — reset returns to the never-loaded state

**Given** a token-paged composition that has loaded its terminal page
**When** `Reset()` is called
**Then** `Items` is empty, `CurrentToken` is terminal/null, `HasMore` is true and
`LoadMoreCommand.CanExecute` is true
**And** one `Reset` is published, then the `Items`, `CurrentToken` and `HasMore`
property notifications in that order, and then both commands re-signal
`CanExecuteChanged`
**And** the next load calls `fetch_next(null)` and commits its page
**And** `Reset()` on a composition that never loaded publishes that sequence
without the `Reset`

> Spec: `21-collections.md` §6.2 and §8, ADR-0454.

### COL-101 — restore and reset supersede work in flight and are inert after disposal

**Given** a token-paged composition with items, a `cleanupItem` callback, and a load
or a refresh in flight whose fetch is held
**When** `Restore([x1], "t2")` is called, or in a second case `Reset()`, and then the
fetch returns a page or fails
**Then** `Items`, `CurrentToken` and `HasMore` keep the values that the call set, and
the composition publishes nothing after the steps of the call
**And** the superseded command stays in flight until its fetch ends, and a failed
fetch takes the failure route that `COL-094` states
**And** the callback receives each displaced item once, after the re-signal step, and
then each item of the superseded page once
**And** a call from inside `fetch_next` supersedes the load that runs it
**And** a call from inside a notification of another `Restore` commits, and its state
stands
**And** after `dispose()`, both calls change nothing and publish nothing, and the
callback receives each item given to `Restore` once

> Spec: `21-collections.md` §6.2 and §8, ADR-0454.

### COL-102 — a superseded load or refresh that fails reaches its own command

**Given** a token pager with one item and a token
**And** a load in flight whose fetch is held, or in a second case a refresh
**When** the other operation runs and commits, and then the held fetch fails
**Then** the command of the superseded run is in flight until its fetch ends
**And** its error route receives the failure once, and the error route of the other
command receives nothing
**And** `Items`, `CurrentToken` and `HasMore` keep the result of the newer run, and
the pager publishes nothing for the older one

> Spec: `21-collections.md` §6.2, ADR-0476.

## 25. HIER — HierarchicalVM (chapter 18) — spec v2.1

### HIER-001 — Recursive generic constraint compiles

**Given** a concrete subclass `MyNode : HierarchicalVM<MyModel, MyNode>`
(using per-flavor recursive-constraint idiom per ADR-0028 §3 item 2)
**When** the type is instantiated with a model and a children factory
**Then** it compiles and constructs without generic-bound errors
**And** per-flavor idiomatic naming applies (C#/Python/TypeScript/Swift/Rust conventions per ADR-0006)
**And** Rust, which has no subclassing, binds a consumer node-data type `N` in
`HierarchicalVm<M, N>` (ADR-0202): in a three-level tree, the nodes that
`children()`, `parent()` and `path()` return expose their `N` through
`node_data()`, with no downcast and no side table

> Exemptions: Rust variant.

### HIER-002 — `Parent` is null for root, non-null for non-root

**Given** a root node and one child node attached to it
**When** `Parent` is read on each node
**Then** the root's `Parent` is null
**And** the child's `Parent` is a reference to the root node

### HIER-003 — `Depth` derivation

**Given** a tree with root, a child at depth 1, and a grandchild at depth 2
**When** `Depth` is read on each node
**Then** the root's `Depth` is 0
**And** the child's `Depth` is 1
**And** the grandchild's `Depth` is 2

### HIER-004 — `Path` materialization and cache identity

**Given** a three-level tree (root → child → grandchild)
**When** `Path` is read on the grandchild
**Then** the returned sequence is `[root, child, grandchild]` (root-first)
**And** a second read of `Path` without any structural change returns an
identical (identity-equal in the same materialization window) sequence
**And** after the grandchild is reparented, the next read of `Path` returns
the updated sequence

### HIER-005 — `IsLeaf` and `IsRoot` derivation

**Given** a root node with two children, where each child has no children
**When** `IsRoot` and `IsLeaf` are read on each node
**Then** the root's `IsRoot` is true and `IsLeaf` is false
**And** each child's `IsRoot` is false and `IsLeaf` is true

### HIER-006 — `IsFirst` and `IsLast` position predicates

**Given** a parent with three children: A (index 0), B (index 1), C (index 2)
**When** `IsFirst` and `IsLast` are read on each child
**Then** A's `IsFirst` is true and `IsLast` is false
**And** B's `IsFirst` is false and `IsLast` is false
**And** C's `IsFirst` is false and `IsLast` is true
**And** for the root node, both `IsFirst` and `IsLast` are false

### HIER-007 — Default lazy child loading

**Given** a node constructed with the default (lazy) mode
**And** a children factory delegate that records whether it was invoked
**When** the node is constructed and `Children` has NOT been accessed yet
**Then** the children factory delegate has NOT been invoked
**When** `Children` is accessed for the first time
**Then** the children factory delegate IS invoked exactly once

### HIER-008 — Eager child loading via constructor option

**Given** a tree in which every node has the eager option: `eagerChildren=true` (C# / TS) / `eager_children=True` (Python) / `eagerChildren: true` (Swift) constructor option, or the Rust builder method `eager_children(true)`
**And** a children factory delegate that records invocations per node
**When** the root node's `construct()` completes
**Then** the children factory has been invoked for every node in the tree
**And** all descendants are materialized without any explicit `Children` access

### HIER-009 — Depth-first construction order (eager mode)

**Given** a two-level eager tree: root with child A; A with child AA
**And** a recorder observing `ConstructionStatus == Constructed` transitions
**When** the root is constructed
**Then** AA transitions to `Constructed` before A
**And** A transitions to `Constructed` before root
**And** root transitions to `Constructed` last

### HIER-010 — `PropertyChangedMessage` on `Parent` change

**Given** a node with a message hub subscriber recording `PropertyChangedMessage`
**When** the node's `Parent` reference changes (e.g., it is reparented)
**Then** a `PropertyChangedMessage` is published on the hub whose `PropertyName`
is `"HierarchicalParent"` in C# and `"parent"` in Python, TypeScript, Swift and
Rust

### HIER-011 — `TreeStructureChangedMessage` on structural mutations

**Given** a parent node with a message hub subscriber recording
`TreeStructureChangedMessage`
**When** a child is added to the parent
**Then** a `TreeStructureChangedMessage` with `Change == Added` is published
with `Source == parent`, `Affected == child` and `Index` equal to the child's new
index
**When** a child is removed from the parent
**Then** a `TreeStructureChangedMessage` with `Change == Removed` is published
with `Index` equal to the child's old index
**When** `RemoveChild` is called with a node that is not a child of the parent
**Then** no `TreeStructureChangedMessage` is published and `Children` does not
change
**When** a child is reparented to a different parent
**Then** a `TreeStructureChangedMessage` with `Change == Reparented` is published
with `Index == -1`

### HIER-012 — `walk_expanded` honors lazy boundaries via `ExpandableState`

**Given** a two-level tree (a root with leaf children) where the root has `ExpandableState` composed
**And** the root's `IsExpanded` is false
**When** `walk_expanded(root)` is called
**Then** only the root is yielded; its children are NOT traversed
**When** the root is expanded (IsExpanded set to true) and `walk_expanded` is called again
**Then** the root and its direct children are yielded
**And** `HierarchicalVM` does NOT auto-implement `IExpandable` (per ADR-0028 §3.6)

### HIER-013 — Composition with `SearchableState` filters materialized portion

**Given** a tree with several leaf nodes whose models have a `Name` property
**And** a `SearchableState` composed on the tree VM with a name-matching predicate
**When** a search term is set that matches only a subset of leaves
**Then** the filtered view returned by `SearchableState` contains only matching nodes
**And** un-materialized children (lazy nodes not yet accessed) are not included in results

### HIER-014 — Composition with `ModeledCrudCommands` mutates the tree

**Given** a parent node composed with `ModeledCrudCommands` targeting its `Children`
**When** `CreateNewCommand` is executed with a new model
**Then** a new child VM is added to the parent's `Children`
**And** a `TreeStructureChangedMessage` with `Change == Added` is published
**When** `DeleteCurrentCommand` is executed on an existing child
**Then** the child is removed from `Children`
**And** a `TreeStructureChangedMessage` with `Change == Removed` is published

### HIER-015 — `HierarchicalVMBuilder<M, VM>.Build()` validates required fields

**Given** a `HierarchicalVMBuilder<M, VM>` configured with `Model(m)` and
`ChildrenFactory(f)` but no `Services(hub, dispatcher)` call
**When** `.Build()` is called
**Then** a `BuilderValidationError` / `BuilderValidationException` is raised
**And** the exception message identifies `Services` (or the flavor-idiomatic name)

**Given** a builder configured with `ChildrenFactory(f)` + `Services(hub, dispatcher)`
but no `Model`
**When** `.Build()` is called
**Then** the exception message identifies `Model`

**Given** a builder configured with `Model(m)` + `Services(hub, dispatcher)` but no
`ChildrenFactory`
**When** `.Build()` is called
**Then** the exception message identifies `ChildrenFactory`

**Given** a builder configured with `Model(m)` + `ChildrenFactory(f)` +
`Services(hub, dispatcher)` but no VM factory, in a flavor that has one (C#,
Python, TypeScript, Swift)
**When** `.Build()` is called
**Then** the exception message identifies the VM factory

> Exemptions: Rust not-applicable.

### HIER-016 — `HierarchicalVMBuilder<M, VM>` repeated identical Build calls

**Given** a `HierarchicalVMBuilder<M, VM>` `b` fully configured with `Model(m0)`,
`ChildrenFactory(f)`, `Services(hub, dispatcher)`, `Hint("h")`, `EagerChildren(true)`
**When** `nodeA = b.Build()` and `nodeB = b.Build()` are called
**Then** `nodeA` and `nodeB` are different instances
**And** `nodeA.Model == nodeB.Model == m0`, `nodeA.Hint == nodeB.Hint == "h"`
**And** the construction of `nodeA` and of `nodeB` materializes that node's children (per `EagerChildren`)

### HIER-017 — `HierarchicalVMBuilder<M, VM>` field defaults applied when not set

**Given** a `HierarchicalVMBuilder<M, VM>` configured with only the required fields
(`Model`, `ChildrenFactory`, `Services`)
**When** `.Build()` is called
**Then** `node.Hint == ""`, `node.Name == typeof(TVM).Name` (or its
flavor-idiomatic equivalent), and `node.Children` is materialized **lazily** on first
access (the default for `EagerChildren = false`)

### HIER-018 — Hierarchy mutators reject cycles and transfer atomically — spec v3.20.1

**Given** a hierarchy `root → mid → leaf`
**When** `leaf.ReparentChild(root)` is called (reparenting an ancestor under its own
descendant) or `node.ReparentChild(node)` is called (self-reparenting)
**Then** the flavor's standard invalid-operation error is raised
(`InvalidOperationException` / `ValueError` / `Error`)
**And** the tree structure is unchanged (`Parent`, `Depth`, and `Path` of every node
are as before)
**And** no `TreeStructureChangedMessage` is published

**When** the equivalent cycle is attempted through `AddChild`
**Then** it is rejected through the flavor's idiomatic failure channel with the
same no-mutation and no-message guarantees.

**When** `newParent.AddChild(child)` is called for a child owned by `oldParent`
**Then** the child is removed from `oldParent` by identity, appended once to
`newParent`, and its parent/path state points only to `newParent`
**And** one `Reparented` message is published by `newParent`

### HIER-019 — `InvalidateChildren` reloads on next access

**Given** a `HierarchicalVM` node whose `Children` have already been materialized
**When** `InvalidateChildren` is called
**And** `Children` is accessed again
**Then** the children factory is invoked again
**And** the new child list replaces the previous cache

### HIER-020 — `InvalidateChildren` on an unmaterialized node is a no-op

**Given** a `HierarchicalVM` node whose `Children` have not been materialized
**When** `InvalidateChildren` is called
**Then** the children factory is not invoked
**And** the next `Children` access still performs the first materialization

### HIER-021 — `InvalidateSubtree` invalidates materialized descendants

**Given** a materialized hierarchy with at least one materialized descendant
**When** `InvalidateSubtree` is called on the root
**Then** the root's cached child list is dropped
**And** every materialized descendant's cached child list is also dropped
**And** subsequent `Children` access re-invokes the relevant factories

### HIER-022 — Child-cache invalidation publishes property changed

**Given** a materialized `HierarchicalVM` node with a hub subscriber
**When** `InvalidateChildren` is called
**Then** a `PropertyChangedMessage` is published for the children property
**And** no `TreeStructureChangedMessage` is required for the cache refresh

### HIER-023 — Batch attachment reaches a stable child-before-parent fixpoint

**Given** an empty hierarchy root and a batch ordered `grandchild, sibling B, sibling A, parent`, where each item carries consumer-selected key and parent key
**When** the batch is attached
**Then** all four items are added without throwing
**And** the parent is below the root, both siblings are below the parent in
input order `B, A`, and the grandchild is below A
**And** existing parent, path, and structure-message invariants apply

### HIER-024 — Root sentinel attaches multiple root items in stable order

**Given** two batch items whose parent selector returns the flavor's root
sentinel (`null` / `None` or C# `BatchParentKey<TKey>.Root`)
**When** the batch is attached through any node in the hierarchy
**Then** both items become direct children of the structural root in input order

### HIER-025 — Batch keys deduplicate without replacement

**Given** same-key conflicts against a materialized node, within one batch, and
in a repeated later batch
**When** each batch is attached
**Then** the first authoritative node remains attached and identity-equal
**And** each conflict appears in `Duplicates` with
`DuplicateExistingKey` or `DuplicateBatchKey`
**And** no conflict throws, replaces a VM, or aborts later batch items

### HIER-026 — Parked orphan resolves across batches

**Given** a child whose selected parent key is not materialized
**When** it is attached with `onMissingParent = park`
**Then** it is returned as an orphan and the root's parked count increments
**When** a later batch supplies that parent
**Then** the parked child is retried before new input, attaches below the
parent, and is removed from parked state

### HIER-027 — Reject policy does not retain an orphan

**Given** a child whose selected parent key is not materialized
**When** it is attached with `onMissingParent = reject`
**Then** it is returned as an orphan with `MissingParent`
**And** it is not retained or attached when an unrelated later batch supplies
the parent

### HIER-028 — Parent-key cycles are terminal non-throwing rejections

**Given** two or more active items whose selected parent keys form a cycle
**When** the batch reaches its fixpoint
**Then** every item whose unresolved chain enters that cycle receives `Cycle`
**And** those items are neither attached, reported as missing-parent orphans,
nor parked

### HIER-029 — Batch rejection is typed and structurally atomic

**Given** an item already attached outside the target tree and a selector or
underlying attachment that fails
**When** batch attachment processes those items
**Then** it returns `AlreadyAttached`, `SelectorFailed`, or `AttachmentFailed`
as applicable instead of throwing the batch
**And** every non-added item has exactly one typed rejection
**And** an existing or partially-started parent/child link is unchanged or
rolled back before return

### HIER-030 — Root disposal clears parked batch state

**Given** a structural root with one or more parked missing-parent items
**When** the root is disposed
**Then** its parked count becomes zero
**And** repeated disposal remains safe under the general disposal invariant

### HIER-031 — Child-factory hydration is structurally atomic

**Given** a lazy or eager child factory result snapshot
**When** the snapshot contains a null-like entry, duplicate object identity,
this node or an ancestor, or any node whose parent is already non-null
**Then** the complete snapshot is rejected before any parent, path, cache, or
message mutation
**And** a later access can retry the factory
**When** every returned node is distinct, detached, and acyclic
**Then** the nodes are attached silently in factory order and cached

### HIER-032 — Child-factory structural re-entry is rejected atomically

**Given** an unmaterialized node whose child factory performs a structural
operation on that same node
**When** the operation adds, removes, reparents, batch-attaches, or invalidates
children or the subtree
**Then** the complete hydration attempt is rejected before topology, cache,
path, or message mutation
**And** a later access retries the factory and can succeed

### HIER-033 — `TreeSelection` selects a member and publishes each change once

**Given** a root with a materialized child `A`, a materialized grandchild
`AA`, a `TreeSelection` on the root, and a `CurrentChanged` subscriber
**When** `Select(AA)` is called, then `Select(AA)` again, then `Clear()` twice
**Then** `CanSelect` is true for the root, `A` and `AA` before the calls
**And** `Current` is `AA` after the first call and null after the first clear
**And** the subscriber receives exactly `AA`, then null
**And** the repeated select and the repeated clear publish nothing
**And** when a first subscriber calls `Select(A)` while it receives `AA`, a
second subscriber receives `AA` before `A`, and `Current` is `A`

### HIER-034 — `TreeSelection` rejects a node outside the materialized tree

**Given** a `TreeSelection` on a root whose `Current` is the member `A`
**And** a detached node, a node of another tree, and a disposed member
**When** `Select` is called with each of them
**Then** `CanSelect` is false for each of them
**And** each call raises the flavor's invalid-operation error (Swift
`TreeSelectionError.notInTree`, Rust `VmxError::InvalidArgument`)
**And** `Current` is still `A`, and `CurrentChanged` publishes nothing
**And** `CanSelect` and `Select` never invoke a children factory

### HIER-035 — Removing the current node or an ancestor clears the selection

**Given** a `TreeSelection` whose `Current` is the grandchild `AA` under `A`
**When** `RemoveChild(A)` is called on the root
**Then** `Current` is null and `CurrentChanged` publishes null once
**And** the same holds when the current node itself is removed from its parent

### HIER-036 — A transfer out clears the selection; a move inside keeps it

**Given** a `TreeSelection` whose `Current` is the grandchild `AA` under `A`
**And** a second tree whose root publishes on a different hub
**When** `A` moves under the root's other child `B`
**Then** `Current` is still `AA` and `CurrentChanged` publishes nothing
**When** the second tree's root then adds `A`
**Then** `Current` is null and `CurrentChanged` publishes null once

### HIER-037 — Invalidating an ancestor clears the selection

**Given** a `TreeSelection` whose `Current` is the grandchild `AA` under `A`
**When** `InvalidateChildren` is called on `A`
**Then** `Current` is null and `CurrentChanged` publishes null once
**And** `AA` stays live with a null parent, and `CanSelect(AA)` is false

### HIER-038 — Disposing the current node or an ancestor clears the selection

**Given** a `TreeSelection` whose `Current` is the grandchild `AA` under `A`
**When** `A` is disposed
**Then** `Current` is null and `CurrentChanged` publishes null once
**And** `CanSelect(AA)` is false while `A` stays in the tree
**And** the same holds when the current node itself is disposed

### HIER-039 — Selection does not navigate

**Given** a lazy root whose materialized child `A` has never materialized its
own children, a hub subscriber, and a `TreeSelection` on the root
**When** `Select(A)` is called
**Then** `A`'s children factory is not invoked
**And** the status, parent and `IsCurrent` of every node are unchanged
**And** the hub receives no message from the selection

### HIER-040 — A disposed `TreeSelection` is inert

**Given** a `TreeSelection` whose `Current` is the member `AA`, with a
`CurrentChanged` subscriber
**When** the selection is disposed
**Then** `CurrentChanged` completes without publishing a value
**And** `Current` is null and `CanSelect` is false for every node
**And** later `Select`, `Clear` and tree changes do nothing and do not raise
**And** a second `Dispose` does nothing

### HIER-041 — A disposed node refuses structural calls

**Given** a constructed root `r` with children `a` and `b`, a child `aa` of
`a`, every child list materialized, a detached node `d`, and a recorder of
`TreeStructureChangedMessage` and `PropertyChangedMessage` on the hub
**When** `a` is disposed, and then `a.AddChild(d)`, `a.RemoveChild(aa)`,
`a.ReparentChild(d)`, `a.AddChild(aa)`, `a.RemoveChild(d)`,
`a.InvalidateChildren()`, `a.InvalidateSubtree()` and `a.AttachMany([d])` are
called
**Then** each call refuses on the flavor's channel of chapter 18 §7.1, also the
calls that would do nothing
**And** `a.Children` is `[aa]`, `aa.Parent` is `a`, `d.Parent` is null, and the
recorder holds no message after the dispose
**When** `b.AddChild(aa)` and `b.ReparentChild(aa)` are called
**Then** each call refuses, `aa` stays in `a`, and `b.Children` is unchanged
**When** `r.AttachMany` receives `d` with `a`'s key as its parent key
**Then** `d` gets an `AttachmentFailed` rejection, is not an orphan, and is not
parked
**When** `r.InvalidateSubtree()` is called
**Then** `aa` and `r` drop their caches, `a` still holds `[aa]`, and the
recorder holds no `Children` change from `a`

**Given** a fresh tree whose root is disposed and whose child `c` is live
**When** `c.AttachMany` receives an item with a missing parent key under `park`
**Then** the call refuses and the root's parked count stays zero

> Spec: `18-hierarchical-vm.md §7.1`, ADR-0190.

### HIER-042 — An attached candidate's materialized subtree joins the batch index

**Given** an empty hierarchy root, a detached node `p` with key `"p"` and root
parent key, and its materialized child `c` with key `"c"`
**And** a detached node `x` with key `"x"` and parent key `"c"`
**When** the batch `[p, x]` is attached
**Then** `Added` is `[p, x]`, `x` is a child of `c`, and the result has no
rejection and no orphan
**Given** a detached node `q` whose materialized child `d` has key `"d"`
**And** `q`'s parent key is `"d"`
**When** `q` is attached with `onMissingParent = park`
**Then** `q` is rejected as `Cycle`, is not an orphan, and is not parked
**And** reading the subtree keys invokes no children factory

### HIER-043 — A descendant key collision rejects the candidate

**Given** a hierarchy root with a materialized child whose key is `"c"`
**And** a detached node `p` whose materialized child has key `"c"`
**When** the batch `[p]` is attached
**Then** `p` is in `Duplicates` with `DuplicateExistingKey`, is not attached,
and keeps its child
**Given** an empty hierarchy root, a detached node `p` whose materialized child
`c` has key `"c"`, and a detached node `c2` with key `"c"` and parent key `"p"`
**When** the batch `[p, c2]` is attached
**Then** `p` is added and `c2` is in `Duplicates` with `DuplicateBatchKey`
**And** `p` has the one child `c`
**When** the batch `[c2, p]` is attached to a fresh root and fresh nodes
**Then** `c2` stays unresolved as an orphan, and `p` is in `Duplicates` with
`DuplicateBatchKey`
**Given** an empty hierarchy root and a detached node `p` whose materialized
child `c` has key `"c"`
**When** the batch `[p, c]` is attached, and the batch `[c, p]` is attached to
a fresh root and fresh nodes
**Then** in both batches `p` is added, `c` is rejected as `AlreadyAttached` and
stays a child of `p`, and `Duplicates` is empty
**Given** an empty hierarchy root and a detached node `p` whose two materialized
children both have key `"d"`
**When** the batch `[p]` is attached
**Then** `p` is in `Duplicates` with `DuplicateBatchKey`, is not attached, and
keeps both children
**Given** an empty hierarchy root and a node `p` parked with a missing parent
**And** a child `b`, whose `keyOf` fails, then added to `p`
**When** an empty batch is attached
**Then** `p` is rejected as `SelectorFailed`, is not in `Duplicates`, and the
parked count stays 1

### HIER-044 — Factory children that `AddChild` materializes do not join the index

**Given** a hierarchy root with a materialized child `L` whose children are not
yet materialized
**And** `L`'s children factory returns one child `f` with key `"f"`
**When** the batch `[y, z]` is attached with `onMissingParent = park`, where
`y` has parent key `"L"` and `z` has parent key `"f"`
**Then** `y` is added below `L`, after `f`
**And** `z` is an orphan with `MissingParent` and the parked count is 1
**When** an empty batch is then attached
**Then** `z` is added below `f` and the parked count is 0

### HIER-045 — Eager construction skips a disposed child

**Given** an eager root with children `a` and `b`, and the root is constructed
**When** `a` is disposed, the root is destructed, and `b` is destructed
**And** the root's `construct()` and then its `reconstruct()` run
**Then** neither call throws, the root is `Constructed`, `b` is `Constructed`, and `a` stays `Disposed`
**And** no construction-status change is published for `a` after it was disposed

### HIER-046 — A failing `TreeSelection` subscriber stops no other subscriber

**Given** a `TreeSelection` on a tree root → A → AA with two `CurrentChanged`
subscribers, F then L, where F records each value and then fails
**When** A is selected, the selection is cleared, AA is selected, and A is
removed from the root
**Then** F and L each record A, null, AA, null, once each, and `Current` is null
**And** C# and Python rethrow F's failure from each `Select` and `Clear`
**And** TypeScript reports it through rxjs, Rust catches the panic, and each
call returns normally
**And** the removal returns normally in every flavor
**And** in C#, Python, TypeScript and Rust, a completion observer that fails
does not stop a later one when the helper is disposed, and C# and Python rethrow
that failure from `Dispose`
**And** Swift, whose `CurrentChanged` has the failure type `Never`, asserts
that structure and the delivery to both subscribers

> Spec: `18-hierarchical-vm.md` §10.3, `03-messages.md` §3.6, ADR-0191, ADR-0277.

> Exemptions: Swift structural.

### HIER-047 — A root that gains a parent hands its parked items to the new structural root

**Given** detached root `A` that parked `X` (parent key `P`) and root `R`
**When** `R.AddChild(A)`
**Then** `R.ParkedAttachCount == 1` and `A.ParkedAttachCount == 1`, the one parked list
**And** a later batch on `R` with `P` attaches `X` under `P`
**And** the same holds for `ReparentChild`
**Given** `R` a child of `A`
**When** `R.AddChild(A)` fails with a cycle (`HIER-018`)
**Then** both counts are unchanged

> Spec: `18-hierarchical-vm.md` §6, ADR-0281.

### HIER-048 — A resent parked instance is reported once

**Given** a batch `[X]` that parked `X`
**When** a batch `[P, X]` sends the same `X` instance
**Then** `Added == [P, X]`, and `Duplicates` and `Rejections` are empty
**And** a different instance with the key of `X` in that batch is a `DuplicateBatchKey`
duplicate

> Spec: `18-hierarchical-vm.md` §6, ADR-0281.

### HIER-049 — Structure messages follow the order of the tree changes

**Given** a root and a moved child whose `Parent` subscriber makes a structural call during the call's `Parent` message
**When** the subscriber (a) removes the child during `AddChild`, (b) adds a node during `RemoveChild`, (c) adds a node to the receiver during `ReparentChild`, or (d) runs case (a) with the child on a second hub
**Then** a mirror that applies the receiver's structure messages in hub order (`Added` inserts at `Index`, `Removed` deletes at `Index`, `Reparented` appends) equals `Children` after each call
**And** each call sent one structure message and one `Parent` message

> Normatively defined in `18-hierarchical-vm.md` §7. See ADR-0284.

### HIER-050 — The materialized check reports whether a node holds a child cache

**Given** a lazy node whose children factory counts its calls
**When** the check is read before any `Children` read
**Then** it reports false, and the factory count is 0
**When** `Children` is read, and then `InvalidateChildren` is called
**Then** the check reports true after the read, with the factory count at 1, and
it reports false after the invalidation
**Given** an eager node
**When** its `construct()` runs
**Then** the check reports true
**Given** a lazy node whose factory returns two children with the same identity
**When** a `Children` read is rejected for that duplicate
**Then** the check reports false, and a later `Children` read calls the factory again

> Spec: `18-hierarchical-vm.md` §4 and §4.1, ADR-0337.

### HIER-051 — The materialized subtree lists loaded nodes and calls no factory

**Given** a root `R` whose child `A` is materialized with children `AA` and `AB`,
and whose child `B` is not materialized and has a counting children factory
**When** `R.MaterializedSubtree()` is read while the hub records each message
**Then** the list is `R`, `A`, `AA`, `AB`, `B`, the factory count of `B` stays 0,
and no message is published
**When** `A.InvalidateChildren()` is called, and `R.MaterializedSubtree()` is read again
**Then** the list is `R`, `A`, `B`
**Given** a list `L` that `R.MaterializedSubtree()` returned while `R` held `A` and `B`
**When** `R.RemoveChild(B)` runs
**Then** `L` still holds `R`, `A` and `B`, and a new read does not hold `B`
**Given** a disposed root `R` with a materialized child `A`
**When** `R.MaterializedSubtree()` and `R.IsChildrenMaterialized` are read
**Then** the list starts with `R` and holds its materialized descendants, disposed
ones included, and neither read throws

> Spec: `18-hierarchical-vm.md` §4.1 and §9, ADR-0337.

### HIER-052 — A tree node can also be a composite child and its `Current`

**Given** a tree `root` with child `a`, both materialized, and a constructed `CompositeVM` `favorites`
**And** `a.CanSelect()` is `false` while only the tree holds `a`
**When** `favorites.Add(a)`, `a.Construct()` and `a.Select()` run
**Then** `favorites.Current` is `a`, `a.IsCurrent` is `true`, and `a`'s tree parent is `root`
**When** `favorites.Remove(a)` runs
**Then** `favorites.Current` is null, `a.IsCurrent` is `false`, `a` is not `Disposed`, and `root.Children` still contains `a` with tree parent `root`
**When** `favorites.Add(a)` and `favorites.Dispose()` run
**Then** `a` is `Disposed`, and `root.Children` still contains `a` with tree parent `root`

> Spec: `18-hierarchical-vm.md` §10, ADR-0401. Rust refuses `favorites.Add(a)`
> with `InconsistentParent`, and `a` keeps its tree parent (ADR-0009 §2.46).

> Exemptions: Rust structural.

### HIER-053 — A node reports the Component view-model type

**Given** a `HierarchicalVM` node whose class declares no `Type`
**When** its `Type` is read
**Then** it is `Component`

> Spec: `18-hierarchical-vm.md` §2, ADR-0465.

## 26. DIA — IDialogService (chapter 19) — spec v2.1

### DIA-001 — `PickFileToOpen` contract

**Given** an `IDialogService` implementation
**And** an optional `FileFilter` with description and extensions, and an optional title
**When** `PickFileToOpen(filter, title)` is called
**Then** it returns an awaitable that resolves to either a non-null path string (user
selected a file) or `null` (user cancelled or no file was chosen)
**And** all parameters are optional (calling with no arguments is valid)

### DIA-002 — `PickFileToSave` contract

**Given** an `IDialogService` implementation
**And** optional `FileFilter`, optional title, and optional `suggestedName`
**When** `PickFileToSave(filter, title, suggestedName)` is called
**Then** it returns an awaitable that resolves to either a non-null path string (user
confirmed a save path) or `null` on cancel
**And** all parameters are optional (calling with no arguments is valid)

### DIA-003 — `Confirm` contract

**Given** an `IDialogService` implementation
**And** a non-null message string and an optional title
**When** `Confirm(message, title)` is called
**Then** it returns an awaitable that resolves to `true` when the user confirms
**And** resolves to `false` when the user cancels or dismisses the prompt
**And** the title parameter is optional (calling with only message is valid)

### DIA-004 — `Notify` contract

**Given** an `IDialogService` implementation
**And** a non-null message string, an optional title, and an optional severity
**When** `Notify(message, title, severity)` is called with severity in
`{Info, Warning, Error}`
**Then** it returns an awaitable that completes without error
**And** severity defaults to `Info` when not supplied
**And** all optional parameters may be omitted

### DIA-005 — `NullDialogService` null-object behavior

**Given** a `NullDialogService` instance (per ADR-0017)
**When** `PickFileToOpen()` is awaited
**Then** the result is `null`
**When** `PickFileToSave()` is awaited
**Then** the result is `null`
**When** `Confirm("any message")` is awaited
**Then** the result is `false`
**When** `Notify("any message")` is awaited
**Then** the awaitable completes without error and without side-effects

### DIA-006 — Reentrancy is implementation-defined

**Given** a queueing `IDialogService` implementation that serialises concurrent calls
**When** two `Confirm` calls are made concurrently
**Then** both awaitables eventually resolve with valid values (`true` or `false`)
**And** neither call raises an exception due to reentrancy

**Given** an immediate-rejecting `IDialogService` implementation
**When** a second `Confirm` call is made while the first is still pending
**Then** the second call resolves immediately with `false` (safe default)
**And** no exception is raised
**And** the first call continues to completion unaffected

### DIA-007 — Cancellation completes with safe default, does not throw

The `IDialogService` contract does not include a cancellation parameter; this
scenario applies to implementations that opt into a cancellation channel
(e.g., a custom subtype that adds a `CancellationToken` / `AbortSignal`
overload, or a host that disposes the awaiting context).

**Given** an opt-in cancellable dialog implementation
**And** a cancellation signal that fires before or during the dialog
**When** the file-pick await is cancelled
**Then** the awaitable completes with `null` (no file chosen)
**And** no cancellation exception is raised by the awaitable itself
**When** the confirm await is cancelled
**Then** the awaitable completes with `false`
**And** no cancellation exception is raised
**When** a modal presentation is cancelled before the modal is dismissed
**Then** the awaitable completes with the modal's cancellation result
**And** no cancellation exception is raised

### DIA-008 — `ConfirmationDecoratorCommand` integration

**Given** an `ICommand` inner command
**And** an `IDialogService` instance
**When** `innerCommand.Confirm(() => dialogService.Confirm("Proceed?"))` is called
(or the fluent `innerCommand.Confirm(dialogService, "Proceed?")` overload)
**Then** the result is a valid `ICommand` whose `CanExecute` delegates to the inner
command and whose `Execute` first awaits the dialog's `Confirm` result
**And** the inner command is only executed when `Confirm` returns `true`
**And** the inner command is NOT executed when `Confirm` returns `false`

### DIA-009 — VM-backed modal presentation returns the modal result

**Given** a modal VM with a cancellation result
**And** a modal-capable dialog service whose host chooses result `r`
**When** `Present(modal)` is awaited
**Then** the awaitable resolves to `r`
**And** the modal's `Result` is `r`

### DIA-010 — Null modal presentation resolves with cancellation result

**Given** a `NullDialogService`
**And** an undismissed modal VM with cancellation result `c`
**When** `Present(modal)` is awaited
**Then** the awaitable resolves to `c`
**And** the modal is dismissed with result `c`
**And** when the modal was already dismissed with result `r`, the awaitable
resolves to `r` and the modal keeps `r` (first result wins, DIA-012)

### DIA-011 — Modal disposal completes with cancellation result

**Given** a modal VM with cancellation result `c`
**When** the modal is disposed before a host result is chosen
**Then** the modal's completion awaitable resolves to `c`
**And** the modal is dismissed

### DIA-012 — Modal dismissal is idempotent

**Given** a modal VM
**When** `Dismiss(first)` is called
**And** `Dismiss(second)` is called later
**Then** the modal completion resolves to `first`
**And** the stored result remains `first`

### DIA-013 — Existing dialog methods remain source-compatible

**Given** a `NullDialogService` consumed through the existing dialog-service surface
**When** `PickFileToOpen`, `PickFileToSave`, `Confirm`, and `Notify` are called
**Then** they retain their existing names, parameters, and null-object return values

### DIA-014 — The dismissal signal fires inside Dismiss — spec v3.30.0

**Given** a modal VM with a subscriber on its dismissal signal
**When** `Dismiss(r)` is called
**Then** the subscriber receives `r` once, before `Dismiss` returns
**And** during delivery `IsDismissed` is true and `Result` is `r`
**And** the dismissal signal completes
**And** a later `Dismiss` or `Dispose` delivers nothing
**And** `Dispose` on an undismissed modal delivers `CancellationResult`

### DIA-015 — Late and failing dismissal subscribers — spec v3.30.0

**Given** a dismissed modal VM with result `r`
**When** a subscriber joins the dismissal signal
**Then** it receives `r` at once, then completion
**And** with two subscribers before the dismissal, where the first fails, the second still receives `r` and `Dismiss` returns normally (Swift: subscribers cannot fail)

> Exemptions: Swift structural.

## 27. FORM — FormVM (chapter 20) — spec v2.1

### FORM-001 — Snapshot captured at construct

**Given** a `FormVM<TM>` constructed with an initial model `m0` and a no-op persister
**When** `Snapshot` and `Model` are read immediately after construction
**Then** `Snapshot == m0` (structurally equal to the initial value)
**And** `Model == m0`
**And** `IsDirty == false`

### FORM-002 — Model mutation reflected in `IsDirty`

**Given** a `FormVM<TM>` with initial model `m0`
**When** `Model` is updated to a structurally different value `m1`
**Then** `IsDirty == true`
**And** `Model` equals `m1`
**And** `Snapshot` still equals `m0` (unchanged)

### FORM-003 — `IsDirty` derivation via structural inequality

**Given** a `FormVM<TM>` with initial model `m0`
**When** `Model` is updated to a value `m1` that is structurally equal to `m0`
(same fields/values, different object reference if applicable)
**Then** `IsDirty == false` (equal values are not dirty)
**When** `Model` is updated to a value `m2` that differs from `m0` in at least one field
**Then** `IsDirty == true`

**Note** (v3, ADR-0048/ADR-0077; supersedes the ADR-0037 caveat): structural
equality is evaluated by each flavor's chapter 20 §4 mechanism — `object.Equals`
(C#), `__eq__` (Python), TypeScript's default structural deep-equal, Swift's
`==` for `Equatable` models (with injectable `equals` for custom semantics),
and Rust's `PartialEq`.
The pre-v3 TypeScript `JSON.stringify` comparison was key-order sensitive and
crashed on `BigInt`/circular models; the v3 default deep-equal is order-insensitive
and handles `Date`/`Map`/`Set`/`BigInt`/circular references. TypeScript binary
buffers and views compare by concrete constructor and visible bytes (ADR-0113),
`Error` values by cloneable kind, own `message`, and own `cause` (ADR-0135),
`DOMException` values by `name` and `message` (ADR-0152), and `Blob`, `File`,
and `CryptoKey` values by the state their clone keeps (ADR-0253; their bytes and
key material are not compared). The equal-values guarantee (values that differ
in a field are dirty, and structurally equal values are clean) holds for
value-equality-capable models in C#, Python, Swift, and Rust. For TypeScript the
guarantee is scoped as ADR-0253 §3 records. Two values of one kind are equal when
their compared state is equal, and values that differ only in bytes or key
material are equal (ADR-0253 §3, residual equal case). A `File` and a `Blob` of
the same size and type are equal in either direction (ADR-0253 §2.1 and §3), so
the guarantee does not hold for that pair on any runtime. A user's replacement
produces the pair on every runtime. A `File` replaced by a `Blob` of the same
size and type is dropped on every runtime, and `isDirty` stays false (ADR-0253
§3). A clone that degrades a `File` to a `Blob`
(Node 20.5 and 22) produces it between a `File` model and its `Blob` snapshot, so
a replacement that differs only in name or `lastModified` is committed and
publishes one model change, but `isDirty` stays false (ADR-0253 §3, residual: a
degraded `File`). A `Blob` replaced by a `File` of the same size and type is
dropped on every runtime, so no model change is published and `isDirty` is
unchanged, although the `File` differs in name or `lastModified` (ADR-0253 §3,
residual: a `Blob` replaced by a `File`). `FileList`, `ImageData`, and
`ImageBitmap` are out of scope for this comparison, and a consumer injects
`equals` for them (ADR-0253 §3).
Consumers needing field-subset or reference semantics inject a custom `equals`
(TypeScript/Swift) or define their model's own equality
(C#/Python/Rust `PartialEq`).

### FORM-004 — `DenyCommand` reverts `Model` to `Snapshot`

**Given** a `FormVM<TM>` with initial model `m0`
**And** `Model` has been updated to a different value `m1` (so `IsDirty == true`)
**When** `DenyCommand.Execute()` is called
**Then** `Model` is restored to a value structurally equal to `Snapshot`
**And** `IsDirty == false`
**And** the persister is NOT invoked

### FORM-005 — `ApproveCommand` invokes persister; snapshot advances on success

**Given** a `FormVM<TM>` with initial model `m0` and a persister that records its argument
**And** `Model` has been updated to `m1`
**When** `ApproveAsync()` is awaited and the persister succeeds
**Then** the persister was called with `m1`
**And** `Snapshot` is updated to a value structurally equal to `m1`
**And** `IsDirty == false` after the approve completes

### FORM-006 — `OnApproved` fires only after successful persist

**Given** a `FormVM<TM>` with a subscriber to `OnApproved`
**And** `Model` has been updated to `m1`
**When** `ApproveAsync()` is awaited and the persister succeeds
**Then** `OnApproved` fires exactly once with the persisted value — the model
captured before the persister await (`m1`), uniform across flavors (chapter 20 §8.2;
a `SetModel` racing the in-flight persist does not change the emitted value —
ADR-0048)

**Given** a persister that throws an exception
**When** `ApproveAsync()` is awaited
**Then** `OnApproved` does NOT fire

### FORM-007 — Persist failure leaves state unchanged

**Given** a `FormVM<TM>` with a persister that throws `InvalidOperationException`
**And** `Model` has been updated to `m1` (so `IsDirty == true`)
**And** `Snapshot` equals `m0`
**When** `ApproveAsync()` is awaited and the persister throws
**Then** `Snapshot` is still `m0` (unchanged)
**And** `Model` is still `m1` (unchanged)
**And** `IsDirty` is still `true`
**And** the awaitable surfaces the exception to the caller (the exception
is observable via the awaitable entry-point only; `ApproveCommand.Execute()`
dispatches the persist call fire-and-forget per chapter 20 §2)

### FORM-008 — Hub messages on revert

**Given** a `FormVM<TM>` connected to a message hub
**And** `Model` has been updated to `m1`
**And** subscribers are recording `FormRevertedMessage` and `PropertyChangedMessage`
**When** `DenyCommand.Execute()` is called
**Then** exactly one `FormRevertedMessage` is published with `Sender == formVm`
**And** exactly one model `PropertyChangedMessage` is published after it, with
the flavor-idiomatic property name (`"Model"` in C#; `"model"` in Python,
TypeScript, Swift, and Rust)

### FORM-009 — Strict mode: `ApproveCommand.CanExecute` gates on `IsDirty`

**Given** a `FormVM<TM>` constructed with `strict = true`
**When** `IsDirty == false` (no mutations since last snapshot)
**Then** `ApproveCommand.CanExecute()` returns `false`
**When** `Model` is updated to a structurally different value (so `IsDirty == true`)
**Then** `ApproveCommand.CanExecute()` returns `true`

**Given** a valid `FormVM<TM>` constructed with `strict = true` and `IsDirty == false`
**When** `ApproveAsync()` is awaited
**Then** the persister is invoked once with the current model (strict mode gates only `ApproveCommand`, §9)

**Given** a `FormVM<TM>` constructed with `strict = false` (default)
**When** `IsDirty == false`
**Then** `ApproveCommand.CanExecute()` returns `true` (consumer-controlled)

### FORM-010 — Integration with `IDialogService.Confirm`

**Given** a `FormVM<TM>` with `Model` updated to `m1` (dirty)
**And** a `NullDialogService` (whose `Confirm` always returns `false`)
**And** a confirmation-decorated deny command:
`confirmedDeny = denyCommand.Confirm(() => dialogService.Confirm("Discard changes?"))`
**When** `confirmedDeny.Execute()` is called
**Then** `Confirm` on the dialog service is called
**And** because it returns `false`, `DenyCommand.Execute()` is NOT invoked
**And** `Model` is still `m1` (not reverted)
**And** `IsDirty` is still `true`

### FORM-011 — `FormVMBuilder<TM>.Build()` validates required `Initial` + `Persister`

**Given** a `FormVM<TM>.Builder()` with only `Initial(m)` set (no `Persister`)
**When** `.Build()` is called
**Then** a `BuilderValidationError` / `BuilderValidationException` is raised
**And** the exception message identifies `Persister` (or the flavor-idiomatic name)

**Given** a `FormVM<TM>.Builder()` with only `Persister(p)` set (no `Initial`)
**When** `.Build()` is called
**Then** a `BuilderValidationError` / `BuilderValidationException` is raised
**And** the exception message identifies `Initial`

### FORM-012 — `FormVMBuilder<TM>` repeated identical Build calls

**Given** a `FormVMBuilder<TM>` `b` fully configured with `Initial(m0)`, `Persister(p)`,
optional `Strict(true)`, `Hub(hub)`, `Snapshotter(s)`
**When** `formA = b.Build()` and `formB = b.Build()` are called
**Then** `formA` and `formB` are different instances
**And** `formA.Model == formB.Model == m0`, `formA.Snapshot == formB.Snapshot == s(m0)`
**And** `formA.IsDirty == formB.IsDirty == false`

### FORM-013 — `FormVMBuilder<TM>` field defaults applied when not set

**Given** a `FormVMBuilder<TM>` configured with only `Initial(m0)` + `Persister(p)`
**When** `.Build()` is called
**Then** the form uses the flavor's null message hub. A flavor that exposes the
form's hub (Rust) checks it against the null hub; a flavor that keeps it private
(C#, Python, TypeScript, Swift) cannot observe the default through its public
surface and checks that the form builds and runs without a supplied hub
**And** `form.Snapshot == m0` (the flavor default snapshotter is applied — chapter 20 §3)
**And** `form.ApproveCommand.CanExecute() == true` regardless of `IsDirty`
(strict defaults to `false`)

> Exemptions: C# variant; Python variant; TypeScript variant; Swift variant.

### FORM-014 — Disposed form is inert

**Given** a `FormVM` whose persister records its invocations, with
`Model != Snapshot` (dirty)
**When** `Dispose()` is called and then `ApproveCommand` (or the awaitable
approve entry point) and `DenyCommand` are executed
**Then** the persister is never invoked
**And** `Model` retains its pre-dispose value (no revert)
**And** no exception is raised
**And** an `ErrorsChanged` subscriber that subscribed before `Dispose()`
receives its completion exactly once, at `Dispose()` (Rust: a
`subscribe_with_completion` subscriber of the `errors_changed` hub)

*(Added in v2.5.0 via ADR-0038 — the guards shipped as v2.5.0 maintenance;
this ID pins them normatively.)*

### FORM-015 — `ApproveCommand` surfaces persister failure on `ApproveErrors`

**Given** a `FormVM<TM>` whose persister rejects/throws an error `e`
**And** a subscriber to `ApproveErrors`
**And** `Model` has been updated to `m1` (so `IsDirty == true`)
**When** `ApproveCommand.Execute()` is invoked (the fire-and-forget command path)
**Then** the error `e` is emitted on `ApproveErrors` (it is not swallowed with the
discarded faulted task)
**And** no state is mutated: `Snapshot` is unchanged and `IsDirty` is still `true`
**And** `OnApproved` does not fire

*(Added in v3 via ADR-0048. The awaitable `ApproveAsync()` path keeps its
throw-to-the-awaiter behavior — FORM-007 — and emits nothing on `ApproveErrors`;
this ID pins the command-path error channel, chapter 20 §2/§8.)*

### FORM-016 — Field validator populates field error

**Given** a `FormVM<TM>` constructed with a field validator for field `f`
**When** the current model fails that validator
**Then** `FieldError(f)` returns the validator's string error
**And** `Errors[f]` contains the same error

### FORM-017 — Model validator populates errors

**Given** a `FormVM<TM>` constructed with a model validator
**When** the validator returns a field-name keyed error map
**Then** `Errors` contains those field errors

### FORM-018 — `IsValid` reflects errors

**Given** a `FormVM<TM>` whose validators produce one or more errors
**When** (setup only)
**Then** `IsValid == false`
**And** when the effective `Errors` map is empty, `IsValid == true`

### FORM-019 — Invalid form blocks approval

**Given** an invalid `FormVM<TM>` whose persister records invocations
**When** `ApproveCommand.CanExecute` is queried
**Then** it returns `false`
**When** the awaitable approve entry point is called
**Then** the persister is not invoked

### FORM-020 — Validation reruns after model mutation

**Given** a `FormVM<TM>` whose current model has validation errors
**When** `SetModel` replaces it with a valid model
**Then** `Errors` becomes empty
**And** `IsValid == true`

### FORM-021 — `ErrorsChanged` fires only on effective changes

**Given** a `FormVM<TM>` with a subscriber to `ErrorsChanged`
**When** `SetModel` changes the model but produces the same effective errors
**Then** no error-change event is emitted
**When** `SetModel` changes the effective error map
**Then** exactly one fresh error map is emitted for that change

### FORM-022 — `FormVMBuilder<TM>` registers validators immutably

**Given** a configured `FormVM<TM>.Builder()`
**When** `Validator(field, fn)` is called
**Then** a new builder instance is returned
**And** the original builder is unchanged
**And** the new builder constructs a form that applies the validator

### FORM-023 — Clearing errors enables approval when other gates pass

**Given** a strict `FormVM<TM>` with validation errors
**When** `SetModel` changes the model so validation passes and the form is dirty
**Then** `ApproveCommand.CanExecute == true`

### FORM-024 — reset runs after persistence and before approval notification

**Given** a form configured with `resetOnApproved`, a recording persister, and
an `OnApproved` subscriber
**And** the model is changed from `m0` to `m1`
**When** approval succeeds
**Then** the observable order is persist `m1`, reset callback with `m1`, then
`OnApproved(m1)`
**And** the subscriber observes the live model and snapshot already equal to the
reset value with `IsDirty == false`

### FORM-025 — reset integrates with snapshotting, validation, and strict mode

**Given** a strict form with a configured snapshotter, validators, and
`resetOnApproved`
**When** approval succeeds and the callback returns reset value `r`
**Then** the snapshotter is invoked twice for `r`
**And** `Model` and `Snapshot` are independent snapshotter outputs structurally
equal to `r`
**And** validation reflects `r`, `IsDirty == false`, and approval is disabled

### FORM-026 — reset failure is post-persist, atomic, and singly observed

**Given** a reset callback that fails with error `e`
**When** the awaitable approval path is used
**Then** persistence has occurred exactly once, reset state is not committed,
`OnApproved` does not fire, `e` reaches the awaiter, and `ApproveErrors` remains
silent
**When** the same scenario is invoked through the fire-and-forget approve
command on a fresh form
**Then** `e` is emitted exactly once on `ApproveErrors` and nowhere else

### FORM-027 — reset is skipped without successful approval

**Given** forms configured with `resetOnApproved`
**When** approval is blocked by validation, persistence fails or is cancelled,
or deny/revert is invoked
**Then** the reset callback is not invoked

### FORM-028 — disposal during persistence suppresses reset

**Given** approval whose persistence is in flight
**When** the form is disposed before persistence completes
**And** persistence later succeeds
**Then** the reset callback does not run
**And** no post-persist state mutation or approval notification occurs

### FORM-029 — reset is authoritative over a racing model mutation

**Given** approval captured model `m1` and its persistence is in flight
**When** `SetModel(m2)` races before persistence completes
**And** persistence succeeds
**Then** the persister, reset callback, and `OnApproved` payload use `m1`
**And** the live model and snapshot become the reset derived from `m1`, replacing
the racing `m2`, with `IsDirty == false`

> Spec: `20-form-vm.md §5.1`, ADR-0087.

### FORM-030 — unequal model assignment publishes one settled hub message

**Given** a strict `FormVM<TM>` with observable validation/errors,
`ApproveCommand.CanExecuteChanged`, and an injected hub
**When** `SetModel` accepts a candidate unequal to the live model under the
form's configured or idiomatic equality
**Then** it installs the candidate, settles validation/errors and command state,
and publishes exactly one flavor-idiomatic model `PropertyChangedMessage`
**And** a synchronous hub subscriber observes the accepted model, errors,
validity, dirty state, and command state already settled

**When** that subscriber re-enters `SetModel` with another unequal value
**Then** each accepted call publishes exactly once and the nested value is the
final settled state
**But when** a distinct candidate is equality-equal to the live model
**Then** the current model is retained and no validator, command, or notification
work occurs

**And** assignment after disposal remains a complete no-op under `DISP-014`
**And** the null/default hub path settles an unequal edit without error
**And** deny publishes exactly `FormRevertedMessage` then one idiomatic model
property message, with no duplicate
**And** `resetOnApproved` retains its existing outcome channels without a model
property message

> Spec: `20-form-vm.md §5.2/§8`, ADR-0092.

### FORM-031 — a second approval during an in-flight approval is refused

**Given** a valid `FormVM<TM>` whose persister blocks until released
**And** an approval admitted through `ApproveAsync` and waiting in the persister
**When** `ApproveAsync` is called again, `ApproveCommand.Execute()` is called,
and the persister and a `CanExecuteChanged` handler each call `ApproveAsync`
**Then** the persister has been invoked exactly once
**And** each refused call completes without throwing, changes no model,
snapshot, error, or dirty state, and emits nothing on `OnApproved` or
`ApproveErrors`

**When** the first persister is released and the approval settles
**Then** `Snapshot` equals the model captured by the first approval
**And** a new approval is admitted, invokes the persister a second time, and
advances the snapshot to its own captured model

> Spec: `20-form-vm.md §5.3`, ADR-0143.

### FORM-032 — the approve command is disabled while an approval is in flight

**Given** a valid `FormVM<TM>` with a counter on
`ApproveCommand.CanExecuteChanged` and a persister that blocks until released
**When** an approval is admitted
**Then** `CanExecuteChanged` has fired exactly once before the persister runs
**And** `ApproveCommand.CanExecute()` returns `false` while the persister is
blocked

**When** the persister is released with success, with a failure, and, with a
`resetOnApproved` that throws, after a successful persist
**Then** each settlement raises `CanExecuteChanged` exactly once
**And** `CanExecute()` again reflects only the validity and strict-mode gates

> Spec: `20-form-vm.md §5.3`, ADR-0143.

### FORM-033 — settlement clears admission before publishing the outcome

**Given** a valid `FormVM<TM>` whose `OnApproved` subscriber calls
`ApproveAsync` once
**When** an approval succeeds
**Then** the subscriber observes `CanExecute()` reflecting only the validity and
strict-mode gates
**And** its approval is admitted, invokes the persister, and captures the
settled model

**Given** a command-path approval whose persister fails, and an
`ApproveErrors` subscriber that calls `ApproveAsync` once
**Then** the failure is emitted exactly once on `ApproveErrors` and the
awaitable path emits nothing there
**And** model, snapshot, and errors are unchanged by the failed approval
**And** the subscriber's approval is admitted

**When** the code awaiting a failed `ApproveAsync` catches the failure and calls
`ApproveAsync` again
**Then** the new approval is admitted and the failure was observed only by that
awaiter

> Spec: `20-form-vm.md §5.3/§8.2`, ADR-0143.

### FORM-034 — edits, deny, and disposal during an in-flight approval

**Given** a valid `FormVM<TM>` with an approval admitted and blocked in the
persister
**When** `SetModel` installs a newer model and the persister then succeeds
**Then** `Snapshot` equals the captured model, `IsDirty` is `true`, and
`OnApproved` carries the captured model
**When** `DenyCommand` executes during another blocked approval
**Then** the model reverts to the current snapshot and the approval still
commits its captured value when it succeeds
**And** with a configured `resetOnApproved`, the reset replaces the edited or
reverted model

**When** the form is disposed while an approval is blocked in the persister and
the persister then completes
**Then** no state is committed and nothing is emitted on `OnApproved`,
`ApproveErrors`, `ErrorsChanged`, or `CanExecuteChanged` after disposal
**And** a later `ApproveAsync` returns without invoking the persister
**And** the test completes within a bounded timeout

> Spec: `20-form-vm.md §5.3/§10`, ADR-0143.

### FORM-035 — a failing field validator leaves the form unchanged

**Given** a strict `FormVM<TM>` whose field validator fails for a marked
candidate, with counters on `ErrorsChanged`, `ApproveCommand.CanExecuteChanged`,
and model hub messages
**When** `SetModel` is called with the marked candidate on the validator's first
run after construction, and again after earlier successful `SetModel` calls
**Then** each call propagates the validator's failure to the caller
**And** `Model`, `Snapshot`, `Errors`, `IsDirty`, `IsValid`, and
`ApproveCommand.CanExecute()` keep their values from before the call
**And** no counter changed

**When** `SetModel` is then called with a candidate the validator accepts
**Then** the assignment settles and publishes as `FORM-030` requires

(not Swift: a field validator returns `String?` and cannot throw. The Swift test
rejects the marked candidate instead, and asserts that the validator runs before
the form commits anything.)

> Spec: `20-form-vm.md §5.2/§5.4`, ADR-0144.

> Exemptions: Swift structural.

### FORM-036 — model-validator, equality, and deny failures are atomic

**Given** a `FormVM<TM>` with a model validator that fails for a marked
candidate
**When** `SetModel` is called with that candidate
**Then** the failure propagates and the form is unchanged, with no
notification

**Given** a flavor whose equality comparison is a callback that can fail (an
injected `equals`, or a model's own equality)
**When** that comparison fails during `SetModel`
**Then** the failure propagates and the form is unchanged, with no
notification

**Given** a dirty form whose validator fails for the snapshot value
**When** `DenyCommand.Execute()` runs
**Then** the failure propagates, `Model` keeps the edited value, and neither
`FormRevertedMessage` nor a model `PropertyChangedMessage` is published

> Spec: `20-form-vm.md §5.4`, ADR-0144.

> Exemptions: Swift structural.

### FORM-037 — a nested assignment from a validator wins

**Given** a `FormVM<TM>` whose validator, on seeing candidate `a`, calls
`SetModel(b)` once
**When** `SetModel(a)` is called
**Then** the nested `SetModel(b)` commits and publishes exactly one model
message
**And** the outer call commits and publishes nothing after the nested commit
**And** `Model` equals `b`, and `Errors` and `IsDirty` describe `b`

> Spec: `20-form-vm.md §5.4`, ADR-0144.

### FORM-038 — disposal during preparation commits nothing

**Given** a `FormVM<TM>` whose validator disposes the form when it sees a marked
candidate
**When** `SetModel` is called with that candidate
**Then** the call returns without committing the candidate or publishing
**And** the disposed form is inert (`FORM-014`)

**When** a validator disposes the form while `DenyCommand` prepares its revert
**Then** the model is not reverted and no deny message is published

> Spec: `20-form-vm.md §5.4/§10`, ADR-0144.

### FORM-039 — updates during approval publication replay after `OnApproved`

**Given** a valid `FormVM<TM>` with a succeeding persister, a validator that
rejects `x`, and a `resetOnApproved` that calls `SetModel(x)` and returns
`pristine`
**When** an approval succeeds
**Then** the nested call publishes no `ErrorsChanged`, `CanExecuteChanged`, or
model `PropertyChangedMessage` before `OnApproved`
**And** an `OnApproved` observer sees `Model == pristine`, `IsDirty == false`,
and `IsValid == true`
**And** after the `OnApproved` delivery returns, `Model == x`, `Errors` holds
the error for `x`, and one model `PropertyChangedMessage` is published for it
**And** the last map that an `ErrorsChanged` observer received equals `Errors`

**Given** a form without a reset whose model is edited to `newer` while the
persister of an approval that captured `saved` runs, and a settlement
`CanExecuteChanged` observer that calls `DenyCommand.Execute()`
**When** the approval succeeds
**Then** an `OnApproved` observer sees `Model == newer` and `IsDirty == true`
**And** `FormRevertedMessage` is published after the `OnApproved` delivery,
and `Model == saved` afterwards

**When** the `resetOnApproved` calls `SetModel(a)` and then
`DenyCommand.Execute()`
**Then** the queued calls replay in call order after `OnApproved`: the model
becomes `a`, then reverts to `pristine`

> Spec: `20-form-vm.md §5.1/§5.3`, ADR-0174.

### FORM-040 — a queued update prepares at call time and replays in isolation

**Given** a valid `FormVM<TM>` with initial model `1`, a succeeding persister,
and a validator that fails (throws, or panics in Rust) for `13`
**And** the model was set to `2`
**And** a settlement `CanExecuteChanged` observer that calls `SetModel(13)`,
catches its failure, and then calls `SetModel(42)`
**When** `ApproveAsync` is awaited, and separately when
`ApproveCommand.Execute()` runs
**Then** `SetModel(13)` fails at call time and nothing is queued for it
**And** `OnApproved` emits `2` once, the awaited approval completes normally,
and the command path emits nothing on `ApproveErrors`
**And** `Model == 42` after the approval settles

**Given** the same form with model `2` and a settlement observer that calls
`SetModel(5)` and then `SetModel(2)`
**Then** both calls are queued, and `Model == 2` after the approval settles

**Given** two queued updates, where the first passes its call-time
preparation and fails when it replays
**Then** the second update still commits after it, and the approval stays
settled: its commit stands and `OnApproved` emitted once
**And** after the last replay, the first replay failure reaches the awaiter,
or, on the command path, is emitted once on `ApproveErrors`
**And** in a flavor where an `OnApproved` subscriber's failure propagates, a
failing `OnApproved` subscriber's failure is the one reported instead

Swift callbacks cannot fail, so a Swift test covers only the call-time
equality and replay-order clauses. Rust's replay failure is a panic, so on
both paths the first replay panic resumes from the call, `approve()` or
`approve_command().execute()`, and nothing is emitted on `approve_errors`
(ADR-0185).

> Spec: `20-form-vm.md §5.3/§5.4`, ADR-0174, ADR-0185.

> Exemptions: Swift structural; Rust variant.

### FORM-041 — a nested update notifies after it returns

**Given** a valid, non-strict `FormVM<TM>` whose validator rejects `b` and,
when it first sees `a`, calls `SetModel(b)` and then logs `nested returned`
**And** observers that log each `ErrorsChanged`,
`ApproveCommand.CanExecuteChanged`, `FormRevertedMessage`, and model
`PropertyChangedMessage`
**When** `SetModel(a)` is called, and the test logs `outer returned` after it
returns
**Then** the log is `nested returned`, `ErrorsChanged`, `CanExecuteChanged`,
the model message, `outer returned`
**And** `Model == b`, and `Errors` holds the error for `b` (`FORM-037`)

**Given** a non-strict form whose validator rejects `x` and, when it first sees
`a`, calls `DenyCommand.Execute()` and then logs `nested returned`
**And** `Model` was set to `x`, so the form is dirty and invalid
**When** `SetModel(a)` is called, and the test logs `outer returned` after it
returns
**Then** the log is `nested returned`, `ErrorsChanged`, `FormRevertedMessage`,
the model message, `CanExecuteChanged`, `outer returned`
**And** `Model` equals `Snapshot`, and `IsValid == true`

**Given** a valid, non-strict form whose validator rejects `a`, and an
`ErrorsChanged` observer that, on the first map it receives, calls
`SetModel(c)` and then logs `nested returned`
**When** `SetModel(a)` is called, and the test logs `outer returned` after it
returns
**Then** the log is `ErrorsChanged`, `nested returned`, `ErrorsChanged`,
`CanExecuteChanged`, the model message, `CanExecuteChanged`, the model
message, `outer returned`
**And** the first map holds the error for `a`, the second map is empty, and
`Model == c`

> Spec: `20-form-vm.md §5.2/§5.4/§5.5`, ADR-0180.

### FORM-042 — disposal before the persister starts prevents the persister call

**Given** a valid, non-strict `FormVM<TM>` whose persister counts its calls,
with counters on `ErrorsChanged`, `ApproveCommand.CanExecuteChanged`, model
`PropertyChangedMessage`, `OnApproved`, and `ApproveErrors`
**And** a validator that, when it first sees `trigger`, calls
`ApproveCommand.Execute()` and then `Dispose()`
**When** `SetModel(trigger)` is called and the test then waits a bounded time
**Then** the persister was never called
**And** no counter changed

**Given** the same form with a validator that, when it first sees `a`, calls
`SetModel(b)` and then `Dispose()`
**When** `SetModel(a)` is called
**Then** no `ErrorsChanged`, `CanExecuteChanged`, or model message is
delivered

**Given** the same form without these validators
**When** `ApproveCommand.Execute()` returns, the test reads the persister call
count `n`, then calls `Dispose()`, and then waits a bounded time
**Then** the persister call count is still `n`

In C#, TypeScript, and Rust, the command path calls the persister before
`Execute()` returns, so `n == 1`. Python and Swift start the persister in a
scheduled task. Their test calls `Dispose()` before that task runs, so
`n == 0`: Python in the same event-loop turn, with a running loop, and Swift
with the task start held back until `dispose()` returns.

> Spec: `20-form-vm.md §5.3/§5.4/§10`, ADR-0180.

### FORM-043 — an update raises the approve notification when its gates change

**Given** a strict `FormVM<TM>` with a validator that rejects model `bad`, a
counter on `ApproveCommand.CanExecuteChanged`, and the dirty, invalid model
`bad`
**When** `SetModel` sets a valid model equal to `Snapshot`
**Then** the counter rose by exactly one
**And** `ApproveCommand.CanExecute()` returns `false`
**When** `SetModel` sets a valid model `a` that differs from `Snapshot`
**Then** the counter rose by exactly one
**And** `ApproveCommand.CanExecute()` returns `true`
**When** `SetModel` sets another valid model `b` that differs from `Snapshot`
**Then** the counter did not change

**Given** a valid, non-strict form with the same validator and counter
**And** a persister that calls `SetModel(bad)` and then reads the counter
**When** `ApproveAsync()` is awaited
**Then** the persister's read is exactly one more than the count after
admission
**And** the approval settles with exactly one more `CanExecuteChanged`

> Spec: `20-form-vm.md §5.2/§5.3`, ADR-0196.

### FORM-044 — a failed send stops the queue and releases unstarted nested approvals

**Given** a valid, non-strict `FormVM<TM>` with model `x`, whose validators
accept every model, and whose persister counts its calls
**And** a hub that fails on the first model `PropertyChangedMessage` it
receives, and records each model message it receives
**And** a counter on `ApproveCommand.CanExecuteChanged`
**And** a validator that, when it first sees `a`, calls
`ApproveCommand.Execute()`, then `SetModel(b)`, then `SetModel(c)`
**When** `SetModel(a)` is called
**Then** the call fails with the hub's failure
**And** the hub received one model message, for `b`, and none for `c`
**And** `CanExecuteChanged` was raised twice: once for the admission and once
for the release
**And** after a bounded wait, the persister was never called
**And** `ApproveCommand.CanExecute() == true`, and `Model == c`

C#, Python, and TypeScript inject a hub whose `Send` throws. In Rust, a hub
subscriber sends again on each message until the debug-build drain limit
panics, and `set_model` resumes that panic. The Rust test runs in debug builds.
Swift sinks and hubs cannot fail. The Swift test runs the same setup with a
hub that does not fail: both model messages arrive, and the persister runs
once after them.

> Spec: `20-form-vm.md §5.4`, ADR-0216.

> Exemptions: Swift structural; Rust variant, debug-only.

### FORM-045 — an update runs the dirty comparisons only in strict mode

**Given** a strict `FormVM<TM>` with model `x` whose equality counts its calls,
and whose `Snapshot` is a separate copy of `x`
**When** `SetModel(y)` is called
**Then** the equality ran three times
**When** the counter is reset and `DenyCommand.Execute()` is called
**Then** the equality ran twice

**Given** the same form in non-strict mode
**When** `SetModel(y)` is called
**Then** the equality ran once
**When** the counter is reset and `DenyCommand.Execute()` is called
**Then** the equality did not run

**Given** a non-strict form whose equality fails when one operand is the
`Snapshot` value, for example through a snapshotter that marks its copy
**When** `SetModel(z)` is called
**Then** the call returns normally, `Model == z`, and the model message is
published

The test reads no `IsDirty` and no `CanExecute()` between the calls it counts.
Swift equality cannot fail, so the Swift test checks the call counts only.

> Spec: `20-form-vm.md §5.2/§5.4`, ADR-0216.

> Exemptions: Swift structural.

### FORM-046 — a deny sends its hub messages before `CanExecuteChanged`

**Given** a non-strict `FormVM<TM>` whose validator rejects `x`, with `Model`
set to `x`, so the form is dirty and invalid
**And** observers that log each `ErrorsChanged`,
`ApproveCommand.CanExecuteChanged`, `FormRevertedMessage`, and model
`PropertyChangedMessage`
**When** `DenyCommand.Execute()` is called at top level
**Then** the log is `ErrorsChanged`, `FormRevertedMessage`, the model message,
`CanExecuteChanged`
**And** `Model` equals `Snapshot`, and `IsValid == true`

> Spec: `20-form-vm.md §8`, ADR-0290.

### FORM-047 — Reset replaces the model and the snapshot without persisting

**Given** a dirty, invalid `FormVM<TM>` with a validator that rejects model
`bad`, a persister that counts its calls, `Model` set to `bad`, and observers
that log each `ErrorsChanged`, `ApproveCommand.CanExecuteChanged`,
`FormRevertedMessage` and model `PropertyChangedMessage`
**When** `Reset(v)` is called with a valid model `v`
**Then** `Model == v`, `Snapshot == v`, `IsDirty == false` and `Errors` is empty
**And** the persister was not called
**And** the log is `ErrorsChanged`, `CanExecuteChanged`, the model message, with
no `FormRevertedMessage`
**When** `Reset(v)` is called again
**Then** the log gains one model message and no `ErrorsChanged` or
`CanExecuteChanged`

> Spec: `20-form-vm.md §5.6`, ADR-0332.

### FORM-048 — Reset is failure-atomic and inert after disposal

**Given** a `FormVM<TM>` with model `x`, and a validator that throws for model
`v`, with observers that log each `ErrorsChanged`,
`ApproveCommand.CanExecuteChanged` and model `PropertyChangedMessage`
**When** `Reset(v)` is called
**Then** the call throws the validator's failure
**And** `Model == x`, `Snapshot` and `IsDirty` are unchanged, and the log is empty

**Given** a `FormVM<TM>` that `Dispose()` has disposed, with the same observers
**When** `Reset(v)` is called
**Then** no callback runs, and nothing is published

Swift callbacks cannot throw, so the Swift test covers the disposal clause only.

> Spec: `20-form-vm.md §5.6`, ADR-0332.

> Exemptions: Swift structural.

### FORM-049 — A reset during an in-flight approval supersedes the post-persist commit

**Given** a non-strict `FormVM<TM>` with model `a` and a persister that blocks
until the test releases it, and then succeeds, with `resetOnApproved` configured
**And** the same form again without `resetOnApproved`
**When** an approval of `a` is admitted and its persister blocks
**And** `Reset(b)` commits while the persister is blocked
**And** the persister is released and succeeds
**Then** `Model == b` and `Snapshot == b`
**And** `resetOnApproved` was not called
**And** `OnApproved` delivered `a` exactly once
**And** `ApproveCommand.CanExecute()` is `true`

> Spec: `20-form-vm.md §5.1, §5.3 and §5.6`, ADR-0332.

### FORM-050 — A reset from the post-persist commit is queued

**Given** a `FormVM<TM>` with model `a`, a persister that succeeds, and
`resetOnApproved` that calls `Reset(c)` and returns `r`
**And** an `OnApproved` observer that reads `Model` and `Snapshot`
**When** an approval of `a` succeeds
**Then** the observer reads `Model == r` and `Snapshot == r`
**And** after `OnApproved` returns, `Model == c` and `Snapshot == c`

**Given** a `FormVM<TM>` with model `a`, a persister that succeeds, and an
`OnApproved` subscriber that calls `Reset(d)` and then reads `Model`
**When** an approval of `a` succeeds
**Then** the subscriber reads `Model == d` before `OnApproved` returns

> Spec: `20-form-vm.md §5.3 and §5.6`, ADR-0332.

### FORM-051 — IsApproving follows the in-flight approval

**Given** a valid `FormVM<TM>` whose persister waits on a test-controlled signal
**And** a subscriber to `ApproveCommand.CanExecuteChanged`
**When** `ApproveAsync` is called and the persister is waiting
**Then** `IsApproving` is `true`
**And** the subscriber was notified at admission

**When** the persister completes and the approval settles
**Then** `IsApproving` is `false`
**And** the subscriber was notified again

**And** after `Dispose`, `IsApproving` is `false`

> Spec: `20-form-vm.md §2, §5.3 and §11`, ADR-0334. Rust: `approve` is
> synchronous, so the test reads `is_approving()` inside the persister.

### FORM-052 — TryApproveAsync reports whether this call committed

**Given** a valid `FormVM<TM>` with an `OnApproved` subscriber
**When** `TryApproveAsync` completes a save
**Then** it returns `true`
**And** `OnApproved` delivered the saved model

**When** a second `TryApproveAsync` is called from inside the persister while
the first approval is in flight
**Then** the second call returns `false`
**And** the persister ran once

**When** `TryApproveAsync` is called on an invalid form
**Then** it returns `false` and the persister does not run

**When** the persister fails
**Then** `TryApproveAsync` throws the persister's error

> Spec: `20-form-vm.md §5.3 and §11`, ADR-0334.

## 28. DISC — DiscriminatorVM (chapter 22) — spec v3.1 and v3.23

### DISC-001 — Initial active key and `IsActive`

**Given** a `DiscriminatorVM<TKey>` constructed with initial key `k0`
**When** (setup only)
**Then** `ActiveKey == k0`
**And** `IsActive(k0) == true`
**And** `IsActive(other) == false`

### DISC-002 — Changing active key emits once

**Given** a `DiscriminatorVM<TKey>` with a subscriber to `ActiveChanged`
**When** `SetActiveKey(k1)` is called with `k1 != ActiveKey`
**Then** `ActiveKey == k1`
**And** the subscriber observes exactly one emission carrying `k1`

### DISC-003 — Setting the same key is a no-op

**Given** a `DiscriminatorVM<TKey>` with active key `k0`
**And** a subscriber to `ActiveChanged`
**When** `SetActiveKey(k0)` is called
**Then** no change is emitted

### DISC-004 — Modal open activates modal key

**Given** a `DiscriminatorVM<TKey>` with active key `k0`
**When** `ModalOpen(modalKey)` is called
**Then** `ActiveKey == modalKey`
**And** `IsActive(modalKey) == true`

### DISC-005 — Modal close restores prior key

**Given** a `DiscriminatorVM<TKey>` with active key `k0`
**And** `SetActiveKey(k1)` has been called
**When** `ModalOpen(modalKey)` is called
**And** `ModalClose()` is called
**Then** `ActiveKey == k1`

### DISC-006 — Nested modal precedence restores in LIFO order

**Given** a `DiscriminatorVM<TKey>` with active key `k0`
**When** `ModalOpen(a)` then `ModalOpen(b)` are called
**And** `ModalClose()` is called once
**Then** `ActiveKey == a`
**When** `ModalClose()` is called again
**Then** `ActiveKey == k0`

### DISC-007 — Modal depth tracks retained frames

**Given** a `DiscriminatorVM<TKey>` with no open modal
**Then** `ModalDepth == 0`
**When** two modal frames are opened
**Then** `ModalDepth == 2`
**When** one modal frame is closed
**Then** `ModalDepth == 1`
**When** the discriminator is disposed
**Then** `ModalDepth == 0`

### DISC-008 — Explicit clear releases history only

**Given** a `DiscriminatorVM<TKey>` with nested modal frames and active key `b`
**When** `ClearModals()` is called
**Then** `ModalDepth == 0`
**And** `ActiveKey == b`
**And** no active-key change is emitted
**And** a later `ModalClose()` is a no-op

### DISC-009 — Non-modal set abandons modal history

**Given** a `DiscriminatorVM<TKey>` with nested modal frames
**When** `SetActiveKey(route)` is called
**Then** `ModalDepth == 0`
**And** a later `ModalClose()` cannot restore a prior modal frame
**When** a new modal is opened and `SetActiveKey(ActiveKey)` is called
**Then** `ModalDepth == 0`
**And** no duplicate active-key change is emitted

### DISC-010 — Modal calls emit only key changes, without replay, and dispose completes once

**Given** a `DiscriminatorVM<TKey>` with active key `k0` and a subscriber to
`ActiveChanged`
**When** `ModalOpen(m)`, `ModalOpen(m)`, `ModalClose()` and `ModalClose()` are
called
**Then** the subscriber receives `m`, then `k0`, and nothing else
**And** a subscriber added after these calls receives nothing until the next
change
**When** `Dispose()` is called twice
**Then** the first subscriber receives exactly one completion

(Added in spec 3.30.0 per ADR-0498.)

### DISC-011 — `ActiveChanged` delivers the keys in order, and disposal drops the waiting key

**Given** a `DiscriminatorVM<string>` with active key `a`, and two `ActiveChanged` subscribers A
and B
**When** `SetActiveKey("b")` is called, and A calls `SetActiveKey("c")` while A receives `b`
**Then** A and B each receive `b` and then `c`, and `ActiveKey` is `c`
**When** `SetActiveKey("b")` is called, and A calls `SetActiveKey("c")` and then `Dispose()` while A
receives `b`
**Then** B does not receive `c`, and B receives its completion once

Rust: B receives `c` before its completion, because the Rust stream queues the completion after the
keys it accepted (ADR-0509 §2).

> Spec: `22-discriminator-vm.md` §3, ADR-0509.

(Added in spec 3.30.0 per ADR-0509.)

## 29. THEME — Theme as a VM concern (spec v2.4 scenario contract)

The `THEME-NNN` family covers the **scenario contract** at
`spec/proposals/2026-06-02-theme-vm-scenario.md` (ADR-0036 §2.C). This contract
specifies a normative *shape* for example-app theming — a `ThemeModel` +
`ThemeVM : ComponentVM<ThemeModel>` + per-framework `ThemeAdapter` — built
from existing core primitives (`ComponentVM<M>`, `DerivedProperty<T>`,
`RelayCommand`, `MessageHub`). No new core types are introduced.

Scenarios are normative for any flavor or example app that implements the
contract; flavors that do not host an example-app theming surface are NOT
required to provide coverage. Verbatim from the proposal §6.

### THEME-001 — `setThemeCommand.execute("dark")` publishes `ThemeChangedMessage` exactly once; `currentTheme.value.name == "dark"`; `currentTheme.value.accentColor` equals the "dark" preset's accent

**Given** a `ThemeVM` constructed with the three named presets
(`"dark"`, `"light"`, `"high-contrast"`) and a hub subscriber filtered on
`ThemeChangedMessage`
**When** `setThemeCommand.execute("dark")` is called
**Then** the subscriber observes exactly one `ThemeChangedMessage` with
`curr.name == "dark"` and `curr.accentColor` equal to the configured "dark"
preset's `accentColor`
**And** `currentTheme.value.name == "dark"`

### THEME-002 — `setThemeCommand.execute("unknown-preset")` raises a flavor-idiomatic argument error without publishing a message

**Given** a `ThemeVM` configured with only the three named presets and a hub
subscriber filtered on `ThemeChangedMessage`
**When** `setThemeCommand.execute("unknown-preset")` is called
**Then** a flavor-idiomatic argument error is raised
**And** the subscriber observes zero `ThemeChangedMessage` emissions
**And** `currentTheme.value` is unchanged from its pre-call value

In Swift, `setThemeCommand` discards the rejection (ADR-0201 §2.5). The Swift
test calls `applyPreset(_:)`, which throws `ThemeError.unknownPreset`.

### THEME-003 — `toggleHighContrast` toggles `currentTheme.value.highContrast` without changing accent or scale

**Given** a `ThemeVM` whose `currentTheme.value` has
`highContrast == false`, `accentColor == "#1F6FEB"`, `fontScaleFactor == 1.0`
**When** `toggleHighContrast.execute()` is called
**Then** `currentTheme.value.highContrast == true`
**And** `currentTheme.value.accentColor == "#1F6FEB"` (unchanged)
**And** `currentTheme.value.fontScaleFactor == 1.0` (unchanged)
**When** `toggleHighContrast.execute()` is called a second time
**Then** `currentTheme.value.highContrast == false` (flipped back)

### THEME-004 — `setFontScale(value)` clamps to `[0.75..1.75]` and publishes a single `ThemeChangedMessage`; values outside the range result in clamped emission, not rejection

**Given** a `ThemeVM` with `currentTheme.value.fontScaleFactor == 1.0` and a
hub subscriber filtered on `ThemeChangedMessage`
**When** `setFontScale.execute(0.5)` is called
**Then** the subscriber observes exactly one `ThemeChangedMessage`
**And** `currentTheme.value.fontScaleFactor == 0.75` (clamped to lower bound)
**When** `setFontScale.execute(3.0)` is called
**Then** the subscriber observes a second `ThemeChangedMessage`
**And** `currentTheme.value.fontScaleFactor == 1.75` (clamped to upper bound)
**When** `setFontScale.execute(1.25)` is called
**Then** `currentTheme.value.fontScaleFactor == 1.25` (in-range, unclamped)

### THEME-005 — `followSystemCommand.execute()` sets `followsSystem=true` and re-reads the host's current theme; calling `setThemeCommand.execute("dark")` afterward sets `followsSystem=false` automatically

**Given** a `ThemeVM` whose `currentTheme.value.followsSystem == false`
**When** `followSystemCommand.execute()` is called
**Then** `currentTheme.value.followsSystem == true`
**And** `currentTheme.value.name` equals the host-derived system theme name
(e.g., `"dark"` when the host reports a dark color scheme)
**When** `setThemeCommand.execute("dark")` is called afterward
**Then** `currentTheme.value.followsSystem == false`
**And** `currentTheme.value.name == "dark"`

## 30. Cross-cutting disposal (`DISP-NNN`) — spec v3.4

These IDs top up the existing type-specific disposal coverage. They apply to
public VMx-owned types that expose `Dispose()` / `dispose()`; they do not add a
disposal member to types that do not otherwise own disposable resources.

### DISP-001 — VM disposal and owned cascades are observably idempotent

**Given** a parent VM with at least one child and observers of terminal lifecycle changes
**When** the parent is disposed twice
**Then** the parent and each child reach `Disposed`
**And** each publishes exactly one terminal `Disposed` transition
**And** each owned disposal hook or side effect runs at most once

### DISP-002 — command disposal cancels one in-flight operation once

**Given** an `AsyncRelayCommand` whose operation is in flight
**When** the command is disposed twice
**Then** the operation observes one cancellation
**And** the command returns to a non-executing terminal state
**And** later execution attempts are inert
**And** no terminal/error channel is completed more than once

### DISP-003 — concurrent disposal of a thread-safe hub performs terminal work once

**Given** a thread-safe notification or message hub with an in-flight waiter and terminal observer
**When** multiple callers race to dispose the hub
**Then** exactly one caller claims terminal teardown
**And** the waiter resolves with the hub's documented safe result
**And** completion occurs exactly once
**And** a notification hub publishes no terminal `Pending` snapshot (ADR-0197)

For flavors whose hub contract is single-threaded, a re-entrant disposal call
MUST satisfy the same at-most-once observable result; this ID does not add a
thread-safety guarantee to that flavor.

> Exemptions: TypeScript single-thread.

### DISP-004 — interaction-owner disposal completes once and preserves the first result

**Given** disposable form, modal, or notification interaction owners
**When** an owner is disposed twice, including after an interaction already resolved
**Then** each owned completion surface completes at most once
**And** a modal or notification keeps its first terminal result
**And** a disposed form retains its documented inert post-dispose behavior

### DISP-005 — reactive-helper disposal completes once and retains documented readable state

**Given** a disposable derived property or state helper with a current value and subscriber
**When** the helper is disposed twice and its former source changes
**Then** its completion surface completes at most once
**And** it emits no post-dispose value
**And** any last-value read documented by that helper still returns the retained value
**And** direct mutations on a disposed mutable state helper are inert and leave
the retained value unchanged

### DISP-006 — collection and projection helper disposal performs one terminal transition

**Given** a disposable batch, paging, collection, or filtered-projection helper
**When** its disposal handle or helper is disposed twice
**Then** batch exit, reset/completion, or projection freezing occurs at most once
**And** later source or suspended-load activity follows that helper's documented
post-dispose behavior without a second terminal side effect

### DISP-007 — owned resources are released in reverse registration order

**Given** a VM with at least three disposal-lifetime resources registered through
the flavor's owned-resource helper, including each accepted resource shape
**When** the VM is disposed
**Then** the resources are released exactly once in LIFO order

### DISP-008 — repeated VM disposal releases each owned resource once

**Given** a VM with one registered disposal-lifetime resource
**When** the VM is disposed more than once
**Then** the resource cleanup runs exactly once

### DISP-009 — one owned-resource cleanup failure does not escape or stop later cleanup

**Given** registered resources whose LIFO sequence contains a cleanup that fails
**When** the VM is disposed
**Then** the failure is swallowed
**And** every other registered cleanup still runs once in LIFO order

### DISP-010 — registration after disposal cleans immediately once

**Given** a disposed VM
**When** a resource is registered through the owned-resource helper
**Then** its cleanup runs immediately exactly once
**And** a later repeated VM disposal performs no second cleanup

### DISP-011 — disposal-lifetime resources survive reconstruct

**Given** a constructed VM with a registered disposal-lifetime resource
**When** the VM is reconstructed
**Then** the resource is not cleaned
**When** the VM is later disposed
**Then** the resource is cleaned exactly once

### DISP-012 — the injected hub is publicly visible and read-only

**Given** a VM built with an injected message hub
**When** a consumer reads the VM's baseline hub member
**Then** it is the same injected hub instance
**And** the baseline exposes no hub setter

### DISP-013 — VM disposal does not dispose its shared hub

**Given** a VM and another consumer sharing one injected message hub
**When** the VM is disposed
**Then** the other consumer can still send through the hub

### DISP-014 — Modeled assignment after disposal is inert

**Given** a modeled component and a form with observable equality, hinting or
validation, callbacks, retained state, and notification or command signals
**When** each VM is disposed and a late completion attempts modeled assignment
**Then** the attempt performs none of that work
**And** every retained value and signal remains unchanged

### DISP-015 — A subscription made after disposal receives completion only

**Given** a disposed message hub, a disposed `ExpandableState` and a disposed
`AsyncRelayCommand`
**When** a subscriber with value, error and completion handlers subscribes to
the hub message stream, the expansion-change stream and the command error
stream
**Then** each subscriber records only one completion
**And** no subscribe call raises
**And** C# and Python report each backing subject as disposed

> Spec: `01-concepts.md` §4, ADR-0310.

## 31. Dynamic aggregate change stream (`AGCH-NNN`) — spec v3.18

These cases verify ADR-0098 and `spec/21-collections.md` §9. Across the family,
each flavor MUST exercise normal VM collections, unkeyed serviced collections,
and keyed serviced collections. Counted selectors and subscriptions are used
instead of timing-based leak assertions.

### AGCH-001 — optional initial delivery is atomic and subscriber-local

**Given** an aggregate over current members with one observer that requests an
initial event and another that does not
**When** each observer subscribes, including a structural or item change racing
the requesting observer's registration
**Then** the requesting observer receives exactly one `Initial` before every
later change admitted for it
**And** the other observer receives no `Initial`
**And** neither observer receives replayed history or a synthetic revision,
snapshot, or global initial event

### AGCH-002 — structural delivery follows committed membership resynchronization

**Given** an aggregate whose structural source is observed before its first
snapshot
**When** a structural pulse races initial setup
**Then** reconciliation repeats as needed and construction commits the latest
complete ordered membership
**And** construction emits no replayable `Membership`; optional
subscriber-local `Initial` represents readiness
**When** Add, Remove, Replace, or another structural pulse changes membership
after construction
**Then** every current distinct identity is observed and every zero-refcount
identity is detached before exactly one `Membership` is delivered
**And** a staged synchronous value during later reconciliation is queued behind
`Membership`, while one during initial construction is discarded as
pre-existing state

### AGCH-003 — current selected changes carry item identity

**Given** an aggregate with a current member whose selector observes that
member or nested member state
**When** the selected stream emits
**Then** exactly one aggregate envelope has reason `Item`
**And** its item is the identical current member whose selected stream emitted
**And** no membership snapshot, revision, or domain value is synthesized

### AGCH-004 — zero-refcount and terminal membership epochs are silent

**Given** an aggregate observing current distinct identities with counted item
subscriptions
**When** an identity is removed or replaced until its refcount reaches zero
**Then** its item subscription is detached before the corresponding
`Membership` event and later callbacks from that epoch produce no `Item`
**But when** Replace retains the same identity at positive refcount
**Then** its existing epoch and subscription remain active
**When** a current selected stream completes, or unexpectedly errors in an Rx
flavor
**Then** only that identity's current positive-refcount epoch terminates,
without an aggregate event or failure of the aggregate or other members
**And** Move, identity-retaining Reset, and duplicate add do not resubscribe it
**And** only final removal followed by re-add creates one fresh subscription
and epoch

> Exemptions: Swift structural; Rust structural.

### AGCH-005 — Reset rebuilds membership transactionally

**Given** an aggregate whose source can replace or clear its contents with a
Reset notification
**When** Reset changes the ordered identity multiset
**Then** the aggregate resnapshots and transactionally installs every new
distinct member before one `Membership` event
**And** retained identities keep their epochs and subscriptions
**And** removed identities detach without leaks while newly current identities
are not missed

### AGCH-006 — duplicate identities share one refcounted subscription

**Given** the same reference identity, or Rust logical VM ID, appears more than
once in a source snapshot
**When** the aggregate reconciles that membership and the selected stream emits
**Then** the selector is subscribed exactly once and exactly one `Item` event is
delivered
**When** one occurrence is removed
**Then** the subscription remains active
**When** the final occurrence is removed
**Then** that one subscription is detached before `Membership`

### AGCH-007 — nested exceptional batches emit one final batch without masking failure

**Given** an aggregate with nested explicit batch scopes
**When** structural and item changes are admitted at multiple depths and the
body then fails
**Then** no intermediate aggregate envelope escapes the scopes
**And** the outermost exit emits exactly one `Batch`
**And** every batch depth is closed and the original body failure propagates
unchanged
**When** delivery of that final `Batch` also throws synchronously from a
subscriber
**Then** the delivery exception is suppressed and the original body failure
still propagates unchanged
**But when** the body succeeds and final `Batch` delivery throws
**Then** the failure follows the host reactive convention without implying
general subscriber isolation
**And** after exceptional cleanup, a later outside change with nonthrowing
delivery publishes normally

### AGCH-008 — empty batches and Move preserve silence or subscription stability

**Given** an aggregate with counted subscriptions and an explicit batch scope
**When** a batch admits no change
**Then** it emits no `Batch` or other envelope
**When** a change dirties a batch before a new subscriber joins
**Then** the early subscriber receives the final `Batch` and the late subscriber
receives no historical envelope
**But when** another change is admitted after the late subscriber joins
**Then** both still-active subscribers receive the one final `Batch`
**When** a Move reorders a current identity without changing the identity
multiset
**Then** one `Membership` event reflects the committed order
**And** the moved identity keeps its existing epoch and selected subscription
without detach or resubscribe

### AGCH-009 — reentrant FIFO delivery rejects stale epochs

**Given** an aggregate observer that performs a reentrant membership mutation
while handling an aggregate envelope
**And** an item callback from an epoch can already be queued
**When** the reentrant mutation removes that identity to zero refcount and MAY
later re-add it
**Then** reentrant work appends behind the current envelope in serialized FIFO
order and every observer sees committed membership bookkeeping
**And** queued item work from the removed epoch is discarded
**And** a re-add receives a fresh epoch, so no stale callback is attributed to
the new membership

### AGCH-010 — failure, disposal, ownership, and subscriber behavior are bounded

**Given** aggregate construction or later reconciliation encounters a null
member or a selector/subscription failure
**When** the failure occurs
**Then** counted structural, staged-item, and previously admitted-item
subscriptions all detach exactly once before construction throws or before the
existing output receives the same terminal error
**And** construction returns no aggregate, while later failure makes the
aggregate inert according to the host reactive convention
**And** no partial membership containing a live but unobserved current member is
committed
**Given** a valid aggregate with lifecycle-observable source items and multiple
output subscribers
**When** the aggregate is disposed repeatedly
**Then** structural and item subscriptions detach once, output completes at
most once where supported, and later source activity is inert
**And** no item is constructed, destructed, disposed, reparented, removed, or
otherwise owned by the aggregate
**When** an output subscriber fails
**Then** membership bookkeeping and unrelated item subscriptions remain valid
beyond only the host reactive primitive's documented subscriber behavior
**And** message-hub subscriber isolation is not implied

In Swift and Rust, a member cannot be null and a selected stream cannot fail
(spec/21 §9.5), so their tests check disposal and ownership. A Swift subscriber
cannot fail either; the Rust test checks one that panics.

> Exemptions: Swift structural; Rust structural.

### AGCH-011 — the subscribers of one envelope receive it in subscription order

**Given** an `AggregateChangeStream` and five output subscribers, labelled 0
to 4 in subscription order
**When** a member is added outside a batch
**Then** the five subscribers receive that change in the order 0, 1, 2, 3, 4
**When** a member is added inside an explicit batch
**Then** the five subscribers receive the final `Batch` in the order 0, 1, 2,
3, 4
**When** the aggregate is disposed
**Then** the five subscribers complete in the order 0, 1, 2, 3, 4, where the
host convention supports completion
**When** a subscriber cancels and subscribes again
**Then** it is last in the order for each later envelope

> Spec: `21-collections.md` §9.5, §9.6, and §9.7, ADR-0192.

### AGCH-012 — the aggregate calls the source, selector, and subscriptions with no gate held

**Given** a membership source that adds an item and raises its structural
callback while it holds its own lock, and whose snapshot and unsubscribe take
that lock
**When** construction calls the selector for the first item, and the selector
starts a second thread that adds a second item under the source lock and waits
until that thread holds the lock
**Then** both threads finish within a bounded time
**And** a later emission from the second item's selected stream produces one
`Item` change
**When** a draining thread calls the selector during a structural
reconciliation while a second thread adds an item under the source lock
**Then** both threads finish within a bounded time
**When** the aggregate is disposed while another thread holds the source lock
and then raises the structural callback
**Then** both threads finish within a bounded time
**And** Rust, whose structural subscription is a hub subscription, does not
take the source lock in its unsubscribe
**And** TypeScript, which runs on one thread, checks the same sequences on one
thread: a selector that adds a member during setup, a selector that adds a
member during a drain, a structural callback that the source raises after
disposal began, and a call-out that disposes the aggregate during a
reconciliation (a selected `subscribe`, a selector, the source snapshot, or the
teardown of a removed member). The reconciliation then releases what it staged
and delivers only completion (ADR-0240)

> Exemptions: TypeScript single-thread; Rust structural.

## 32. Async resource viewmodel (`ARES-NNN`) — spec v3.20

### ARES-001 — Initial state and command eligibility

**Given** a newly created async resource VM without an initial value
**When** (setup only)
**Then** its immutable state is `Idle` with no value or error
**And** load is enabled while reload and cancel are disabled
**And** no loader call or state notification occurred during construction
**And** a VM constructed with hint `h` reports hint `h`, and a VM constructed without one reports the empty string

### ARES-002 — Successful load publishes one ready state

**Given** an idle async resource VM and observers of its ordinary local and hub
property-change surfaces
**When** load starts and the current loader succeeds with a value
**Then** state progresses from `Loading` to `Ready(value)`
**And** each visible transition publishes exactly one ordinary idiomatic state
property pair
**And** reload is enabled while load and cancel are disabled after success

### ARES-003 — Loader failure has one presentation-state route

**Given** an idle async resource VM whose loader fails with a non-cancellation
error
**When** load is awaited or invoked through its fire-and-forget command
**Then** state becomes `Error` with that host error and no value
**And** the awaitable completes normally
**And** the same loader error is not also emitted by the async command error
channel
**And** reload is enabled for retry

### ARES-004 — Retry replaces error with ready

**Given** an async resource VM in `Error` after a failed load
**When** reload starts and its current loader succeeds
**Then** state progresses through `Loading` to `Ready(newValue)`
**And** the prior error is absent from both later snapshots

### ARES-005 — Initial cancellation restores idle

**Given** an initial load in progress with observed idiomatic cancellation
**When** cancel is invoked, including through the cancel command
**Then** the loader receives cancellation and the current state returns to
`Idle`
**And** no error state or async-command error is emitted
**And** repeated cancel while idle is inert

### ARES-006 — Retained reload exposes and restores the previous value

**Given** a retain-previous VM in `Ready(oldValue)`
**When** reload starts
**Then** `Loading` carries `oldValue`
**When** that current reload is cancelled
**Then** state restores `Ready(oldValue)` without cleaning it
**When** a later reload fails
**Then** `Error` carries `oldValue` and the current host error

### ARES-007 — Discard reload relinquishes the previous value at start

**Given** a default discard-previous VM in `Ready(oldValue)` with cleanup
**When** reload starts
**Then** `oldValue` is cleaned exactly once before value-less `Loading` is
observable
**And** cancellation restores `Idle`
**And** a later current failure is a value-less `Error`

### ARES-008 — Overlapping starts are latest-start-wins

**Given** an operation in `Loading`
**When** reload admits a newer operation before the older loader settles
**Then** the older loader receives cancellation and the newer identity is current
**When** both loaders later settle in either order
**Then** only the newer success or failure determines the final state
**And** the older completion causes no state or command notification

### ARES-009 — Stale success is cleaned without publication

**Given** cleanup and an older loader that returns a value despite cancellation
**When** a newer operation has already become current or completed
**Then** the stale returned ownership unit is cleaned exactly once
**And** it is never exposed by state, installed as stable state, or represented
by a property/command notification

### ARES-010 — Replacement and disposal clean every accepted ownership unit once

**Given** cleanup and successive current successful loads
**When** a newer value replaces a retained accepted value
**Then** the older ownership unit is cleaned exactly once
**When** the VM is disposed repeatedly
**Then** the current ownership unit is cleaned exactly once
**And** without cleanup no value is reflectively or implicitly disposed

### ARES-011 — Disposal cancels and makes late work inert

**Given** an async resource VM with work in progress and counted state/command
notifications
**When** the VM is disposed one or more times
**Then** current loader and async commands receive cancellation exactly once as
their host contract permits
**And** every command and direct intent is disabled or inert
**And** a load or reload issued from an observer of the `Disposed` publication
starts no loader and leaves the state externally unchanged (ADR-0244)
**When** the old loader later succeeds or fails despite cancellation
**Then** no state mutation, ordinary notification, command notification, or
application callback occurs
**And** a newly returned ownership unit is cleaned exactly once when cleanup is
configured

### ARES-012 — A loader's own cancellation restores the saved stable state

**Given** a current loader that ends with its flavor's native cancellation
signal, which the VM did not request: C# `OperationCanceledException` from
another token, Python `asyncio.CancelledError`, a TypeScript rejection whose
`name` is `"AbortError"`, Swift `CancellationError`, or Rust
`Err(VmxError::Cancelled)`
**When** this ends an initial load, a discard-mode reload from `Ready(oldValue)`,
or a retained reload from `Ready(oldValue)`
**Then** state returns to `Idle`, `Idle`, or `Ready(oldValue)`, as `Cancel`
restores it
**And** the awaitable intent completes normally, no `Error` state is installed,
and no async-command error is emitted
**And** the restored value is not cleaned, and the discarded value was cleaned
exactly once at reload start
**And** command eligibility matches the restored state
**When** a superseded loader ends with the same signal after a newer operation
became current
**Then** the newer operation stays current, and the superseded completion
causes no state or command notification

### ARES-013 — A cancelled discard retry from a value-less Error restores Error

**Given** a default discard-previous VM whose load failed, so it is a value-less
`Error`
**When** a reload starts and the VM cancels it before it completes
**Then** state returns to the value-less `Error`, and `Idle` is not observed
**And** no value is cleaned, and the reload intent completes without a command
error

### ARES-014 — Refresh loads from Idle and reloads from every other state

**Given** an async resource VM with a counting loader
**When** refresh is awaited while the VM is `Idle`
**Then** one loader call starts, and state progresses from `Loading` to
`Ready(value)` as for load
**When** refresh is awaited in `Ready` and again in `Error`
**Then** each call starts one reload, as reload would start it
**When** refresh is called while `Loading`
**Then** the older loader receives cancellation, and only the newer completion
determines the final state
**And** after each call settles, load is enabled only in `Idle`, reload only
outside `Idle`, and cancel only in `Loading`
**And** refresh after disposal calls no loader and publishes no notification

### ARES-015 — EnsureLoaded loads only when no value is current

**Given** an async resource VM with a counting loader
**When** ensure-loaded is awaited while the VM is `Idle`
**Then** one loader call starts, as for load
**When** ensure-loaded is awaited in `Error`
**Then** one reload starts, as a retry
**When** ensure-loaded is awaited in `Ready`
**Then** no loader call starts, and no state or command notification occurs
**When** ensure-loaded is called while `Loading`
**Then** no loader call starts, the current operation stays current, and the
call completes before that operation settles
**And** after each call settles, load is enabled only in `Idle`, reload only
outside `Idle`, and cancel only in `Loading`
**And** ensure-loaded after disposal calls no loader and publishes no
notification

### ARES-016 — Reset returns a loaded, failed or loading resource to Idle

**Given** an async resource VM with counted `State` notifications, under each
retention policy
**When** `Reset` is called while it is `Ready`, a value-bearing `Error`, a
value-less `Error`, or `Loading`
**Then** the state is `Idle` and exactly one `State` property-change is published
**And** `LoadCommand` can execute, and `ReloadCommand` and `CancelCommand` cannot
**When** `Reset` is called while it is `Idle`, or after the VM is disposed
**Then** no notification is published and the loader is not called

### ARES-017 — Reset releases owned values and makes in-flight work stale

**Given** an async resource VM with a cleanup callback and a loader that ignores
cancellation
**When** `Reset` is called while it is `Ready(v1)`
**Then** `v1` is cleaned exactly once
**When** a `RetainPrevious` reload is in flight as `Loading(v2)`, `Reset` is
called, and the loader then returns `late`
**Then** `v2` and `late` are each cleaned exactly once, `late` is never
installed, and the state stays `Idle` with no further notification
**And** the awaited `Reload` completes normally, and no async-command error is
emitted

### ARES-018 — A seeded VM starts in Ready without loading

**Given** an async resource VM constructed with an initial value `v`, a counting
loader, and observers of its ordinary local and hub property-change notifications
**When** (setup only)
**Then** its state and its stable state are `Ready(v)`
**And** no loader call and no notification occurred during construction
**And** load and cancel are disabled while reload is enabled
**When** `EnsureLoaded` is called, and then `Refresh` is called and its loader
returns `v2`
**Then** `EnsureLoaded` starts no load, and `Refresh` calls the loader once and
installs `Ready(v2)`
**And** a seed of `null`, `None` or `undefined` gives `Ready` where `T` admits it

### ARES-019 — A seed is an accepted value for retention and cleanup

**Given** an async resource VM constructed with an initial value `v` and a
cleanup callback
**When** a `DiscardPrevious` reload starts and is then cancelled
**Then** `v` is cleaned exactly once before the value-less `Loading`, and the
cancel restores `Idle`
**When** a `RetainPrevious` reload starts as `Loading(v)` and is then cancelled
**Then** `v` is not cleaned, and the cancel restores `Ready(v)`
**When** a `RetainPrevious` reload starts as `Loading(v)` and its loader fails
**Then** the state is `Error` and carries `v`, and `v` is not cleaned
**When** a `RetainPrevious` reload succeeds with `v2`, or `Reset` is called while
`Ready(v)`, or the VM is disposed one or more times
**Then** `v` is cleaned exactly once

### ARES-020 — The value-or accessor follows the state shape

**Given** a state of each legal shape: `Idle`, `Loading` without and with a
retained value, `Ready`, and `Error` without and with a retained value
**When** the value-or accessor reads it with a fallback
**Then** it returns the carried value for `Ready` and for a retained value, and
the fallback for the other shapes
**And** a carried value that is the host's null value is returned, not the
fallback

### ARES-021 — A reset whose cleanup starts a load publishes one State change

**Given** a `Ready(v1)` async resource VM and a counter of its `State` changes
**And** a loader that does not complete until the test releases it
**And** a cleanup callback that starts a load and waits until the counter sees
that load's change
**When** `Reset` is called
**Then** the counter holds exactly one `State` change since the call
**And** `State` is `Loading`
**And** when the cleanup callback disposes the resource instead, the reset
publishes no `State` change after the callback returns

### ARES-022 — An async resource reports the Component view-model type

**Given** an async resource VM
**When** its `Type` is read
**Then** it is `Component`

> Spec: `23-async-resource-vm.md` §2, ADR-0465.

______________________________________________________________________

## 33. Delayed work (`DLY-NNN`) — spec v3.30

Chapter 11 §6 and ADR-0219 define the scheduler and `DelayedTask`. Each test
injects the flavor's virtual-time test scheduler (chapter 11 §6.1) and
advances it.

### DLY-001 — a scheduled action runs once at its due time

**Given** a `DelayedTask` over a virtual-time scheduler at time 0
**When** an action is scheduled with a delay of 10 s
**Then** `IsPending` is `true`
**When** the scheduler is advanced by 9 s
**Then** the action has not run and `IsPending` is `true`
**When** the scheduler is advanced by 1 s more
**Then** the action has run once, and it read `IsPending` as `false`
**And** `IsPending` is `false`
**When** the scheduler is advanced by 10 s more
**Then** the action has still run only once

**Given** a `DelayedTask` whose action schedules itself again with a delay of
5 s until it has run three times
**When** the first schedule has a delay of 5 s and the scheduler is advanced by
30 s
**Then** the action ran at 5 s, 10 s and 15 s, and `IsPending` is `false`

### DLY-002 — a second schedule replaces the pending action and restarts the delay

**Given** a `DelayedTask` over a virtual-time scheduler at time 0
**When** action A is scheduled with a delay of 10 s
**And** the scheduler is advanced by 6 s
**And** action B is scheduled with a delay of 10 s
**And** the scheduler is advanced by 9 s, to 15 s
**Then** neither A nor B has run and `IsPending` is `true`
**When** the scheduler is advanced by 1 s more, to 16 s
**Then** B has run once
**And** A never runs, also after a further advance past 20 s

### DLY-003 — cancel prevents the pending action

**Given** a `DelayedTask` over a virtual-time scheduler with no pending action
**When** `cancel()` is called
**Then** nothing happens and `IsPending` is `false`
**When** an action is scheduled with a delay of 10 s and `cancel()` is called
at 4 s
**Then** `IsPending` is `false`
**And** the action does not run when the scheduler is advanced past 10 s
**When** a new action is scheduled after the cancel
**Then** the new action runs at its own due time

### DLY-004 — disposal cancels the pending action, and later calls have no effect

**Given** a `DelayedTask` over a virtual-time scheduler with a pending action
**When** the task is disposed twice
**Then** `IsPending` is `false`
**And** the action does not run when the scheduler is advanced past its due
time
**When** `schedule` and `cancel` are called after disposal
**Then** no error is raised, `IsPending` stays `false`, and the newly scheduled
action never runs
**And** the scheduler is still usable for other work

### DLY-005 — a failing action stays isolated, and the task stays usable

**Given** a `DelayedTask` over a virtual-time scheduler and an action that
fails (throws, raises or panics)
**When** the action is scheduled and the scheduler is advanced past its due
time
**Then** the failure does not reach the code that advances the scheduler, and
it follows the stream-fed route of chapter 03 §3.6
**And** `IsPending` is `false`
**When** a second action is scheduled and the scheduler is advanced past its
due time
**Then** the second action runs once

Swift actions cannot fail. The Swift test shows that the action type is a
non-throwing closure and that a second schedule after a run still runs.

> Exemptions: Swift structural.

______________________________________________________________________

## 34. Choice state (`CHOICE-NNN`) — spec v3.30

Chapter 14 §5 and ADR-0449 define `ChoiceState`, which holds one value among a
fixed list of values. It implements no capability interface, so its IDs do not
use the `CAP` prefix.

### CHOICE-001 — ChoiceState starts at the first value or at a valid initial value

**Given** the values a, b and c
**When** one `ChoiceState` is created without `initial`, and one with `initial` b
and an `enabled` that is false for b
**Then** `Current` is a in the first and b in the second, and `Values` is a, b, c
in both
**And** `Values` stays a, b, c when the caller then changes the list that it
passed. Rust takes ownership of the list, so its caller has none to change
**When** a `ChoiceState` is created with an empty list, with a, b, a, and with
`initial` z
**Then** each construction fails with the error that ADR-0449 names for the flavor

> Spec: `14-capabilities.md` §5.1, ADR-0449.

> Exemptions: Rust structural.

### CHOICE-002 — ChoiceState emits once per effective selection, in order

**Given** a `ChoiceState` over a, b, c and d with `enabled` false for d, and two
subscribers to `CurrentChanged`
**Then** no subscriber has received a value
**And** `CanSelect` is true for a, b and c, and false for d and for z
**When** `Select` is called with b, b, z and d
**Then** `Current` is b, and each subscriber received only b
**When** `Select(c)` is called, and the subscriber that receives c first calls
`Select(a)` during that delivery
**Then** each subscriber received b, c, a, and `Current` is a

> Spec: `14-capabilities.md` §5.2, ADR-0449.

### CHOICE-003 — ChoiceState option rows describe the values around the current one

**Given** a `ChoiceState` over a, b and c with `initial` b, a `label` that gives
A, B and C, and `enabled` false for c
**When** `Options` is read
**Then** the rows are a, b and c with the labels A, B and C
**And** `IsCurrent` is true only for b, `IsEnabled` only for a and b,
`IsBeforeCurrent` only for a, and `IsAfterCurrent` only for c
**When** a is selected
**Then** `IsCurrent` is true only for a, `IsAfterCurrent` only for b, and
`IsBeforeCurrent` for no row
**When** c becomes enabled and is selected
**Then** `IsCurrent` is true only for c, `IsBeforeCurrent` only for b, and
`IsAfterCurrent` for no row
**When** c becomes disabled
**Then** `Current` stays c, and the row of c is current and not enabled
**And** without `label`, the label of a string value is that string

> Spec: `14-capabilities.md` §5.1, §5.2 and §5.3, ADR-0449.

### CHOICE-004 — The ChoiceState select command selects its parameter

**Given** a `ChoiceState` over a, b and c with `enabled` false for c, a subscriber
to `CurrentChanged` that fails on every value, and then a subscriber to
`CanExecuteChanged` of the `SelectCommand`
**Then** `SelectCommand.CanExecute(p)` equals `CanSelect(p)` for a, b, c and z
**When** `SelectCommand.Execute` is called with c, z and a
**Then** `Current` stays a, and no `CanExecuteChanged` was raised
**When** `SelectCommand.Execute(b)` is called
**Then** `Current` is b, and `CanExecuteChanged` was raised once
**When** `Select(a)` is called
**Then** it returns normally, and `CanExecuteChanged` was raised once more
**And** each failure takes the stream-fed route of chapter 03 §3.6; Swift
subscribers cannot fail, so Swift attaches an ordinary one
**And** every read of `SelectCommand` returns the same command

> Spec: `14-capabilities.md` §5.2 and §5.4, `03-messages.md` §3.6, ADR-0449.

> Exemptions: Swift structural.

### CHOICE-005 — ChoiceState disposal completes the stream once and makes it inert

**Given** a `ChoiceState` over a, b and c with `initial` b, whose `SelectCommand`
was read, and a subscriber to `CurrentChanged`
**When** `Dispose()` is called twice, and then `Select(c)` and
`SelectCommand.Execute(c)`
**Then** the subscriber received one completion and no value
**And** `Current` is b and `Values` is a, b, c
**And** `CanSelect(c)` and `SelectCommand.CanExecute(c)` are false, and no row is
enabled
**And** a subscriber attached after disposal receives only a completion
**And** on a second helper that is disposed before its command is read, the
command read after disposal is inert too

> Spec: `14-capabilities.md` §5.5, ADR-0449.

______________________________________________________________________

## 35. Keyed composite (`KEYED-NNN`) — spec v3.30

Chapter 06 §10 and ADR-0452 define `KeyedCompositeVM`, a composite that opens one
child per key. In these entries a page is a child that records its construct,
destruct and dispose hooks.

### KEYED-001 — Open selects the child of a key, or creates, adds and selects a new one

**Given** a `Constructed` `KeyedCompositeVM` with `RetainAll`, and a subscriber to
its collection changes that reads `TryGet("a")` during the `Add`
**When** `Open("a", create)` is called
**Then** `create` ran once, with "a", and `Open` returned its page
**And** the page is a `Constructed` member and is `Current`, `ActiveKey` is "a",
and `TryGet("a")` returns the page, also in the subscriber
**And** `TryGet("b")` is null
**When** `Open("b", create)` and then `Open("a", create)` are called
**Then** the last call returned the first page without a call of `create`, and
`ActiveKey` is "a"
**When** a page is added with `Add` and becomes `Current`
**Then** `ActiveKey` is null
**When** `Current` is set to null
**Then** `ActiveKey` is null, and the composite still has the three children
**When** a second composite that is not constructed opens "a" and is then
constructed
**Then** the page was `Current` and `Destructed` before the construct, and it is
`Current` and `Constructed` after it

> Spec: `06-composite-vm.md` §10, ADR-0452.

### KEYED-002 — DisposeInactive ends the previous child after the switch, and RetainAll keeps it

**Given** a `Constructed` `KeyedCompositeVM` with the default retention, whose page
"a" is open, and one record of its hub messages and of the hooks of the pages
**When** `Open("b", create)` is called
**Then** the record is, in order: the construct of "b", the `Add`, one `Current`
message, the `Remove`, the destruct of "a" and the dispose of "a"
**And** "a" is `Disposed` and no member, `TryGet("a")` is null, and "b" is
`Current`
**When** `Current` is set to null, and then `Open("c", create)` is called
**Then** "b" is still a `Constructed` member with its key
**When** `Current` is set to the page "b"
**Then** "c" is still a `Constructed` member with its key
**When** `Open("c", create)` is called
**Then** `create` did not run, and "b" is `Disposed` and no member
**When** `Open("d", create)` is called, and a subscriber to the `Current` message
makes "c" current again
**Then** "c" stays `Current`, `Constructed` and keyed, and "d" is a member
**When** a second composite with the default retention opens "a", is destructed,
opens "b" and is constructed again
**Then** "a" is `Disposed` and no member, `TryGet("a")` is null, and "b" is the only
member, `Current` and `Constructed`
**When** a composite with `RetainAll` opens "a" and then "b"
**Then** "a" is a `Constructed` member that is not `Current`, and `TryGet("a")`
returns it

> Spec: `06-composite-vm.md` §10, ADR-0452.

### KEYED-003 — A failed create or construct keeps the previous child

**Given** a `Constructed` `KeyedCompositeVM` with the default retention, whose page
"a" is open
**When** `Open("b", create)` is called with a `create` that fails
**Then** the call raises that failure
**When** it is called with a `create` whose page fails in its construct hook
**Then** the call raises the failure of the add, and the page is `Disposed` and has
no parent
**When** it is called with a `create` that returns the page "a"
**Then** the call raises the duplicate-child error, and "a" is not disposed
**When** it is called with a `create` that returns a child of another composite,
and the construct hook of that child fails
**Then** the call raises the failure of the add, and the child is back in the other
composite and is not disposed
**And** after each of these calls "a" is the only member, `Current`, `Constructed`
and keyed, `TryGet("b")` is null, and the composite published nothing
**When** a page "b" opens, and the destruct hook of "a" fails
**Then** the call raises that failure, "b" is `Current` and keyed, and "a" is
`Disposed` and no member

> Spec: `06-composite-vm.md` §10, ADR-0452.

### KEYED-004 — Close ends a child, and a child that leaves in another way loses its key

**Given** a `Constructed` `KeyedCompositeVM` with `RetainAll` and the open pages "a"
to "f", of which "f" is `Current`
**When** `Close("x")`, `Close("a")` and `Close("f")` are called
**Then** they return false, true and true
**And** "a" and "f" are no members, and each was destructed and then disposed
**And** `Current` and `ActiveKey` are null
**When** "b" leaves through `Remove`, "c" through an index replacement, "d" through
an `Add` to another composite, and "e" through `Clear`
**Then** `TryGet` is null for each of these keys, and none of the pages was
destructed or disposed
**When** these four pages are added again with `Add`, and "d" becomes `Current`
**Then** `TryGet` is still null for each of the keys, and `ActiveKey` is null
**And** `Open("b", create)` calls `create`
**When** the composite is disposed
**Then** `TryGet("b")` and `ActiveKey` are null, and `Close("b")` returns false
**And** `Open("b", create)` raises the refusal of an add after disposal, and the
page that `create` returned is `Disposed`

> Spec: `06-composite-vm.md` §4.4 and §10, ADR-0452.

### KEYED-005 — One Open or Close at a time, and a reconstruct restores the active key

**Given** a `Constructed` `KeyedCompositeVM` with `RetainAll`, whose page "a" is open
**When** `Open("b", create)` is called with a `create` that calls `Open("c")` and
`Close("a")`
**Then** each inner call raises the re-entrant error, no page "c" was created, and
"a" is still open
**And** the outer call returns the page "b"
**When** `Open("c", create)` runs on one thread, and another thread calls
`Open("d")` and `Close("a")` before `create` returns
**Then** each call of the other thread raises the re-entrant error and changes
nothing
**When** `Open("a", create)` and then `Reconstruct()` are called
**Then** `Current` is the page "a", `ActiveKey` is "a", and every page is
`Constructed`
**When** `Current` is set to null, and `Reconstruct()` is called
**Then** `Current` is null
**When** `Open("a", create)` and `Destruct()` are called, "a" is removed, and
`Construct()` is called
**Then** `Current` is null

> Spec: `06-composite-vm.md` §3.2 and §10, ADR-0452.

> Exemptions: TypeScript single-thread.
