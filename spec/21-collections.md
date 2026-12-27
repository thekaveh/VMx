# 21 — Collection primitives

Collection primitives are **opt-in, standalone helpers** that complement the
core VM hierarchy (`ComponentVM`, `CompositeVM`, `GroupVM`, `AggregateVM`) with
richer observable-collection behaviour. They are not part of the base VM types;
a consumer chooses which primitives to compose into a given VM.

The shared `CompositeVM` / `GroupVM` child-collection capability and its atomic
identity-preserving `Move` operation are core hierarchy contracts, not
standalone helpers; see chapter 01 §1.4, chapters 06–07, and ADR-0085.

This chapter covers seven primitives:

- `ServicedObservableCollection<T>` — hub-aware observable collection
- `KeyedServicedObservableCollection<TKey, TItem>` — ordered, hub-aware
  collection with a captured-key index
- `ObservableList<T>` — granular per-mutation events
- `ObservableDictionary` — multi-key observable dictionary
- `PagedComposition<TVM>` — finite, index-based paged composition helper
- `TokenPagedComposition<TVM, TToken>` — accumulated, forward-only token paging
- `AggregateChangeStream<T>` — dynamic membership and current-member change
  fan-in

Paging and filtering capabilities (`IPageable` / `IFilterable<TItem>`) are defined
in `14-capabilities.md`. `PagedComposition<TVM>` implements `IPageable` as
described here.

## 1. Overview

### 1.1 Relationship to capabilities

`IFilterable<TItem>` (ADR-0022, `CAP-021`) and `IPageable` (ADR-0023, `CAP-022`)
are **interface contracts**. This chapter defines **helper classes** that
implement those contracts and provide the underlying mechanics. Consumers who
only need the interface contract (e.g., to write capability-based dispatch code)
use `14-capabilities.md`. Consumers who want a ready-made implementation use the
primitives here.

### 1.2 Relationship to `CompositeVM.BatchUpdate()`

`CompositeVM.BatchUpdate()` (per `spec/06-composite-vm.md`) suppresses
intermediate `CollectionChanged` notifications and emits a single `Reset` when
the batch completes. `ObservableList<T>` (§3) exposes an analogous —
**independent** — batch scope of its own (§3.5); entering one scope has no
effect on the other, and `ServicedObservableCollection<T>` (§2) has no batch
mechanism. (Corrected in v2.5.0 via ADR-0038: an earlier revision claimed
these collections "participate" in a VM-initiated batch, which no flavor
implements.)

### 1.3 Opt-in scope

None of the primitives in this chapter are instantiated automatically by any
core VM type. Every use is explicit. There are no breaking changes to existing
types.

## 2. Serviced observable collections

Per ADR-0024, ADR-0096, and ADR-0097.

### 2.1 Unkeyed shape

The collection accepts an optional `IMessageHub`, exposes the established
per-flavor local collection-change event/Observable, supports indexed and
iterable reads, and provides this idiomatic conceptual mutation surface:

| Concept      | C#                  | Python        | TypeScript                   | Swift                                  | Rust          |
| ------------ | ------------------- | ------------- | ---------------------------- | -------------------------------------- | ------------- |
| Add          | `Add`               | `append`      | `push`                       | `append`                               | `push`        |
| Remove value | `Remove`            | `remove`      | `remove`                     | `remove`                               | `remove`      |
| Remove index | `RemoveAt`          | `remove_at`   | `removeAt`                   | `removeAt`                             | `remove_at`   |
| Replace      | indexer / `Replace` | `replace`     | `replace` (`setAt` retained) | `replace(at:with:)` (`setAt` retained) | `replace`     |
| Replace all  | `ReplaceAll`        | `replace_all` | `replaceAll`                 | `replaceAll`                           | `replace_all` |
| Move         | `Move`              | `move`        | `move`                       | `move(from:to:)`                       | `move_item`   |
| Clear        | `Clear`             | `clear`       | `clear`                      | `clear`                                | `clear`       |

Size and iteration follow the host collection idiom (`Count`, `len`/`count`,
`length`, and native iteration or established indexed access). Existing
indexers, `setAt`, `splice`, `pop`, `at`, and `toArray` affordances remain
source-compatible; see ADR-0009. Rust provides a distinct real
`ServicedObservableCollection<T>`, not an alias for `ObservableList<T>`.

### 2.2 Hub injection

The `IMessageHub` is injected at construction time. If no hub is provided (or
if `null` / `None` is explicitly passed), the collection behaves exactly like a
plain platform `ObservableCollection<T>`:

- Local `CollectionChanged` events fire normally on every mutation.
- No message is published to any hub.
- No error is raised.

This is the **null-hub fallback**. It preserves backward compatibility and
removes the need for a null-hub guard at every call site.

### 2.3 Mutation semantics

#### 2.3.1 Value and indexed removal

Value removal targets the first equal occurrence only. A missing value changes
nothing and returns false except in Python: Python preserves the standard
`MutableSequence.remove` behavior, returning `None` on success and raising
`ValueError` when the value is absent.

Indexed removal emits exactly one Remove. In C#, Python, TypeScript, and Swift,
the message contains the removed item and its pre-removal position. Rust emits
Remove with `old_index == Some(pre-removal)` and `new_index == None`, without an
item payload.

C#, TypeScript, and Swift accept only indices in `[0, Count)` and reject an
invalid index before mutation. Rust's index type is `usize`, so a negative value
is unrepresentable; a value at or above `Count` is rejected before mutation.
Python preserves normal negative-index resolution for named indexed removal:
the message reports the resolved nonnegative position, while an excessively
negative or positive index raises `IndexError` atomically. Swift's established
nonthrowing indexed mutators preserve their array-precondition failure behavior.
Newly named Python and Rust indexed operations return the removed item;
established flavor returns remain unchanged.

#### 2.3.2 Replacement

Named replacement emits exactly one Replace. In C#, Python, TypeScript, and
Swift, its message contains the old item, new item, and replaced position. Rust
emits Replace with equal present optional old/new positions and no item payload.
Replacing an item with the identical or equal item still emits Replace; this
unconstrained generic does not compare items to suppress an explicit
replacement. Indexed bounds and per-flavor divergence behavior match §2.3.1.
Newly named Python and Rust operations return the old item; established flavor
returns remain unchanged.

#### 2.3.3 Whole-list replacement and clear

Whole-list replacement fully materializes its input before changing the backing
store. Passing the collection itself or a live view is safe. In flavors where
input iteration can fail, materialization failure leaves contents and both
notification channels unchanged.

Empty-to-empty is the only replacement no-op. Every other call, including
element-for-element identical non-empty contents, emits exactly one Reset and no
granular messages. Reset is the sole bulk hub notification. Python,
TypeScript, Swift, and Rust serviced collections have no `Count`
property-change channel. The C# collection derives from
`ObservableCollection<T>`, so its local `PropertyChanged` event also raises
`Count` and `Item[]` on whole-list replacement, and the base class raises them
on add and remove. These local events are not hub messages.

Clearing an empty collection is a true no-op. Clearing a non-empty collection
emits exactly one Reset. Serviced collections have no batch mechanism: every
effective mutation delivers immediately.

#### 2.3.4 Move

Move reuses the portable ADR-0085 index contract. Both indices address the
pre-move collection and MUST lie in `[0, Count)`. Invalid indices raise a
flavor-idiomatic catchable bounds error before mutation. C#, Python, TypeScript,
and Swift reject negative Move indices; Rust's `usize` indices make negative
values unrepresentable. Python's strict Move behavior differs from its indexed
remove and replace operations. Swift Move failures use the existing catchable
`VMCollectionIndexError` rather than its nonthrowing indexed-mutator precondition
path.

Equal Move indices are a true no-op. A successful move preserves item identity,
places that item at the destination, and emits exactly one Move containing the
same item as old and new payload in C#, Python, TypeScript, and Swift. Rust's
non-generic message identifies the move through its action and positions only.
Move does not construct, dispose, reparent, detach, or otherwise manage the
item.

#### 2.3.5 TypeScript splice compatibility

TypeScript's established `splice` convenience follows native
`Array.prototype.splice` argument-count semantics (ADR-0115). Omitting
`deleteCount` removes from the normalized start through the end. Explicitly
passing `undefined` supplies a delete count that normalizes to zero, so it
removes nothing and may insert following items. A splice that removes and
inserts nothing is a true no-op; every effective insertion-only or bulk splice
emits one Reset under §2.4.

#### 2.3.6 Python reverse

Python's unkeyed `reverse()` reverses the items atomically (ADR-0193). Lengths
zero and one are no-ops. Reversing two or more items emits exactly one Reset and
no granular messages, as the keyed collection does (§2.11). Observers never see
an interim order. The other flavors have no unkeyed `reverse`.

### 2.4 `CollectionChangedMessage`

A `CollectionChangedMessage` is emitted for each mutation. `CompositeVM` and
`GroupVM` publish the same message for their membership changes, with the
container as sender (chapter 01 §1.4, ADR-0142). C#, Python,
TypeScript, and Swift use the typed item-payload shape:

```
CollectionChangedMessage:
    Action  : <flavor action type>   # Add | Remove | Replace | Move | Reset
    NewItems : T[]               # items after the change (empty for Remove/Reset)
    OldItems : T[]               # items before the change (empty for Add/Reset)
    Index   : int                # -1 for Reset
    OldIndex : int               # -1 when there is no old position
    NewIndex : int               # -1 when there is no new position
```

Each message also carries a diagnostic sender name (chapter 03 §1). A
`CompositeVM` or `GroupVM` message, including one from a subclass, carries the
container's `Name` (ADR-0194). A plain collection or dictionary message carries
a flavor-defined name, its type name in every flavor. C#, Python, and
TypeScript store the name in the typed message as `SenderName` / `sender_name` /
`senderName`; its default is the sender's runtime type name. Swift stores
`senderName`, and Rust stores `sender_name`.

Their action member's type is per-flavor idiom (ADR-0006): C# reuses the BCL
`NotifyCollectionChangedAction`, Python uses action string literals, TypeScript
uses a `CollectionMutationAction` union, and Swift uses
`CollectionChangedAction`. Member casing follows ADR-0006 (`OldIndex` /
`old_index` / `oldIndex`). The existing `Index` / `index` member and
constructor/factory defaults remain compatible in these four flavors.

| Action  |     `index` |  `oldIndex` |  `newIndex` | Item payload                        |
| ------- | ----------: | ----------: | ----------: | ----------------------------------- |
| Add     |   insertion |          -1 |   insertion | new item                            |
| Remove  | pre-removal | pre-removal |          -1 | old item                            |
| Replace |    replaced |    replaced |    replaced | old and new item                    |
| Move    | destination |      source | destination | identical moved item as old and new |
| Reset   |          -1 |          -1 |          -1 | none                                |

Rust preserves its established non-generic, hub-oriented message shape:

```
CollectionChangedMessage:
    sender_id    : usize
    sender_name  : Arc<str>
    property_name: Cow<'static, str>
    action       : CollectionChangeAction
    old_index    : Option<usize>
    new_index    : Option<usize>
```

| Action  | `old_index`         | `new_index`         |
| ------- | ------------------- | ------------------- |
| Add     | `None`              | `Some(insertion)`   |
| Remove  | `Some(pre-removal)` | `None`              |
| Replace | `Some(replaced)`    | `Some(replaced)`    |
| Move    | `Some(source)`      | `Some(destination)` |
| Reset   | `None`              | `None`              |

Rust has no legacy `index` member and carries no typed old/new item payloads.
Its optional positions encode absence with `None`, not an integer sentinel.

### 2.5 Mutation ordering and threading

Every effective mutation follows this order:

1. Change the backing state.
1. Deliver the local collection-change notification.
1. Publish the equivalent `CollectionChangedMessage` to the optional hub.

Local delivery always precedes hub delivery, and subscribers to both channels
can read the complete final state.

A failing local subscriber does not undo the committed change and does not
suppress its hub message. The collection still publishes exactly one
`CollectionChangedMessage` for the change (ADR-0171). C# and Python then
rethrow the first failure, and a local failure takes precedence over a later
hub failure. In the C# dictionary (§4), a failing granular-event handler also does
not skip the later local `CollectionChanged` event. TypeScript reports a local
subscriber failure through rxjs, and the call returns normally. Rust catches a
panicking local subscriber, and the call returns normally. Swift local
subscribers cannot fail. A failing hub subscriber follows the hub's own delivery
rules (chapter 03).

A failing subscriber also does not skip a later notification step of the same
committed change (ADR-0220).

The steps of one change run in this order:

| Type                                   | Order of the notification steps                                                                                                                                                                                                                                |
| -------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Serviced and keyed serviced collection | C#: `PropertyChanged("Count")` and `PropertyChanged("Item[]")`, then `CollectionChanged`, then the hub message. Other flavors: the local collection-change event, then the hub message.                                                                        |
| `ObservableList<T>`                    | The granular or `Reset` event, then the collection-changed stream of §3.1, then `PropertyChanged("Count")`. A Rust list made with `with_hub` sends the hub `CollectionChangedMessage` after the collection-changed stream, and the hub `"Count"` message last. |
| `ObservableDictionary`                 | The key-view notifications (§4.2), then the dictionary's local events (§4.1), then the hub message (§4.6).                                                                                                                                                     |

C# and Python rethrow the first failure after the last step. During a C#
serviced mutation, a throwing `Count` or `Item[]` handler therefore waits until
`CollectionChanged` and the hub send have run.

A `PropertyChanged` that is
raised outside a mutation, such as a subclass's own property, runs every
handler and rethrows the first failure at once (`COL-072`).

A failing local subscriber also does not stop the delivery to the later local
subscribers of the same channel. Each of them receives the change once, the
failing subscriber stays attached, and the first failure is rethrown only after
the hub send (chapter 03 §3.6, ADR-0191, `COL-069`). The same holds for each
later step of the change.

Publication happens **on the same thread as the mutation**. The collection does
not marshal to any scheduler and does not observe any `IDispatcher`. Consumers
wanting foreground delivery subscribe via `ObserveOn(dispatcher.Foreground)`
after the fact, as they would for any other hub message
(see [chapter 11 — threading](11-threading.md)).

The one exception is a Rust mutation whose wait for another thread's delivery
would close a wait-for cycle. Then the thread that delivers the changes
publishes the mutation's change, as §2.13 states.

### 2.6 Ownership

`ServicedObservableCollection<T>` does **not** own, construct, destruct, or
dispose the items it contains. "Serviced" means "optionally publishes
collection-change messages to a service" (`IMessageHub`), not "service-managed
lifecycle."

Removing, replacing, resetting, moving, clearing, or popping an item only
mutates the collection and emits collection-change notifications. If the items
are disposable VMs, the caller remains responsible for their lifecycle.
Consumers that need lifecycle-cascading VM ownership should use `CompositeVM` /
`GroupVM` or an explicit owner wrapper.

### 2.7 Keyed variant

Per ADR-0097, every flavor exposes a distinct, additive keyed serviced type,
`KeyedServicedObservableCollection<TKey, TItem>`. It is not a mode or
constructor overload on the unkeyed type. Choosing the keyed type makes the
stable-key requirement explicit and leaves all existing unkeyed construction
and generic signatures source-compatible.

The keyed type preserves the complete ordered-list contract of §§2.1–2.6,
which covers add, value removal, indexed removal, replacement, whole-list replacement,
move, clear, count, indexed reads, snapshots, insertion-order iteration, local
change delivery, optional hub publication, and caller-owned items. It adds a
projector, key lookup and membership, upsert, and keyed deletion. §2.8 to
§2.14 define these additions.

### 2.8 `KeyedServicedObservableCollection<TKey, TItem>` shape

The keyed members of each flavor are:

| Flavor     | Construction / projector                                                                                               | Lookup / membership                                        | Upsert                                         | Keyed deletion                |
| ---------- | ---------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- | ---------------------------------------------- | ----------------------------- |
| C#         | `(Func<TItem, TKey> keySelector, IMessageHub? hub = null, IEqualityComparer<TKey>? comparer = null)`, `TKey : notnull` | `TryGetValue`, `ContainsKey(TKey)`                         | `bool Upsert(TItem)` (`true` means Add)        | `bool RemoveKey(TKey)`        |
| Python     | `(key_of: Callable[[T], TKey], hub = None)`; keys are hashable                                                         | `get(key) -> Optional[T]`, `contains_key(key) -> bool`     | `upsert(item) -> bool` (`True` means Add)      | `delete(key) -> bool`         |
| TypeScript | options with `keyOf: (item: T) => TKey` and optional nullable `hub`                                                    | `get(key)` returns `T` or `undefined`; `has(key): boolean` | `upsert(item): boolean` (`true` means Add)     | `delete(key): boolean`        |
| Swift      | `(keyOf: @escaping (T) throws -> Key, hub: MessageHubProtocol? = nil)`, `Key: Hashable`                                | `get(_:) -> T?`, `containsKey(_:) -> Bool`                 | `upsert(_:) throws -> Bool` (`true` means Add) | `delete(_:) -> Bool`          |
| Rust       | `new(owner_id, key_of)` / `with_hub(owner_id, hub, key_of)`, `K: Eq + Hash`                                            | `get_by_key(&K) -> Option<T>`, `contains_key(&K) -> bool`  | `upsert(T) -> VmxResult<bool>` (`true` = Add)  | `remove_key(&K) -> Option<T>` |

The exact Python miss annotation is `get(key) -> T | None`. The exact
TypeScript options shape is
`{ keyOf: (item: T) => TKey; hub?: IMessageHub | null }`, and its lookup is
`get(key): T | undefined`.

C# lookup has the exact nullable-flow contract
`bool TryGetValue(TKey key, [MaybeNullWhen(false)] out TItem item)`: `true`
means `item` is the stored value, while `false` permits the out value to be
null/default. The attribute is
`System.Diagnostics.CodeAnalysis.MaybeNullWhenAttribute` (or the repository's
target-framework polyfill).

Rust's exact constructor and newly fallible projecting signatures are:

```rust
pub fn new<F>(owner_id: usize, key_of: F) -> Self
where F: Fn(&T) -> VmxResult<K> + Send + Sync + 'static;

pub fn with_hub<F>(owner_id: usize, hub: MessageHub, key_of: F) -> Self
where F: Fn(&T) -> VmxResult<K> + Send + Sync + 'static;

pub fn push(&self, item: T) -> VmxResult<()>;
pub fn replace(&self, index: usize, item: T) -> VmxResult<T>;
pub fn replace_all<I>(&self, items: I) -> VmxResult<()>
where I: IntoIterator<Item = T>;
pub fn upsert(&self, item: T) -> VmxResult<bool>;
```

Its existing `remove_at` and `move_item` bounds failures remain `VmxResult`;
nonprojecting `remove`, `remove_key`, and `clear` retain their non-fallible
signatures.

Swift's projector can fail, so its exact newly throwing mutator surface is:

```swift
func append(_ item: T) throws
func replace(at index: Int, with newItem: T) throws
func setAt(_ index: Int, _ newItem: T) throws
func replaceAll<S: Sequence>(_ newItems: S) throws where S.Element == T
func upsert(_ item: T) throws -> Bool
```

Removal, move, and clear retain the unkeyed signatures because they use
captured keys and do not invoke the projector.

A missing keyed deletion is a false / `None` no-op. Rust returns the removed
value because ownership-returning removal is its established idiom. An upsert
of a missing key returns the Add outcome; an upsert of a present key returns
the replacement outcome.

Every list convenience exposed by the corresponding unkeyed serviced type is
preserved and keeps the key index synchronized:

- C#: inherited Add, Insert, value Remove, RemoveAt, indexer replacement, Move,
  and Clear, plus Replace and ReplaceAll;
- Python: the full `MutableSequence` integer/slice surface, insert, append,
  clear, value/index removal, replacement, replace-all, move, and reverse;
- TypeScript: push, pop, value/index removal, splice, replace/setAt,
  replaceAll, move, and clear;
- Swift: append, removeLast, Equatable value removal, indexed removal,
  replace/setAt, replaceAll, move, and clear; and
- Rust: push, PartialEq value removal, indexed removal, replace, replace-all,
  move, and clear. The unkeyed Rust type has no positional-insert convenience,
  so the keyed type does not invent one.

Rust retains the unkeyed `get(usize) -> Option<T>` indexed read and names the
additional keyed lookup `get_by_key(&K) -> Option<T>`. Rust has no method
overloading, and keeping both concepts as `get` would be ambiguous when the key
type is `usize`. This is an idiomatic naming adaptation under ADR-0006, not a
semantic divergence.

Host-language naming, bounds, equality, return values, and typed versus
non-generic message payloads remain those in §§2.1–2.4 and ADR-0009.

### 2.9 Captured-key contract

The projector runs before a candidate item is committed. Its result is stored
as that membership's captured key and is not recomputed by lookup, membership,
move, or removal. Mutating a key-like property on a stored item therefore does
not silently reindex it: lookup by the captured key continues to return the
item, while lookup by the newly projectable key misses.

Callers explicitly rekey a membership through indexed replacement,
whole-list replacement, or delete followed by add/upsert. Indexed replacement
removes the old captured key and installs the newly projected key at the same
position atomically, provided another position does not already own that key.
Whole-list replacement captures a fresh key for every replacement membership.

Passing the same stored item instance to upsert after mutating its key-like
property projects the new key. If that key is absent, upsert appends a second
membership for the same instance and emits Add; generic value types do not
permit a portable identity-uniqueness rule. If the projected key is already
present, upsert replaces that membership at its existing position and emits
Replace, even when the old and new item are the identical instance.

Captured keys MUST retain stable equality and hashing while stored. The key
universe and optional/null-like key behavior are the host hash map's concern,
not a portable absence sentinel. Unsupported or unhashable keys fail before
mutation where the host can report such failure.

### 2.10 Uniqueness, preflight, and atomicity

Add and, where exposed, insert reject a key already captured by another
membership. Indexed replacement may change a key only when no other position
owns the new key. Upsert is the deliberate exception: a present projected key
selects replacement at that key's existing position rather than reporting a
duplicate.

Whole-list replacement first materializes all input, projects every key, and
validates uniqueness before commit. Passing the collection itself is safe.
Empty-to-empty is its only no-op; every other valid invocation emits exactly
one Reset, including identical non-empty contents. A duplicate, input
iteration failure, or projection failure emits nothing and preserves the old
ordered items, captured-key sequence, key-to-index map, and both notification
channels.

C#, Python, and TypeScript propagate exceptions from user projectors. Swift's
projector is explicitly throwing, so operations that project new items are
throwing. Rust projectors return `VmxResult<K>`, and operations that project
new items return `VmxResult`. All projection, unsupported-key, and duplicate
failures complete preflight before collection-owned state changes.

Duplicate-key failure types are exact: C# throws `ArgumentException`, Python
raises `ValueError`, TypeScript throws `Error`, Swift throws
`KeyedServicedCollectionError.duplicateKey`, and Rust returns
`Err(VmxError::InvalidArgument(_))`. Projector errors propagate unchanged
instead of being rewritten as duplicate errors.

Python slice assignment and deletion, and TypeScript `splice`, preflight the
operation's complete final result. They first materialize inserted input,
project every inserted item, apply native index/slice normalization to a
candidate ordered item/captured-key sequence, and validate uniqueness across
that candidate. Retained memberships keep their captured keys; removed keys
are absent from final-result validation and MAY be reused by an item inserted
by the same operation. Python's extended-slice cardinality rules and
TypeScript's normalized `start` / `deleteCount` behavior remain native.

Python keyed `extend(values)` and `+=` are slice assignment at the end: each
behaves as `collection[len(collection):] = values` (ADR-0214). A duplicate key
in the input or against a present membership, a projector failure, or an input
iteration failure changes nothing and emits nothing. On success the operation
emits one Reset on the local channel and one on the hub. Empty input emits
nothing. The other flavors have no multi-value add.

Only after successful final-result validation does the operation atomically
commit items, captured keys, and the index. Duplicate, projection, input
iteration, or native slice-shape failure changes nothing and emits nothing.
On success, Python slice mutation emits its established Reset. On both the
keyed and the unkeyed Python collection, a slice that selects nothing and
inserts nothing emits nothing, as TypeScript `splice` does. TypeScript
`splice` returns the removed items and preserves the unkeyed notification
rule: a removal of exactly one item with no inserts emits Remove, any other
effective splice emits Reset, and removal/insertion of nothing emits nothing.

This atomicity promise does not roll back arbitrary side effects inside user
projector/equality/hash code, allocation failure, process abort, or a subscriber
failure after state has committed.

### 2.11 Ordered mutations and messages

Every effective mutation synchronizes the ordered item store, captured-key
sequence, and key-to-index map before observers run. It then uses exactly the
unkeyed action, item, and old/new position semantics from §§2.3–2.4:

- add, insert, and missing-key upsert emit Add at the insertion position;
- value, index, and key removal emit Remove for the stored item at its
  pre-removal position;
- indexed replacement and present-key upsert emit Replace at the stable
  position;
- move emits Move with the source and destination positions; and
- clear and whole-list replacement emit Reset.

Python reverse atomically reverses the ordered items and their captured keys
without reprojecting them. Lengths zero and one are no-ops; reversing two or
more memberships emits exactly one Reset.

Value removal follows the base flavor's first-equal-occurrence and
missing-value idiom, and uses that membership's captured key rather than
reprojecting the item. Equal-index move, empty clear, missing keyed deletion,
and empty-to-empty replacement are true no-ops. Invalid positions and duplicate
keys fail before mutation or notification.

### 2.12 Complexity boundary

Key lookup and membership are expected O(1), as is target discovery for keyed
delete and upsert, subject to the host hash map's equality and hashing behavior.
This does not make every complete mutation O(1). Contiguous indexing,
insertion-order iteration, precise pre-removal positions, and ordinary
array/list snapshots require O(n) shifting and key-to-index repair after a
middle insertion, deletion, or move. The keyed type eliminates a consumer's
extra snapshot allocation and linear target scan; it does not promise an
impossible constant-time ordered-list deletion.

After projection and hash lookup, Python append and present-key upsert do not
scan or rebuild existing memberships; their collection-owned work is expected
amortized O(1).

Expected O(1) lookup is a design and source-review requirement. Conformance MAY
use countable equality/hash probes where a host makes that reliable, but MUST
NOT use wall-clock timing as a portable assertion.

### 2.13 Delivery, reentrancy, and hub transactions

The complete backing state and key index change first, then the local channel
fires, then the optional external hub receives the equivalent message.
Reentrant observers see a consistent item/key/index state. Subscriber failures
retain the unkeyed serviced collection's committed-state policy.

The keyed collection has no collection batch scope. If the injected hub is
already inside its own transaction/batch, local notifications remain immediate
and granular while hub delivery is deferred in original hub order. Hub batching
does not collapse keyed changes into Reset and does not weaken key-index
atomicity. For reentrant mutations, each individual operation preserves its
local-before-hub partial order; no one portable global ordering of nested local
and external events is required.

In Rust, one thread at a time delivers a serviced collection's changes, keyed
or unkeyed. A mutation on another thread waits for that delivery and records the
wait in the wait-for graph (chapter 03 §4.1). When the wait would close a cycle,
the mutation commits and queues its change for the delivering thread, which
delivers the changes in commit order, the local stream first and then the hub.
The mutation may therefore return before its change is published. If a panic
escapes the delivering thread's drain, the queued changes are discarded and a
refused change can then go unnotified, although a subscriber's panic never
causes this because the hub swallows it (chapter 03 §3.4, ADR-0260).

### 2.14 Ownership

The keyed collection never constructs, disposes, destructs, reparents, or
otherwise owns an item. Key projection and index maintenance do not change the
caller-owned lifecycle rule in §2.6.

## 3. `ObservableList<T>`

Per ADR-0026 and ADR-0304.

### 3.1 Shape

```
ObservableList<T>:
    ItemAdded   : Observable<(item: T, index: int)>
    ItemRemoved : Observable<(item: T, index: int)>
    ItemReplaced: Observable<(newItem: T, oldItem: T, index: int)>
    Reset       : Observable<unit>
    CollectionChanged : Observable<unit>  # any effective change; payload per flavor

    Add(item: T) : void
    Insert(index: int, item: T) : void
    Remove(item: T) : bool
    RemoveAt(index: int) : void
    Replace(index: int, item: T) : void
    Clear() : void
    Count : int
    this[index] : T               # per-flavor indexer
```

`CollectionChanged` is the any-change stream of ADR-0304. Each flavor names it
with its collection-changed name: C# `CollectionChanged` (the existing event,
§3.4), Python `on_collection_changed`, TypeScript `collectionChanged`, Swift
`collectionChanged`, and Rust `collection_changed()`, which returns a
`MessageHub`. Its payload is a signal. Python, TypeScript and Swift always send
a `reset` event with no items, so a subscriber re-reads the list. C# and Rust
send their existing payloads, and a portable subscriber does not depend on them.

### 3.2 Granular events

Each mutation raises exactly one granular event:

| Mutation              | Event          | Payload                             |
| --------------------- | -------------- | ----------------------------------- |
| `Add` / `Insert`      | `ItemAdded`    | `(item, insertionIndex)`            |
| `Remove` / `RemoveAt` | `ItemRemoved`  | `(item, indexBeforeRemoval)`        |
| `Replace`             | `ItemReplaced` | `(newItem, oldItem, replacedIndex)` |
| `Clear`               | `Reset`        | `unit` (no payload)                 |

`Reset` is also emitted for any bulk operation whose change set cannot be
described by a single-item event (e.g., range insertion if a flavor provides
one).

The collection-changed stream of §3.1 fires once for each effective change: each
mutation in the table above that changes the list, and each effective
whole-list replacement (§3.6). It fires after that change's granular event and
before its `Count` notification, if there is one (§3.3). A call that changes
nothing fires nothing on it, such as a `Clear` of an empty list or an
empty-to-empty replacement (§3.6). `ReadOnlyObservableList` delivers the same
emissions as its source.

Rust names the streams `item_added()`, `item_removed()`, `item_replaced()`,
and `reset()`. Each returns a typed `EventStream` whose payloads are
`ItemAddedEvent { item, index }`, `ItemRemovedEvent { item, index }`, and
`ItemReplacedEvent { new_item, old_item, index }`, and `()` for `Reset`. The
local `Count` notification is on `property_changed()`. `ObservableList::new`
takes no hub. `ObservableList::with_hub` also publishes each change to the hub
as a `CollectionChangedMessage` and a `PropertyChangedMessage` for `Count`
(ADR-0208).

### 3.3 `PropertyChanged("Count")`

After every mutation that changes `Count` (adds and removes, not replace), the
`Count` property change notification is emitted **after** the granular event.
This ordering is normative: a subscriber observing `ItemAdded` is guaranteed to
see the new count if they query `Count` inside the handler.

Bulk clears follow the same rule (clarified in v2.5.0 via ADR-0037): a
`Clear()` on a non-empty list emits `PropertyChanged("Count")` **after** the
`Reset` event, mirroring the batch-exit rule in §3.5. Clearing an empty list
changes nothing and emits nothing — neither the `Reset` event nor the `Count`
notification (ADR-0037 §2.2, matching the empty-batch case).

A failing subscriber does not skip the `Count` notification or the
collection-changed stream of §3.1 (in C#, the `CollectionChanged` event; §2.5,
ADR-0220). The list commits the change, and
each later notification of the change reaches every subscriber once. C# and
Python then rethrow the first failure. TypeScript reports the failure through
rxjs, and Rust catches a panicking subscriber; in both, the call returns
normally. Swift subscribers cannot fail. The rule covers every mutation in
§3.2, whole-list replacement (§3.6) and the batch exit (§3.5). It also covers
the dictionary's key views (§4.2), which are `ObservableList` instances behind
a read-only facade (`COL-072`).

`"Count"` is the one spec-literal notification name: every flavor emits it
unchanged, also where the member is named `count` (ADR-0060). Every other
notification name of this chapter follows the flavor idiom of ADR-0006, for
example `CurrentToken`, `current_token` and `currentToken`.

### 3.4 Platform compatibility

Where the host platform defines `INotifyCollectionChanged` (C# / WPF / .NET),
`ObservableList<T>` also raises the standard `CollectionChanged` event. Platform
binding frameworks (e.g., WPF `ItemsControl`) continue to work without
modification.

In C#, the collection-changed stream of §3.1 is `CollectionChanged` itself, so
the stream adds no member (ADR-0304).

Python, TypeScript, Swift, and Rust have no platform standard for
collection-changed notification; they omit the compatibility event. This is a flavor-idiomatic
deviation per ADR-0006 and is catalogued in ADR-0009.

### 3.5 Batch interaction

`ObservableList<T>` owns its batch scope directly — `BatchUpdate()` (C#),
`batch_update()` (Python), `withBatch()` (TypeScript and Swift), and
`batch_update(callback)` (Rust). While a scope is active on the list:

- Granular events (`ItemAdded`, `ItemRemoved`, `ItemReplaced`) are suppressed
  during the batch.
- A single `Reset` is emitted when the batch completes **and at least one
  mutation occurred** during the batch. A batch in which no mutation occurred
  emits **no** `Reset` (and no `Count` notification), mirroring the
  empty-batch-no-event rule for `CompositeVM.BatchUpdate()` (06 §4.1) and
  `GroupVM.BatchUpdate()` (07 §5).
- Nested batch scopes are **ref-counted**: opening a second scope while one is
  already live does not start a new batch, and only the completion of the
  **outermost** scope emits the single `Reset`. Inner-scope completions emit
  nothing. This matches the ref-counted nesting `CompositeVM` / `GroupVM` use
  for their own `BatchUpdate()` (06 §4.1 / 07 §5).
- In C#, the platform `CollectionChanged` event follows the same suppression
  rule.
- The collection-changed stream of §3.1 follows the same rule in every flavor.
  The outermost batch exit that mutated the list fires it once, after the
  batch-exit `Reset` and before any `Count` notification.
- When a batch completes, if `Count` changed during the batch, the
  implementation MUST emit a `PropertyChanged("Count")` notification after
  firing `Reset`. When the batch is empty or count-preserving (e.g., only
  replace operations), no `Count` notification is emitted.

Consumers who need per-item granularity inside a batch must collect mutations
themselves.

If a batch body exits exceptionally, every entered scope MUST still close. With
nonthrowing notification observers, if the body mutated the list, the outermost
exit MUST publish the same Reset and optional `Count` sequence before the
original failure propagates, and later mutations MUST behave outside that
completed scope. A failing observer of the exit notifications follows §3.3.

### 3.6 Whole-list replacement

`ObservableList<T>` exposes flavor-idiomatic `ReplaceAll(items)` (C#) /
`replace_all(items)` (Python and Rust) / `replaceAll(items)` (TypeScript and
Swift). It MUST fully materialize the input
before mutating the backing list. Passing the list itself or a view over it is
therefore safe. In flavors where input iteration can fail, materialization
failure MUST propagate without changing contents or emitting an event.

Empty-to-empty replacement is a no-op and emits nothing. Every other invocation
is an effective bulk mutation, including an equal-count replacement and an
element-for-element identical non-empty replacement. Implementations MUST NOT
require or invoke element equality to decide whether to publish.

An effective replacement emits no granular item events and exactly one Reset.
If `Count` changed, `PropertyChanged("Count")` MUST follow Reset; otherwise no
`Count` notification is emitted. Both notifications observe the complete final
snapshot.

Inside an existing list batch, replacement only marks that batch dirty. It
emits nothing immediately, and only the outermost batch exit emits the single
Reset and cardinality-dependent `Count` notification defined in §3.5.

### 3.7 Read-only facade

`ReadOnlyObservableList<T>` (§4.2) is a live, read-only facade over one
`ObservableList<T>`. A consumer MAY construct one over a list that it owns:
`new ReadOnlyObservableList<T>(list)` in C#, `ReadOnlyObservableList(list)` in
Python and Swift, `new ReadOnlyObservableList(list)` in TypeScript, and
`ReadOnlyObservableList::new(list)` in Rust. A facade reads through to its
source and stays attached to it for the source's lifetime. A view-model that
exposes an owned list read-only SHOULD create one facade per list and return
that facade on every read.

## 4. `ObservableDictionary`

Per ADR-0025.

### 4.1 Shape

The documented common case is `ObservableDictionary<TKey1, TKey2, TValue>` (the
two-key form). Each flavor implements it as a standalone class over a
compound-key backing store — `ValueTuple` keys in C#, `tuple` keys in Python,
an internal `CompositeKey` value in Swift, nested native `Map` instances in
TypeScript (the entry type exposed to consumers remains `DictionaryEntry`), and
an insertion-ordered `Vec` of `(K1, K2, V)` entries with a hash index in Rust,
where the two-key type is `ObservableMultiDictionary<K1, K2, V>`. Each
axis uses the host language's standard dictionary-key equality; in TypeScript
that is `Map`'s SameValueZero primitive equality and reference identity for
objects. There is no single-key base type. (Corrected in v2.5.0 via ADR-0038
and in v3.22.0 via ADR-0111.)

```
ObservableDictionary<TKey1, TKey2, TValue>:
    constructor(hub?: IMessageHub)              # hub is optional; absence is a safe no-op
    this[key1: TKey1, key2: TKey2] : TValue    # per-flavor indexer
    TryGetValue(key1, key2) : (found, value)   # per-flavor shape (C# out-param, Python tuple, TS object,
                                               # Swift get -> TValue?, Rust get -> Option<V>)
    Add(key1: TKey1, key2: TKey2, value: TValue) : void
    Remove(key1: TKey1, key2: TKey2) : bool
    ContainsKey(key1, key2) : bool
    Clear() : void
    Count : int

    Keys1 : ReadOnlyObservableList<TKey1>    # distinct Key1 values, live read-only view
    Keys2 : ReadOnlyObservableList<TKey2>    # distinct Key2 values, live read-only view

    ItemAdded    : event/Observable<(key1, key2, value)>
    ItemRemoved  : event/Observable<(key1, key2, value)>
    ItemReplaced : event/Observable<(key1, key2, newValue, oldValue)>
    Reset        : event/Observable<unit>
    CollectionChanged : event                # C# only (INotifyCollectionChanged)
```

`Add` is a strict insert. For a key pair that is already present, it fails
and changes nothing: the stored value, the entries, both key views, and `Count`
stay the same, and no local event or hub message is sent. The failure types are
the duplicate-key types of the keyed collection (§2.10): C# throws
`ArgumentException`, Python raises `ValueError`, TypeScript throws `Error`,
Swift throws `ObservableDictionaryError.duplicateKey`, and Rust returns
`Err(VmxError::InvalidArgument(_))` (ADR-0214). The indexer, `set`, and Rust
`insert` replace the value of a present key pair instead and report no
duplicate.

Each effective mutation raises one local event (ADR-0503):

| Mutation                                               | Event          | Payload                            | Rust action |
| ------------------------------------------------------ | -------------- | ---------------------------------- | ----------- |
| `Add`, or the upsert, on an absent pair                | `ItemAdded`    | `(key1, key2, value)`              | `Add`       |
| The upsert on a present pair                           | `ItemReplaced` | `(key1, key2, newValue, oldValue)` | `Replace`   |
| `Remove` of a present pair                             | `ItemRemoved`  | `(key1, key2, value)`              | `Remove`    |
| `Clear()` on a dictionary with entries                 | `Reset`        | none                               | `Reset`     |
| `Add` on a present pair, or `Remove` of an absent pair | none           | —                                  | none        |
| `Clear()` on an empty dictionary                       | none           | —                                  | none        |

The upsert is the C# indexer, Python `d[key1, key2] = value`, TypeScript and
Swift `set`, and Rust `insert` (ADR-0009 §2.19). `Remove` is `delete` in
TypeScript and Swift (ADR-0009 §2.17). Python names the events `on_item_added`,
`on_item_removed`, `on_item_replaced` and `on_reset`. C# also raises
`CollectionChanged` after each event. Rust `ObservableMultiDictionary` has no
granular event: `collection_changed()` receives one `CollectionChangedMessage`
with the action in the last column (§4.2, ADR-0208).

### 4.2 Distinct-key observable views

`Keys1` and `Keys2` are live, read-only `ReadOnlyObservableList<TKey>` views
that stay in sync with mutations (ADR-0193). A `ReadOnlyObservableList<T>` is a
facade over the dictionary's backing `ObservableList<T>`. It has every read and
subscribe member of `ObservableList<T>` (§3.1), including the C# platform
events, and no mutator and no batch member. It does not expose the backing
list: the C# `CollectionChanged` and `PropertyChanged` events carry the facade
as sender. Only the dictionary changes a key view.

- `Keys1` holds the set of distinct Key1 values currently present in the
  dictionary, in insertion order of their **first** appearance.
- `Keys2` holds the set of distinct Key2 values currently present, in insertion
  order of their **first** appearance.
- When a key value disappears from all entries (because the last entry for that
  key was removed), it is removed from the corresponding key list.

Consumers can bind to `Keys1` or `Keys2` independently to build category-view
or identifier-view UIs without walking the full dictionary.

`Add`, `Remove`, `Clear`, and an indexer or `set` call that inserts a new key
pair change the dictionary in this order (ADR-0177):

1. The entries and `Count` change.
1. Each key view that changes notifies its own subscribers. A view changes only
   when a distinct key first appears or last disappears.
1. The dictionary raises its local events (§4.1), then sends the hub message (§4.6).

The order of the `Keys1` and `Keys2` notifications is not specified. A handler
on one key view reads the updated entries, the updated `Count`, and its own
updated view. It must not rely on the state of the other view. A handler on a
dictionary event, and a hub subscriber, read both views updated for that
mutation. A value replacement at an existing key pair changes no key view.
`Clear()` on an empty dictionary changes nothing and sends nothing: no key-view
notification, no local event and no hub message (ADR-0292).

If a key-view handler changes the dictionary, the nested mutation follows the
same order. The outer mutation then completes its remaining steps. No single
global order of nested and outer events is required. During a nested mutation,
a view can still lack the change of the outer mutation. The outer change shows
in that view when the outer mutation completes.

Rust `ObservableMultiDictionary::new` takes no hub, and `with_hub` takes one.
`keys1()` and `keys2()` return live `ReadOnlyObservableList` views. A view has
the read and subscribe members of `ObservableList` and no mutator (ADR-0208).
The local collection-changed event is `collection_changed()`. Rust has no
indexer and no `TryGetValue`; `get` returns `Option<V>` (ADR-0009). One Rust
thread at a time delivers a dictionary's changes. A mutation on another thread
waits for that delivery and records the wait in the wait-for graph (chapter 03
§4.1). When the wait would close a cycle, the mutation commits and queues its
change for the delivering thread, which delivers the changes in commit order
(ADR-0208).

### 4.3 No cascading insertion

Adding an entry with a new Key1 does **not** automatically create entries for
other Key2 slots. Consumers insert every entry explicitly. This is a deliberate
departure from the 2012 predecessor (per ADR-0025 §3).

### 4.4 Null keys

Null / `None` keys are not permitted. Passing a null key raises:

- C#: `ArgumentNullException`
- Python: `TypeError`
- TypeScript: `Error`

Swift and Rust keys are statically typed and have no runtime null check. A
non-optional key type cannot hold a null key; a caller-chosen optional key type
(`String?`, `Option<String>`) is accepted as is.

### 4.5 Enumeration order

Enumeration yields entries in insertion order. Flavors that cannot guarantee
insertion order must document the deviation in
`spec/ADRs/0009-cross-flavor-divergence-catalogue.md`.

### 4.6 Hub integration

If a hub is provided at construction time (following the same pattern as
`ServicedObservableCollection<T>` §2.2), mutations publish a
`CollectionChangedMessage` to the hub after the dictionary's last local event:
`CollectionChanged` in C#, the granular or `Reset` event in Python, TypeScript
and Swift, and the `collection_changed()` message in Rust. A failing local
handler does not suppress the hub message (§2.5). Null-hub fallback applies.

A failing `Keys1` or `Keys2` subscriber skips no later step of the mutation
(§2.5, ADR-0220). The dictionary still updates the other key view, raises its
own events and sends the hub message. When the call returns, both key views
match the entries. A key view notifies before the dictionary's events, so in C#
and Python its failure is the first failure, and the call rethrows it
(`COL-072`).

### 4.7 Hub message element shape

The `CollectionChangedMessage` element type carries the full dictionary entry —
both keys and the value — so subscribers can recover the full identity of the
mutated entry without additional context. The concrete payload shape is
flavor-idiomatic per ADR-0006:

- **C#**: `KeyValuePair<(TKey1, TKey2), TValue>` — key tuple + value.
- **Python**: `(key1, key2, value)` tuple.
- **TypeScript**: `{ key1: TKey1; key2: TKey2; value: TValue }` object
  (`DictionaryEntry<TKey1, TKey2, TValue>`).
- **Swift**: `DictionaryEntry<TKey1, TKey2, TValue>` struct — both keys + value.
- **Rust**: the non-generic hub `CollectionChangedMessage` carries the action
  and no entry payload; subscribers read `ObservableMultiDictionary::entries()`. See
  ADR-0009 §2.15.

For `Clear()`, the hub message uses action `Reset` with empty `NewItems` and
`OldItems` arrays (no entry data is needed because the entire collection is
cleared). This divergence between flavors is catalogued in ADR-0009.

The hub message positions follow the §2.4 tables (ADR-0193). A position is the
entry's index in enumeration order (§4.5):

| Action  |     `index` |  `oldIndex` | `newIndex` | Rust `old_index`    | Rust `new_index`  |
| ------- | ----------: | ----------: | ---------: | ------------------- | ----------------- |
| Add     |   insertion |          -1 |  insertion | `None`              | `Some(insertion)` |
| Remove  | pre-removal | pre-removal |         -1 | `Some(pre-removal)` | `None`            |
| Replace |    replaced |    replaced |   replaced | `Some(replaced)`    | `Some(replaced)`  |
| Reset   |          -1 |          -1 |         -1 | `None`              | `None`            |

Remove reports the position that the entry had just before the removal. Add
and Replace report the entry's position when the hub message is sent. A local
subscriber can change the dictionary before the hub message. If it moves the
entry, Add and Replace report the new position. If it removes the entry, they
report -1. A value replacement does not move the entry, so its old and new
positions are equal. The Rust single-key `ObservableDictionary<K, V>` follows
the same table. It has no local event, so its positions are the commit
positions.

## 5. Paging: `PagedComposition<TVM>`

Per ADR-0023 (helper portion).

### 5.1 Shape

```
PagedComposition<TVM>:
    constructor(source, pageSize = 0)       # iterable composition source — per-flavor
                                            # idiom: IEnumerable<TVM> (C#),
                                            # Iterable[TVM] or factory callable (Python),
                                            # PagedCompositionSource<TVM> (TS),
                                            # [TVM] (Swift), Vec<T> (Rust);
                                            # Swift and Rust also take a CompositeVM;
                                            # Rust requires page_size
    implements IPageable                     # per 14-capabilities.md §2.10

    PageSize         : int     # mutable; 0 = all items on one page
    CurrentPageIndex : int     # mutable; clamped to [0, max(0, PageCount-1)] (§5.4)
    PageCount        : int     # derived: ceil(source.Count / PageSize), or 1 when PageSize == 0
    IsPagingEnabled  : bool    # derived: PageSize > 0

    move_to_first_page()       # targets 0 (ADR-0251); no-op when at first page
    move_to_previous_page()    # clamps a stale index first (ADR-0251); no-op at lower bound
    move_to_next_page()        # clamps a stale index first (ADR-0251); no-op at upper bound
    move_to_last_page()        # targets max(0, PageCount-1) (ADR-0251); no-op when at last page

    move_to_first_page_command     # RelayCommand; enabled when CurrentPageIndex > 0 (ADR-0308)
    move_to_previous_page_command  # RelayCommand; enabled when CurrentPageIndex > 0
    move_to_next_page_command      # RelayCommand; enabled when CurrentPageIndex < PageCount-1
    move_to_last_page_command      # RelayCommand; enabled when CurrentPageIndex < PageCount-1
    refresh()                      # C#, Python and TypeScript only; delivers a source change (§5.2)

    Items : Iterable<TVM>      # read-only; current page slice
    Count : int                # count of items in current page (not total)
    PropertyChanged : event/Observable<string>   # paging property names (§5.7): C# event,
                                                 # Python on_property_changed, TypeScript and
                                                 # Swift propertyChanged, Rust PropertyChangedMessage on hub()
```

The state fields are integers. TypeScript's `number`-typed constructor and
setters reject `NaN`, infinities, and fractional candidates with `RangeError`
before mutation or notification; negative finite integers retain the normal
zero-clamping behavior (ADR-0114).

Each page command is a `RelayCommand` (chapter 04) whose task calls the matching
move call. C#, Python, TypeScript and Swift expose the commands as properties,
and Rust as a method that returns one. A command is built on its first read and
cached (ADR-0159). Each publication of the pager's `CurrentPageIndex` or
`PageCount` notification (§5.7) re-evaluates the command's predicate and raises
`CanExecuteChanged`. A notification for `Items` alone does not. A source change
that the pager does not observe reaches a command only when the pager next
publishes one of those two names (§5.2). The trigger in each flavor is set out in
ADR-0308.

### 5.2 Decorator semantics

`PagedComposition<TVM>` **decorates** an iterable composition source. The
pager never changes the caller's repeatable source. Enumerating a one-shot
source consumes it (see below). How the pager reads the source depends on the
flavor.

C#, Python and TypeScript do not hold the items. They compute each slice on
demand from the live source. Swift and Rust page a stored copy that they take
at construction. Swift copies the `[TVM]` array value. Rust takes the `Vec<T>`
by value. A later change to the caller's array or `Vec` does not reach the
stored copy.

To change the Swift copy, call `setSource(_:)` (ADR-0060 §2.5). To change the
Rust copy, call `set_source`, `push` or `remove_at`. These Rust calls change
only the stored copy. Swift `init(sourceComposite:)` and Rust
`PagedComposition::from_composite` follow the composite through its local
collection-change stream. Each emission replaces the stored copy with the
current children of the composite (ADR-0208).

`PageCount` and `Items` always read the current source: the live source in C#,
Python and TypeScript, and the stored copy in Swift and Rust. An observed source
stream (§5.5) delivers a source change. In Swift and Rust, the update calls
above also deliver a source change. After a delivered change, the pager clamps
an out-of-range `CurrentPageIndex` to `[0, max(0, PageCount-1)]`. The
`max(0, …)` term covers the empty-source case (`PageCount == 0`). There, the
index clamps to `0` rather than to `-1` (§5.4).

In C#, Python and TypeScript, a change to a live source that the pager does not
observe shows on the next read. The pager does not clamp `CurrentPageIndex`
until a delivered change, the next `CurrentPageIndex` assignment, a `PageSize`
assignment that changes the page size, a page move call, or a `Refresh()` call
(`refresh()` in Python and TypeScript). A previous or next
move clamps a stale index before it picks its target. A first or last move
targets `0` or `max(0, PageCount-1)` without reading the stored index. Each move
lands on a page in `[0, max(0, PageCount-1)]` and publishes only when the index
changes (ADR-0251).

`Refresh()` is the delivered change for such a source in C#, Python and
TypeScript. It runs the path of an observed change (§5.5): it re-reads the
source, clamps `CurrentPageIndex`, and publishes the delivered-change sequence of
§5.7, also when nothing changed. After disposal it changes nothing and publishes
nothing (§5.6). Swift and Rust page a stored copy and have no refresh call, so a
caller updates their copy through the calls named above (ADR-0308).

In Python and TypeScript, a source that can be enumerated only once is the one
exception to on-demand slices. In TypeScript, a one-shot source is a direct
iterator such as a generator object. In Python, it is any `Iterator`. These
flavors materialize a one-shot source once at construction. Later reads page
that snapshot. Swift takes an array or a `CompositeVM`, and Rust takes a `Vec`,
so a one-shot source cannot occur there. C# does not materialize a one-shot
source. Materialize a one-shot C# source, such as a consuming or reader-backed
iterator, first, for example with `ToList()`. The pager then pages that copy.
Python and TypeScript also take a factory, which each read calls again. The
TypeScript sample shows both cases:

```ts
function* notes() {
  yield* loadNotes();
}

// One-shot: materialized once; later reads page the same snapshot.
const snapshot = new PagedComposition(notes(), 20);

// Live: the factory returns a fresh generator for every read.
const live = new PagedComposition(() => notes(), 20);
```

In Python, `PagedComposition(notes(), 20)` pages a snapshot and
`PagedComposition(notes, 20)` re-reads the factory. Every source must be finite,
because `PageCount` needs its total length. A one-shot source whose enumeration
throws fails construction, and the snapshot holds item references only: the
pager never disposes the items it pages.

### 5.3 `PageSize = 0` semantics

When `PageSize == 0`:

- `IsPagingEnabled` is `false`.
- `PageCount` is `1`.
- `CurrentPageIndex` is `0`.
- `Items` yields all source items.

This makes `PageSize = 0` the "off" switch for paging: the decorator passes
through the entire source without slicing.

### 5.4 Empty source

When the source is empty:

- `PageCount` is `0` when `PageSize > 0`.
- `CurrentPageIndex` is `0` (stays clamped to `0` even if `PageCount == 0`).
- `Items` yields no items.

Navigation verbs are all no-ops on an empty source.

### 5.5 Source observation

`PagedComposition<TVM>` observes source mutation streams when the source exposes
them. Observable-list split streams (`ItemAdded` / `ItemRemoved` /
`ItemReplaced` / `Reset`, with per-flavor casing) and composite-style
`CollectionChanged` streams are both valid source shapes.

A `FilteredCompositeVM` (chapter 06 §9) is also a valid source. After each
recompute it publishes one collection `Reset` (`COL-084`). C#, Python and
TypeScript take it in the pager constructor and page its `Visible` sequence.
Swift takes it through `init(sourceFiltered:pageSize:)`, and Rust through
`PagedComposition::from_filtered`. Each replaces its stored copy with `Visible`
after each `Reset`. The pager pages `Visible` in view order and never reads or
changes the `Current` of the view or of the source composite. After the view is
disposed, the pager keeps paging its last `Visible` (`COL-085`, ADR-0305).

Swift observes only a `CompositeVM` or a `FilteredCompositeVM` source, through
`init(sourceComposite:)` and `init(sourceFiltered:pageSize:)`. It does not
observe `ObservableList` split streams. A caller updates a Swift array source
through the call that §5.2 names.

Rust observes only a `CompositeVm` or a `FilteredCompositeVm` source, through
`PagedComposition::from_composite` and `PagedComposition::from_filtered`. A `Vec` source is a stored copy that a
caller updates through the calls that §5.2 names. Rust publishes each paging
change as a `PropertyChangedMessage` on the pager's hub, with the snake_case
names `page_size`, `is_paging_enabled`, `page_count`, `current_page_index`,
and `items`, in the order of §5.7. A call that changes nothing publishes nothing.
`dispose` stops the source observation and the publication (ADR-0208). §5.6
gives the rest of the disposal rule.

### 5.6 Disposal

After `dispose()`, a pager's paging and source calls change no state and
publish nothing. The calls are the page-size and page-index writes, the four
page move calls, the refresh call in C#, Python and TypeScript, and the calls that
change the stored copy: `setSource(_:)` in
Swift, and `set_source`, `push` and `remove_at` in Rust. Rust also has
`next_page` and `previous_page`, so its page move calls number six, and all six
change no state after disposal. A Rust `remove_at` removes nothing and returns
`None`. Reads keep the last page size, page index,
page count and items. All five flavors follow this rule (ADR-0214 rule 1,
corrected by ADR-0254). It is the post-disposal behavior that `DISP-006`
requires of this helper.

The page commands (§5.1) follow the same rule. `Dispose()` disposes every command
that the pager has built, before it completes the property-changed stream. A
command read after disposal is disposed, and executing it changes no state and
publishes nothing (ADR-0308).

### 5.7 Property notifications

A pager publishes the name of each paging property that a call changes on its
property-changed member (§5.1), in the flavor idiom (ADR-0006): `PageSize` in
C#, `page_size` in Python and Rust, `pageSize` in TypeScript and Swift.

| Trigger                                                        | Notifications, in order                                                       |
| -------------------------------------------------------------- | ----------------------------------------------------------------------------- |
| A `PageSize` change                                            | `PageSize`, `IsPagingEnabled`, `PageCount`, `CurrentPageIndex`, `Items`       |
| A `CurrentPageIndex` change by the setter or a page move       | `CurrentPageIndex`, `Items`                                                   |
| A delivered source change (§5.5, or a §5.2 source-update call) | `PageCount`, then `CurrentPageIndex` only when the index clamps, then `Items` |
| A call that changes nothing                                    | none                                                                          |

A page-size change publishes all five names, also when `IsPagingEnabled` or the
index does not change. A page move that first clamps a stale index (ADR-0251)
publishes `CurrentPageIndex` and `Items` only when the stored index changes, and
never `PageCount`. A delivered source change publishes `PageCount` and `Items`
also when the page count does not change. No flavor publishes `Count`. After
disposal nothing is published (§5.6). `COL-076` is normative.

## 6. Token paging: `TokenPagedComposition<TVM, TToken>`

Per ADR-0069, ADR-0078, and ADR-0136.

### 6.1 Shape

```
TokenPagedComposition<TVM, TToken>:
    constructor(fetch_next,                 # async function: token? -> (items, nextToken?)
                autoConstructOnAdd?, pagesEqual?, cleanupItem?)   # options, see below and §6.2

    Items        : IReadOnlyList<TVM>       # accumulated loaded items
    CurrentToken : TToken?                  # token for the next load; null/nil/None after terminal page
    HasMore      : bool                     # true before first fetch, then CurrentToken != null/nil/None

    LoadMoreCommand : AsyncRelayCommand     # fetches CurrentToken, appends returned items
    RefreshCommand  : AsyncRelayCommand     # fetches from initial token; replaces or retains accumulator (§6.2)

    Restore(items, nextToken)               # installs saved items and their token without a fetch (§6.2)
    Reset()                                 # returns to the state before the first load (§6.2)

    CollectionChanged                       # reset event after effective accumulator mutations
    PropertyChanged                         # Items / CurrentToken / HasMore changes
```

The token is opaque to VMx. `null` / `None` / `nil` is the initial token and the
terminal "no more pages" token.

The page-equality hook decides whether a refreshed page matches the accumulator
(§6.2). Each flavor names the options as follows:

| Flavor     | Page-equality hook and default                                        | Auto-construct option                    |
| ---------- | --------------------------------------------------------------------- | ---------------------------------------- |
| C#         | `pagesEqual`; compares the items with `EqualityComparer<TVM>.Default` | `autoConstructOnAdd`                     |
| Python     | `pages_equal`; list equality                                          | `auto_construct_on_add`                  |
| TypeScript | `options.pagesEqual`; compares the items with `Object.is`             | `options.autoConstructOnAdd`             |
| Swift      | `pagesEqual:`; no two pages are equal (ADR-0009)                      | `autoConstructOnAdd:`                    |
| Rust       | the `PartialEq` of the item type; no parameter                        | `with_auto_construct_loader` constructor |

A `CurrentToken` read runs no user code while it holds a pager lock. C#,
Python, TypeScript and Swift copy or return the stored token. Rust returns a
clone, so it requires `Token: Clone + Send + Sync + 'static` (ADR-0202). It
copies a shared handle to the stored token under the cursor lock and runs
`Token::clone` after it releases that lock. Clones of one stored token can run
at once, and a `Token::clone` can read `CurrentToken` again on its own thread.
Each load reads the token the same way.

### 6.2 Load and refresh semantics

`LoadMoreCommand` calls `fetch_next(CurrentToken)`, appends returned items to the
accumulator, stores the returned next token, and emits a coarse `Reset`
collection event when the page has at least one item. A load whose page is empty
does not mutate the accumulator and emits no collection event (ADR-0287). When
the returned token is terminal, `HasMore` becomes false
and `LoadMoreCommand.CanExecute` returns false.

`RefreshCommand` calls `fetch_next(null)` and treats the result as a new first
page. `Items` and `CurrentToken` always describe one contiguous prefix loaded
from the initial token: after any commit, `CurrentToken` is the continuation
that follows the last accumulated item. Let *A* be the accumulator, *P* the
refreshed page's items, and *T* its next token. *P* matches the head of *A* when
*P* is no longer than *A* and the flavor's equality/comparer hook accepts *P*
against the first `len(P)` items of *A*.

1. **Unchanged loaded prefix.** When *P* matches and is as long as *A*, the
   accumulator is not mutated, no collection event is emitted, and
   `CurrentToken` becomes *T*. *T* is the refreshed continuation for exactly the
   retained items, so a changed opaque token or a newly terminal token is
   adopted.
1. **Retained longer prefix.** When *P* matches, is shorter than *A*, is
   non-empty, and *T* is not terminal, the accumulator is not mutated, no
   collection event is emitted, and `CurrentToken` keeps its prior value,
   including a prior terminal value. *T* addresses items the accumulator
   already holds; adopting it would make the next `LoadMoreCommand` append them
   again.
1. **Replacement.** Otherwise — a differing head, a page longer than *A*, or an
   empty or terminal page shorter than *A* — the accumulator is replaced with
   *P*, `CurrentToken` becomes *T*, and a coarse `Reset` event is emitted. An
   empty or terminal first page shorter than the accumulator shows that the
   retained later items are no longer part of the result set.

Head equality establishes only that the first page is unchanged. It says
nothing about later pages, which VMx neither refetches nor reconciles, and VMx
never compares or interprets token values, so it cannot detect a backend that
invalidates a retained continuation. A consumer that needs every refresh to
resynchronize from the first page supplies an equality hook that rejects every
match (Rust uses the item type's `PartialEq` as its hook), which makes each
refresh take the replacement branch.

Refresh and load notifications follow one order. A refresh that does not mutate
the accumulator, and a load whose page is empty, publish no `CollectionChanged`,
then `Items`, `CurrentToken`, and `HasMore` property notifications in that order,
then re-signal both commands' `CanExecuteChanged`. A refresh that replaces the accumulator, and a
load that appends items, publishes one `Reset` before that same sequence. A
fetch or equality hook that fails leaves `Items`, `CurrentToken`, and `HasMore`
unchanged, publishes nothing, and surfaces the failure through the command.
A Rust loader returns `VmxResult<(Vec<T>, Option<Token>)>`; `refresh()` and
`load_next()` return the failure, and a loader panic resumes on their caller
(ADR-0321).
These notifications run where the fetch completes. The composition does not
marshal them to the caller's thread (chapter 11 §3.1, ADR-0195).

A failing subscriber of one of these steps skips no later step of the same
committed load or refresh (`COL-073`, ADR-0239, extending ADR-0220). The steps
are the `Reset` event, the `Items`, `CurrentToken` and `HasMore` property
notifications, and the re-signal of both commands. A subscriber that disposes the
composition stops the later steps. C# and Python rethrow the first failure after
the last step, so the load or refresh call surfaces it. TypeScript, Swift and
Rust return normally (chapter 03 §3.6).

Each load or refresh supersedes every operation started before it. An
operation that completes after a later load or refresh started is stale: it
MUST return without mutating state or publishing notifications, and it skips
auto-construction when it detects that it is stale before constructing. VMx does
not cancel a superseded run. Its command stays in flight until the fetch ends
(chapter 04 §10.2), and a failed fetch still takes that command's failure route
(`COL-102`, ADR-0476). A `LoadMoreCommand` run that finds `HasMore` false when its
load starts, because a refresh or another load committed a terminal token after
the command admitted the run, is not an operation start: it MUST NOT call
`fetch_next`, mutate state, publish notifications, or supersede any operation.

`Restore(items, nextToken)` replaces `Items` with a copy of `items` and
`CurrentToken` with `nextToken` without calling `fetch_next`. The composition
then counts as loaded, so `HasMore` is false when `nextToken` is terminal. The
caller passes the token that continues after the last of the items. `Reset()`
empties `Items`, clears `CurrentToken` and makes `HasMore` true, as before the
first load (`COL-099`..`COL-101`, ADR-0454). These rules apply to both calls:

- Each call is an operation start that supersedes every load and refresh in
  flight. It starts and commits in one step, so no other operation comes between.
- Each call publishes the property and re-signal sequence above, also when the
  values are equal. One `Reset` comes first when the accumulator held an item
  before the call or holds one after it. The failing-subscriber rule above
  applies, and C# and Python rethrow the first failure to the caller of the call.
- `Restore` copies `items` before it starts. A collection that fails while it is
  copied changes nothing and supersedes nothing.
- `Restore` does not auto-construct: the caller passes each item in the status
  that it wants. A later refresh compares its first page with the restored items,
  as with loaded items.
- After disposal, neither call mutates state or publishes notifications.
- A Rust call waits for another thread's commit, as a load does. When the wait is
  refused, the call commits and publishes at once, and it is not discarded
  (chapter 03 §4.1).

When auto-construction is enabled and returned items are VMx component VMs,
they are constructed before the reset event is emitted. C# enables it with the
`autoConstructOnAdd` constructor parameter, Python with
`auto_construct_on_add`, TypeScript with the `autoConstructOnAdd` option,
Swift with the `autoConstructOnAdd:` initializer argument, and Rust with the
`TokenPagedComposition::with_auto_construct_loader` constructor.

A construct that fails under auto-construction fails the load or refresh that
started it, like a fetch failure (`COL-075`, ADR-0261). The composition destructs
each item that this operation constructed, in reverse order, back to
`Destructed`. `Items`, `CurrentToken` and `HasMore` stay unchanged, and the
operation publishes no `Reset` and no property notification. An item that was
`Constructed` before the operation keeps its status, and an item that the
operation did not construct is not disposed. When a compensating `destruct()`
also fails, the operation fails with the rollback failure, which carries both
failures (ADR-0123). A stale or disposed operation keeps the rules above: it
commits nothing and constructs nothing more.

Disposal is terminal for suspended load/refresh completions. If `dispose()` wins
the race while a fetch is in flight, the resumed operation MUST return without
mutating `Items`, advancing `CurrentToken`, changing `HasMore`, or publishing
collection/property notifications.

The caller owns every item that `fetch_next` returns (`COL-077`, ADR-0273). The
composition never disposes an item. It destructs an item only in the rollback above,
for an item that the failed operation constructed. A refresh that replaces the
accumulator, a fetched page that is not committed, and `dispose()` leave each item in
its current status. The caller destructs and disposes items that it no longer needs.

A caller can pass an optional `cleanupItem` callback. Each item of each fetched page
is then one ownership unit, even when it is reference-identical to another item, and
the composition calls the callback exactly once for each unit that it releases
(`COL-079`..`COL-081`, ADR-0301). A caller that passes the callback MUST NOT return an
item that the composition still holds, as spec 23 §9 requires for cleanup:

- an item that a replacing refresh displaces from the accumulator;
- an item of a fetched page that the composition does not commit: a page of a
  refresh that keeps the accumulator, a page of a stale, failed or post-dispose
  operation, or a page whose auto-construct rolled back;
- an item that the composition holds when it is disposed;
- an item that `Restore` or `Reset` displaces from the accumulator, and an item given
  to `Restore` after disposal, which the composition does not hold (ADR-0454).

Each item given to `Restore` is one ownership unit too. A caller that passes the
callback MUST NOT give `Restore` an item that the composition still holds.

The callback runs after the notification steps of the operation that releases the
unit, and outside any lock that the composition holds. An operation that publishes no
notification, such as one whose page is not committed, runs the callback when it ends.
A unit is released once, so a
second `dispose()` calls the callback for no unit. A failing callback skips no later
unit and no later step, and it does not change the outcome of the operation. Without
the callback the composition calls no caller code that it did not call before. The
composition still never disposes an item itself: the callback is the caller's release,
and it runs only for the units listed above.

## 7. Composition with other helpers

### 7.1 Filter-then-page ordering

When both `SearchableState<T>` (ADR-0014) and `PagedComposition<TVM>` wrap the
same composition, the correct ordering is:

```
source: CompositeVM<ItemVM>
  → SearchableState<ItemVM>   (produces: filtered view)
    → PagedComposition<ItemVM>  (source: filtered view)
```

`PagedComposition` takes the filtered view as its source. Paging is applied
**after** filtering. Page arithmetic (page count, current-page slice) is
computed over the filtered item count, not the total source count.

A `FilteredCompositeVM` (chapter 06 §9, ADR-0305) is a filtered source of the
same kind, and it publishes one collection `Reset` after each recompute:

```
source: CompositeVM<ItemVM>
  → FilteredCompositeVM<ItemVM>  (produces: visible projection)
    → PagedComposition<ItemVM>  (source: the view)
```

The stage order is filter, then sort (the view's ordering), then page.

Reversing the order (page first, then filter) is permitted by the spec but is
rarely the desired behaviour and is therefore not the documented idiomatic
pattern.

### 7.2 Batch interaction

When a `BatchUpdate()` scope is active, `ObservableList<T>` suppresses granular
events and emits a single `Reset` on completion (per §3.5). In C#, Python and
TypeScript, a `PagedComposition<TVM>` wrapping that list observes the `Reset`
once. It publishes the delivered-source-change sequence of §5.7 once after the batch,
not once per item.

### 7.3 Serviced collections with composition helpers

`ServicedObservableCollection<T>` publishes `CollectionChangedMessage` to the
hub on every mutation, even when wrapped by `SearchableState` or
`PagedComposition`. The hub publication is triggered by the mutation, not by
the downstream view's state. Consumers observing the hub receive the raw change
regardless of what filtering or paging is applied on top.

`KeyedServicedObservableCollection<TKey, TItem>` composes with the same helpers
through its ordinary ordered read and collection-change surface. Filtering and
paging operate on stored items in insertion order; the captured-key index is an
additional lookup facility and requires no adapter, special-case projection,
or dictionary-entry wrapper. Hub observers likewise receive the raw
list-compatible keyed-collection mutation before any downstream view logic.

## 8. Conformance

Chapter 12 §24 holds the `COL` IDs, §31 the `AGCH` IDs, and §30 the `DISP` IDs.
The table maps each ID to the rules of this chapter, and chapter 12 states the
behavior of each ID.

| IDs                                                                                               | Rules                                                                                                          |
| ------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| `COL-001`..`COL-004`, `COL-048`..`COL-055`                                                        | §2.1–§2.6 serviced observable collections (ADR-0024, ADR-0096, ADR-0097)                                       |
| `COL-056`..`COL-064`                                                                              | §2.7–§2.14 keyed serviced collection (ADR-0097, ADR-0214)                                                      |
| `COL-005`..`COL-009`, `COL-023`, `COL-040`..`COL-047`, `COL-093`                                  | §3 `ObservableList<T>` (ADR-0026, ADR-0089)                                                                    |
| `COL-082`..`COL-083`                                                                              | §3 `ObservableList<T>` collection-changed stream and its failing-subscriber rule (ADR-0304)                    |
| `COL-010`..`COL-015`, `COL-022`, `COL-067`, `COL-068`, `COL-070`, `COL-071`                       | §4 `ObservableDictionary` (ADR-0025, ADR-0177, ADR-0214)                                                       |
| `COL-016`..`COL-021`, `COL-031`, `COL-074`, `COL-076`, `COL-084`..`COL-087`                       | §5 `PagedComposition<TVM>` (ADR-0023, ADR-0251, ADR-0271, ADR-0305, ADR-0308)                                  |
| `COL-024`..`COL-030`, `COL-065`, `COL-075`, `COL-077`, `COL-078`, `COL-079`..`COL-081`, `COL-094` | §6 `TokenPagedComposition<TVM, TToken>` (ADR-0069, ADR-0202, ADR-0261, ADR-0273, ADR-0287, ADR-0301, ADR-0321) |
| `COL-032`..`COL-039`                                                                              | chapter 01 §1.4 shared `Move` (ADR-0085)                                                                       |
| `COL-066`, `COL-069`, `COL-072`, `COL-073`                                                        | §2, §3, §4 and §6.2 failing subscribers (ADR-0171, ADR-0191, ADR-0220, ADR-0239)                               |
| `COL-088`..`COL-092`                                                                              | §10 `ChangeSet<TKey>` (ADR-0309)                                                                               |
| `COL-095`..`COL-097`                                                                              | §11 `SelectionSet<TKey>` (ADR-0324)                                                                            |
| `COL-098`                                                                                         | §10.3 and §11.2 failing subscribers (ADR-0191, ADR-0398)                                                       |
| `COL-099`..`COL-101`                                                                              | §6.2 `Restore` and `Reset` of `TokenPagedComposition<TVM, TToken>` (ADR-0454)                                  |
| `COL-102`                                                                                         | §6.2 failure of a superseded load or refresh (ADR-0476)                                                        |
| `AGCH-001`..`AGCH-012`                                                                            | §9 dynamic aggregate change stream (ADR-0098, ADR-0192, ADR-0214)                                              |
| `DISP-006`                                                                                        | §2.6, §5.6 and §6 repeated disposal of the collection, paging, batch, aggregate and projection helpers         |

## 9. Dynamic aggregate change stream

Per ADR-0098, `AggregateChangeStream<T>` observes one live membership source
and the selected local change stream of every current distinct member. It is a
standalone helper, not a collection, a hub extension, or application revision
state.

### 9.1 Read-only membership source

VMx defines an additive read-only capability with this portable shape:

```text
ObservableMembershipSource<T>:
    snapshot() -> ordered snapshot<T>
    subscribe_membership(callback) -> disposable subscription

AggregateChange<T>:
    Reason : Initial | Membership | Item | Batch
    Item   : T?  # present only for Item

AggregateChangeStream<T>:
    constructor(source, observe_item)
    observe(emit_initial = false) -> hot observable/publisher
    batch()/withBatch(callback) -> explicit ref-counted coalescing scope
    dispose()
```

The exact idiomatic capability surface is:

| Flavor     | Capability                                       | Snapshot                      | Structural subscription                         |
| ---------- | ------------------------------------------------ | ----------------------------- | ----------------------------------------------- |
| C#         | `IObservableMembershipSource<T>`                 | `IReadOnlyList<T> Snapshot()` | `IDisposable SubscribeMembership(Action)`       |
| Python     | `ObservableMembershipSource[T]` protocol         | `snapshot() -> tuple[T, ...]` | `subscribe_membership(callback) -> Disposable`  |
| TypeScript | `ObservableMembershipSource<T>`                  | `snapshot(): readonly T[]`    | `subscribeMembership(callback): Subscription`   |
| Swift      | `ObservableMembershipSource` (`Item: AnyObject`) | `snapshot() -> [Item]`        | `subscribeMembership(_:) -> AnyCancellable`     |
| Rust       | `ObservableMembershipSource<T: VmNode>`          | `snapshot() -> Vec<T>`        | `subscribe_membership(handler) -> Subscription` |

Rust's exact additive contract, including its handler bounds, is:

```rust
pub trait ObservableMembershipSource<T>: Clone + Send + Sync + 'static
where
    T: VmNode,
{
    fn snapshot(&self) -> Vec<T>;
    fn subscribe_membership<F>(&self, handler: F) -> Subscription
    where
        F: Fn() + Send + Sync + 'static;
}
```

The source's `Clone` is a shared handle, not a copied collection. `VmNode`,
`VmCollection`, and all other existing Rust collection traits remain unchanged;
external implementations gain no requirement.

The capability is independent of every existing collection interface,
protocol, and trait. Existing external implementations gain no requirement.
VMx supplies it directly on these source families:

1. `CompositeVM`;
1. `GroupVM`;
1. `ServicedObservableCollection`; and
1. `KeyedServicedObservableCollection`.

Its snapshot is ordered. Its subscription emits a payload-free structural
pulse for Add, Remove, Replace, Move, or Reset on normal VM collections and for
the corresponding existing local notification on serviced sources. The
aggregate resnapshots committed membership on every pulse; it does not
interpret an event payload. The capability has no mutation, selection,
lifecycle, batching, or ownership surface.

`ObservableDictionary`, paging projections, and filtered projections do not
participate. Their element or visible-membership projection requires a separate
decision.

### 9.2 Selected change streams and envelope

Construction requires `observe_item`, a selector for each member's local
change stream. It MAY select nested state rather than the member's own property
stream. Every flavor also provides an idiomatically named `ForComponents` /
`for_components` / `forComponents` convenience that selects the standard
component property-change stream.

Rust's `for_components` convenience is constrained by this separate additive
trait:

```rust
pub trait ObservablePropertySource: VmNode {
    fn property_changed(&self) -> PropertyChangedStream;
}
```

The general selector overload does not require `ObservablePropertySource`.
This trait does not extend or modify `VmNode`, so existing external `VmNode`
implementations remain source compatible.

The aggregate output is hot. Each envelope has exactly one reason:

| Reason       | Item    | Meaning                                                                |
| ------------ | ------- | ---------------------------------------------------------------------- |
| `Initial`    | absent  | Optional subscriber-local seed after current state is ready            |
| `Membership` | absent  | Ordered membership has committed a structural resynchronization        |
| `Item`       | present | The named current distinct member's selected change stream emitted     |
| `Batch`      | absent  | One or more admitted changes were coalesced by an explicit outer batch |

The envelope reports provenance only. It is not a membership snapshot,
revision counter, or domain value. Consumers needing only invalidation MAY
ignore its fields.

Initial delivery is selected per output subscription, not at aggregate
construction. Registration and the one private `Initial` envelope occur under
the same serialized gate as normal delivery. The seed therefore precedes every
later admitted change for that subscriber. It does not enter the shared hot
stream, replay history, or reach subscribers that did not request it.

### 9.3 Identity multiset and epochs

Membership uses reference identity in C#, Python, TypeScript, and Swift, and
`VmNode::id()` in Rust. Equal-but-distinct reference objects remain distinct.
Rust treats equal IDs as one logical member under its existing VM identity
contract. The aggregate supports identity-bearing reference/VM items; it does
not define value identity for primitive or copy-only serviced items.

Null members are invalid. C# and Python reject them with an idiomatic
argument/value error, strict TypeScript excludes them statically and validates
runtime input, and Swift and Rust make null unrepresentable.

Repeated occurrences of one identity increment a refcount and share exactly
one selected-stream subscription. One selected notification emits one `Item`,
not one per occurrence. Removing one duplicate preserves observation. Removing
the final occurrence detaches it before delivering the corresponding
`Membership` event.

Every admitted identity has a monotonically increasing membership epoch.
Identity-retaining Replace, Reset, Move, and duplicate add preserve that epoch
and subscription. Selected-stream completion or unexpected selected-stream
error terminates the current positive-refcount epoch without changing source
membership or emitting an aggregate event. It does not resubscribe on Move,
Reset with identity retained, or duplicate add. Only final removal followed by
re-add creates a new epoch and selected subscription.

Queued item work carries its epoch. The serialized drain discards it when the
identity reached zero refcount or that epoch's selected stream terminated. A
stale callback can therefore never become an `Item` event for a later re-add.

### 9.4 Setup and structural reconciliation

Construction subscribes to structural changes before taking its first
snapshot. If a structural callback occurs during setup, the
snapshot is stale and reconciliation repeats until it commits a snapshot with
no intervening structural callback. This construction-time reconciliation
commits only the latest membership. It queues no `Membership` event for replay;
the optional subscriber-local `Initial` envelope represents readiness. A
structural pulse admitted after construction queues exactly one `Membership`
after its successful resynchronization.

For every structural pulse, the aggregate snapshots and stages all newly
required selected subscriptions before changing its admitted table. Retained
identities keep their epoch and subscription. Only after complete staging
succeeds does it commit the new identity multiset, detach zero-refcount entries,
and settle the reconciliation. That commit queues `Membership` only when the
structural pulse was admitted after construction; setup-race reconciliation
remains silent.

The serialized gate guards only the aggregate's own state (ADR-0214). The
aggregate holds no gate or other state lock while it calls the source's
structural subscribe or snapshot, the selector, a selected stream's subscribe,
or the disposal of a structural or selected subscription. It reads the
structural version before each snapshot and checks it again under the gate
before it commits, so a structural callback that arrives during these calls
makes the reconciliation repeat. A source MAY therefore raise its structural
callback while it holds its own lock, and take that lock in its snapshot and
unsubscribe. Only the draining thread reconciles, so reconciliations never
overlap.

Selected streams MAY emit synchronously while their subscriptions are staged.
During initial construction, those values are pre-existing state and are
discarded; the optional `Initial` seed represents readiness. During a later
structural resynchronization, staged values are buffered and queued behind that
resynchronization's `Membership` envelope after commit.

### 9.5 Ordering, reentrancy, and failure

All aggregate envelopes use one serialized FIFO drain. State and subscription
changes settle before an envelope is queued. Reentrant structural or item
activity appends behind the envelope currently being delivered rather than
recursively mutating the membership table.

The selector is a total, nonthrowing precondition. C#, Python, and TypeScript
nevertheless handle a selector or selected-subscription failure
transactionally. Null, selector, or selected-subscription failure is terminal:
before throwing or delivering the output error, the aggregate detaches its
structural subscription and every staged and admitted item subscription. It
admits no partial membership and becomes inert. A construction failure throws
synchronously before an aggregate is returned. Later failure terminates the
existing output with the same error; mutator propagation follows the host
reactive convention, so portable callers rely on the terminal output error.

Selected streams are non-failing in Swift and Rust. In Rx flavors, unexpected
selected-stream error has the same item-epoch-only effect as completion: no
aggregate event, no failure of the aggregate, and no effect on other members.

Subscriber failures follow the established host reactive primitive. They MUST
NOT corrupt membership bookkeeping or detach unrelated item subscriptions
beyond host-library behavior; message-hub subscriber isolation is not promised
for this local stream. Chapter 03 §3.6 does not apply to it (ADR-0191).

**Subscriber order (spec v3.30, ADR-0192).** The subscribers of one envelope
receive it in subscription order: the order of their subscribe calls on the
aggregate. The rule applies to item, structural, final `Batch` and completion
delivery. A subscriber that cancels and subscribes again is a new
subscription, last in the order. Each envelope reaches all of its recipients
before the next envelope starts. The rule does not order the subscribers of the
hub or of any other stream.

### 9.6 Explicit batching and hub composition

The aggregate owns a synchronous, nested, ref-counted batch/defer scope.
Outside a batch, every admitted structural or item change emits immediately.
Inside any batch depth, changes only mark the aggregate dirty. The outermost
exit emits exactly one `Batch` if dirty. An empty batch emits nothing.

Batch delivery preserves the hot/no-history rule. At each coalesced change,
the aggregate unions the output subscriptions that are active at that change's
admission. Outermost exit offers the final `Batch` only to that union, after
discarding subscriptions cancelled before delivery. A subscriber joining after
all dirtying changes receives no historical `Batch`; if another change is
admitted after it joins but before exit, it becomes eligible for that final
envelope. The final `Batch` reaches that union in subscription order (§9.5),
not in the order in which subscribers joined the union.

If a body admits a change and then fails, outermost cleanup emits the one
`Batch` and rethrows the original failure. Cleanup MUST NOT replace the body
failure. A native collection batch that publishes one Reset naturally causes
one `Membership` event.

If delivery of the final `Batch` synchronously throws from a subscriber while
the body failure is already active, cleanup MUST suppress that delivery
exception and rethrow the original body failure. If the body succeeded, a
synchronous subscriber failure follows the host reactive convention. This is
only an exception-precedence rule for batch cleanup; it does not promise general
subscriber isolation.

Hub batching has no portable end-boundary or idle callback and is not detected
automatically. A consumer that requires one pulse nests scopes explicitly:

```text
aggregate.withBatch(() => hub.batch(() => mutate()))
```

Hub batching retains its own lossless message ordering; the aggregate batch
controls only aggregate output.

### 9.7 Completion, disposal, and ownership

The aggregate owns only its structural and selected-item subscriptions.
Explicit disposal is idempotent, detaches all of them, completes aggregate
output where the host convention supports completion, and makes later source
activity inert. Completion reaches the subscribers in subscription order
(§9.5). It never constructs, destructs, disposes, reparents, removes,
or otherwise manages a source item.

A reconciliation that runs at the same time as disposal can hold a selected
subscription that it staged but did not commit (§9.4, ADR-0214). That
subscription can stay live after explicit disposal returns. The reconciliation
releases it when it sees the disposal, and the aggregate ignores its values.

The supported source families expose no common source-completion signal.
Source lifetime therefore does not replace explicit aggregate disposal.

## 10. Change set

Per ADR-0309, `ChangeSet<TKey>` collects keyed change marks between two takes, so
that a host does one expensive action, such as one redraw, for many changes. It
is a standalone helper. It publishes nothing on a message hub, observes no
source, and keeps no values or history. A hub transaction stays lossless
(chapter 03 §3.3).

### 10.1 Marks and coalescing

`MarkAdded(key)`, `MarkChanged(key)` and `MarkRemoved(key)` record that `key`
was added, changed or removed since the last take. Keys use the flavor's
dictionary-key equality. Each key holds at most one pending kind. A mark
combines with its key's pending kind by this table; "none" means no pending
change:

| Pending | `MarkAdded` | `MarkChanged` | `MarkRemoved` |
| ------- | ----------- | ------------- | ------------- |
| none    | added       | changed       | removed       |
| added   | added       | added         | none          |
| changed | changed     | changed       | removed       |
| removed | changed     | removed       | removed       |

A key that goes from none to a kind enters at the end of the set's order. A key
that changes kind keeps its position. A key that goes to none leaves the set.
`Count` is the number of keys with a pending kind; `IsEmpty` is `Count == 0`.

### 10.2 Take

`Take()` returns the pending changes as three lists, `Added`, `Changed` and
`Removed`, each in the set's order, and leaves the set empty. A mark made after
`Take` returns, also from a `Pending` subscriber or while the host applies the
result, belongs to the next take. A take of an empty set returns three empty
lists.

### 10.3 Pending signal

`Pending` is a hot stream without replay. It emits once each time a mark makes
an empty set non-empty, and at no other time; `Take` emits nothing. A host
subscribes to schedule one flush. A later mark can empty the set again
(`MarkAdded`, then `MarkRemoved`), so a flush can take three empty lists.
A subscriber that fails does not stop the delivery to the other subscribers and
stays attached; the call that caused the emission is a call-fed delivery (chapter
03 §3.6, ADR-0398).

### 10.4 Threading and disposal

In C#, Python, Swift and Rust, every member is safe from any thread and runs
under one internal lock. `Pending` emits on the marking thread after the lock is
released. TypeScript is single-threaded. `Dispose` clears the pending changes
and completes `Pending`. After disposal, a mark does nothing, `Take` returns
three empty lists, and `Dispose` does nothing.

### 10.5 Relation to other helpers

- The host chooses the flush. A game calls `Take` once per tick or frame. A user
  interface schedules one flush per `Pending` emission with `DelayedTask` on
  its scheduler (chapter 11 §6.3).
- A producer marks explicitly. A hub subscriber that marks each message's sender
  is a recipe, not a hub change.
- `MarkAdded` and `MarkRemoved` carry membership. The set observes no
  membership source and is independent of `AggregateChangeStream` (§9).

## 11. Selection set

Per ADR-0324, `SelectionSet<TKey>` holds a set of selected keys beside any
`Current` item. It is a standalone helper: it has no source, publishes nothing
on a message hub, and never changes `Current` or `IsCurrent` (chapter 01 §1.2).
It names keys, not view-models, so a recycled or disposed view-model carries no
stale selection.

### 11.1 Members

`Items` is the selected keys in selection order: a newly selected key goes to
the end. `Count` is their number and `Contains(key)` tests one. `Add(key)` and
`Remove(key)` return true when the set changed; `Toggle(key)` returns the key's
new state. `AddRange(keys)` selects each key. `Replace(keys)` makes `keys` the
whole selection in their order, a repeated key counting once. `Retain(keep)`
keeps the keys for which `keep` returns true. `Clear()` deselects every key.
Keys use the flavor's dictionary-key equality.

### 11.2 Change notification

`Changed` is a hot stream without replay. Each operation that changes the keys
or their order emits the new `Items` once; an operation that changes nothing
emits nothing. Every subscriber receives the changes in the order they
happened, and the last value it receives is the final `Items`. A subscriber may
change the set while it receives a value; the helper finishes delivering that
value to every subscriber before it delivers the new one.
A subscriber that fails does not stop the delivery to the other subscribers and
stays attached; the call that caused the emission is a call-fed delivery (chapter
03 §3.6, ADR-0398).

### 11.3 Membership

The host maps a view-model to its key. When items leave its source, or a rule
makes them unselectable, the host calls `Retain` with its own rule. A filter
that hides an item does not deselect it: a command that acts on visible items
intersects `Items` with the visible keys. The set has no anchor, range or
capacity: a range is keys the host passes to `AddRange` or `Replace`, and a
capacity is a `Count` check in the command gate. Trees keep `TreeSelection`
(chapter 18 §10).

### 11.4 Threading and disposal

The Rust helper is `Send + Sync`. In the other flavors the helper is used from
one thread. `Dispose()` empties the set without emitting and completes
`Changed`. After disposal, operations do nothing, `Add`, `Remove` and `Toggle`
return false, and a second `Dispose()` does nothing.
