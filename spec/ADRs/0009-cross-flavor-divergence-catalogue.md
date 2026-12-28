# ADR 0009 — Cross-flavor divergence catalogue

**Status:** Accepted (2026-05-23; clarified by ADR-0120, ADR-0121, ADR-0231, ADR-0312, ADR-0314, ADR-0316, ADR-0318, ADR-0500; §2.27 amended by ADR-0348)
**Spec version:** introduced in 1.1.0

## 1. Context

ADR-0006 establishes that each language flavor gets an idiomatic public surface:
PascalCase in C#, snake_case in Python, camelCase in TypeScript. In practice
"idiomatic" pulls in more than just casing — exception-vs-error suffixes,
generic-overloading vs name-suffixing, module-level functions vs namespace
classes, BCL event types vs first-class event records. As the implementations
matured, a handful of deliberate divergences accumulated that a cross-flavor
parity audit reasonably flags as drift.

This ADR catalogues those divergences so future audits can distinguish
"deliberate per the spec's idiomatic-flavor stance" from "accidental gap."
Where a divergence is a known asymmetry that will be revisited, it is listed
with a target version.

## 2. Decision

The following asymmetries are **accepted** as direct consequences of
ADR-0006 and require no further action:

| Concept                                                        | C#                                                                                                    | Python                                                                                         | TypeScript                                                                                                 | Swift                                                                                                  | Rust                                                                             | Reason                                                                                                                                                                                                                                                                                                                  |
| -------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Exception suffix                                               | `…Exception`                                                                                          | `…Error`                                                                                       | `…Error`                                                                                                   | `…Error` types that conform to `Error` (e.g. `ChildTransitionError`)                                   | one `VmxError` enum; each failure is a variant (e.g. `VmxError::Disposed`)       | `Exception` is the .NET base type; `Error` is Python/JS idiom.                                                                                                                                                                                                                                                          |
| Modeled-variant naming                                         | `ComponentVM<M>` (generic overload)                                                                   | `ComponentVMOf[M]`                                                                             | `ComponentVMOf<M>`                                                                                         | `ComponentVMOf<Model>`                                                                                 | `ComponentVm<M>` (one type; `M = ()` is unmodeled)                               | C# generics overload by arity; Python/TS lack overloading.                                                                                                                                                                                                                                                              |
| Protocol prefix                                                | `IComponentVM` interface                                                                              | `ComponentVMProto` Protocol                                                                    | `IComponentVM` interface                                                                                   | no prefix (`ParentVM` protocol, `ComponentVMBase` base class)                                          | no prefix (`VmNode`, `TreeNode` traits)                                          | Python `typing.Protocol` classes conventionally use `…Proto`.                                                                                                                                                                                                                                                           |
| `walk`/`find`                                                  | `VMx.Tree.Tree.Walk` (static class)                                                                   | `vmx.tree.walk` (module function)                                                              | `walk` (top-level)                                                                                         | `walk(_:)` / `find(_:where:)` (top-level)                                                              | `vmx::walk` / `vmx::find` (crate root)                                           | C# lacks free functions; static class is the .NET equivalent.                                                                                                                                                                                                                                                           |
| Lifecycle helper name                                          | `LifecycleTransitionValidator.Require`                                                                | `vmx.lifecycle.require`                                                                        | `requireTransition`                                                                                        | not public                                                                                             | not public                                                                       | `require` is a reserved global in CommonJS contexts in TS. Swift keeps its table internal and Rust exports only `lifecycle_transition_fixture()`; both enforce the same table, which `LIFE-011` checks (ADR-0314).                                                                                                      |
| `CollectionChanged` event shape                                | `event NotifyCollectionChangedEventHandler`                                                           | `Observable[CollectionChangedEvent]`                                                           | `Observable<CollectionChangedEvent>`                                                                       | `collectionChanged: AnyPublisher<CollectionChangedEvent, Never>`                                       | `collection_changed()` returns a `MessageStream` (§2.15); list streams per §2.32 | C# binds to WPF/MAUI/Avalonia which expect the BCL contract.                                                                                                                                                                                                                                                            |
| `CollectionChangedEvent` record                                | BCL `NotifyCollectionChangedEventArgs`                                                                | `vmx.collections.CollectionChangedEvent`                                                       | `CollectionChangedEvent`                                                                                   | `CollectionChangedEvent`                                                                               | `CollectionChangedMessage` with no item payload (§2.15); list events per §2.32   | Same reason as above; C# defers to the BCL payload.                                                                                                                                                                                                                                                                     |
| `MessageHub` parameterisation                                  | `IMessageHub.Send<TMessage>` (per-call generic)                                                       | `MessageHub[Message]` (class-generic; bare `MessageHub` means this, ADR-0231)                  | `send(message: IMessage)` (no generic)                                                                     | `send(_ message: any Message)` (no generic)                                                            | `send(&self, message: Message)` (`Message` enum)                                 | Each shape is the most idiomatic for its language's type system. Rust takes the concrete `MessageHub` struct and has no hub trait (ADR-0318); a test records with `MessageHub::record`, and a consumer observes or forwards with `subscribe`.                                                                           |
| Container batch API (`CompositeVM` / `GroupVM`)                | `BatchUpdate(): IDisposable`                                                                          | `batch_update()` context-manager (`BatchUpdateHandle`)                                         | `batchUpdate(): BatchUpdateHandle`                                                                         | `batchUpdate() -> BatchUpdateHandle`                                                                   | `batch_update(callback)`                                                         | C#, Python, and TypeScript return idempotent handles; Swift returns an explicit-dispose handle per ADR-0060; Rust uses `batch_update(callback)` so scope ownership remains expressible without a borrowed handle. All forms preserve the same nesting, suppression, and normal outermost-reset behavior.                |
| `ObservableList` batch API                                     | `BatchUpdate(): IDisposable`                                                                          | `batch_update()` context-manager                                                               | `withBatch(callback: () => void): void`                                                                    | `withBatch(_:)`                                                                                        | `batch_update(callback)`                                                         | TypeScript and Swift use `withBatch(callback)`; Rust uses `batch_update(callback)`. These callback scopes are idiomatic forms of the same nested suppression and outermost-reset contract.                                                                                                                              |
| Async lifecycle methods                                        | `ConstructAsync()` etc. ship on `IComponentVM`                                                        | Not provided                                                                                   | Not provided                                                                                               | Not provided                                                                                           | Not provided                                                                     | See ADR-0008 — TAP is .NET-specific affordance.                                                                                                                                                                                                                                                                         |
| `ViewModelType` casing                                         | `ViewModelType.Component`                                                                             | `ViewModelType.COMPONENT`                                                                      | `ViewModelType.Component`                                                                                  | `ViewModelType.component`                                                                              | `ViewModelType::Component`                                                       | Python convention is ALL_CAPS for enum members.                                                                                                                                                                                                                                                                         |
| `CompositeVM` index-set syntax                                 | `vm[i] = x` (indexer)                                                                                 | `vm[i] = x` (`__setitem__`)                                                                    | `setAt(i, x)` (named method)                                                                               | `replace(at:with:)` (named method)                                                                     | `replace(index, item)` (named method)                                            | JS lacks operator overloading; named method is the only option.                                                                                                                                                                                                                                                         |
| DI integration                                                 | `VMx.Extensions.DependencyInjection` companion                                                        | None (manual constructor injection)                                                            | None (manual constructor injection)                                                                        | None (manual constructor injection)                                                                    | None (manual constructor injection)                                              | DI ecosystems differ; spec stays unopinionated.                                                                                                                                                                                                                                                                         |
| `DerivedProperty` distinct-emit                                | `EqualityComparer<T>.Default.Equals` (structural for value types via `Equals`)                        | `==` (structural for built-ins)                                                                | `Object.is` (referential, RxJS `distinctUntilChanged` default)                                             | `==` (`TValue: Equatable`)                                                                             | `PartialEq`                                                                      | Each flavor's idiomatic equality operator; consumers needing custom semantics wrap the source or transform.                                                                                                                                                                                                             |
| `ILocalizer.Localize` shape                                    | Two overloads: `Localize(string)` and `Localize(string, IEnumerable<object?>)`                        | Single method with optional `args` kwarg                                                       | Single method with optional `args?` parameter                                                              | `localize(_:_:)`; a protocol extension supplies `localize(_:)`                                         | `localize(key)`, and `localize_with_args(key, args)` with a default              | C# method overloading is idiomatic; Python and TypeScript lack it, so they collapse the pair into one signature with an optional second parameter. Rust has no overloading, so the args form has its own name (ADR-0206).                                                                                               |
| `ObservableDictionary` hub message element type                | `KeyValuePair<(TKey1, TKey2), TValue>` — standard BCL pair of compound key + value                    | `(key1, key2, value)` 3-tuple                                                                  | `{ key1, key2, value }` object (`DictionaryEntry<TKey1, TKey2, TValue>`)                                   | `DictionaryEntry<TKey1, TKey2, TValue>` (`key1`, `key2`, `value`)                                      | no entry payload; read `entries()` (§2.15, §2.32)                                | All three shapes preserve both keys and the value (spec §4.7); the concrete form is the most idiomatic representation of a key-value pair for each language. Per ADR-0006.                                                                                                                                              |
| LINQ utility helpers (`CartesianProduct`, `Sample`, `Product`) | Removed by ADR-0052 in v3.0.0 (was the `LinqHelpers` static class in `VMx.Extensions`)                | Not provided (use `itertools.product`, slice-with-step, `math.prod`)                           | Not provided (consumer uses `flatMap`/`filter`+modulo/`reduce`)                                            | Not provided                                                                                           | Not provided                                                                     | Python and TypeScript cover these natively; adding wrappers would duplicate built-ins. Per ADR-0033. ADR-0052 later removed the C# helpers, so no flavor ships them now.                                                                                                                                                |
| Collection `insert` out-of-range handling                      | `ArgumentOutOfRangeException` (BCL `List<T>.Insert`)                                                  | Clamps + normalizes negatives per stdlib `list.insert`, payload carries the effective index    | `RangeError` (matching `removeAt`/`replace`)                                                               | `ObservableList.insert(_:at:)` traps (host `Array` idiom, §2.34)                                       | `Err(VmxError::InvalidArgument)` when `index > len`                              | C# and Python mirror their native list's insert contract; TS deliberately rejects out-of-range (native `splice` clamps, but `removeAt`/`replace` already throw `RangeError`, so `insert` matches its siblings). spec/21 §3.2 only mandates the emitted payload carry the actual insertion index, which all three honor. |
| `FormVM` nested `TryApproveAsync` result                       | `Task<bool>` completes after the call's own persister and commit, which wait for the outermost update | `await` returns after the call's own persister and commit, which wait for the outermost update | `Promise<boolean>` resolves after the call's own persister and commit, which wait for the outermost update | no nested call: a synchronous callback cannot `await` it, and a task that it starts is a separate call | `Ok(false)` at once; the call is queued for the outermost update                 | Rust has no awaitable, so its nested `try_approve` cannot wait, as `approve` cannot (ADR-0334).                                                                                                                                                                                                                         |

### 2.1 `IMessage` sender field name (post-v3.0.0, ADR-0054)

- **Spec / canonical**: every message carries one sender identity and one
  diagnostic name. Object-sender flavors expose `Sender`/`sender` canonically
  on typed messages; untyped-base compatibility differs as recorded below
  (spec/03-messages.md §1, ADR-0121).
- **C#**: `IMessage.SenderObject` (untyped base) + `IMessage<TSender>.Sender`
  (typed). `SenderObject` is a **deprecated** alias returning the same instance
  as `Sender`; removal deferred to the next C# major.
- **Python**: `Message.sender_object` (untyped base) + `TypedMessage.sender`
  (typed). `sender_object` is a **deprecated** alias of `sender`; removal
  deferred to the next Python major.
- **Swift**: `Message.senderObject` (untyped base) + `PropertyChangedMessage.sender`
  (typed alias). `senderObject` is **deprecated**; removal deferred to the next
  Swift major.
- **TypeScript**: `IMessage.sender` only (typed `unknown`, narrowed to `TSender`
  by `ITypedMessage<TSender>`). The former untyped `senderObject` field was
  **removed in v3.0.0** (ADR-0054, VMX-016) — TypeScript is the first flavor to
  reach the single-`sender` end state.
- **Rust**: enum-based messages expose `sender_id: usize` plus `sender_name`
  rather than retaining a
  sender object. Identity filters compare that stable ID; messages do not own or
  borrow VM instances and remain independent of VM lifetimes (ADR-0120).
- **Rationale**: the language-neutral invariant is one canonical sender
  identity. Typed messages in the four object-sender flavors expose that
  identity through `Sender`/`sender`; Rust uses `sender_id` as an intentional
  ownership-safe idiom. TypeScript collapsed its untyped base to the sole
  `sender` field on the v3 major; C#, Python, and Swift retain their established
  untyped base aliases for source compatibility. See ADR-0054, ADR-0120, and
  ADR-0121.

### 2.2 `TreeStructureChangedMessage` field name

- **Spec**: §18 defines the field as `Source`.
- **C#**: implements `Source` (faithful to spec text).
- **Python / TypeScript**: use `sender` / `senderName` to match the in-flavor
  convention shared by all other message types (`FormRevertedMessage.sender`,
  `CollectionChangedMessage.sender`, etc.). Subscribers using the
  `sender_name` / `senderName` derived property work uniformly across all
  message types in those flavors.
- **Rationale**: per-flavor internal consistency outweighs spec-name fidelity
  in flavors where every other message uses `sender`.

### 2.3 `NotificationVM` / `ConfirmationVM` time properties (TypeScript, Swift and Rust)

- **Spec / C# / Python**: `Lifespan`, `RemainingTime` typed as
  `TimeSpan` / `timedelta`.
- **TypeScript**: `lifespanMs`, `remainingMs` typed as `number` (milliseconds).
- **Swift**: `lifespan` and `remaining` typed as `TimeInterval` (seconds).
- **Rust**: `lifespan_ms() -> u64` and `remaining_time_ms() -> u64` (milliseconds).
- **Rationale**: JavaScript has no native duration type; numbers-as-milliseconds
  is the standard convention (used by `setTimeout`, `Date.now()`, etc.).
  The `Ms` suffix makes the unit explicit.

### 2.4 `HierarchicalVM` parent property name (C#)

- **Spec / Python / TypeScript / Swift**: `Parent` / `parent`; Rust `parent()`.
  The hub `PropertyChangedMessage` name is `"parent"`.
- **C#**: `HierarchicalParent`, and the hub `PropertyChangedMessage` name is
  `"HierarchicalParent"`, the member name (chapter 03 §2.1).
- **Rationale**: `ComponentVMBase` in C# already exposes a `Parent` property
  (the composite-parent context). Renaming to `HierarchicalParent` avoids
  shadowing/hiding warnings (`CS0108`) and makes the tree-parent semantics
  explicit at the call site.

### 2.5 `HierarchicalVM` recursive-generic constraint (Python and Rust)

- **C#**: `where TVM : HierarchicalVM<TModel, TVM>` — true F-bounded
  generic constraint enforced by the compiler.
- **TypeScript**: `TVM extends HierarchicalVM<TModel, TVM>` — equivalent
  F-bounded constraint enforced by the type checker.
- **Python**: `TVM = TypeVar("TVM", bound="HierarchicalVM[Any, Any]")` —
  weaker bound; `TypeVar` cannot express the self-referential parameter
  binding back to the enclosing class's own type parameters.
- **Rationale**: Python's `typing.TypeVar` `bound=` argument is a single
  type expression evaluated in the enclosing scope; it has no syntax for
  a self-referential, parameter-bound recursion the way the nominal type
  systems do. The runtime/subclass contract is still enforced by
  convention and by `mypy --strict` against concrete subclasses.
- **Rust**: `HierarchicalVm<M, N = ()>` — Rust has no subclassing, so a
  node-data type `N` takes the place of `TVM` (ADR-0202). The node type is
  `HierarchicalVm<M, N>`, and `parent()`, `children()` and `path()` return
  it. `node_data()` returns the consumer's per-node state, and an extension
  trait adds node methods.

### 2.6 Python interface-prefix convention (v2.0 vs v2.1 split)

- **C# / TypeScript**: all interfaces / Protocols use the canonical `I`-prefix
  (`ISelectable`, `IExpandable`, `IFilterable`, `IPageable`, `IDialogService`,
  `INotificationHub`, `ILocalizer`, …).
- **Python**: split convention. All 20 v2.0 capability ABCs (per ADR-0010)
  and the v2.0 shared services retain the I-prefix for stability:
  `IConstructable`, `IDestructable`, `IReconstructable` (lifecycle);
  `ISelectable`, `IDeselectable`, `ISelectionTogglable` (selection);
  `IExpandable`, `ICollapsible`, `IExpansionTogglable` (expansion);
  `IClosable`, `IApprovable`, `ICancelable` (dialog/form);
  `INewCreatable`, `IDeletable`, `IUpdatable`, `ISavable` (CRUD);
  `ICurrentDeletable`, `ICurrentUpdatable` (container-current CRUD);
  `IManagable` (generic management); `ISearchable` (search); plus shared
  services `INotificationHub` and `ILocalizer`. The v2.1 additions ship
  bare, following modern Python ABC/Protocol idiom: `Filterable`,
  `Pageable` (per ADR-0022 / ADR-0023; CAP-021 / CAP-022) and
  `DialogService` (per ADR-0029).
- **Rationale**: the v2.0 names were established when the Python flavor
  first ported the C# I-prefix convention literally; renaming them on the
  v2.1 minor bump would have been breaking. The v2.1 additions adopt the
  bare-name idiom (matching PEP 8's typical ABC style) and the split is
  preserved going forward — new v2.x Python capabilities ship bare, older
  v2.0 capabilities keep their published I-prefix names.

### 2.7 Collection size property name

- **C#**: `Count` (matches `ICollection<T>`).
- **Python**: `count` / `len()` via `__len__` (idiomatic).
- **TypeScript**: `length` for list-like types (`ObservableList`, matching
  `Array.prototype.length`), `size` for map-like types
  (`ObservableDictionary`, matching `Map.prototype.size`).
- **Swift**: `count` on `ObservableList` and the serviced collections; `size` on
  `ObservableDictionary`.
- **Rust**: `len()` on lists, collections and containers; `count()` on
  `ObservableMultiDictionary`.
- **Rationale**: pure idiomatic adaptation; no semantic difference across
  flavors.

### 2.8 `ObservableList` mutation method name

- **Spec / C#**: `Add(item)` / `Add(item)`.
- **Python**: `add(item)` (spec-aligned) and `append(item)` (alias for
  `list`-protocol compatibility — both are public).
- **TypeScript**: `push(item)` (matching `Array.prototype.push`).
- **Rationale**: Pure idiomatic adaptation. Python exposes `append` so the
  type composes with code that targets the standard `list` API; JS code
  reads `list.push(x)` naturally.

### 2.9 `NotificationVM` helper visibility

- **C# / Python**: `NotifyExternalResolve()` / `notify_external_resolve()` are
  public methods.
- **TypeScript**: `#notifyExternalResolve()` is a private ES class field.
- **Rationale**: The method handles a hub-side Resolve event propagating into VM
  state (NOTIF-015). C# and Python expose it so that hosts and test harnesses
  can drive external resolution directly; TypeScript keeps it private and routes
  all external resolution exclusively through the hub subscription. Both shapes
  satisfy NOTIF-015; the spec (chapter 16 + ADR-0031) does not mandate a
  particular visibility.
- **Dismiss and resolve-with-reaction helpers** (ADR-0316): C# and TypeScript
  `Dismiss`/`ResolveWith` and `dismiss`/`resolveWith` are `protected`; Python
  `_dismiss`/`_resolve_with` are private; Swift `dismiss()`/`resolveWith(_:)`
  are `public`; Rust `dismiss()` on both VMs, and `approve()` and `reject()` on
  `ConfirmationVm`, are `pub`.
- **A VM built after its notification was resolved** (ADR-0316): Rust reads the
  hub's resolution record and reports `is_resolved() == true`; C#, Python,
  TypeScript and Swift report `IsResolved == false`, and a `NotificationVM` then
  resolves at expiry. Spec 16 §6 leaves this case unspecified.

### 2.10 `ObservableList.pop()` (TypeScript only)

- **TypeScript**: adds `pop(): T | undefined` (mirrors `Array.prototype.pop`),
  emitting an `ItemRemoved` event.
- **C# / Python**: no equivalent; consumers use `RemoveAt(Count - 1)` /
  `list.remove_at(-1)` instead.
- **Swift**: ships `removeLast() -> T?` with the same pop semantics (`nil` on an
  empty list, emits `ItemRemoved`) under the Swift-idiomatic name.
- **Rationale**: JavaScript code reads `list.pop()` idiomatically. The additive
  method is fully consistent with the spec's `ItemRemoved` event semantics and
  does not alter observable behavior for callers that do not use it. Not
  normative per spec §21 §3.2 (mutation table does not enumerate `pop`).

### 2.11 `ServicedObservableCollection.splice()` (TypeScript only)

- **TypeScript**: adds `splice(start, deleteCount?, ...items)`, mirroring
  `Array.prototype.splice`.
- **C# / Python / Swift / Rust**: no equivalent; consumers use their indexed
  remove, insert, and replacement operations.
- **Rationale**: JS idiomatic helpers. Event emission follows spec semantics:
  single-item operations emit `Added`/`Removed`/`Replaced`; multi-item splice
  emits `Reset`. Not normative; the spec does not enumerate these methods.

### 2.12 `ServicedObservableCollection.setAt()` replacement alias (TypeScript and Swift)

- **TypeScript**: `setAt(index, item)` mirrors bracket assignment.
- **Swift**: `setAt(_:_:)` is the established nonthrowing indexed
  replacement name.
- **C# / Python / Rust**: no `setAt` alias; consumers use the indexer or their
  canonical named replacement operation.
- **Rationale**: Both aliases remain source-compatible when the canonical
  `replace` / `replace(at:with:)` surface is added. Each emits the same one-item
  Replace notification as the canonical operation.

### 2.13 `ServicedObservableCollection.remove` return/error shape (Python)

- **C#**: inherits `ObservableCollection<T>.Remove(item) -> bool` (`false` when
  absent).
- **TypeScript / Rust**: `remove(item) -> boolean` / `bool` (`false` when
  absent).
- **Swift**: `remove(_ item:) -> Bool` on an `Equatable` extension (`false` when
  absent).
- **Python**: `remove(value) -> None`, and **raises `ValueError` when the item is
  absent** — the `collections.abc.MutableSequence.remove` contract (enforced by
  `mypy --strict`) that the Python collections subclass.
- **Rationale**: Python follows its standard-library `MutableSequence` idiom,
  consistent with its own list-like contract. The other flavors use their
  established boolean collection-removal idiom. Both remove only the first equal
  occurrence; only the missing-value return/error shape diverges.

### 2.14 `ServicedObservableCollection` indexed bounds and returns

- **C# / TypeScript**: named indexed removal and replacement accept only
  positions in `[0, Count)` and reject negative or too-large indices with a
  catchable bounds error before mutation. Both preserve established void
  returns.
- **Rust**: the index type is `usize`, so negative values are unrepresentable.
  Values at or above `Count` produce a catchable bounds error before mutation;
  newly named operations return the removed or replaced item.
- **Python**: `remove_at` and `replace` preserve normal list negative-index
  resolution, report the resolved nonnegative position in the emitted message,
  and return the removed or old item. Excessively negative and positive indices
  raise `IndexError` before mutation.
- **Swift**: the nonthrowing `removeAt` and `replace(at:with:)` mutators preserve
  the array-precondition bounds behavior established by `setAt`; their return is
  `Void`. Serviced `move(from:to:)` is deliberately different: it uses the common
  strict nonnegative domain and catchable `VMCollectionIndexError` from ADR-0085.
- **Rationale**: Python and Swift retain their host collection idioms for
  single-index operations. Move keeps one portable cross-flavor bounds contract.

### 2.15 Rust `CollectionChangedMessage` position and payload shape

- **C# / Python / TypeScript / Swift**: serviced collection messages are typed by
  item, carry old/new item payloads where the action has them, retain the legacy
  integer `index`, and use integer `oldIndex` / `newIndex` members with `-1` for
  an absent position.
- **Rust**: the existing hub-oriented `CollectionChangedMessage` is non-generic.
  It carries `action`, `old_index: Option<usize>`, and
  `new_index: Option<usize>` plus sender/property identity. It has no legacy
  `index` and no typed old/new item payloads; `None` represents an absent
  position.
- **Rationale**: Rust preserves the message vocabulary established for its
  hub-backed VM collection stream by ADR-0085. The action and optional positions
  fully describe structural mutation without making the shared `Message` enum
  generic over every possible collection item type.

### 2.16 `DiscriminatorVM` key equality (TypeScript referential vs structural)

- **C# / Python / Swift**: same-key detection uses **structural** equality
  (`EqualityComparer<TKey>.Default` / `==` / `Equatable`), so `setActiveKey` with a
  structurally-equal but distinct value-object instance is a no-op (DISC-003).
- **TypeScript**: uses `Object.is(a, b) || a === b` (**referential** for objects), so
  a structurally-equal but distinct object key reassigns and emits a spurious
  `activeChanged`.
- **Rationale**: the same idiomatic equality-operator split already catalogued for
  `DerivedProperty` distinct-emit — JavaScript has no built-in structural equality
  for objects. String/enum/number keys (the common case and the conformance
  fixtures) converge in every flavor. Non-normative (ADR-0006).

### 2.17 `ObservableDictionary` remove/delete naming

- **C#**: `Remove(key1, key2) -> bool`
- **Python**: `remove(key1, key2) -> bool`
- **TypeScript**: `delete(key1, key2): boolean` (matches `Map.prototype.delete`)
- **Swift**: `delete(_:_:) -> Bool`.
- **Rust**: `ObservableMultiDictionary::remove(&key1, &key2) -> Option<V>`.
- **Rationale**: TS uses the `Map`-idiomatic name; C# and Python follow the BCL/collection
  `Remove` convention.

### 2.18 `ObservableDictionary` contains-key naming

- **C#**: `ContainsKey(key1, key2) -> bool`
- **Python**: `contains_key(key1, key2) -> bool`
- **TypeScript**: `has(key1, key2): boolean` (matches `Map.prototype.has`)
- **Swift**: `has(_:_:) -> Bool`.
- **Rust**: `contains_key(&key1, &key2) -> bool`.
- **Rationale**: TS uses the `Map`-idiomatic name.

### 2.19 `ObservableDictionary` upsert path

- **C#**: indexer `this[key1, key2] = value`
- **Python**: `__setitem__` via `dict[key1, key2] = value`
- **TypeScript**: `set(key1, key2, value): void` (matches `Map.prototype.set`)
- **Swift**: `set(_:_:_:)`.
- **Rust**: `insert(key1, key2, value)` (§2.32).
- `add(key1, key2, value)` (strict insert, fails on a duplicate) has the same name in
  every flavor.
- **Rationale**: JS lacks operator overloading; `set` is the idiomatic `Map` name.

### 2.20 `ObservableDictionary` get / read semantics

- **C#**: indexer `this[key1, key2]` throws `KeyNotFoundException` on miss;
  `TryGetValue` is the safe-read path.
- **Python**: `get(key1, key2)` throws `KeyError` on miss; `__getitem__` also throws.
- **TypeScript**: `get(key1, key2): TValue | undefined` returns `undefined` on miss
  (does NOT throw); a `tryGetValue` helper with a `found` discriminator is provided for
  typed safe-read.
- **Swift**: `get(_:_:) -> TValue?`, `nil` on a miss.
- **Rust**: `get(&key1, &key2) -> Option<V>`, `None` on a miss (§2.32).
- **Rationale**: TS follows the `Map.prototype.get` no-throw convention. C# and Python
  match the dictionary-throws idiom of their standard libraries.

### 2.21 `ObservableDictionary` key-axis view mutability (resolved by ADR-0193)

No divergence remains. Before ADR-0193, C#, TypeScript and Swift returned the
mutable backing `ObservableList<TKey>` from `Keys1`/`Keys2`, and Python
returned a `ReadOnlyObservableList` facade (VMX-014). A caller edit in the
mutable flavors desynced the view from the entries. Now C#, Python, TypeScript
and Swift all return a `ReadOnlyObservableList<TKey>` facade with no mutator
and no batch member (spec/21 §4.2). Rust `keys1()`/`keys2()` on
`ObservableMultiDictionary` return the same `ReadOnlyObservableList` facade over
the live key axis (ADR-0208, §2.32).

One 3.x exception to the major-version deferral: the C#, TypeScript and Swift
change breaks source in a minor version. Only code that edits a view, or that
names the view's type as `ObservableList`, fails to compile. An edit corrupted
the dictionary, so no correct program depended on it, and read and subscribe
code compiles unchanged. Each CHANGELOG lists the change as source-breaking,
with a migration line. Where a flavor's current source version is already a
major, the change rides in it.

### 2.22 `ServicedObservableCollection` append method

- **C#**: `Add(item)` (inherited from `ObservableCollection<T>`)
- **Python**: `append(item)`
- **TypeScript**: `push(item)`
- **Swift**: `append(item)`
- **Rationale**: Same idiomatic-array rationale as the `ObservableList` `push`
  divergence catalogued above.

### 2.23 `ObservableList` and `ServicedObservableCollection` array-ergonomic helpers (TypeScript and Swift)

- **TypeScript / Swift**: both add `at(index) -> T?` and `toArray() -> [T]` on
  `ObservableList` and `ServicedObservableCollection`.
- **C# / Python**: absent; consumers use the indexer and iteration directly.
- **Negative indexes**: the TypeScript `at` helpers of `ObservableList`,
  `ServicedObservableCollection` and `KeyedServicedObservableCollection` follow
  `Array.prototype.at`. A negative index counts from the end, so `at(-1)` returns
  the last item. An index outside the list returns `undefined` (#1322). The Swift
  helpers return `nil` for every negative index, because a Swift `Array` has no
  negative indexes.
- **Rationale**: `Array.prototype.at` / Swift `Array` idioms are the natural local
  equivalents. Additive; does not alter spec-observable behavior for callers that
  do not use them.

### 2.24 `ServicedObservableCollection` mutation observable name

- **C#**: fires the BCL `CollectionChanged` event (`INotifyCollectionChanged`); no
  additional Rx observable is exposed on the public surface.
- **Python**: `on_collection_changed: Observable[CollectionChangedMessage[T]]`
- **TypeScript**: `collectionChanged: Observable<CollectionChangedMessage<T>>`
- **Swift**: `collectionChanged: AnyPublisher<CollectionChangedMessage<T>, Never>`
- **Rationale**: C# uses the .NET-standard event surface expected by WPF/MAUI/Avalonia
  data-binding. Python/TS/Swift expose a first-class reactive observable directly
  (same rationale as the `CollectionChanged` row in the table above).

### 2.25 `PagedComposition` property-changed shape

- **C#**: `INotifyPropertyChanged.PropertyChanged` event
  (`event PropertyChangedEventHandler?`)
- **Python**: `on_property_changed: Observable[str]` (emits the changed property name)
- **TypeScript**: `propertyChanged: Observable<string>` (emits the changed property name)
- **Swift**: `propertyChanged: AnyPublisher<String, Never>` (emits the changed property name)
- **Rust**: a `PropertyChangedMessage` on the pager's `MessageHub` (`hub()`),
  with snake_case names, as Rust `TokenPagedComposition` does (ADR-0208)
- **Refresh**: C#, Python and TypeScript `PagedComposition` have `Refresh()`/`refresh()`
  for an unobserved live source. Swift and Rust page a stored copy and deliver a source
  change with `setSource(_:)`/`set_source` (spec 21 §5.2, ADR-0308).
- **Rationale**: C# implements the .NET-standard `INotifyPropertyChanged` contract
  required by XAML binding. Python/TS expose an Rx observable — same pattern as the
  `CollectionChanged` and `ServicedObservableCollection` observable divergences.

### 2.26 `FormVM<TM>` persister overload (C# only)

- **C#**: provides a second constructor overload accepting `IFormPersister<TM>`
  alongside the primary `Func<TM, Task>` constructor.
- **Python**: accepts only `Callable[[TM], Awaitable[None]]`.
- **TypeScript**: accepts only a `Persister<TM>` function type.
- **Rationale**: The `IFormPersister<TM>` overload is a DI-ecosystem convenience
  idiomatic to .NET; it wraps the interface into the delegate form internally and
  adds no new behavior. Python and TypeScript have no comparable DI container
  convention that would motivate a parallel interface.

### 2.27 `NullDialogService` singleton accessor

- **C#**: `NullDialogService.Instance` (static property, PascalCase — .NET convention)
- **Python**: module-level constant `NULL_DIALOG_SERVICE` (Python convention for
  module-level singletons)
- **TypeScript**: `NullDialogService.INSTANCE` (static readonly field, ALL_CAPS —
  JS class-static constant convention)
- **Rationale**: Each flavor uses its language's idiomatic name for a shared stateless
  singleton. The value is identical; only the accessor form differs.

### 2.28 Fluent `Confirm` overload with `IDialogService`

- **C#**: extension-method overload `Confirm(this ICommand, IDialogService, string)`
  on `FluentCommandExtensions` (same `Confirm` name; C# method overloading
  distinguishes by parameter types).
- **Python**: standalone function `confirm_with_dialog_service(command, dialog_service, prompt)` in `vmx.commands`; distinct name because Python lacks function overloading.
- **TypeScript**: standalone function `confirmWithDialogService(command, dialogService, prompt)` exported from `vmx`; distinct name for the same reason.
- **Rationale**: C# method overloading lets the `IDialogService` variant share the
  `Confirm` name. Python and TypeScript lack overloading with distinct implementations
  and therefore require a distinct function name.

### 2.29 Fluent `Confirm` overload with `INotificationHub`

- **C#**: extension-method overload `Confirm(this ICommand, INotificationHub, string)`
  on `FluentNotificationExtensions` in the `VMx.Notifications` companion
  assembly (same `Confirm` name; C# method overloading distinguishes by
  parameter types).
- **Python / TypeScript**: no dedicated fluent hub-overload function ships in
  the notifications sub-package. The equivalent composition is the explicit
  two-step form using the bridge helper:
  `confirm(command, make_confirm(hub, prompt))` (Python) /
  `confirm(command, makeConfirm(hub, prompt))` (TypeScript). Both `confirm`
  helpers are free functions that take the command first. The bridge
  helpers (`make_confirm` / `makeConfirm`) are already exported from
  `vmx.notifications` / `@thekaveh/vmx/notifications`.
- **Rationale**: C# method overloading lets the `INotificationHub` variant
  share the `Confirm` name without polluting the core command surface. In
  Python and TypeScript a single named composition (`confirm(make_confirm(…))`)
  is no less ergonomic than a new function, so a dedicated
  `confirm_with_notification_hub` / `confirmWithNotificationHub` was
  intentionally not introduced for v2.1 — readers should treat the
  two-line composition as the canonical idiom.

### 2.30 Command property declared types

- **C#**: command properties on `ComponentVMBase`, `FormVM`, `NotificationVM`,
  `ConfirmationVM`, `ModeledCrudCommands` are typed as `ICommand` (the
  interface).
- **Python**: command properties are typed as the concrete `RelayCommand`
  (except `ModeledCrudCommands` which uses the `Command` Protocol).
- **TypeScript**: command properties are typed as the concrete `RelayCommand`
  (except `ModeledCrudCommands` which uses `ICommand`).
- **Rationale**: .NET's strong "code to abstractions" culture leads to
  interface-typed properties; Python/TS communities lean toward exposing the
  concrete return type for IDE assistance and discoverability. Functionally
  equivalent — every concrete command implements the interface.

### 2.31 `FormVM<TM>` constructor shape

- **C# / Python**: positional constructor parameters
  `(initial, persister, hub?, strict?, snapshotter?)`.
- **TypeScript**: single options-bag parameter `FormVMOptions<TM>` with named
  fields.
- **Rationale**: Idiomatic per language. TS lacks named-argument constructor
  syntax; the options-bag is the standard JS pattern for constructors with
  many optional parameters.

### 2.32 Rust `ObservableList` and `ObservableMultiDictionary` surface (ADR-0208)

These Rust differences remain after ADR-0208 and are idiomatic (ADR-0006):

- **Streams.** The list streams are methods, `item_added()`, `item_removed()`,
  `item_replaced()` and `reset()`, that return a typed `EventStream`. The
  payloads are the structs `ItemAddedEvent`, `ItemRemovedEvent` and
  `ItemReplacedEvent`, with `new_item`, `old_item` and `index` fields, and
  `()` for `Reset`. The local `Count` notification is on `property_changed()`.
- **Hub.** A list made with `with_hub` also publishes to the hub. The other
  flavors' list has no hub. The dictionary and container local streams return
  a `MessageStream` of `CollectionChangedMessage` (ADR-0399), as
  `ServicedObservableCollection::collection_changed()` does.
  `ObservableList::collection_changed()` returns its local stream the same way.
  That message has no item or entry payload (§2.15); a subscriber reads
  `to_vec()` or `entries()`.
- **Indexers.** Rust has no list or dictionary indexer. The standard `Index`
  trait returns a reference, and the items are held behind a lock. The list
  reads with `get(index) -> Option<T>`. The dictionary reads with
  `get(key1, key2) -> Option<V>`, which is the `TryGetValue` shape, and
  upserts with `insert`.
- **Key views.** `keys1()` and `keys2()` return a `ReadOnlyObservableList`,
  the live, read-only view that Python returns (§2.21).
- **Single-key dictionary.** Rust also exports `ObservableDictionary<K, V>`,
  which takes a hub and has no local event or key view. Spec/21 §4.1 defines
  no single-key type.

### 2.33 Dropped container that waits for a background child (Rust and Swift)

Chapter 02 §6 says that a container completes `construct()` only when every
child reaches `Constructed`. It does not say what happens when no reference to
the waiting container remains (#1280).

- **Rust**: a container's queued child steps and its settle callbacks hold the
  container core through a `WeakComponentCore` (`langs/rust/src/component_core.rs`).
  When the last handle and command of a waiting container drop, the core is
  freed and the transition is abandoned. The child still settles. The
  container publishes no terminal status: the hub carries only its
  `Constructing`. The test
  `dropped_waiting_composite_lets_its_child_settle_alone` in
  `langs/rust/tests/conformance/background_child_settle.rs` asserts this.
  **Reason:** a strong reference would keep a container that waits for a child
  that never settles alive after its last handle drops. That is the leak of
  #750, which PR #904 fixed.
- **Swift**: the same result. The walk keeps the container alive until the
  last child settles: the child's settle waiter holds the walk
  (`ChildTransitionWalker.advance` in
  `langs/swift/Sources/VMx/Lifecycle/ComponentVMBase.swift`), and the walk
  holds the `CompositeVM` construct hook's `after` closure, which captures the
  container (`langs/swift/Sources/VMx/Composites/CompositeVM.swift`). The
  walk releases `after` before it settles its deferral. The deferral callbacks
  that publish the terminal status capture the container weakly
  (`[weak self]` in `_completeTransitionAfterChildren` and in the `finish`
  closure of the construct path in `ComponentVMBase.swift`). So the container
  is freed when the walk ends, and no terminal status follows. A local
  `swift test` run of a dropped waiting `CompositeVM` on a `ManualDispatcher`
  recorded only `comp:constructing`, `child:constructing` and
  `child:constructed` on the hub.
- **C#, Python and TypeScript**: the child's settle notification keeps the
  container reachable, so the container completes when the child settles. In
  C#, the walk's `await` continuation on the child's task holds the container
  (`langs/csharp/src/VMx/Components/ComponentVMBase.cs`). In Python, the
  `add_done_callback(child_settled)` closure holds it
  (`langs/python/src/vmx/components/base.py`). In TypeScript, the child's
  `propertyChanged` subscription calls the container's `settle`
  (`langs/typescript/src/components/componentVMBase.ts`).
- **Rationale**: Rust and Swift free memory when the last reference drops, so
  a container that nothing references cannot complete. The garbage-collected
  flavors keep the container reachable through the child. A host that needs
  the terminal status keeps a handle until the transition completes.

### 2.34 Swift traps that remain (ADR-0217)

A Swift property setter cannot throw, and adding `throws` to a public method
breaks every caller. These Swift operations therefore still trap on input that
the other flavors reject with a catchable error. The last column names the
catchable form where one exists.

| Operation                                                                                                                | Trapping input                                                                                                       | Catchable form                                                |
| ------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- |
| `CompositeVM.current` setter                                                                                             | any refused selection (chapter 06 §4.3)                                                                              | `setCurrent(_:)` throws `CompositeMembershipError` (ADR-0053) |
| `FilteredCompositeVM.current` setter and `setCurrent(_:)`                                                                | a non-`nil` item that is not visible                                                                                 | `setCurrentResult(_:)`                                        |
| `DerivedProperty.fromSources`                                                                                            | an empty source list                                                                                                 | `fromSourcesResult(_:_:canSet:setAction:)`                    |
| `ServicedObservableCollection`, `KeyedServicedObservableCollection` and `ObservableList` indexed removal and replacement | an index outside `[0, count)`                                                                                        | none; the host array idiom of §2.14                           |
| `HierarchicalVM.children` and `isLeaf`                                                                                   | invalid factory output                                                                                               | `tryChildren()` (chapter 18, ADR-0170)                        |
| `ObservableList.insert(_:at:)`                                                                                           | an index outside `[0, count]`                                                                                        | none; the host array idiom of §2.14                           |
| `ComponentVMBase.ownMember(_:)`                                                                                          | the view-model itself, an owner above it, or a view-model that already has a container or an owner (chapter 02 §7.1) | none; a usage error                                           |
| `ReadonlyComponentVMOf.model` setter                                                                                     | any external write                                                                                                   | none; the model is read-only (ADR-0053)                       |

Rust `DerivedProperty::from_sources` keeps its documented panic on an empty
source list.

### 2.35 Historical: divergences resolved in v1.2.0 (pre-v2 era)

- C# non-modeled `ComponentVM` class + `ComponentVMBuilder` (additive).
- TypeScript `ConstructionStatusChangedMessage.sender` getter (additive). In
  v3.0.0 `sender` became the message's sole stored field and the untyped
  `senderObject` alias was removed (ADR-0054) — see the `IMessage` sender
  field-name section above.
- C# `ComponentVMBuilder<M>.AsyncSelection(bool)` removed (dead code; no-op
  on the leaf builder — `CompositeVMBuilder.AsyncSelection` continues to apply).

### 2.36 Historical: divergences resolved in v3.x

- Python removed the deprecated `RelayCommandOfT` / `RelayCommandOfTBuilder`
  and `AggregateVMBuilderN` aliases in favor of `RelayCommandOf` and
  `AggregateVMNBuilder` (ADR-0052).

- Swift `CompositeVM` and `GroupVM` now expose the canonical insert, replace,
  clear, and native `Sequence` surfaces through `VMCollection`.

- Modeled assignment after disposal is inert in all five flavors (ADR-0091,
  `DISP-014`).

- Swift `CompositeVM` and `GroupVM` `removeAt(_:)` no longer trap on an index
  outside `[0, count)`. They change nothing, and `removeAtResult(_:)` reports
  the index error (ADR-0217).

- During a pending disposal and after `Disposed`, a Swift selection of a
  non-member reports the disposal refusal, as in the other flavors
  (ADR-0217).

- A refused child `select()` or `deselect()` changes nothing and raises
  nothing in all five flavors (ADR-0188, `COMP-052`). C# used to throw
  `InvalidOperationException`, and Python and TypeScript raised for some
  refusals.

- **`FormVM.OnApproved` emitted value.** Formerly C# emitted the pre-await
  captured model snapshot while Python and TypeScript emitted the live model
  after the persister await. ADR-0048 §2.4 (VMX-047) converged all three flavors
  on the **pre-await captured** snapshot, so `OnApproved` fires with the value
  that was actually persisted even under a concurrent `SetModel` during the
  await. No longer a divergence — the three flavors match (C#
  `FormVM.cs` `_onApproved.OnNext(current)`, Python `form_vm.py`
  `self._on_approved.on_next(current)`, TypeScript `formVM.ts` (named `formVm.ts`
  before the #1893 rename)
  `this.#onApproved.next(current)`).

### 2.37 TypeScript container ownership members (deferred source break)

In TypeScript 3.x, `CompositeVMBase` exposes the owning-parent protocol that
moves its children as public members: `owner`, `ownerParent`, `containsChild`,
`detachForTransfer` and `childDisposed`. Their types, `IOwningParentVM` and
`ParentTransfer`, are marked `@internal` and are not exported from the root.

- **TypeScript (3.x)**: the five members are public declarations of the
  composite. `detachForTransfer` opens a membership transaction that only the
  returned `ParentTransfer` can end, with `commit()` or `rollback()`. No
  supported example, test or documentation page calls them. They are internal
  ownership plumbing, not a supported API.
- **TypeScript (4.0)**: the source break removes these five members from
  `CompositeVMBase`. The composite gives each child a private adaptor, as
  `GroupVM` does, and the published declarations strip `@internal`. The public
  `IParentVM` members stay.
- **Reason**: a caller that starts a transfer and never ends it leaves the
  composite in an open membership transaction. Removing public members is a
  source break, so it waits for the TypeScript 4.0 major (#1888).

### 2.38 Built-in `ReconstructCommand` failure channel (Swift and Rust)

A failed synchronous `reconstruct()` reaches the caller of
`ReconstructCommand` in two ways. C#, Python and TypeScript raise the failure
out of `Execute`. Swift and Rust keep `Execute` returning normally, and the
command's own error channel carries the failure: Swift `RelayCommand.errors`
and Rust `RelayCommand::error_stream()`. A subscriber to that channel receives
each failed execution's error once, and a successful reconstruct reports
nothing. The rule is chapter 05 §5 and CVM-012. ADR-0263 records the decision
and why option B was chosen over the other options.

### 2.39 Rust filtered command trigger

Rust triggers are hubs (spec 04 §4), so Rust adds `trigger_when(hub, filter)` where the other
flavors filter a trigger observable with an operator (#2512).

### 2.40 Rust `replace_model`

Rust reads the model by clone under a lock, so `ComponentVm` and `ForwardingComponentVm` add
`replace_model`, which returns the previous model; the other flavors read the stored model by
property access, so they need no call (#2513). The Rust hinter also no longer runs on an equal
assignment, as in the other four flavors.

### 2.41 Null parameter of a C# reference-type `RelayCommand<T>` (ADR-0312)

- **C#**: `RelayCommand<T>` passes `null` to its predicate and task only when
  `T` is a `Nullable<V>` value type. For a reference type, including one
  written `string?`, `CanExecute(null)` is false and `Execute(null)` is a
  no-op.
- **Python, TypeScript, Swift and Rust**: a `T` that admits an absent value
  (`str | None`, `string | null`, `String?`, `Option<String>`) receives it.
- **Reason**: nullable reference annotations do not exist at run time, so C#
  cannot tell `string?` from `string`; admitting `null` for both would hand a
  fabricated default to a non-nullable delegate (VMX-063).

### 2.42 Container child lookup (C# and Python only)

C# and Python give every container one child lookup. TypeScript, Swift and
Rust give their containers none.

- **C#**: `CompositeVMBase` and `GroupVMBase` implement the `IList<T>` members
  `IndexOf`, `Contains` and `CopyTo`.
- **Python**: `CompositeVM`, `CompositeVMOf`, `GroupVM` and
  `ForwardingCompositeVM` have `index` (raises `ValueError` on a miss),
  `index_of` (returns `-1`), slice indexing and `copy_to` (#1856).
- **TypeScript, Swift, Rust**: no member returns a child's index or copies the
  children into a caller's array; callers read the children snapshot.
- **Reason**: the members follow each host language's list protocol
  (ADR-0006). No spec chapter names a lookup member, and the issue records no
  consumer evidence for one in the other three flavors.

### 2.43 Rust concrete message hub (ADR-0318)

- **C#, Python, TypeScript and Swift**: view-models and builders take a
  message-hub contract (`IMessageHub`, `MessageHubProto`, `IMessageHub`,
  `MessageHubProtocol`) and accept any implementation of it.
- **Rust**: view-models and builders take the concrete `MessageHub` struct, and
  Rust has no hub trait. A test records messages with `MessageHub::record`; a
  consumer observes or forwards them with `subscribe`,
  `subscribe_with_completion` or `subscribe_value`.
- **Reason**: a hub type parameter would reach every public signature that
  names `MessageHub`, and the closed `Message` enum leaves a custom hub nothing
  to carry (ADR-0318).

### 2.44 Wrapper parameter forwarding (C# and Python)

- **C# and Python**: the base command contract carries an optional
  parameter, and `CompositeCommand`, `DecoratorCommand` and
  `ConfirmationDecoratorCommand` pass the parameter they receive to each inner
  command.
- **TypeScript, Swift and Rust**: the wrappers take a parameterless command.
- Every flavor composes a parameterized command through `WithParameter`
  (chapter 04 §9.5, ADR-0329). The Python wrappers type the inner command as
  `Command`, so a type checker accepts a parameterized command only through
  `with_parameter`.

### 2.45 Typed property stream (C#, Python, Swift and Rust)

- **C#**: the property is an `Expression<Func<TSource, TProperty>>`. A C# event
  never completes, so the stream completes after the terminal `IsConstructed`
  notification of disposal, when `Status` is `Disposed` (chapter 05 §2.4, rule 5).
- **Python**: the getter is optional. With a getter the stream is typed; without
  one it reads the attribute by name and is typed `Any`.
- **Swift**: a key path names the property, and the entry point is a free
  function, as `subscribeValue` is. A key path cannot fail, so the Swift stream
  never ends with an error (rule 7).
- **Rust**: the getter is a closure, and the result is a `PropertyValueObservable`
  whose `subscribe` returns a `PropertyValueSubscription` that detaches on
  `dispose()` and on drop. A panic during delivery is caught, and the subscription
  stays attached (rule 7).

### 2.46 Tree node as a container child (Rust)

- **C#, Python, TypeScript and Swift**: a `CompositeVM` accepts a
  `HierarchicalVM` node that has a tree parent. The composite becomes the
  node's only owner, the node can be its `Current`, and the tree link stays
  non-owning (chapter 18 §10, `HIER-052`).
- **Rust**: a node has a tree parent or a container, never both.
  `CompositeVm::add` refuses a node that has a tree parent with
  `Err(VmxError::InconsistentParent)`, and the node keeps its tree parent. The
  parent transfer (`begin_parent_transfer` in `langs/rust/src/tree.rs`) refuses
  a child that has a parent id and no container handle. In the other order,
  `add_child` and `reparent_child` refuse a node that a container holds with
  `Err(VmxError::InconsistentParent)`, a children factory that returns it fails
  with `VmxError::InvalidArgument`, and `attach_many` rejects it with
  `AttachmentFailed`. The node keeps its container (ADR-0470). The Rust tests of
  `HIER-052` and `UTIL-005` assert the refusals.
- **Reason**: the owner chose to record the difference rather than change the
  Rust parent transfer first (ADR-0401, #1960). A later Rust issue can remove
  it.

### 2.47 TypeScript components() tree route (deferred source break)

Chapter 13 §2 names `[Symbol.iterator]` as the TypeScript tree-children hook,
and `components()` is the aggregate slot accessor, not a hook (ADR-0402).

- **TypeScript (3.x)**: `walk`, `walkExpanded` and `find` also read a
  `components()` function from any view-model that has no `[Symbol.iterator]`,
  and visit the view-models it returns as its children. The route is
  deprecated; a view-model that is not an aggregate defines
  `[Symbol.iterator]` instead.
- **TypeScript (4.0)**: the walks read `components()` only from VMx
  aggregates.
- **Reason**: removing a released route is a source break, so it waits for the
  TypeScript 4.0 major (#1612, #2788).

### 2.48 TypeScript command parameter variance (deferred source break)

Python declares its parameterized command protocol contravariant in `T`.
TypeScript 3.x declares `ICommandOf<T>` and `RelayCommandOf<T>` without a
variance annotation, and the published declarations check the parameter in
both directions. C# cannot declare variance on a class.

- **TypeScript (3.x)**: a command for a narrow parameter type can be assigned
  where a wider one is expected.
- **TypeScript (4.0)**: `ICommandOf<in T>` and `RelayCommandOf<in T>`.
  `CommandDoubleOf<T>` and `RelayCommandOfBuilder<T>` keep an unannotated `T`.
- **Reason**: the annotation breaks correct programs that widen a command, so
  it waits for the TypeScript 4.0 major (ADR-0413, #1985).

### 2.49 `DerivedProperty` values stream (Rust)

- **C#, Python, TypeScript and Swift**: the property has a separate stream for
  `Values`. A subscriber that changes a source several times while it handles
  its replayed value then receives each of the new values. After `Dispose()`,
  the stream no longer holds a value.
- **Rust**: `DerivedProperty::values()` and `value_changes()` are two views of
  one stream, and only the first replays. The same subscriber receives only the
  last of the new values, as it does on every replaying `ValueStream`. When
  two threads change the value at the same time, both views can skip the value
  that was replaced, as `value_changes()` already did (ADR-0209). A returned
  handle can still read the last value with `value()` after `dispose()`, as a
  `value_changes()` handle can.
- **Reason**: the Rust stream already queues each value and delivers it in
  order, so one stream gives chapter 15 §4.3 without a second copy of the value
  (ADR-0450, #364).

### 2.50 TypeScript ComponentVMBase.type default (deferred source break)

- **C#, Swift and Rust**: the component base reports `ViewModelType.Component`,
  so a leaf declares no type member. In Rust the value comes from the
  `ComponentVm` that a struct holds.
- **Python**: `ComponentVM` and `ComponentVMOf`, the bases of a leaf, report it.
  `ComponentVMBase`, which is exported as a type bound, keeps `type` abstract.
- **TypeScript (3.x)**: `type` is an abstract getter, so every `ComponentVMBase`
  subclass declares it.
- **TypeScript (4.0)**: a concrete getter returns `ViewModelType.Component`.
- **Reason**: a concrete getter fails a subclass that declares the getter without
  `override` under `noImplicitOverride` (TS4114), and a subclass that declares
  `type` as a property (TS2610). It waits for the TypeScript 4.0 major
  (ADR-0465, #1654, #2789).

### 2.52 Equal-key report of registered reactive state (Swift)

- **C#, Python, Rust and TypeScript**: a development diagnostic reports a keyed
  resource that reloads for a new key of equal structure
  ([proposal](../proposals/2026-11-15-registered-reactive-state.md) R19.8). Rust
  reports it only under a custom equality. The other three have no diagnostics
  yet (#2157, #2158, #2159).
- **Swift**: makes no such report. The documentation of `keyedResource` tells
  authors to use a value-type key.
- **Reason**: Swift can compare two class keys only through `Mirror`, which reads
  every stored property. A read of an `unowned` reference to a released object
  ends the process, and a diagnostic must not change behavior (#3102).

### 2.53 `ObservableDictionary` local channels

- **C#**: the events `ItemAdded`, `ItemRemoved`, `ItemReplaced` and `Reset`, and
  the BCL `CollectionChanged`, raised after each of them.
- **Python**: `on_item_added`, `on_item_removed`, `on_item_replaced` and
  `on_reset`; no collection-changed stream.
- **TypeScript and Swift**: `itemAdded`, `itemRemoved`, `itemReplaced` and
  `reset`; no collection-changed stream.
- **Rust** (`ObservableMultiDictionary`): `collection_changed()` only, a stream
  of `CollectionChangedMessage` with no entry (§2.15, §2.32).
- **Reason**: `CollectionChanged` is the .NET binding contract
  (`INotifyCollectionChanged`). The other flavors bind to the granular streams,
  and Rust uses the stream shape of its containers (ADR-0208, ADR-0503).

### 2.54 `Type(ViewModelType)` (C#) / `vm_type` (Python) on the modeled ComponentVM builder

**Status:** kept on purpose.

Surface intentionally retained as an advanced escape hatch — a non-leaf VM (e.g.
an aggregate) that internally uses `ComponentVMOf<M>` can declare its actual
role via this setter. Documented here so future audits don't re-flag it as
vestigial.

### 2.55 `HierarchicalVM` optional `hub`/`dispatcher` (TypeScript)

**Status:** deferred to the next TypeScript major.

ADR-0052
(VMX-080) made these **required** in Python — and C#/Swift require them too —
so a tree can never silently fabricate an isolated hub/dispatcher. The
TypeScript `HierarchicalVMOptions` still marks them optional and defaults to a
fresh `MessageHub()` / `RxDispatcher.immediate()` when omitted, so a
raw-constructor subclass built without services gets an isolated subtree
(structural/property messages never reach the app hub). The builder path
(`HierarchicalVMBuilder`) always supplies services, so normal usage is safe;
tightening the raw constructor to required is a source-breaking signature
change deferred to the **next TypeScript major** (the conformance subclasses
currently spread `hub`/`dispatcher` conditionally). Until then the
constructor overload without services is `@deprecated`, which
`@typescript-eslint/no-deprecated` and editors report (#665). Documented here
so audits don't re-flag it as accidental drift. One 3.x exception to the
major-version deferral: TypeScript 3.31.0 types `hub` and `dispatcher` as
required on `HierarchicalVMConstructionContext`, the context that
`HierarchicalVMBuilder.build()` passes to `vmFactory` (#1354). In 3.30.0 the
type was an alias for `HierarchicalVMOptions`. The change breaks only code
that builds this context without both services. It is accepted in a minor
version because the builder is the only producer of the type and always
supplies both, the C# context also requires both, and keeping the alias would
bind the recommended builder path's `super(context)` to the deprecated
overload. The TypeScript CHANGELOG lists it as source-breaking, with a
migration line.

### 2.56 Rust conveniences that build a private hub (ADR-0150)

**Status:** kept on purpose.

`ComponentVm::new`, `CompositeVm::new`, `GroupVm::new`,
`HierarchicalVm::new`, `FormVm::new`, `AggregateVm1::new` / `try_new` to
`AggregateVm6::new` / `try_new`, and `AsyncResourceVm::new` / `with_options`
each create a fresh `MessageHub`; those that take a dispatcher use
`NullDispatcher`. A VM built through one of them publishes to its own hub,
not the application hub. Each type also has a constructor that takes the
application hub: `with_services`, `try_with_services`,
`with_services_and_options`, `with_children_factory` or
`FormVm::with_options`. `NotificationVm::new` and `ConfirmationVm::new`
likewise build a private `NotificationHub`; `with_hub` takes the shared one.
Removing the conveniences would break Rust callers and is not scheduled.
Documented here so audits don't re-flag it as accidental drift.

### 2.57 Rust `HierarchicalVmBuilder` keeps only the hub (ADR-0206)

**Status:** kept on purpose.

`HierarchicalVmBuilder::services(hub, dispatcher)` accepts any `Dispatcher`,
as the other Rust builders do, but the built hierarchy drops the dispatcher.
`HierarchicalVm<M>` has no dispatcher type parameter, and every node uses
`NullDispatcher`, because the hierarchy runs no dispatched work and has no
background option. C# `HierarchicalVM` passes the builder dispatcher to its
base class. No observable behavior differs today. Documented here so audits
don't re-flag it as accidental drift (#1268).

### 2.58 Swift `TokenPagedComposition` default page-equality comparer

**Status:** deferred until the reconcile step below lands.

Swift defaults
`pagesEqual` to `{ _, _ in false }` — the unconstrained generic `TVM` cannot
synthesize a universal equality — so a redundant `refresh()` of a byte-identical
head page always emits a coarse `.reset` instead of deduplicating (`COL-028`). The
other flavors default to a meaningful comparer (Python value-equality, C#
`EqualityComparer<TVM>.Default`, TypeScript `Object.is`). Safe: the collections
spec delegates dedup to "the flavor's equality/comparer hook", and a "never equal"
hook never corrupts the accumulator — but the *default* behaviour diverges (the
Swift `COL-028` test passes an explicit comparer, so conformance never exercises
the default). To reconcile, apply the ADR-0059 §2.2 `DerivedProperty` pattern: an
`Equatable`-constrained convenience initializer defaulting `pagesEqual` to `==`,
keeping the `{ _, _ in false }` default only on the fully-unconstrained designated
init. Recorded here so audits don't re-flag it as accidental drift.

### 2.59 Python `.builder()` classmethod entry on `GroupVM` / `AggregateVM1..6`

**Status:** deferred until the reconcile step below lands.

Python
exposes the `.builder()` classmethod convenience on `ComponentVM`/`ComponentVMOf`,
`CompositeVM`/`CompositeVMOf`, `FormVM`, `ReadonlyComponentVMOf`, and the command
types, but not on `GroupVM` or `AggregateVM1..6` — those are entered via their
standalone builder classes (`GroupVMBuilder`, `AggregateVMNBuilder`) or the
`create(...)` factory (ADR-0055). C#/TypeScript/Swift expose `.builder()` /
`.Builder()` on all of these, and the spec canonical entry (`10-builders.md`) is
`<Type>.Builder()`. Purely an API-surface convenience asymmetry — the standalone
builders and `create()` cover the full construction surface (the mkdocs primitives
tables document `GroupVMBuilder[VM]()` / `AggregateVM6Builder[...]()`). To
reconcile, add a `@staticmethod builder()` to the Python `GroupVM`/`AggregateVMn`
classes with a bottom-of-module import to break the builder↔VM circular dependency,
matching `CompositeVM`. Recorded here so audits don't re-flag it as accidental drift.

### 2.60 `ModalVM` completion awaitable name (Python and Swift)

- **Spec / C# / TypeScript / Rust**: `completion` (chapter 19 §2): C#
  `Completion` (`Task<T>`), TypeScript `completion` (`Promise<T>` getter), Rust
  `completion()` (`AsyncValue<T>`).
- **Python**: `async def wait_result() -> T`.
- **Swift**: `func waitResult() async -> Result`.
- **Rationale**: Python and Swift expose the awaitable as an `async` method, and
  a verb name reads as the call it is. All five resolve once, with the dismiss
  result or the cancellation result.

### 2.61 Source breaks in a 3.x minor version

README §6.1 points here. Each row is a flavor source break that this ADR
accepts in a 3.x minor version. A flavor whose next release is a major does not
use the exception; the break rides in the major.

| Break                                                               | Flavors                                             | Record       |
| ------------------------------------------------------------------- | --------------------------------------------------- | ------------ |
| Read-only dictionary key views                                      | C# and TypeScript; Swift ships it in 4.0.0, a major | §2.21        |
| `HierarchicalVMConstructionContext` requires `hub` and `dispatcher` | TypeScript 3.31.0                                   | §2.55, #1354 |

The C# `WhenPropertyChanged` overload break (ADR-0160) and the C#
protected-helper usage error (ADR-0162) are not exceptions here; #1392 records
how they ship. §2.37, §2.47, §2.48 and §2.50 defer their TypeScript breaks to a
major. Rust and the React adapter are at 0.x, where a minor step is the normal
break (CONTRIBUTING.md §2.8). The Python break of ADR-0231 ships in a Python
major.

## 3. Rationale

ADR-0006 already declares the principle; this ADR is its operational catalogue.
Without it, every cross-flavor audit re-discovers the same divergences and asks
"is this a bug?" Locking the deliberate ones into a single table reduces audit
churn. The deferred-rename list keeps known asymmetries visible without forcing
breaking changes in a maintenance pass.

## 4. Consequences

- Future parity audits start with this table as the baseline expectation. Items
  not on it are presumed real drift and worth fixing.
- When a deferred rename comes due, this ADR is updated to remove the moved
  row and a follow-up ADR documents the rename PR.
- Spec text in chapters 03 (messages), 06 (composite-vm), and 13 (tree
  utilities) remains agnostic of these per-flavor shapes — they are framed in
  terms of observable behavior, not method signatures.

## 5. Rejected alternatives

- **Force exact name parity across flavors.** Would either pick a least-common
  denominator (ugly in every flavor) or violate the host language's
  conventions (worse for adoption). Already rejected in ADR-0006.
- **Remove this ADR and rely on per-divergence comments in the code.**
  Inconsistencies would accumulate silently between audits and the rationale
  would scatter across files.
