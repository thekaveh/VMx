# 6.7. Builders, Collections & Tree Utilities

## 6.7.1. When To Use It

Use this area when the question is how to construct primitives, how to expose
observable collections, or how to traverse an existing VM tree.

## 6.7.2. Shape And Ownership

Four groups live here:

- immutable fluent builders and additive `create` helpers
- opt-in collection primitives such as `ServicedObservableCollection`,
  `KeyedServicedObservableCollection`, `ObservableList`,
  `ObservableDictionary`, `PagedComposition`, and
  `TokenPagedComposition`
- the read-only `AggregateChangeStream` fan-in helper for dynamic membership
- traversal helpers such as `walk`, `find`, `walk_expanded`, and `children_of`

These pieces are deliberately separate from the core hierarchy so you can opt
into them only where they help.

A subclass constructor takes the same option names as the builder and `create`: `model`, `children`, `current`, `childModelToChildViewModel` and `component1` to `component6` (Python: `child_model_to_child_view_model`, `component_1` to `component_6`). A constructor without `children` builds an empty `CompositeVM` or `GroupVM`; the builder and `create` require `children`. The older constructor names (`initialModel`, `childrenFactory`, `currentSelector`, `factory1`, ...) are deprecated aliases that each flavor removes in its next major version (ADR-0325).

The core `CompositeVM` / `GroupVM` child surface is a different concern. Both
implement the [VM Collection Contract](vm-collection-contract.md), including
atomic identity-preserving move; selection is a composite-only extension.

A built command or child view-model stays alive after the view-model that
built it is disposed, unless something disposes it. A child that you add to a
`CompositeVM` or `GroupVM` belongs to that container, which disposes it
(`LIFE-013`).

A view-model that keeps what it builds owns it: `this.own(builder.build())` in
TypeScript, `Own(builder.Build())` in C#, and `self._own(builder.build())` in
Python. In Swift and Rust, `own` takes a closure and returns no value:
`own { command.dispose() }` in Swift, and
`vm.own(move || command.dispose())` in Rust, with a clone of the command. To
dispose a built child view-model before its owner, register it as a member
instead. See
[Owning Long-Lived Resources](viewmodel-families/component-family.md#6236-owning-long-lived-resources)
and
[Children Of A Leaf View-Model](viewmodel-families/component-family.md#6237-children-of-a-leaf-view-model).

A view-model subclass that adds its own options or commands is constructed with
its own constructor, not with a builder. The constructor takes the library
option names (`name`, `hint`, `model`, `hub`, `dispatcher`) and its own options,
and passes the library options to the base constructor. Its parameter types make
the required options required, so the compiler or type checker reports a missing
one. In C#, where a null reference compiles, the constructor also calls
`BuilderValidationException.Require`. The notes-showcase `NoteVM` follows this
pattern. VMx has no builder base class and no factory setter on the library
builders (ADR-0326).

### 6.7.2.1. Reusable Builder Recipes

Builders have no `validate()` or `tryBuild()` (ADR-0359). `build()` reports the first missing
required field, in the order of chapter 10 §3. Catch `BuilderValidationError` (C#
`BuilderValidationException`), or match `Err(VmxError::BuilderValidation(..))` in Rust.

To share configuration, write a function that takes a builder and returns a builder.
Builders are immutable, so every call starts from its own builder, two builds never share a
view-model, and a setter called after the recipe replaces the recipe's value.

TypeScript:

<!-- checked-snippet: langs/typescript/tests/unit/builderRecipe.test.ts#builder-recipe -->

```typescript
const panel = (builder: ComponentVMBuilder): ComponentVMBuilder =>
  builder.services(hub, dispatcher).hint("panel");

const first = panel(ComponentVM.builder().name("first")).build();
const second = panel(ComponentVM.builder().name("second")).hint("local").build();
```

Python:

<!-- checked-snippet: langs/python/tests/unit/components/test_builder_recipe.py#builder-recipe -->

```python
def panel(builder: ComponentVMBuilder) -> ComponentVMBuilder:
    return builder.services(hub, dispatcher).hint("panel")

first = panel(ComponentVM.builder().name("first")).build()
second = panel(ComponentVM.builder().name("second")).hint("local").build()
```

In C#, write `static ComponentVMBuilder Panel(ComponentVMBuilder builder) => builder.Services(hub, dispatcher).Hint("panel");`.
In Swift, write `func panel(_ builder: ComponentVMBuilder) -> ComponentVMBuilder`.
In Rust, write a function that takes the builder by value and returns the builder that its
`services` call returns, because Rust builders are consumed by `build(self)`.

A recipe should set only optional fields and services. Leave `name` and the model to the
call site, so each view-model keeps its own identity. Recipes apply to the library builders.
A view-model subclass uses its own constructor, not a builder (ADR-0326).

## 6.7.3. Lifecycle And Messaging

The main operational rules:

- builders are immutable and reusable
- required fields validate on `Build()`
- `ObservableList` and VM container batching are independent scopes
- `ObservableList` whole-list replacement emits one Reset; see
  [ObservableList Whole-List Refresh](#679-observablelist-whole-list-refresh)
- `ObservableList` has one any-change stream: `collection_changed()` in Rust,
  `collectionChanged` in TypeScript and Swift, `on_collection_changed` in Python,
  and `CollectionChanged` in C#. It fires once for each effective change, after
  the granular event and before `Count` (ADR-0304).
- `ServicedObservableCollection` publishes local collection events before hub
  messages
- a failing local collection subscriber does not suppress the hub message; C#
  and Python rethrow the first failure after the hub send (ADR-0171)
- a failing subscriber skips no later notification step: `ObservableList`
  still sends `Count`, and a failing key-view subscriber skips no dictionary
  event or hub message (ADR-0220); `TokenPagedComposition` load and refresh
  steps follow the same rule, and a failing subscriber skips no later step of
  them (ADR-0239)
- `KeyedServicedObservableCollection` adds a captured-key index without
  changing the ordered serviced message contract
- `TokenPagedComposition` uses `null` as its first and last token, so a C#
  value cursor is `int?` rather than `int`; a non-nullable value token is
  rejected at construction
- `TokenPagedComposition` keeps its loaded items and continuation token
  describing one prefix
- a `TokenPagedComposition` refresh whose first page matches a longer
  accumulator keeps the prior token, so the next load continues after the last
  loaded item
- a shorter empty or terminal first page replaces the accumulator; a load or
  refresh superseded by a later one commits nothing
- `TokenPagedComposition` never disposes its items; the caller owns them, also after a
  replacing refresh and after `dispose()` (ADR-0273)
- with the optional `cleanupItem`, the pager hands each item it displaces, drops
  uncommitted or holds at disposal back to the caller, once (ADR-0301)
- `restore(items, nextToken)` installs a saved prefix without a fetch, and
  `reset()` returns to the never-loaded state; both supersede a load or refresh
  in flight (ADR-0454). With `cleanupItem`, do not restore an item that the pager
  still holds or has released
- a superseded run is not cancelled, so its command admits no new run until the
  fetch ends. To show the first page at once after `reset()`, run the refresh
  command
- `restore` and `reset` are not commands, so they start no loading indicator and
  clear no error. The recipe in [Token-Paged Fetch Failures](#6711-token-paged-fetch-failures) shows what a view does
  before such a call
- tree utilities are pure reads; they do not trigger lifecycle transitions

Batch handles, paging helpers, disposable collections, and frozen projections
have type-specific terminal behavior cataloged in the
[Disposal Contract](disposal-contract.md). Serviced collections remain
non-owning and never dispose their items.

## 6.7.4. Dynamic Aggregate Change Stream

Use `AggregateChangeStream<T>` when one host adapter must invalidate for both a
live collection's membership and a selected local stream from every current
distinct member. It is a standalone, read-only fan-in helper: it does not add
mutation methods to a collection, create synthetic revision state, or route
member changes through the message hub.

VMx supplies the additive `ObservableMembershipSource<T>` capability on four
source families:

| Supported source                    | Membership meaning                         |
| ----------------------------------- | ------------------------------------------ |
| `CompositeVM`                       | Ordered selectable child membership        |
| `GroupVM`                           | Ordered non-selectable child membership    |
| `ServicedObservableCollection`      | Ordered caller-owned item membership       |
| `KeyedServicedObservableCollection` | Ordered caller-owned keyed item membership |

The capability exposes only an ordered snapshot and a disposable structural
subscription. Every structural pulse causes a committed resnapshot. Add,
remove, replace, move, and reset therefore share one portable path, including
duplicate-reference refcounts and final-removal detachment.

Each output is an `AggregateChange<T>` provenance envelope:

| Reason       | Item    | Meaning                                                            |
| ------------ | ------- | ------------------------------------------------------------------ |
| `Initial`    | absent  | Optional subscriber-local seed after current observation is ready  |
| `Membership` | absent  | One committed structural resynchronization                         |
| `Item`       | present | The identified current member's selected stream emitted            |
| `Batch`      | absent  | One or more changes coalesced by an explicit outer aggregate batch |

The envelope is not a membership snapshot or domain value. An invalidation-only
consumer can ignore its fields; a renderer that needs the changed member can
use `Item` provenance directly.

Construction accepts a selector, so the observed stream may belong to nested
state rather than to the member itself. For example, TypeScript can follow a
cell's nested model state:

```typescript
import {
  AggregateChangeReason,
  AggregateChangeStream,
} from "@thekaveh/vmx";

const aggregate = new AggregateChangeStream(
  cells,
  (cell) => cell.model.state.propertyChanged,
);

const subscription = aggregate
  .observe({ emitInitial: true })
  .subscribe((change) => {
    if (change.reason === AggregateChangeReason.Item) {
      invalidateCell(change.item);
    } else {
      invalidateCanvas();
    }
  });
```

When the member itself is a component, use the standard convenience instead of
repeating that selector:

| Flavor     | Component convenience                           |
| ---------- | ----------------------------------------------- |
| C#         | `AggregateChangeStream.ForComponents(source)`   |
| Python     | `AggregateChangeStream.for_components(source)`  |
| TypeScript | `AggregateChangeStream.forComponents(source)`   |
| Swift      | `AggregateChangeStream.forComponents(source)`   |
| Rust       | `AggregateChangeStream::for_components(source)` |

Selector or selected-subscription setup failure has aggregate-wide terminal
semantics. During construction it throws before an aggregate is returned.
During a later membership reconciliation, VMx transactionally detaches the
structural, staged, and already admitted subscriptions before terminating the
aggregate output with that failure; no partially observed membership remains.

That setup path is different from an event after a selected subscription was
admitted. Selected streams are expected to be non-failing, and Swift and Rust
encode that in their stream types. In the Rx flavors, an unexpected
selected-stream error (or normal completion) ends only that member's current
membership epoch; it does not fail the aggregate or affect other members.
Final removal followed by re-add is what establishes a fresh epoch and
subscription.

Aggregate coalescing is explicit and nested. Hub batching has no portable
completion callback, so combine the scopes at the mutation boundary when one
aggregate pulse and ordered hub delivery must cover the same operation:

```typescript
aggregate.withBatch(() =>
  hub.batch(() => {
    cells.replaceAll(nextCells);
    selected.model.state.refresh();
  }),
);
```

Equivalent APIs are `Batch` in C#, the `batch()` context manager in Python,
`withBatch` in Swift, and `batch` in Rust. Empty scopes emit nothing; a dirty
outermost scope emits one `Batch` even when its body exits with an error.
That envelope goes only to subscriptions active when at least one coalesced
change was admitted. A subscriber joining after all dirtying changes receives
no batch history; it becomes eligible only if a later change occurs before the
outer scope exits.

The host owns the aggregate and its output subscription. Call `dispose` when
the adapter stops: disposal is idempotent and detaches the structural and
selected subscriptions owned by the aggregate. It never disposes, reparents,
removes, or otherwise owns source items.

`ObservableDictionary`, paging projections, and filtered projections are
excluded because their public element identity or visible-membership meaning
needs a separate projection contract. This dynamic fan-in is the decision in
[ADR-0098](../../../spec/ADRs/0098-dynamic-aggregate-change-stream.md). It is
different from [ADR-0095](../../../spec/ADRs/0095-cross-flavor-subscribe-value.md)
`subscribeValue`, which reevaluates selected state for one fixed sender and
does not track changing collection membership.

## 6.7.5. Choosing A Collection

| Need                                                                       | Choose                                           |
| -------------------------------------------------------------------------- | ------------------------------------------------ |
| Local granular item streams, a `Count` channel, and nested batch scopes    | `ObservableList<T>`                              |
| Ordered caller-owned items with local changes and optional hub publication | `ServicedObservableCollection<T>`                |
| The same ordered contract plus stable-key lookup, upsert, and deletion     | `KeyedServicedObservableCollection<TKey, TItem>` |
| Two independent keys, dictionary-entry iteration, and live key views       | `ObservableDictionary<TKey1, TKey2, TValue>`     |
| Child construction/destruction, parent membership, or composite selection  | `GroupVM` / `CompositeVM` child collections      |

These contracts are deliberately separate. Choose the unkeyed serviced type
when positional access and ordered iteration are sufficient. Choose the keyed
serviced type when callers would otherwise snapshot and scan that same ordered
list by one stable domain key. Choose `ObservableDictionary` when the public
shape really is a two-key dictionary: it iterates entries rather than bare
stored values and does not substitute for list-compatible positions and
messages.

Neither serviced type batches, publishes a `Count` channel, implements the VM
child-collection lifecycle interfaces, or owns its items. A `GroupVM` or
`CompositeVM` child collection does own membership and lifecycle; use it when
contained values are children rather than caller-owned data.

## 6.7.6. Cross-Language Surface

| Primitive                                                      | Purpose                                          |
| -------------------------------------------------------------- | ------------------------------------------------ |
| Builders                                                       | immutable fluent construction with validation    |
| `ServicedObservableCollection<T>`                              | local changes plus optional hub publication      |
| `KeyedServicedObservableCollection<TKey, TItem>`               | ordered serviced changes plus captured-key index |
| `ObservableList<T>`                                            | granular events plus atomic whole-list replace   |
| `ObservableDictionary<K1, K2, V>`                              | dual-key observable lookup plus live key views   |
| `PagedComposition<TVM>` / `TokenPagedComposition<TVM, TToken>` | paging helpers                                   |
| `AggregateChangeStream<T>`                                     | membership plus member-stream fan-in             |
| `ChangeSet<TKey>`                                              | keyed change marks taken once per flush          |
| `SelectionSet<TKey>`                                           | keyed multi-selection beside `Current`           |
| `walk`, `find`, `walk_expanded`, `children_of`                 | tree traversal helpers                           |

Paging sizes and indexes are integer state. TypeScript rejects `NaN`, infinities,
and fractional candidates atomically with `RangeError`; negative finite integers
keep the documented zero-clamping behavior. Invalid input leaves retained page
state and property observers unchanged.

`ObservableDictionary` key views are live and read-only. They are `Keys1` and
`Keys2` in C#, `keys1` and `keys2` in Python, TypeScript and Swift, and
`keys1()` and `keys2()` in Rust. Each returns `ReadOnlyObservableList<T>`,
spelled `ReadOnlyObservableList` in Python. A view has every read and subscribe
member of `ObservableList<T>` and no mutator, so it cannot change the
dictionary. This was a source break in C#, TypeScript and Swift (ADR-0193,
COL-070): code that edited a key view, or named its type as `ObservableList`,
no longer compiles.

A consumer can also wrap a list it owns in a read-only view of its own. Every
flavor takes the owned list in its constructor: `new ReadOnlyObservableList<T>(list)`
in C#, `ReadOnlyObservableList(list)` in Python and Swift,
`new ReadOnlyObservableList(list)` in TypeScript, and
`ReadOnlyObservableList::new(list)` in Rust. Create one view per list and return it
on every read (spec chapter 21 §3.7, ADR-0313).

## 6.7.7. Serviced Mutation Contract

The complete mutation surface is add, remove by value, remove by index,
replace, replace all, move, and clear. See
[Cross-Language Naming](../flavors/cross-language-naming.md) for exact names.

- Value removal targets the first equal match. A missing value returns `false`
  in C#, TypeScript, Swift, and Rust. Python keeps list behavior: successful
  removal returns `None`, while a missing value raises `ValueError`.
- Indexed remove and replace reject invalid bounds before mutation. Python also
  accepts normal negative list indices and reports the resolved nonnegative
  position. Swift's nonthrowing indexed mutators use array preconditions. Rust
  uses `usize`, so negative indices are not representable. Python and Rust
  indexed remove/replace return the removed or old item; other flavors keep
  their native return types.
- `ReplaceAll` follows the snapshot and one-Reset rule in
  [ObservableList Whole-List Refresh](#679-observablelist-whole-list-refresh).
  Iteration failure therefore leaves state and streams unchanged.
- `Move` treats both arguments as strict pre-move positions in
  `[0, count)`. Equal positions do nothing; a real move preserves identity and
  emits one Move. Python does not accept negative move indices, and Swift move
  bounds failures throw `VMCollectionIndexError`.
- `Clear` does nothing when already empty and otherwise emits one Reset.

TypeScript's `splice` convenience preserves native argument-count behavior:
omitting `deleteCount` removes through the end, while explicitly passing
`undefined` removes zero items and can still insert following arguments.

For C#, Python, TypeScript, and Swift, collection messages retain `index` and
add explicit old/new positions:

| Action  | `index`     | old position | new position | Typed items               |
| ------- | ----------- | ------------ | ------------ | ------------------------- |
| Add     | insertion   | `-1`         | insertion    | new                       |
| Remove  | old index   | old index    | `-1`         | old                       |
| Replace | same index  | same index   | same index   | old and new               |
| Move    | destination | source       | destination  | moved item as old and new |
| Reset   | `-1`        | `-1`         | `-1`         | none                      |

The member names follow each language's casing idiom (`OldIndex`,
`old_index`, or `oldIndex`). Rust uses a non-generic hub payload: `action`,
`old_index: Option<usize>`, and `new_index: Option<usize>` plus
sender/property identity. It has no `index` field and no item payload.

Every effective mutation changes state first, notifies the local stream second,
and publishes to the optional external hub third. Both observer classes can
read the final state. Delivery is immediate and non-batched. Removing,
replacing, resetting, moving, or clearing never disposes or reparents an item;
the caller keeps lifecycle ownership.

## 6.7.8. Keyed Serviced Mutation Contract

`KeyedServicedObservableCollection` preserves the complete ordered mutation
surface above and adds one projected, unique key per membership. Construction
and the four keyed operations use the host-language idiom:

| Flavor     | Construction                                                       | Lookup / membership           | Upsert   | Delete       |
| ---------- | ------------------------------------------------------------------ | ----------------------------- | -------- | ------------ |
| C#         | `new KeyedServicedObservableCollection<TKey,T>(keySelector, hub?)` | `TryGetValue` / `ContainsKey` | `Upsert` | `RemoveKey`  |
| Python     | `KeyedServicedObservableCollection(key_of, hub=None)`              | `get` / `contains_key`        | `upsert` | `delete`     |
| TypeScript | `new KeyedServicedObservableCollection({ keyOf, hub? })`           | `get` / `has`                 | `upsert` | `delete`     |
| Swift      | `KeyedServicedObservableCollection(keyOf:hub:)`                    | `get` / `containsKey`         | `upsert` | `delete`     |
| Rust       | `new(owner_id, key_of)` / `with_hub(owner_id, hub, key_of)`        | `get_by_key` / `contains_key` | `upsert` | `remove_key` |

Rust retains `get(usize)` for positional reads and uses `get_by_key(&K)` for
keyed lookup because Rust cannot overload the two meanings of `get`. Its
captured keys require `Eq + Hash + Send`, not `Clone`; VMx stores them behind
shared ownership internally. The other flavors retain their usual indexed
read spellings alongside the keyed operations.

The projector runs before an add or explicit replacement and its result is
captured for that membership. Lookup, movement, and removal do not run it
again. Mutating a key-like property on an item therefore does not silently
rekey the collection: the old captured key continues to resolve. Indexed
replacement is the explicit atomic rekey operation and keeps the same ordered
position. Delete followed by add/upsert is the other explicit rekey path.
Passing the same mutated instance to upsert can append a second membership
under its newly projected key while the old-key membership remains; VMx does
not impose portable object-identity uniqueness.

All add/insert/replace/whole-list paths reject duplicate captured keys before
commit. Projector, iteration, shape, and duplicate-key failures preserve the
items, keys, index, local stream, and hub stream. `replaceAll` materializes and
validates the entire candidate first, including self input. Python integer and
slice mutation keeps the full `MutableSequence` surface; slice assignment,
slice deletion, and `reverse` are atomic. TypeScript keeps `pop` and native
`splice` normalization while validating the final candidate atomically.

Upsert returns `true` when it appends a missing key with Add and `false` when it
replaces a present key at its stable position. Missing keyed deletion is a
no-op (`false`, or `None` in Rust); Rust returns the removed item in `Option<T>`.
The remaining messages are identical to the unkeyed serviced contract: Remove
uses the pre-removal position, indexed replacement emits Replace at one stable
position, Move emits one Move, and effective clear/whole-list replacement emit
Reset. Same-index move, empty clear, missing keyed deletion, and
empty-to-empty replacement emit nothing.

State settles before observers run. Each effective operation delivers its
local message immediately and then the equivalent message to the optional
external hub. If that hub is already inside a transaction, only the external
message is deferred in hub order; the local stream remains immediate and
granular. The collection has no batch scope of its own and never constructs,
disposes, reparents, or otherwise manages stored-item lifecycle.

Key lookup, membership checks, keyed-delete target discovery, and present-key
upsert target discovery are expected O(1) under the host hash map. Append is
expected amortized O(1) after projection and lookup. Preserving contiguous
ordered positions still makes middle insertion, deletion, movement, and the
associated index repair O(n); keyed deletion removes the caller's extra scan,
not the ordered-store shift.

## 6.7.9. ObservableList Whole-List Refresh

Use the flavor-idiomatic `replaceAll` / `replace_all` / `ReplaceAll` when one
semantic refresh supplies a complete snapshot. VMx materializes the input
before changing the backing list, so passing the list or a live view is safe.
Empty-to-empty does nothing; every other call emits exactly one Reset, including
identical non-empty contents. `Count` follows Reset only when cardinality
changes, and both observers see the final snapshot.

Inside an open list batch, replacement emits nothing immediately and folds
into the outermost Reset. If the batch body fails after replacement, the scope
still closes, publishes that completed mutation once, and rethrows the original
failure. This is list-local batching; it does not suppress VM container events.

### 6.7.9.1. Appending Chunks And Bounded Tails

To append a chunk of lines, append them inside one batch scope; the list
publishes one Reset, then `Count` if the length changed.

<!-- checked-snippet: langs/python/tests/unit/collections/test_observable_list_tail_recipe.py#observable-list-chunk -->

```python
def append_chunk(lines: ObservableList[str], chunk: list[str]) -> None:
    with lines.batch_update():  # one Reset, then Count if the length changed
        for line in chunk:
            lines.append(line)
```

To keep a bounded tail, call `replace_all` once per chunk with the last `cap`
lines; the list publishes one Reset, then `Count` only while the length grows.

<!-- checked-snippet: langs/python/tests/unit/collections/test_observable_list_tail_recipe.py#observable-list-tail -->

```python
def append_tail(lines: ObservableList[str], chunk: list[str], cap: int) -> None:
    if not chunk:
        return  # an empty chunk publishes nothing
    items = [*lines, *chunk]
    lines.replace_all(items[max(len(items) - cap, 0) :])
```

The other flavors use `BatchUpdate` and `ReplaceAll` in C#, `withBatch` and
`replaceAll` in TypeScript and Swift, and `batch_update` and `replace_all` in
Rust.

A bounded tail drops old lines; show that the head was dropped if users need
complete history.

`ObservableList` has no range append and no capacity bound
([ADR-0421](../../../spec/ADRs/0421-observable-list-range-append-and-capacity-rejected.md)).

## 6.7.10. Paged Composition Sources

In C#, Python and TypeScript, `PagedComposition` decorates a live source. The
pager enumerates arrays, `ObservableList` and other repeatable iterables again
on every read. In Python and TypeScript, it also calls a factory again on every
read. A source change therefore shows on the next read. The pager clamps
`currentPageIndex` when it observes a change, for example from an
`ObservableList`. It also clamps when the caller sets the page index or changes
the page size.

Swift and Rust page a stored copy that they take at construction. A later
change to the caller's array or `Vec` does not reach that copy. To change the
Swift copy, call `setSource(_:)`. To change the Rust copy, call `set_source`,
`push` or `remove_at`. Each of these calls clamps `currentPageIndex`. Swift
`init(sourceComposite:)` and Rust `PagedComposition::from_composite` follow the
composite through its local collection-change stream. Each emission replaces
the stored copy. Rust publishes each paging change as a `PropertyChangedMessage`
on the pager's `hub()`, with snake_case names, and stops after `dispose()`.

Python and TypeScript materialize a one-shot source when they construct the
pager. In TypeScript, a one-shot source is a direct iterator such as a generator
object. In Python, it is any `Iterator`. Swift takes an array or a
`CompositeVM`, and Rust takes a `Vec` or a `CompositeVm`, so a one-shot source
cannot occur there.
C# does not materialize a one-shot source. Materialize it first, for example
with `ToList()`. The pager then pages that copy. Every source must be finite,
because `pageCount` needs its total length.

```ts
function* notes() {
  yield* loadNotes();
}

// One-shot: materialized once; later reads page the same snapshot.
const snapshot = new PagedComposition(notes(), 20);

// Live: the factory returns a fresh generator for every read.
const live = new PagedComposition(() => notes(), 20);
```

If enumerating a one-shot source throws, construction throws and no pager
exists. A factory that throws fails only that read; the page index is
unchanged. Snapshots hold item references only; the pager never disposes the
items it pages.

A `FilteredCompositeVM` is also a paging source. C#, Python and TypeScript take
the view in the pager's constructor. Swift takes it through
`init(sourceFiltered:pageSize:)`, and Rust through
`PagedComposition::from_filtered`. The pager pages the view's `Visible` sequence
in view order. After each recompute the view publishes one collection `Reset`,
and the pager clamps its current page index and publishes as for any source
change. The pager never reads or changes the `Current` of the view or of its
source composite, so a filter change never moves the selection. After the view
is disposed, the pager keeps paging the view's last `Visible`. The stage order
is filter, then sort, then page, so a view's ordering runs before the pager.

The example below pages a filtered view of ten items, three to a page.

<!-- checked-snippet: langs/typescript/tests/conformance/col-085-filtered-view-paging.test.ts#filtered-pager -->

```ts
const src = source(Array.from({ length: 10 }, (_, i) => `n${i}`));
const view = new FilteredCompositeVM(src, { predicate: keepMultiplesOfThree });
const pager = new PagedComposition(view, 3);
// Page 0 holds the first three visible items, in view order.
expect(names(pager.items)).toEqual(["n0", "n3", "n6"]);

// A predicate change re-pages the view; the last page shows the last visible item.
view.setPredicate(() => true);
pager.moveToLastPage();
expect(names(pager.items)).toEqual(["n9"]);
```

## 6.7.11. Token-Paged Fetch Failures

`TokenPagedComposition` does not catch a failed `fetchNext`. A failed load or
refresh leaves `items`, `currentToken`, and `hasMore` unchanged, publishes
nothing, and reports the failure through its command (spec 21 §6.2). With
`execute()`, the failure appears only on the command's error stream, so
subscribe to both commands:

<!-- checked-snippet: langs/typescript/tests/unit/asyncResourceRecipes.test.ts#token-paged-failures -->

```typescript
const pager = new TokenPagedComposition<Note, string>((token) => api.page(token));
// execute() has no caller to reject, so a failed fetch arrives here.
pager.loadMoreCommand.errors.subscribe(notify);
pager.refreshCommand.errors.subscribe(notify);
```

An awaited `executeAsync()` rejects instead. A failed operation still
supersedes an older load or refresh that is in progress.

The composition keeps no status or error of its own
([ADR-0455](../../../spec/ADRs/0455-token-paged-status-rejected.md)). To show a
loading indicator and the last failure, derive both from the two commands. Here
`changed()` tells the view to read the two values again:

<!-- checked-snippet: langs/typescript/tests/unit/asyncResourceRecipes.test.ts#token-paged-status -->

```typescript
let loading = false;
let lastError: unknown = null;
const running = new Set<AsyncRelayCommand>();
let latest: AsyncRelayCommand | null = null; // the command that started last

for (const command of [pager.refreshCommand, pager.loadMoreCommand]) {
  const update = (executing: boolean): void => {
    if (executing && !running.has(command)) {
      running.add(command);
      latest = command; // this start supersedes a run of the other command
      lastError = null; // a new operation clears the old error
    } else if (!executing) {
      running.delete(command);
    }
    loading = running.size > 0;
    changed();
  };
  command.canExecuteChanged.subscribe(() => update(command.isExecuting));
  command.errors.subscribe({
    next: (error) => {
      // Skip the error of an older run: a later one has started since.
      if (command !== latest || command.isExecuting) return;
      lastError = error;
      changed();
    },
    // A disposal does not report the end of a run, so end it here.
    complete: () => update(false),
  });
}

/** Call this before `pager.restore()` or `pager.reset()`: they are not commands. */
const clearStatus = (): void => {
  latest = null; // the run that the call supersedes can still fail
  lastError = null;
  changed();
};
```

- Run this code right after you build the pager. It must see each start before
  another subscriber can start a command from `canExecuteChanged`.
- `loading` stays true until both commands are idle, also when one operation
  superseded the other.
- A superseded operation changes nothing, but its failed fetch still reaches the
  error stream. The recipe skips that error.
- Without `clearStatus()`, a restored list keeps the old error, or shows the error
  of the run that the call superseded. `loading` stays true until that run ends.
- An awaited `executeAsync()` reports its failure to the caller, not to the
  stream. Catch it there.
- A cancelled operation ends without an error.
- The disposal of the pager disposes both commands and ends these subscriptions.

The other flavors use the same members of each command:

| Flavor | In flight        | Change signal             | Failures         |
| ------ | ---------------- | ------------------------- | ---------------- |
| C#     | `IsExecuting`    | `CanExecuteChanged` event | `Errors`         |
| Python | `is_executing`   | `can_execute_changed`     | `errors`         |
| Swift  | `isExecuting`    | `canExecuteChanged`       | `errors`         |
| Rust   | `is_executing()` | `can_execute_changed()`   | `error_stream()` |

In C#, Swift and Rust these signals can arrive on another thread. Update the two
values under a lock, and marshal only `changed()` to the view. In Swift and Rust,
keep the returned subscriptions.

A load that starts during a refresh supersedes it, and the refresh then ends
without a change or an error. When a refresh must not be lost, block "Load more"
while `refreshCommand.isExecuting` is true, as `GlobalSearchVM` in the flagship
apps does.

In Rust the fetch function returns `VmxResult`; an `Err` takes the same route,
and `refresh()` and `load_next()` return it.

## 6.7.12. Overlapping Token Pages

`TokenPagedComposition` appends every page it loads, and a refresh keeps the
accumulator only when the first page is unchanged (spec 21 §6.2). VMx ships no
keyed reconciliation
([ADR-0374](../../../spec/ADRs/0374-no-keyed-token-page-reconciliation.md)).
When a backend can return a record again on a later page, skip loaded keys in
the fetch function, before any view-model exists:

<!-- checked-snippet: langs/typescript/tests/unit/keyedTokenPagesRecipe.test.ts#keyed-pages -->

```typescript
interface ModelPage<M, Token> {
  readonly models: readonly M[];
  readonly nextToken: Token | null;
}

/**
 * Builds a view-model only for a model whose key is new. A load skips keys
 * that the loaded items already hold. A refresh (token null) is a new first
 * page, so it skips only keys repeated inside that page.
 */
function skipLoadedKeys<M, VM, Token, K>(options: {
  readonly fetch: (token: Token | null) => Promise<ModelPage<M, Token>>;
  readonly keyOf: (model: M) => K;
  readonly loadedKeys: () => Iterable<K>;
  readonly create: (model: M) => VM;
}): (token: Token | null) => Promise<TokenPage<VM, Token>> {
  return async (token) => {
    const page = await options.fetch(token);
    const seen = new Set<K>(token === null ? [] : options.loadedKeys());
    const items: VM[] = [];
    for (const model of page.models) {
      const key = options.keyOf(model);
      if (seen.has(key)) continue;
      seen.add(key);
      items.push(options.create(model));
    }
    return { items, nextToken: page.nextToken };
  };
}
```

<!-- checked-snippet: langs/typescript/tests/unit/keyedTokenPagesRecipe.test.ts#keyed-pages-use -->

```typescript
const pager: TokenPagedComposition<ComponentVMOf<Note>, string> = new TokenPagedComposition(
  skipLoadedKeys({
    fetch: (token: string | null) => api.search(token),
    keyOf: (note: Note) => note.id,
    loadedKeys: () => pager.items.map((vm) => vm.model.id),
    create: (note: Note) => new ComponentVMOf({ name: `note-${note.id}`, model: note, hub, dispatcher }),
  }),
);
```

- **The first copy wins.** A load skips a key that the loaded items hold, and
  a page skips a key it repeats. Run `refreshCommand` to show edits.
- **No view-model for a skipped record.** `create` runs only for kept models.
  The composition does not own its items; the caller does.
- **Bounded cost.** Each load reads the keys of the current items once. No
  key history is kept.
- **Deletions.** A later page cannot remove an item. A refresh whose first
  page differs replaces the whole accumulator.

This recipe runs as `langs/typescript/tests/unit/keyedTokenPagesRecipe.test.ts`.

## 6.7.13. Change Set

`ChangeSet<TKey>` collects keyed change marks between two takes. Its three mark
methods record that a key was added, changed or removed, and `take` returns the
pending keys as three lists, `Added`, `Changed` and `Removed`, then empties the
set. Marks of one key coalesce by the table below, and a mark made after a take
belongs to the next take, so a change made during a flush is never lost
([ADR-0309](../../../spec/ADRs/0309-change-set-keyed-coalescing.md),
[spec/21 §10](../../../spec/21-collections.md#10-change-set)).

| Pending | Mark added | Mark changed | Mark removed |
| ------- | ---------- | ------------ | ------------ |
| none    | added      | changed      | removed      |
| added   | added      | added        | none         |
| changed | changed    | changed      | removed      |
| removed | changed    | removed      | removed      |

A `none` result removes the key from the set. For a user interface, schedule one
flush per emission of `pending` with `DelayedTask` on the scheduler
([spec/11 §6.3](../../../spec/11-threading.md#63-delayedtask)).

## 6.7.14. Selection Set

`SelectionSet<TKey>` holds the keys a user has selected, in selection order,
beside a `Current` item ([ADR-0324](../../../spec/ADRs/0324-selection-set.md),
[spec/21 §11](../../../spec/21-collections.md#11-selection-set)). It is a
standalone helper. It has no source, publishes nothing on a message hub, and
never changes `Current` or `IsCurrent`. It holds keys, not view-models, so a
recycled or disposed view-model carries no stale selection.

`Items` lists the keys in selection order, and `Count` and `Contains` read the
set. `Add` and `Remove` return true when the set changed, and `Toggle` returns
the key's new state. `AddRange` selects each key it is given, `Replace` makes
its keys the whole selection, and `Clear` deselects every key. `Retain` keeps
the keys for which a predicate returns true, so the host applies its own rule
when items leave its source.

`Changed` is a hot stream without replay. It emits the new `Items` once for each
operation that changes the keys or their order, and nothing for an operation
that changes nothing. A subscriber may change the set while it receives a value;
the helper finishes that value for every subscriber before it delivers the next
one.

A filter that hides an item does not deselect it, so a command that acts on
visible items intersects `Items` with the visible keys. The set has no anchor,
range or capacity. A range is the keys the host passes to `AddRange` or
`Replace`, and a capacity is a `Count` check in the command gate. Trees keep
`TreeSelection` ([ADR-0164](../../../spec/ADRs/0164-tree-selection-helper.md)).

To re-evaluate a command when the selection changes, connect the command to
`Changed`. In C#, pass `set.Changed.Select(_ => Unit.Default)` to the command
builder's `Triggers`. In Rust, call the command's `trigger_can_execute_changed()`
from a `changed()` subscriber. Control groups are a dictionary from group number
to `SelectionSet`, kept by the host.

## 6.7.15. Example

Representative traversal contract:

- `walk(root)` yields root first, then descendants in depth-first pre-order
- `find(root, predicate)` returns the first match in walk order. In TypeScript,
  a type-guard predicate (`vm is T`) narrows the result to `T | null`.
- `walk_expanded(root)` respects `IExpandable` boundaries. In TypeScript a node
  is `IExpandable` only after `declareCapabilities(this, "IExpandable")`.
- `children_of(node)` lists the children the walks visit below one node, in walk
  order (C# `Tree.ChildrenOf`, TypeScript and Swift `childrenOf`, Rust
  `TreeNodeRef::try_children_nodes`). Build a custom tree view or parent map
  from it instead of copying the child rule. It also lists the children of a
  collapsed node. Copy the listing before you add or remove children in a loop
  over it ([spec/13 §2.1](../../../spec/13-tree-utilities.md#21-children_of)).
- A view-model that is not a container or `HierarchicalVM` lists its children
  through its flavor's tree-children hook: C# `IEnumerable<IComponentVM>`,
  Python `__iter__`, TypeScript `[Symbol.iterator]`, Swift
  `TreeChildrenProviding`, and Rust `TreeNode::try_children_nodes`. A
  view-model without a hook is a leaf. `components()` is the aggregate slot
  accessor, not a hook; TypeScript 3.x still reads it from any view-model, and
  4.0 removes that route
  ([spec/13 §2](../../../spec/13-tree-utilities.md#2-walk)).
- `walk`, `walk_expanded`, and `find` report a children factory's invalid
  output as an error and leave the node retryable. Swift `walk`,
  `walkExpanded`, and `find` are `throws` functions, so each call needs `try`.
  Rust `walk`, `walk_expanded`, and `find` return a `VmxResult`. C#, Python,
  and TypeScript raise the `Children` / `children` error when the walk reaches
  the node
  ([spec/13 §6.1](../../../spec/13-tree-utilities.md#61-invalid-factory-output)).

On the collection side, the Notes Workspace note lists and notifications layers
are practical references for observable-list and paging composition.

## 6.7.16. Common Pitfalls

- Mutating a builder and expecting in-place changes. Builder setters return new
  instances.
- Calling the inherited `builder()` or `create()` on a view-model subclass. They
  build the base class, not the subclass. Construct the subclass with its
  constructor.
- Assuming `ObservableList` batch scopes also suppress `CompositeVM` or
  `GroupVM` collection events. They do not.
- Expecting a serviced collection to batch, emit a `Count` channel, implement
  VM child-collection lifecycle interfaces, or manage item lifecycle. Those
  are intentionally outside its contract.
- Mutating an item's key-like property and expecting lookup to follow it.
  Membership keys are captured; replace the indexed membership or delete and
  add it explicitly.
- Treating expected O(1) keyed target discovery as an O(1) middle deletion.
  Ordered positions still require O(n) shifting and index repair.
- Rebuilding a complete list with `clear` plus repeated adds. That produces
  O(n) adapter notifications; use
  [whole-list replacement](#679-observablelist-whole-list-refresh) instead.
- Rewriting custom tree walkers when the built-in helpers already express the
  intended traversal semantics.
- Expecting `TokenPagedComposition` to drop a record that a later page
  repeats. Skip loaded keys in the fetch function (§6.7.12).

## 6.7.17. Related Primitives

- [Composite Family](viewmodel-families/composite-family.md)
- [Hierarchical Family](viewmodel-families/hierarchical-family.md)
- [State & Reactive Helpers](state-reactive-helpers.md)
- [VM Collection Contract](vm-collection-contract.md)
