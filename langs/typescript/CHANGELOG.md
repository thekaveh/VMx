# Changelog — @thekaveh/vmx (TypeScript)

All notable changes to the TypeScript flavor of vmx are documented here. The
format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [3.31.0] — unreleased source version

### Added

- Conformance tests `DPROP-021` and `DISC-011`: a nested change of `valueChanged` and of `activeChanged` reaches every subscriber in order, and a disposal inside a delivery drops the waiting change (ADR-0509, #3262).

- Conformance test `LIFE-026` for a lifecycle call from inside the delivery of a settled status (ADR-0487, #3162). No source change: TypeScript already refused it.

- Conformance test `COMP-071`: a composite, modeled or not, calls its children factory once per committed population (ADR-0505, #1896). No source change.

- Conformance test `NOTIF-028`: a duplicate post of a pending notification joins the first waiter (ADR-0499, #1775). No behavior change.

- Conformance test `DISC-010`: the modal calls of the discriminator emit only key changes, the stream does not replay, and disposal completes it once (ADR-0498, #1774). No source change.

- Conformance test `AGG-010`: a `construct()` after `destruct()` disposes the slot instances it replaces (ADR-0493, #1766). No source change.

- Conformance test `COL-102` for a failed token-pager load or refresh that a later run superseded (ADR-0476, #3152). No source change: TypeScript already sent the failure to the command of the superseded run.

- `childrenOf(node)` yields the children that `walk`, `find` and `walkExpanded` visit below one node, in walk order. The walks read children only through it, so a custom tree view or parent map needs no copy of the child rule (spec/13 §2.1, ADR-0464, #1653, `UTIL-007`).

- `DerivedProperty` gains `values`, a stream that replays the current value to each new subscriber and then delivers each later value, the first one included. Each value arrives after its `valueChanged` emission, in the order in which the property stored it, also when a subscriber changes a source during a delivery. The stream completes on `dispose()`, and a later subscriber receives completion only (spec/15 §4.3, ADR-0450, #364). `DPROP-018` to `DPROP-020` conformance tests cover it.

- `TokenPagedComposition.restore(items, nextToken)` installs saved items and their token without a fetch, and `reset()` returns to the never-loaded state. Both supersede a load or refresh in flight and publish the steps of a replacing refresh, and neither changes a disposed pager. With `cleanupItem`, the pager owns the restored items (spec/21 §6.2, ADR-0454, `COL-099`..`COL-101`, #1624).

- Conformance test `AGG-009` for an aggregate slot that refuses a registered member (ADR-0407, #2588).

- Conformance test `LIFE-025` for member registration refusals (ADR-0403, #2587).

- Conformance tests `DPROP-015` to `DPROP-017` for failing transforms and sources, and for equality (ADR-0358, #374).

- Conformance test `COL-098` for a failing `ChangeSet.Pending` or `SelectionSet.Changed` subscriber, which does not stop the others (ADR-0398, #2783).

- `HIER-052` and `UTIL-005` conformance tests: a tree node can also be a composite's child and `Current`, and `walk` yields a node once per path (ADR-0401, #1960).

- `UTIL-006` conformance test: `walk`, `find` and `walkExpanded` read the children of a view-model that is not a container from its `[Symbol.iterator]`, its tree-children hook, and a view-model without one is a leaf (spec/13 §2, ADR-0402, #1612).

- Conformance test `NOTIF-027` for a notification post from synchronous code (ADR-0406, #1857).

- Conformance tests `COMP-066` and `GRP-019` for a deferred batch `Reset` that fails after a failed operation (ADR-0408, #2592).

- `npm run check:size` and per-entry gzip size budgets (`size-budgets.json`), checked in CI (#1720).

- `asCapability(obj, name)` and `CapabilityMap` give a typed check over the capability marker: it returns the interface of a capability that `obj` declared with `declareCapabilities`, or `undefined`, so a consumer needs no local shape or cast. `hasCapability` is unchanged (ADR-0345).

- `whenPropertyChanged` and `isPropertyChanged` accept typed property names from the sender type, so editors offer them (ADR-0344).

- `ManualDispatcher` in `@thekaveh/vmx/testing` reports `queuedCount`, `foregroundQueuedCount` and `backgroundQueuedCount`, as the Rust `ManualDispatcher` does (#1670).

- `ExpandableState.setExpanded(expanded)` sets the expansion from a Boolean: `true` runs `expand()` and `false` runs `collapse()` (spec 05 §8, ADR-0339, #2184, `EXP-010`). A call with the current value emits nothing on `isExpandedChanged` and raises no `canExecuteChanged`. After `dispose()` the call does nothing. `isExpanded` stays read-only.

- `ComponentVMOf` takes an optional model equality (spec 05 §3.4, ADR-0338, #2183, `CVM-017`): the constructor input and `create()` options take `modelEquals`, and the builder has the step `modelEquals(fn)`. The setter calls `fn(current, candidate)` after the disposal guard and before it assigns. `true` makes the assignment silent, with no model or hint change, no notification and no `onModelChanged`. Without the option the comparison stays `===`. A throwing function reaches the caller with the model unchanged. Construction, `republishModel()` and the read-only variants never call it.

- `HierarchicalVM` gains the getter `isChildrenMaterialized` and the method `materializedSubtree()` (spec 18 §4.1, ADR-0337, `HIER-050`, `HIER-051`). `isChildrenMaterialized` is true if and only if the node holds a child cache, so it is false before the first `children` read, after `invalidateChildren`, and after a rejected hydration. `materializedSubtree()` returns the node followed by its materialized descendants in pre-order, as a new array on each call. Neither read calls a children factory, constructs a node or publishes a message, and a disposed node answers both. Subclass conflict: `HierarchicalVM` is open to subclassing, so a subclass that already declares a member named `isChildrenMaterialized` or `materializedSubtree` collides with the base. An incompatible signature fails to compile, and a compatible one silently overrides the base member. Rename the subclass member to keep it.

- `observeProperty(source, propertyName, options?)` returns a typed rxjs `Observable` of one property of a view-model (spec 05 §2.4, ADR-0335, #2176, `CVM-014`..`CVM-016`). Each subscription emits the property's current value during the subscribe call, then each value that changes under `options.equality` (default `Object.is`). It reads the source's VM-local `propertyChanged` surface, not the message hub. It completes when the source is disposed, and a subscription made after disposal completes at once with no value. Unsubscribing registers nothing on the source. A throwing getter or equality ends that subscription with an error.

- `FormVM` gains `isApproving` and `tryApproveAsync()` (spec 20 §2 and §5.3, ADR-0334, #365, `FORM-051`, `FORM-052`). `isApproving` is true from an admitted approval until it settles, and false after dispose; `approveCommand.canExecuteChanged` announces its changes. `tryApproveAsync()` runs the same approval as `approveAsync()` and resolves `true` only when this call's save committed.

- `FilteredCompositeVM` has `moveToFirstVisible()` and `moveToLastVisible()`, which select the first and last visible item (null on an empty projection), and a settable `wrap` property, default `false`. With `wrap` on, next on the last visible item selects the first, and previous on the first selects the last. All four moves go through `setCurrent`, so `changed` fires once per effective change. Setting `wrap` fires nothing, and a disposed view ignores the moves and stores the value (spec 06 §9, ADR-0333, #620, `COMP-062`..`COMP-065`). A scored view inherits them. Subclass conflict: `FilteredCompositeVM` is open to subclassing, so a subclass that already declares a member named `moveToFirstVisible`, `moveToLastVisible` or `wrap` collides with the base. An incompatible signature fails to compile, and a compatible one silently overrides the base member. Rename the subclass member to keep it.

- `FormVM.reset(initial)` replaces the model and the snapshot together, without persisting. The form has no dirty state afterwards, and its errors are the validation of `initial`. It publishes the notifications of `setModel` and no `FormRevertedMessage`. A reset that commits while an approval is in flight supersedes that approval's post-persist commit, which still settles and publishes `onApproved` (spec 20 §5.6, ADR-0332, #617, `FORM-047`..`FORM-050`).

- `CompositeCommand`, `DecoratorCommand` and `ConfirmationDecoratorCommand` forward the blocked reason through `blockedReason()`. A decorator returns its inner command's reason. A composite returns null while a child can execute, and otherwise the first non-null child reason in child order. A disposed wrapper reports none (spec 04 §8.1 to §8.3, ADR-0331, #2552, `CMDD-021`, `CMDD-022`).

- `RelayCommand`, `RelayCommandOf<T>` and `AsyncRelayCommand` take an optional blocked reason, set by the builders' `blockedReason(fn)` step. The function returns application text or `null`. A non-null reason makes `canExecute()` false, and `blockedReason()` returns the text (spec 04 §5.1, ADR-0330, #616, `CMD-027`, `CMD-028`). The optional `blockedReason` members on `ICommand` and `ICommandOf<T>` describe it. A command without the step is unchanged. A disposed or in-flight command reports no reason, and a reason function that throws is treated like a failing predicate.

- `withParameter` turns a parameterized command into a relay command that every wrapper accepts. It reads its parameter source at each `canExecute` and `execute`, and disposing the relay command leaves the parameterized command alone (spec 04 §9.5, ADR-0329, #1842, `CMD-026`).

- The generic builder entries `ComponentVMOf.builder`, `ReadonlyComponentVMOf.builder`, `CompositeVM.builder`, `CompositeVMOf.builder`, `GroupVM.builder`, `AggregateVM1.builder` to `AggregateVM6.builder`, `FormVM.builder` and `RelayCommandOf.builder` take their type-carrying setter values as optional arguments, so the compiler infers the type arguments (ADR-0328, #1584). `ComponentVMOf.builder(model)` types the leaf from `model`, where `builder().model(model)` typed it `ComponentVMOf<unknown>`. A passed argument is set as its setter would set it, even `undefined`. Calls with no argument, and calls with explicit type arguments, are unchanged.

- `SelectionSet<TKey>` holds a keyed multi-selection beside `Current` (spec 21 §11, ADR-0324, `COL-095`..`COL-097`, #1643). `add`, `remove` and `toggle` act on one key, and `contains` tests one. `addRange` selects each key given, `replace` makes the given keys the whole selection in their order (a repeated key counts once), `retain(keep)` keeps the keys for which `keep` returns true, and `clear()` deselects all. `items` is in selection order, with a newly selected key last. `changed` is a hot stream that emits the new `items` once per effective operation, and nothing when the set is unchanged. A change made during delivery reaches every subscriber after the value in progress. `dispose()` empties the set without emitting, completes `changed`, and makes later operations do nothing. The helper never changes `Current` or `IsCurrent`, and it is exported from the root and from the collections module.

- `IMessageHub.messagesFrom?(sender)` is an optional member. `MessageHub` implements the sender-keyed route, and `NullMessageHub` returns `EMPTY` (spec 03 §3.7, ADR-0323, `HUB-016` and `HUB-017`, #1635). `whenPropertyChanged`, `propertyValueChangedMessagesFor` and `subscribeValue` use it when the hub has it, and filter `messages` otherwise. A custom hub without the member is unaffected. The content and order of `messages` do not change. Within one delivery, the helpers now run after every `messages` subscriber, not in subscription order beside them (spec 03 §3.7 rule 3).

- `RecordingMessageHub.messagesFrom(sender)` forwards to the wrapped hub's sender-keyed route, so the sender-scoped helpers use the route in tests too (spec 03 §3.7, #2774).

- `COL-094` conformance tests cover a failed token-page fetch: a failed load or refresh fails through its command, leaves `items`, `currentToken` and `hasMore` unchanged, and publishes nothing (spec 21 §6.2, #1894).

- `NotificationVM.withoutExpiry(notification, hub, scheduler)` builds a notification VM that never auto-dismisses and keeps full opacity (spec chapter 16 §6, ADR-0320, `NOTIF-026`, #1640). It arms no lifespan timer and no decay tick. `lifespanMs` is the 60 000 ms default, `remainingMs` equals it and `opacity` is 1.0 at every read, also after resolution or disposal. The VM stays pending until `dismissCommand` or the hub resolves it. The constructor is unchanged.

- `ModalVM<T>.dismissed` is a one-shot dismissal signal, an rxjs `Observable<T>` (spec 19 §3, ADR-0319, `DIA-014` and `DIA-015`). It emits the result once inside `dismiss`, after the state is set and before `dismiss` returns, then completes. A `dispose()` on an undismissed modal emits the cancellation result. A later `dismiss` or `dispose` emits nothing. A late subscriber receives the stored result at once. A failing subscriber is reported through `config.onUnhandledError`, and `dismiss` returns normally. A presenter can drop a dismissed modal from its stack in the same turn, without awaiting `completion`. Subclass conflict: `ModalVM` is open to subclassing, so a subclass that already declares a member named `dismissed` collides with the base. An incompatible signature fails to compile, and a compatible one silently overrides the base getter. Rename the subclass member to keep it.

- The `ReadOnlyObservableList` constructor is documented as public. A consumer wraps a list it owns with `new ReadOnlyObservableList(list)` (spec 21 §3.7, ADR-0313, `COL-093`, #1861). The constructor was already public in the published declarations and is no longer tagged `@internal`.

- `ChangeSet<TKey>` collects keyed change marks until the host takes them (spec 21 §10, ADR-0309, `COL-088`..`COL-092`, #1658). `markAdded`, `markChanged` and `markRemoved` record one key each. Marks of one key coalesce by the spec 21 §10.1 table, so a key holds at most one pending kind. `take()` returns the `added`, `changed` and `removed` lists in first-mark order and empties the set, and a mark made after `take()` belongs to the next take. `pending` is a hot stream that emits when a mark makes the empty set non-empty. `dispose()` clears the set and completes `pending`. The set publishes nothing on a message hub. It is exported with the type `ChangeSetDiff<TKey>`.

- `PagedComposition` has four page commands, `moveToFirstPageCommand`, `moveToPreviousPageCommand`, `moveToNextPageCommand` and `moveToLastPageCommand` (spec 21 §5.1, ADR-0308, `COL-086`, #1628). Each is a `RelayCommand` built on first read and cached. The first and previous commands run when `currentPageIndex > 0`; the next and last commands run when `currentPageIndex < pageCount - 1`. Each re-evaluates on a change of `currentPageIndex` or `pageCount`. Disposing the pager disposes the commands it built, and a command read after disposal is inert. `refresh()` re-reads the source and clamps the page for a source the pager cannot observe (spec 21 §5.2, `COL-087`). It publishes `pageCount`, then `currentPageIndex` when the clamp changed it, then `items`. A disposed pager ignores it. Subclass conflict: `PagedComposition` is open to subclassing, so a subclass that already declares a member named `refresh` or one of the four command getters collides with the base. An incompatible signature fails to compile, and a compatible one silently overrides the base member. Rename the subclass member to keep it.

- `FilteredCompositeVM` has a public `refresh()` (spec 06 §9, ADR-0307, `COMP-061`, #1631). It reruns the projection recompute with the current predicate and comparer, so a predicate that reads state outside the source takes effect without a source mutation or a predicate change. It publishes as a predicate change does: one reset, then one `changed`. A disposed view ignores it, and a throwing predicate leaves `visible` and `current` in place. A scored view's `refresh()` runs the same recompute as `refreshScores()`. Subclass conflict: `FilteredCompositeVM` is open to subclassing, so a subclass that already declares a member named `refresh` collides with the base. An incompatible signature fails to compile, and a compatible one silently overrides the base method. Rename the subclass member to keep it.

- `FilteredCompositeVM` takes an optional comparer, at construction (`comparer`) and through `setComparer(comparer | null)` (spec 06 §9, ADR-0306, `COMP-059`, `COMP-060`, #2564). The comparer orders the visible items that pass the predicate, and equal items keep source order. A scored view orders by descending score, then the comparer, then source order. Its constructor options omit `comparer`, so a scored view takes one through `setComparer` only. Setting or clearing the comparer is one projection recompute: it publishes one reset and fires one `changed`. A disposed view ignores it, and a throwing comparer leaves the previous comparer, `visible` and `current` in place. Subclass conflict: `FilteredCompositeVM` is open to subclassing, so a subclass that already declares a member named `comparer` or `setComparer` collides with the base. An incompatible signature fails to compile, and a compatible one silently overrides the base member. Rename the subclass member to keep it.

- `FilteredCompositeVM` is an observed paging source (spec 06 §9, spec 21 §5.5, ADR-0305, `COL-084`, `COL-085`, #1629). It enumerates its `visible` sequence and has a `collectionChanged` stream. After each projection recompute it publishes one reset, after `visible` and `current` are installed and before `changed`. A change of `current` alone publishes none, and `dispose()` completes the stream. `PagedComposition` takes the view in its constructor with no change: it pages `visible` in view order, clamps its page index on each reset, never reads or changes `current`, and keeps the last `visible` after the view is disposed. `changed` keeps its triggers and count. Subclass conflict: `FilteredCompositeVM` is open to subclassing, so a subclass that already declares a member named `collectionChanged` or `[Symbol.iterator]` collides with the base. An incompatible signature fails to compile, and a compatible one silently overrides the base member. Rename the subclass member to keep it.

- `ObservableList` and `ReadOnlyObservableList` have one any-change stream, `collectionChanged` (spec 21 §3.2, ADR-0304, `COL-082`, `COL-083`, #1632). It emits once for each effective change, as a reset-action `CollectionChangedEvent` that signals "the list changed" and carries no items. It fires after the granular event and before `"Count"`, is suppressed inside a batch, and the outermost batch exit emits it once. A no-op emits nothing. `PagedComposition` and the `useObservableList` hook of `@thekaveh/vmx-react` subscribe to it once instead of the four granular streams. The React peer floor moves to `^3.31.0`. The four granular streams are unchanged.

- `AsyncResourceVM` has a `reset()` intent that returns a loaded, failed or loading resource to `Idle` and releases its value through `cleanupValue` (spec 23 §4, ADR-0303, `ARES-016`, `ARES-017`, #1622). It has no command. It cancels the current operation and both async commands; a late completion is cleaned and never installed. A reset from `Idle` and a reset after disposal are silent no-ops that never call the loader. Subclass conflict: `AsyncResourceVM` is open to subclassing, so a subclass that already declares a member named `reset` now collides with the base. An incompatible signature fails to compile, and a compatible one silently overrides the base method. Rename the subclass member to keep it.

- `AsyncResourceVM` has two intents, `refresh(signal?)` and `ensureLoaded(signal?)`, both `Promise<void>` (spec 23 §4, ADR-0302, `ARES-014`, `ARES-015`, #2182). `refresh()` loads from `Idle` and reloads from `Loading`, `Ready` or `Error`. `ensureLoaded()` loads from `Idle`, retries from `Error`, and starts nothing from `Loading` or `Ready`; it does not wait for a running operation. Both are silent no-ops on a disposed VM. Neither adds a command. Subclass conflict: `AsyncResourceVM` is open to subclassing, so a subclass that already declares a member named `refresh` or `ensureLoaded` now collides with the base. An incompatible signature fails to compile, and a compatible one silently overrides the base method. Rename the subclass member to keep it.

- `TokenPagedComposition` accepts an optional `cleanupItem` option. The pager calls it once for each item it releases: a displaced item, a fetched item it does not commit, and a held item at `dispose()` (spec 21 §6.2, ADR-0301, `COL-079`..`COL-081`, #1627).

- `ARES-001` tests assert the construction hint (ADR-0296, #1589). This flavor already behaved this way.

- `CMD-024` conformance test: a raising predicate makes `CanExecute` return `false` (ADR-0293).

- `FORM-009` conformance test for the awaited approve of a clean strict form (ADR-0291, #1803).

- `NOTIF-024` conformance test: a `Post` from inside a `Pending` subscriber returns before its snapshot is delivered (#1877).

- `EXP-009` conformance test: a failing change subscriber does not stop the expansion command triggers (ADR-0275).

- `NOTIF-022` conformance test: a failing `Pending` subscriber drops no snapshot (ADR-0274).

- `DPROP-014` conformance test: a `DerivedProperty` read before every source has emitted raises the no-value error, and the first value is silent (ADR-0272, #1767).

- `CMDD-020` conformance test: a `CompositeCommand` stops at a child whose `Execute` throws (ADR-0269).

- `HIER-053` and `ARES-022` conformance tests: a `HierarchicalVM` node and an `AsyncResourceVM` report `ViewModelType.Component` (ADR-0465, #1654). No source change: TypeScript already reported it.

- `ARES-021` conformance test: a `reset()` whose cleanup callback starts a load publishes one `state` change, the load's own (ADR-0410, #2747). No source change: TypeScript already published only while the reset was the latest change.

- `HUB-014` conformance test: the development drain bound reports a publish cycle (ADR-0268).

- `ForwardingVMBase` is exported from the root. It is the shared base of
  `ForwardingComponentVM` and `ForwardingCompositeVM`, and it defines their
  eleven construction, destruction, reconstruction and selection forwarders
  once (#2452). The base derives from `ComponentVMBase`, so both decorators
  stay in that chain, and their behavior does not change.

- Root exports for the public types that the declarations use (#1888).
  `ContainerRollbackError` is now exported as a class (spec/06 §4.2, ADR-0218),
  so a caller can catch it with `instanceof`. `FieldValidator`, `ModelValidator`,
  `ModelEquals` and `AsyncTask` are exported as types. Before, the declarations
  named them but the root did not export them.

- `HIER-045` conformance tests (ADR-0258, #1919). An eager `HierarchicalVM`
  skips a disposed child in `construct()` and `reconstruct()`, and the live
  sibling is constructed. TypeScript already behaved this way, so the test
  passes with no source change.

- `find` has a type-guard overload (#1984). With a predicate of the form
  `(vm) => vm is T`, `find` returns `T | null`, so the caller reads the subclass
  members without an `as` cast. The boolean overload and the run-time result
  are unchanged.

- `ARES-013` conformance tests (ADR-0228, #671). A discard-mode retry
  cancelled from a value-less `Error` restores that `Error`.

- `AGG-008` conformance tests (ADR-0224, ADR-0226, #1324). A refused
  `construct()` or `reconstruct()` disposes the fresh candidate and keeps the
  owned candidate's status and parent. TypeScript already behaved this way.

- `COL-072`, `FWD-006` and `CMDD-019` conformance tests (ADR-0220, ADR-0221,
  ADR-0222). `FWD-006` covers the #1352 fix below. TypeScript already met
  `COL-072` and `CMDD-019`: rxjs reports a failing collection subscriber and
  the mutation continues, and a disposed wrapper notifies its own subscribers
  once.

- `DelayedTask`: a disposable helper that holds at most one delayed action on an
  injected scheduler. `schedule` replaces a pending action and restarts its
  delay, `cancel` stops it, `isPending` reports it, and disposal cancels it
  (ADR-0219, spec/11 §6.3, `DLY-001`..`DLY-005`, #670).

- `COMP-053` conformance tests (ADR-0218, #1312). The selector receives the
  live membership. This flavor already behaved this way.

- `COMP-040` tests now assert that the rollback error carries the original and
  the first compensation failure (ADR-0218, #1305). This flavor already
  behaved this way.

- `COMP-048` and `GRP-016` conformance tests (ADR-0187, #1314). A container
  membership change during another open membership transaction fails at once
  and changes nothing. TypeScript already behaved this way.

- `ModeledCrudCommandsOptions.currentChanged`, an optional observable
  (#1346, ADR-0049, spec/04 §4.2). The helper wires it as a trigger on the
  Update and Delete commands, so their `canExecuteChanged` fires when the
  selection changes. `dispose()` releases the trigger subscriptions. A helper
  built without the trigger behaves as before. Spec/06 §7 now lists all five
  flavors as accepting the trigger.

- `ForwardingCompositeVM` extends `ComponentVMBase`, so `CompositeVM.add` and
  `GroupVM.add` accept it (#1272, ADR-0213). It shares the ownership identity
  of the wrapped composite: adding it removes the wrapped composite from its
  previous container, and selection and current flags reach the wrapped
  composite (`FWD-004`). The inherited `own()` and `ownMember()` register on
  the wrapped composite (`FWD-005`).

- `ForwardingCompositeVM.wrappedBase` returns the wrapped composite. The
  existing `ForwardingComponentVM.wrappedBase` is now documented. The wrapped
  VM sends every hub message a decorator causes, and `@thekaveh/vmx-react`
  `useVm` uses this getter to re-render a component bound to a decorator
  (#1350).

- `UTIL-004` conformance tests (#1435, ADR-0212). `walk`, the expanded walk
  and `find` report invalid children-factory output as a recoverable error,
  assign no parent and retry the factory on the next walk; `find` returns a
  match that it reaches before the failing node. TypeScript already behaved
  this way.

- `DPROP-013`, `SRCH-009`, `CMD-021`, `COL-069` and `AGCH-011` conformance
  tests, and a stronger `HUB-007` test (ADR-0191, ADR-0192, #1304, #1310,
  #1311). A failing subscriber does not stop the delivery to the other
  subscribers or detach a subscription, and the subscribers of one
  `AggregateChangeStream` envelope receive it in subscription order.
  TypeScript already behaved this way.

- `NOTIF-020` conformance tests (#1476, ADR-0197). A `pending` subscription
  made after hub disposal receives completion only. TypeScript already behaved
  this way.

- `COMP-049` conformance tests (ADR-0190, #1351). A container whose disposal is
  requested during a change sends no hub message for it. TypeScript already
  behaved this way.

- `COL-071` and `AGCH-012` conformance tests (ADR-0214). A duplicate
  `ObservableDictionary.add` already threw `Error` and changed nothing.
  TypeScript runs on one thread, so `AGCH-012` needs no code change.

- `markSchedulerCancelled(scheduler)` (ADR-0200, #1481). A custom scheduler
  that cancels its queued work calls it before it unsubscribes, so VMx runs no
  hook and publishes no status for that work.

- `COMP-050`, `COMP-051`, `COMP-052` and `LIFE-022` conformance tests
  (ADR-0188, ADR-0189).

- `CMD-020`, `CMDD-018` and `FORM-043` conformance tests (ADR-0195,
  ADR-0196, #1327). TypeScript already behaved this way.

- `COL-067` conformance tests (#1176, ADR-0177). An `ObservableDictionary`
  mutation changes the entries and `size` first. Then it updates each key view
  that changes, emits the dictionary events and sends the hub message. The
  order of the two key-view notifications is not specified. TypeScript already
  behaved this way.

- `COL-066` conformance tests: a failing local collection subscriber does not
  suppress the hub `CollectionChangedMessage` (#1051, ADR-0171). TypeScript
  already behaved this way.

- `TreeSelection<TVM>`, an opt-in helper that keeps one current node per
  `HierarchicalVM` tree (#667, ADR-0164, HIER-033..HIER-040). Construct it on
  a root node. It exposes `current`, `canSelect(node)`, `select(node)`,
  `clear()`, a hot `currentChanged` stream and `dispose()`. `select` throws an
  `Error` for a node that does not reach the root through `parent` links or
  that has a disposed node on that path. The helper watches the hubs of the
  path from the current node to the root. It clears the selection when the
  node is removed, transferred to another tree, dropped by an ancestor's
  `invalidateChildren`, or disposed, and it keeps the selection after a move
  inside the tree. It never reads `children`, publishes nothing to a hub, and
  never changes a node. The owning VM forwards `currentChanged` to its own
  property notification.

- `isTreeStructureChanged(message, { sender?, change? })`, a fourth raw-message
  predicate (#666, ADR-0163). It narrows to `TreeStructureChangedMessage` and
  works directly with `Array.filter` and RxJS `filter`. It classifies by shape
  as well as by class, so a tree message from a second copy of the package
  still matches.

- `ComponentVMBase._transitionChildren(children, construct, after?)` is now
  supported API, and `ComponentVMBase.ownMember(member)` is new (#661,
  ADR-0162, LIFE-016..LIFE-020). A leaf VM calls `_transitionChildren` from its
  own construct or destruct hook to settle member VMs, one at a time in the
  order given, before it publishes its terminal status. A background member
  defers that status, a member failure rolls the VM back, and a member already
  in transit is joined. A call from outside the VM's own hook throws an `Error`
  and starts no child. `ownMember` registers a member VM that `dispose()`
  disposes, in registration order, before the VM publishes `Disposed`; the
  first member failure is thrown after the whole teardown. The container-only
  `joined` parameter moved to an internal method.

- `ExpandableState.expandCommand`, `collapseCommand` and
  `toggleExpansionCommand` (#660, ADR-0159, EXP-006..008). Each command's
  predicate is the matching `can*` check, its task calls the verb, and its
  `canExecuteChanged` fires on every expansion change. The helper builds each
  command on first read and owns it: `dispose()` disposes the commands, which
  are then inert. An owner re-exports a command instead of building one.

- `whenPropertyChanged` accepts an array of property names:
  `whenPropertyChanged(hub, chart, ["plot", "range"])` emits each message from
  `chart` whose property name is any of the names. It makes one hub
  subscription and emits each matching message once, in hub order. An empty
  array throws `RangeError`. A single string behaves as before (spec/03 §7.2,
  ADR-0160, #664).

- The raw constructors default `hint` to `""`, as the builders do (spec/10
  §4): `ComponentVMBase`, `ComponentVMOf`, `ReadonlyComponentVMOf`,
  `CompositeVMBase`, `CompositeVM`, `CompositeVMOf`, `GroupVM`, and
  `AggregateVM1` to `AggregateVM6`. `ComponentVMOf` and `ReadonlyComponentVMOf`
  also default `modeledHinter` to a hinter that returns `""`. A subclass no
  longer passes `hint: ""` through `super(...)` (#663).

- An opt-in reverse child order for container teardown (ADR-0161, #662).
  `GroupVM`, `CompositeVM` and `CompositeVMOf` builders gain
  `.destructOrder(order)`, and `GroupVM.create` and `CompositeVM.create` accept
  a `destructOrder` field. The new `ChildOrder` type is `"insertion" | "reverse"`. With `"reverse"`, destruct, the destruct phase of `reconstruct()`
  and `dispose()` walk the children last child first. The default
  `"insertion"` keeps today's order. Construct order does not change, and
  every child is still disposed before its container (LIFE-013). Covered by
  GRP-014 and COMP-046.

- `AsyncResourceVMOptions<T>` takes an optional `initialValue` (spec 23 §3, ADR-0336, #2178, `ARES-018`, `ARES-019`). When the key is present, even with `undefined` or `null`, the resource starts in `Ready` with that value, calls no loader and publishes nothing. Presence decides, not the value. Under `cleanupValue` the seed is cleaned exactly once: when a reload discards it, when a newer success replaces it, when `reset()` releases it, or at disposal. A construction that throws does not clean it. Without the option, behavior is unchanged.

- `@thekaveh/vmx/fixtures/*` exports the four spec fixtures, for example the command truth table that `adaptCommandTruthTableFixture` adapts (#1885).

- `asyncResourceValueOr(state, fallback)` returns the carried value or the fallback (spec/23 §2, ADR-0362, `ARES-020`, #378).

- `ChoiceState<T>` holds one value among a fixed list, for a segmented control or a group of option cards. `select(value)` changes `current` and emits it on `currentChanged`, `selectCommand` selects its parameter, and `options` gives one `ChoiceOption<T>` for each value, with its label, its state and its place beside the current value. An `enabled` function can block values. The helper publishes nothing on a hub; its owner forwards `currentChanged`. `CHOICE-001` to `CHOICE-005` cover it (spec/14 §5, ADR-0449, #2181).

- `reconcile(collection, items, { itemKey, childKey, create, update })` makes the children of a `CompositeVM` or a `GroupVM` equal a snapshot of items, matched by key: it removes the children without an item, moves and updates the known ones, and creates the new ones. One batch covers all changes, so the collection publishes one `reset`, or nothing when its members and their order stay. A kept child keeps its instance and `current`. Each removed child is destructed when it is Constructed, and then disposed, after the `reset`. Duplicate keys, a disposed collection and a nested reconcile are refused before any change. `COMP-067` to `COMP-069` cover it (spec/06 §4.5, ADR-0451, #578).

- `KeyedCompositeVM<K, VM>` is a composite that opens one child per key: a tab, a mode or a selected kind. `open(key, create)` selects the child of a key, or creates, adds, constructs and selects a new one. With the default `KeyedRetention.DisposeInactive`, the previous child is then removed, destructed when it is Constructed, and disposed; `RetainAll` keeps it. A failed create or construct keeps the previous child. `get(key)` and `activeKey` read the keys, and `close(key)` ends a child. A child that leaves in another way loses its key and is not disposed. A reconstruct selects the active key again. `KEYED-001` to `KEYED-005` cover it (spec/06 §10, ADR-0452, #618).

- `AsyncRelayCommand.whenIdle()` waits until the run in flight has settled: its body has ended, `isExecuting` is false and the completion `canExecuteChanged` was sent. It replaces a poll of `isExecuting` before a restart or a disposal: call `cancel()`, await `whenIdle()`, then `dispose()`. The promise never rejects, and it is already resolved on an idle or disposed idle command. The member is on the class only, not on `IAsyncCommand` (spec 04 §10.7, ADR-0468, `CMD-029`, `CMD-030`, #1617).

- `NOTIF-025` conformance test: a `NotificationVM` decay tick raises `RemainingTime`, then `Opacity`, and no tick interval raises no tick change (ADR-0316, #1859).

### Changed

- The `HIER-011` conformance tests also check the removal of a node that is not a child (ADR-0497, #1773). No source change.

- `DecoratorCommand` now propagates the inner command's failure when the post-action also fails (spec 04 §8.4, `CMDD-023`).

- The conformance subpath uses a validator compiled at build time; `ajv` is no longer a runtime dependency (ADR-0349, #1720).

- The bundle targets ES2022: class private fields are native, with no `WeakMap` helpers. Public class fields keep assignment semantics (`useDefineForClassFields: false`). The Node floor stays 20.5.0 (#1885). The published JavaScript uses ES2022 class syntax (static blocks, private methods). A bundler must parse it. A browser that loads it without a transpile step needs Chrome 94, Firefox 93 or Safari 16.4, or later.

- Every index refusal of the collections and containers now reads `Index N out of range`. The six `ObservableList`, `ServicedObservableCollection` and `KeyedServicedObservableCollection` guards said `out of bounds`, and the two `move` guards said `Move index N out of range`. The error type stays `RangeError` (#1892).

- `isPropertyChanged`, `isCollectionChanged` and `isConstructionStatusChanged` also match a message from a second copy of the package by its exact own fields; `whenPropertyChanged`, `propertyValueChangedMessagesFor`, the testing recorders and the DevTools classifier classify through them (ADR-0342, #1666).

- Container membership checks use an identity index (#2503). `containsChild`, `selectChild`, the `current` setter and the population join read the index, not the protected `_children` array. A subclass that assigns or mutates `_children` changes iteration but not these checks. Change children only through the container's methods.

- `clear()` on an empty `ObservableDictionary`, `CompositeVM` or `GroupVM` no longer raises a local `Reset`, publishes a hub `Reset` or dirties a batch (ADR-0292, #1781).

- A `TokenPagedComposition` load whose page is empty no longer publishes a `Reset` collection event. It still publishes the `items`, `currentToken` and `hasMore` notifications and re-signals both commands (ADR-0287, spec/21 §6.2, `COL-078`, #2310).

- `COMP-057`: a disposed composite or group refuses membership changes (ADR-0285, #1800).

- Structural calls send the receiver's `TreeStructureChangedMessage` before the moved child's `Parent` message, so a change made by a `Parent` subscriber is published after the call's own structure message (ADR-0284, `HIER-049`, #1908). Counts and values are unchanged.

- Document that the caller owns `TokenPagedComposition` items; the pager never disposes them (ADR-0273, `COL-077`). No behavior change.

- The five built-in commands of `ComponentVMBase` (`selectCommand`, `deselectCommand`,
  `selectNextCommand`, `selectPreviousCommand` and `reconstructCommand`) are built on
  their first read instead of in the constructor (#1609). Each getter returns the same
  instance, and a command read after disposal is disposed. The predicates, tasks and
  triggers are unchanged, and a view-model whose commands are never read holds none.

- The `hub` parameter of `whenPropertyChanged` and `propertyValueChangedMessagesFor`
  is typed `Pick<IMessageHub, "messages">`. The private `IHubLike` interfaces that
  the declarations named are removed. The shape is the same, so no caller changes
  (#1888).

- The construct walk of a composite or group now counts members only
  (ADR-0186, spec/06 §5.1, #1313). It checks membership before it starts or
  joins a child, and again after the child settles. A child that a removal or
  a failed add takes out during the walk does not roll the container back, and
  the walk does not construct a snapshot child removed before it reaches it.
  `COMP-047` and `GRP-015` cover the four removal cases.

- The `ForwardingCompositeVM` selection command getters now return
  `RelayCommand` instead of `ICommand` (#1272, ADR-0213). `RelayCommand`
  implements `ICommand`, so existing callers still compile.

- **Source-breaking:** `HierarchicalVMConstructionContext`, which the builder
  passes to `vmFactory`, now types `hub` and `dispatcher` as required (#665,
  #1354). In 3.30.0 it was an alias for `HierarchicalVMOptions`, where both are
  optional. `build()` always supplies both, so a `super(context)` call binds the
  constructor overload with services instead of the deprecated one. Code that
  builds its own context object without both services no longer compiles. This
  includes a call to a subclass constructor that declares the context type.
  ADR-0009 records this change as a 3.x exception to the TypeScript
  major-version deferral: the builder is the only producer of the type, and the
  C# context also requires both services. Migration: pass `hub` and
  `dispatcher` in the context object, or build the node with
  `HierarchicalVMBuilder`.

- A non-strict `FormVM` update no longer compares the model with the
  snapshot (ADR-0216, spec/20 §5.2, `FORM-045`, #1355). A non-strict
  `setModel` runs the equality once, and a non-strict deny not at all.

- A shared-scheduler flush no longer drops a lifecycle failure (ADR-0200,
  spec/02 §6.1, #1481). The first failure to leave the flush is still thrown.
  Every other failure of the flush, including a failure of recovered work
  (#1052), is reported once through rxjs `config.onUnhandledError` after the
  flush returns.

- A pending lifecycle-failure throw that any foreground scheduler unsubscribes
  before it runs is now reported through rxjs `config.onUnhandledError`
  (ADR-0200 §2.3). Before, the failure was dropped. This covers a separate
  scheduler and a cancelled scheduler, such as `ManualDispatcher.dispose()`.
  With no `config.onUnhandledError` handler, rxjs rethrows the report on a
  timer. In Node, that is an uncaught exception.

- A refused child `select()` or `deselect()` now changes nothing and raises
  nothing (ADR-0188, #1424). Before, it raised inside the caller's own
  uncommitted membership transaction and while disposal of the composite was
  pending.

- **Source-breaking:** `ObservableDictionary.keys1` and `keys2` now return a
  read-only `ReadOnlyObservableList<TKey>` (#1316, ADR-0193, `COL-070`). The
  view reads and notifies as before, but it has no mutator and no batch
  member. Before, it was the backing `ObservableList`, and a caller edit made
  it disagree with the entries. `ReadOnlyObservableList` is exported from the
  package root, and `recordObservableList` accepts it. Migration: change an
  `ObservableList<TKey>` annotation on a key view to
  `ReadOnlyObservableList<TKey>`. Change keys through the dictionary.

- A `CollectionChangedMessage` from a `CompositeVM` or `GroupVM` now carries
  the container's `name` as its `senderName` (#1309, ADR-0194). Before, it
  carried the runtime type name, such as `CompositeVM`. A hub filter on that
  type name must use the container's name or sender identity instead. Plain
  collections and dictionaries keep their type name. `senderName` is now a
  stored field, and each factory takes an optional trailing `senderName`. The
  DevTools action type now shows the container's name.

- `TokenPagedComposition`: a load also checks `hasMore` when it starts, as in
  the other flavors (#1161, ADR-0169). Behavior does not change: the load body
  already starts in the admission turn.

- Development type checking now runs TypeScript 7.0. `npm run typecheck` and
  `npm run typecheck:tests` use the native `tsc` of the `typescript-7` alias
  (`npm:typescript@^7.0.2`). `typescript` stays at `^6.0.3`, because
  TypeScript 7 has no JavaScript compiler API, which `@typescript-eslint` and
  the `tsup` declaration build need. The published package does not change.

- `dispose()` re-entered while the VM is disposing is now a no-op (#661,
  ADR-0162). The first call finishes the work: it disposes the registered
  members, then publishes `Disposed`.

- The packaged consumer conformance schema states the case-ID rule on each
  case `id`: IDs are unique within a suite, and a runner rejects a duplicate
  (ADR-0243, ADR-0102 §2.1, #1788). The change is a `$comment`, so every suite
  that passed before still passes. `$id` and `$schema-version` are unchanged,
  and `parseConsumerConformance` still rejects duplicate IDs.

- `CMD-021` disposal step and `NOTIF-023` conformance tests (#1847).

- `DISP-015` conformance tests (#1839).

- Disposing an `AsyncRelayCommand` now sends one `canExecuteChanged`
  notification once the command is inert, so a bound control shows the disabled
  state (spec/04 §10.2, ADR-0311, `CMD-025`, #1849).

- `MessageHub.messages` returns one cached `Observable` instead of building a new one on every read, and a subscription no longer adds a second rxjs subscriber layer. Delivery order and subscriber isolation are unchanged (#2499).

- Every exported class has a doc comment, so editors show a description on hover (#1683).

- Document that an empty `FileFilter` extension list means no restriction
  (ADR-0444).

### Deprecated

- The owning-parent members of `CompositeVMBase` (`owner`, `ownerParent`,
  `containsChild`, `detachForTransfer` and `childDisposed`) are internal
  ownership plumbing. `@thekaveh/vmx` 4.0 removes them from the public
  declarations and strips the `@internal` declarations from the published typings
  (ADR-0009 §2.37, #1888).
- Building a `HierarchicalVM` subclass without `hub` and `dispatcher`. The
  raw constructor then falls back to a private hub that no application observer
  sees. That overload is `@deprecated`; pass both, or build through
  `HierarchicalVMBuilder`. `@thekaveh/vmx` 4.0 requires them (ADR-0009, #665).
- `ComponentVMBase._setIsCurrent` and the protected `_abandonChildTransition` are
  `@deprecated`. VMx containers commit and publish a flag change through
  `_commitIsCurrent` and `_publishIsCurrent`, and they stop a child transition
  through `_beginDisposeCascade`. No public replacement exists, and removal is
  tracked with #690 (#1891).
- `fromMany` is deprecated; use `fromSources` (ADR-0327, #1586). 4.0.0 removes it.
- View-model constructors take the builder's option names: `model`,
  `children`, `current` and `component1` to `component6` (ADR-0325, #1593). The
  old keys `initialModel`, `childrenFactory`, `currentSelector` and `factory1`
  to `factory6` stay as `@deprecated` constructor overloads, which 4.0.0
  removes. The option types `ComponentVMOfInit`, `CompositeVMInit`,
  `CompositeVMOfInit`, `GroupVMInit` and `AggregateVMInit` are exported (#2559).
- The tree walks' `components()` route for view-models that are not VMx aggregates: `walk`, `walkExpanded` and `find` still read a `components()` function from a view-model that has no `[Symbol.iterator]`. Use `[Symbol.iterator]` to list a view-model's children; `@thekaveh/vmx` 4.0 removes the route (ADR-0009 §2.47, ADR-0402, #1612, #2788).
- `FilteredCursorPolicy.PreserveIfVisible` is deprecated: it behaves exactly like `Clear`, so use `Clear`. `COMP-033` now covers all three policies (ADR-0443, #1764).

### Fixed

- Adding a view-model to a container refuses an owner that sits under one of its members. Before, the add checked only the container parents, so the owner cycle through the member was accepted. The refusal comes before any change (spec 02 §7.1, ADR-0510, `LIFE-027`, #3259).

- A change that a `DerivedProperty.valueChanged` or `DiscriminatorVM.activeChanged` subscriber makes while it receives a value is delivered after that value has reached every subscriber. Before, a later subscriber received the new value first and the old value last. A disposal inside such a delivery drops the waiting change (spec 15 §4.3, spec 22 §3, ADR-0509, `DPROP-021`, `DISC-011`, #3262).

- A change that an `ExpandableState.isExpandedChanged` subscriber makes while it receives a value is delivered after that value has reached every subscriber. Before, a later subscriber received the new value first and the old value last. `isExpanded` still changes at once (spec 05 §8, ADR-0474, `EXP-011`, #3150).

- A subscriber that disposes the `MessageHub` during a delivery no longer drops the current message for the other subscribers. The message reaches every `messages` and `messagesFrom` subscriber, and then the stream completes, so a `dispose()` call inside a delivery returns before the stream completes (spec 03 §3.8, ADR-0473, `HUB-018`, #3153).

- An `AsyncRelayCommand` run goes on when a subclass's `raiseCanExecuteChanged` throws at its start. The error goes to rxjs `config.onUnhandledError`. Before, the task did not run, `isExecuting` stayed true and `whenIdle()` never resolved (spec/03 §3.6, ADR-0276, #3155).

- A fixed aggregate slot refuses a view-model that another view-model registered with `ownMember`, with the `Error` of an owned component, before it changes any slot. A failed population, and a refused or failing `CompositeVMOf` projection, no longer disposes such a member: the candidate cleanup skips it (spec 08 §2, ADR-0407, `AGG-009`, #2588).

- `ownMember` refuses a view-model that has a composite, group or aggregate parent, or that another view-model registered, and an owner above the registering view-model, with an `Error`; a refused call registers nothing. Each member records its owner until the owner takes its members for disposal (spec 02 §7.1, ADR-0403, `LIFE-025`, #2587).

- A container refuses a view-model that another view-model registered with `ownMember`. `add`, `insert`, `setAt`, a population and a transfer of `CompositeVM` and `GroupVM`, and `addChild`, `reparentChild` and the children factory of a `HierarchicalVM`, throw an `Error` that says that the child is a member of another view-model. `attachMany` rejects such an item with `BatchAttachRejectionReason.AttachmentFailed`. The container does not change, and the member keeps its owner and is not disposed. Before, the container took the member, and two view-models disposed it. The owner-cycle check of `ownMember` now also goes up through a hierarchical parent, so a node cannot register a node above it (ADR-0236 §2.1, #2142).

- `DerivedProperty` keeps its last value and stays subscribed when its transform or source fails; the failure is reported on the stream-fed route (spec 15 §4.2, ADR-0358, #374).

- The README states the `Observable<unknown>` return of `propertyValueChangedMessagesFor`.

- A `CompositeVMOf` population that the attach step refuses before any child construct starts now disposes its unowned candidates (#2299, ADR-0286, `COMP-058`). A null projected child fails with the null-child error. A null child from a plain `CompositeVM` children factory now fails with the same error, `Error("child must not be null")`, before anything attaches. Plain factories still dispose nothing.

- A null child from a `GroupVM` children factory fails with the null-child error of a `CompositeVM`, `Error("child must not be null")`, before anything attaches (#3164). Before, the duplicate check failed with a raw `TypeError`.

- A confirmed modeled-CRUD Update or Delete runs only on the item current when the prompt opened; a selection change while the prompt is open skips the action (ADR-0283, `COMP-056`, #1906).

- A modeled leaf's setter prepares the hint, commits `Model` and `ModeledHint` together, then notifies. A failing hinter changes nothing, and a nested assignment supersedes the outer hint notification and callback (ADR-0282, `CVM-013`, #1879).

- Batch attachment: a structural root that gains a parent hands its parked items to the new structural root, and a resent parked instance is reported once (ADR-0281, `HIER-047`, `HIER-048`, #1880).

- `walk`, `walkExpanded` and `find` close the child iterators they still hold when
  they stop early (a `find` match, a broken-off `for...of`) or when a child
  iterator throws. Before, the iterative walk never closed them, so a custom
  container's `finally` block did not run (#2304).

- `TokenPagedComposition`: a load or refresh whose auto-construct fails rejects with
  the construct failure and destructs the items it constructed, in reverse order
  (spec/21 §6.2, ADR-0261, #1907, `COL-075`). A failed compensation rejects with
  `ContainerRollbackError`. Before, the earlier items stayed `Constructed` outside
  `items`.

- `ContainerRollbackError` says what failed in its message. A token-paged load or
  refresh throws it as well as the container mutations, so the message is now
  "Lifecycle operation failed and its compensation also failed" (it was "Container
  mutation failed and lifecycle compensation also failed") (ADR-0261, #2306). The
  fields are unchanged.

- `NotificationVM` contains its timer failures (ADR-0257, `NOTIF-021`, #1875). A
  failing `Pending` subscriber or `PropertyChanged` handler at auto-dismiss or on
  a decay tick goes to `config.onUnhandledError`, not the scheduler. A hub
  `resolve` that throws at auto-dismiss no longer hides the `IsResolved` change.
  With no `config.onUnhandledError` set, the failure still ends a plain Node process
  (the pre-existing route of ADR-0200); this change does not alter that route.

- A child-transition walk that lists its own view-model, or that would join a
  child whose walk waits back on it, throws an `Error` and starts no child
  (ADR-0255, `LIFE-023`, `LIFE-024`, #1962). Such a walk used to leave every
  view-model on the cycle `Constructing`.

- `FormVM` default equality compares `Blob`, `File` and `CryptoKey` values by the
  state their clone keeps (ADR-0253, #1913). Two different values of these types
  used to compare equal, so `setModel` dropped a replacement: the model kept the
  old value, `isDirty` stayed false, and no change was published. A `Blob` is
  compared by size and type, a `File` also by name and `lastModified`, and a
  `CryptoKey` by type, extractability, algorithm and usages. Their bytes and key
  material are not compared. Where a clone degrades a `File` to a `Blob` (Node
  20.5 and 22), a `File` compares against that `Blob` by size and type. A `File`
  and a `Blob` of the same size and type are equal in either direction on every
  runtime, so a replacement across that pair is dropped (ADR-0253 §3).

- `PagedComposition`: a page move clamps a stale `currentPageIndex` before it picks
  its target (ADR-0251, #1917). After an unobserved source shrinks, `moveToLastPage`,
  `moveToNextPage` and `moveToPreviousPage` land on a page in range, where a stale
  index used to leave the pager on an empty page. A move that changes no index
  publishes nothing, as before.

- A `CompositeVM`, `CompositeVMOf` or `GroupVM` whose construct hook admits a
  dispose no longer calls its children factory. Its `construct()` used to call
  the factory and then throw
  `Cannot attach a child while the container is disposing`. It now returns
  without an error and ends `Disposed` with no children, as the other four
  flavors already do. A dispose that a membership transaction or a current
  publication defers during the hook is not admitted, and TypeScript handles it
  as before: the factory runs once, and `construct()` throws the disposing error
  (ADR-0252, #1805, `LIFE-015`).

- `HierarchicalVM.invalidateSubtree` walks the materialized subtree with an
  explicit stack, so a deep chain no longer overflows the call stack. At 5,000
  levels it used to throw `RangeError`. Each node also holds a reference to its
  tree root, so attaching a child that has no parent no longer walks the
  ancestors, and building an N-level chain costs O(N) instead of O(N²). An
  explicit reparent checks its cycle by tree root and walks the ancestors only
  when both nodes share a tree. The visit order, the error texts and the public
  API are unchanged (ADR-0247 and ADR-0248, #1912).

- `selectCommand` and `deselectCommand` re-raise `canExecuteChanged` when the VM's
  `isCurrent` flag or its parent link changes. A select, a move of `Current`, or a
  container add or remove used to leave a bound control with a stale `canExecute()`
  until the next lifecycle transition (ADR-0242, #1755, `CVM-011`).

- `AggregateChangeStream` disposed from a call-out of a reconciliation (a
  selected `subscribe`, a selector, `source.snapshot()`, or the teardown of a
  removed member) releases the subscriptions it staged and delivers only
  `complete`. Before, a staged subscription stayed live and a `Membership` change
  arrived after `complete`. The signatures are unchanged (ADR-0240, #1914,
  `AGCH-012`).

- `whenPropertyChanged`, `propertyValueChangedMessagesFor` and `subscribeValue`
  match a forwarding decorator by its canonical identity, through nested
  decorators: the identity is the innermost VM on the `wrappedBase` chain. A
  helper given a decorator used to match no message, and its subscription stayed
  empty. The signatures are unchanged (ADR-0233, #1911, `FWD-007`).

- `SearchableState` releases its `sourceChanges` subscription when the
  constructor's post-subscribe reconcile throws. The caller still receives the
  original error, and a later signal no longer runs the `items` callback or the
  `predicate` of the unreachable helper (ADR-0232, #1881, `SRCH-010`).

- Tree walks (`walk`, `walkExpanded`, `find`), `HierarchicalVM.depth` and
  path-cache invalidation no longer recurse once per level. A deep tree no
  longer raises `RangeError` (maximum call stack size exceeded). Walk order and
  the timing of child reads are unchanged (spec/13, #1912).

- The view-model builders and `FormVM.builder()` report a required field that
  holds `undefined` as missing, as they already did for `null` (#1591). Before,
  `build()` returned a view model with the field unset, and the failure came
  later, for example a `TypeError` at `construct()`. The aggregate builders
  also reject a `null` or `undefined` component factory at `build()`, as the
  Python builders already do.

- `AsyncResourceVM` starts no loader when `load()`, `reload()` or
  `loadCommand` runs from an observer of its `Disposed` publication (ARES-011).
  Before, the loader ran and `state` stayed `Loading` after `dispose()`. C#
  already refused these starts.

- `connectReduxDevtools()` discovers the Redux DevTools global when the
  extension installs it as a function with `connect`, as the browser extension
  does. Before, discovery accepted only an object, so a default call sent
  nothing and reported no error (#1916).

- `RecordingMessageHub.batch` runs its body after `dispose()`, as
  `MessageHub.batch` does (spec/03 §3.3, ADR-0184, #1918). Before, it returned
  without calling the body, so a body that threw lost its error. Sends inside
  the body still record nothing, and `createTestServices().hub` behaves the
  same way.

- A failed add, insert, replacement or population that started a background
  child now returns that child to `Destructed` once its construct settles
  `Constructed` with no parent (ADR-0218, spec/06 §4.2, #1372, `COMP-054`,
  `GRP-017`). Before, the child reached `Constructed` with no parent.

- The `_notifyPropertyChanged` and `_raisePropertyChanged` helpers of a
  `ForwardingComponentVM` or `ForwardingCompositeVM` subclass now act on the
  wrapped VM (#1352). Before, they emitted on the decorator's own subject,
  which no `propertyChanged` subscriber could see, and the hub message named
  the decorator. Now the hub message names the wrapped VM, and the decorator's
  `propertyChanged` emits the name once. When a `ForwardingComponentVM` wraps
  an `IComponentVMOf` that is not a VMx `ComponentVMBase`, both helpers throw a
  `TypeError` that names the property-change helper.

- An `asyncSelection` delivery queued behind a throw from work that VMx did
  not queue, in one flush of the shared `queueScheduler`, now commits (#1421).
  The delivery is a counted foreground action, so the flush error's finalizer
  runs it, as it runs a dropped lifecycle action (#1052). The outer `schedule`
  still throws the first error of the flush. A disposed `ManualDispatcher`
  still cancels the delivery.

- `deselectComponent` inside the composite's own uncommitted membership
  transaction now throws the "membership transaction in progress" error for a
  child that is not current, as C#, Python, Swift and Rust do (spec/06 §4.3
  rule 4, #1422). `ForwardingCompositeVM.deselectComponent` follows.

- A `null` or `undefined` child from untyped code no longer causes a
  `TypeError` in the selection calls (#1467). `canSelectComponent` returns
  `false`, `selectComponent` throws its predicate error, and
  `deselectComponent` throws the "not the current selection" error when a
  child is current and does nothing otherwise.

- A population that fails before its commit now disposes the candidates it
  built (#1324). This covers a throwing `AggregateVM2` to `AggregateVM6`
  factory on `construct()` or `reconstruct()`, a refused aggregate preflight,
  and a throwing `CompositeVMOf` projector. The old slots and parent links
  stay. A candidate that has a parent, that another ownership transaction
  holds, or that owns the aggregate is not disposed. A `FilteredCompositeVM`
  or `ScoredFilteredCompositeVM` whose first recompute throws now detaches
  from its source before the error propagates.

- `GroupVM`, `CompositeVM` and `CompositeVMOf`, their builders and the
  `create` factories now throw a `TypeError` for a `destructOrder` that is
  not `"insertion"` or `"reverse"`, such as `"Reverse"` from an untyped caller
  (#1397). Before, the container walked its children in insertion order with
  no error.

- `attachMany` now indexes the materialized subtree of each attached item
  (#1320, ADR-0212, `HIER-042`..`HIER-044`). A later item in the same batch
  can name any node of that subtree as its parent; before, it became a
  `MissingParent` orphan. A descendant key that is already in the tree, or
  that an earlier item in the batch claimed, rejects the item as
  `DuplicateExistingKey` or `DuplicateBatchKey`, so a batch no longer adds a
  second node for a key. An item that is a node of an earlier item's subtree
  is rejected as `AlreadyAttached` in either batch order, never as a
  duplicate, so `duplicates` never holds a live node. A parent key that names
  the item's own descendant is now a `Cycle` rejection instead of a parked
  orphan. Children that `addChild` materializes from a lazy factory join the
  index in the next batch.

- `npm run typecheck` and `npm run typecheck:tests` now copy the spec
  fixtures first through `pretypecheck` and `pretypecheck:tests` scripts
  (#1402). Both commands now pass after `npm ci` in a fresh clone, and they
  read the current spec fixtures after a fixture edit.

- `NotificationVM` and `ConfirmationVM` keep `remainingMs` and `opacity` from
  their first resolution or disposal (ADR-0197, `NOTIF-019`, #1306). Before,
  both values kept decaying with the scheduler clock after resolution or
  `dispose()`, and no change notification reported the new values.
  After auto-dismiss both values are 0, even when the expiry timer fires while
  the clock still reads a little before expiry.

- `SearchableState` construction no longer starts a term debounce (ADR-0198,
  `SRCH-008`, #1307). Before, the seeded empty term emitted one filtered
  snapshot one debounce window after construction, with no term change or
  `search()` call.

- A disposed `HierarchicalVM` node now refuses `addChild`, `removeChild`,
  `reparentChild`, `invalidateChildren`, `invalidateSubtree` and
  `attachMany`, also where the call would do nothing (ADR-0190, spec/18 §7.1,
  #1318). A transfer out of a disposed parent refuses too. A refused call
  changes nothing and publishes nothing. `attachMany` rejects a candidate
  under a disposed parent, and `invalidateSubtree` skips a disposed
  descendant. A refused call throws `Error`.

- When a send of the outermost `FormVM` update's notifications fails, the
  later notifications are no longer sent. An approval started from a
  preparation callback or an `errorsChanged` observer is released without
  calling its persister (ADR-0216, spec/20 §5.4, `FORM-044`, #1415). Before,
  every later notification was sent and the persister ran.

- `PagedComposition` paging calls after `dispose()` are inert (#1299,
  ADR-0214). `pageSize` and `currentPageIndex` writes and the four move calls
  change no state. Reads keep the last page size and page index.

- The `at()` helpers of `ObservableList`, `ServicedObservableCollection` and
  `KeyedServicedObservableCollection` resolve a negative index from the end,
  as `Array.prototype.at` does (#1322, ADR-0009 §2.23). `at(-1)` returns the
  last item; an index outside the list returns `undefined`.

- A current `AsyncResourceVM` loader that ends with its own cancellation now
  restores the saved stable state, as `cancel()` does, instead of installing
  `Error` (ADR-0199, spec/23 §7, `ARES-012`, #1353). The cancellation can come
  from any source, such as a shared request that another owner cancels. A
  superseded loader's cancellation changes nothing. The signal is a rejection
  whose `name` is `"AbortError"`.

- Disposing the current child of a composite now clears the composite's
  `current` before `dispose()` returns (ADR-0189, #1317). The composite
  publishes the change once and calls `onCurrentChanged(null)` once. The
  disposed child reads `isCurrent` false. A disposed child can no longer
  become current: the setter throws the non-member error.

- A composite, group or aggregate that holds a directly disposed child now
  destructs, constructs and reconstructs (ADR-0189, #1383). Container walks and
  `_transitionChildren` skip a disposed child. A walk that waits for a child
  that is disposed meanwhile now settles at its target. Before, every
  `destruct()` failed and the container stayed `Constructed`.

- A non-null selection while a composite is `Destructing` now changes nothing
  and raises nothing (ADR-0188, #1425). `destruct()` and `reconstruct()`
  therefore return with no current child, also when an `onCurrentChanged`
  callback or a child's destruct hook selects a child.

- Every command of a disposing `NotificationVM` or `ConfirmationVM` now
  reports `canExecute()` false from the start of `dispose()` (ADR-0196,
  spec/16 §6.2, #1458, `NOTIF-018`). Before, a command that was not yet
  disposed reported true inside a disposal `canExecuteChanged` notification,
  while its `execute()` did nothing.

- `ObservableDictionary` Remove and Replace hub messages now carry the entry's
  position in enumeration order (#1316, ADR-0193, `COL-068`). Remove sets
  `index` and `oldIndex` to the position before the removal, and `newIndex` to
  -1. Replace sets all three to the entry's position when the message is sent,
  as Add does (#733). If a local subscriber removed the entry first, Replace
  sends -1. Before, both sent -1.

- A `FormVM` call nested in a preparation callback or an `errorsChanged`
  observer of `setModel` or deny now returns before its notifications
  (ADR-0180, spec/20 §5.4, #1173). This covers `setModel`, deny,
  `approveAsync` and `approveCommand.execute()`. The outermost update sends
  them before it returns: error maps first, in commit order, then the other
  notifications. A nested approval calls its persister after that. Queued
  notifications are dropped once the form is disposed.

- `setAt` keeps the replaced child owned until the commit (#1219). The
  commit now frees the child and clears `current` in one step. Before,
  `setAt` freed the child first and cleared `current` only at the commit. A
  construct hook of the replacement could adopt the freed child into another
  composite and select it there. The commit then reset the child's
  `isCurrent` flag while the other composite kept it current. A hook that
  adopted the child and then failed left it in both composites. Now the
  adoption fails while the replacement is in progress. A failed replacement
  still restores the child and `current` with no notification.

- An `asyncSelection(true)` delivery of `selectComponent` now checks
  `Constructed` again (spec/06 §3.1, #1220). Before, a child destructed
  between the call and the delivery became `current`. Now the delivery does
  nothing. `selectComponent` no longer goes through the `current` setter, as
  in C# and Swift. A subclass that overrides that setter no longer sees these
  selections.

- A child's `select()` no longer makes a member current that is not
  `Constructed` (spec/05 §6, spec/06 §3.1, #1229). Before, `selectChild`
  checked only membership, so `select()` on a `Destructed` member selected it.
  Now the call does nothing, as for a non-member and as in Swift and Rust. C#
  also refuses it, with its `SelectComponent` exception. Inside the caller's
  own uncommitted transaction it still throws the transaction error. An
  `asyncSelection(true)` delivery checks `Constructed` again and drops such a
  child. The check runs before the disposing check. So while the composite
  disposes, the call no longer throws the disposing error, as in Swift.

- A lifecycle call during the inline dispose cascade now fails (#1174,
  #1167, ADR-0175, LIFE-021). A container disposes its children, and a leaf
  its members, before it publishes `Disposed`.

  - A `construct()`, `destruct()` or `reconstruct()` call that starts in that
    window throws `StatusTransitionError(Disposed, op)`, the error of the same
    call on a `Disposed` VM. This holds for `CompositeVM`, `GroupVM`,
    `AggregateVM1` to `AggregateVM6` and a leaf with `ownMember` members, and
    for `construct()` from `Constructed` too. The call publishes no status,
    runs no hook and calls no slot factory. Before, the container hook ran and
    failed in its own child step, and an `AggregateVM1` `construct()` created
    a second slot that stayed `Constructed` after `dispose()` returned. A
    leaf ran its hook and published `Constructed` before `Disposed`.
  - Once the cascade has started, no status other than `Disposed` commits. A
    background `Constructed` or `Destructed` commit, a rollback or a queued
    background hook that a dispose hook drains from the scheduler publishes
    nothing, and the call returns as one that disposal superseded.

- `FormVM` now queues every `setModel` and deny made during an approval's
  post-persist commit and settlement, and replays them after `onApproved`
  (#1168, #1050, ADR-0174, FORM-039, FORM-040). The queue now opens when the
  commit starts, so it covers calls from `resetOnApproved`, the snapshotter
  and the validators. Before, such a call committed and published at once, and
  the reset then overwrote it. A deny from a settlement observer is queued like
  `setModel`, so `onApproved` observers no longer see a reverted model. A
  queued call runs its validators, equality and snapshotter when it is called.
  A failure throws to the caller and queues nothing, and an equal candidate is
  still queued. Before, a queued candidate was not prepared. Its failure
  surfaced after `onApproved`, failed the settled approval and dropped the
  later queued edits. Each queued call now replays as a new call. A failing
  replay no longer stops the later ones. The first replay failure reaches the
  `approveAsync` awaiter, or `approveErrors` once on the command path, after
  the last replay. A failed reset commit still wins over it. Calls queued
  before a failed reset commit replay before that failure is routed. Each
  queued call runs its validators once more, at call time.

- `CompositeVM` and `CompositeVMOf` selection now follows spec/06 §4.3
  (#1149, ADR-0165, ADR-0173). No selection path opens a membership
  transaction.

  - The construct walk's `Current(selector)` assignment no longer fails the
    construct when the walk resumes inside an add or while disposal is
    pending. It is a silent no-op before the add commits, while disposal is
    pending, and for a child that is not yet admitted. From the add's
    `collectionChanged` publication on, it commits.
  - `destruct()`, including the destruct phase of `reconstruct()`, always
    clears `current` (`COMP-005`). Before, it threw "Container membership
    transaction is already in progress" inside the composite's own
    transaction, or while disposal was deferred. It then stayed `Constructed`
    with `current` set (TS part of #1144).
  - The setter, `selectComponent`, `deselectComponent` and child
    `select()`/`deselect()` still throw "Container membership transaction is
    already in progress" before the composite's own add, insert, replacement,
    population or transfer-out commits. From the commit on, they succeed, so a
    `collectionChanged` subscriber can select the child that was just added.
    Before, they threw until the transaction ended.
  - A non-null selection throws while disposal is pending, and `current = null`
    and deselection stay legal until `Disposed`. `canSelectComponent` returns
    `false` for a child that is not yet admitted, while disposal is pending and
    before the composite's own transaction commits. With `asyncSelection(true)`,
    the setter validates when called, and the delivery checks again and drops
    silently.
  - Every `current` change holds a publication lease. A `dispose()` from
    `onCurrentChanged` or from an `isCurrent` subscriber is deferred until the
    lease ends and no membership transaction is open. `current` and both
    `isCurrent` flags are committed before any of them is published.
  - A detach clears `current` only while the detached child is still current.
  - When an add, insert, replacement or population moves a child from another
    parent, the destination admits it after the old parent's detach commit,
    as in every flavor (`COMP-006`). During the old parent's commit
    callbacks, the destination no longer offers the child for selection.

- A background VM that waits on a child now rolls back and clears its in-flight
  guard when that wait fails (#1053). The wait can fail in a deferred
  `_transitionChildren` walk, a member hook, a `CompositeVM` selector or a
  member `reconstruct()`, at any nesting depth. Before, the error was thrown
  inside a foreground flush, which dropped the queued rollbacks of waiting
  parents. Those parents stayed `Constructing` or `Destructing`. On a shared
  `queueScheduler` (`RxDispatcher.immediate()`, `NullDispatcher`), the outermost
  background `construct()` or `destruct()` in the flush throws the first failure
  after the flush drains. With separate schedulers, a background hook failure
  still throws on the background (#842). A foreground action throws any other
  failure after the queued lifecycle actions have run. #726 fixed the first
  level of this drop for a throwing background hook.

- A background VM now settles when non-VMx work throws in the same scheduler
  flush (#1052). VMx runs its lifecycle actions that the flush error dropped;
  `ManualDispatcher.dispose()` still cancels them. A flush surfaces one error
  (#1053 rule); a failure of recovered work is reported (ADR-0200).

- `observeHub` now labels a tree message from a second package copy as
  `TreeStructureChangedMessage` (#1079). It classifies tree messages with
  `isTreeStructureChanged`, which matches by class and then by shape (ADR-0163).
  Before, such a message used its constructor name, such as a bundler-renamed
  `TreeStructureChangedMessage$1`, or `Object` for a plain object. Devtools
  filters and grouping by `messageType` then missed it. An application message
  class with the same shape now gets this label too. Use `mapAction` to keep a
  custom name.

- `ObservableDictionary`: `delete` and `clear` now update `keys2` before
  `keys1`, as `add` does (#1075). A `keys1` subscriber now sees the updated
  `keys2`. Before, an entry that a `keys1` subscriber added during `clear` was
  missing from `keys2`. A later add with the same key2 did not list it either.
  If a `keys2` subscriber changes the entries, `keys1` then lists only the keys
  that the entries use.

- The locked development dependency graph uses `minimatch` 11.0.10, which removes the
  glob-pattern denial-of-service advisories GHSA-g3hv-75wg-m249 and
  GHSA-cf2h-pxjq-68xw (#2413). ESLint 10.15.0 and typescript-eslint 8.73.0
  declare `minimatch` `^11`, so no `overrides` entry is needed (#1389).

- `CompositeVM` and `GroupVM` `add`, `insert` and `setAt` throw
  `Error("child must not be null")` for a `null` or `undefined` child and
  leave the children unchanged. Before, they threw `TypeError` after they
  opened the membership transaction and never closed it. Every later
  membership change then threw, and `dispose()` returned without disposing
  the container (#1048).

- `ObservableDictionary`: an entry added from a `keys1` subscriber no longer
  puts `keys2` out of first-appearance order. `keys2` now updates first, so a
  `keys1` subscriber already sees the new key2. When a `keys2` subscriber
  changes the entries, the new key1 goes to its first-appearance position in
  `keys1` (#772).

- `DecoratorCommand`, `CompositeCommand` and `ConfirmationDecoratorCommand`
  now notify their own `canExecuteChanged` subscribers once on `dispose()`. A
  binding then re-reads `canExecute` and shows the disposed wrapper as
  disabled. Before, the wrapper passed the inner stream through and sent
  nothing, so a button bound to it stayed enabled. The wrapper still passes
  on every inner notification and completion. Subscribers of the inner command
  get no notification (#771).

- An index of `-0` no longer reaches a collection event or hub message as
  `-0`. `Number.isInteger(-0)` is true and `-0 < 0` is false, so every index
  guard admitted it. `ObservableList` (`insert`, `removeAt`, `replace`),
  `CompositeVM` and `GroupVM` (`insert`, `removeAt`, `setAt`, `move`), and
  `ServicedObservableCollection` and `KeyedServicedObservableCollection`
  (`removeAt`, `replace`, `setAt`, `move`) now emit `+0`. After
  `replace(-0, …)`, a later keyed `upsert` or `delete` also emits `+0`. The
  `PagedComposition.currentPageIndex` setter also stores `+0` (#769).

- The default `FormVM` dirty comparison (`deepEquals`) checks the four boxed
  primitive constructors directly instead of in a loop. The loop almost
  doubled the cost of comparing most object pairs. On a 2,000-row model one
  comparison now takes about 1.05x its cost before #636, against 1.69x (#767).

- `ConfirmationVM.dispose()` runs the base teardown before it disposes
  `approveCommand` and `rejectCommand`. An observer of a command's final
  `canExecuteChanged` value can no longer resolve the hub during disposal
  (#753).

- The default `FormVM` equality compares a `DOMException` by its `name` and
  `message`, which its clone keeps on Node 22 and later (ADR-0152). Before, any two `DOMException`
  values compared equal, so `setModel` dropped an edit that replaced one with
  a different one. A value that only inherits `DOMException.prototype` no
  longer makes the comparator throw (#734).

- A background VM whose `onConstruct` or `onDestruct` throws now rolls back
  to `Destructed` or `Constructed` and releases its in-flight guard on
  `RxDispatcher.immediate()` and `NullDispatcher`. Each of these uses rxjs
  `queueScheduler` for both channels, and the active flush dropped the queued
  rollback when the background action threw, so the VM stayed `Constructing`
  or `Destructing` and later lifecycle calls failed. A top-level `construct()`
  or `destruct()` now throws the hook error after the flush drains, so work
  that rollback observers queue also runs; inside an outer flush, the error
  reaches that flush's caller (#726).

- A container that waits on a busy child now checks the child's status when
  it acts on it, as in C#, Python, and Swift (spec/02 §6). Before, a container
  whose `destruct()` joined a reconstructing child reported `Destructed` while
  the child was `Constructed` again. A container whose waiting child was
  disposed after it published a settled status but before it released its
  transition guard, such as mid-reconstruct, stayed `Destructing`, and its
  next lifecycle call threw `StatusTransitionError` from `Destructing`. In both
  cases the container now rolls back to `Constructed` (#722).

- `FormVM.setModel(null)` called during approval settlement now throws to its
  caller and changes nothing, as in C# and Python (spec/20 §5.2). Before, the
  call returned and queued the `null`, whose replay then rejected the
  approval that had already persisted and been reported, and dropped later
  queued models (#721).

- `CompositeVM` and `GroupVM` with auto-construct-on-add construct a child
  added while the container is still `Constructing` (waiting on a background
  child) and wait for it before reaching `Constructed` (spec/02 §6, spec/06
  §5.1). The child walk joins such a child like a population child, so one
  that fails while the walk waits on it rolls the container back and its hook
  runs once. Before, the add skipped auto-construction until the container was
  `Constructed` and the walk used a snapshot taken before the add, so the
  container reached `Constructed` with the added child still `Destructed`.

- `CompositeVM` and `GroupVM` join the background children that factory
  population starts and never construct them again. A later child that fails
  while the container waits on an earlier one rolls the container back, and
  its construct hook runs once (spec/02 §6, LIFE-014). Before, the child walk
  restarted the failed child and ran its hook a second time.

- Aggregates, `CompositeVM`, `GroupVM`, and eager `HierarchicalVM` reach
  `Constructed` only after every child settles; aggregates, composites, and
  groups also wait for every child before `Destructed` (spec/02 §6, spec/08
  §2-§3). Before, with a `.background(true)` child, an aggregate
  reported `Constructed` while the child was still `Constructing`, and a
  composite or group threw `StatusTransitionError` from `construct()`.

- A container rolls back when a background child rolls back or is disposed.
  The composite's initial-current selector and the composite and group
  `onDestruct` callbacks run after the children settle. Children that settle
  synchronously keep the whole transition synchronous.

- A waiting container continues only after the child publishes its terminal
  status and releases its in-flight guard. A background VM therefore rejects a
  reentrant transition from an observer of its terminal status, as a
  synchronous VM does.

- When a container's deferred continuation fails, the container rolls back
  (VMX-049). Examples: a throwing `current` selector, or a synchronous sibling
  whose construct throws after a background child. The error follows the #1053
  rule in this list. On a shared `queueScheduler`, the outermost background
  `construct()` or `destruct()` in the flush throws it after the flush drains.
  Otherwise a foreground action throws it after the queued lifecycle actions
  have run. With a `queueScheduler` foreground, such as
  `RxDispatcher.default()`, that action runs at once. So the error throws
  inside the background work that settled the child. Before, rxjs reported the
  error as an unhandled subscriber error. A container whose children are all
  synchronous still throws from `construct()`.

- `FilteredCompositeVM.setPredicate` restores the previous predicate when the
  new one throws, so later source changes keep using the working predicate.

- `CompositeVM` and `GroupVM` `insert`/`removeAt`/`setAt` reject a
  `NaN` or fractional index with a `RangeError` before any change, like `move`.
  Before, `removeAt(NaN)` removed a child, then threw and left the membership
  transaction open, so every later mutation failed (spec/06 §4, spec/07 §4).

- `FormVM`'s default deep equality compares boxed `Number`, `Boolean`,
  `String`, and `BigInt` values by value (with `+0` equal to `-0` and `NaN`
  equal to `NaN`, as for primitives), so `setModel` no longer drops a change to
  one of them (spec/20 §4).

- `AsyncResourceVM` treats a loader result that is not a promise as a failed
  load: the state becomes `Error` and `load()` completes, instead of staying
  in `Loading` and rejecting with a `TypeError` (spec/23 §7, ARES-003). A
  non-native thenable is adopted, and one whose `then` throws fails the load.

- `PagedComposition` declares the `IPageable` capability, so
  `hasCapability(paged, "IPageable")` returns true, as for the other
  capability types (spec/14 §2.10).

- `ConfirmationDecoratorCommand.canExecute` re-checks disposal after the inner
  predicate, which may dispose the wrapper, as the other wrappers do
  (spec/04 §8.4).

- `TokenPagedComposition` stops auto-constructing page items once a hook
  disposes it or starts a newer operation (spec/21 §6).

- A disposed view model's `select` and `deselect` are silent no-ops and
  `canDeselect` returns false, so a disposed child no longer changes its live
  parent's selection (spec/02 §3).

- A disposed `DerivedProperty` rejects writes: `canSet` returns false and
  `setValue` raises instead of running the write-back action (spec/15 §4).

- A disposed `NotificationVM` ignores its internal resolution paths.

- A disposed `FilteredCompositeVM` ignores `setPredicate`, `setCurrent`, and
  the visible navigation methods, so it stays frozen as the disposal contract
  states (DISP-006).

- `ObservableDictionary`: the add index is captured before `keys1`/`keys2`
  update and the local event fires, so a key-view or local subscriber that adds
  another entry no longer shifts the first entry's reported hub index. If such
  a subscriber deletes an entry or clears the dictionary, the hub message
  reports the key pair's current index, or -1 when the key pair is gone (#733).

- `CompositeVM.removeAt`, `clear`, and `setAt` emit their collection events
  even when `onCurrentChanged` throws, then rethrow. Before, the committed
  change reached no observer.

- `ServicedObservableCollection.splice` resolves a fractional or `NaN` start
  like `Array.prototype.splice` before it reports the Remove index. Before, it
  could report `2.5` or `NaN`.

- `NullDialogService.present` returns the result of a modal that was already
  dismissed, because the first result wins. Before, it returned the
  cancellation result (spec/19 §3, DIA-012).

- A disposed `CompositeVM` or `GroupVM` no longer sends a `CollectionChangedMessage`
  on the hub when a batch it was disposed inside closes, or when a local
  `collectionChanged` subscriber disposes it (ADR-0142, COMP-045, GRP-012).

- `ConfirmationDecoratorCommand` no longer calls `confirm` when the inner
  command's `canExecute` predicate disposes the decorator (spec/04 §8.4).

- `own()` on a `ForwardingComponentVM` subclass registers the resource on the
  wrapped component. The resource is released, in LIFO order with the wrapped
  component's other resources, when that component is disposed through any
  decorator or directly, and at once if it is already disposed. Before, the
  decorator kept the resource and never released it, even when it was
  registered after disposal (`FWD-005`, ADR-0151, spec 3.30.0) (#650).

- A decorator that wraps a component not derived from `ComponentVMBase` throws
  a `TypeError` from `own()`. The error message, which container membership
  also uses, now names both uses.

- A nested structural call during a `GroupVM` or `CompositeVM` publication is
  refused. Every structural mutator (`add`, `insert`, index replacement, `remove`,
  `removeAt`, `clear`, `move`) holds the membership transaction through its
  publication, and a call on the same container from a `collectionChanged`
  subscriber fails with "Container membership transaction is already in progress"
  before it changes anything. Before, the group's `remove`, `removeAt`, `clear` and
  `move`, and the composite's `move`, let the nested change through, so the hub
  received it ahead of the outer change. A batch's `Reset` is raised under the
  transaction too, and waits for an open transaction to end (ADR-0264, ADR-0266,
  #1915, `GRP-018`, `COMP-055`).

- A modeled leaf publishes `modeledHint` once when a nested assignment keeps the committed hint. The setter compares with the last hint published, not with the outer call's committed hint (ADR-0396, #2737).

- `attachMany` rejects a resent parked item once when its key or parent-key selector fails, in the classify phase and in the index phase. Before, the parked copy and the incoming copy each got a `SelectorFailed` rejection (`HIER-029`, ADR-0281, #2739).

- `DecoratorCommand.blockedReason`, `ConfirmationDecoratorCommand.blockedReason` and `CompositeCommand.blockedReason` return `null` when a reason read disposes the wrapper. Before, they returned that reason (spec 04 §8.4, #2552, #2740).

- A `CompositeVM` or `GroupVM` batch `Reset` that waited for a membership transaction, and whose publication failed after the operation that ended the transaction failed, is now reported through rxjs `config.onUnhandledError`. The operation's own error is still the one thrown. Before, the publication failure, such as a hub `send` that throws, was dropped (spec 06 §4.1, spec 07 §5, ADR-0408, `COMP-066`, `GRP-019`, #2592).

- `attachMany` rejects a repeated incoming instance once when a key selector fails while the existing tree is indexed. Before, each copy of the instance got a `SelectorFailed` rejection; the classify phase already rejected it once (`HIER-029`, ADR-0281 rule 2, #2983).

- `NotificationVM.opacity` stays within [0.0, 1.0], and `remainingMs` stays
  within \[0, `lifespanMs`\] (ADR-0262, spec/16 §6, #1860). Before, a scheduler
  clock that read before the start instant gave an `opacity` above 1.0.

### Documentation

- The Vue recipe's `useVm` notifies watchers once per hub message. Before, a
  replacement or scalar change ran a synchronous `watch` or `watchEffect`
  twice. It binds the raw view-model and hub, so a view-model held in `ref()`,
  `reactive()` or `data()` works. It requires `setup()` or an effect scope,
  releases its subscription when that scope stops, and subscribes just before
  the first render, so a server render leaves no subscription (#651).
- The ModalVM page shows an N-way choice recipe (#619).

### Internal

- `ComponentVMBase` runs `construct()`, `destruct()` and the synchronous phases
  of `reconstruct()` through one lifecycle runner. The scheduler-recovery layer,
  the parent-transfer units and the `FormVM` clone diagnostics and structural
  equality moved to internal modules under `src/components/` and `src/forms/`.
  Behavior, spec text and the public API do not change (#1886).
- The source and unit-test files whose names spelled `Vm` now spell `VM`, for
  example `formVM.ts` and `groupVM.test.ts`, and so do their declaration chunks
  (`formVM-<hash>.d.ts`). The public API and the package exports do not change
  (#1893).

## [3.30.0] — 2026-10-16

First version published to npm. Earlier versions were source-only releases;
this package contains every change listed below for them.

### Changed

- An awaited `executeAsync()` on `ConfirmationDecoratorCommand` now completes
  when an asynchronous inner command (an `IAsyncCommand`, or a nested
  confirmation wrapper) finishes, not when it starts. After a true confirmation
  the decorator invokes the inner exactly once through its awaitable entry
  point, and an inner failure reaches the awaiter instead of the inner's
  `errors`. The fire-and-forget `execute()` still starts an asynchronous inner
  through the inner's own `execute()`, so its failures stay on the inner's
  `errors`; the decorator's `errors` carries only confirmation failures and
  synchronous-inner failures. The decorator adds no admission, cancellation, or
  ownership of the inner (`CMDD-014..017`, ADR-0145, spec 3.29.0) (#355).
- The `execute()` doc comment no longer claims that the void method returns a
  promise (#355).

## [3.29.0] — unreleased source version

### Changed

- `FormVM` model updates are failure-atomic. `setModel` and deny run the
  equality comparison, the validators, and (for deny) the snapshotter on the
  candidate before changing anything; if one throws, the error reaches the
  caller and the model, snapshot, errors, dirty and valid state, and command
  state are unchanged, with no notification. A failure is never turned into a
  validation error. A validator that reads the form's model sees the previous
  model; it receives the candidate as its argument. If a validator disposes the
  form or makes another edit, the interrupted update commits nothing and the
  newest edit stands, while edits from other threads still wait for an update in
  progress (`FORM-035..038`, ADR-0144, spec 3.28.0) (#337).

## [3.28.0] — unreleased source version

### Changed

- `FormVM` admits one approval at a time. While an approval is in flight,
  `approveCommand.canExecute()` is false and any other approve call through
  `approveAsync()` or `approveCommand.execute()` does nothing: it does not call
  the persister, change state, raise, or emit on `onApproved` or
  `approveErrors`. Admission marks the approval in flight and captures the model
  before raising `approveCommand.canExecuteChanged` once; settlement clears the
  mark first, then publishes `errorsChanged` if needed, one can-execute
  notification, and the outcome, so an approval started by an outcome observer
  is admitted. `setModel` and deny are not blocked. A double-executed save now
  persists once; to save again after an in-flight approval, await it and approve
  again (`FORM-031..034`, ADR-0143, spec 3.27.0) (#327).

## [3.27.0] — unreleased source version

### Changed

- `CompositeVM` and `GroupVM` publish each local collection change to their
  message hub as a `CollectionChangedMessage` sent by the container, after the
  local `collectionChanged` event. A batch publishes one `Reset` when its
  outermost scope completes after a change, an ownership transfer publishes the
  old container's `remove` before the new container's `add`, and a rejected or
  rolled-back mutation, a disposed container, or a `ForwardingCompositeVM`
  publishes nothing. Hub transactions defer the messages like any other send.
  Hub-only observers, including the React adapter's `useVmx` stores, now see
  membership changes (`COMP-042..045`, `GRP-012..013`, ADR-0142, spec 3.26.0)
  (#579).

## [3.26.0] — unreleased source version

### Fixed

- `TokenPagedComposition` refresh keeps `items` and `currentToken` describing
  one loaded prefix. A refreshed first page that matches a longer accumulator
  keeps the prior continuation, so the next `loadMoreCommand` no longer
  refetches and duplicates page two. A matching page as long as the accumulator
  adopts the refreshed token, and an empty or terminal first page shorter than
  the accumulator replaces it (`COL-065`, ADR-0136, spec 3.25.0) (#326).

## [3.25.0] — unreleased source version

### Fixed

- Disposed `CompositeCommand`, `DecoratorCommand`, and
  `ConfirmationDecoratorCommand` are now inert: `canExecute()` is false and
  `execute()` runs no inner command, predicate, pre/post action, or confirmation.
  Disposal observed during execution stops further inner work while an admitted
  pre/post pair stays balanced, and a confirmation that resolves after disposal
  runs nothing and emits nothing (`CMDD-011..013`, ADR-0134).
- `PagedComposition` materializes a direct one-shot iterator source, such as a
  generator object, once at construction, as Python does, so `items`, `count`,
  and `pageCount` stay coherent in any read order. Arrays, `ObservableList`,
  other repeatable iterables, and factories stay live; a throwing one-shot
  source fails construction without leaving subscriptions behind (#352).
- `FormVM`'s default equality treats two invalid `Date` values as equal, so a
  model holding an invalid `Date` no longer starts dirty against its
  `structuredClone` snapshot and stays clean through strict approval, deny, and
  reset. The FormVM guide lists the supported equality domain (#353).
- `FormVM`'s default equality compares `Error` values by what
  `structuredClone` keeps: the error kind named by `name`, the own `message`,
  and the own `cause`, recursively. Errors with different messages or causes
  now make the form dirty, and a model holding a custom error subclass or an
  `AggregateError` starts clean against its snapshot. Stacks, custom
  properties, and subclass identity are not compared (ADR-0135, #353).

## [3.24.1] — unreleased source version

### Fixed

- `FormVM` treats every validation field name as data. Validator and error maps
  are null-prototype records, so `__proto__`, `constructor`, `toString`,
  `hasOwnProperty`, and the empty string register, report, clear, deduplicate,
  and gate approval like any other field; `fieldError()` never returns an
  inherited member, and `errors` snapshots keep every key as an own property.
  The builder's `validator("__proto__", …)` now registers a validator instead of
  replacing the internal map's prototype (#331).
- `ObservableList.insert()`, `removeAt()`, and `replace()` reject `NaN`,
  ±`Infinity`, and fractional indices with `RangeError` before any mutation,
  lookup, or notification (#335).
- `DerivedProperty` now signals its silent first value, and every later change,
  through an internal, non-enumerable seam that `@thekaveh/vmx-react` observes,
  so a binding mounted before the first value renders it as soon as it arrives.
  The seam is not part of the public type or the specified surface;
  `valueChanged` and its DPROP-009 trace are unchanged (#415).

### Documentation

- The Vue and Solid integration recipes now republish a view model whose
  `PropertyChangedMessage` reports the current value, run save through the
  supplied command instead of selecting the view model, and leave the view
  model's lifecycle to its owner. Both guides embed files that the new
  `examples/typescript/integration-recipes` fixture type-checks and tests in CI
  against pinned Vue and Solid versions (#342).
- The Svelte store recipe re-reads the view model on every connection, so a
  change made before the first subscriber or between reconnections is not
  served stale. It shares one hub subscription across subscribers, and a
  failed setup releases its listener and surfaces the error. A new Svelte 5
  runes component returns its `$effect` cleanup and follows changed `vm` and
  `hub` inputs. Both run in the integration-recipes fixture against pinned
  `svelte` 5.57.1 (#343).

## [3.24.0] — source version of 2026-07-25, not tagged

### Added

- A tree-shakeable `@thekaveh/vmx/testing` subpath now provides recordable
  hubs, immediate/manual dispatchers, semantic property and collection
  recorders, configurable sync/async command doubles, and a real-FormVM harness
  without a Vitest/Jest dependency (#84).
- A tree-shakeable `@thekaveh/vmx/devtools` subpath now provides a
  transport-neutral hub observer and optional Redux DevTools adapter with
  explicit snapshots, privacy controls, sampling/throttling, bounded
  sanitization, deterministic disposal, and no replay promise (#96).
- `DiscriminatorVM` now exposes `modalDepth` and `clearModals()` for explicit
  modal-history ownership (`DISC-007/008`, ADR-0128).

### Changed

- A public non-modal `setActiveKey` releases every saved modal frame, including
  for a same-key notification no-op, while modal close preserves nested LIFO
  restoration (`DISC-009`, ADR-0128).

### Fixed

- `AsyncRelayCommand` now rejects re-entrant or disposal-invalidated predicate
  admission and preserves the first cancellation channel when command and
  caller cancellation race.
- Relay-command predicate disposal now invalidates both ordinary and
  parameterized execution admission.
- A taskless async command is now a true no-op and does not emit transient
  execution-state notifications.
- The locked ESLint dependency graph now uses `brace-expansion` 5.0.8, removing
  the unbounded-expansion denial-of-service advisory.

## [3.23.1] — source version of 2026-07-23, not tagged

### Changed

- CI now enforces calibrated library coverage floors of 85% statements, 78%
  branches, 85% functions, and 88% lines.
- The React Notes Showcase now verifies React 19, Vite 8, and ESLint 10. The
  library uses ESLint 10 while retaining TypeScript 5.9 until the current
  `@typescript-eslint` peer range supports TypeScript 7.

### Fixed

- Hierarchy child factories now validate their complete snapshot before
  assigning parents, rejecting duplicate, cyclic, or already-parented nodes
  atomically and preserving retryability (HIER-031, ADR-0127).

- Valid factory hydration now clears prewarmed descendant path caches, and
  same-receiver structural re-entry rejects without mutation or messages
  (HIER-031/032, ADR-0127).

- Re-entrant disposal now defers terminal cleanup until the admitted lifecycle
  hook returns, preserving the hook's causal failure (LIFE-015, ADR-0126).

- The published runtime floor is now Node 20.5.0, the first Node 20 release
  with the `Symbol.dispose` protocol used by `BatchUpdateHandle`; CI exercises
  the built artifact on that exact version.

- Lazy aggregate reconstruction now reserves every proposed child from
  validation through disposal, assignment, and parent commit, preventing two
  concurrent aggregates or a re-entrant disposal hook from retaining the same
  slot. A factory that returns any currently owned slot is rejected before
  mutation.

- Pre-owned and multiply decorated components now retain one canonical,
  transferable container identity (FWD-004, ADR-0124).

- Async-resource replacement cleanup can synchronously start a newer reload
  without the superseded completion publishing another state notification.

- Repository DOM tests now use jsdom 29 without the deprecated
  `whatwg-encoding` transitive dependency.

- Composite and group disposal now closes child admission before taking the
  cascade snapshot. Membership transactions now isolate hooks, population,
  replacement rollback, and selection; re-entrant structure changes reject,
  post-construction commits recheck destination disposal, and lifecycle
  compensation failures are surfaced with the initiating error.

- CI and published-consumer verification retain the Node 20 line while adding
  Node 24 LTS and Node 26 Current coverage.

- Packed npm artifacts now include the repository's byte-identical Apache-2.0
  `LICENSE` and `NOTICE` files.

- Token pagination now treats reentrant disposal during page comparison,
  child construction, or reset notification as terminal without committing
  losing state or publishing later notifications.

- `ServicedObservableCollection.splice` now distinguishes an omitted
  `deleteCount` from explicit `undefined`, matching native array removal and
  insertion semantics (ADR-0115).

- `PagedComposition` now rejects non-finite or fractional page sizes and indexes
  before mutation or notification while retaining zero clamping for negative
  integers (COL-016, ADR-0114).

- `FormVM` structural equality now compares binary buffers and views by concrete
  constructor and visible bytes, so `ArrayBuffer`/`DataView` edits are no longer
  suppressed as equal empty-enumerable objects (FORM-003, ADR-0113).

- Common VM options factories now retain each independently supplied service
  through the builder's combined services validation (BLD-006, ADR-0112).

- `ObservableDictionary` now preserves native `Map` equality independently on
  both key axes, so differently typed primitives and distinct object or symbol
  identities cannot collide through string coercion (COL-010, ADR-0111).

## [3.23.0] — source version of 2026-07-14, not tagged

Implements `spec-v3.22.0` with 395/395 library conformance IDs covered.

### Fixed

- Terminal disposal now attempts every child and all base teardown before
  rethrowing the first failure, so one faulty child or subclass hook cannot
  strand siblings, commands, resources, or streams (LIFE-013, ADR-0108).

## [3.22.0] — source version of 2026-07-14, not tagged

Implements `spec-v3.21.0` with 395/395 library conformance IDs covered.

### Changed

- Components now have one authoritative owning parent. Mutable composite and
  group attachment transfers ownership atomically; fixed aggregate slots reject
  transfers, duplicate identities, and ownership cycles (COMP-038..041,
  ADR-0107).

### Fixed

- Form reset publication now defers model edits requested by validation
  observers until `onApproved` has observed the pristine committed state.
- Hierarchy cache invalidation now detaches discarded children so retained
  nodes have a truthful parent and can be attached again.
- A newer token-page refresh now supersedes an older in-flight load, preventing
  stale results from being appended after the refreshed first page.
- `FormVM` now completes admitted synchronous assignment, reset, revert, and
  error-publication work before reentrant disposal tears down its RxJS signals.
- `NotificationHub` serializes reentrant pending snapshots in mutation order
  and gives late subscribers one current snapshot without queued history.

## [3.21.1] — source version of 2026-07-14, not tagged

Implements `spec-v3.20.1` with 391/391 library conformance IDs covered.

### Fixed

- `AsyncRelayCommand.executeAsync` now detaches an external `AbortSignal`
  listener after success, fault, or disposal-driven cancellation.
- `HierarchicalVM.addChild` rejects cycles and atomically transfers an attached
  child (HIER-018, ADR-0105).
- `ForwardingCompositeVM` delegates hub, parent selection, snapshots,
  membership subscriptions, and moves in addition to the existing surface.

## [3.21.0] — source version of 2026-07-12, not tagged

Continues to implement `spec-v3.20.0` with 391/391 library conformance IDs.

### Added

- `@thekaveh/vmx/conformance` provides the versioned consumer adapter schema,
  strict validation, ordered factory runner, structural state and exact message
  assertions, path-addressed diagnostics, and deterministic teardown (ADR-0102).
- `adaptCommandTruthTableFixture` proves the runner against every unchanged VMx
  command truth-table row without replacing CMD-007.

### Changed

- Isolated ESM, CommonJS, and declaration outputs keep Ajv and runner APIs out
  of the root package entry.
- Release CI validates an explicit package-content allowlist and clean ESM,
  CommonJS, NodeNext, notifications, and conformance consumers before publish;
  it supports a one-time token bootstrap followed by npm trusted publishing,
  public-registry polling, provenance verification, and GitHub release notes.

## [3.20.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.20.0` and keeps TypeScript at full library parity: 391/391
conformance IDs covered.

### Added

- `AsyncResourceVM<T>` models one cancellable async value with immutable
  Idle/Loading/Ready/Error state and load, reload, and cancel commands
  (`ARES-001..011`, ADR-0100).

### Changed

- Latest-start-wins admission rejects stale completion, optional retention
  keeps the accepted value visible, and acquisition-based cleanup releases
  discarded, replaced, stale, and terminal values exactly once.

## [3.19.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.19.0` and keeps TypeScript at full library parity: 380/380
conformance IDs covered.

### Added

- `SearchableStateOptions<T>.sourceChanges` refreshes the current term after
  source mutations (`SRCH-001..007`, ADR-0099).

### Changed

- Source pulses bypass without resetting term debounce, preserve upstream batch
  boundaries and value-equal emissions, isolate signal failure/completion, and
  cancel only the helper-owned subscription on disposal. The VMX-093
  snapshot-only warning is removed.

## [3.18.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.18.0` and keeps TypeScript at full library parity: 373/373
conformance IDs covered.

### Added

- `ObservableMembershipSource<T>` and `AggregateChangeStream<T>` follow
  committed membership in composites, groups, and both serviced collection
  families while reporting `Initial`, `Membership`, `Item`, or `Batch`
  provenance (`AGCH-001..010`, ADR-0098).
- `forComponents` selects standard component property changes; the general
  selector can observe nested local state.

### Changed

- Duplicate occurrences of the same object identity share one selected
  subscription; distinct identities each have their own. Explicit nested
  batches coalesce aggregate output, and idempotent disposal detaches only
  aggregate-owned subscriptions without owning source items.

## [3.17.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.17.0` and keeps TypeScript at full library parity: 363/363
conformance IDs covered.

### Added

- `KeyedServicedObservableCollection<TKey, TItem>` adds captured-key `get`,
  `has`, `upsert`, and `delete` operations while retaining ordered serviced
  collection and array conveniences (`COL-056..064`, ADR-0097).
- Duplicate-key validation and final-result preflight make `splice`,
  `replaceAll`, and indexed rekeying atomic.

### Changed

- Key lookup and present-key upsert use the captured-key index; item lifecycle
  remains caller-owned and external transactions still defer only hub delivery.

## [3.16.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.16.0` and keeps TypeScript at full library parity: 354/354
conformance IDs covered.

### Added

- `ServicedObservableCollection<T>` adds first-match `remove`, strict
  `removeAt`, named `replace`, snapshot-based `replaceAll`, and atomic `move`
  while retaining `setAt`, splice, and array conveniences (`COL-048..055`,
  ADR-0096).
- Collection-change messages retain `index` and add precise `oldIndex` /
  `newIndex` positions, including one Move delivered locally before the
  optional hub sees the final state.

### Changed

- Empty clear, empty-to-empty replacement, and same-index move no-ops are
  notification-free; serviced mutations never acquire item lifecycle ownership.

## [3.15.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.15.0` and keeps TypeScript at full library parity: 346/346
conformance IDs covered.

### Added

- `subscribeValue(...)` observes selected state from one fixed VM through its
  hub, supports `Object.is` or custom equality and optional immediate delivery,
  reports current/previous values, and returns an RxJS `Subscription` teardown
  handle. Re-entrant ordering, batching, disposal, and subscriber failure
  behavior follow the existing hub contract (`SUBV-001..004`, ADR-0095).

## [3.14.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.14.0` and keeps TypeScript at full library parity: 342/342
conformance IDs covered.

### Added

- `isPropertyChanged`, `isCollectionChanged`, and
  `isConstructionStatusChanged` classify existing raw messages with exact
  optional constraints and filter-safe type narrowing. A generic property sender
  is inferred only from a checked sender; collection payloads remain `unknown`
  because source identity cannot prove the independently constructed item type.
  Explicitly present `undefined` constraints compare exactly. The predicates
  compose with `Array.filter`, RxJS `filter`, and the existing higher-level
  message helpers without changing message semantics (ADR-0094).

## [3.13.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.13.0` and keeps TypeScript at full library parity: 342/342
conformance IDs covered.

### Added

- Writable, read-only, and forwarding modeled components expose
  `republishModel()`, which retains model and hint state, skips assignment,
  hinter, and callback work, and emits one ordinary `"model"` hub/local pair
  (`CVM-010`, ADR-0093).

## [3.12.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.12.0` and keeps TypeScript at full library parity: 341/341
conformance IDs covered.

### Changed

- `FormVM.setModel` now uses its configured/default structural equality to
  suppress a no-op candidate, then publishes exactly one model
  `PropertyChangedMessage` after model, validation, and approve-command state
  settle (`FORM-030`, ADR-0092).
- Compatibility: unequal edits are now visible on the configured hub, while a
  distinct equality-equal candidate is retained silently instead of replacing
  the live model and rerunning validators.

## [3.11.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.11.0` and keeps TypeScript at full library parity: 340/340
conformance IDs covered.

### Changed

- Modeled component and `FormVM.setModel` assignment return before equality,
  retained-state, hinting, validation, command-state, callback, or notification
  work after disposal (`DISP-014`, ADR-0091).

## [3.10.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.10.0` and keeps TypeScript at full library parity: 339/339
conformance IDs covered.

### Added

- `IComponentVM.hub` exposes the injected shared hub read-only.
- `ComponentVMBase.own(...)` registers functions, disposables, or subscriptions
  for exactly-once LIFO terminal cleanup (`DISP-007..013`).

## [3.9.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.9.0` and keeps TypeScript at full library parity: 332/332
conformance IDs covered.

### Added

- `ObservableList.replaceAll(...)` snapshots iterable input and emits one Reset
  plus cardinality-dependent `Count` (`COL-040..047`).

## [3.8.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.8.0` and keeps TypeScript at full library parity: 324/324
conformance IDs covered.

### Added

- `attachMany(...)` with consumer key selectors, stable fixpoint resolution,
  non-replacing deduplication, park/reject orphan policy, structured rejection
  results, and root-owned disposal cleanup (`HIER-023..030`).

## [3.7.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.7.0` and keeps TypeScript at full library parity: 316/316
conformance IDs covered.

### Added

- Immutable-builder `resetOnApproved(...)` for declarative post-persist reset,
  including independent snapshots, revalidation, deterministic race semantics,
  and existing approval error routing (`FORM-024..029`).

## [3.6.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.6.0` and keeps TypeScript at full library parity: 310/310
conformance IDs covered.

### Added

- `raiseCanExecuteChanged()` on `RelayCommand`, `RelayCommandOf`, and
  `AsyncRelayCommand`, including exact live, repeated, trigger-additive,
  in-flight, and post-dispose behavior (`CMD-014..019`).

### Fixed

- Default `FormVM` snapshot failures now name the construction, approve, or
  deny/revert phase; safely identify the first failing top-level field when
  possible; preserve the native error as `cause`; and point to the paired
  `snapshotter`/`equals` escape hatch. Custom snapshotter errors remain
  unchanged (#102).

## [3.5.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.5.0` and keeps TypeScript at full library parity: 304/304
conformance IDs covered.

### Added

- Shared `IVmCollection<VM>` and selection-specific
  `ISelectableVmCollection<VM>` capabilities.
- Atomic identity-preserving `move(fromIndex, toIndex)` and a `"move"`
  collection event (`COL-032..039`).
- The React collection adapter now accepts both groups and composites without
  casts.

## [3.4.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.4.0` and keeps TypeScript at full library parity: 296/296
conformance IDs covered.

### Added

- Cross-cutting disposal conformance for lifecycle owners, commands, hubs,
  interaction owners, reactive helpers, and collection/projection helpers
  (`DISP-001..006`).
- A public disposal-surface inventory documenting completion, owned teardown,
  post-dispose behavior, and second-call behavior.

## [3.3.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.3.0` and keeps TypeScript at full library parity: 290/290
conformance IDs covered.

### Added

- Protected `_notifyPropertyChanged` for emitting one hub
  `PropertyChangedMessage` followed by one local property-change notification
  (`CVM-007..009`).

### Changed

- Component, modeled-component, composite, aggregate, and flagship Notes
  Showcase setters now use the shared helper after equality checks and
  assignment.

## [3.2.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.2.0` and keeps TypeScript at full library parity: 287/287
conformance IDs covered.

### Added

- `ITransactionalMessageHub` and `hub.batch(callback)` for nested, lossless
  FIFO transactions (`HUB-008..013`).
- Iterative re-entrant delivery and a development publish-cycle diagnostic
  that reports involved message types.

### Changed

- `NullMessageHub` executes transaction callbacks while continuing to publish
  nothing.

## [3.1.0] — source version of 2026-07-01, not tagged

Implements `spec-v3.1.0` and keeps TypeScript at full library parity: 281/281
conformance IDs covered.

### Added

- `RelayCommand` / `RelayCommandOf` disposed-state inertness (`CMD-013`).
- `TokenPagedComposition`, filtered/scored composite views, declarative
  `FormVM` validation, VM-backed modal presentation, hierarchical child-cache
  invalidation, and `DiscriminatorVM`.

### Changed

- Clarified serviced collection ownership and per-instance property-change
  surfaces in docs/spec comments.
- Pinned common options-factory conformance (`BLD-006`) and group-child
  non-selection semantics (`GRP-011`).

### Fixed

- `AsyncRelayCommand` is now inert after disposal, and fire-and-forget
  cancellation no longer emits on `errors` when `throwOnCancel()` is set.
- `AsyncRelayCommand` no longer suppresses non-cancellation task faults merely
  because `cancel()` was requested.
- `TokenPagedComposition` skips in-flight load/refresh mutation and notifications
  if it is disposed before the fetch completes.
- Group children no longer report enabled child selection into a group.
- Removed the ineffective `MessageHub` subscriber-error diagnostic constructor
  hook; RxJS reports subscriber throws through `config.onUnhandledError`.

## [3.0.0] — source version of 2026-06-28, not tagged

The **v3 framework overhaul** — a breaking release that hardens the
lifecycle/dispose concurrency path and reconciles the public surface across
flavors. Implements `spec-v3.0.0`. See ADRs 0047–0058 and
`docs/audit/2026-06-27-vmx-merged-critique.md`.

### Added

- Positional-options construction for the common VMs — a static `create(options)`
  factory alongside the unchanged fluent builders, taking an options object:
  `ComponentVM.create({ … })`, `ComponentVMOf.create({ … })`,
  `CompositeVM.create({ … })`, `GroupVM.create({ … })` (with exported
  `ComponentVMOptions` / `ComponentVMOfOptions<M>` / `CompositeVMOptions<VM>` /
  `GroupVMOptions<VM>` types). Delegates to the builder, so required-field
  validation (`BuilderValidationError`) and the resulting VM are identical to the
  fluent path (ADR-0055; VMX-020).
- `AsyncRelayCommand` — an additive async command that flows an `AbortSignal` into
  a long-running task and adds a `cancel()` method, closing the cancellation gap
  the synchronous `RelayCommand` had. Cancellation is non-throwing to the caller by
  default with an opt-in throwing mode; fire-and-forget task faults route to an
  `errors` observable. `RelayCommand` is unchanged (ADR-0056; CMD-012; VMX-052).
- `FormVM` surfaces approve-path persister failures on a new `approveErrors`
  observable instead of swallowing them; `isDirty` uses an injectable structural
  equality (the default is a deep-equal, not `JSON.stringify`) and the default
  snapshot is a `structuredClone` deep value-copy (ADR-0048; FORM-015).

### Changed

- **BREAKING (v3.0.0):** the untyped `senderObject` field is **renamed to the
  canonical `sender`** on every message — the base `IMessage` and
  `ConstructionStatusChangedMessage`, `CollectionChangedMessage`,
  `PropertyChangedMessage`, `TreeStructureChangedMessage`, `FormRevertedMessage`.
  This restores ADR-0006 cross-flavor parity with the `sender`/`Sender` field
  documented by C#/Python/Swift (ADR-0054, VMX-016/083). The base
  `IMessage.sender` is typed `unknown`; `ITypedMessage<TSender>` /
  `PropertyChangedMessage<TSender>` narrow it to `TSender`. Migration: replace
  `msg.senderObject` with `msg.sender` (identical instance, now typed).
- **BREAKING:** `ConfirmationDecoratorCommand.execute()` (synchronous
  fire-and-forget) now surfaces a rejecting `confirm` delegate or a throwing inner
  command on a new `errors` observable instead of swallowing them; the awaitable
  `executeAsync()` keeps its throw behavior (ADR-0049; CMDD-010).
  `ModeledCrudCommands` update/delete `canExecute` is now reactive to
  current-selection change so bound buttons refresh (ADR-0049; VMX-011).
- Relicensed from MIT to **Apache-2.0** (ADR-0043). Effective from this point
  forward; the already-published 2.6.0 artifact remains MIT-licensed.

### Fixed

- **Lifecycle/dispose concurrency cluster (ADR-0047):** status transitions are
  atomic and dispose-safe behind a per-VM guard; background lifecycle completions
  marshal their terminal emission onto the foreground dispatcher; a post-dispose
  `isCurrent` change is a silent no-op; and a throwing `onConstruct`/`onDestruct`
  hook rolls `status` back to the prior settled state (LIFE-008, the new LIFE-014).

## [2.6.0] — 2026-06-13

Implements `spec-v2.6.0`. Adds two declarative selection hooks to the
composite builders, plus four ADRs capturing absorption-audit decisions.

### Added

- `CompositeVMBuilder<VM>.current(selector)` — declarative initial-current
  selector (ADR-0042, COMP-025).
- `CompositeVMBuilder<VM>.onCurrentChanged(callback)` — synchronous
  post-change selection callback (ADR-0042, COMP-026).
- Same hooks on the modeled `CompositeVMOfBuilder<M, VM>`.

### Documentation

- ADR-0039 — `INotifyPropertyChanging` not supported (teaching).
- ADR-0040 — `IProperty<T>` reactive backing-field not adopted (teaching).
- ADR-0041 — Single disposable lifecycle, no two-tier bags (teaching).
- ADR-0042 — `CompositeVMBuilder.current` + `onCurrentChanged` (behavior change).

## [2.5.0] — source version of 2026-06-10, not tagged

Implements `spec-v2.5.0` (ADR-0037).

### Changed

- **Hub `PropertyChangedMessage` names are camelCase everywhere** per the TS
  idiom (spec/04 §4, ADR-0037): `"model"`, `"modeledHint"`, `"current"`,
  `"component1".."component6"` — previously these emitted PascalCase while
  `FormVM`/`HierarchicalVM` emitted camelCase. Subscribers filtering on
  `"Model"`, `"Current"`, `"IsCurrent"`, or `"ComponentN"` must update
  their strings.
- `NullDialogService` now has a private constructor — consume the
  `INSTANCE` singleton, matching every other null variant and C#.

### Fixed

- `FormVM`'s `approveCommand` and `ConfirmationDecoratorCommand.execute()`
  no longer turn a rejecting persister/confirm delegate into a fatal
  unhandled rejection on Node ≥ 15.
- `CompositeVMBase.clear()` routes through the current-selection setter; the
  old current child no longer keeps `isCurrent === true` with no
  notification.
- `PagedComposition` subscribes `itemReplaced`; `replace()` on the current
  page refreshes `items`.
- `ObservableList.clear()` emits `propertyChanged("Count")` after `reset`
  when the count changed (spec/21 §3.3).
- `GroupVM` construct/destruct iterate a snapshot so a child lifecycle hook
  that mutates the group cannot skip siblings.
- A background construct/destruct racing `dispose()` could resurrect the
  VM and publish post-dispose status messages; `Disposed` is now terminal
  in `_setStatus` and the scheduled work (spec/02 invariant 3).
- `RxDispatcher.default()`'s doc no longer inverts the rxjs scheduler
  semantics (queueScheduler is a synchronous trampoline; asapScheduler is
  a Promise microtask).
- `FormVM` no longer advances its snapshot when `dispose()` runs during
  the persister await (rxjs silently swallowed the emissions, masking the
  state mutation), and `onApproved` now emits the value that was actually
  persisted rather than the live model (parity with C#'s captured
  payload). The deny path is likewise a no-op after `dispose()`, and
  `approveAsync()` on a disposed form no longer invokes the persister.
- `ObservableList.insert` throws `RangeError` for out-of-bounds indexes
  (matching `removeAt`/`replace`) — `splice` silently normalized/clamped
  while the `itemAdded` payload carried the raw index (spec/21 §3.2).
  `CompositeVM.insert` and `GroupVM.insert` get the same bounds check
  (catalogued in ADR-0009).
- `ServicedObservableCollection.splice(0, 0)` no longer emits a `Reset` for
  a mutation that never happened (spec/21 §2.4).
- Post-2.4.0 maintenance backfill: `AggregateVM6` walk/dispose drift and the
  missing `DictionaryEntry` export.

### Added

- `FORM-014` conformance coverage: a disposed `FormVM` is inert — approve
  never invokes the persister, deny does not revert (ADR-0038; pins the
  guards shipped earlier in this release).

- `HierarchicalVM.reparentChild` rejects self- and ancestor-reparenting
  with `Error` instead of silently corrupting the tree (HIER-018).

- `NotificationHub.dispose()` — resolves in-flight waiters with `Pending`,
  completes `pending`, refuses new enqueues, idempotent (NOTIF-017).

- Typed-arity `DerivedProperty` factories `fromOne`..`fromFive` plus the
  `fromMany` alias (ADR-0035 §2 DP2 always claimed TS had them; it never
  did — the recorded three-flavor parity decision is now true).

- Idempotent `dispose()` on `DecoratorCommand`,
  `ConfirmationDecoratorCommand`, and `CompositeCommand` (teardown
  symmetry with the C# IDisposable surface; the decorators own no
  subscriptions).

## [2.4.0] — 2026-06-02

Implements spec v2.4.0 — umbrella publication-readiness + Swift flavor
sibling + example-app theming scenario contract + test-coverage backfill
(ADR-0036). One published-name change (see Changed below); no behaviour
changes to existing TS APIs.

### Changed

- **npm package renamed from `vmx` to `@thekaveh/vmx`** (the unscoped
  `vmx` name was unavailable on the public npm registry). Install
  command becomes `npm install @thekaveh/vmx rxjs`; imports become
  `import { ... } from "@thekaveh/vmx"`. The opt-in notifications
  sub-path is now `@thekaveh/vmx/notifications`. Source-compatible: no
  symbol changes. See ADR-0036 §2.A.

### Added

- **ThemeVM scenario contract** (example apps): the v2.4.0
  `spec-v2.4.0` cycle defines a normative shape for example-app
  theming (`ThemeModel` + `ThemeVM extends ComponentVMOf<ThemeModel>` +
  per-framework `ThemeAdapter`) built from the existing core
  primitives (`ComponentVMOf<M>`, `DerivedProperty<TValue>`,
  `RelayCommand`, `MessageHub`). No new core types are introduced;
  the contract is implemented by the React Notes-Showcase flagship
  under `examples/typescript/react/notes-showcase/`. See
  `spec/proposals/2026-06-02-theme-vm-scenario.md` + ADR-0036 §2.C.

### Fixed

- **Example-app edge-case coverage backfill.** The React Notes-Showcase
  flagship gained dedicated tests for the filter / search / paging
  interaction matrix, capability-aware action-bar gating, and FormVM
  approve/deny edge cases that were previously implicit. No production
  code changed; tests only.

### Conformance

- 5 new IDs (`THEME-001..005`); running total goes from 227 to **232**.
  The TS flavor implements `THEME-001..005` as part of the React
  Notes-Showcase flagship's conformance suite (the contract is
  scenario-level, not a core library addition).

### Min spec version

- 2.4.0 (previously 2.3.0).

## [2.3.0] — 2026-05-31

Implements spec v2.3.0 — builder pattern audit follow-through (ADR-0035).
Purely additive at the surface level. The C# / Python flavors gain
validation parity with TS's existing Children-at-`build()` behaviour.

### Fixed

- **D1 — Browser-safe dist.** `src/lifecycle/transitionValidator.ts` no
  longer imports `node:fs` / `node:path` / `node:url` at module load. The
  `lifecycle-transitions.json` fixture is now consumed via a static
  TypeScript JSON import and bundled into both ESM and CJS dist artifacts
  by tsup/esbuild. Browsers using Vite, Webpack, esbuild, Rollup, Bun, and
  Tauri webviews can load `vmx` directly with no node-builtin stubs.

### Changed

- **D2 — `rxjs` moved to `peerDependencies`.** Previously declared as a
  hard dependency; consumers using pnpm strict isolation (default for new
  Vite/SvelteKit projects) hit resolution friction when vendoring VMx.
  Public install command is now `npm install vmx rxjs`. `rxjs` remains in
  `devDependencies` for local test runs. `peerDependenciesMeta.rxjs.optional`
  is `false` (required).

### Added

- **`FormVMBuilder<TM>`** (`vmx` — `forms/`) — fluent immutable builder for
  `FormVM<TM>` with `.initial(...)` and `.persister(...)` required, and
  optional `.hub(...)`, `.strict(boolean)`, `.snapshotter(...)`. Validates
  at `build()`. Conformance: `FORM-011..013`. See ADR-0035 §FV1/FV2.
- **`HierarchicalVMBuilder<TModel, TVM>`** (`vmx` — `hierarchical/`) —
  fluent immutable builder for `HierarchicalVM<TModel, TVM>` with
  `.model(...)`, `.childrenFactory(...)`, `.services(hub, dispatcher)`
  required, and optional `.name(...)`, `.hint(...)`,
  `.eagerChildren(boolean)`. Adds `.withDefaultServices()` Wither for
  opt-in implicit defaults. Validates at `build()`. Conformance:
  `HIER-015..017`. See ADR-0035 §H1/H2/H3.
- **`HierarchicalVMConstructionContext`** — new context type passed to
  children-factory callbacks for the hierarchical builder.
- **`withNullServices()`** Wither extension on `ComponentVMBuilder` and
  friends — chainable convenience that wires `NullMessageHub.INSTANCE` and
  `NullDispatcher.INSTANCE` in one call, for parity with the C#
  `WithNullServices()` extension. See ADR-0035 §SV1.
- `tests/browser-build/smoke.test.ts` — JSDOM environment smoke test that
  loads the public surface and instantiates a `ComponentVMOf` to catch
  future regressions of the browser-safety contract (companion to D1).
- README §3.5 "Browser usage" documenting bundler compatibility and the
  rxjs peer-dependency install command (companion to D2).

### Conformance

- 7 new IDs (`BLD-005`, `FORM-011..013`, `HIER-015..017`); running total
  goes from 220 to 227.

### Min spec version

- 2.3.0 (previously 2.2.0).

## [2.2.0] — 2026-05-30

### Added

- `AggregateVM6` — sixth-arity heterogeneous aggregate.
  Conformance: `AGG-006`. See ADR-0034.

### Conformance

- 1 new ID (`AGG-006`); running total: 220.

### Min spec version

- 2.2.0 (previously 2.1.0).

## [2.1.0] — 2026-05-28

Implements spec v2.1.0. Purely additive — no breaking changes from v2.0.x.

### Added

- **`HierarchicalVM<TModel, TVM>`** (`vmx` — `hierarchical/`) — first-class
  recursive tree VM with lazy/eager child loading, depth-first construction,
  materialized path, parent-change and structural-change hub messages.
  `TreeStructureChangedMessage` new type. (ADR-0028; HIER-001..014)
- **`IDialogService`** + **`NullDialogService`** (`vmx` — `dialogs/`) —
  host-side contract for modal interactions (file pick, confirm prompt,
  severity-tagged notify) distinct from `INotificationHub`. (ADR-0029;
  DIA-001..008)
- **`FormVM<TM>`** (`vmx` — `forms/`) — snapshot/revert edit lifecycle
  (ORM-agnostic). `denyCommand`, `approveCommand`, `onApproved` event,
  optional strict mode. `FormRevertedMessage` new type. (ADR-0030;
  FORM-001..010)
- **`NotificationVM`** + **`ConfirmationVM`** (`vmx/notifications`) —
  render-side VMs with auto-dismiss (60s/300s default), opacity decay,
  dismiss/approve/reject commands. (ADR-0031; NOTIF-011..016)
- **`ServicedObservableCollection<T>`** (`vmx` — `collections/`) —
  observable collection with hub publication. (ADR-0024; COL-001..004)
- **`ObservableList<T>`** (`vmx` — `collections/`) — granular per-mutation
  events (itemAdded/Removed/Replaced/Reset) with batch suppression.
  (ADR-0026; COL-005..009, COL-023)
- **`ObservableDictionary<K1, K2, V>`** (`vmx` — `collections/`) —
  composite-key observable dictionary with observable keys1/keys2 views and
  hub publication. (ADR-0025; COL-010..015, COL-022)
- **`PagedComposition<TVM>`** (`vmx` — `collections/`) — paging decorator
  over any composition implementing `IPageable`. (ADR-0023; COL-016..021)
- **`IFilterable<T>`** + **`IPageable`** (`vmx` — `capabilities/`) — two new
  capability interfaces. (ADR-0022, ADR-0023; CAP-021, CAP-022)
- **Fluent command helpers** (`vmx` — `commands/`) — `confirm(…)`,
  `precedeWith`, `succeedWith`, `wrapWith` extension helpers over commands.
  (ADR-0027; CMD-008..011)
- **`propertyValueChangedMessagesFor`** helper (`vmx` — `messages/`) —
  function that filters `PropertyChangedMessage` events for a given
  sender + property name and returns an observable stream of the
  property's value snapshots. (ADR-0032; informative)
- Re-exports of `IBatchable` (collections) and `IParentVM` (components)
  from the main `vmx` barrel for parity with the rest of the public
  surface — previously only reachable via deep sub-path imports.
- `tree/index.ts` re-exports `walkExpanded` alongside `walk` and `find`
  for sub-index completeness.
- **Conformance**: 67 new IDs (total 219).

### Fixed

- `CompositeVMBase.setAt` now clears `current` to null when the
  replaced slot held the current selection, mirroring `removeAt`.
- `AggregateVM1..5._onConstruct` now disposes the previous slot
  instance before invoking the factory on Reconstruct, so the old
  VM's hub subscriptions and command Subjects are released instead of
  lingering until the hub itself is disposed. (Parity with the C# fix.)
- `SearchableState.searchTerm` setter no longer pushes the new value
  through the debounce/recompute pipeline when it equals the current
  value (spec wording: "emission on a new value").
- `DecoratorCommand.execute` now wraps the inner `execute` call in
  try/finally so the `postExecute` callback always runs — a "busy"
  flag set in `preExecute` no longer gets stuck when the inner
  command throws.
- `AggregateVM4Builder.build()` / `AggregateVM5Builder.build()` now
  throw per-field `BuilderValidationError("componentN")` for the first
  missing slot, matching the arity-1/2/3 builders. Previously they
  collapsed into a single generic `"components"` error, so consumers
  could not programmatically distinguish which slot was missing.

## [2.0.0] — 2026-05-25

Implements spec v2.0.0 — capability micro-interfaces, derived properties,
search/filter, expand/collapse, modeled-CRUD commands, null-object services,
opt-in notifications sub-package, and a localization hook.

### Added

- **Capabilities** (`vmx`): 20 opt-in micro-interfaces —
  `ISelectable`, `IDeselectable`, `ISelectionTogglable`, `IExpandable`,
  `ICollapsible`, `IExpansionTogglable`, `ISearchable`, `IClosable`,
  `IApprovable`, `ICancelable`, `INewCreatable`, `IDeletable`,
  `IUpdatable`, `ISavable`, `ICurrentDeletable`, `ICurrentUpdatable`,
  `IManagable`, `IConstructable`, `IDestructable`, `IReconstructable`
  (see `src/capabilities/registry.ts`).
- **Helpers** (`vmx`): `SearchableState<TItem>` (real `debounceTime`,
  trailing-edge), `ExpandableState`.
- **Derived properties** (`vmx`): `DerivedProperty<TValue>` plus a
  `fromSources(sources, transform, opts?)` factory for N-source
  computed values, value-equality guard via `Object.is`, optional
  write-back.
- **Commands**: `ConfirmationDecoratorCommand` + the abstract
  `DecoratorCommand` base, `makeConfirm` helper, `ModeledCrudCommands<M, VM>`
  (M is a phantom type parameter mirroring the spec contract — see ADR-0016).
- **Null-object services** (per ADR-0017): `NullMessageHub`,
  `NullDispatcher`, `NullLocalizer`, plus `NullNotificationHub` (in the
  notifications package).
- **Localization** (`vmx`): `ILocalizer` interface and `NullLocalizer`
  (identity translator).
- **Notifications sub-package** (`vmx` namespace `notifications/`,
  shipped in-package but tree-shakable): `Notification`, `NotificationType`,
  `NotificationReaction`, `INotificationHub` + `NotificationHub` reference
  impl + `NullNotificationHub`.
- **Tree utilities**: `walkExpanded(root)` variant that descends only into
  expanded composites.
- **Conformance**: 77 new IDs added (total 152).

### Changed (breaking)

- `ModeledCrudCommands<VM>` is now `ModeledCrudCommands<M, VM>` (phantom
  `M`). Update callsites from `new ModeledCrudCommands<MyVM>({...})` to
  `new ModeledCrudCommands<MyModel, MyVM>({...})`.
- `deriveFromSources(sources, transform, opts)` is renamed `fromSources`
  to match the ADR-0006 idiom mapping (`from_sources` in Python).
  Update imports.

## [1.2.0] — source version of 2026-05-23, not tagged

### Added

- `ConstructionStatusChangedMessage.sender` getter — alias of `senderObject`,
  matching the typed `sender` field on the C# and Python flavors.
- `scripts/check-version-sync.mjs` enforces `package.json.version` ↔
  `src/version.ts.__version__` agreement and runs as part of `prebuild` and
  `prepack` so a release that forgets to update one side fails fast.

### Fixed

- `scripts/sync-fixtures.mjs` now reports a clear error if `spec/fixtures/`
  is missing rather than failing inside `readdirSync` with an opaque ENOENT.

### Internal

- JSDoc note on `selectNextCommand` / `selectPreviousCommand` explaining the
  hard-coded `false` predicate semantics on orphan leaves (CVM-005).
- Module docstring on `version.ts` documenting the manual-sync contract that
  the new `check-version-sync.mjs` enforces.

## [1.1.0] — source version of 2026-05-23, not tagged

Initial release. Implements all 75 conformance IDs from spec v1.1.0 with full
parity against the C# and Python flavors.

### Added

- `ComponentVM`, `ComponentVMOf<M>`, `ReadonlyComponentVMOf<M>` — leaf viewmodels.
- `CompositeVM<VM>`, `CompositeVMOf<M, VM>` — ordered collection + current selection.
- `GroupVM<VM>` — ordered collection without selection.
- `AggregateVM1..5` — fixed-arity named-slot aggregates.
- `ForwardingComponentVM<M>`, `ForwardingCompositeVM<VM>` — forwarding decorators.
- `RelayCommand`, `RelayCommandOf<T>` — executable commands with reactive `canExecute`.
- `MessageHub` — rxjs `Subject`-backed pub/sub hub with per-subscriber exception swallowing.
- `RxDispatcher` — foreground/background scheduler pair; `immediate()` uses `queueScheduler` for both.
- `ConstructionStatus` — 5-state lifecycle enum (`Disposed`, `Destructing`, `Destructed`, `Constructing`, `Constructed`).
- `StatusTransitionError` — raised on illegal lifecycle transitions.
- `PropertyChangedMessage`, `ConstructionStatusChangedMessage` — immutable message types.
- `BatchUpdateHandle` — ref-counted batch with `dispose()` / TC39 `[Symbol.dispose]()`.
- `walk(root)`, `find(root, predicate)` — DFS pre-order tree utilities.
- Fluent immutable builders for every public type.
- Dual ESM + CJS output via tsup; TypeScript declarations bundled.
