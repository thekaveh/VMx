# 14 — Capability micro-interfaces

Capability interfaces are small, opt-in contracts that describe **what a VM can
do**, not what it is. They never alter the shape of an existing VM type; a
`ComponentVM`, `CompositeVM`, `GroupVM`, or `AggregateVM` is unchanged unless it
chooses (or its consumer chooses, via a wrapper) to additionally implement one
or more capabilities.

This chapter lists the 22 capability interfaces, their members, and the rules
that govern how they compose with the existing VM hierarchy. §5 adds the
`ChoiceState` helper, which holds one value among several.

## 1. Why capability interfaces

The legacy 2012 VMx encoded most user-visible behavior as small marker /
behavior interfaces (e.g., `ISelectable`, `IExpandable`, `INewCreatable`). The
current VMx replaces that with fewer, broader VM types. The two styles are not
mutually exclusive: capability interfaces give consumers a way to write
**capability-based code** ("show a Close button if and only if the VM is
`IClosable`") without changing the shape of the base VM types.

See ADR-0010 for the rationale and the decision to absorb these interfaces
additively rather than restructuring the existing VM hierarchy around them.

## 2. The 22 capabilities

Capabilities are grouped into **families by intent**. The families are a
documentation aid only — every capability is an independent, opt-in contract,
and a VM may implement any subset across any families:

| Family (section)          | Capabilities                                                     |
| ------------------------- | ---------------------------------------------------------------- |
| Selection (§2.1)          | `ISelectable`, `IDeselectable`, `ISelectionTogglable`            |
| Expansion (§2.2)          | `IExpandable`, `ICollapsible`, `IExpansionTogglable`             |
| Lifecycle (§2.3)          | `IConstructable`, `IDestructable`, `IReconstructable`            |
| Dialog / form (§2.4)      | `IClosable`, `IApprovable`, `ICancelable`                        |
| Search (§2.5)             | `ISearchable`                                                    |
| Filter (§2.6)             | `IFilterable<TItem>`                                             |
| CRUD verbs (§2.7)         | `INewCreatable`, `IDeletable<T>`, `IUpdatable<T>`, `ISavable<T>` |
| Container-current (§2.8)  | `ICurrentDeletable`, `ICurrentUpdatable`                         |
| Generic management (§2.9) | `IManagable<T>`                                                  |
| Paging (§2.10)            | `IPageable`                                                      |

The per-verb granularity — the three-member selection/expansion **triples** and
the four-interface CRUD verb cluster, rather than one combined toggle interface
or one parameterized `ICrud<T>` — is **deliberate, not accidental**. It is the
whole point of capability micro-interfaces (ADR-0010): a VM advertises *exactly*
the verbs it supports, and a consumer depends on *exactly* the verb it renders.
The per-cluster decision to keep these families granular at v3 (rather than
collapse them, a rejected breaking re-shaping) is recorded in ADR-0057. The
composition relationship between the singular verbs and the `…Togglable` member
of each triple is made explicit in §2.1 and §2.2, and the CRUD parameterization
in §2.7.

### 2.1 Selection capabilities

```
ISelectable:
    can_select() : bool
    select() : void

IDeselectable:
    can_deselect() : bool
    deselect() : void

ISelectionTogglable:
    can_toggle_selection() : bool
    toggle_selection() : void
```

`ISelectionTogglable` is **not** merely the conjunction of `ISelectable` and
`IDeselectable`. A VM may implement the two singular verbs (a list row that can
select and clear itself) without offering a single toggle affordance, and a VM
may implement `ISelectionTogglable` alone (a checkbox-style row whose only
exposed action is "flip my selection") without exposing standalone `select()` /
`deselect()`. When all three are present, `toggle_selection()` is expected to
delegate to `select()` / `deselect()`, but `can_toggle_selection()` is a
capability in its own right — it need not equal `can_select() || can_deselect()`.
Keeping the three as separate opt-in contracts lets a consumer bind to precisely
the affordance it renders (ADR-0010, ADR-0057).

### 2.2 Expansion capabilities

```
IExpandable:
    IsExpanded : bool        # read-only on this contract; setter (if any) is
                             # provided by the concrete VM
    can_expand() : bool
    expand() : void

ICollapsible:
    can_collapse() : bool
    collapse() : void

IExpansionTogglable:
    can_toggle_expansion() : bool
    toggle_expansion() : void
```

As with the selection triple (§2.1), `IExpansionTogglable` is a distinct opt-in
contract, **not** an implied `IExpandable + ICollapsible`. A tree node may offer
a single disclosure "toggle" control without exposing separate expand/collapse
verbs, or expose the two directional verbs without a combined toggle. When all
three are present, `toggle_expansion()` delegates to `expand()` / `collapse()`,
while `can_toggle_expansion()` is reported independently.

### 2.3 Lifecycle capabilities

```
IConstructable:
    can_construct() : bool
    construct() : void / async

IDestructable:
    can_destruct() : bool
    destruct() : void / async

IReconstructable:
    can_reconstruct() : bool
    reconstruct() : void / async
```

The three lifecycle capabilities mirror the operations already defined in
`02-lifecycle.md`. A VM that implements the full lifecycle (every VM in the
core library) implements all three by virtue of its base type. The interfaces
exist so that **consumers** can express dependencies on partial lifecycles —
for example, a button binding that only requires `IReconstructable`.

### 2.4 Dialog / form capabilities

```
IClosable:
    can_close() : bool
    close() : void

IApprovable:
    can_approve() : bool
    approve() : void

ICancelable:
    can_cancel() : bool
    cancel() : void
```

### 2.5 Search capability

```
ISearchable:
    SearchTerm : string      # read/write; the implementing class decides
                             # whether a change publishes a message (§3 rule 6)
    can_search() : bool
    search() : void          # apply current SearchTerm
```

### 2.6 Filter capability

```
IFilterable<TItem>:
    Filter : Predicate<TItem>?  # null means no filter; setter triggers re-filter
    can_filter() : bool         # whether filtering is currently allowed
```

The capability says nothing about _how_ the filtered view is exposed (an
observable, a paged slice, a snapshot) — that is the concrete collection's
responsibility. `SearchableState<TItem>` (per ADR-0014) is a separate helper,
not an `IFilterable` implementation and not a builder over it. It takes a
search term and an `(item, term)` predicate and publishes the filtered items of
its source (chapter 06 §8). No VMx type implements `IFilterable<TItem>`:
`FilteredCompositeVM` (chapter 06 §9) does not, and no helper in chapter 21 does.

See ADR-0022.

### 2.7 CRUD capabilities

```
INewCreatable:
    can_create_new() : bool
    create_new() : void

IDeletable<T>:
    can_delete(item: T) : bool
    delete(item: T) : void

IUpdatable<T>:
    can_update(item: T) : bool
    update(item: T) : void

ISavable<T>:
    can_save(item: T) : bool
    save(item: T) : void
```

The CRUD cluster is **four independent verb capabilities, each parameterized by
the item type it operates on** (`<T>`), not one monolithic `ICrud<T>`:

- `INewCreatable` is **unparameterized** — creation produces a new item and so
  takes no existing item argument.
- `IDeletable<T>`, `IUpdatable<T>`, and `ISavable<T>` each take the target
  `item: T`, where `<T>` is the item type the verb acts on (fixed per
  implementing VM).

Splitting them lets a VM advertise the precise mutation subset it supports — a
read-and-create-only surface implements `INewCreatable` alone; an append-only
log implements `INewCreatable` + `ISavable<T>` with no delete/update. A single
parameterized `ICrud<T>` would force every implementer to advertise (and
no-op-or-throw) verbs it does not offer, defeating the opt-in discrimination
that is the point of these interfaces (ADR-0010, ADR-0057). The §2.8
container-current pair (`ICurrentDeletable` / `ICurrentUpdatable`) are the
**item-argument-free** variants of `IDeletable<T>` / `IUpdatable<T>` that act on
the implementing container's own `Current` selection instead of a passed item.

### 2.8 Container-current capabilities

```
ICurrentDeletable:
    can_delete_current() : bool
    delete_current() : void

ICurrentUpdatable:
    can_update_current() : bool
    update_current() : void
```

### 2.9 Generic management capability

```
IManagable<T>:
    can_manage(item: T) : bool
    manage(item: T) : void
```

`IManagable<T>` is the **generic escape-hatch management capability**: `manage(item)`
routes the consumer to whatever item-scoped management surface the implementing VM
defines (open an editor/detail view for `item`, invoke a context action, etc.), and
`can_manage(item)` reports whether that action is currently available for `item`.
Unlike the specific CRUD verbs (§2.7) it prescribes **no** concrete effect — it
exists so a consumer can advertise a single "Manage…" affordance for VMs whose
management action does not map onto create/update/delete/save. As with every verb
capability (§3 Rule 4), `manage(item)` must not be called when `can_manage(item)`
is `false`; doing so is implementation-defined. `IManagable<T>` is intentionally
retained as a thin, behaviour-agnostic contract; ADR-0051 records the decision to
define its semantics in place rather than drop it, and ADR-0057 records the
per-cluster decision to **keep** the selection/expansion triples and the CRUD
cluster granular (the family taxonomy and composition relationships are made
explicit in §2 / §2.1 / §2.2 / §2.7) rather than collapse them — a rejected
breaking re-shaping of the capability surface.

### 2.10 Paging capability

```
IPageable:
    PageSize         : int   # mutable; 0 means "all items in one page"
    CurrentPageIndex : int   # mutable; clamped to [0, max(0, PageCount-1)]
                             # (an empty source has PageCount == 0 and clamps to 0 — see 21 §5.4)
    PageCount        : int   # derived: ceil(itemCount / PageSize), or 1 when PageSize == 0
    IsPagingEnabled  : bool  # derived: PageSize > 0
    move_to_first_page()     # no-op when CurrentPageIndex == 0
    move_to_previous_page()  # no-op at lower bound
    move_to_next_page()      # no-op at upper bound
    move_to_last_page()      # no-op when at last page
```

The capability describes the _navigation surface_ of a paged view; the
underlying composition is not mutated. `PagedComposition<TVM>` (see
chapter 21) is the canonical helper that decorates any composition with
this capability.

See ADR-0023.

## 3. Rules

1. **Additive only.** Adding a capability interface to a VM type is a
   non-breaking change. Removing one is a breaking change.
1. **No implicit implementation.** The core VM types (`ComponentVM`,
   `CompositeVM`, `GroupVM`, `AggregateVM`) do NOT automatically implement
   capability interfaces beyond the trivially-satisfied lifecycle three
   (`IConstructable`, `IDestructable`, `IReconstructable`). Consumers wanting
   capability-based dispatch must either (a) subclass and implement, or (b)
   use a wrapper that adds the capability.
1. **Capability composition.** A single VM may implement any number of
   capabilities. There is no exclusivity constraint.
1. **`can_*` precedes the verb.** Every capability whose verb can be invalid
   also exposes a `can_*` predicate, and the verb must not be called when
   `can_*` returns false — calling regardless is implementation-defined
   behavior (typically a raised exception or a no-op, decided per
   implementation). Verb families defined as bound-safe need no predicate:
   `IPageable`'s `move_to_*` methods (§2.10) clamp at the page bounds by
   contract, so every call is legal. (Scoped in v2.5.0 via ADR-0038.)
1. **Per-language idiom.** Capability interfaces follow the per-language
   identifier convention from ADR-0006 (PascalCase members in C#, snake_case
   members in Python and Rust, and camelCase members in TypeScript and Swift).
   Swift protocols and Rust traits drop the `I` prefix (`Filterable`,
   `Expandable`; ADR-0006, and ADR-0059 §2.3 for Swift). Python drops it for
   `Filterable` and `Pageable` only (ADR-0009 §2.6). The conceptual surface is
   identical.
1. **Capabilities do not subscribe to the hub on their own.** Capability
   interfaces define member contracts only. Any change-notification side
   effects (e.g., `PropertyChangedMessage` when `SearchTerm` mutates) come
   from the implementing class, not from the capability interface.

## 4. Capability-aware consumers

A consumer that wants to render a context menu of available actions for a VM
might write (pseudo-code):

```
actions = []
if vm is ISelectable:           actions.append("Select")
if vm is IExpandable:           actions.append("Expand")
if vm is IClosable:             actions.append("Close")
if vm is INewCreatable:         actions.append("New")
if vm is ICurrentDeletable:     actions.append("Delete current")
```

Each branch is independent. The consumer needs no knowledge of the VM's
concrete type.

`vm is X` stands for each flavor's capability test (ADR-0494):

| Flavor     | Capability test                                                                                                                                                                                                                                                                                                                         |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| C#         | `vm is ISelectable selectable`                                                                                                                                                                                                                                                                                                          |
| Python     | `isinstance(vm, ISelectable)` on the capability ABCs                                                                                                                                                                                                                                                                                    |
| TypeScript | `hasCapability(vm, "ISelectable")`, or `asCapability(vm, "ISelectable")`, which returns the typed interface or `undefined` (ADR-0345). A class implements a capability only after its constructor calls `declareCapabilities(this, "ISelectable")`; a matching shape without the declaration is not the capability (rule 2, `CAP-020`). |
| Swift      | `vm as? Selectable`                                                                                                                                                                                                                                                                                                                     |
| Rust       | A trait bound such as `T: Selectable`, checked at compile time. Rust has no general runtime capability query; `walk_expanded` reads the node's `TreeNode::expandable()` hook (chapter 13 §5).                                                                                                                                           |

## 5. ChoiceState helper

`ChoiceState<T>` holds one current value among a fixed list of values, as a
segmented control or a group of option cards shows it (ADR-0449). It is a state
helper like `ExpandableState` (chapter 05 §8): a view-model owns it and
delegates to it. It implements no capability interface, owns no view-model and
publishes nothing on a message hub. The owning view-model forwards
`CurrentChanged` to its own property notification (§3 rule 6).

```
ChoiceState<T>:
    Values : list of T                      # the constructor list, in order; read-only
    Current : T                             # the selected value; read-only
    CurrentChanged : Observable<T>          # emits the new value on every effective change
    CanSelect(value) : bool
    Select(value)
    Options : list of ChoiceOption<T>       # one row per value, computed on read
    SelectCommand : Command<T>              # CanSelect(p) / Select(p)
    Dispose()

ChoiceOption<T>:
    Value : T
    Label : string
    IsCurrent, IsEnabled, IsBeforeCurrent, IsAfterCurrent : bool
```

### 5.1 Construction

1. Construction takes the values, and optionally `initial`, `label` and
   `enabled`. `Current` starts at `initial`, or at the first value.
1. Construction fails for an empty list, for a list that holds a value twice,
   and for an `initial` that is not in the list. ADR-0449 names the error of each
   flavor.
1. The helper keeps its own copy of the list. `Values` never changes.
1. `label(value)` gives the text of a value. The default is the flavor's text form
   of the value, and the text form of a string is the string itself. The core
   never localizes a label (chapter 17).
1. `enabled(value)` tells whether a value can be selected. By default every value
   can. Construction does not call it, so `initial` can be a disabled value.
1. The helper does not observe what `enabled` reads. When that changes, the owner
   calls `SelectCommand.RaiseCanExecuteChanged()` (chapter 04 §4.3) and
   republishes its options property.
1. Values are compared with the flavor's default equality. A value that this
   equality does not hold equal to itself, such as a NaN in Swift and Rust, is
   never found in `Values`, so nothing can select it.

### 5.2 Selection and change notification

1. `CanSelect(value)` is true when the helper is not disposed, `value` is in
   `Values`, and `enabled(value)` is true. It is true for the current value too,
   when that value is enabled.
1. `Select(value)` does nothing when `CanSelect(value)` is false or when `value`
   is current. Otherwise it changes `Current` and emits the new value once.
1. `Current` and each emitted value are elements of `Values`, also when the caller
   passed another value that equals the element.
1. A current value that becomes disabled stays current.
1. `CurrentChanged` is a hot stream without replay. A subscriber may call
   `Select` while it receives a value: `Current` changes at once, and the helper
   finishes delivering the first value to every subscriber before it delivers the
   new one. Every subscriber receives the changes in order, and the last value it
   receives is `Current`.
1. A subscriber that fails does not stop the delivery to the other subscribers
   or to the trigger of §5.4, and the `Select` call returns normally. The stream
   is stream-fed (chapter 03 §3.6).
1. `Select` compares values and calls `enabled` before it changes anything. A
   failure there reaches the caller, and nothing changes.

### 5.3 Option rows

`Options` gives one `ChoiceOption` for each value, in the order of `Values`. The
rows of one read describe one current value:

| Field             | Value                                                     |
| ----------------- | --------------------------------------------------------- |
| `Value`           | the value                                                 |
| `Label`           | `label(value)`                                            |
| `IsCurrent`       | true for the row of `Current`                             |
| `IsEnabled`       | `CanSelect(value)`                                        |
| `IsBeforeCurrent` | true for the row directly before the current row; no wrap |
| `IsAfterCurrent`  | true for the row directly after the current row; no wrap  |

When the first row is current, no row has `IsBeforeCurrent`. When the last row is
current, no row has `IsAfterCurrent`.

### 5.4 Select command

`SelectCommand` is a parameterized relay command (chapter 04). It follows the
rules of the expansion commands (chapter 05 §8.1):

1. Its predicate is `CanSelect(p)`, and its task calls `Select(p)`.
1. It raises `CanExecuteChanged` once for every effective change. A `Select` that
   changes nothing raises nothing.
1. Every read returns the same command. In Rust, every call returns a clone of the
   same command, and clones of the helper share it.
1. The command is built on its first read. A helper whose command is never read
   holds no trigger subscription, and its disposal builds no command.
1. The helper owns the command. Callers do not dispose it.
1. The parameter rules of chapter 04 apply. In C#, the command of a helper over a
   reference type refuses a null parameter (ADR-0312). `Select(null)` accepts it
   when null is one of the values.

### 5.5 Threading and disposal

1. The Rust helper is `Send + Sync`. Under concurrent changes there, an older value
   is skipped when a newer change commits before it publishes, so the stream ends
   on the current value. In the other flavors the helper is used from one thread.
1. `Dispose()` disposes the select command if it was read, then completes
   `CurrentChanged`. It runs both steps and rethrows the first failure. A second
   call does nothing.
1. After disposal `Values` and `Current` keep their value, `CanSelect` is false for
   every value, no row is enabled, and `Select` does nothing. The command is inert
   (ADR-0068), also when it is first read after disposal.
1. A subscriber may dispose the helper while it receives a value. The stream
   completes once. A subscriber that has not yet received the value in progress may
   miss it.

## 6. Conformance

Chapter 12 §15 holds the `CAP` IDs, §34 holds the `CHOICE` IDs, and §30 holds the
`DISP` IDs. Each `CAP` test checks that the interface is in the flavor's public
surface and that its members have the documented signatures. Where a semantic
contract applies, a fixture class must satisfy it. The table maps each ID to the
rules of this chapter, and chapter 12 states the behavior of each ID.

| IDs                             | Rules                                                                      |
| ------------------------------- | -------------------------------------------------------------------------- |
| `CAP-001`..`CAP-003`            | §2.1 selection capabilities                                                |
| `CAP-004`..`CAP-006`            | §2.2 expansion capabilities                                                |
| `CAP-007`, `CAP-009`, `CAP-010` | §2.4 dialog / form capabilities                                            |
| `CAP-008`                       | §2.5 search capability                                                     |
| `CAP-011`, `CAP-013`..`CAP-015` | §2.7 CRUD capabilities                                                     |
| `CAP-012`                       | §2.9 generic management capability                                         |
| `CAP-016`, `CAP-017`            | §2.8 container-current capabilities                                        |
| `CAP-018`                       | §2.3 lifecycle capabilities                                                |
| `CAP-019`                       | §3 rule 3, capability composition                                          |
| `CAP-020`                       | §3 rule 2, no implicit implementation                                      |
| `CAP-021`                       | §2.6 filter capability                                                     |
| `CAP-022`                       | §2.10 paging capability                                                    |
| `CHOICE-001`..`CHOICE-005`      | §5 `ChoiceState` helper                                                    |
| `DISP-005`                      | state helpers that implement capability behavior (chapter 01 §4, ADR-0084) |
