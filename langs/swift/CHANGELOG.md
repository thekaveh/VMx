# Changelog — VMx (Swift)

All notable changes to the Swift flavor of VMx are documented here. The
format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [4.0.0] — unreleased source version

Swift 4.0.0 is a major release because two changes below break existing
callers: `walk(_:)`, `walkExpanded(_:)` and `find(_:where:)` now throw, and
`NotificationHubProtocol` gains a requirement. README
§6.1 requires a flavor major bump for the flavor's own source-breaking change,
even when the spec bump is minor. Swift 4.0.0 still implements spec 3.30.0. The
last public Swift release is 3.24.0. This package also contains the changes in
the 3.25.0 to 3.31.0 sections of `langs/swift/CHANGELOG.md`.

### Added

- Conformance tests `DPROP-021` and `DISC-011`: a nested change of `valueChanged` and of `activeChanged` reaches every subscriber in order, and a disposal inside a delivery drops the waiting change (ADR-0509, #3262).

- Conformance test `COMP-071`: a composite, modeled or not, calls its children factory once per committed population (ADR-0505, #1896). No source change.

- Conformance test `NOTIF-028`: a duplicate post of a pending notification joins the first waiter (ADR-0499, #1775). No behavior change.

- Conformance test `DISC-010`: the modal calls of the discriminator emit only key changes, the stream does not replay, and disposal completes it once (ADR-0498, #1774). No source change.

- Conformance test `AGG-010`: a `construct()` after `destruct()` disposes the slot instances it replaces (ADR-0493, #1766). No source change.

- Conformance test `COL-102` for a failed token-pager load or refresh that a later run superseded (ADR-0476, #3152). No source change: Swift already sent the failure to the command of the superseded run.

- Conformance test `HUB-018` for a hub that a subscriber disposes during a delivery (ADR-0473, #3153). No source change: Swift already delivered the current message first.

- `childrenOf(_:)` returns the children that `walk`, `find` and `walkExpanded` visit below one node, in walk order, and throws what the walks throw. The walks read children only through it, so a custom tree view or parent map needs no copy of the child rule (spec/13 §2.1, ADR-0464, #1653, `UTIL-007`).

- `DerivedProperty` gains `values`, a stream that replays the current value to each new subscriber and then delivers each later value, the first one included. Each value arrives after its `valueChanged` emission, in the order in which the property stored it, also when a subscriber changes a source during a delivery. The stream completes on `dispose()`, and a later subscriber receives completion only (spec/15 §4.3, ADR-0450, #364). A Combine subscriber that has not asked for more values keeps only the newest one. `DPROP-018` to `DPROP-020` conformance tests cover it.

- `TokenPagedComposition.restore(_:nextToken:)` installs saved items and their token without a fetch, and `reset()` returns to the never-loaded state. Both supersede a load or refresh in flight and publish the steps of a replacing refresh, and neither changes a disposed pager. With `cleanupItem`, the pager owns the restored items (spec/21 §6.2, ADR-0454, `COL-099`..`COL-101`, #1624).

- Conformance test `AGG-009` for an aggregate slot that refuses a registered member (ADR-0407, #2588).

- Conformance test `LIFE-025` for member registration refusals (ADR-0403, #2587).

- Conformance tests `DPROP-015` to `DPROP-017` for failing transforms and sources, and for equality (ADR-0358, #374).

- Conformance test `COL-098` for a failing `ChangeSet.Pending` or `SelectionSet.Changed` subscriber, which does not stop the others (ADR-0398, #2783).

- `HIER-052` and `UTIL-005` conformance tests: a tree node can also be a composite's child and `Current`, and `walk` yields a node once per path (ADR-0401, #1960).

- `TreeChildrenProviding` lets a view-model list the children that `walk`, `find` and `walkExpanded` visit. A view-model that is not a VMx container conforms with a `treeChildren` property, and an error that it throws propagates from the walk; a view-model that neither is a container nor conforms stays a leaf (spec/13 §2, ADR-0402, #1612).

- `UTIL-006` conformance test: `walk`, `find` and `walkExpanded` read the children of a view-model that is not a container from `TreeChildrenProviding`, its tree-children hook, and a view-model without one is a leaf (ADR-0402, #1612).

- Conformance test `NOTIF-027` for a notification post from synchronous code (ADR-0406, #1857).

- `ComponentVMBase.backgroundErrors` reports a failed background construct or destruct hook (ADR-0409, spec/11 §2, #2593). With `background: true`, the VM rolls back on the foreground as before, then sends the hook error on this publisher, once; before, the error was discarded. The publisher is hot and finishes on disposal, so a failure whose rollback runs after `dispose()` is not sent. A container does not forward a child's error. `ForwardingComponentVM` and `ForwardingCompositeVM` return the wrapped VM's publisher. The member is new, so a subclass that declares a member of that name must rename it.

- `ManualDispatcher` reports `queuedCount`, `foregroundQueuedCount` and `backgroundQueuedCount`, as the Rust `ManualDispatcher` does (#1670).

- `CVM-017` tests the existing model equality.

- `HierarchicalVM.isChildrenMaterialized` and `HierarchicalVM.materializedSubtree()` read a node's loaded tree without loading more of it (spec/18 §4.1, ADR-0337, `HIER-050`, `HIER-051`, #2180). `isChildrenMaterialized` is `true` exactly while the node holds a child cache. `materializedSubtree()` returns the node and its materialized descendants in pre-order, as a new array on each call. Neither read calls a children factory, constructs a node or publishes a message, and a disposed node answers both. Both are new members, so a subclass that declares a member of either name must rename it; no existing member changes.

- `AsyncResourceVM` gains a convenience initializer, `init(name:initialValue:loader:hub:dispatcher:hint:retention:cleanupValue:)`, that starts in `Ready(initialValue)` without calling the loader or publishing a notification (spec/23 §3, §8, §9, `ARES-018`, `ARES-019`, #2178). The seed is an accepted value: `.discardPrevious` releases it at reload start, `.retainPrevious` keeps it through `Loading` and `Error`, and with `cleanupValue` it is cleaned once, by a replacing success, `reset()` or disposal. The designated initializer is unchanged.

- `observeProperty(_:_:_:)` returns the typed value stream of one property of a component view-model, selected by a key path (spec/05 §2.4, ADR-0335, `CVM-014`..`CVM-016`, #2176). Each subscription emits the property's current value during the subscribe call, then each changed value, and completes when the source is disposed; a notification of another property does not read it. Cancelling the subscription detaches it from the source, and values wait for demand rather than being dropped. The `Equatable` overload compares values with `==`; the `isEqual:` overload takes a custom comparison. `subscribeValue` and the hub helpers are unchanged.

- `FormVM` gains `isApproving`, a read-only flag that is `true` from an approval's admission until its settlement and `false` after disposal, and `tryApproveAsync()`, which runs `approveAsync()` and returns `true` when its persister completed and its commit was applied (spec/20 §2, §5.3, ADR-0334, #365, `FORM-051`, `FORM-052`). Both are additive: `approveAsync()`, the approve command and `onApproved` are unchanged.

- `FormVM.reset(_:)` replaces the model and the snapshot together, without persisting (spec/20 §5.6, ADR-0332, #617, `FORM-047`..`FORM-050`). A reset always commits, revalidates the new model, and publishes in the `setModel` order: the error map when it changed, `canExecuteChanged` when validity or strict dirty state changed, then one model message, with no `FormRevertedMessage`. A reset that commits while an approval is in flight supersedes that approval's post-persist commit: the approval still settles and publishes `onApproved`, but it neither calls `resetOnApproved` nor advances the snapshot. A reset made from `resetOnApproved` is queued until `onApproved` returns. `FormVM` gains a method only, so existing callers are unchanged.

- `CompositeCommand`, `DecoratorCommand` and `ConfirmationDecoratorCommand` conform to `ReasonedCommand` (ADR-0331, spec/04 §8.1 to §8.3, `CMDD-021`, `CMDD-022`, #2552). A decorator reports its inner command's blocked reason; a composite reports the first child reason in child order only while every child is blocked. A disposed wrapper reports nil. `canExecute()`, `execute()` and disposal are unchanged.

- `blockedReason(_:)` on the relay and async command builders and on `RelayCommandOf`, with the `ReasonedCommand` capability protocol (ADR-0330, spec/04 §5.1, `CMD-027`, `CMD-028`, #616). While the reason function returns text, `canExecute()` is false and `blockedReason()` returns that text; a nil result does not block. `blockedReason()` is nil while the command is disposed or in flight, and the function is re-read on each call. The application raises `canExecuteChanged` when its reason inputs change. `Command` gains no requirement, so existing conformers are unchanged.

- `withParameter(_:_:)` turns a parameterized command into a relay command that every wrapper accepts (ADR-0329, #1842, `CMD-026`).

- `SelectionSet<Key>`: a keyed multi-selection beside `Current`, with one change per operation (ADR-0324, spec/21 §11, `COL-095`..`COL-097`, #1643). `items` lists the selected keys in selection order. `add(_:)`, `remove(_:)` and `toggle(_:)` change one key, and `addRange(_:)`, `replace(_:)`, `retain(_:)` and `clear()` change many and emit once. `changed` is a hot publisher of the new `items` that emits only when the keys or their order change; a subscriber may change the set during delivery. `dispose()` empties the set without emitting and completes `changed`, and later operations do nothing. The helper never changes `Current` or `IsCurrent`.

- `MessageHubProtocol.messages(from:)` returns the messages of one sender through a sender-keyed route (spec 03 §3.7, ADR-0323, `HUB-016` and `HUB-017`, #1635). `MessageHub` provides the route and the sender-scoped helpers use it; other conforming hubs keep the filter over `messages`. The protocol gains no requirement, and the messages and their order do not change.

- `COL-094` conformance tests cover a failed token-page fetch: a failed load or refresh fails through its command, leaves `items`, `currentToken` and `hasMore` unchanged, and publishes nothing (spec 21 §6.2, #1894).

- `NotificationVM.withoutExpiry(notification:hub:scheduler:)` builds a notification that never auto-dismisses. It arms no lifespan timer and no decay tick, and its `remaining` stays at the 60 s lifespan and its `opacity` at 1.0 at every read, also after the notification is resolved or the VM is disposed. The `NOTIF-026` conformance test covers it (spec/16 §6, ADR-0320, #1640).

- `DismissalNotifyingModalVM` is a refining protocol of `ModalVM` with `dismissed: AnyPublisher<Result, Never>`, and `BasicModalVM` conforms. The signal emits the accepted result once inside `dismiss(_:)` and `dispose()`, before they return, then completes; a subscriber that joins after the dismissal receives the stored result at once. `ModalVM` gains no requirement, so existing implementers stay source-compatible. The `DIA-014` and `DIA-015` conformance tests cover it (ADR-0319, #1638).

- `MessageHub(developmentDiagnostics:diagnosticHandler:)` sets the development drain bound per hub, in any build: `true` applies it, `false` never applies it. `MessageHub()` and `MessageHub(diagnosticHandler:)` keep the DEBUG default. The `HUB-015` conformance test covers a hub with diagnostics off delivering a 10,001-message batch (#2502).

- `ReadOnlyObservableList` has a public initializer, `ReadOnlyObservableList(_:)`, that wraps an `ObservableList` a consumer owns in a read-only view (spec/21 §3.7, ADR-0313, #1861). The view reads through to the list and stays attached to it, so create one view per list. The `COL-093` conformance test covers it.

- `ChangeSet<Key>`: keyed added, changed and removed marks that coalesce until the host takes
  them. `markAdded(_:)`, `markChanged(_:)` and `markRemoved(_:)` record one mark for a key, and a
  key holds one pending kind by the table in spec/21 §10.1. `take()` returns a `ChangeSetDiff`
  with `added`, `changed` and `removed` lists in the set's order and empties the set, so a mark
  made during a flush belongs to the next take. `pending` emits when a mark makes an empty set
  non-empty. `dispose()` clears the set and completes `pending`; later marks do nothing
  (ADR-0309, spec/21 §10, `COL-088`..`COL-092`, #1658).

- `PagedComposition` page commands: `moveToFirstPageCommand`, `moveToPreviousPageCommand`,
  `moveToNextPageCommand` and `moveToLastPageCommand` are cached `RelayCommand` properties over the
  four page moves. The first and previous commands are enabled when `currentPageIndex > 0`; the
  next and last commands when `currentPageIndex < pageCount - 1`. They re-evaluate on changes to
  `currentPageIndex` and `pageCount` only. `dispose()` disposes the commands that were read, and a
  command read after disposal is inert. Swift adds no `refresh`: `setSource(_:)` already delivers a
  source change (ADR-0308, spec/21 §5.1, `COL-086`, `COL-087`, #1628).

- `FilteredCompositeVM.moveToFirstVisible()`, `moveToLastVisible()` and a settable `wrap` (default `false`): Home and End moves select the first and last visible item in `visible` order, and with `wrap` on, next on the last item selects the first and previous on the first selects the last. Every move goes through `setCurrent(_:)`, so `changed` fires once per effective change, and setting `wrap` publishes nothing. A disposed projection ignores the moves. Existing moves, initializers and conformers are unchanged (ADR-0333, spec/06 §9, `COMP-062`..`COMP-065`, #620).

- `FilteredCompositeVM` ordering: an optional comparer orders the visible items. Pass it as
  `areInIncreasingOrder` to the new convenience initializer, or set it, or clear it with `nil`,
  through `setOrder(_:)`. Items that compare equal keep source order. A `ScoredFilteredCompositeVM`
  orders by descending score, then by the comparer, then by source order. Setting or clearing the
  comparer recomputes the projection once: one reset, then one `changed`. A disposed projection
  ignores it. Existing initializers and the scored order are unchanged (ADR-0306, spec/06 §9,
  `COMP-059`, `COMP-060`, #2564).

- `FilteredCompositeVM.collectionChanged` and `PagedComposition(sourceFiltered:pageSize:)`: a
  filtered view is an observed paging source. After each projection recompute it publishes one
  reset-action `CollectionChangedEvent` before `changed`, and a change of `current` alone publishes
  none. `dispose()` completes the stream. The pager pages `visible` in view order, clamps its page
  index on each reset, and never reads or changes `current` (ADR-0305, spec/21 §5.5, `COL-084`,
  `COL-085`, #1629).

- `ObservableList.collectionChanged` and `ReadOnlyObservableList.collectionChanged`: one
  any-change stream under the name that `CompositeVM` and `GroupVM` already use. It sends a
  reset-action `CollectionChangedEvent` once for each effective change, after the granular event
  and before `propertyChanged("Count")`, and once at the outermost batch exit that mutated the list.
  The four granular publishers are unchanged (ADR-0304, spec/21 §3.2, `COL-082`, `COL-083`, #1632).

- `AsyncResourceVM.reset()` intent returns a loaded, failed or loading resource to `Idle` and
  releases its value through `cleanupValue`, once (ADR-0303, `ARES-016`, `ARES-017`, #1622).
  It has no command. From `Idle` and after disposal it is a silent no-op that never calls the
  loader.

- `AsyncResourceVM.refresh()` and `AsyncResourceVM.ensureLoaded()` intents (ADR-0302,
  `ARES-014`, `ARES-015`, #2182). `refresh()` loads from `Idle` and reloads from any other
  status, superseding the current operation. `ensureLoaded()` loads from `Idle`, retries from
  `Error`, and starts nothing in `Loading` or `Ready`. Both are silent no-ops after disposal.
  Neither adds a command; `ARES-001`..`ARES-013` keep their meaning.

- `NotificationHubProtocol.postWithoutWaiting(_:)`, a non-suspending post. It adds the
  notification to `pending` before it returns, and a later `resolve` removes it
  (ADR-0300, #1641).

- `TokenPagedComposition` gains a `cleanupItem:` designated initializer. The callback
  releases each item the composition displaces, drops uncommitted or holds at disposal,
  once, after the notification steps (ADR-0301, spec/21 §6.2, `COL-079`..`COL-081`,
  #1627). The previous initializer stays as a convenience initializer, so existing calls
  compile unchanged.

- `ARES-001` tests assert the construction hint (ADR-0296, #1589). This flavor already behaved this way.

- `CMD-024` structural test: a Swift predicate cannot throw (ADR-0293).

- `FORM-009` conformance test for the awaited approve of a clean strict form (ADR-0291, #1803).

- `EXP-009` conformance test: a failing change subscriber does not stop the expansion command triggers (ADR-0275).

- `NOTIF-022` conformance test: a failing `Pending` subscriber drops no snapshot (ADR-0274).

- `DPROP-014` conformance test: a `DerivedProperty` read before every source has emitted raises the no-value error, and the first value is silent (ADR-0272, #1767).

- `CMDD-020` conformance test: the composite runs its children in order; a Swift child cannot throw (ADR-0269).

- `HIER-053` and `ARES-022` conformance tests: a `HierarchicalVM` node and an `AsyncResourceVM` report `ViewModelType.component` (ADR-0465, #1654). No source change: Swift already reported it.

- `ARES-021` conformance test: a `reset()` whose cleanup callback starts a load publishes one `state` change, the load's own (ADR-0410, #2747).

- `HUB-014` conformance test: the development drain bound reports a publish cycle (ADR-0268).

- `HIER-045` conformance markers (ADR-0258, #1919).
  `testEagerConstructSkipsDisposedChild` and
  `testEagerReconstructSkipsDisposedChild` carry the marker. The fix that these
  tests pin is under Fixed.

- `LIFE-015` tests now assert the `construct()` outcome. An admitted dispose
  from the construct hook skips population: the factory runs 0 times and
  `construct()` does not throw. A dispose that a current publication defers
  during the hook still reaches population: the factory runs once and the attach
  throws `ContainerOwnershipError.attachmentFailed`. A `GroupVM` deferred case has
  the same test. Swift already behaved this way (ADR-0252, #1805).

- `ARES-013` conformance tests (ADR-0228, #671). A discard-mode retry
  cancelled from a value-less `Error` restores that `Error`.

- `AGG-008` conformance tests (ADR-0224, ADR-0226, #1324). A refused
  `construct()` or `reconstruct()` disposes the fresh candidate and keeps the
  owned candidate's status and parent. Swift already behaved this way.

- `COL-072`, `FWD-006` and `CMDD-019` conformance tests (ADR-0220, ADR-0221,
  ADR-0222). `FWD-006` covers the #1352 fix below. Swift already met `COL-072`
  and `CMDD-019`: list and key-view publishers cannot fail, and a disposed
  wrapper notifies its own subscribers once.

- `COL-074` conformance tests (ADR-0251, #1917). After the stored copy shrinks
  through `setSource(_:)`, each of the four page moves lands on a page in
  range, and `currentPageIndex` stays in `[0, max(0, pageCount - 1)]`. Swift
  already met the rule: `setSource(_:)` clamps the index on every write, so no
  Swift code changed.

- `DelayedTask`: a disposable helper that holds at most one delayed action on
  an injected scheduler. `schedule(after:_:)` replaces a pending action and
  restarts its delay, `cancel()` stops it, `isPending` reports it, and
  `dispose()` cancels it (ADR-0219, spec/11 §6.3, `DLY-001`..`DLY-005`, #670).
  It accepts any Combine `Scheduler`, such as `DispatchQueue.main` or
  `VirtualTimeScheduler`. Releasing the task also cancels its pending action.

- Catchable `Result` forms for three operations that trap on invalid input
  (ADR-0217, #1349). `FilteredCompositeVM.setCurrentResult(_:)` returns a
  `CompositeMembershipError` failure for an item that is not visible and
  changes nothing. `removeAtResult(_:)` on `CompositeVM`, `GroupVM` and
  `ForwardingCompositeVM` returns `.attachmentFailed(VMCollectionIndexError)`
  for an index outside `[0, count)`. `DerivedProperty.fromSourcesResult`
  returns `.failure(.noSources)` for an empty source list, through the new
  `DerivedPropertySourcesError` type; `DerivedPropertyError` does not change.
  `FilteredCompositeVM.setCurrent(_:)`, its `current` setter and
  `fromSources` still trap; the ADR-0009 section "Swift traps that remain"
  lists the remaining Swift traps.

- `NotificationVM` and `ConfirmationVM` accept any `NotificationScheduler`,
  so an app can drive them in real time (#1347, ADR-0225, spec/16 §6). The
  new public protocol refines the Combine `Scheduler` with `seconds(from:to:)`.
  VMx
  conforms `VirtualTimeScheduler`, `DispatchQueue`, `RunLoop` and
  `OperationQueue`. The lifespan and decay-tick timers run on the injected
  scheduler, and the VMs have no lock, so pass a serial scheduler on the
  thread that uses the VM, such as `DispatchQueue.main`. Callers that pass a
  `VirtualTimeScheduler` compile unchanged. The notes showcase passes
  `DispatchQueue.main` and no longer advances a virtual clock from a
  one-second `Timer`.

- `UTIL-004` conformance tests (#1435, ADR-0212). `walk`, the expanded walk
  and `find` report invalid children-factory output as a recoverable error,
  assign no parent and retry the factory on the next walk; `find` returns a
  match that it reaches before the failing node. A new test puts the failing
  node below the root.

- `DPROP-013`, `SRCH-009`, `CMD-021`, `COL-069` and `AGCH-011` conformance
  tests, and a stronger `HUB-007` test (ADR-0191, ADR-0192, #1304, #1310,
  #1311). A failing subscriber does not stop the delivery to the other
  subscribers or detach a subscription, and the subscribers of one
  `AggregateChangeStream` envelope receive it in subscription order. Swift
  subscribers cannot fail, so these tests assert the structure.

- `NOTIF-020` conformance tests (#1476, ADR-0197). A `pending` subscription
  made after hub disposal receives completion only. Swift already behaved
  this way.

- `HierarchyError.disposed` (ADR-0190, #1318). An exhaustive `switch` over
  `HierarchyError` must now handle `.disposed`.

- `FORM-044` conformance tests (#1415, ADR-0216). A failed send of an
  update's queue stops the later sends and releases a nested approval
  without calling its persister. Swift sinks cannot fail, so the test checks
  the path without a failure.

- `COL-071` conformance tests (ADR-0214). A duplicate
  `ObservableDictionary.add` already threw
  `ObservableDictionaryError.duplicateKey` and changed nothing.

- `ARES-012` conformance tests (ADR-0199, #1353). A loader's own
  cancellation restores the saved stable state. Swift already behaved this
  way.

- `COMP-050`, `COMP-051`, `COMP-052` and `LIFE-022` conformance tests
  (ADR-0188, ADR-0189).

- `CMD-020`, `CMDD-018` and `FORM-043` conformance tests (ADR-0195,
  ADR-0196, #1327). Swift already behaved this way.

- The `COMP-042` and `GRP-012` tests now assert that each container message
  carries the container's name (#1309, ADR-0194). Swift already behaved this
  way.

- `COL-067` conformance tests (#1176, ADR-0177). An `ObservableDictionary`
  mutation changes the entries and `size` first. Then it updates each key view
  that changes, emits the dictionary events and sends the hub message. The
  order of the two key-view notifications is not specified. Swift already
  behaved this way.

- `COL-066` conformance tests: Swift local collection publishers cannot fail,
  so each committed change reaches the hub once (#1051, ADR-0171).

- `TreeSelection<TModel, TVM>`, an opt-in helper that tracks one current
  node per hierarchical tree (#667, ADR-0164, HIER-033..HIER-040). Construct
  it on a root node. `canSelect(_:)` walks only `parent` links and `status`,
  so it never invokes a children factory. `select(_:)` throws
  `TreeSelectionError.notInTree` for a node outside the root's materialized
  tree or on a disposed path, and `clear()` drops the selection.
  `currentChanged` is a hot `AnyPublisher<TVM?, Never>` that emits once per
  effective change, in order. The helper watches the hubs of the nodes on the path from
  the current node to the root. It clears the selection when the node leaves
  the tree through removal, a transfer out, an ancestor's
  `invalidateChildren()` or disposal, and it keeps the selection across a
  move inside the tree. It publishes nothing to a hub, never changes a node,
  and holds the root weakly. `dispose()` releases the hub subscriptions,
  sets `current` to `nil` without emitting, and completes the stream.

- A supported child-transition helper and depth-first member disposal on
  `ComponentVMBase` (#661, ADR-0162, LIFE-016..LIFE-020). A subclass in
  another module calls `try _transitionChildren(children, construct:, after:)`
  from its `_onConstruct()` or `_onDestruct()` override, including the phases
  of `reconstruct()` and a background hook. The helper walks the children in
  the given order, joins a child already in transit, waits for a background
  child, rolls the parent back when a child fails, and runs `after` once
  before the parent publishes its terminal status. Outside the VM's own hook
  it throws `ChildTransitionError`, which is now public, and starts no child.
  `@discardableResult ownMember(_:)` registers a member VM: `dispose()`
  disposes the members in registration order before the parent publishes
  `Disposed`, and a member registered after disposal started (including
  during a container's child cascade) is disposed at once. While the cascade
  runs, a further `dispose()` of the VM, on the same thread or another one,
  returns at once; `AggregateVM1`..`AggregateVM6` now follow the same rule
  for their component cascade. Swift disposal does not throw, so every member is attempted and a
  failing member is not reported. Registering the VM itself traps. The
  container-only walk (late children, population joins) stays internal as
  `_transitionContainerChildren`.

- `ExpandableState.expandCommand`, `collapseCommand` and
  `toggleExpansionCommand` (#660, ADR-0159, EXP-006..008). Each command's
  predicate is the matching `can*` check, its task calls the verb, and its
  `canExecuteChanged` fires on every expansion change. The helper builds each
  command on first read and owns it: `dispose()` disposes the commands, which
  are then inert. The command closures hold the helper weakly.

- `MessageHubProtocol.whenPropertyChanged(_:_:_:_:)` takes two or more
  property names: `hub.whenPropertyChanged(chart, "plot", "range")` emits each
  message from `chart` whose property name is any of the names. It makes one
  hub subscription and emits each matching message once, in hub order. A
  one-name call still binds to `whenPropertyChanged(_:_:)`, and a call without
  names does not compile (spec/03 §7.2, ADR-0160, #664).

- `ChildOrder` and an opt-in reverse child order for container teardown
  (#662, ADR-0161, GRP-014, COMP-046). `.destructOrder(.reverse)` on the
  `GroupVM`, `CompositeVM` and `CompositeVMOf` builders, or
  `destructOrder: .reverse` in `GroupVMOptions` and `CompositeVMOptions`,
  makes `destruct()`, the destruct phase of `reconstruct()` and the
  `dispose()` cascade walk the children from the last one to the first. A
  background child is waited for in that order. Construct order does not
  change, and every child is still disposed before the container publishes
  `.disposed` (LIFE-013). The default, `.insertion`, keeps today's order.

- `RelayCommand.errors`, a publisher of the failures that a command reports, one
  per failed `execute()` (ADR-0263, #1920, `CVM-012`). Only the built-in
  `ReconstructCommand` sends on it. A subscriber gets no earlier failures, and the
  publisher completes when the command is disposed. `execute()` still returns no
  error.

- `FilteredCompositeVM.refresh()`, a public member that reruns the current predicate over the
  source and reconciles `current` by the cursor policy, as `setPredicate(_:)` does. It publishes
  one reset and one `changed`. A disposed projection changes nothing. Use it when a predicate
  reads state outside the source, such as a search term, instead of setting an equivalent
  predicate again (spec/06 §9, `COMP-061`, ADR-0307, #1631).

- `ExpandableState.setExpanded(_:)` sets the expansion from a Boolean: `true` behaves as `expand()` and `false` as `collapse()`. A call with the current value changes nothing, and a call after `dispose()` does nothing. `EXP-010` covers it (spec/05 §8, ADR-0339).

- `ARES-020` conformance test for the value-or accessor (ADR-0362, #378). No source change.

- `ChoiceState<T>` holds one value among a fixed list, for a segmented control or a group of option cards. `select(_:)` changes `current` and emits it on `currentChanged`, `selectCommand` selects its parameter, and `options` gives one `ChoiceOption<T>` for each value, with its label, its state and its place beside the current value. An `enabled` closure can block values. An invalid list or initial value throws `ChoiceStateError`. The helper publishes nothing on a hub; its owner forwards `currentChanged`. `CHOICE-001` to `CHOICE-005` cover it (spec/14 §5, ADR-0449, #2181).

- `collection.reconcile(_:itemKey:childKey:create:update:)`, an extension of `VMCollection`, makes the children of a `CompositeVM` or a `GroupVM` equal a snapshot of items, matched by key: it removes the children without an item, moves and updates the known ones, and creates the new ones. It throws the new `VMCollectionReconcileError`. One batch covers all changes, so the collection publishes one `.reset`, or nothing when its members and their order stay. A kept child keeps its instance and `current`. Each removed child is destructed when it is Constructed, and then disposed, after the `.reset`. Duplicate keys, a disposed collection and a nested reconcile are refused before any change. `COMP-067` to `COMP-069` cover it (spec/06 §4.5, ADR-0451, #578).

- `KeyedCompositeVM<Key, Child>` is a composite that opens one child per key: a tab, a mode or a selected kind. `open(_:create:)` selects the child of a key, or creates, adds, constructs and selects a new one. With the default `KeyedRetention.disposeInactive`, the previous child is then removed, destructed when it is Constructed, and disposed; `.retainAll` keeps it. A failed create or construct keeps the previous child. `get(_:)` and `activeKey` read the keys, and `close(_:)` ends a child. Both calls throw `KeyedCompositeError.operationInProgress` while another one runs. A child that leaves in another way loses its key and is not disposed. A reconstruct selects the active key again. `KEYED-001` to `KEYED-005` cover it (spec/06 §10, ADR-0452, #618).

- `AsyncRelayCommand.whenIdle()` waits until the run in flight has settled: its body has ended, `isExecuting` is false and the completion `canExecuteChanged` was sent. It replaces a poll of `isExecuting` before a restart or a disposal: call `cancel()`, await `whenIdle()`, then `dispose()`. It never throws and returns at once on an idle or disposed idle command. A cancelled waiting task keeps waiting, as for `Task.value`. The member is on the class only, not on `AsyncCommand` (spec/04 §10.7, ADR-0468, `CMD-029`, `CMD-030`, #1617).

- `NOTIF-025` conformance test: a `NotificationVM` decay tick raises `RemainingTime`, then `Opacity`, and no tick interval raises no tick change (ADR-0316, #1859).

### Changed

- The `HIER-011` conformance tests also check the removal of a node that is not a child (ADR-0497, #1773). No source change.

- Conformance tests `COMP-066` and `GRP-019` for a deferred batch `Reset` that fails after a failed operation (ADR-0408, #2592). Swift subscribers cannot fail, and the tests check that the failed add delivers the `Reset` once; no source change.

- Internal: a property change no longer copies the subscriber array of its local `propertyChanged` stream. `VMxConcurrentSubject.send(_:)` iterates a copy-on-write snapshot of the entries, so the notification allocates no array. No public member changes (#2501).

- An overflow of an enabled development drain bound with no `diagnosticHandler` calls `preconditionFailure`, so it traps in every build, not only DEBUG (#2502). A default DEBUG hub traps as before; a release hub has the bound off by default.

- **Breaking:** `NotificationHubProtocol` gains the requirement `postWithoutWaiting(_:)`; a
  type outside VMx that conforms to the protocol must implement it (ADR-0300).

- Internal: `RelayCommand` and `RelayCommandOf` share one internal core for the trigger, notification and disposal code, and the command wrappers keep their disposal state in one internal type. No public member changes (#1932).

- Internal: one disposal-refusal marker, one thread key, one one-shot latch and `withLock` sections replace repeated Swift code. The dynamic type name of a `GroupVM` disposal refusal's inner error is now `ContainerDisposalAdmissionError` (#1947).

- `clear()` on an empty `ObservableDictionary`, `CompositeVM` or `GroupVM` no longer raises a local `Reset`, publishes a hub `Reset` or dirties a batch (ADR-0292, #1781).

- A `TokenPagedComposition` load whose page is empty no longer publishes a `Reset` collection event. It still publishes the `items`, `currentToken` and `hasMore` notifications and re-signals both commands (ADR-0287, spec/21 §6.2, `COL-078`, #2310).

- `COMP-057`: a disposed composite or group refuses membership changes (ADR-0285, #1800).

- Structural calls send the receiver's `TreeStructureChangedMessage` before the moved child's `Parent` message, so a change made by a `Parent` subscriber is published after the call's own structure message (ADR-0284, `HIER-049`, #1908). Counts and values are unchanged.

- Document that the caller owns `TokenPagedComposition` items; the pager never disposes them (ADR-0273, `COL-077`). No behavior change.

- Internal: the one-step is-current setter and the unused `toFinal` and `CodingKeys` of the lifecycle transition table are removed. No public member changes (#1935).

- The five built-in commands of `ComponentVMBase` (`selectCommand`, `deselectCommand`,
  `selectNextCommand`, `selectPreviousCommand` and `reconstructCommand`) are built on
  their first read instead of in `init` (#1609). The getters keep their names and types,
  return the same instance on every read, and a command read after disposal is disposed.
  The predicates, tasks and triggers are unchanged.

- **BREAKING:** the `onDestruct` hook of every Swift builder, options struct
  and initializer is now `() throws -> Void` (#1599). The six builders'
  `onDestruct(_:)` setters, the `onDestruct` property and initializer
  parameter of `ComponentVMOptions`, `ComponentVMOfOptions`,
  `CompositeVMOptions` and `GroupVMOptions`, and the `onDestruct` parameter of
  the `ComponentVMOf` initializers, `CompositeVM`, `CompositeVMOf` and
  `GroupVM` now accept a throwing closure. A throwing destruct hook rolls the
  view-model back to `Constructed` (spec/02 §2.5, `LIFE-014`), as the
  `onConstruct` hook already does. Existing non-throwing closures compile
  unchanged. Migration: code that stores one of these options' `onDestruct`
  value in a `() -> Void` variable, or calls it directly, must type it as
  `() throws -> Void` and write `try` at the call.

- **Breaking:** when a failed container change also fails its lifecycle
  compensation, the reported error now carries the original failure and the
  first compensation failure (ADR-0218, spec/06 §4.2, #1305, `COMP-040`).
  Swift returns
  `ContainerOwnershipError.attachmentFailed(ContainerRollbackError)`, with
  `originalError` and `compensationError`. Before, the payload was the
  compensation error. A caller that casts the `attachmentFailed` payload to
  its own error type must now unwrap
  `ContainerRollbackError.compensationError` or `originalError`.

- The construct walk of a composite or group now counts members only
  (ADR-0186, spec/06 §5.1, #1313). It checks membership before it starts or
  joins a child, and again after the child settles. A child that a removal or
  a failed add takes out during the walk does not roll the container back, and
  the walk does not construct a snapshot child removed before it reaches it.
  `COMP-047` and `GRP-015` cover the four removal cases.

- A container membership change never waits for another thread's membership
  transaction (ADR-0187, spec/06 §4.2, #1314). While any thread holds the
  transaction, add, insert, index replacement, population, transfer detach,
  remove, `removeAt` and `clear` fail at once with the "membership
  transaction in progress" error and change nothing. Disposal still waits.
  `COMP-048` and `GRP-016` cover the rule. Before, `CompositeVM` and
  `GroupVM` waited. The result forms return
  `ContainerOwnershipError.attachmentFailed`, `remove(_:)` returns `false`,
  and `removeAt(_:)` and `clear()` return with no change. A refused
  `add(_:)` now traps in a debug build, where it waited and succeeded
  before. In a release build, `add(_:)`, `insert(_:at:)` and
  `replace(at:with:)` return with no change and no signal. Use `addResult`,
  `insertResult` or `replaceResult` to see the refusal.

- **Source-breaking:** `ObservableDictionary.keys1` and `keys2` now return a
  read-only `ReadOnlyObservableList<TKey>` (#1316, ADR-0193, `COL-070`). The
  view reads and notifies as before, but it has no mutator and no batch
  member. Before, it was the backing `ObservableList`, and a caller edit made
  it disagree with the entries. Migration: change an `ObservableList<TKey>`
  annotation on a key view to `ReadOnlyObservableList<TKey>`. Change keys
  through the dictionary.

- **BREAKING:** `walk(_:)`, `walkExpanded(_:)` and `find(_:where:)` are now
  `throws` (#1060, #1413, ADR-0170, spec/13 §6.1). They throw
  `HierarchyError.invalidFactoryOutput` when they reach a `HierarchicalVM`
  whose lazy children factory returns invalid output. Before, they trapped. The
  node keeps no children cache, and a later walk retries the factory. The
  `children` accessor and `isLeaf` still trap on such output. Migration: write
  `try` at each call site, and handle or propagate the error.

- `setModel` and deny open an update publication scope only when the commit
  changes the error map (ADR-0215, spec/20 §5.5, #1426).

- A non-strict `FormVM` update no longer compares the model with the
  snapshot (ADR-0216, spec/20 §5.2, `FORM-045`, #1355). A non-strict
  `setModel` runs the equality once, and a non-strict deny not at all.

- **BREAKING:** The `NotificationVM` and `ConfirmationVM` designated
  initializers are now generic over `S: NotificationScheduler` (#1347). This
  is source-breaking for a subclass of the `open` class `NotificationVM` that
  overrides `init(notification:hub:scheduler:lifespan:tickInterval:)` with a
  `VirtualTimeScheduler` parameter. Such an override no longer compiles, and it
  must be declared generic over `NotificationScheduler`. Callers that only
  construct the VMs are not affected. ADR-0225 records this decision and its
  version consequence: the change ships in this major release.

- **BREAKING:** `ReadonlyComponentVMOfBuilder` no longer has `modelEquals(_:)` or
  `onModelChanged(_:)`. Their closures ran only on an internal model change,
  so a consumer could set them with no effect (they shipped from 2.6.0 to
  3.24.0). `Equatable` models still use `==` to suppress equal assignments.
  Remove the calls. (#1598)

- **BREAKING:** `TokenPagedComposition.loadMoreCommand` and `refreshCommand`
  are now `public private(set) var` (#2316). Assigning either command from
  outside the pager no longer compiles. An assigned command was never
  disposed by the pager. Migration: remove the assignment, and build the
  pager with the fetch and options you need.

- `CMD-021` disposal step and `NOTIF-023` conformance tests (#1847).

- `DISP-015` conformance tests (#1839).

- Disposing an `AsyncRelayCommand` now sends one `canExecuteChanged`
  notification once the command is inert, so a bound control shows the disabled
  state (spec/04 §10.2, ADR-0311, `CMD-025`, #1849).

- Container membership checks use an identity index (#2503).

- Internal: `ForwardingComponentVM` and `ForwardingCompositeVM` share the four selection rules in one internal `ForwardingSelection`, and `tools/check-swift-forwarding-overrides.py` fails when a base view-model member has no override in a decorator and no reviewed allowlist entry (#1933).

- Internal: the 13 view-model builders share one internal core for the name, hint, hub and dispatcher settings and their checks, and `ReadonlyComponentVMOfBuilder` reuses the writable builder's state. No public member changes (#1931).

- Internal: the test-only seams named `...ForTesting` compile only in debug builds (`#if DEBUG`), so a release build stores none of them and takes no lock to read one (#1934).

- Internal: `ComponentVMBase.swift` is split into the base class, container
  ownership, the child walk, `ViewModelType` and `VMxConcurrentSubject`, and the
  base class, the builders, `ChildOrder`, `CollectionChangedMessage` and the
  aggregate child enumeration moved to the same areas as in the other flavors.
  No public API or behavior changes (#1945).

- `CompositeVM` and `GroupVM` find an added child's index from the end of the list, and a population finds each child at its append position, so adding `n` children costs `O(n)` instead of `O(n²)`. Each child is still reported at its list index (#2503, #2743).

- Document that an empty `FileFilter` extension list means no restriction
  (ADR-0444).

### Deprecated

- `FormVMBuilder.withDefaultServices()` is deprecated; `build()` already defaults the hub to `NullMessageHub.INSTANCE` (ADR-0327, #1586). 5.0.0 removes it.

- `INSTANCE` on `NullMessageHub`, `NullDispatcher`, `ImmediateDispatcher`, `NullDialogService`, `NullLocalizer` and `NullNotificationHub`: use `shared` (ADR-0348, #1948).

- `FilteredCursorPolicy.preserveIfVisible` is deprecated: it behaves exactly like `clear`, so use `clear`. `COMP-033` now covers all three policies (ADR-0443, #1764).

### Fixed

- Adding a view-model to a container refuses an owner that sits under one of its members. Before, the add checked only the container parents, so the owner cycle through the member was accepted. The refusal comes before any change (spec 02 §7.1, ADR-0510, `LIFE-027`, #3259).

- A deferred disposal of a `CompositeVM` or a `GroupVM` ends its reactions at the `dispose()` call, as the other flavors do. Before, Swift ended them when the deferred disposal started (spec proposal R13.3, #3311).

- A change that a `DiscriminatorVM.activeChanged` subscriber makes while it receives a key is delivered after that key has reached every subscriber. Before, a later subscriber received the new key first and the old key last. A disposal inside a `DerivedProperty.valueChanged` or `DiscriminatorVM.activeChanged` delivery now drops the waiting change (spec 15 §4.3, spec 22 §3, ADR-0509, `DPROP-021`, `DISC-011`, #3262).

- A lifecycle call from another thread waits while the VM still publishes the settled status of its last transition, and the state after that transition decides it. Before, a thread that saw `.constructed` could get `StatusTransitionError` from its next `destruct()` or `reconstruct()`. A call on the delivering thread, and a call whose wait would close a wait-for cycle, are still refused at once. A repeat of the settled operation from inside the delivery, such as `construct()` while `.constructed` is delivered, is a no-op and no longer throws (spec 02 §2.4 and §4, ADR-0487, `LIFE-026`, #3162).

- Two owners on two threads no longer both register one member. `ownMember(_:)` checks the member's owner and records the new owner as one step, and traps when another view-model registered the member first (spec/02 §7.1, ADR-0403, `LIFE-025`, #2985).

- A subscription of `observeProperty` delivers one value at a time and no older value after a newer one when the property changes on more than one thread, and its last value equals the property when no notification is in progress. Before, it could deliver an older value last, and a change during the first read waited for that read. A change that a subscriber makes is delivered after the value that it handles (spec 05 §2.4 rule 8, ADR-0478, #3025).

- A change that an `ExpandableState.isExpandedChanged` subscriber makes while it receives a value is delivered after that value has reached every subscriber. Before, a later subscriber received the new value first and the old value last. `isExpanded` still changes at once (spec 05 §8, ADR-0474, `EXP-011`, #3150).

- A container now waits for a forwarding-decorator child whose wrapped view-model runs its hooks in the background. Before, the container failed with `ChildTransitionError` (#2992).

- A fixed aggregate slot refuses a view-model that another view-model registered with `ownMember(_:)`, with `ContainerOwnershipError.inconsistentParent`, before it changes any slot. A refused population, and a refused `CompositeVMOf` attach, no longer disposes such a member: the candidate cleanup skips it (spec 08 §2, ADR-0407, `AGG-009`, #2588).

- `CompositeVM`, `GroupVM` and `HierarchicalVM` refuse a view-model that another view-model registered with `ownMember(_:)`, before they change anything. An add, insert or replace on a composite or group fails with `ContainerOwnershipError.inconsistentParent`; `addChild(_:)` and `reparentChild(_:)` fail with `HierarchyError.invalidReparent`, `attachMany` rejects the item as `attachmentFailed`, and a children factory that returns such a view-model fails with `HierarchyError.invalidFactoryOutput`. Before, the view-model got a second owner. The owner-cycle check of `ownMember(_:)` now also goes up through a hierarchical parent, so it traps on every ancestor of the registering node (ADR-0236 §2.1, #2145).

- `ownMember(_:)` traps on a view-model that has a composite, group or aggregate parent, or that another view-model registered, and on an owner above the registering view-model (ADR-0009); a refused call registers nothing. Registering a member again from the same view-model keeps one registration, and each member records its owner until the owner takes its members for disposal. The internal `ownMemberRefusal(_:)` reports each refusal for tests (spec 02 §7.1, ADR-0403, `LIFE-025`, #2587).

- A `CompositeVMOf` population that the attach step refuses before any child construct starts now disposes its unowned candidates (#2299, ADR-0286, `COMP-058`).

- A confirmed modeled-CRUD Update or Delete runs only on the item current when the prompt opened; a selection change while the prompt is open skips the action (ADR-0283, `COMP-056`, #1906).

- A modeled leaf's setter prepares the hint, commits `Model` and `ModeledHint` together, then notifies. A failing hinter changes nothing, and a nested assignment supersedes the outer hint notification and callback (ADR-0282, `CVM-013`, #1879).

- Batch attachment: a structural root that gains a parent hands its parked items to the new structural root, and a resent parked instance is reported once (ADR-0281, `HIER-047`, `HIER-048`, #1880).

- A cross-thread notification-hub `Post`, `Resolve` or `Dispose` wait joins the wait-for graph. A cyclic wait is refused and returns at once; its snapshot is delivered later, in order (ADR-0280, `NOTIF-024`, #1877).

- A failed built-in `reconstruct()` is reported on its command's `errors` channel,
  once per failed execution, instead of being dropped by `try?` (ADR-0263, #1920,
  `CVM-012`). `ReconstructCommand.execute()` still returns normally, and the VM
  still rolls back. A construct phase that fails after a background child settles
  reports on the same channel. A composite or group reconstruct reports on its own
  command. Before, `execute()` dropped the failure. A background child's own
  construct failure still reaches its parent as a rollback with no error, as
  ADR-0109 records.

- `CompositeVM` and `GroupVM` guard their batch level and dirty flag with one lock,
  so batches that open and close on several threads keep an exact level, and a
  change that races the outermost close still produces its one reset (#2289; the
  same race was fixed in C# by #1344). Before, two closes at once could leave the
  level above zero, which suppressed later change notices.

- Nested structural calls during publication are refused (ADR-0264, ADR-0266,
  #1915, `GRP-018`, `COMP-055`). Every structural mutator of `CompositeVM` and
  `GroupVM`, `move` included, holds the membership transaction through its
  publication. A structural call on the same container made by a subscriber, or
  from another thread during that publication, fails before it changes anything:
  the throwing forms throw `ContainerOwnershipError.attachmentFailed`, and
  `remove(_:)` returns `false`. Before, `move` held no transaction, so a nested
  `remove` published ahead of the outer `move`, and a batch `Reset` was published
  with no transaction open, with the same inversion. A batch `Reset` that
  completes while a transaction is open on its container now waits for that
  transaction to end.

- A cancelled delayed action releases the captures it holds when it is cancelled,
  not at its due time. This covers `DelayedTask` and the notification timers
  (#2324). Before, a cancelled action stayed alive in the scheduler until its
  due time. A cancelled action still never runs.

- `TokenPagedComposition`: a load or refresh whose auto-construct fails throws the
  construct failure and destructs the items it constructed, in reverse order
  (spec/21 §6.2, ADR-0261, #1907, `COL-075`). A failed compensation throws
  `ContainerRollbackError`. Before, the earlier items stayed `constructed` outside
  `items`.

- `ContainerRollbackError.description` no longer says "container change". A
  token-paged load or refresh throws it too, so it now starts "lifecycle operation
  failed: " (ADR-0261, #2306). The fields are unchanged.

- An eager `HierarchicalVM` constructs its direct children through the
  child-transition walk (spec/02 §6.1, ADR-0189). A disposed child is skipped, so
  a parent whose child was disposed can `construct()` and `reconstruct()` again
  instead of throwing "Cannot construct from state Disposed" (#1919). A child
  already `Constructing` is joined, not restarted, and the parent waits for it;
  before, the call threw "Cannot construct from state Constructing." A parent now
  stays `Constructing` until a child whose construct is still in flight settles.
  Before, the parent reached `Constructed` first (spec/18 §3). If that child then
  fails, the parent rolls back to `Destructed` with it; before, the parent stayed
  `Constructed` while the failed child was `Destructed`. A child hook that
  disposes the parent stops the walk, and no later sibling starts. The regression
  tests are in `HierarchicalConstructionTests`.

- `NOTIF-021` conformance tests (#1875, ADR-0257). A `NotificationVM` timer or
  decay-tick failure never reaches the scheduler, and Swift subscribers cannot
  throw, so Swift's behavior is unchanged. The tests pin the expiry, decay-tick
  and dismiss timelines with no failing subscriber.

- A child-transition walk that lists its own view-model, or that would join a
  view-model whose walk waits back on it, throws `ChildTransitionError` and
  starts no child (#1962, ADR-0255, `LIFE-023`, `LIFE-024`). Before, the walk
  joined the transient view-model, and it stayed `.constructing` with no error.

- A subclass of `ComponentVMOf` whose model is `Equatable` no longer has to pass
  `modelEquals` to its initializer (#1600). The `Equatable` initializer was a
  convenience initializer, so a subclass that called
  `super.init(name:initialModel:hub:dispatcher:)` either failed to compile or,
  with a stored property, failed to link. The initializer is now a designated
  `init(...) where Model: Equatable` in the class body and sets `modelEquals`
  to `==`. Builder-built view models and the identity default for non-`Equatable`
  class models are unchanged. The Swift API check reports the new initializer
  as added to `ReadonlyComponentVMOf`, which inherits it, and to
  `ForwardingComponentVM`, which declares its own `init(_:)` and does not inherit
  it. The digester reports both, so both are allowlisted in
  `langs/swift/api/breakage-allowlist.txt`.

- `LocalizedError` conformance for the seven public error types that have a
  `description`: `BuilderValidationError`, `StatusTransitionError`,
  `CompositeMembershipError`, `ContainerRollbackError`, `ChildTransitionError`,
  `MessageHubOverflowError` and `ObservableDictionaryError`. Each
  `errorDescription` returns the type's `description`, so
  `error.localizedDescription` names the missing builder field (spec/10 §3)
  and no longer shows Foundation's generic text (#1596). `description`,
  `missingField` and every initializer are unchanged.

- `LocalizedError` conformance for the seven remaining public error types:
  `DerivedPropertyError`, `DerivedPropertySourcesError`, `TreeSelectionError`,
  `HierarchyError`, `ContainerOwnershipError`, `KeyedServicedCollectionError`
  and `VMCollectionIndexError`. Each case has a message, so
  `error.localizedDescription` no longer shows Foundation's generic text.
  `ContainerOwnershipError.attachmentFailed` shows the wrapped error's message
  (#2327). Cases, payloads, `Equatable` conformances and `String(describing:)`
  output are unchanged.

- `TokenPagedComposition.loadMoreCommand` and `refreshCommand` no longer race
  when a first read runs with `dispose()` on another thread (#1922). Both were
  `lazy var` properties, so each thread could create its own command, and
  Thread Sanitizer reported the race. `init` now builds both commands, with the
  same predicates and tasks as before. The declarations keep their type and
  access level, and the public API is unchanged.

- `walk(_:)`, `walkExpanded(_:)`, `find(_:where:)`, `HierarchicalVM.depth` and
  the path-cache invalidation of a `HierarchicalVM` no longer recurse once per
  tree level. A tree deeper than the call stack no longer overflows it. Walk
  order, the timing of child reads and the factory error rule (ADR-0170) are
  unchanged (spec/13, #1912). Materializing the children of a `HierarchicalVM`
  no longer builds a set of all its ancestors for each node, so a deep tree
  materializes in less time.

- `HierarchicalVM.invalidateSubtree()` no longer recurses once per tree level,
  so a materialized tree of any depth can be invalidated on a thread with a
  small stack. Each node keeps a weak link to its tree root (ADR-0247,
  ADR-0248, #1912). Attaching a child, materializing children and moving a
  child from another tree read that root in O(1) instead of walking up to it,
  so building a chain of N nodes takes time linear in N. Only a move within the
  same tree walks the ancestors, to check for a cycle. When a root is released
  while its subtree is still held, the subtree's root link is nil, and a lookup
  walks the parent links up to the topmost live ancestor, the root of the
  surviving subtree, at O(depth) per lookup (ADR-0249, which amends
  ADR-0248 §2.3). Moving or detaching a subtree restamps it with its new root in
  the traversal that clears its path caches. Walk order, error texts and the
  cycle rule (HIER-018) are unchanged.

- `AsyncResourceVM.load()` and `reload()` start no loader when they run from an
  observer of the `Disposed` publication. The VM's `status` already reads
  `Disposed` at that point, but the disposal flag was set later, so the intent
  used to start the loader and leave `state` at `Loading`. The start is now
  refused while `status` is `Disposed` (ADR-0244, #1851, `ARES-011`).

- `selectCommand` and `deselectCommand` re-raise `canExecuteChanged` when the VM's
  `isCurrent` flag or its parent link changes. A select, a move of `Current`, or a
  container add or remove used to leave a bound control with a stale `canExecute()`
  until the next lifecycle transition (ADR-0242, #1755, `CVM-011`).

- `whenPropertyChanged`, `propertyValueChangedMessagesFor` and `subscribeValue`
  match a forwarding decorator by its canonical ownership identity, through
  nested decorators. A helper given a decorator used to match no message, and
  its subscription stayed empty. The signatures are unchanged (ADR-0233, #1911,
  `FWD-007`).

- A discard-mode retry cancelled from a value-less `Error` restores
  `Error`, not `Idle`, as the other flavors do (ADR-0228, #671).

- `RelayCommand`, `RelayCommandOf` and `ModeledCrudCommands` no longer have a data
  race between `dispose()` and `canExecute()` (#1567). The disposal flag had no
  lock. Thread Sanitizer reported the race during a `FormVM` teardown, which
  failed the Swift `thread sanitizer` job on unrelated pull requests. Disposal
  now uses a lock, as `DecoratorCommand` already did, and `dispose()` is
  idempotent under concurrent calls.

- A child's parent link no longer has a data race (#1546). A container wrote
  `_parent` and `_ownershipParent` under its own locks, while the child read
  them from `dispose()` under its lifecycle lock and from its selection API
  under no lock. Thread Sanitizer reported the race for a group add rollback
  and a concurrent `dispose()`. Now a leaf lock on each VM guards both links
  and `_forwardingOwner`, and a container sets, checks and clears the two links
  as one step. `GroupVM` and `AggregateVM1` to `AggregateVM6` now create their
  internal parent object in `init`, so two threads can no longer create two.

- A container walk that waited for a background child or for a late add now
  continues on the container's own foreground dispatcher (ADR-0218, spec/02
  §6, #1326). Before, later sibling starts, the `Current` change and consumer
  callbacks ran on the dispatcher of the child that settled last. A walk whose
  children settle at once still finishes on the caller.

- A walk that waited now always commits on the container's foreground
  dispatcher (ADR-0218 rule 3, #1557). Before, a resumed walk could end before
  `construct()` or `destruct()` registered its commit step. The commit step and
  the terminal `Constructed` or `Destructed` publication then ran on the
  caller. C# and Python already schedule this step on the foreground.

- An add now ends its start attempt after it ends its membership transaction
  (ADR-0218, spec/06 §5.1, #1371). A container that a late add resumes
  publishes `Constructed` outside that add's transaction, so a `Constructed`
  subscriber can add a child.

- A container whose construct hook a foreign `dispose()` superseded no longer
  calls its children factory, and its `construct()` returns without an error
  (ADR-0218, spec/02 §2.4, #1369). An `add()` during disposal still fails.

- A walk or an auto-construct add no longer fails when another thread starts
  the same child between its status check and its start call (ADR-0218,
  spec/02 §6, spec/06 §5.1, #1370, #1375). The walk joins that transition,
  and the add leaves it to the walk.

- A failed add, insert, replacement or population that started a background
  child now returns that child to `Destructed` once its construct settles
  `Constructed` with no parent (ADR-0218, spec/06 §4.2, #1372, `COMP-054`,
  `GRP-017`). Before, the child reached `Constructed` with no parent.

- `Current(selector)` now receives the live membership, so it can pick a late
  child (ADR-0218, spec/06 §3.2, #1312, `COMP-053`).

- The `_notifyPropertyChanged` and `_raisePropertyChanged` helpers of a
  `ForwardingComponentVM` or `ForwardingCompositeVM` now act on the wrapped VM
  (#1352). Before, they sent on the decorator's own subject, which no
  `propertyChanged` subscriber could see, and the hub message named the
  decorator. Now the hub message names the wrapped VM, and the decorator's
  `propertyChanged` emits the name once.

- A construct hook that raises after it started the container walk no longer
  lets the walk's commit step set `status` to `.constructed` (ADR-0186,
  spec/06 §5.1, #1374). The commit step checks for an abandoned or stopped
  walk under the lock that writes the status. An abandoned walk now commits
  nothing.

- While disposal of a composite is requested or deferred, `setCurrent(_:)` on
  a non-member, or on a disposed child, now throws the `.disposing`
  `CompositeMembershipError`, not `.nonMember` (ADR-0217, #1423). The
  disposal refusal applies before the non-member refusal, as in C#, Python,
  TypeScript and Rust, and `canSetCurrent(_:)` returns `false`. After
  `Disposed`, a non-member selection also throws `.disposing`; a member
  selection stays an inert no-op.

- `CompositeVM.removeAt(_:)` and `GroupVM.removeAt(_:)` no longer trap on an
  index outside `[0, count)` (ADR-0217, #1349). They change nothing and emit
  nothing, as `insert` and `replace` do for a refused index.

- An aggregate population that its ownership preflight refuses now disposes
  the candidates it built (#1324). The old slots and parent links stay. A
  candidate that has a parent, that another ownership transaction holds, or
  that owns the aggregate is not disposed.

- `attachMany` now indexes the materialized subtree of each attached item
  (#1320, ADR-0212, `HIER-042`..`HIER-044`). A later item in the same batch
  can name any node of that subtree as its parent; before, it became a
  `.missingParent` orphan. A descendant key that is already in the tree, or
  that an earlier item in the batch claimed, rejects the item as
  `.duplicateExistingKey` or `.duplicateBatchKey`, so a batch no longer adds a
  second node for a key. An item that is a node of an earlier item's subtree
  is rejected as `.alreadyAttached` in either batch order, never as a
  duplicate, so `duplicates` never holds a live node. A parent key that names
  the item's own descendant is now a `.cycle` rejection instead of a parked
  orphan. Children that `addChild` materializes from a lazy factory join the
  index in the next batch.

- `AggregateChangeStream` now delivers each envelope to its subscribers in
  subscription order, for item, structural, final `Batch` and completion
  delivery (ADR-0192, spec/21 §9.5, #1310, `AGCH-011`).

- `NotificationVM` and `ConfirmationVM` keep `remaining` and `opacity` from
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
  descendant. A refused call reports `HierarchyError.disposed`;
  `attachMany` rejects every item and the invalidation methods return without
  a change.

- A `CompositeVM` or `GroupVM` now sends no `CollectionChangedMessage` once
  its disposal is requested, also when the disposal is deferred (ADR-0190,
  spec/01 §1.4, #1351). A local subscriber or `onCurrentChanged` callback
  that disposes the container now suppresses the hub message of that change.
  In a transfer whose old container disposes itself, the hub receives only
  the new container's `Add`.

- `FormVM` no longer holds a lock while its equality, validators,
  snapshotter or `resetOnApproved` run (ADR-0215, spec/20 §5.4, #1427). A
  callback that waited for another thread that called the same form
  deadlocked. Another thread's reads now return the committed state at once,
  and its calls no longer wait for the callback. An update that another
  thread's commit overtakes runs again as a new call.

- A `setModel` or deny from another thread while an approval runs its
  post-persist callbacks now commits at once, and a configured reset
  overwrites it (ADR-0215, spec/20 §5.3, #1452). Before, it committed after
  `onApproved`, and its model stood.

- A `dispose()` whose wait for a publication scope is refused now wakes the
  waiting calls at once, and they find the form disposed (ADR-0215, spec/20
  §5.5, #1426). Before, they woke when the publisher's scope closed.

- `PagedComposition` paging calls after `dispose()` are inert (#1299,
  ADR-0214). `pageSize` and `currentPageIndex` writes, the four move calls and
  `setSource(_:)` change no state and emit nothing. Reads keep the last page.
  This replaces the documented behavior that direct paging stays available.

- `AggregateChangeStream` holds no gate while it calls the membership source's
  `subscribeMembership` and `snapshot()`, the item selector, a selected
  publisher's `sink` or a cancellation (#1325, ADR-0214, `AGCH-012`). A source
  that raises its structural callback under its own lock no longer deadlocks
  the aggregate during `init`, a structural reconciliation or `dispose()`.

- Disposing the current child of a composite now clears the composite's
  `current` before `dispose()` returns (ADR-0189, #1317). The composite
  publishes the change once and calls `onCurrentChanged` with `nil` once. The
  disposed child reads `isCurrent` false. A disposed child can no longer
  become current: `setCurrent(_:)` throws the non-member
  `CompositeMembershipError`, and the `current` setter traps.

- A composite, group or aggregate that holds a directly disposed child now
  destructs, constructs and reconstructs (ADR-0189, #1383). Container walks
  and the child-transition helper skip a disposed child. Before, every
  `destruct()` failed and the container stayed `Constructed`.

- A non-`nil` selection while a composite is `Destructing` now changes
  nothing and raises nothing (ADR-0188, #1425). `destruct()` and
  `reconstruct()` therefore return with no current child, also when an
  `onCurrentChanged` callback or a child's destruct hook selects a child.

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

- A `FormVM` approval started from a preparation callback or an
  `errorsChanged` sink of `setModel` or deny now starts its persister after
  the outermost update sends all queued notifications (ADR-0180, spec/20
  §5.4, #1173). Before, it started in queue order, before the outermost
  update's own notifications. Queued notifications of nested calls are now
  dropped once the form is disposed; before, they could arrive after
  `dispose()`.

- A `FormVM` call that waits for another thread's publication scope is now
  recorded in the one wait-for graph (ADR-0176, spec/20 §5.5, #1170). Before,
  a sink that sent on a hub while another thread drained it could hang both
  threads. This happened when a subscriber on the draining thread called
  `setModel`, deny or `dispose()` on the form. The publishing sink could be an
  `errorsChanged`, `onApproved`, reset or settlement `canExecuteChanged`
  sink. Now the wait that would close the cycle is refused. A refused
  `setModel` or deny prepares, joins the publisher's queue, and returns before
  it takes effect. The publisher replays it when its outermost scope ends. A
  refused `dispose()` marks the form disposed and returns. The publisher then
  completes the channels and disposes the commands after its outermost scope.
  When the hub wait comes first, the send is refused instead, as before.
  The form's notifications are unchanged in both cases.

- Another thread's approval admission now waits for a `FormVM` publication
  scope, as in C# and Python (ADR-0176, spec/20 §5.5). A refused wait admits
  the call at once. A failed settlement now holds a scope over its
  `canExecuteChanged`, and it waits for another thread's scope before it
  clears the in-flight mark. Two threads can hold scopes after a refused
  settlement wait, so each publisher keeps its own queue and
  pre-publication window.

- `FormVM.dispose()` no longer completes the channels while another thread
  delivers an approval admission's `canExecuteChanged` or an `approveErrors`
  value (spec/20 §5.5, ADR-0176, #1228). Neither delivery opens a
  publication scope. Before, `dispose()` tore the form down at once. Now
  both deliveries count as active, as an update already did. `dispose()`
  marks the form disposed and returns, and the delivering thread completes
  the channels when the delivery returns, as in C# and Python.

- `MessageHub.batch` called by a borrower on a disposed hub now runs its body
  with no new borrowed scope (#1230, spec/03 §3.3, §4.2 rule 3). C#, Python
  and Rust already did this. Before, the call nested another borrowed scope.
  Only the borrower's own outer exit could finish the disposal, so no other
  thread saw a difference.

- `replaceResult(at:with:)` and `replace(at:with:)` keep the replaced child
  owned until the commit (#1219). The commit now frees the child and clears
  `current` in one locked section, as `removeAt` does. Before, the method
  freed the child first and cleared `current` only at the end. A construct
  hook of the replacement could adopt the freed child into another
  composite and select it there. The commit then reset the child's
  `isCurrent` flag while the other composite kept it current. A hook that
  adopted the child and then failed left it in both composites. Now the
  adoption fails while the replacement is in progress. A failed replacement
  still restores the child and `current` with no notification.

- `selectComponent(_:)`, `selectChild(_:)` and the `asyncSelection` delivery
  now check `Constructed` again at the commit, under the coordination lane
  and the membership gate (spec/06 §3.1, #1220). Before, they read the
  child's status once, before the commit. A destruct on another thread in
  between let the call select a `Destructed` child. Now `selectComponent`
  throws `CompositeMembershipError`, and `selectChild` and the delivery do
  nothing.

- A wait for another thread's child ownership gate is now recorded in the one
  wait-for graph (ADR-0172, spec/03 §4.1, #1154). A structural operation
  holds a child's gate from reservation until commit or rollback, and the
  child's construct hook runs inside that interval. Before, a hook that
  transferred a child whose gate another thread held, or that joined a group
  transaction that thread owned, could hang both threads. Now the gate wait
  that would close the cycle fails before mutation: `addResult`, `insertResult`
  and population return `.failure(.attachmentFailed(_))`, and aggregate slot
  replacement throws. The edge is keyed on the gate object, not on the VM, so
  the end of a nested container's own membership transaction does not drop
  it. A contested gate that closes no cycle still blocks.

- `MessageHub` treats an open borrowed batch scope as a wait-for owner
  (ADR-0172, spec/03 §4.2, HUB-013, #1178). A drainer with an empty queue no
  longer waits for a borrowed scope: it releases the drain, and the last
  borrowed-scope exit drains what the bodies enqueued. A drainer with queued
  messages waits for a borrower with an edge in the wait-for graph. When that
  wait would close a cycle, it releases the drain, and the last borrowed-scope
  exit delivers the queued messages in FIFO order on its own thread. This is
  the documented HUB-010 limitation of spec/03 §4.2 rule 5. A borrower's own
  `send` enqueues and its `dispose()` records terminal intent, without a wait.
  The exit of an owned batch no longer claims the drain while a borrowed
  scope is open, and a borrower that exits while other borrowers remain wakes
  the waiters, so no waiter keeps an edge to it. Before, the drainer waited
  for the borrowed scope with no edge, and a borrower that then waited for the
  drainer hung both threads.

- A `construct()`, `destruct()` or `reconstruct()` call that starts during a
  view-model's inline dispose cascade now throws
  `StatusTransitionError(currentStatus: .disposed, …)` (ADR-0175, LIFE-021,
  spec/02 §7.2, #1174). The cascade is the part of `dispose()` that disposes
  the children of a `CompositeVM`, `GroupVM` or `AggregateVM1`…`AggregateVM6`,
  or the members a leaf registered with `ownMember(_:)`, before the VM
  publishes `.disposed`. The check runs before the idempotent no-op, so
  `construct()` from `.constructed` also throws. Before, the call published
  `.constructing` or `.destructing`, ran no hook and returned, so subscribers
  saw a transient status that ended only at `.disposed`. A child's or
  member's dispose hook, a subscriber and another thread all get the error.
  `canConstruct()`, `canDestruct()` and `canReconstruct()` are unchanged.

- Once the inline dispose cascade has started, no status other than
  `.disposed` commits (ADR-0175, #1167). A transition whose hook returned
  before the cascade no longer publishes `.constructed` or `.destructed`, or
  its rollback, over children the cascade disposed. This also drops a
  background commit queued on the foreground and drained during the cascade,
  a deferred child-walk completion and its commit-time seal, and the
  construct phase of `reconstruct()`. The superseded call returns without an
  error, as a call that `.disposed` superseded does, and a hook or child
  failure that was already propagating still propagates.

- `GroupVM` refuses another thread's add, insert, removal or transfer as
  disposal in progress while a deferred `dispose()` is handed off (#1153,
  spec/06 §4.2, spec/07). A `dispose()` inside the caller's own membership
  transaction is deferred, and the group calls `dispose()` again when the
  transaction ends. Before, the group cleared the deferral before that call
  admitted the disposal. In the gap, another thread's `addResult(_:)` could
  be admitted, and the disposal then disposed the new child, or waited for
  that thread's transaction. The deferral now stays set until `dispose()`
  admits the disposal, as in C# and Python. `CompositeVM` keeps its deferral
  set across the same handoff, from a transaction end and from a publication
  end (#1064). New regression tests cover both containers.

- `FormVM` no longer deadlocks when a `canExecuteChanged` sink on another
  thread calls `setModel`, deny or `dispose()` while a successful approval is
  published, or when an `onApproved` sink updates the form while such a sink
  waits (#1168, ADR-0174). `onApproved`, `approveErrors`, `errorsChanged` and
  `canExecuteChanged` of `approveCommand` and `denyCommand` now deliver
  through `VMxConcurrentSubject`, which holds no lock while a sink runs, as
  C# and Python do. A sink can therefore run on two threads at once, and a
  sink that updates the form on each `canExecuteChanged` while another thread
  edits it can recurse on its own thread. Sinks receive each value in
  subscription order; the spec does not require this (open decision §2.5).
  The public types of the commands do not change, and other commands keep
  Combine delivery.

- `FormVM` queues a `setModel` or deny that the approving thread makes from
  `resetOnApproved`, another callback of the approval's commit, or a
  settlement `errorsChanged` or `canExecuteChanged` sink (#1168, ADR-0174,
  FORM-039, FORM-040). Before, a `setModel` from `resetOnApproved` committed
  and delivered its notifications while the commit held the state lock. It
  could deadlock with a sink on another thread, and the reset then overwrote
  it, so the last `errorsChanged` map did not match `errors`. A deny from a
  settlement sink committed at once, so `onApproved` observers saw the
  reverted model. A queued call now runs its preparation (equality,
  validators, and the snapshotter for deny) when it is called, changes and
  publishes nothing, and replays in call order after `onApproved` is
  delivered. After a failed reset, it replays after the failed settlement's
  `canExecuteChanged` and before the failure is routed. A candidate equal to
  the live model is still queued. A nested update made during that
  preparation makes the outer call stale, so it is not queued. Each queued
  update now runs its validators once more, at call time.

- `VMxConcurrentSubject`, the internal subject behind `ComponentVMBase`
  property changes and the `FormVM` channels, now delivers in subscription
  order and reads a subscription's cancelled flag under its lock. It also
  honors subscriber demand, as `PassthroughSubject` does: a value sent while a
  subscriber has no outstanding demand is dropped for that subscriber. Before,
  it delivered every value, so a demand-limited subscriber broke. For example,
  `for await` over `propertyChanged.values` or `errorsChanged.values` trapped
  with "Received an output without requesting demand".

- `TokenPagedComposition`: a load that finds a terminal token when it starts now
  fetches nothing (#1161, ADR-0169). A refresh or another load could commit a
  terminal token after the load command was admitted. The load then refetched
  page 1 and appended it again, and `hasMore` stayed true. The load now changes
  nothing and does not supersede an in-flight refresh.

- `CompositeVM` selection follows ADR-0173 (spec/06 §4.3, #1145, #1150,
  #1201). No selection path opens, joins or waits for a membership
  transaction. The `current` setter, `setCurrent(_:)`, `selectComponent(_:)`,
  `deselectComponent(_:)`, the child `select()`/`deselect()` paths, the
  construct walk's assignment and the destruct clear commit under the shared
  lane and the membership gate, so they no longer wait for another thread's
  add, insert, removal or transfer. Before, a selection or a construct whose
  hook waited for that thread could stall until a timeout.

- `CompositeVM`: a child that an add, insert, replacement or population
  attached but has not admitted is not a member (ADR-0173 rule 2).
  `setCurrent(_:)` throws, and `canSetCurrent(_:)` and
  `canSelectComponent(_:)` return `false`. The walk no longer selects such a
  child. A moved child is admitted after its old parent's detach commit, so
  its `isCurrent` flag matches the destination's `current` (`COMP-006`).

- `CompositeVM`: while disposal is requested or deferred, a non-`nil`
  selection is refused and a `nil` clear still commits (ADR-0173 rule 3).
  The refusal also covers re-assigning the child that is already current, as
  in C# and Python. After `Disposed`, selection stays inert, also inside the
  composite's own hook, and `canSetCurrent(_:)` returns `true` for that
  inert assignment of a member or `nil`.

- `CompositeVM`: on the thread whose own membership transaction has not
  committed yet, every selection call is refused and the walk's assignment
  is a silent no-op (ADR-0173 rule 4). From the commit on, including the
  add's `collectionChanged` delivery, that thread can select, for example
  the child it just added. A construct walk that resumes inside the adding
  thread's uncommitted add now leaves `current` `nil` (#705).

- `CompositeVM`: `dispose()` from a thread that is publishing a selection
  returns at once (ADR-0173 rule 5). The disposal runs when the publication
  and any open transaction end, and the deferral stays set until `dispose()`
  admits it.

- `CompositeVM`: a detach clears `current` only while the detached child is
  still current, so a selection made after a transfer's detach stays
  (ADR-0173 rule 6). `remove`, `removeAt` and `clear` commit the clear in the
  same section as the detach.

- `CompositeVM` with `asyncSelection(true)`: the walk's assignment is
  synchronous, so the composite reaches `Constructed` with its pick current
  (ADR-0173 rule 7). The setter validates at call time and its delivery
  validates again.

- `CompositeVM.destruct()` always clears `current` (`COMP-005`, ADR-0173
  rule 8). Before, a destruct inside the composite's own transaction, or
  while disposal was deferred, skipped the clear without an error and
  reached `Destructed` with `current` still set. The clear also commits
  after the composite has published `Disposed`, as in C# and Python, for
  example when another thread's dispose, or the subclass's own destruct
  hook, disposes the composite while the destruct still runs.

- `CompositeVM` refusals use the existing channels: `setCurrent(_:)`,
  `selectComponent(_:)` and `deselectComponent(_:)` throw
  `CompositeMembershipError`, the `current` setter traps (ADR-0009), and
  `selectChild`/`deselectChild` are silent no-ops. The error's
  `description` now names the reason. For a non-member it reads "Cannot set
  current to 'X' in composite 'Y': not an admitted child of the composite."
  instead of "Cannot set current to 'X': not a child of composite 'Y'."

- `ObservableDictionary`: `delete(_:_:)` and `clear()` now update `keys2`
  before `keys1`, as an add does (#1075). A `keys1` subscriber now sees the
  updated `keys2`. Before, an entry that a `keys1` subscriber added during
  `clear()` was missing from `keys2`. A later add with the same key2 did not
  list it either. If a `keys2` subscriber changes the entries, `keys1` then
  lists only the keys that the entries use.

- `FormVM` no longer deadlocks when a validator re-enters the form, or a
  `canExecuteChanged` or `errorsChanged` sink calls `setModel`, while another
  thread admits an approval (#1057). A `setModel`, deny or approve call made
  from such a callback no longer sends while another update holds the state gate
  or its publication scope. The outermost update delivers the queued
  notifications after it releases the gate: error maps first, in commit order,
  then the other notifications in queue order. An approval admitted this way
  starts its persister after its `canExecuteChanged`. So these notifications now
  arrive after the nested call returns. They can arrive after a `dispose()` made
  in that callback. The nested call's hub messages are also sent after the gate
  is released. So they no longer hold the gate while they wait for another
  thread's hub drain whose subscriber reads the form. `setModel` now raises
  `canExecuteChanged` after the publication scope closes, as deny already did.
  `errorsChanged` is still sent inside the scope and keeps commit order across
  threads. This covers the notifications of `setModel`, deny and approval
  admission. The remaining deadlock, a `canExecuteChanged` sink that calls
  `setModel` during a successful approval's settlement on another thread, is
  fixed by the #1168 entry above.

- A lifecycle publication that waits behind another thread's drain now waits on
  the thread that holds the turn (#1056). Before, a hand-off released only the
  next waiter's wait edge. Later waiters kept an edge to the old drainer, so the
  shared wait-for graph could miss a real cycle. A waiter that delivered through
  `hub.send` could then wait for a hub drain whose subscriber waited for that
  waiter's hand-off. Both threads would then stop. This was a latent defect: the
  public API does not queue two foreign waiters on one VM today. The hand-off
  now points every queued wait at the new drainer, under the lifecycle lock. A
  redirected wait that would close a cycle wakes its waiter, and the drainer
  delivers that publication in FIFO order.

- `AggregateVM1`…`AggregateVM6` no longer dispose their components while their
  admitted `_onConstruct()` or `_onDestruct()` hook runs on another thread
  (#1063, LIFE-015). Before, a foreign `dispose()` during a construct hook also
  deadlocked. It held the aggregate transaction lock while it waited for the
  hook lease, and the hook needed that lock. The components are now disposed at
  the hook-lease boundary of the base `dispose()`, as for `CompositeVM` and
  `GroupVM`. The cascade reads the slots under the transaction lock only when it
  starts, so it disposes the slots that the hook committed. With no foreign
  hook, they are still disposed before the aggregate publishes `.disposed`
  (LIFE-013). No hook of the aggregate is admitted while that cascade runs. Two
  aggregates whose slot factories dispose each other no longer deadlock.

- A `CompositeVM` or `GroupVM` `dispose()` from another thread no longer
  disposes its children while the container's admitted `onConstruct` or
  `onDestruct` hook runs (#1062, LIFE-015). The child cascade and the members
  registered with `ownMember` now run at the hook-lease boundary of the base
  `dispose()`. A leaf's members wait for its admitted hook in the same way. The
  container publishes `.disposed` and waits for the hook to release its lease.
  Then it disposes its children in `destructOrder` and then its members, before
  `_onDispose()`. On a wait-for cycle, the hook's release runs this cleanup.
  With no foreign hook running, the children are still disposed before the
  container publishes `.disposed` (LIFE-013). No hook of the container is
  admitted while that cascade runs. A same-thread `dispose()` from inside the
  hook still disposes the children at once. A child walk whose owner is disposed
  starts no further child and does not run `after`.

- Doc comments now match the code (#791). `CollectionChangedMessage.senderName`
  says that `CompositeVM` and `GroupVM` messages carry the container's `name`,
  and `senderObject` names the container as a possible sender.
  The `DerivedProperty` header, `DerivedPropertyError.cannotSet` and
  `dispose()` docs say that a disposed property rejects writes.

- `ObservableDictionary`: an entry added from a `keys1` subscriber no longer
  puts `keys2` out of first-appearance order. `keys2` now updates first, so a
  `keys1` subscriber already sees the new key2. When a `keys2` subscriber
  changes the entries, the new key1 goes to its first-appearance position in
  `keys1` (#772).

- The `eagerChildren` documentation on `HierarchicalVM` and
  `HierarchicalVMBuilder.eagerChildren(_:)` no longer claims the child subtree.
  The option applies to this node's children only. It continues deeper only
  through children that are eager themselves (#759, ADR-0156).

- `ConfirmationVM.dispose()` runs the base teardown before it disposes
  `approveCommand` and `rejectCommand`. An observer of a command's final
  `canExecuteChanged` value can no longer resolve the hub during disposal
  (#753).

- With `autoConstructOnAdd`, a `CompositeVM` or `GroupVM` no longer
  publishes `.constructed` while a child added during `.constructing` is
  still constructing (#744, spec/02 §6, spec/06 §5.1). Before, an add after
  the construct walk's last late pull started its child and nothing waited
  for it. The walk's start-record scope now stays open until the commit,
  which commits or keeps walking: under the membership gate it joins each
  late child an add registered since the last pull (the current selector
  does not run again), and once none is left it flips the container's state
  to `.constructed` in that same gate section, ends the scope, and only then
  publishes. A later add reads `.constructed` and follows the
  add-after-Constructed rule. A parent walk treats a child container whose
  state is flipped but whose commit is still in flight as still
  constructing. Until that publication starts, `canConstruct()`,
  `canDestruct()` and `canReconstruct()` return `false` and `construct()`
  throws, as during `.constructing`; subscribers of `.constructed` see the
  commit completed. A disposal that cancels the walk during the seal
  publishes no `.destructed` rollback: the finished walk commits
  `.constructed`, then the disposal publishes `.disposed`.

- With `autoConstructOnAdd`, the construct walk of a `CompositeVM` or
  `GroupVM` no longer rolls the container back when it pulls a child that a
  cross-thread add attached but has not started yet (#743, spec/06 §5.1).
  Before, the walk found that child `destructed` and failed with "did not
  reach constructed". An add that attaches a child while the container is
  `constructing` now registers a start record under the membership gate, and
  marks it done right after its construct attempt, before it publishes the
  change. The walk never starts a late child: it waits until the record is
  done, then joins the child. If that construct fails, the add fails and is
  undone, and the container rolls back. A late child that no add starts is
  skipped. An add no longer starts a child that it attached before the walk's
  snapshot, since the walk constructs that child. Start records belong to one
  walk: each walk begins its own scope with its snapshot, takes and drops only
  that scope's records, and never touches a later walk's records. An add that
  attaches after the walk's last pull keeps no record.

- A container no longer refuses an add, a removal or a selection because of
  a stale membership wait edge (#736). Before, a waiter kept its edge until it
  woke and ended its wait, so the thread that had just ended the transaction
  could see a cycle that no longer existed. The shared wait-for graph from
  #703 removes the edges on a transaction before it wakes the waiters; new
  regression tests hold a woken waiter before its own `endWait` and check
  `addResult`, `remove`, `selectChild` and `setCurrent` on composites and
  `addResult` on groups, with a composite or a group releasing the waiter.

- `GroupVM` `remove`, `removeAt` and `clear` now wait for another thread's
  open membership transaction and then apply, as `CompositeVM` does (#728).
  Before, they did nothing while any transaction was open, and `remove`
  returned `false` for a member. A call on the thread that holds the
  transaction, a wait that would close a cycle, or a disposed group still
  leaves the group unchanged. The removal is now published inside the
  group's transaction, as an add already is, so a `collectionChanged`
  handler that changes the group on the same thread during a removal is
  refused (spec/06 §4.2).

- Adding a container beneath a parented `ForwardingCompositeVM`, directly, in
  a nested group, or in an aggregate slot, is now rejected as a cycle when
  that container is the decorator's parent (#724, COMP-039). The ancestor
  walk climbs through the decorator's parent, which the decorator and the
  wrapped composite share as one ownership identity (spec/09 §1-2). Before,
  the add succeeded, and a later `construct()` stalled and `walk` crashed.

- A cross-thread `CompositeVM` or `GroupVM` `dispose()` no longer deadlocks
  when the transaction owner it waits for already waits for the disposing
  thread, with no hub involved (#717, ADR-0153). The disposal records its
  intent, and the owner disposes the container when its transaction ends.
  The shared wait-for graph from #703 detects the cycle; regression tests
  cover composites, groups, and a disposal without a cycle.

- `CompositeVM` no longer traps when the construct walk assigns the
  initial-current selector's pick (#705). The walk checks the pick against
  live membership, so a pick that has left is a silent no-op, as spec/06
  §3.2 requires. A walk that resumes on a thread holding the composite's
  membership transaction joins that transaction instead of trapping, so a
  contained pick still becomes `current`, as in C#.

- `FormVM` no longer deadlocks when an approval raises `canExecuteChanged`
  while `setModel` or deny raises it on another thread, and a sink calls
  `canExecute()` (#704). Top-level `setModel` and deny calls now send
  `errorsChanged` and `canExecuteChanged` after they release the state gate,
  as approval admission and settlement already did (ADR-0143). `setModel` and
  deny send `errorsChanged` inside the approval publication scope. So another
  thread's update or disposal still waits for it, and `errorsChanged` values
  keep commit order. Their `canExecuteChanged` follows after the scope closes
  (#1057). The strict-mode approval predicate calls `equals` after it releases
  the gate.

- `CompositeVM` and `GroupVM` no longer deadlock when a thread that sends on
  the hub inside a membership transaction waits for another thread's hub
  drain, and that drain waits for the transaction (#703). Hub waits,
  membership-transaction waits, container `dispose()` waits, lifecycle
  publication waits and lifecycle hook-lease waits now register in one
  process-wide wait-for graph, so the wait that would close the cycle takes
  its escape instead (spec/03, ADR-0119). Each wait names the hub, container,
  publication or hook lease it waits on, and the thread that frees it removes
  those waits before it wakes the waiters. So a hub drain, hub batch or
  membership transaction that has ended causes no refusal. On a cycle, the hub
  enqueues the send or borrows the batch. `addResult`, `insertResult` and
  `replaceResult` fail with `attachmentFailed`. `remove` returns `false`, and
  `removeAt` and `clear` do nothing. `selectChild`, `deselectChild`,
  `setCurrent`, the `current` setter, `selectComponent` and
  `deselectComponent` leave `current` unchanged. `dispose()` records its
  intent and returns, and the transaction owner disposes the container when
  its transaction ends.

- `CompositeVM` selection made while another thread has the composite's
  membership transaction open (an add, insert, replace, population or another
  selection) now waits for that transaction and then applies (COMP-026,
  ADR-0118). Before, `selectChild` and `deselectChild` silently did nothing,
  `setCurrent`, `selectComponent` and `deselectComponent` threw
  `CompositeMembershipError`, `canSetCurrent` and `canSelectComponent` returned
  `false`, and the `current` setter trapped. Only a transaction opened by the
  calling thread still rejects selection. While it waits, a selection no longer
  holds the shared cross-composite coordinator, so the other thread's hooks
  and callbacks can still select in any composite.

- `HierarchicalVM` `addChild`, `reparentChild`, and `attachMany` report invalid
  lazy children-factory output as an error instead of trapping (spec/18 §6).
  `addChild` returns `.failure`, `reparentChild` throws the error, and
  `attachMany` records an `attachmentFailed` rejection and continues the batch.
  `removeChild` also returns `.failure(.invalidFactoryOutput)` (#737). The
  `children` accessor and `isLeaf` still trap on such output.

- A user object whose `deinit` calls back into the VMx primitive that drops
  it no longer deadlocks or traps. `MessageHub` releases delivered and dropped
  messages after its gate unlocks (drain and `dispose()`, HUB-010/HUB-012).
  `propertyChanged` subscription cancellation releases the subscriber after the
  subject's lock. `TokenPagedComposition` releases replaced items and tokens
  after its state queue in `refresh()` and `loadMore()` (COL-065).
  `AggregateChangeStream` releases discarded staged emissions after its staging
  lock, and `dispose()` releases its entries, staged emissions and membership
  subscription after its gate. Before, a message whose `deinit` sent on the hub, a subscriber whose
  `deinit` subscribed again, or an item or token whose `deinit` read the
  composition re-entered a non-recursive lock on the same thread.

- A VM wrapped by a parented `ForwardingComponentVM` or
  `ForwardingCompositeVM` now selects through the decorator's parent:
  `canSelect()`, `select()`, `canDeselect()`, `deselect()`, and the select and
  deselect commands on the wrapped VM select or deselect the decorator, also
  through a decorator of a decorator. The decorator's `selectCommand` and
  `deselectCommand` are now always the wrapped VM's commands (spec/09 §1,
  FWD-001).

- `ForwardingCompositeVM` held by a parent now reports `isCurrent` while it
  is the parent's current child, and selects and deselects through that
  parent. The decorator and its wrapped composite now share one ownership
  identity, so adding the wrapped composite to another container moves the
  decorator out of its old one (spec/09 §1-2, FWD-002/FWD-004).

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

- `CompositeVM`, `GroupVM`, and `AggregateVM1` to `AggregateVM6` wait for
  background children to settle (spec/02 §6). `construct()` reaches
  Constructed, and the composite's current selector runs, only after every
  child is Constructed. `destruct()` reaches Destructed only after every child
  is Destructed. `reconstruct()` waits for both phases. A background child
  that fails rolls the container back (LIFE-014). Disposing a container while
  it waits publishes no further status. Before, the container committed while
  background children were still Constructing or Destructing, and stayed
  Constructed when one failed. Children that settle synchronously keep the
  container synchronous, with unchanged emission order.

- A disposed `CompositeCommand`, `DecoratorCommand`, or
  `ConfirmationDecoratorCommand` stops forwarding inner `canExecuteChanged`
  emissions. Disposal releases the wrapper's inner subscriptions, notifies once,
  and completes the wrapper's own stream, as a disposed `RelayCommand` does; a
  later subscriber receives only completion. The inner streams stay open. Before,
  the stream was the live inner publisher, so it kept emitting and never
  completed (spec/04 §8.4).

- A parented `ForwardingComponentVM.canDeselect()` no longer requires the
  wrapped VM to be constructed. It follows spec/05 §6 (not disposed, parented,
  the parent's current child), so a selected, destructed forwarding child can be
  deselected and its `deselectCommand` is enabled, in agreement with
  `deselect()`.

- `BatchUpdateHandle` has a public `init(endBatch:)`, so a `VMCollection`
  implemented outside the module can return one from `batchUpdate()`, as the
  public protocol requires (spec/01 §1.4).

- Code outside the module can now create an `ObservableList` (`public init()`),
  call `dismiss()` and `resolveWith(_:)` on a `NotificationVM` (they are
  `public`, because Swift has no `protected`; C# and TypeScript keep them
  protected), and create `CollectionChangedEvent` values for its own
  `VMCollection`. Before,
  these were internal, unlike C#, Python, and TypeScript (spec/21 §3.1, spec/16).

- `AsyncRelayCommand.execute()` admits the run before it returns, so
  `isExecuting` is true and `canExecute()` is false straight after the call,
  as in the other flavors (spec/04 §10.2).

- An eager `HierarchicalVM.construct()` throws
  `HierarchyError.invalidFactoryOutput` and rolls back when the children
  factory returns invalid output. Before, it trapped (LIFE-014, ADR-0053).

- `TokenPagedComposition` stops auto-constructing page items once a hook
  disposes it or starts a newer operation (spec/21 §6).

- `ConfirmationDecoratorCommand.canExecute` re-checks disposal after the inner
  predicate, which may dispose the wrapper, as the other wrappers do
  (spec/04 §8.4).

- A disposed `ForwardingComponentVM` no longer changes its parent's
  selection: its `select()`/`deselect()` overrides honor disposal like the
  base (spec/02 §3).

- A disposed `DerivedProperty` rejects writes: `canSet` returns false and
  `setValue` throws instead of running the write-back action (spec/15 §4).

- A disposed `NotificationVM` no longer resolves the hub from `onExpire()`
  or `dismiss()` (DISP-004).

- A disposed `GroupVM` ignores `remove`, `removeAt`, and `clear`, and a
  disposed `CompositeVM` or `GroupVM` throws from `move`, as the disposal
  contract states. Before, they still changed the children.

- A disposed `FilteredCompositeVM` ignores `setPredicate`, `setCurrent`, and
  the visible navigation methods, so it stays frozen as the disposal contract
  states (DISP-006).

- `ObservableDictionary`: the add index is captured before `keys1`/`keys2`
  update and the local event fires, so a key-view or local subscriber that adds
  another entry no longer shifts the first entry's reported hub index. If such
  a subscriber deletes an entry or clears the dictionary, the hub message
  reports the key pair's current index, or -1 when the key pair is gone (#733).

- `HierarchicalVM` caches its path with weak references. Before, the cached
  `[root, …, self]` array retained the node and its ancestors, so a tree that
  had been read through `path` or `addChild` never deallocated.

- `CompositeVM` and `GroupVM` complete `collectionChanged` when disposed.

- `VirtualTimeScheduler.schedule(at:_:)` is no longer `@discardableResult`:
  releasing the returned token cancels the action, so discarding it now warns.

- The default `DialogService.present` returns the result of a modal that was
  already dismissed, because the first result wins. Before, it returned the
  cancellation result (spec/19 §3, DIA-012).

- `HierarchicalVM.removeChild` on a node whose children are not loaded yet
  now runs the children factory first, as the other flavors do. Before, it
  returned without loading the children. `removeChild` now returns a
  `@discardableResult Result<Void, HierarchyError>`, as `addChild` does: invalid
  factory output returns `.failure(.invalidFactoryOutput)` and changes nothing,
  and a later valid factory call still loads the children (#737).

- `walk(_:)`, `walkExpanded(_:)`, `find(_:where:)`, `FilteredCompositeVM`,
  `ScoredFilteredCompositeVM` and `PagedComposition(sourceComposite:)` read the
  membership of a `CompositeVM` or `GroupVM` once, through `snapshot()`. They
  used to read `count` and then `at(_:)`, so a removal on another thread between
  the two reads trapped with an index out of range. A scored view also reads
  each child once, so its score belongs to the child it is paired with. Walk
  order, the filter and sort rules and the public signatures are unchanged
  (ADR-0187, #1921).

- A modeled leaf publishes `modeledHint` once when a nested assignment keeps the committed hint. The setter compares with the last hint published, not with the outer call's committed hint (ADR-0396, #2737).

- `attachMany` rejects a resent parked item once when its key or parent-key selector fails, in the classify phase and in the index phase. Before, the parked copy and the incoming copy each got a `.selectorFailed` rejection (`HIER-029`, ADR-0281, #2739).

- A keyed `messages(from:)` subscriber skips the delivery during which it subscribed, and receives each message once while the hub's router re-attaches. Each keyed delivery carries the number of its hub delivery, and a router that is no longer the attached one delivers nothing (spec 03 §3.1, §3.7 rules 1 and 4, `HUB-016`, #2785).

- `AsyncResourceVM.reset()` publishes nothing further when its cleanup callback starts an operation or disposes the resource. Before, a load started from the callback was followed by a second `state` change, which read `Loading`, and three more `canExecuteChanged` sends (spec/23 §4, ADR-0410, `ARES-021`, #2747).

- `attachMany` rejects a repeated incoming instance once when a key selector fails while the existing tree is indexed. Before, each copy of the instance got a `.selectorFailed` rejection; the classify phase already rejected it once (`HIER-029`, ADR-0281 rule 2, #2983).

- `NotificationVM.remaining` stays within \[0, `lifespan`\] (ADR-0262,
  spec/16 §6, #1860). Before, a scheduler clock that read before the start
  instant gave a `remaining` above `lifespan`; `opacity` was already clamped.

## [3.31.0] — unreleased source version

### Changed

- Implements spec 3.30.0. Forwarding decorators already registered owned
  resources on the wrapped component; `FWD-005` now covers it, including
  nested decorators and registration after disposal (ADR-0151) (#650).

## [3.30.0] — unreleased source version

### Changed

- `ConfirmationDecoratorCommand`'s fire-and-forget `execute()` now starts an
  `AsyncCommand` inner through the inner's own `execute()`, so the inner's
  failure arrives on the inner's `errors` instead of the decorator's, matching
  the other flavors. `executeAsync()` also awaits a nested
  `ConfirmationDecoratorCommand` end to end, invoking every inner exactly once,
  and an awaited inner failure reaches only the awaiter (`CMDD-014..017`,
  ADR-0145, spec 3.29.0) (#355).

## [3.29.0] — unreleased source version

### Changed

- `FormVM` model updates prepare before they commit. `setModel` and deny compute
  the next model, errors, and dirty and valid state from the candidate before
  installing anything, so a validator that reads the form sees the previous
  model and no observer ever sees a new model with old errors. Swift validators,
  `equals`, and the snapshotter cannot throw, so the failure half of the rule
  does not apply. If a validator disposes the form or makes another edit, the
  interrupted update commits nothing and the newest edit stands, while edits
  from other threads still wait for an update in progress (`FORM-035..038`,
  ADR-0144, spec 3.28.0) (#337).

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

- `CompositeVM` and `GroupVM` publish each local `collectionChanged` event to
  their message hub as a `CollectionChangedMessage<ComponentVMBase>` sent by the
  container, whatever its `Child` type. A batch publishes one `.reset` when its
  outermost scope completes after a change, an ownership transfer publishes the
  old container's `.remove` before the new container's `.add`, and a rejected
  or rolled-back mutation, a disposed container, or a `ForwardingCompositeVM`
  publishes nothing. Hub transactions defer the messages like any other send
  (`COMP-042..045`, `GRP-012..013`, ADR-0142, spec 3.26.0) (#579).

## [3.26.0] — unreleased source version

### Fixed

- `TokenPagedComposition` refresh keeps `items` and `currentToken` describing
  one loaded prefix. A refreshed first page that matches a longer accumulator
  keeps the prior continuation, so the next `loadMoreCommand` no longer
  refetches and duplicates page two. A matching page as long as the accumulator
  adopts the refreshed token, and an empty or terminal first page shorter than
  the accumulator replaces it (`COL-065`, ADR-0136, spec 3.25.0) (#326).
- `FormVM` publishes an approval (`errorsChanged`, the approve command's
  can-execute change, and `onApproved`) without holding its state lock, as the
  C# and Python flavors do. Before, an `onApproved` observer that sent on a
  `MessageHub` while another thread drained it could deadlock with a
  subscriber that read the form. Mutations and disposal on other threads still
  wait until the publication ends (#533).
- `CompositeVM` and `GroupVM` wait for another thread's open membership
  transaction instead of throwing `attachmentFailed`. Before, a population that
  moved a child out of a container whose own population was still finishing
  could fail. A second transaction on the same thread is still rejected, and so
  is a wait that would close a cycle, so opposing populations fail instead of
  deadlocking (#551). Among the other flavors, only C# `GroupVMBase` also waits.
  A C# composite, Python and Rust reject a transaction that another thread
  holds (open cross-flavor decisions ledger §2.10, #756).

## [3.25.0] — unreleased source version

### Added

- `PagedComposition.dispose()` now deterministically detaches an observed
  composite source and completes its property-change publisher.

### Fixed

- Disposed `CompositeCommand`, `DecoratorCommand`, and
  `ConfirmationDecoratorCommand` are now inert: `canExecute()` is false and
  `execute()` runs no inner command, predicate, pre/post action, or confirmation.
  Disposal observed during execution stops further inner work while an admitted
  pre/post pair stays balanced, and a confirmation that resolves after disposal
  runs nothing and emits nothing (`CMDD-011..013`, ADR-0134).
- `ExpandableState` now retains its final value and rejects expand, collapse,
  and toggle mutations after disposal, matching the other flavors.
- `PagedComposition.pageCount` and `items` no longer overflow and trap for very
  large page sizes such as `Int.max`; the page count is computed as
  `1 + (count - 1) / pageSize` and the slice end from the remaining length
  (#354).

### Documentation

- The SwiftUI integration recipe no longer disposes its view model on
  `.onDisappear`, which broke any view that reappeared. Its adapter now states an
  ownership policy: an owned view model is constructed once and disposed exactly
  once when SwiftUI releases the adapter, and a borrowed one is never
  constructed or disposed by the view. Construction failures are published
  instead of discarded, and Save runs a supplied command rather than
  `selectCommand`. `SwiftUIRecipeTests` compiles and runs the exact snippet
  (#340).

## [3.24.0] — 2026-07-25

### Added

- `DiscriminatorVM` now exposes `modalDepth` and `clearModals()` for explicit
  modal-history ownership (`DISC-007/008`, ADR-0128).

### Changed

- A public non-modal `setActiveKey` releases every saved modal frame, including
  for a same-key notification no-op, while modal close preserves nested LIFO
  restoration (`DISC-009`, ADR-0128).

### Fixed

- `AsyncRelayCommand` now preserves the first cancellation channel, so later
  command cancellation cannot hide an externally cancelled parent task.
- Async-command predicate evaluation now reserves admission, preventing a
  reentrant execution from completing before the outer execution is admitted.
- Relay-command predicate disposal now invalidates both ordinary and
  parameterized execution admission.
- A taskless async command is now a true no-op and does not emit transient
  execution-state notifications.

## [3.23.0] — source version of 2026-07-23, not tagged

### Added

- Added the fallible `tryChildren()` accessor for reporting invalid lazy
  factory output without trapping.

### Fixed

- Hierarchy child factories now validate their complete snapshot before
  assigning parents. `tryChildren()` reports duplicate, cyclic, or
  already-parented output without mutation and permits retry (HIER-031,
  ADR-0127).

- Factory hydration now clears prewarmed path caches for every attached
  descendant and rejects same-receiver structural re-entry atomically
  (HIER-031/032, ADR-0127).

- Lazy aggregate reconstruction now reserves every proposed child from
  validation through disposal, assignment, and parent commit, preventing two
  concurrent aggregates or a re-entrant disposal hook from retaining the same
  slot. A factory that returns any currently owned slot is rejected before
  mutation.

- Pre-owned and multiply decorated components now retain one canonical,
  transferable container identity (FWD-004, ADR-0124).

- Async-resource loading now revalidates its admitted operation after loading
  cleanup, replacement cleanup, and loading notification, so a cleanup callback
  that starts a newer reload cannot publish a superseded completion.
  Composite/group membership admission,
  transfer rollback, factory population, selection, and disposal snapshots now
  share one transaction boundary, preventing concurrent or re-entrant work from
  escaping cleanup and surfacing failed lifecycle compensation.

- Lifecycle publication waits remain synchronous for ordinary foreign calls
  and escape only proven cross-VM wait cycles; selection mutation and removal
  now finish under the same membership gate so concurrent assignments retain
  exactly one current child.

- `ForwardingCompositeVM.subscribeMembership` now observes the wrapped
  composite instead of the decorator's empty inherited collection.

- Token pagination now runs page comparison and child construction outside its
  state queue, then rejects commits and later notifications when either callback
  disposes the pager reentrantly.

- Common VM options factories now retain each independently supplied service
  through the builder's combined services validation (BLD-006, ADR-0112).

- Swift's complete strict-concurrency diagnostics are now enforced in CI.
  Internally spawned tasks and dispatch closures use narrow transfer boundaries,
  immutable singleton services declare their sendability, and modal results are
  constrained to `Sendable` before crossing an async continuation.

- The Notes Showcase now awaits foreground-dispatched UI mutations, publishes
  notifications without blocking commands on user resolution, rejects stale
  overlapping note fetches, uses the library `DefaultDispatcher`, and passes
  the same strict-concurrency CI gate.

- `BasicModalVM` now atomically registers waiters and claims its first dismissal,
  preventing concurrent dismissal/disposal from losing or resuming a waiter
  more than once.

- `MessageHub` invokes subscriber and completion callbacks outside its state
  condition and uses cycle-aware cross-hub waits: unrelated foreign producers
  retain synchronous calling-thread delivery, while only actual dependency
  cycles defer sends, disposal, or borrowed batch work.

- `MessageHub.dispose()` now waits for ordinary foreign batches and transfers
  cycle-breaking completion to the outermost owner boundary, preventing early
  or permanently missing terminal notifications.

- `NotificationHub.pending` now registers subscriber state under its lock but
  attaches downstream afterward, so `CurrentValueSubject` initial replay cannot
  run user code while holding the hub lock.

- `VirtualTimeScheduler` now claims cancellation and execution atomically,
  keeps its clock monotonic when overdue work runs, and retains work scheduled
  through Combine's `Void`-returning overloads until advancement.

## [3.22.0] — source version of 2026-07-14, not tagged

Implements `spec-v3.22.0` with 395/395 library conformance IDs covered.

### Changed

- The existing non-throwing, complete disposal cascade is now part of the
  normative cross-flavor contract (LIFE-013, ADR-0108).

## [3.21.0] — source version of 2026-07-14, not tagged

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
- Disposing an executing `AsyncRelayCommand` now records cancellation before
  cancelling the task, so the command body observes the terminal request.
- Lifecycle status publication, hook completion, property notifications, and
  terminal cleanup are serialized so concurrent or re-entrant disposal cannot
  resurrect a component or tear down an admitted notification.
- `NotificationHub` now publishes concurrent post, resolve, and disposal
  mutations in FIFO order while late subscribers receive only the current
  pending snapshot.
- `FormVM` now serializes model assignment, validation, deny, approval reset,
  and disposal while allowing admitted mutations to finish their observable
  contract.

## [3.20.1] — source version of 2026-07-14, not tagged

Implements `spec-v3.20.1` with 391/391 library conformance IDs covered.

### Fixed

- `AsyncRelayCommand` now links parent-task cancellation into its execution
  token so structured-concurrency cancellation reaches the command body.
- `AsyncRelayCommand.cancel()` can no longer lose a request made while the body
  task's cancellation handle is being installed.
- `HierarchicalVM.addChild` returns an ignorable `Result`, rejects cycles, and
  atomically transfers attached children (HIER-018, ADR-0105).

## [3.20.0] — 2026-07-12

Implements `spec-v3.20.0` and keeps Swift at full library parity: 391/391
conformance IDs covered.

### Added

- `AsyncResourceVM<Value>` models one cancellable async value with immutable
  Idle/Loading/Ready/Error state and load, reload, and cancel commands
  (`ARES-001..011`, ADR-0100).
- A repository-root SwiftPM facade exposes the existing VMx target and bundled
  fixtures from the public git URL. CI structurally compares the root and
  nested manifests, and the release pipeline requires matching semantic and
  operational tags plus a fresh public-consumer lifecycle smoke test.

### Changed

- Latest-start-wins admission rejects stale completion, optional retention
  keeps the accepted value visible, and acquisition-based cleanup releases
  discarded, replaced, stale, and terminal values exactly once.

## [3.19.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.19.0` and keeps Swift at full library parity: 380/380
conformance IDs covered.

### Added

- `SearchableState<T>` accepts an optional non-failing `sourceChanges`
  publisher that refreshes the current term after source mutations
  (`SRCH-001..007`, ADR-0099).

### Changed

- Source pulses bypass without resetting term debounce, preserve upstream batch
  boundaries and value-equal emissions, isolate source completion, and cancel
  only the helper-owned subscription on disposal.

## [3.18.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.18.0` and keeps Swift at full library parity: 373/373
conformance IDs covered.

### Added

- `ObservableMembershipSource` and `AggregateChangeStream<Item>` follow
  committed membership in composites, groups, and both serviced collection
  families while reporting `initial`, `membership`, `item`, or `batch`
  provenance (`AGCH-001..010`, ADR-0098).
- `forComponents` selects standard component property changes; the general
  selector can observe nested local state.

### Changed

- Duplicate occurrences of the same object identity share one selected
  subscription; distinct identities each have their own. Explicit nested
  batches coalesce aggregate output, and idempotent disposal detaches only
  aggregate-owned subscriptions without owning source items.

## [3.17.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.17.0` and keeps Swift at full library parity: 363/363
conformance IDs covered.

### Added

- `KeyedServicedObservableCollection<Key, T>` adds captured-key `get(_:)`,
  `containsKey`, `upsert`, and `delete(_:)` while retaining ordered serviced
  collection operations (`COL-056..064`, ADR-0097).
- Catchable duplicate-key validation and final-result preflight make
  `replaceAll` and indexed rekeying atomic.

### Changed

- Key lookup and present-key upsert use the captured-key index; item lifecycle
  remains caller-owned and external transactions still defer only hub delivery.

## [3.16.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.16.0` and keeps Swift at full library parity: 354/354
conformance IDs covered.

### Added

- `ServicedObservableCollection<Element>` adds indexed removal, named
  replacement, snapshot-based `replaceAll`, and catchable `move(from:to:)`
  while retaining `setAt`, `removeLast`, and Equatable value removal
  (`COL-048..055`, ADR-0096).
- Collection-change messages retain `index` and add precise `oldIndex` /
  `newIndex` positions, including one Move delivered locally before the
  optional hub sees the final state.

### Changed

- Empty clear, empty-to-empty replacement, and same-index move no-ops are
  notification-free; serviced mutations never acquire item lifecycle ownership.

## [3.15.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.15.0` and keeps Swift at full library parity: 346/346
conformance IDs covered.

### Added

- `subscribeValue(...)` observes selected state from one fixed VM through its
  hub, provides `Equatable` default and custom comparator overloads with optional
  immediate delivery, reports current/previous values, and returns an
  `AnyCancellable` teardown handle. Re-entrant ordering, batching, cancellation,
  and subscriber failure behavior follow the existing hub contract
  (`SUBV-001..004`, ADR-0095).

## [3.14.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.14.0` and keeps Swift at full library parity: 342/342
conformance IDs covered.

### Changed

- The declared current/minimum spec line advances to 3.14.0. The Swift runtime
  surface is unchanged because ADR-0094 records TypeScript-only message
  predicate ergonomics and adds no language-neutral conformance requirement.

## [3.13.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.13.0` and keeps Swift at full library parity: 342/342
conformance IDs covered.

### Added

- Writable, read-only, and forwarding modeled components expose
  `republishModel()`, which retains model and hint state, skips assignment,
  hinter, and callback work, and emits one ordinary `"model"` hub/local pair
  (`CVM-010`, ADR-0093).

## [3.12.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.12.0` and keeps Swift at full library parity: 341/341
conformance IDs covered.

### Changed

- `FormVM.setModel` now uses its configured equality to suppress a no-op
  candidate, then publishes exactly one model `PropertyChangedMessage` after
  model, validation, and approve-command state settle (`FORM-030`, ADR-0092).
- Compatibility: unequal edits are now visible on the configured hub, while a
  distinct equality-equal candidate is retained silently instead of replacing
  the live model and rerunning validators.

## [3.11.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.11.0` and keeps Swift at full library parity: 340/340
conformance IDs covered.

### Changed

- Modeled component and `FormVM.setModel` assignment return before equality,
  retained-state, hinting, validation, command-state, callback, or notification
  work after disposal (`DISP-014`, ADR-0091). The read-only modeled component's
  internal update path inherits the same terminal guard.

## [3.10.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.10.0` and keeps Swift at full library parity: 339/339
conformance IDs covered.

### Added

- `ComponentVMBase.own(...)` registers cleanup closures or Combine cancellables
  for exactly-once LIFO terminal cleanup; the existing public read-only `hub`
  now forms the common cross-flavor baseline (`DISP-007..013`).

## [3.9.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.9.0` and keeps Swift at full library parity: 332/332
conformance IDs covered.

### Added

- `ObservableList.replaceAll(...)` snapshots sequence input and emits one Reset
  plus cardinality-dependent `Count` (`COL-040..047`).
- `withBatch` now accepts throwing closures and restores batch state with
  `rethrows` semantics.

## [3.8.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.8.0` and keeps Swift at full library parity: 324/324
conformance IDs covered.

### Added

- `attachMany(...)` with consumer key selectors, stable fixpoint resolution,
  non-replacing deduplication, park/reject orphan policy, structured rejection
  results, and root-owned disposal cleanup (`HIER-023..030`).

## [3.7.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.7.0` and keeps Swift at full library parity: 316/316
conformance IDs covered.

### Added

- Immutable-builder `resetOnApproved(...)` for declarative throwing
  post-persist reset, including independent snapshots, revalidation,
  deterministic race semantics, and existing approval error routing
  (`FORM-024..029`).

## [3.6.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.6.0` and keeps Swift at full library parity: 310/310
conformance IDs covered.

### Added

- `raiseCanExecuteChanged()` on `RelayCommand`, `RelayCommandOf`, and
  `AsyncRelayCommand`, including exact live, repeated, trigger-additive,
  in-flight, and post-dispose behavior (`CMD-014..019`).

## [3.5.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.5.0` and keeps Swift at full library parity: 304/304
conformance IDs covered.

### Added

- Shared `VMCollection` and selection-specific `SelectableVMCollection`
  protocols, including the complete group/composite mutation surface.
- Catchable, atomic identity-preserving `move(from:to:)` and `.move`
  collection events (`COL-032..039`).

## [3.4.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.4.0` and keeps Swift at full library parity: 296/296
conformance IDs covered.

### Added

- Cross-cutting disposal conformance for lifecycle owners, commands, hubs,
  interaction owners, reactive helpers, and collection/projection helpers
  (`DISP-001..006`).
- A public disposal-surface inventory documenting completion, owned teardown,
  post-dispose behavior, and second-call behavior.

## [3.3.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.3.0` and keeps Swift at full library parity: 290/290
conformance IDs covered.

### Added

- Subclass-facing `_notifyPropertyChanged` for emitting one hub
  `PropertyChangedMessage` followed by one local property-change notification
  (`CVM-007..009`).

### Changed

- Component, modeled-component, composite, aggregate, and flagship Notes
  Showcase setters now use the shared helper after equality checks and
  assignment.

## [3.2.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.2.0` and keeps Swift at full library parity: 287/287
conformance IDs covered.

### Added

- `TransactionalMessageHubProtocol` and `try hub.batch { ... }` for nested,
  lossless FIFO transactions (`HUB-008..013`).
- Iterative re-entrant delivery, serialized concurrent producers, and an
  injectable debug-only publish-cycle diagnostic naming message types.

### Changed

- `NullMessageHub` executes transaction bodies while continuing to publish
  nothing.

## [3.1.0] — source version of 2026-07-01, not tagged

Implements `spec-v3.1.0` and keeps Swift at full library parity: 281/281
conformance IDs covered.

### Added

- `RelayCommand` / `RelayCommandOf<T>` disposed-state inertness (`CMD-013`).
- `TokenPagedComposition`, filtered/scored composite views, declarative
  `FormVM` validation, VM-backed modal presentation, hierarchical child-cache
  invalidation, and `DiscriminatorVM`.
- Options-value `create(_:)` factories for the common `ComponentVM`,
  `ComponentVMOf`, `CompositeVM`, and `GroupVM` types (`BLD-006`).
- Collection + message-hub surface parity: value-based `remove(_:)` on
  `ObservableList` / `ServicedObservableCollection`, strict-insert
  `add(_:_:_:)` on `ObservableDictionary`, and the `whenPropertyChanged` /
  `propertyValueChangedMessagesFor` hub helpers (spec/03 §7, spec/21).

### Changed

- Clarified serviced collection ownership and per-instance property-change
  surfaces in docs/spec comments.

### Fixed

- `reconstruct()` now rolls back to the prior settled lifecycle state when its
  destruct or construct hook throws.
- Concurrent `dispose()` calls invoke `_onDispose()` at most once.
- `AsyncRelayCommand` is now inert after disposal, synchronizes its in-flight
  state, and fire-and-forget cancellation no longer emits on `errors` when
  `throwOnCancel()` is set.
- `TokenPagedComposition` skips in-flight load/refresh mutation and notifications
  if it is disposed before the fetch completes, and serializes token/items state
  against concurrent disposal.
- Group children no longer report enabled child selection into a group, and
  composite/group lifecycle cascades snapshot children before invoking hooks.
- Background-form lifecycle now marshals the terminal `Constructed` /
  `Destructed` transition onto `IDispatcher.Foreground` (`VMX-025`, spec/11 §4),
  matching C#/Python: SwiftUI subscribers observe lifecycle completion on the
  main thread instead of the background pool thread. `THR-002` now asserts the
  three-phase behavior (background flush leaves the VM `Constructing`; the
  terminal transition lands only after the foreground flush).

## [3.0.0] — source version of 2026-06-28, not tagged

The **v3 framework overhaul**. Implements `spec-v3.0.0`; the Swift-specific
convergence is ADR-0053. (This in-development version was grown to full library
parity + the notes-showcase flagship across ADRs 0059–0067; it is unpublished
and untagged, so those additive changes land here rather than in a bumped
version — see ADR-0066.)

### Added

- **Cross-module subclassing support for `ComponentVMBase`** (ADR-0066). The
  subclass-facing messaging surface — `hub`, `dispatcher`, and
  `_raisePropertyChanged(_:)` — is now `public` (read-only for the two
  properties) instead of `internal`, so consumers in another module can
  subclass `ComponentVMBase` and publish hub messages / fire the
  `propertyChanged` side-channel. Swift has no `protected`; `internal` did not
  cross the module boundary, so the base was previously only subclassable
  in-module. Purely additive — no behavior or conformance change (still
  237/237). Surfaced while building the Swift notes-showcase flagship.

### Changed

- **BREAKING:** Illegal lifecycle transitions and a non-child `current`
  assignment now **throw catchable errors** (`StatusTransitionError` /
  `CompositeMembershipError`) instead of trapping via `preconditionFailure`
  (ADR-0053, superseding ADR-0037 §2.5). `construct()` / `destruct()` /
  `reconstruct()` and `setCurrent(_:)` are throwing; `LIFE-005` / `LIFE-006` /
  `LIFE-008` now assert a catchable throw. `dispose()` stays terminal/idempotent
  and never throws; the read-only model setter (`CVM-003`) still traps because
  Swift setters cannot throw. The conformance subset grows 41 → 42 (+`LIFE-008`).
- Relicensed from MIT to **Apache-2.0** (ADR-0043). Effective from this point
  forward; the already-published 2.6.0 subset remains MIT-licensed.

## [2.6.0] — 2026-06-13

Implements the spec-v2.6.0 subset. Adds two declarative selection hooks
to the non-modeled composite builder (the modeled composite is outside
Swift's documented subset; see `README.md` §5).

### Added

- `CompositeVMBuilder<Child>.current(_:)` — declarative initial-current
  selector (ADR-0042, COMP-025).
- `CompositeVMBuilder<Child>.onCurrentChanged(_:)` — synchronous
  post-change selection callback (ADR-0042, COMP-026).

### Documentation

- ADR-0039 — `INotifyPropertyChanging` not supported (teaching).
- ADR-0040 — `IProperty<T>` reactive backing-field not adopted (teaching).
- ADR-0041 — Single disposable lifecycle, no two-tier bags (teaching).
- ADR-0042 — `CompositeVMBuilder.current` + `onCurrentChanged` (behavior change).
- Conformance subset bumped 39 → 41 (+ COMP-025, COMP-026).

## [2.5.0] — source version of 2026-06-10, not tagged

Implements the spec-v2.5.0 subset (ADR-0037). 39 conformance IDs claimed
(honest recount — see the corrected 2.4.0 notes below).

### Changed

- **`ParentVM.supportsSelection` removed.** spec/05 §5 defines
  `can_select()` without a parent-slot condition, so a constructed group
  child now reports `canSelect() == true` and `select()` is a no-op,
  matching C# / Python / TypeScript. Code conforming to `ParentVM` no
  longer declares the member.
- **Hub `PropertyChangedMessage` names are camelCase everywhere** per the
  Swift idiom (spec/04 §4, ADR-0037): `"model"`, `"modeledHint"`,
  `"current"`, `"isCurrent"`, `"component1".."component6"`.
- Illegal lifecycle transitions remain traps (`preconditionFailure`) — now
  a *documented* divergence (spec/02 §2, ADR-0037) rather than an accident;
  LIFE-005/006 are claimed at the gating-predicate level and LIFE-008 is
  not claimed.

### Fixed

- **The five built-in commands were permanent no-op placeholders** —
  `selectCommand.canExecute()` returned `true` for orphan VMs and
  `execute()` silently discarded. They are now wired to the spec/05 §5
  predicates/tasks with the status trigger driving `canExecuteChanged`.
- `ReadonlyComponentVMOf.builder()` resolved to the inherited writable
  builder and produced a writable VM; the dedicated
  `ReadonlyComponentVMOfBuilder<Model>()` is now the readonly entry point.
  (A static `builder()` shadow on the subclass is not expressible in
  Swift — a different-return variant is ambiguous at annotation-free call
  sites and a same-signature redeclaration is an illegal static override —
  so the inherited `builder()` still resolves and builds a value
  statically typed `ComponentVMOf`; prefer the dedicated builder.)
- `ComponentVMOf.builder()` actually defaults `modelEquals` to `==` for
  `Equatable` models, as the documentation always claimed (the builder
  previously fell back to an always-false predicate).
- A background construct/destruct racing `dispose()` could resurrect the VM
  and publish post-dispose status messages; `.disposed` is now terminal in
  `_setStatus` and the scheduled work (spec/02 invariant 3). The same
  invariant now also gates the `_setIsCurrent` / `_setModel` hub sends,
  which previously published from disposed VMs.
- Conformance-ID citations in the test suite re-mapped against
  `spec/12-conformance.md` (~30 of 53 were shifted or vacuous).

### Added

- `VMxVersion.current` / `VMxVersion.minSpecVersion` constants (parity with
  the other flavors' programmatic version exports).
- New tests for CVM-001/003/006, AGG-004, CMD-006, BLD-003/004, GRP-002,
  and the Equatable builder default.

## [2.4.0] — 2026-06-02

**First release of the Swift flavor.** Implements a subset of spec
v2.4.0 covering the core viewmodel family + builders. This is a
skeleton release; the follow-up PR will widen coverage to full
cross-language parity.

### Added

- **`ConstructionStatus`** — five-state lifecycle enum (`.destructed`,
  `.constructing`, `.constructed`, `.destructing`, `.disposed`) with
  stable string `name` for fixture round-trip.
- **`ComponentVMBase`** — open base class for every VMx viewmodel.
  Manages the lifecycle state machine, hub publishing, the built-in
  command set, and parent/child selection delegation.
- **`ComponentVM`** — non-modeled leaf viewmodel.
- **`ComponentVMOf<Model>`** — modeled leaf viewmodel with a settable
  model, optional `modeledHinter`, and optional `modelEquals` predicate
  (defaults to `==` for `Equatable` models via a convenience
  initialiser).
- **`ReadonlyComponentVMOf<Model>`** — read-only modeled variant.
- **`CompositeVM<Child>`** — homogeneous-child container with a
  `current` selection slot.
- **`GroupVM<Child>`** — homogeneous peer-child container without a
  current slot.
- **`AggregateVM1..AggregateVM6`** — fixed-arity heterogeneous
  component-slot containers.
- **`RelayCommand`** — concrete `Command` with predicate + task closures
  and additive trigger publishers, backed by Combine.
- **Services:** `MessageHubProtocol` + `MessageHub` (Combine-backed),
  `NullMessageHub.INSTANCE`, `Dispatcher` protocol, `DefaultDispatcher`,
  `ImmediateDispatcher.INSTANCE`, `NullDispatcher.INSTANCE`.
- **Messages:** `Message` protocol, `PropertyChangedMessage`,
  `ConstructionStatusChangedMessage`.
- **Builders:** immutable fluent builders for `ComponentVM`,
  `ComponentVMOf`, `CompositeVM`, `GroupVM`, `AggregateVM1..6`,
  `RelayCommand`. Each ships a `withNullServices()` wither per
  ADR-0035. `BuilderValidationError` is thrown by `build()` when a
  required field is missing.

### Conformance subset

*(Corrected post-release — see ADR-0037. The list below originally
claimed `LIFE-001..013`, `CVM-001..006`, `COMP-001..010`, `GRP-001..006`,
`AGG-001..006`, `CMD-001..007`, `BLD-001..005`; several of those IDs'
behaviors did not exist in this release.)*

- `LIFE-001..007, 009, 010, 012, 013` — lifecycle state machine
  (LIFE-005/006 assert the gates; the raise is a trap).
- `CVM-002, 004, 005` — modeled component basics, as released.
- `COMP-003..005`, `GRP-003, 004` — lifecycle cascades + child-select.
- `AGG-001..006` — AggregateVM1..6 parametric coverage.
- `CMD-001..004` — RelayCommand task + predicate + triggers.
- `BLD-001, 002, 004, 005` — builders immutable + validation + defaults.

### Deferred to follow-up PRs

`HUB-*`, `PROP-*`, `THR-*`, `FWD-*`, `CAP-*`, `NULL-*`, `DPROP-*`,
`CMDD-*`, `NOTIF-*`, `EXP-*`, `LOC-*`, `COL-*`, `HIER-*`, `DIA-*`,
`FORM-*`, `UTIL-*`, and the fixture-backed `LIFE-011`. See README
§5 for the full status table.
