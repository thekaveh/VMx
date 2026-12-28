# Changelog

All notable changes to the C# flavor are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### VMx

### VMx.Notifications

### VMx.Extensions.DependencyInjection

## [3.30.0] — unreleased source version

First NuGet release of `VMx`. No earlier version reached NuGet: the
`csharp-v1.0.0` to `csharp-v2.6.0` tags were never published, and the other
versions were source-only. This package therefore also contains the changes in
the `VMx` 1.0.0 to 3.29.0 sections of `langs/csharp/CHANGELOG.md`.

### Added

- Conformance tests `DPROP-021` and `DISC-011`: a nested change of `ValueChanged` and of `ActiveChanged` reaches every subscriber in order, and a disposal inside a delivery drops the waiting change (ADR-0509, #3262).

- Conformance test `COMP-071`: a composite, modeled or not, calls its children factory once per committed population (ADR-0505, #1896). No source change.

- Conformance test `NOTIF-028`: a duplicate post of a pending notification joins the first waiter (ADR-0499, #1775). No behavior change.

- Conformance test `DISC-010`: the modal calls of the discriminator emit only key changes, the stream does not replay, and disposal completes it once (ADR-0498, #1774). No source change.

- Conformance test `AGG-010`: a `construct()` after `destruct()` disposes the slot instances it replaces (ADR-0493, #1766). No source change.

- Conformance test `COL-102` for a failed token-pager load or refresh that a later run superseded (ADR-0476, #3152). No source change: C# already sent the failure to the command of the superseded run.

- Conformance test `HUB-018` for a hub that a subscriber disposes during a delivery (ADR-0473, #3153). No source change: C# already delivered the current message first.

- `Tree.ChildrenOf(node)` lists the children that `Walk`, `Find` and `WalkExpanded` visit below one node, in walk order, as a lazy sequence. The walks read children only through it, so a custom tree view or parent map needs no copy of the child rule (spec/13 §2.1, ADR-0464, #1653, `UTIL-007`).

- `DerivedProperty<TValue>` gains `Values`, a stream that replays the current value to each new subscriber and then delivers each later value, the first one included. Each value arrives after its `ValueChanged` emission, in the order in which the property stored it, also when a subscriber changes a source during a delivery. The stream completes on `Dispose()`, and a later subscriber receives completion only (spec/15 §4.3, ADR-0450, #364). `DPROP-018` to `DPROP-020` conformance tests cover it.

- `TokenPagedComposition.Restore(items, nextToken)` installs saved items and their token without a fetch, and `Reset()` returns to the never-loaded state. Both supersede a load or refresh in flight and publish the steps of a replacing refresh, and neither changes a disposed pager. With `cleanupItem`, the pager owns the restored items (spec/21 §6.2, ADR-0454, `COL-099`..`COL-101`, #1624).

- Conformance test `AGG-009` for an aggregate slot that refuses a registered member (ADR-0407, #2588).

- Conformance test `LIFE-025` for member registration refusals (ADR-0403, #2587).

- Conformance tests `DPROP-015` to `DPROP-017` for failing transforms and sources, and for equality (ADR-0358, #374).

- Conformance test `COL-098` for a failing `ChangeSet.Pending` or `SelectionSet.Changed` subscriber, which does not stop the others (ADR-0398, #2783).

- `HIER-052` and `UTIL-005` conformance tests: a tree node can also be a composite's child and `Current`, and `walk` yields a node once per path (ADR-0401, #1960).

- `UTIL-006` conformance test: `Walk`, `Find` and `WalkExpanded` read the children of a view-model that is not a container from its `IEnumerable<IComponentVM>` implementation, its tree-children hook, and a view-model without one is a leaf (spec/13 §2, ADR-0402, #1612).

- Conformance test `NOTIF-027` for a notification post from synchronous code (ADR-0406, #1857).

- `ExpandableState.SetExpanded(bool expanded)` sets the expansion from a Boolean: true has the effect of `Expand()` and false of `Collapse()` (spec/05 §8, ADR-0339, EXP-010). A call with the current value emits nothing on `IsExpandedChanged` and re-evaluates no command, and a call after `Dispose()` does nothing. `IsExpanded` stays read-only.

- The writable modeled `ComponentVM<M>` takes an optional model equality: `ComponentVMOptions<M>.ModelEquals`, the `ComponentVMBuilder<M>.ModelEquals(...)` step and a protected constructor overload (spec/05 §3.4, ADR-0338, CVM-017). It is called as `equals(current, candidate)` before each assignment; true makes the assignment silent, and a throwing equality reaches the caller with the model unchanged. Without it the default `EqualityComparer<M>.Default` applies. Construction, `RepublishModel` and the read-only variants do not call it.

- `HierarchicalVM<TModel, TVM>` gains `IsChildrenMaterialized` and `MaterializedSubtree()` (spec/18 §4.1, ADR-0337, HIER-050, HIER-051). `IsChildrenMaterialized` is true when the node holds a child cache: false before the first `Children` read, after `InvalidateChildren()`, and after a rejected hydration. `MaterializedSubtree()` returns, as a new list, the node followed by its materialized descendants in pre-order; the list is a snapshot that a later structural change does not alter. Neither member calls a children factory, constructs a node or publishes a message, and a disposed node answers both. `MaterializedSubtree()` was a private helper that returned a lazy enumerator; it is now public and returns a list. A subclass member with either name hides the base member.

- `AsyncResourceVM<T>` gains a constructor overload with an `initialValue` seed (spec/23 §3, ARES-018, ARES-019, #2178). A seeded VM starts in `Ready` with the seed as its accepted value. Construction calls no loader and publishes no notification; load is disabled, reload is enabled and cancel is disabled. The seed is an ordinary accepted value for retention and cleanup: with `cleanupValue`, it is cleaned exactly once when a reload discards it, when a newer success replaces it, when `Reset()` releases it, or at disposal. If construction throws, the seed is not cleaned. The existing constructors are unchanged.

- `ObserveProperty(vm => vm.Property, equalityComparer)` returns a typed value stream of one component view-model property (spec/05 §2.4, ADR-0335, CVM-014 to CVM-016, #2176). Each subscription emits the current value during the subscribe call and each later changed value, skips values equal to the previous one under the optional comparer, and completes when the view-model is disposed. The stream reads the VM-local `PropertyChanged` event, not the message hub.

- `FormVM<TM>` gains `IsApproving` and `TryApproveAsync()` (spec/20 §2, §5.3, ADR-0334, #365). `IsApproving` is read-only: true from the admission of an approval until it settles, and false after disposal. It has no change notification of its own, since `ApproveCommand.CanExecuteChanged` already fires at admission and at settlement. `TryApproveAsync()` runs the same approval as `ApproveAsync()` and returns true only when this call's persister completed and its commit was applied; it returns false when the call is refused, released before its persister starts, when disposal suppresses the commit, or when a reset that committed in flight supersedes the commit. `FORM-051` and `FORM-052` conformance tests cover them.

- `FilteredCompositeVM<VM>` gains `MoveToFirstVisible()`, `MoveToLastVisible()` and a settable `Wrap` property, default `false` (spec/06 §9, ADR-0333, #620). The two moves select the first and last item of `Visible`, and all four moves assign through `SetCurrent`, so `Changed` fires once per effective change. With `Wrap` on, next on the last visible item selects the first and previous on the first selects the last; without it both clamp, as before. Next and previous select the first visible item when no item is current, with or without `Wrap`, and every move sets `Current` to null on an empty projection. Setting `Wrap` never fires `Changed`. `COMP-062` to `COMP-065` conformance tests cover them.

- `FormVM<TM>.Reset(initial)` replaces `Model` and `Snapshot` together, so a form whose target changes starts pristine (`IsDirty` is false) without persisting or being rebuilt. It revalidates and commits in one step, and publishes `ErrorsChanged` on a change, one `CanExecuteChanged` when validity or strict dirtiness changed, and one model `PropertyChangedMessage`, with no `FormRevertedMessage` (spec/20 §5.6, ADR-0332, #617). A reset that commits while an approval is in flight supersedes that approval's post-persist commit, so a late save cannot put the old record back; the approval still reports `OnApproved` for the record it saved. `FORM-047` to `FORM-050` conformance tests cover it.

- `DecoratorCommand`, `ConfirmationDecoratorCommand` and `CompositeCommand` implement `IReasonedCommand`, so `BlockedReason(parameter)` reports the blocked reason of their inner commands (spec/04 §8.1 to §8.3, ADR-0331, #2552). A decorator returns its inner command's reason, and a composite returns the first non-null child reason in child order while every child is blocked. Each returns null when disposed, and forwards the parameter as `CanExecute` does. `CMDD-021` and `CMDD-022` conformance tests cover them.

- `BlockedReason(() => ...)` on `RelayCommandBuilder`, `RelayCommandBuilder<T>` and `AsyncRelayCommandBuilder` adds a reason function beside the predicate. A non-null reason makes `CanExecute` false, and `BlockedReason()` returns it; the parameterized `BlockedReason(parameter)` passes the parameter to the function. `BlockedReason()` returns null while the command is disposed or in flight, and a reason function that throws blocks the command without a reason. `IReasonedCommand` and `IReasonedCommand<T>` declare the query, which `RelayCommand`, `RelayCommand<T>` and `AsyncRelayCommand` implement (spec/04 §5.1, ADR-0330, #616). `CMD-027` and `CMD-028` conformance tests cover them.

- `WithParameter(source)`, a `RelayCommand<T>` extension, turns a parameterized command and a parameter source into a relay command that every wrapper accepts. The source is read at each call, and disposing the result leaves the parameterized command (spec/04 §9.5, ADR-0329, #1842). `CMD-026` conformance test covers it.

- `SelectionSet<TKey>` holds a keyed multi-selection in selection order, beside `Current` (spec/21 §11, ADR-0324, #1643). `Add`, `Remove` and `Toggle` report whether the set changed or the key's new state, `AddRange` selects each key, `Replace` makes the keys the whole selection, and `Retain(keep)` and `Clear()` deselect. `Changed` is a hot stream that emits the new `Items` once per operation that changes the set, never when nothing changed, and delivers a change made during delivery in order to every subscriber. `Dispose()` empties the set without emitting and completes `Changed`. `COL-095` to `COL-097` conformance tests cover them.

- `MessagesFrom(this IMessageHub hub, object sender)` returns the messages of one sender through a sender-keyed route that `MessageHub` provides (spec 03 §3.7, ADR-0323, `HUB-016` and `HUB-017`, #1635). `WhenPropertyChanged`, `PropertyValueChangedMessagesFor` and `SubscribeValue` subscribe through the route, so a `Send` no longer runs one filter per sender-scoped subscription. A custom `IMessageHub` keeps the filter over `Messages`. The content and order of `Messages` do not change. Within one delivery, the helpers now run together at the position of the hub's router, not in subscription order among `Messages` subscribers (spec 03 §3.7 rule 3).

- `COL-094` conformance tests cover a failed token-page fetch: a failed load or refresh fails through its command, leaves Items, CurrentToken and HasMore unchanged, and publishes nothing (spec 21 §6.2, #1894).

- `ModalVM<T>` implements `IDismissalNotifyingModalVM<T>`, whose `Dismissed` stream emits the result once inside `Dismiss`, after `Result` and `IsDismissed` are set, then completes. A subscriber that joins after the dismissal receives the stored result at once. The interface is an extension, so existing `IModalVM<T>` implementers stay source-compatible. `DIA-014` and `DIA-015` conformance tests cover it (spec/19 §3, ADR-0319, #1638).

- `new MessageHub(bool developmentDiagnostics)` sets the development drain bound per hub, in any build: `true` applies it and `false` applies none. `new MessageHub()` keeps the default, which applies it in a Debug build and not in a Release build (spec/03 §3.3, ADR-0317, #2502). A hub with the bound off delivers a finite batch of any length. `HUB-015` conformance test covers it.

- `ReadOnlyObservableList<T>` has a public constructor, `new ReadOnlyObservableList<T>(list)`, that wraps an `ObservableList<T>` a consumer owns in a read-only facade (spec/21 §3.7, ADR-0313, #1861). The facade reads through to the list and stays attached to it, so create one facade per list. `COL-093` conformance test covers it.

- `ChangeSet<TKey>` collects keyed added, changed and removed marks that coalesce until the host takes them (spec/21 §10, ADR-0309, #1658). `MarkAdded`, `MarkChanged` and `MarkRemoved` combine per key by the §10.1 table. `Take()` returns a `ChangeSetDiff<TKey>` with `Added`, `Changed` and `Removed` lists in the set's order, and empties the set, so a mark made after it belongs to the next take. `Pending` emits when a mark makes an empty set non-empty. `Dispose()` clears the set and completes `Pending`. Every member is safe from any thread. `COL-088` to `COL-092` conformance tests cover them, and a unit test covers four threads marking 1,000 distinct keys each.

- `PagedComposition<TVM>` has four page commands, `MoveToFirstPageCommand`, `MoveToPreviousPageCommand`, `MoveToNextPageCommand` and `MoveToLastPageCommand`, each a `RelayCommand` (spec/21 §5.1, ADR-0308, #1628). Each runs its move method when its predicate holds: first and previous when `CurrentPageIndex > 0`, next and last when `CurrentPageIndex < PageCount - 1`. The pager builds a command on first read and disposes it in `Dispose()`, after which the command is inert. `PagedComposition<TVM>.Refresh()` re-reads an unobserved source and clamps `CurrentPageIndex`, publishing `PageCount`, `CurrentPageIndex` when the clamp moved it, and `Items`; after disposal it changes nothing. `COL-086` and `COL-087` conformance tests cover them.

- `FilteredCompositeVM<VM>.Refresh()` reruns the current predicate over the source and reconciles `Current` by the cursor policy, as a predicate change does (spec/06 §9, ADR-0307, #1631). It is for a predicate that reads state outside the source. It raises one `Changed`, and a disposed view changes nothing. `ScoredFilteredCompositeVM<VM>.RefreshScores()` runs the same recompute and is unchanged. `COMP-061` conformance test covers it.

- `FilteredCompositeVM<VM>` takes an optional `IComparer<VM>` that orders the visible items (ADR-0306, #2564). It is a new last parameter of the public constructor, set through `SetComparer(IComparer<VM>?)`, and read through a protected `Comparer` property. Equal items keep source order. A `ScoredFilteredCompositeVM<VM>` orders by descending score, then the comparer, then source order. Setting or clearing the comparer recomputes the projection and raises one `Reset` and one `Changed`, and changes nothing after `Dispose`. `COMP-059` and `COMP-060` conformance tests cover the ordering, the rollback of a throwing comparer, and the scored tie-break.

- `FilteredCompositeVM<VM>` is an observed paging source (ADR-0305, #1629). The view enumerates as its `Visible` sequence, implements `IReadOnlyCollection<VM>` and `INotifyCollectionChanged`, and raises one `Reset` after each projection recompute, after `Current` is reconciled and before `Changed`. A change of `Current` alone raises none, and nothing is raised after `Dispose`. `PagedComposition<TVM>` accepts the view as its source with no change to the pager. `COL-084` and `COL-085` conformance tests cover the paging rules and the `Reset` rules.

- `COL-082` and `COL-083` conformance tests for the any-change stream of `ObservableList<T>` (ADR-0304, #1632). The existing `CollectionChanged` event already fires once per effective change, after the granular event and before `Count`, and once at the outermost batch exit. C# adds no member and changes no behavior.

- `AsyncResourceVM<T>.RefreshAsync(CancellationToken)` and `EnsureLoadedAsync(CancellationToken)` intents (ADR-0302, `ARES-014`, `ARES-015`). `RefreshAsync` loads from `Idle` and reloads from `Loading`, `Ready` or `Error`, superseding a current operation. `EnsureLoadedAsync` loads from `Idle` and retries from `Error`, and in `Loading` or `Ready` starts nothing and completes at once without waiting. Both are admitted in one step under the resource gate, and a disposed resource is a silent no-op. Neither adds a command.

- `AsyncResourceVM<T>.Reset()` intent returns a loaded, failed or loading resource to `Idle` and releases its accepted or retained value through the cleanup callback once (ADR-0303, `ARES-016`, `ARES-017`, #1622). It cancels the current operation and both async commands, makes in-flight work stale, and publishes one `State` change. It has no command. From `Idle` and after disposal it is a silent no-op, and it never calls the loader.

- `ARES-001` tests assert the construction hint (ADR-0296, #1589). This flavor already behaved this way.

- `CMD-024` conformance test: a raising predicate makes `CanExecute` return `false` (ADR-0293).

- `FORM-009` conformance test for the awaited approve of a clean strict form (ADR-0291, #1803).

- `FormVMBuilder<TM>.BuildWithSnapshotter()`, trim-safe (#1713). The `net8.0`
  build declares `IsAotCompatible`; both `FormVM<TM>` constructors and `Build()`
  carry `RequiresUnreferencedCode` and `RequiresDynamicCode`.

- `DPROP-014` conformance test: a `DerivedProperty` read before every source has emitted raises the no-value error, and the first value is silent (ADR-0272, #1767).

- `CMDD-020` conformance test: a `CompositeCommand` stops at a child whose `Execute` throws (ADR-0269).

- `ARES-021` conformance test: a `Reset()` whose cleanup callback starts a load publishes one `State` change, the load's own (ADR-0410, #2747).

- `HUB-014` conformance test: the development drain bound reports a publish cycle (ADR-0268).

- `HIER-045` conformance tests (ADR-0258, #1919). An eager `HierarchicalVM`
  skips a disposed child in `Construct()` and `Reconstruct()`, and the live
  sibling is constructed. C# already behaved this way, so the test passes with
  no source change.

- `LIFE-015` tests now assert the `Construct()` outcome. An admitted dispose
  from the construct hook skips population: the factory runs 0 times and
  `Construct()` does not throw. A dispose that a current publication defers
  during the hook still reaches population: the factory runs once and the attach
  is refused with `ObjectDisposedException`. A `GroupVM` deferred case has the
  same test. This flavor already behaved this way (ADR-0252, #1805).

- `ComponentVMBase.Dispatcher`: a protected read-only property that gives a
  subclass in any assembly the dispatcher its base was constructed with
  (ADR-0229, #1597). A subclass that declares its own `Dispatcher` member gets
  warning CS0108. A nested subclass whose base initializer names an enclosing
  `Dispatcher` identifier now binds to the inherited property, so it must
  qualify that identifier with its enclosing type. In any subclass, an unqualified
  `Dispatcher` type name (for example Avalonia `Dispatcher.UIThread` or WPF
  `Dispatcher.CurrentDispatcher`) now binds to this property. Write the
  namespace-qualified type, or add a `using` alias (#2295).

- `ARES-013` conformance tests (ADR-0228, #671). A discard-mode retry
  cancelled from a value-less `Error` restores that `Error`.

- `AGG-008` conformance tests (ADR-0224, ADR-0226, #1324). A refused
  `Construct()` or `Reconstruct()` disposes the fresh candidate and keeps the
  owned candidate's status and parent. C# already behaved this way.

- `DelayedTask`: a disposable helper that holds at most one delayed action on
  an injected scheduler. `Schedule` replaces a pending action and restarts its
  delay, `Cancel` stops it, `IsPending` reports it, and disposal cancels it
  (ADR-0219, spec/11 §6.3, `DLY-001`..`DLY-005`, #670).

- `COMP-053` conformance tests (ADR-0218, #1312). The selector receives
  the live membership. This flavor already behaved this way.

- `COMP-040` tests now assert that the rollback error carries the
  original and the first compensation failure (ADR-0218, #1305). This flavor
  already behaved this way.

- Protected `NotifyPropertyChanged` and `RaisePropertyChanged` helpers
  on `ForwardingComponentVM<M>` and `ForwardingCompositeVM<VM>` (#1352). They
  act on the wrapped VM: the hub message names the wrapped VM as its sender,
  and the decorator's `PropertyChanged` event fires once.

- `COL-072`, `FWD-006` and `CMDD-019` conformance tests (ADR-0220,
  ADR-0221, ADR-0222). They cover the #1352 change in this subsection and the
  #1367, #1430 and #1459 changes under Changed and Fixed.

- `COL-071` and `AGCH-012` conformance tests (ADR-0214). A duplicate
  `ObservableDictionary.Add` already threw `ArgumentException` and changed
  nothing.

- `UTIL-004` conformance tests (#1435, ADR-0212). `walk`, the expanded walk
  and `find` report invalid children-factory output as a recoverable error,
  assign no parent and retry the factory on the next walk; `find` returns a
  match that it reaches before the failing node. C# already behaved this
  way.

- `COMP-050`, `COMP-051`, `COMP-052` and `LIFE-022` conformance tests
  (ADR-0188, ADR-0189).

- `CMD-020` and `FORM-043` conformance tests (ADR-0195, ADR-0196,
  #1327). C# already behaved this way.

- `COL-067` conformance tests (#1176, ADR-0177). An
  `ObservableDictionary` mutation changes the entries and `Count` first. Then
  it updates each key view that changes, raises the dictionary events and
  sends the hub message. The order of the two key-view notifications is not
  specified. C# already behaved this way.

- `FORM-044` conformance tests (#1415, ADR-0216). A failed send of an
  update's queue stops the later sends and releases a nested approval without
  calling its persister. C# already behaved this way.

- The opt-in `TreeSelection<TModel, TVM>` helper (`VMx.Hierarchical`)
  holds one current node of a hierarchical tree (#667, ADR-0164,
  HIER-033..HIER-040). It is constructed on a root node and exposes `Current`,
  `CanSelect(node)`, `Select(node)`, `Clear()`, a hot
  `IObservable<TVM?> CurrentChanged` and `Dispose()`. `CanSelect` walks only
  `HierarchicalParent` links and status, so it never invokes a children
  factory. `Select` throws `InvalidOperationException` for a node outside the
  root's materialized tree or under a disposed node. The helper watches the
  hubs of the path from the current node to the root and clears the selection
  when the node is removed, transferred out, dropped by an invalidation or
  disposed. A move inside the tree keeps the selection. The helper publishes
  nothing to a hub and never changes a node. `Dispose()` releases the hub
  subscriptions, sets `Current` to null without emitting, completes the stream
  and rethrows the first failure. `HierarchicalVM` gains no member.

- `ExpandableState.ExpandCommand`, `CollapseCommand` and
  `ToggleExpansionCommand` (#660, ADR-0159, EXP-006..008). Each command's
  predicate is the matching `Can*` check, its task calls the verb, and its
  `CanExecuteChanged` fires on every expansion change. The helper builds each
  command on first read and owns it: `Dispose()` disposes the commands, which
  are then inert. An owner re-exports a command instead of building one.

- A `MessageHubExtensions.WhenPropertyChanged(IMessageHub, object, params string[])` overload emits each message from the sender whose property
  name is any of the names. It makes one hub subscription and emits each
  matching message once, in hub order. A null array throws
  `ArgumentNullException`; an empty array or a null name throws
  `ArgumentException`. A call with one string still binds to the single-name
  overload. Source break: a call whose only name is the `null` literal, `null!`
  or `default`, a method group with no target type, and a `cref` to the method
  group without parameters are now ambiguous and must name the overload. A
  call with no names now compiles and throws `ArgumentException` (spec/03 §7.2,
  ADR-0160, #664).

- Opt-in reverse child order for container teardown (#662, ADR-0161,
  GRP-014, COMP-046). The new `ChildOrder` enum (`VMx.Components`) has
  `Insertion` (the default) and `Reverse`. `GroupVMBuilder<VM>`,
  `CompositeVMBuilder<VM>` and `CompositeVMOfMBuilder<M, VM>` gain
  `.DestructOrder(ChildOrder)`, and `GroupVMOptions<VM>` and
  `CompositeVMOptions<VM>` gain `DestructOrder`. With `Reverse`, destruct (also
  the destruct phase of `Reconstruct()`) and the `Dispose()` cascade walk the
  children last-first. Construct order is unchanged, and every child is still
  disposed before the container publishes `Disposed` (LIFE-013). New protected
  `GroupVMBase<VM>` and `CompositeVMBase<VM>` constructor overloads take the
  order for custom containers.

- The child-transition helper and member disposal for leaf view-models
  (#661, ADR-0162, LIFE-016..LIFE-020). The protected
  `ComponentVMBase.TransitionChildrenAsync(children, construct, after)` and
  `CompleteLifecycleHookAfter(Task)` are now supported API: a subclass calls
  `CompleteLifecycleHookAfter(TransitionChildrenAsync(members, construct: true))` from its own hook. The walk takes the children in the given order,
  skips a child already at the target, joins a child already in transit,
  waits for a background child, and rolls the parent back when a child fails.
  Pass the reversed list to destruct in reverse. The new protected
  `OwnMember<T>(T member)` registers a member view-model that `Dispose()`
  disposes in registration order, after a container's children and before
  this VM publishes `Disposed`. Member disposal is best-effort and rethrows
  the first failure. While the member cascade runs, a further `Dispose()` on
  any thread returns at once and does nothing. A member registered after
  disposal started is disposed at once, and registering the VM itself throws
  `InvalidOperationException`.

- `ComponentVMBase`, `ComponentVMBaseOfM<M>`, `CompositeVMBase<VM>`, and
  `GroupVMBase<VM>` have protected constructor overloads without `hint`, which
  default it to an empty string as the builders do (spec/10 §4). The
  `ComponentVMBaseOfM<M>` overload also makes `modeledHinter` optional, with
  an empty hint by default, and takes the remaining arguments as optional
  parameters (#663).

- `ForwardingComponentVM<M>` and `ForwardingCompositeVM<VM>` have protected
  `Own<T>(T)` and `Own(Action)` overloads. They register a resource on the
  wrapped VM's terminal cleanup: it is disposed, in LIFO order with the wrapped
  VM's other resources, when that VM is disposed through any decorator or
  directly, and at once if it is already disposed. A decorator that wraps a VM
  not derived from `ComponentVMBase` throws `InvalidOperationException`. A
  subclass that already declares a member named `Own` with the same signature
  now hides the new one and gets warning CS0108, which fails a build that
  treats warnings as errors (`FWD-005`, ADR-0151, spec 3.30.0) (#650).

- `DerivedProperty.FromSources`, the N-source factory name that Python, TypeScript, Swift and Rust use (ADR-0327, #1586).

- `AsyncResourceState<T>.ValueOr(fallback)` returns the carried value or the fallback (spec/23 §2, ADR-0362, `ARES-020`, #378).

- `ChoiceState<T>` holds one value among a fixed list, for a segmented control or a group of option cards. `Select(value)` changes `Current` and emits it on `CurrentChanged`, `SelectCommand` selects its parameter, and `Options` gives one `ChoiceOption<T>` for each value, with its label, its state and its place beside the current value. An `enabled` delegate can block values. The helper publishes nothing on a hub; its owner forwards `CurrentChanged`. `CHOICE-001` to `CHOICE-005` cover it (spec/14 §5, ADR-0449, #2181).

- `collection.Reconcile(items, itemKey, childKey, create, update)` in `VMx.Collections` makes the children of a `CompositeVM<VM>` or a `GroupVM<VM>` equal a snapshot of items, matched by key: it removes the children without an item, moves and updates the known ones, and creates the new ones. One batch covers all changes, so the collection publishes one `Reset`, or nothing when its members and their order stay. A kept child keeps its instance and `Current`. Each removed child is destructed when it is Constructed, and then disposed, after the `Reset`. Duplicate keys, a disposed collection and a nested reconcile are refused before any change. `COMP-067` to `COMP-069` cover it (spec/06 §4.5, ADR-0451, #578).

- `KeyedCompositeVM<TKey, VM>` is a composite that opens one child per key: a tab, a mode or a selected kind. `Open(key, create)` selects the child of a key, or creates, adds, constructs and selects a new one. With the default `KeyedRetention.DisposeInactive`, the previous child is then removed, destructed when it is Constructed, and disposed; `RetainAll` keeps it. A failed create or construct keeps the previous child. `TryGet(key)`, `ActiveKey` and `TryGetActiveKey(out key)` read the keys, and `Close(key)` ends a child. A child that leaves in another way loses its key and is not disposed. A reconstruct selects the active key again. `KEYED-001` to `KEYED-005` cover it (spec/06 §10, ADR-0452, #618).

- `AsyncRelayCommand.WhenIdleAsync()` waits until the run in flight has settled: its body has ended, `IsExecuting` is false and the completion `CanExecuteChanged` was raised. It replaces a poll of `IsExecuting` before a restart or a disposal: call `Cancel()`, await `WhenIdleAsync()`, then `Dispose()`. The task never faults, and it is already complete on an idle or disposed idle command. The member is on the class only, not on `IAsyncCommand` (spec/04 §10.7, ADR-0468, `CMD-029`, `CMD-030`, #1617).

### Changed

- The `HIER-011` conformance tests also check the removal of a node that is not a child (ADR-0497, #1773). No source change.

- `AttachMany` walks a snapshot of the materialized subtree. A key selector that materializes children during the walk no longer extends the walk (ADR-0337).

- `ComponentVMBase.Type` is virtual and returns `ViewModelType.Component`; a subclass no longer needs to override it (spec/01 §1.3, ADR-0465, #1654). It was abstract, and every existing override still compiles and wins. `HIER-053` and `ARES-022` conformance tests: a `HierarchicalVM` node and an `AsyncResourceVM` report `Component`.

- Conformance tests `COMP-066` and `GRP-019` for a deferred batch `Reset` that fails after a failed operation (ADR-0408, #2592). C# already discards the `Reset` failure on that path, its stream-fed route; no source change.

- `DecoratorCommand` now propagates the inner command's failure when the post-action also fails (spec 04 §8.4, `CMDD-023`).

- Container membership checks use an identity index (#2503).

- Internal: `NotifyPropertyChanged` no longer allocates a closure and two delegates per property change. It passes its state to the `FirstFailure.Capture` state overload through `static` lambdas. The hub message and local event keep their order, payloads and first-error rethrow (#2501).

- `TokenPagedComposition` constructor gains an optional `cleanupItem` parameter after
  `pagesEqual` (ADR-0301, #1627). Existing source calls compile unchanged; recompile
  binary consumers.

- `PackageProjectUrl` names the documentation site,
  `https://thekaveh.github.io/VMx/`, instead of the repository, and the package
  README links its guide pages on the site (#1870). `RepositoryUrl` is
  unchanged.

- Internal: `RelayCommand` and `RelayCommand<T>` share one internal core for the trigger, notification and disposal code, and `RelayCommand`, `RelayCommand<T>` and `ModeledCrudCommands` use one disposed-flag form. No public member changes (#1932).

- `Clear()` on an empty `ObservableDictionary`, `CompositeVM` or `GroupVM` no longer raises a local `Reset`, publishes a hub `Reset` or dirties a batch (ADR-0292, #1781).

- A `TokenPagedComposition` load whose page is empty no longer publishes a `Reset` collection event. It still publishes the `Items`, `CurrentToken` and `HasMore` notifications and re-signals both commands (ADR-0287, spec/21 §6.2, `COL-078`, #2310).

- `COMP-057`: a disposed composite or group refuses membership changes (ADR-0285, #1800).

- Structural calls send the receiver's `TreeStructureChangedMessage` before the moved child's `Parent` message, so a change made by a `Parent` subscriber is published after the call's own structure message (ADR-0284, `HIER-049`, #1908). Counts and values are unchanged.

- `TokenPagedComposition` takes an optional `cleanupItem` callback. It runs once for each
  item that a replacing refresh displaces, that a fetched page does not commit, or that the
  pager holds at `Dispose`, after the notifications of the releasing operation. A failing
  callback skips no later item. Without it nothing changes (ADR-0301, spec/21 §6.2,
  `COL-079`..`COL-081`, #1627).

- Document that the caller owns `TokenPagedComposition` items; the pager never disposes them (ADR-0273, `COL-077`). No behavior change.

- Internal: the one-step is-current setter, the builder `Parent(...)` setters and their fields, and the unused `ToIntermediate` are removed. No public member changes (#1935).

- Internal refactor with no public change: the mutation scope of
  `ServicedObservableCollection`, the membership subscription of the
  serviced, composite and group types, the owner-chain walk and the lazy
  population of `CompositeVM` and `GroupVM` each have one implementation.
  Exception messages are unchanged (#1941).

- The `netstandard2.0` build no longer references `System.Collections.Immutable`.
  `AsyncRelayCommandBuilder` keeps its triggers in an array copied per step, so
  each `Triggers` call still returns a new builder and the public API is
  unchanged. The package is still pinned centrally for the test projects.
  On `netstandard2.0`, a disposed `AggregateChangeStream` now reports its full
  type name as `ObjectDisposedException.ObjectName`, as `net8.0` already did.

- Disposing a live `CompositeCommand`, `DecoratorCommand` or
  `ConfirmationDecoratorCommand` now raises the wrapper's own
  `CanExecuteChanged` once, as TypeScript and Swift do (#1459, spec/04 §8.4).
  Handlers of the inner command receive nothing.

- The construct walk of a composite or group now counts members only
  (ADR-0186, spec/06 §5.1, #1313). It checks membership before it starts or
  joins a child, and again after the child settles. A child that a removal or
  a failed add takes out during the walk does not roll the container back, and
  the walk does not construct a snapshot child removed before it reaches it.
  `COMP-047` and `GRP-015` cover the four removal cases.

- A container membership change never waits for another thread's
  membership transaction (ADR-0187, spec/06 §4.2, #1314). While any thread
  holds the transaction, add, insert, index replacement, population, transfer
  detach, remove, `RemoveAt` and `Clear` fail at once with the "membership
  transaction in progress" error and change nothing. Disposal still waits.
  `COMP-048` and `GRP-016` cover the rule. Before, a `GroupVM` waited for an
  add.

- `ICollectionChangedMessage<T>` is covariant (`out T`) (#1356). A hub
  filter on `ICollectionChangedMessage<IComponentVM>` now also receives the
  `CollectionChangedMessage<VM>` of every `CompositeVM<VM>` and `GroupVM<VM>`
  whose child type is a reference type that implements `IComponentVM`, and
  the messages of collections whose element type derives from the filter's
  type argument.

- A refused child `Select()` or `Deselect()` now changes nothing and
  throws nothing (ADR-0188, #1424). Before, it threw
  `InvalidOperationException`.

- The fire-and-forget `Execute()` of `ConfirmationDecoratorCommand`
  no longer runs the inner command inside its own call when the confirmation
  is already complete (ADR-0195, spec/04 §8.3.1, #1327, `CMDD-018`). The inner
  command now runs after `Execute()` returns, on a thread-pool thread, not
  through the caller's `SynchronizationContext`. Migration: code that needs
  the inner command to have run calls `ExecuteAsync()` and awaits it, or waits
  for the inner command. The post hook of an outer decorator and a
  `SucceedWith` successor now run before a confirmed inner command.

- The README now states that a confirmed inner command, the
  completion notifications of an `AsyncRelayCommand` and a
  `TokenPagedComposition` load can run on a thread-pool thread (documentation
  only; ADR-0195, spec/11 §3.1, #1345). VMx keeps `ConfigureAwait(false)` and
  does not marshal this work.

- **Source-breaking:** `ObservableDictionary.Keys1` and `Keys2` now
  return a read-only `ReadOnlyObservableList<TKey>` (#1316, ADR-0193,
  `COL-070`). The view reads and notifies as before, but it has no mutator and
  no batch member. Its `CollectionChanged`, `PropertyChanged` and granular
  events carry the view as sender. Before, it was the backing
  `ObservableList`, and a caller edit made it disagree with the entries. This
  is a narrow 3.x exception (ADR-0009 §2.21). Migration: change an
  `ObservableList<TKey>` annotation on a key view to
  `ReadOnlyObservableList<TKey>`. Change keys through the dictionary.

- A `CollectionChangedMessage` from a `CompositeVM` or `GroupVM` now
  carries the container's `Name` as its `SenderName` (#1309, ADR-0194). Before,
  it carried the runtime type name, such as `` CompositeVM`1 ``. A hub filter on
  that type name must use the container's name or sender identity instead.
  Plain collections and dictionaries keep their type name. `SenderName` is now
  an `init` property; its default is still the sender's runtime type name.

- A `SetModel` or deny made in the caller's own approval
  pre-publication window no longer waits for another thread's publication
  scope. It is queued at once (ADR-0215, spec/20 §5.5, #1426).

- A non-strict `FormVM` update no longer compares the model with the
  snapshot (ADR-0216, spec/20 §5.2, `FORM-045`, #1355). A non-strict
  `SetModel` runs the equality once, and a non-strict deny not at all.

- The protected `CompositeVMBase.ConstructChildren()`,
  `ComponentVMBase.CompleteLifecycleHookAfter(Task)` and
  `ComponentVMBase.TransitionChildrenAsync(children, construct, after)` now
  throw `InvalidOperationException` when they are called outside the VM's own
  construct or destruct hook (#661, ADR-0162). `TransitionChildrenAsync`
  throws synchronously and starts no child. This breaks an external subclass
  that called one of them from anywhere else.

- The `netstandard2.0` dependency floors of the `VMx` package move to the
  10.0.14 servicing releases of `System.Text.Json`,
  `System.Collections.Immutable`, and `Microsoft.Bcl.AsyncInterfaces` (#519,
  #646).

- `FormVM` no longer delivers a notification while it holds its
  state lock or the old `ApproveErrors` lock (ADR-0176). `SetModel` and deny
  deliver `ErrorsChanged` in an update scope, and `CanExecuteChanged` after
  it. Other threads' form calls wait for that scope, so error maps still reach
  observers in commit order. The admission `CanExecuteChanged` no longer opens
  a scope, so another thread's `SetModel` or deny runs during it. A
  `Dispose()` on another thread no longer waits for an `ApproveErrors`
  delivery. It defers the teardown until that delivery returns. A `Dispose()`
  from an `ApproveErrors` observer on the delivering thread also defers it.
  Before, it completed the channels during that delivery.

- `CMD-023` conformance test and stream-fed start notifications (ADR-0276, #1909): a failing `CanExecuteChanged` observer on the execution-start notification no longer cancels an `AsyncRelayCommand` run, an `AsyncResourceVM` load or a `FormVM` approval.

- A subscription made after disposal to a VMx-owned stream now receives
  completion only, instead of a disposed-object error or a raise at subscribe;
  subjects are still released (spec/01 §4, ADR-0310, `DISP-015`, #1839).

- Disposing an `AsyncRelayCommand` now raises `CanExecuteChanged` once, after
  the command is inert, so a bound control shows the disabled state (spec/04
  §10.2, ADR-0311, `CMD-025`, #1849).

- `ConfirmationDecoratorCommand.ExecuteAsync` makes its parameter optional (#1841).

- A cancelled `DialogServiceModalExtensions.Present` dismisses the modal with its cancellation result (ADR-0312, #1841).

- Internal: `ComponentVMBase` keeps its five test-only lifecycle probes in one lazily created holder, null until a test sets one, instead of five fields on every instance. The test-only members keep their names and behavior (#1934).

- Factory population checks duplicate child identities with one identity set, so the check is linear instead of comparing each candidate with every earlier one. The exception and its message are unchanged (#2503, #2743).

- `AsyncRelayCommand` documents that it ignores a passed parameter (ADR-0416, #1595).

- Document that an empty `FileFilter` extension list means no restriction
  (ADR-0444).

### Deprecated

- `DerivedProperty.FromMany`: use `FromSources` (ADR-0327, #1586).

- The public parameterless constructors of `RelayCommandBuilder`, `RelayCommandBuilder<T>` and `AsyncRelayCommandBuilder`: use `RelayCommand.Builder()`, `RelayCommand<T>.Builder()` and `AsyncRelayCommand.Builder()` (ADR-0327, #1586). The next C# major removes them.

- `FilteredCursorPolicy.PreserveIfVisible` is deprecated: it behaves exactly like `Clear`, so use `Clear`. `COMP-033` now covers all three policies (ADR-0443, #1764).

### Fixed

- Adding a view-model to a container refuses an owner that sits under one of its members. Before, the add checked only the container parents, so the owner cycle through the member was accepted. The refusal comes before any change (spec 02 §7.1, ADR-0510, `LIFE-027`, #3259).

- A change that a `DerivedProperty.ValueChanged` or `DiscriminatorVM.ActiveChanged` subscriber makes while it receives a value is delivered after that value has reached every subscriber. Before, a later subscriber received the new value first and the old value last. A disposal inside such a delivery drops the waiting change (spec 15 §4.3, spec 22 §3, ADR-0509, `DPROP-021`, `DISC-011`, #3262).

- A lifecycle call from another thread waits while the VM still publishes the settled status of its last transition, and the state after that transition decides it. Before, a thread that saw `Constructed` could get `StatusTransitionException` from its next `Destruct()` or `Reconstruct()`. The async methods wait in the same way before they return their task. A call on the delivering thread, and a call whose wait would close a wait-for cycle, are still refused at once (spec 02 §2.4, ADR-0487, `LIFE-026`, #3162).

- Two owners on two threads no longer both register one member. `OwnMember` checks the member's owner and records the registration as one step, under a lock that all owners share (spec/02 §7.1, ADR-0403, `LIFE-025`, #2985).

- A subscription of `ObserveProperty` delivers one value at a time and no older value after a newer one when the property changes on more than one thread, and its last value equals the property when no notification is in progress. Before, it called the getter and the subscriber under a lock, so a subscriber that waited for a thread which changed the property blocked forever. A change that a subscriber makes is delivered after the value that it handles (spec 05 §2.4 rule 8, ADR-0478, #3025).

- A change that an `ExpandableState.IsExpandedChanged` subscriber makes while it receives a value is delivered after that value has reached every subscriber. Before, a later subscriber received the new value first and the old value last. `IsExpanded` still changes at once (spec 05 §8, ADR-0474, `EXP-011`, #3150).

- A value that reaches a `DerivedProperty` while another thread disposes it is dropped, as in Swift and Rust. Before, the call that made the source emit could throw `ObjectDisposedException`, and the later subscribers of that source missed the value (#3151).

- `ChangeSet.Pending` reaches every subscriber when one throws, and a failing subscriber stays attached. The mark or `Dispose` call rethrows the first failure after every subscriber ran, as `SelectionSet` already did. Before, the first failure stopped the later subscribers, detached the failing one, and left a host's flush unscheduled (spec/03 §3.6, ADR-0398, `COL-098`, #2783).

- A fixed aggregate slot refuses a view-model that another view-model registered with `OwnMember`, with the `InvalidOperationException` of an owned component, before it changes any slot. A failed population, and a refused or failing `CompositeVMOf` projection, no longer disposes such a member: the candidate cleanup skips it (spec 08 §2, ADR-0407, `AGG-009`, #2588).

- A container refuses a view-model that another view-model registered with `OwnMember`, with `InvalidOperationException`: `CompositeVM` and `GroupVM` on add, insert, index assignment and population, and `HierarchicalVM` on `AddChild`, `ReparentChild` and in the result of its children factory. `HierarchicalVM.AttachMany` does not throw and rejects such an item with `AttachmentFailed`. The container does not change, and the member keeps its owner and is not disposed. Before, the container took the member, which then had two owners. The cycle check of `OwnMember` also goes up through hierarchical parents, so a view-model refuses a node above its owner with `InvalidOperationException` (ADR-0236 §2.1, #2143).

- `OwnMember` refuses a view-model that has a composite, group or aggregate parent, or that another view-model registered, and an owner above the registering view-model, with `InvalidOperationException`; a refused call registers nothing. Registering a member again from the same view-model keeps one registration, and each member records its owner until the owner takes its members for disposal (spec 02 §7.1, ADR-0403, `LIFE-025`, #2587).

- `DerivedProperty` keeps its last value and stays subscribed when its transform or source fails; the failure is reported on the stream-fed route (spec 15 §4.2, ADR-0358, #374).

- Command wrappers attach to their inner command only while their own `CanExecuteChanged` has a handler, so an undisposed wrapper from `Confirm`, `PrecedeWith`, `SucceedWith` or `WrapWith` no longer leaks (ADR-0355, #371).

- The lifecycle table loads through a source-generated context. Before, the
  first `Construct()` in a trimmed or NativeAOT app threw (#1713).

- A `CompositeVMOf` population that the attach step refuses before any child construct starts now disposes its unowned candidates (#2299, ADR-0286, `COMP-058`).

- A null projected child fails with the null-child error. A null child from a plain `CompositeVM` children factory now fails with the same error, `ArgumentNullException`, before anything attaches. Plain factories still dispose nothing.

- A null child from a `GroupVM` children factory fails with the null-child error of a `CompositeVM`, `ArgumentNullException`, before anything attaches (#3164). Before, the error named an internal parameter, and two null children failed with the duplicate-child error.

- A confirmed modeled-CRUD Update or Delete runs only on the item current when the prompt opened; a selection change while the prompt is open skips the action (ADR-0283, `COMP-056`, #1906).

- A modeled leaf's setter prepares the hint, commits `Model` and `ModeledHint` together, then notifies. A failing hinter changes nothing, and a nested assignment supersedes the outer hint notification and callback (ADR-0282, `CVM-013`, #1879).

- Batch attachment: a structural root that gains a parent hands its parked items to the new structural root, and a resent parked instance is reported once (ADR-0281, `HIER-047`, `HIER-048`, #1880).

- A cross-thread notification-hub `Post`, `Resolve` or `Dispose` wait joins the wait-for graph. A cyclic wait is refused and returns at once; its snapshot is delivered later, in order (ADR-0280, `NOTIF-024`, #1877). The `WaitForGraph` members that `VMx.Notifications` calls stay internal and keep their signatures within the VMx major; `VMx.Notifications` accepts only the VMx major it was built against (ADR-0411, #2779).

- `ConfirmationVM` and `NotificationVM` raise their resolution changes even when the hub's `Resolve` throws, as `Dismiss` does (ADR-0278, `NOTIF-023`, #1847).

- A `TreeSelection.CurrentChanged` subscriber that throws no longer stops later subscribers or detaches itself. `Select`, `Clear` and `Dispose` rethrow the first failure after every subscriber has run (#2302, ADR-0277, `HIER-046`).

- A failing `IsExpandedChanged` subscriber no longer stops the expansion commands' triggers, and the verb call returns normally (#1882, spec 03 §3.6).

- A structural call on a `GroupVM` or `CompositeVM` made during that container's own
  publication is refused (ADR-0264, ADR-0266, #1915, `GRP-018`, `COMP-055`). Every
  structural mutator (`Add`, `Insert`, indexer set, `Remove`, `RemoveAt`, `Clear`,
  `Move`) holds the membership transaction through its publication. A subscriber
  that calls one on the same container gets `InvalidOperationException` before the
  change, so the hub sees the outer change first. Before, group `Remove`,
  `RemoveAt`, `Clear` and `Move`, and composite `Move`, published with no transaction
  open. A batch's outermost `Reset` holds the transaction too. If a transaction is
  already open when the batch closes, the `Reset` waits for that transaction to end.
  A structural call from another thread during these publications now fails at once.

- A batch that closes while another thread ends a `CompositeVM` or `GroupVM` membership transaction delivers its `Reset` before the transaction is released (ADR-0266, #2735). The end step checks for the deferred `Reset` and releases the transaction under one lock. Before, a `Reset` that closed between the check and the release was lost until a later change.

- `TokenPagedComposition`: a load or refresh whose auto-construct fails throws the
  construct failure and destructs the items it constructed, in reverse order
  (spec/21 §6.2, ADR-0261, #1907, `COL-075`). A failed compensation throws an
  `AggregateException` that holds both failures. Before, the earlier items stayed
  `Constructed` outside `Items`.

- The child-transition helper refuses a walk that would wait on itself. A walk that
  lists its own view-model, or that joins a child whose walk waits back on it, throws
  `InvalidOperationException` before it starts or joins a child, and the walking
  view-model rolls back. Before, such a walk left every view-model on the cycle
  `Constructing` (ADR-0255, #1962, `LIFE-023`, `LIFE-024`). Container walks follow the
  same rule.

- `PagedComposition`: a page move clamps a stale `CurrentPageIndex` before it picks
  its target (ADR-0251, #1917). After an unobserved source shrinks, `MoveToLastPage`,
  `MoveToNextPage` and `MoveToPreviousPage` land on a page in range, where a stale
  index used to leave the pager on an empty page. A move that changes no index
  publishes nothing, as before.

- `HierarchicalVM.InvalidateSubtree` no longer recurses once per tree level, so a
  materialized subtree deeper than the call stack no longer overflows it. Each node
  holds a reference to its tree root. Factory and batch attach check for a cycle in
  O(1), and an explicit add or reparent walks the receiver's ancestors only for a
  move within one tree, so building a chain is linear in its depth. Error texts and
  the reach of `InvalidateSubtree` are unchanged (spec/18 §5, ADR-0247, ADR-0248,
  #1912).

- Tree walks (`Tree.Walk`, `Tree.WalkExpanded` and `Tree.Find`) and the path-cache
  invalidation of a `HierarchicalVM` no longer recurse once per tree level. A tree
  deeper than the call stack no longer overflows it. Walk order, the timing of child
  reads and the factory error rule are unchanged (spec/13, #1912).

- `SelectCommand` and `DeselectCommand` re-raise `CanExecuteChanged` when the VM's
  `IsCurrent` flag or its `Parent` link changes. A select, a move of `Current`, or a
  container add or remove used to leave a bound control with a stale `CanExecute`
  until the next lifecycle transition (ADR-0242, #1755, `CVM-011`).

- `TokenPagedComposition` runs every notification step of a committed load or
  refresh, even when a subscriber fails. A failing `Reset` or `PropertyChanged`
  handler used to stop the later steps, so `Items`, `CurrentToken`, `HasMore` and
  the command re-signal could go unsent. The first failure still reaches the
  caller after the last step. The public API does not change (ADR-0239, #1883,
  `COL-073`).

- `WhenPropertyChanged`, `PropertyValueChangedMessagesFor` and `SubscribeValue`
  match a forwarding decorator by its canonical ownership identity, through
  nested decorators. A helper given a decorator used to match no message, and
  its subscription stayed empty. The signatures are unchanged (ADR-0233, #1911,
  `FWD-007`).

- `SearchableState` releases its source-change subscription when the
  constructor's post-subscribe reconcile throws. The caller still receives the
  original failure, and a later signal no longer runs the item supplier or the
  predicate of the unreachable helper (ADR-0232, #1881, `SRCH-010`).

- `ModalVM<T>` claims the first dismissal under a lock. Two threads that
  dismiss or dispose at once no longer leave `Result` different from the
  awaited `Completion`, and `IsDismissed` is read under the same lock
  (spec/19 §3, #1878).

- An add now ends its start attempt after it ends its membership
  transaction (ADR-0218, spec/06 §5.1, #1371). A container that a late add
  resumes publishes `Constructed` outside that add's transaction, so a
  `Constructed` subscriber can add a child.

- A container whose construct hook a foreign `dispose()` superseded no
  longer calls its children factory, and its `construct()` returns without an
  error (ADR-0218, spec/02 §2.4, #1369). An `add()` during disposal still
  fails.

- A walk or an auto-construct add no longer fails when another thread
  starts the same child between its status check and its start call
  (ADR-0218, spec/02 §6, spec/06 §5.1, #1370, #1375). The walk joins that
  transition, and the add leaves it to the walk. This covers construct and
  destruct.

- A failed add, insert, replacement or population that started a
  background child now returns that child to `Destructed` once its construct
  settles `Constructed` with no parent (ADR-0218, spec/06 §4.2, #1372,
  `COMP-054`, `GRP-017`). Before, the child reached `Constructed` with no
  parent.

- A throwing `ItemAdded`, `ItemRemoved`, `ItemReplaced` or `Reset`
  handler of `ObservableList<T>` no longer skips `CollectionChanged` or
  `PropertyChanged("Count")` (#1367, spec/21 §3.3). Every handler of each event
  runs, and the first failure is rethrown after the last step. This covers
  `Add`, `Insert`, `Remove`, `RemoveAt`, `Replace`, `Clear`, `ReplaceAll` and
  the batch exit. `ReadOnlyObservableList<T>` also runs each of its own
  handlers.

- A throwing `Keys1` or `Keys2` subscriber of `ObservableDictionary` no
  longer skips the other key view, the dictionary's events or its hub message
  (#1430). After a failed `Keys2` add, `Keys1` lists the new key. A throwing
  `PropertyChanged("Count")` or `PropertyChanged("Item[]")` handler of
  `ServicedObservableCollection<T>` or
  `KeyedServicedObservableCollection<TKey, TItem>` no longer skips
  `CollectionChanged` or the hub message: every handler runs, and the mutation
  rethrows the first failure after the hub send. Outside a mutation, such as a
  subclass that raises its own property through `OnPropertyChanged`, every
  handler runs and the first failure is rethrown at once.

- `ComponentVMBase.RaisePropertyChanged` is now a no-op after the VM is
  disposed, as in Python, TypeScript and Swift (ADR-0223, spec/05 §2.3,
  spec/09 §1, #1542). The `ForwardingComponentVM` and `ForwardingCompositeVM`
  helpers forward to it, so they raise nothing after the wrapped VM is
  disposed. The terminal `Status` and `IsConstructed` events still fire.

- A construct hook that raises after it started the container walk no
  longer lets the walk's commit step set `Status` to `Constructed` (ADR-0186,
  spec/06 §5.1, #1374). The commit step checks for an abandoned or stopped
  walk under the lock that writes the status.

- A null child from code that suppresses the nullable warning no longer
  causes a `NullReferenceException` in the composite selection calls (#1467).
  `CanSelectComponent(null)` returns false, `SelectComponent(null)` throws its
  predicate `InvalidOperationException`, and `DeselectComponent(null)` throws
  the "not the current selection" `InvalidOperationException` when a child is
  current and does nothing otherwise.

- `PagedComposition<T>` paging calls after `Dispose()` are inert
  (#1299, ADR-0214). `PageSize` and `CurrentPageIndex` writes and the four
  move calls change no state and raise no `PropertyChanged` event. Reads keep
  the last page size and page index.

- `AggregateChangeStream<T>` holds no gate while it calls the
  membership source's `SubscribeMembership` and `Snapshot()`, the item
  selector, a selected stream's `Subscribe` or a subscription's `Dispose()`
  (#1325, ADR-0214, `AGCH-012`). A source that raises its structural callback
  under its own lock no longer deadlocks the aggregate during construction, a
  structural reconciliation or `Dispose()`.

- A `CollectionChanged` handler of a `ServicedObservableCollection<T>`
  or `KeyedServicedObservableCollection<TKey, TItem>` can mutate the
  collection while other handlers are attached (#1343, ADR-0214). The
  collections keep their own handler list, so the `ObservableCollection<T>`
  reentrancy check no longer throws `InvalidOperationException`. This also
  applies while an `AggregateChangeStream` observes the collection. The nested
  mutation delivers its local event and hub message first.

- A population that fails before its commit now disposes the
  candidates it built (#1324). This covers a throwing `AggregateVM2` to
  `AggregateVM6` factory on `Construct()` or `Reconstruct()`, a refused
  aggregate preflight, and a throwing `CompositeVMOf` projector. The old slots
  and parent links stay. A candidate that has a parent, that another ownership
  transaction holds, or that owns the aggregate is not disposed. A
  `FilteredCompositeVM` or `ScoredFilteredCompositeVM` whose first recompute
  throws, or whose scorer is null, now detaches from its source before the
  exception propagates.

- `CompositeVM` and `GroupVM` `BatchUpdate` now change the batch depth
  and dirty flag under a lock (#1344). Batches opened and closed on several
  threads keep an exact depth, and a change made while another thread closes
  the outermost batch still raises its `Reset`. A batch that closes after the
  container's disposal is requested raises no local `Reset`, as it sends no hub
  message.

- `AttachMany` now indexes the materialized subtree of each attached
  item (#1320, ADR-0212, `HIER-042`..`HIER-044`). A later item in the same
  batch can name any node of that subtree as its parent; before, it became a
  `MissingParent` orphan. A descendant key that is already in the tree, or
  that an earlier item in the batch claimed, rejects the item as
  `DuplicateExistingKey` or `DuplicateBatchKey`, so a batch no longer adds a
  second node for a key. An item that is a node of an earlier item's subtree
  is rejected as `AlreadyAttached` in either batch order, never as a
  duplicate, so `Duplicates` never holds a live node. A parent key that names
  the item's own descendant is now a `Cycle` rejection instead of a parked
  orphan. Children that `AddChild` materializes from a lazy factory join the
  index in the next batch.

- A failing subscriber no longer stops the delivery to the other
  subscribers or detaches a subscription (ADR-0191, spec/03 §3.6, #1304,
  #1311). This covers the hub helpers, `DerivedProperty` value changes,
  `SearchableState`, command `CanExecuteChanged` handlers and triggers, and the
  local collection and container channels. A failure from a stream-fed delivery
  no longer reaches the upstream publisher; it follows the hub's
  subscriber-error route. Collection, container and raise-call failures are
  still rethrown, after every subscriber has run. A failing `SearchableState`
  predicate keeps the last snapshot (`HUB-007`, `DPROP-013`, `SRCH-009`,
  `CMD-021`, `COL-069`).

- `AggregateChangeStream` now delivers each envelope to its subscribers
  in subscription order, for item, structural, final `Batch` and completion
  delivery (ADR-0192, spec/21 §9.5, #1310, `AGCH-011`).

- `SearchableState` construction no longer starts a term debounce
  (ADR-0198, `SRCH-008`, #1307). Before, the seeded empty term emitted one
  filtered snapshot one debounce window after construction, with no term
  change or `Search()` call.

- A disposed `HierarchicalVM` node now refuses `AddChild`,
  `RemoveChild`, `ReparentChild`, `InvalidateChildren`, `InvalidateSubtree`
  and `AttachMany`, also where the call would do nothing (ADR-0190, spec/18
  §7.1, #1318). A transfer out of a disposed parent refuses too. A refused
  call changes nothing and publishes nothing. `AttachMany` rejects a candidate
  under a disposed parent, and `InvalidateSubtree` skips a disposed
  descendant. A refused call throws `ObjectDisposedException`.

- A `CompositeVM` or `GroupVM` now sends no `CollectionChangedMessage`
  once its disposal is requested, also when the disposal is deferred
  (ADR-0190, spec/01 §1.4, #1351). A local subscriber or `OnCurrentChanged`
  callback that disposes the container now suppresses the hub message of that
  change. In a transfer whose old container disposes itself, the hub receives
  only the new container's `Add`.

- A current `AsyncResourceVM` loader that ends with its own
  cancellation now restores the saved stable state, as `Cancel` does, instead
  of installing `Error` (ADR-0199, spec/23 §7, `ARES-012`, #1353). The
  cancellation can come from any source, such as a shared request that another
  owner cancels. A superseded loader's cancellation changes nothing. A
  `TimeoutException` inner exception stays a failure.

- A terminal cleanup that a wait cycle deferred to an admitted hook's
  thread no longer loses its failure (ADR-0200, spec/02 §2.4 and §7, #1297).
  When the hook succeeds, the hook's `Construct()`, `Destruct()` or
  `Reconstruct()` call now raises the cleanup's first failure, such as a
  failing child disposal. A hook failure stays first. The cycle-broken
  `Dispose()` call returns normally. The async methods and the background form
  report the failure as they report a hook failure.

- Disposing the current child of a composite now clears the
  composite's current child before `Dispose()` returns (ADR-0189, #1317). The
  composite publishes the change once and calls `OnCurrentChanged(null)` once.
  The disposed child reads `IsCurrent` false. A disposed child can no longer
  become current: the setter throws the non-member error.

- A composite, group or aggregate that holds a directly disposed child
  now destructs, constructs and reconstructs (ADR-0189, #1383). Container
  walks and the child-transition helper skip a disposed child. Before, every
  `Destruct()` failed and the container stayed `Constructed`.

- A non-null selection while a composite is `Destructing` now changes
  nothing and throws nothing (ADR-0188, #1425). `Destruct()` and
  `Reconstruct()` therefore return with no current child, also when an
  `OnCurrentChanged` callback or a child's destruct hook selects a child.

- `ObservableDictionary` Remove and Replace hub messages now carry the
  entry's position in enumeration order (#1316, ADR-0193, `COL-068`). Remove
  sets `Index` and `OldIndex` to the position before the removal, and
  `NewIndex` to -1. Replace sets all three to the entry's position when the
  message is sent, as Add does (#733). If a local handler removed the entry
  first, Replace sends -1. Before, both sent -1.

- A `FormVM` call nested in a preparation callback or an
  `ErrorsChanged` observer of `SetModel` or deny now returns before its
  notifications (ADR-0180, spec/20 §5.4, #1173). This covers `SetModel`, deny,
  `ApproveAsync` and `ApproveCommand.Execute()`. The outermost update sends
  them before it returns, with no lock held: error maps first, in commit
  order, then the other notifications. A nested approval calls its persister
  after that, so it no longer commits inside the callback. A nested call no
  longer waits for another thread's publication scope; it takes the
  refused-wait result. Queued notifications are dropped once the form is
  disposed.

- `FormVM` no longer holds a lock while its equality, validators,
  snapshotter or `resetOnApproved` run (ADR-0215, spec/20 §5.4, #1427). A
  callback that waited for another thread that called the same form
  deadlocked. Another thread's reads now return the committed state at once,
  and its calls no longer wait for the callback. An update that another
  thread's commit overtakes runs again as a new call. A `Dispose()` from
  another thread during a preparation returns at once, and the update commits
  nothing.

- `TokenPagedComposition`: a load that finds a terminal token when it
  starts now fetches nothing (#1161, ADR-0169). A refresh or another load could
  commit a terminal token after the load command was admitted. The load then
  refetched page 1 and appended it again, and `HasMore` stayed true. The load
  now changes nothing and does not supersede an in-flight refresh.

- The `CompositeVMBase` index setter keeps the replaced child owned
  until the commit (#1219). The commit now frees the child and clears
  `Current` in one locked section. Before, the setter freed the child first
  and cleared `Current` only at the commit. A construct hook of the
  replacement could adopt the freed child into another composite and select
  it there. The commit then reset the child's `IsCurrent` flag while the
  other composite kept it current. A hook that adopted the child and then
  failed left it in both composites. Now the adoption fails while the
  replacement is in progress. A failed replacement still restores the child
  and `Current` with no notification.

- `SelectComponent` now checks `Constructed` again at the commit,
  under the coordination lane and the membership gate, also at an
  `AsyncSelection(true)` delivery (spec/06 §3.1, #1220). Before, a destruct on
  another thread after `CanSelectComponent`, or before the delivery, let the
  call select a `Destructed` child. Now the call throws its predicate error,
  and the delivery does nothing.

- Lifecycle publication waits and hook-lease waits now join the one
  wait-for graph that hub, membership and ownership waits use (#1156,
  ADR-0172). A thread that drains a VM's publications or runs its hook can
  wait to send on a hub that another thread drains, while that thread
  disposes the VM. These two threads no longer deadlock. The wait that would
  close the cycle takes its escape instead: the hub send enqueues for the
  active drain, the publication stays queued for its drainer, or terminal
  cleanup is deferred to the hook's completion. The separate lifecycle graph
  is gone.

- A foreign `Dispose()` no longer returns before another thread's
  admitted hook or delivery of `Disposed` finishes because of a wait that had
  already ended (#1183). Each lifecycle wait edge is keyed by its delivery or
  hook lease, and the finishing thread removes the edges on it before it wakes
  the waiters. Before this fix, `OnDispose` could run on the hook's thread
  after `Dispose()` returned, and a failure it threw was lost, or `OnDispose`
  ran before subscribers received `Disposed`.

- An open borrowed `MessageHub` batch scope is now a wait-for owner
  (#1159, ADR-0172). A `Send`, `Batch`, `Dispose()` or drain that waits for a
  borrowed scope records an edge to the borrower, so a borrower that waits for
  the waiting thread no longer deadlocks both threads. A drainer whose queue
  is empty releases the drain instead of waiting, and the borrowed scope's
  exit drains what its body sent. A drainer with queued messages whose wait
  would close a cycle also releases the drain. Its outermost `Send` then
  returns before those messages are delivered, and the exit of the last
  borrowed scope delivers them on the borrower's thread (spec/03 §4.2). A
  borrower that leaves while other borrowers remain wakes the waiters. A
  `Send` from inside a hub callback to a hub with an open borrowed scope now
  waits for that scope like any other `Send`, so it delivers before it returns
  (HUB-013). It enqueues without waiting only when its wait would close a
  cycle. After a borrower's `Dispose()`, the last of the batch owner and the
  borrowers to release the hub completes `Messages`. The batch owner's exit no
  longer completes it inside an open borrowed scope, and a borrower's exit no
  longer completes it while the batch is still open (spec/03 §4.2 rule 3).

- The thread that owns a `MessageHub` batch now waits for another
  thread's open borrowed scope before its nested `Batch` body runs (#1223,
  ADR-0172). The wait records an edge to the borrower, as the owner's `Send`
  and `Dispose()` already did. Before this fix, the nested body ran inside the
  other thread's borrowed scope. When the wait would close a cycle, the
  nested `Batch` enters a borrowed scope (spec/03 §4.1 and §4.2 rule 3).
  Python and Swift already behaved this way.

- A `Construct()`, `Destruct()` or `Reconstruct()` call, or its async
  form, that starts during a VM's inline dispose cascade now throws
  `StatusTransitionException(Disposed, operation)` (#1174, ADR-0175, spec/02
  §7.2, LIFE-021). The inline cascade is the part of the first `Dispose()`
  that disposes the children of a `CompositeVM`, `GroupVM` or
  `AggregateVM1`–`AggregateVM6`, or the members that a leaf registered with
  `OwnMember`, while no hook of the VM runs on another thread. The check runs
  before the idempotent no-op, so `Construct()` from `Constructed` also
  throws. The call publishes no status and runs no hook. Before, a composite
  or group published `Constructing` or `Destructing`, ran no hook and
  returned, and an aggregate ran its hook. `CanConstruct()`, `CanDestruct()`
  and `CanReconstruct()` still read `Status`.

- Once the inline dispose cascade has started, a VM commits no status
  other than `Disposed` (#1167, ADR-0175, LIFE-021). A transition whose hook
  returned before a `Dispose()` on another thread started the cascade no
  longer publishes `Constructed` or `Destructed` over its disposed children or
  members. The same applies to its rollback after a failure, to the restore
  after a failed publication, to the `Constructed` or `Destructed` commit that
  a background transition queued on the foreground, and to the construct
  phase of `Reconstruct()`. Such a call returns as a call that disposal
  superseded: it raises no error of its own, and a hook failure still
  propagates.

- `AggregateVM1`–`AggregateVM6` dispose their slots at the same hook
  boundary as `CompositeVM` and `GroupVM` (#1166, LIFE-015). A `Dispose()` on
  another thread while the aggregate's construct or destruct hook runs now
  publishes `Disposed` first and disposes no slot until the hook returns.
  Before, it disposed the slots during the hook, so `Destruct()` threw
  `InvalidOperationException` and the aggregate published `Constructed` before
  `Disposed`, or it waited for the construct hook and the aggregate published
  `Constructed` first. A `Construct()` racing `Dispose()`, and two aggregates
  whose slot factories dispose each other, no longer deadlock. The slot
  snapshot is taken when the cascade starts, and a further `Dispose()` call
  during the cascade does nothing. A slot replacement checks for disposal and
  assigns its slots in one step under the lifecycle lock, so a concurrent
  `Dispose()` never leaves a slot committed to a disposed aggregate (spec/08
  §4, AGG-007).

- `ServicedObservableCollection<T>`,
  `KeyedServicedObservableCollection<TKey, TItem>` and `ObservableDictionary`
  now send the hub `CollectionChangedMessage` when a local handler throws
  (#1051, ADR-0171, COL-066). The change stays committed, and the first
  failure is rethrown after the hub send. In `ObservableDictionary`, a
  throwing granular-event handler no longer skips `CollectionChanged`.

- `CompositeVMBase` selection opens no membership transaction
  (ADR-0173, spec/06 §4.3). The `Current` setter, `SelectComponent`,
  `DeselectComponent`, the child `Select` and `Deselect` paths and the
  `AsyncSelection(true)` setter commit under the coordination lane and the
  membership gate only. Before, they raised `InvalidOperationException` while
  another thread held a transaction, so a late child whose construct hook
  selected during another thread's `Add` rolled its composite back (#1145). A
  child that `Add`, `Insert`, index replacement or `AttachPopulation` attached
  but has not admitted is not a member for selection: the setter throws the
  non-member `InvalidOperationException`, `CanSelectComponent` returns false
  and the construct walk ignores it. Before, a failed add or population left
  `Current` on a child that was no longer a member (#1146, #1148). On the
  thread that owns such an uncommitted transaction, every selection call
  throws the "membership transaction in progress" `InvalidOperationException`,
  also a null clear; from the commit on, including the add's
  `CollectionChanged` publication, it commits. While disposal is requested or
  deferred, a non-null selection throws `ObjectDisposedException`, also for
  the child that is already current, and a null clear now succeeds.
  Re-assigning the current child stays a no-op after `Dispose()`.
  `CanSelectComponent` returns true only if `SelectComponent` would succeed
  now. `Destruct()` and the destruct phase of `Reconstruct()` clear `Current`
  without a transaction and are never refused. Before, the clear threw while
  another thread held a transaction or while disposal was deferred, and the
  destruct rolled back (#1144). When `Add`, `Insert`, index replacement or
  `AttachPopulation` moves a child from another parent, the destination now
  admits it after the old parent's detach commit. Before, another thread could
  select the child in the destination before that commit, and the commit then
  reset its `IsCurrent` flag while it stayed `Current` (`COMP-006`).

- `CompositeVM.Remove` of an item that is not a child now ends its
  membership transaction after it releases the shared coordination lane
  (#1147). Before, a deferred `Dispose()` that waited for that transaction ran
  its whole cascade under the lane. A `Current` change on any other composite
  then waited for the cascade, and a child hook that made one deadlocked it.

- A `GroupVMBase` whose owner thread called `Dispose()` inside its own
  membership transaction now keeps that deferred disposal pending until the
  handoff `Dispose()` admits it (#1153, spec/06 §4.2). Before, the transaction
  end cleared the deferral before it called `Dispose()`. In that gap another
  thread's `Add`, `Insert`, index replacement, `Remove`, `RemoveAt`, `Move` or
  `Clear` was admitted, the disposal cascade then disposed an added child, and
  the handoff `Dispose()` waited for that thread's transaction. A handler on
  that thread that waited for the owner deadlocked both threads. Those calls
  now throw `ObjectDisposedException` and change nothing. `CompositeVMBase`
  already kept its deferral (#1064).

- `ObservableDictionary`: `Remove` and `Clear` now update `Keys2`
  before `Keys1`, as `Add` does (#1075). A `Keys1` subscriber now sees the
  updated `Keys2`. Before, an entry that a `Keys1` subscriber added during
  `Clear` was missing from `Keys2`. `Clear` now empties the per-axis counts
  before a key view notifies. Before, a `Remove` of an entry that a subscriber
  added during `Clear` left its keys listed. If a `Keys2` subscriber changes
  the entries, `Keys1` then lists only the keys that the entries use. `Keys1`
  is also updated when a `Keys2` subscriber throws.

- `MessageHub` waits and container membership waits now share one
  wait-for graph (#1055). A hub drainer can add to or dispose a container
  from a subscriber. The container's transaction owner can send on that hub
  at the same time. These two threads no longer deadlock. The wait that would
  close the cycle takes its escape instead. The active drain delivers the
  send, or an `Add` throws `InvalidOperationException`. A `Dispose()` defers
  to the transaction owner, and the owner's pending `Add` then throws
  `ObjectDisposedException`. A `Send`, `Batch` or `Dispose()` inside a
  borrowed batch body on the same hub no longer waits for that hub's drainer.
  It enqueues, nests or records the intent, as spec/03 states.

- A wait for a child that another thread is transferring now joins the
  membership wait-for graph (#1047). A wait that would close a wait-for cycle
  throws `InvalidOperationException` instead of deadlocking. The cycle can run
  through group or composite transactions, through other children's
  transfers, or both. A transfer that holds a child and waits for a group's
  transaction no longer deadlocks when that transaction's owner adds the same
  child elsewhere. The child keeps one parent.

- The construct walk of `CompositeVM` and `CompositeVMOfM<M, VM>`
  assigns the `Current(selector)` result without a membership transaction
  (spec/06 §3.2, ADR-0165, #1064). Before, the assignment threw while another
  thread held the composite's membership transaction. That happens, for
  example, inside an `Add` `CollectionChanged` handler, and the composite then
  rolled back to `Destructed`. The selected child is now current before
  `Constructed`, even when that other thread waits for the walk. The
  assignment is a silent no-op while the composite is disposing. It is also a
  no-op for a child that another `Add`, `Insert` or replacement has attached
  but not yet admitted. A `Dispose()` from any current-change callback returns
  at once. The disposal starts after that publication and any open membership
  transaction end. An `Add`, `Insert` or replacement on another thread that
  has not admitted its child when `Dispose()` is called fails with
  `ObjectDisposedException` and rolls back. Before, the disposal waited for
  it. A transfer that detached the current child no longer clears a selection
  made after the detach.

- `CompositeVM` and `GroupVM` `Add`, `Insert` and the indexer setter
  throw `ArgumentNullException` for a null child and leave the children
  unchanged. Before, they threw `NullReferenceException` after they opened
  the membership transaction and never closed it. Every later membership
  change then failed or blocked, and a `Dispose()` from another thread did
  not return (#1048).

- `ObservableDictionary`: an entry added from a `Keys1` subscriber no
  longer puts `Keys2` out of first-appearance order. `Keys2` now updates
  first, so a `Keys1` subscriber already sees the new Key2. When a `Keys2`
  subscriber changes the entries, the new Key1 goes to its first-appearance
  position in `Keys1` (#772).

- `ExpandableState.Dispose()` and `DiscriminatorVM<TKey>.Dispose()` now
  dispose their subject when a completion observer throws, then rethrow that
  exception. Before, a later subscriber received completion instead of
  `ObjectDisposedException` (#768).

- The `eagerChildren` documentation on the `HierarchicalVM`
  constructor and `HierarchicalVMBuilder.EagerChildren` no longer claims the
  entire subtree. The option applies to this node's children only. It continues
  deeper only through children that are eager themselves (#759, ADR-0156).

- The `PagedComposition` constructor documentation states that the
  source must support repeated enumeration. Each read enumerates the source
  again, so materialize a one-shot source first, for example with `ToList()`
  (#758, ADR-0155).

- A `CompositeVM`, `GroupVM` or `AggregateVM1`–`AggregateVM6`
  disposed while its child walk waits for a background child no longer
  publishes a rollback status before `Disposed` (#755). Before, with an
  immediate foreground, the failed walk could publish `Destructed` (or
  `Constructed` on the destruct path) from a pool thread before the
  container's own `Disposed`; a 3,000-run construct-then-dispose stress saw
  it 1 to 5 times per container kind. Disposal now abandons the pending walk
  under the lifecycle gate before it disposes any child, as TypeScript does:
  the walk drives no further child, and its deferred completion publishes no
  status once disposal has started. The abandoned walk also no longer faults
  the awaited `ConstructAsync()`, `DestructAsync()` or `ReconstructAsync()`
  task with "Child did not reach Constructed"; Dispose completes it on
  `Disposed`, as Python does.

- `Destruct()` and `DestructAsync()` on a `CompositeVM`, `GroupVM` or
  `AggregateVM` no longer throw `StatusTransitionException` when a child is
  already `Destructing` (#754, spec/02 §6). Before, the container rolled back
  to `Constructed` while the child still finished `Destructed`. The child walk
  now joins that child's in-flight destruct through its lifecycle waiter and
  never starts a second one, so the child's `OnDestruct` runs once. The
  container reaches `Destructed` only after the child does. A joined destruct
  that fails rolls the container back to `Constructed` and faults its
  `DestructAsync()` with the child's error, as a destruct that the walk starts
  does. A child still `Constructing` is not joined; the walk rejects it as
  before, matching Python, TypeScript and Swift. A forwarding decorator
  joins its wrapped VM's in-flight destruct; any other destruct still goes
  through the decorator's own `DestructAsync()`, so an override still runs.

- With `AutoConstructOnAdd(true)`, a `CompositeVM` or `GroupVM` no
  longer publishes `Constructed` while a child that an add started during
  `Constructing` still constructs (#744, spec/02 §6, spec/06 §5.1). Before, an
  add that read `Constructing` after the construct walk's last scan started
  its child, and nothing waited for it. The walk's start records now stay open
  until its commit step. That step runs under the membership gate: it joins
  any child added since the last scan, then commits the `Constructed` state in
  the same gated section. An add therefore either reads `Constructing` and is
  joined, or reads `Constructed` and follows the add-after-`Constructed` rule.
  The `Current` selector still runs once. Between the commit step and the
  published `Constructed` message, `Status` already reads `Constructed` while
  the transition is still in flight: `CanConstruct()`, `CanDestruct()` and
  `CanReconstruct()` return false, `Construct()` throws
  `StatusTransitionException` as during `Constructing`, and joins and
  `ConstructAsync()` wait until the publication starts. Components other than
  containers are unchanged.

- With `AutoConstructOnAdd(true)`, a `CompositeVM` or `GroupVM`
  construct walk no longer rolls the container back when it pulls a child
  that a cross-thread add attached but has not started yet (#743, spec/06
  §5.1). An add that will start its child while the container is
  `Constructing` now registers a start record as it attaches the child, and
  marks it done right after its construct attempt, before it publishes
  `CollectionChanged`. The walk never starts a late child: it waits for that
  attempt, then joins the child, so the container reaches `Constructed` only
  after it. If the add's construct fails, the add fails and is undone, and
  the container rolls back. The walk skips a late child that no add started.
  Records belong to the walk that was current when the add attached the
  child, so a stale walk never takes or clears another walk's records, and a
  walk's records are dropped when it ends.

- A `CompositeVM` or `GroupVM` `Dispose()` from another thread no
  longer cleans its children while the container's admitted `OnConstruct` or
  `OnDestruct` hook still runs (#742, LIFE-015). The child cascade now runs at
  the same hook-lease boundary as the base `Dispose()`: the container publishes
  `Disposed`, waits for the hook to release its lease (or, on a wait-for
  cycle, defers the whole disposal to that release), and then disposes its
  children depth-first before its own cleanup. In that case the children's
  `Disposed` messages now follow the container's. With no foreign hook running,
  hook admission closes and the children are still disposed before the
  container publishes `Disposed`.
  A same-thread `Dispose()` from inside the hook still runs immediately.

- A container's deferred child walk stops once its owner is
  `Disposed`. A `CompositeVM` or `GroupVM` disposed while the walk waits to
  resume on the foreground no longer runs the user `onDestruct` callback or
  the composite `Current` selector with `Status` already `Disposed`, and an
  aggregate or hierarchical owner drives no further children (#735,
  LIFE-015).

- A cross-thread `CompositeVM` or `GroupVM` `Dispose()` no longer
  deadlocks when the transaction owner it waits for already waits for the
  disposing thread (#717, ADR-0153). The disposal registers its wait in the
  membership wait-for graph; on a cycle it records its intent, and the owner
  disposes the container when its transaction ends. A composite now records
  its transaction owner in that graph.

- When an `ApproveCommand.CanExecuteChanged` observer throws during
  approval admission, `FormVM` now raises `CanExecuteChanged` again after it
  releases the in-flight mark, so observers that saw the admission's `false`
  learn the form is approvable again. The observer's exception still reaches
  the caller, and a failure in the release notification does not replace it
  (#732).

- `AsyncResourceVM` no longer calls its loader when an observer of the
  `Loading` publication calls `Cancel()`. The operation's token was cancelled
  but the operation stayed current until its cancellation handler ran, so the
  loader received an already-cancelled token. The start now restores the
  stable baseline (for example `Idle`, a retained `Ready`, or `Error`) instead, as in
  Python, TypeScript, Swift and Rust (#729).

- A throwing local `CollectionChanged` handler on `CompositeVM` or
  `GroupVM`, including a `FilteredCompositeVM` predicate that runs inside it,
  no longer suppresses the hub `CollectionChangedMessage` for the committed
  change. The container sends the hub message, then rethrows the first
  failure, the handler's exception, as Python does (spec/01 §1.4). A container
  already disposed by the handler still publishes no hub message (#723).

- `PropertyValueChangedMessagesFor(source, x => x.Prop)` now emits for
  real viewmodel property changes. It matched only
  `IPropertyChangedMessage<TSource>` for the inferred concrete type, while VMs
  publish `PropertyChangedMessage<IComponentVM>`, so it never fired; it now
  matches by reference-equal sender (spec/03 §7.1), as TypeScript, Python, and
  Swift do.

- A raw `MessageHub.Messages` subscriber whose handler throws keeps its
  subscription. Rx's auto-detach safeguard used to dispose it on the first
  throw; the hub now attaches observers through an isolating observer that
  swallows the exception (spec/03 §3.4, HUB-007) and keeps delivering. A
  handler behind an Rx operator chain (`Where`, `OfType`) is still detached by
  Rx on its first throw. A late subscriber after `Dispose` still receives
  `ObjectDisposedException` through `OnError`.

- Two threads that move children between two `GroupVM` instances in
  opposite directions, through `Add`, `Insert` or the indexer (for example
  `g1.Add(b)` and `g2.Add(a)`), no longer block forever. A group still waits
  for another thread's membership transaction, but it refuses the one wait
  that would close a wait-for cycle: that call throws
  `InvalidOperationException` before it changes either group, and the other
  call completes. A failed indexer set now also ends its membership
  transaction, so it no longer blocks later callers on other threads (#718).

- An abandoned child walk (its hook threw after deferring) constructs
  no further children, as in Python and TypeScript.

- A construct walk over factory-started children checks each child
  against the joined set by reference in constant time. It was a linear scan
  per child, so quadratic in the child count.

- A lifecycle hook that defers completion and then throws abandons that
  deferral. The next transition starts clean instead of adopting the stale
  task or throwing "A lifecycle hook already deferred completion." forever, the
  abandoned child transition never runs its continuation, and its fault is
  observed (ADR-0109).

- A container whose child transition finishes asynchronously runs the
  rest of its child walk, as well as its continuation, on the foreground
  dispatcher. Later siblings' `CollectionChanged`, `IsCurrent`,
  `OnCurrentChanged`, `onConstruct`, and `onDestruct`, the initial `Current`
  selection, and the user `onDestruct` callback no longer run on a pool thread
  (spec/11 §3). A walk whose children all settle synchronously still completes
  on the calling thread before `Construct()` or `Destruct()` returns.

- `ForwardingCompositeVM` shares parent membership with the composite it
  wraps, as `ForwardingComponentVM` does. As a child it reports `IsCurrent`,
  moves between parents, and never belongs to two parents at once
  (spec/09 §1-2, FWD-002, FWD-004).

- `CompositeVM` and `GroupVM` with auto-construct-on-add construct a
  child added while the container is still `Constructing` (waiting on a
  background child) and wait for it before reaching `Constructed` (spec/02 §6,
  spec/06 §5.1). The child walk joins such a child like a population child, so
  one that fails while the walk waits on it rolls the container back and its
  hook runs once. Before, the add skipped auto-construction until the
  container was `Constructed` and the walk used a snapshot taken before the
  add, so the container reached `Constructed` with the added child still
  `Destructed`.

- A custom `IComponentVM` child that a children factory leaves
  `Constructing` is driven through its own `ConstructAsync()`. Before, the
  container's construct failed with "did not reach Constructed".

- A lifecycle hook that defers and then throws marks its child walk
  abandoned before it releases the hook, so a child settling on another
  thread no longer starts the next child.

- `CompositeVM` and `GroupVM` join the background children that
  factory population starts and never construct them again. A later child that
  fails while the container waits on an earlier one rolls the container back,
  and its construct hook runs once (spec/02 §6, LIFE-014). Before, the child
  walk restarted the failed child and ran its hook a second time.

- `FormVM.SetModel(null)` throws `ArgumentNullException` to the caller
  during an approval's settlement, instead of being queued and surfacing later
  from `ApproveAsync` (spec/20, failure-atomic).

- `FilteredCompositeVM.SetPredicate` and recomputation compute the
  projection before changing it, so a throwing predicate leaves the previous
  predicate, `Visible`, and `Current` in place, as in Python and TypeScript.

- `CompositeCommand` copies the inner command list and rejects null
  entries before subscribing, so a later change to the caller's list cannot
  desynchronize execution and unsubscription (spec/04 §8.4).

- `AsyncResourceVM` treats a loader that returns a null task as a failed
  load: the state becomes `Error` and the load completes, instead of staying
  in `Loading` and throwing `ArgumentNullException` (spec/23 §7, ARES-003).

- `TokenPagedComposition` stops auto-constructing page items once a
  hook disposes it or starts a newer operation (spec/21 §6).

- `ConfirmationDecoratorCommand.CanExecute` re-checks disposal after the inner
  predicate, which may dispose the wrapper, as the other wrappers do
  (spec/04 §8.4).

- `AsyncResourceVM` never calls the loader for a load requested while
  the VM publishes its Disposed status, or after an observer of the Loading
  publication disposes it (spec/23 §4, ARES-011).

- A disposed view model's `Select` and `Deselect` are silent no-ops and
  `CanDeselect` returns false, so a disposed child no longer changes its live
  parent's selection (spec/02 §3).

- A disposed `DerivedProperty` rejects writes: `CanSet` returns false and
  `SetValue` throws instead of running the write-back action (spec/15 §4).

- A disposed `FilteredCompositeVM` or `ScoredFilteredCompositeVM`
  ignores `SetPredicate`, `SetCurrent`, and the visible navigation methods,
  so it stays frozen as the disposal contract states (DISP-006).

- The `SelectNextCommand` and `SelectPreviousCommand` doc comments now
  say that the base commands are never executable (spec/05 §5).

- `ObservableDictionary` captures the add index before it updates
  `Keys1` and `Keys2` and raises the local events, so a key-view or local
  handler that adds another entry no longer shifts the first entry's reported
  hub index. If such a handler removes an entry or clears the dictionary, the
  hub message reports the key pair's current index, or -1 when the key pair is
  gone (#733).

- `CompositeVM` `Remove`, `RemoveAt`, `Clear`, and the indexer setter
  raise `CollectionChanged` even when `OnCurrentChanged` throws, then rethrow.

- `NullDialogService.Present` and the `Present` extension return the
  result of a modal that was already dismissed, because the first result wins.
  Before, they returned the cancellation result (spec/19 §3, DIA-012).

- When a `FormVM` approval fails, a `CanExecuteChanged` handler that
  throws during settlement no longer replaces the persister failure (§5.3
  step 4, FORM-033).

- `AsyncRelayCommand.Cancel()` and `Dispose()` tag the cancellation
  origin under the gate that swaps executions. A cancel that raced completion
  could tag the next execution and hide its external-token cancellation.

- A cancelled persister on the `ApproveCommand` path is now reported on
  `ApproveErrors` as a `TaskCanceledException`. Before, the cancellation reached
  no channel (spec/20 §5.3).

- When `FormVM` is disposed during `SetModel` or a deny and the
  mutation then throws, a failing deferred teardown no longer replaces the
  mutation's exception. Every teardown step still runs, and a teardown failure
  still surfaces when the mutation succeeds (#448).

- `DerivedProperty` and `SearchableState` now run every teardown step
  when a completion observer throws, then rethrow the first failure. Before,
  the remaining subjects were never completed or disposed (#538).

- `FormVM` queues a `SetModel` or deny that the approving thread makes
  during approval publication, and replays it after the `OnApproved` delivery
  (#1168, #1050, ADR-0174, FORM-039, FORM-040). The queue now opens with the
  post-persist commit, so it also covers calls from `resetOnApproved`, the
  snapshotter and the validators. Before, such a call committed and published
  at once, and the reset then overwrote it. A deny from a settlement observer
  is now queued like `SetModel`, so `OnApproved` observers no longer see a
  reverted model. A queued call now runs its full preparation (the equality
  checks and the validators, and the snapshotter for deny) at call time, so a
  failing callback throws to the caller and nothing is queued. Equality never
  skips the enqueue. Each queued call replays as a new call. A replay failure
  no longer stops the later replays or fails the settled approval in place.
  After the last replay, the first replay failure reaches the `ApproveAsync`
  awaiter, or `ApproveErrors` once on the command path. A failure that the
  approval already carries wins, such as a failed reset or a failing
  `OnApproved` subscriber. Calls queued by a failed reset replay after its
  settlement's `CanExecuteChanged` and before the reset failure is routed.
  Each queued update adds one validator call at call time.

- `FormVM` publication waits now join the wait-for graph (#1170,
  ADR-0176, spec/20 §5.5). A form notification sink can send on a hub that
  another thread drains while that thread calls the form. The two threads no
  longer deadlock. Another thread's `SetModel`, deny, approve admission,
  settlement and `Dispose()` record an edge to the publishing thread. When
  that edge would close a cycle, the call does not wait. A `SetModel` or deny
  runs its preparation, joins the publisher's queue and returns before it
  takes effect. A call in its own thread's pre-publication window joins that
  thread's queue instead, as in the other flavors. The publisher replays its
  queue after its outermost scope ends. An approve call is admitted, and a
  settlement commits and opens its own scope.
  A `Dispose()` marks the form disposed and returns, and the publisher tears
  it down after its outermost scope ends.

- `RelayCommand<T>` passes `null` to its delegates when `T` is a `Nullable<V>` type (ADR-0312, #1841).

- `FilteredCompositeVM` raises its `Reset` and then `Changed` to every handler when one throws, and rethrows the first failure after both steps; `SetCurrent` raises `Changed` the same way. Before, one throwing `CollectionChanged` handler skipped the later handlers and `Changed`, also when a source mutation caused the recompute (spec/06 §9, #2784).

- `MessageHub` completes every subscriber when one completion handler throws. `Dispose()` no
  longer stops at the first failure or lets it escape, and the failure is discarded (spec/03
  §3.6, #2736).

- A keyed `MessagesFrom` subscriber receives each message once while the hub's router re-attaches. The hub disposes the old router under its route lock, so a new router can no longer attach while the old one is still subscribed (spec 03 §3.7 rule 1, #2785).

- A modeled leaf publishes `ModeledHint` once when a nested assignment keeps the committed hint. The setter compares with the last hint published, not with the outer call's committed hint (ADR-0396, #2737).

- `AttachMany` rejects a resent parked item once when its key or parent-key selector fails, in the classify phase and in the index phase. Before, the parked copy and the incoming copy each got a `SelectorFailed` rejection (`HIER-029`, ADR-0281, #2739).

- `AsyncResourceVM<T>.Reset()` publishes nothing further when its cleanup callback starts an operation or disposes the resource. Before, a load started from the callback was followed by a second `State` change, which read `Loading`, and three more `CanExecuteChanged` raises (spec/23 §4, ADR-0410, `ARES-021`, #2747).

- `AttachMany` rejects a repeated incoming instance once when a key selector fails while the existing tree is indexed. Before, each copy of the instance got a `SelectorFailed` rejection; the classify phase already rejected it once (`HIER-029`, ADR-0281 rule 2, #2983).

## [VMx.Notifications 1.2.0] — unreleased source version

First NuGet release of `VMx.Notifications`. No earlier version of this package
was published. Its earlier changes are recorded inside the `VMx` sections of
`langs/csharp/CHANGELOG.md`, from 2.0.0 on.

- Added: `NotificationVM.WithoutExpiry(notification, hub, scheduler)`, a factory for a notification that never auto-dismisses and keeps full opacity (spec/16 §6, #1640).
- Added: `NOTIF-025` conformance test: a `NotificationVM` decay tick raises `RemainingTime`, then `Opacity`, and no tick interval raises no tick change (ADR-0316, #1859).
- Changed: `PackageProjectUrl` names the documentation site,
  `https://thekaveh.github.io/VMx/`, instead of the repository, and the
  package README links its guide pages on the site (#1870).
- Changed: the `net8.0` build declares `IsAotCompatible` (#1713).

### Fixed

- Disposing one `NotificationHub.Pending` subscription no longer detaches the other subscriptions of the same observer. A failed replay removes only its own subscription.

- A cross-thread notification-hub `Post`, `Resolve` or `Dispose` wait joins the wait-for graph. A cyclic wait is refused and returns at once; its snapshot is delivered later, in order (ADR-0280, `NOTIF-024`, #1877).

- A failing `Pending` subscriber no longer drops the snapshots queued behind it. Each snapshot reaches every subscriber, and a caller raises only its own failure (ADR-0274, `NOTIF-022`).

- `NotificationHub.Pending` keeps a subscriber that throws attached, so it receives every later snapshot. `Pending` subscribes observers directly instead of through `Observable.Create`, whose auto-detach observer disposed a subscriber the first time it threw. A subscriber whose first snapshot throws is still refused and left out of the list (ADR-0274, #2782).

- A new `NotificationHub.Pending` subscriber receives its replay before any snapshot that another thread delivers, as with the `BehaviorSubject` of 3.29. A delivery gate serializes the replay with deliveries; a replay handler that blocks until another thread's drainer runs can deadlock, as in 3.29 (#1876, #2776).

- Fixed: every command of a disposing `NotificationVM` or `ConfirmationVM` now
  reports `CanExecute` false from the start of `Dispose()` (ADR-0196, spec/16
  §6.2, #1458, `NOTIF-018`). Before, a command that was not yet disposed
  reported true inside a disposal `CanExecuteChanged` notification, while its
  `Execute` did nothing.

- Fixed: `NotificationVM` and `ConfirmationVM` keep `RemainingTime` and
  `Opacity` from their first resolution or disposal (ADR-0197, `NOTIF-019`,
  #1306). Before, both values kept decaying with the scheduler clock after
  resolution or `Dispose()`, and no change notification reported the new
  values.
  After auto-dismiss both values are 0, even when the expiry timer fires while
  the clock still reads a little before expiry.

- Fixed: a `Pending` subscription made after `NotificationHub` disposal
  receives completion only, with no snapshot and no error (ADR-0197,
  `NOTIF-020`, #1476). Before, it received `ObjectDisposedException`, and a
  `NotificationVM` built over a disposed hub threw.

- Fixed: when a `Pending` subscriber disposes the hub and then throws, the
  queued completion still runs, so `Pending` completes and its subject is
  disposed before any waiting thread wakes. Before, the abandoned queue
  dropped it for good.

- Fixed: `NotificationHub.Resolve` and `Dispose` complete their waiters even
  when a `Pending` subscriber throws. The waiters had already left the hub, so
  their `Post` tasks stayed pending forever.

- Fixed: `NotificationVM` disposes every subscription and its dismiss command
  when one disposal throws, and `ConfirmationVM` disposes its approve and reject
  commands even when the base teardown throws. The first failure is rethrown
  after every step (#538).

- Fixed: a `Pending` subscriber or `PropertyChanged` handler that fails during
  `NotificationVM` auto-dismiss or a decay tick no longer escapes to the scheduler.
  On `DefaultScheduler.Instance` the failure ended the process, and under a test
  scheduler it skipped the `IsResolved` change. Auto-dismiss now raises `IsResolved`
  even when the hub resolve throws, and a decay tick reschedules after a handler
  failure. An override of `OnExpire` is not contained, so its failure still reaches
  the scheduler (spec/16 §6, ADR-0257, #1875, `NOTIF-021`).

- The NuGet package ships its own README describing the notification hub and
  its dependency on `VMx` (#351).

- Changed: the independently versioned notification package is prepared for
  its first public NuGet artifact, including symbols. It depends on `VMx`
  `[3.30.0, 4.0.0)`, from the version of the `VMx` package built from the same
  source up to, but not including, the next VMx major. The package calls `VMx`
  internals, so each VMx major needs a `VMx.Notifications` release built against
  it (ADR-0411, #2779). The public API does not change.

- The `netstandard2.0` dependency floors move to the 10.0.14 servicing releases
  of `System.Text.Json`, `System.Collections.Immutable`, and
  `Microsoft.Bcl.AsyncInterfaces` (#519, #646).

- Changed: the declared `MinSpecVersion` is 3.30.0, not 2.6.0. The package
  implements `NOTIF-018` to `NOTIF-020`, which spec 3.30.0 added (#1812). The
  value is assembly metadata, and the public API does not change.

- Fixed: `NotificationVM.Opacity` stays within [0.0, 1.0], and `RemainingTime`
  stays within \[0, `Lifespan`\] (ADR-0262, spec/16 §6, #1860). Before, a
  scheduler clock that read before the start instant gave a `RemainingTime`
  above `Lifespan` and an `Opacity` above 1.0. A clock before the start
  instant now counts as the start instant.

## [VMx.Extensions.DependencyInjection 2.1.1] — unreleased source version

First NuGet release of `VMx.Extensions.DependencyInjection`. No earlier version
of this package was published. Its earlier changes are recorded inside the `VMx`
sections of `langs/csharp/CHANGELOG.md`, from 1.0.0 on.

- Changed: `PackageProjectUrl` names the documentation site,
  `https://thekaveh.github.io/VMx/`, instead of the repository, and the
  package README links its guide pages on the site (#1870).
- Changed: the `net8.0` build declares `IsAotCompatible` (#1713).
- Changed: packaging-only patch for the first public NuGet artifact. The
  package keeps its 2.1.x API and min-spec declaration and depends on
  `VMx >= 3.30.0`, the version of the `VMx` package built from the same
  source. Version 2.1.0 is not reused because `csharp-v2.1.0` is an existing
  immutable historical core tag.
- `Microsoft.Extensions.DependencyInjection.Abstractions` moves to 10.0.14
  (#519, #645).
- The `netstandard2.0` dependency floors move to the 10.0.14 servicing releases
  of `System.Text.Json`, `System.Collections.Immutable`, and
  `Microsoft.Bcl.AsyncInterfaces` (#519, #646).
- The NuGet package ships its own README describing `AddVMx()` registration
  and its dependency on `VMx` (#351).

## [3.29.0] — unreleased source version

### Changed

- An awaited `ExecuteAsync()` on `ConfirmationDecoratorCommand` now completes
  when an asynchronous inner command (an `IAsyncCommand`, or a nested
  confirmation wrapper) finishes, not when it starts. After a true confirmation
  the decorator invokes the inner exactly once through its awaitable entry
  point, and an inner failure reaches the awaiter instead of the inner's
  `Errors`. The fire-and-forget `Execute()` still starts an asynchronous inner
  through the inner's own `Execute()`, so its failures stay on the inner's
  `Errors`; the decorator's `Errors` carries only confirmation failures and
  synchronous-inner failures. The decorator adds no admission, cancellation, or
  ownership of the inner (`CMDD-014..017`, ADR-0145, spec 3.29.0) (#355).

## [3.28.0] — unreleased source version

### Changed

- `FormVM` model updates are failure-atomic. `SetModel` and deny run the
  equality comparison, the validators, and (for deny) the snapshotter on the
  candidate before changing anything; if one throws, the exception reaches the
  caller and the model, snapshot, errors, dirty and valid state, and command
  state are unchanged, with no notification. A failure is never turned into a
  validation error. A validator that reads the form's model sees the previous
  model; it receives the candidate as its argument. If a validator disposes the
  form or makes another edit, the interrupted update commits nothing and the
  newest edit stands, while edits from other threads still wait for an update in
  progress (`FORM-035..038`, ADR-0144, spec 3.28.0) (#337).

## [3.27.0] — unreleased source version

### Changed

- `FormVM` admits one approval at a time. While an approval is in flight,
  `ApproveCommand.CanExecute()` is false and any other `ApproveAsync()` or
  `ApproveCommand.Execute()` call does nothing: it returns a completed task
  without calling the persister, changing state, throwing, or emitting on
  `OnApproved` or `ApproveErrors`. Admission marks the approval in flight and
  captures the model before raising `CanExecuteChanged` once; settlement clears
  the mark first, then publishes `ErrorsChanged` if needed, one
  `CanExecuteChanged`, and the outcome, so an approval started by an outcome
  observer is admitted. `SetModel` and deny are not blocked. A double-executed
  save now persists once; to save again after an in-flight approval, await it
  and approve again. `CanExecuteChanged` now fires on every admission and
  settlement, on the persister's continuation thread, so a UI binding must
  marshal it as it already does for `AsyncRelayCommand` (`FORM-031..034`,
  ADR-0143, spec 3.27.0) (#327).

## [3.26.0] — unreleased source version

### Changed

- `CompositeVM` and `GroupVM` publish each local `CollectionChanged` event to
  their message hub as a `CollectionChangedMessage<VM>` sent by the container,
  typed by the container's child type. A batch publishes one `Reset` when its
  outermost scope completes after a change, an ownership transfer publishes the
  old container's `Remove` before the new container's `Add`, and a rejected or
  rolled-back mutation, a disposed container, or a `ForwardingCompositeVM`
  publishes nothing. Hub transactions defer the messages like any other send.
  Subscribers filter by the exact message type, for example
  `OfType<CollectionChangedMessage<IComponentVM>>()` for an
  `IComponentVM`-typed container (`COMP-042..045`, `GRP-012..013`, ADR-0142,
  spec 3.26.0) (#579).

## [3.25.0] — unreleased source version

### Fixed

- `TokenPagedComposition` refresh keeps `Items` and `CurrentToken` describing
  one loaded prefix. A refreshed first page that matches a longer accumulator
  keeps the prior continuation, so the next `LoadMoreCommand` no longer
  refetches and duplicates page two. A matching page as long as the accumulator
  adopts the refreshed token, and an empty or terminal first page shorter than
  the accumulator replaces it (`COL-065`, ADR-0136, spec 3.25.0) (#326).

- `TokenPagedComposition<TVM, TToken>` rejects a non-nullable value-type token
  such as `int` with `NotSupportedException` at construction. Such a token could
  not represent the absent first and last token, so `HasMore` never became false
  and `0` was indistinguishable from "no token" (#332). Use `Nullable<T>`
  instead: `int?` cursors already worked, `0` stays a valid continuation, and
  `null` ends paging. Reference tokens such as `string` are unchanged.

  Migration:

  ```csharp
  // Before: new TokenPagedComposition<NoteVM, int>(offset => ...)
  var paged = new TokenPagedComposition<NoteVM, int?>(async offset =>
  {
      var page = await repository.LoadPageAsync(offset ?? 0, pageSize);
      return new TokenPage<NoteVM, int?>(page.Items, page.HasMore ? (offset ?? 0) + pageSize : null);
  });
  ```

## [3.24.0] — unreleased source version

### Fixed

- Disposed `CompositeCommand`, `DecoratorCommand`, and
  `ConfirmationDecoratorCommand` are now inert: `CanExecute` is false and
  `Execute` runs no inner command, predicate, pre/post action, or confirmation.
  Disposal observed during execution stops further inner work while an admitted
  pre/post pair stays balanced, and a confirmation that resolves after disposal
  runs nothing and emits nothing (`CMDD-011..013`, ADR-0134).
- The NuGet package ships a dedicated README with absolute image and
  documentation links instead of the repository README, whose relative
  `assets/` images and repository links cannot resolve from a `.nupkg` (#351).

### Documentation

- The WPF and MAUI recipes now state that `ComponentVMBase` implements
  `INotifyPropertyChanged`, forward that single notification path (so `Status`
  updates on construct, destruct, and dispose, and `Model` is not notified
  twice), and re-raise each notification on a UI-thread scheduler. The embedded
  adapter is executed by `VMx.Tests` and, in CI, against real WPF bindings on a
  Dispatcher thread (#341).

## [3.23.0] — source version of 2026-07-25, not tagged

### Added

- `DiscriminatorVM` now exposes `ModalDepth` and `ClearModals()` for explicit
  modal-history ownership (`DISC-007/008`, ADR-0128).

### Changed

- A public non-modal `SetActiveKey` releases every saved modal frame, including
  for a same-key notification no-op, while modal close preserves nested LIFO
  restoration (`DISC-009`, ADR-0128).

### Fixed

- `ReadonlyComponentVMBuilder<M>.Background(...)` now propagates the same
  foreground/background lifecycle option as mutable components.
- Background lifecycle scheduling failures now restore the prior status and
  clear transition admission, including foreground-completion rejection and
  deferred child-cascade/reconstruct continuations.
- Async-resource cancellation now invalidates the current acquisition before
  loader cancellation callbacks can complete a value, preserving rollback and
  exactly-once cleanup under direct, command, and external cancellation races.
- `AsyncRelayCommand` now evaluates predicates outside its state lock, rejects
  re-entrant or disposal-invalidated admission, and preserves the first
  cancellation channel when command and caller cancellation race.
- Relay-command predicate disposal now invalidates both ordinary and
  parameterized execution admission.
- A taskless async command is now a true no-op and does not emit transient
  execution-state notifications.

## [3.22.1] — source version of 2026-07-23, not tagged

### Changed

- CI now union-merges duplicate source-line coverage across test hosts and
  target frameworks, then enforces measured floors of 90% line coverage and
  82% branch coverage across the three production packages while excluding
  test assemblies.
- CI and release verification now exercise .NET 8, .NET 9, and the current
  .NET 10 LTS; System.Reactive and Microsoft.Reactive.Testing are upgraded to
  7.0.0 with their compatible immutable-collections graph.

### Fixed

- Hierarchy child factories now validate their complete snapshot before
  assigning parents, rejecting duplicate, cyclic, or already-parented nodes
  atomically and preserving retryability (HIER-031, ADR-0127).

- Valid factory hydration now clears prewarmed descendant path caches, and
  same-receiver structural re-entry rejects without mutation or messages
  (HIER-031/032, ADR-0127).

- Lazy aggregate reconstruction now reserves every proposed child from
  validation through disposal, assignment, and parent commit, preventing two
  concurrent aggregates or a re-entrant disposal hook from retaining the same
  slot. A factory that returns any currently owned slot is rejected before
  mutation.

- Pre-owned and multiply decorated components now retain one canonical,
  transferable container identity (FWD-004, ADR-0124).

- Public async lifecycle re-entry now follows LIFE-008 while container cascades
  retain a private join path. Composite/group membership admission, transfer
  rollback, factory population, selection, and disposal snapshots now share one
  transaction boundary so concurrent or re-entrant mutation cannot escape
  cleanup; lifecycle compensation failures are surfaced.

- Lifecycle status, INPC, command-trigger, and async-waiter callbacks now drain
  outside the per-VM state guard. Ordinary foreign lifecycle calls still wait
  synchronously; only a proven cross-VM wait cycle defers publication.

- Membership commits now recheck destination disposal after auto-construction,
  and competing current assignments serialize through the membership gate so
  exactly one retained child remains current.

- CI and release builds now audit transitive NuGet dependencies.

- NuGet packages now include the repository's Apache-2.0 `LICENSE` and `NOTICE`
  files alongside the existing SPDX metadata.

- Command and component disposal now attempts every terminal notification,
  subscription release, stream teardown, and owned command before rethrowing the
  first observer failure.

- Async-resource reloads started reentrantly by value cleanup now supersede the
  old operation before it can publish a stale loaded-value notification.

- Common VM options factories now retain a supplied hub or dispatcher
  independently, so builder validation identifies the actual missing service
  counterpart (BLD-006, ADR-0112).

- C# release tags now select exactly one package: core retains `csharp-v*`,
  while notifications and DI use package-specific namespaces that cannot
  collide when independently versioned projects share a version number.

- Notification rendering VMs now serialize expiry, explicit resolution, and
  disposal through one terminal claim, preventing a timer that loses to
  disposal from resolving the hub or publishing post-dispose state.

- Message-hub disposal now serializes stream completion behind active message
  delivery, including re-entrant and opposing cross-hub disposal, so Rx
  terminal callbacks never overlap an in-flight message callback.

- Cross-hub sends, disposal, and batches now escape only actual thread wait
  cycles; unrelated busy targets still wait for synchronous calling-thread
  delivery, while cyclic batches borrow the target queue until their body exits.

- `ConstructAsync`, `DestructAsync`, and deferred container lifecycle tasks now
  preserve hook and child-cascade failures after publishing transactional
  rollback instead of completing successfully (ADR-0109).

## [3.22.0] — source version of 2026-07-14, not tagged

Implements `spec-v3.22.0` with 395/395 library conformance IDs covered.

### Changed

- The existing best-effort disposal cascade is now part of the normative
  cross-flavor contract (LIFE-013, ADR-0108).

## [3.21.0] — source version of 2026-07-14, not tagged

Implements `spec-v3.21.0` with 395/395 library conformance IDs covered.

### Changed

- Components now have one authoritative owning parent. Mutable composite and
  group attachment transfers ownership atomically; fixed aggregate slots reject
  transfers, duplicate identities, and ownership cycles (COMP-038..041,
  ADR-0107).

### Fixed

- Form reset publication now defers model edits requested by validation
  observers until `OnApproved` has observed the pristine committed state.
- Hierarchy cache invalidation now detaches discarded children so retained
  nodes have a truthful parent and can be attached again.
- A newer token-page refresh now supersedes an older in-flight load, preventing
  stale results from being appended after the refreshed first page.
- Container construction, destruction, and reconstruction now wait for
  background-dispatched child lifecycle transitions before the parent settles,
  including when a null message hub is injected.
- Confirmation and form error channels now serialize terminal teardown with
  active error publication so disposal cannot race a continuation.

## [3.20.1] — source version of 2026-07-14, not tagged

Implements `spec-v3.20.1` with 391/391 library conformance IDs covered.

### Changed

- Unit and conformance suites now execute against both .NET 8 and .NET 9.

### Fixed

- Lazy composite children roll back a failed factory attempt so a later access
  can retry instead of retaining partial state.
- Component teardown always performs base cleanup after a throwing override,
  and composite, group, and aggregate disposal isolates child failures while
  still disposing every sibling and the parent.
- `HierarchicalVM.AddChild` now preflights cycles and atomically transfers a
  child from its old parent instead of leaving the identity in two child lists
  (HIER-018, ADR-0105).

## [3.20.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.20.0` and keeps C# at full library parity: 391/391
conformance IDs covered.

### Added

- `AsyncResourceVM<T>` models one cancellable async value with immutable
  Idle/Loading/Ready/Error state and load, reload, and cancel commands
  (`ARES-001..011`, ADR-0100).

### Changed

- Latest-start-wins admission rejects stale completion, optional retention
  keeps the accepted value visible, and acquisition-based cleanup releases
  discarded, replaced, stale, and terminal values exactly once.
- Release CI validates exact main/symbol package contents and clean net8.0 and
  netstandard2.0 consumers before protected NuGet OIDC publication, then polls
  public artifacts before creating package-specific GitHub release notes.

## [3.19.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.19.0` and keeps C# at full library parity: 380/380
conformance IDs covered.

### Added

- `SearchableState<T>` accepts an optional `IObservable<Unit> sourceChanged`
  signal that refreshes the current term after source mutations
  (`SRCH-001..007`, ADR-0099).

### Changed

- Source pulses bypass without resetting term debounce, preserve upstream batch
  boundaries and value-equal emissions, isolate signal failure/completion, and
  cancel only the helper-owned subscription on disposal.

## [3.18.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.18.0` and keeps C# at full library parity: 373/373
conformance IDs covered.

### Added

- `IObservableMembershipSource<T>` and `AggregateChangeStream<T>` follow
  committed membership in composites, groups, and both serviced collection
  families while reporting `Initial`, `Membership`, `Item`, or `Batch`
  provenance (`AGCH-001..010`, ADR-0098).
- `ForComponents` selects standard component property changes; the general
  selector can observe nested local state.

### Changed

- Duplicate occurrences of the same identity share one selected subscription;
  distinct identities each have their own. Explicit nested batches coalesce
  aggregate output, and idempotent disposal detaches only aggregate-owned
  subscriptions without owning source items.

## [3.17.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.17.0` and keeps C# at full library parity: 363/363
conformance IDs covered.

### Added

- `KeyedServicedObservableCollection<TKey, TItem>` combines ordered serviced
  collection delivery with captured-key `ContainsKey`, `TryGetValue`, `Upsert`,
  and `RemoveKey` operations (`COL-056..064`, ADR-0097).
- Duplicate-key validation, atomic `ReplaceAll`, stable-position upsert, and
  explicit indexed rekeying preserve one-to-one key membership while retaining
  the standard local-before-hub collection-change contract.

### Changed

- Key lookup and present-key upsert use the captured-key index; item lifecycle
  remains caller-owned and external transactions still defer only hub delivery.

## [3.16.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.16.0` and keeps C# at full library parity: 354/354
conformance IDs covered.

### Added

- `ServicedObservableCollection<T>` adds named `Replace` and atomic,
  snapshot-based `ReplaceAll`; inherited remove, indexed remove, replace, move,
  and clear operations now expose the complete serviced mutation contract
  (`COL-048..055`, ADR-0096).
- Collection-change hub messages retain `Index` and add precise `OldIndex` /
  `NewIndex` positions, including one forwarded Move message after local
  observers receive the final state.

### Changed

- Empty clear and same-index move are true no-ops; reset/move operations never
  acquire item lifecycle ownership.

## [3.15.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.15.0` and keeps C# at full library parity: 346/346
conformance IDs covered.

### Added

- `source.SubscribeValue(...)` observes selected state from one fixed VM through
  its hub, supports default or custom equality and optional immediate delivery,
  reports current/previous values, and returns an `IDisposable` teardown handle.
  Re-entrant ordering, batching, disposal, and subscriber failure behavior follow
  the existing hub contract (`SUBV-001..004`, ADR-0095).

## [3.14.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.14.0` and keeps C# at full library parity: 342/342
conformance IDs covered.

### Changed

- The declared current/minimum spec line advances to 3.14.0. The C# runtime
  surface is unchanged because ADR-0094 records TypeScript-only message
  predicate ergonomics and adds no language-neutral conformance requirement.

## [3.13.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.13.0` and keeps C# at full library parity: 342/342
conformance IDs covered.

### Added

- Writable, read-only, and forwarding modeled components expose
  `RepublishModel()`, which retains model and hint state, skips assignment,
  hinter, and callback work, and emits one ordinary `"Model"` hub/local pair
  (`CVM-010`, ADR-0093).

## [3.12.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.12.0` and keeps C# at full library parity: 341/341
conformance IDs covered.

### Changed

- `FormVM.SetModel` now uses model value equality to suppress a no-op candidate,
  then publishes exactly one `PropertyChangedMessage("Model")` after model,
  validation, and approve-command state settle (`FORM-030`, ADR-0092).
- Compatibility: unequal edits are now visible on the configured hub, while a
  distinct value-equal candidate is retained silently instead of replacing the
  live model and rerunning validators.

## [3.11.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.11.0` and keeps C# at full library parity: 340/340
conformance IDs covered.

### Changed

- Modeled component assignment returns before equality, retained-state,
  hinting, callback, or notification work after disposal (`DISP-014`,
  ADR-0091). The existing `FormVM.SetModel` terminal guard satisfies the same
  contract.

## [3.10.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.10.0` and keeps C# at full library parity: 339/339
conformance IDs covered.

### Added

- `IComponentVM.Hub` exposes the injected shared hub read-only.
- `ComponentVMBase.Own(...)` registers `IDisposable` or `Action` resources for
  exactly-once LIFO terminal cleanup (`DISP-007..013`).

## [3.9.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.9.0` and keeps C# at full library parity: 332/332
conformance IDs covered.

### Added

- `ObservableList<T>.ReplaceAll(...)` snapshots input and emits one Reset plus
  cardinality-dependent `Count` (`COL-040..047`).

## [3.8.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.8.0` and keeps C# at full library parity: 324/324
conformance IDs covered.

### Added

- `AttachMany(...)` with consumer key selectors, stable fixpoint resolution,
  non-replacing deduplication, park/reject orphan policy, structured rejection
  results, and root-owned disposal cleanup (`HIER-023..030`).

## [3.7.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.7.0` and keeps C# at full library parity: 316/316
conformance IDs covered.

### Added

- Immutable-builder `ResetOnApproved(...)` for declarative post-persist reset,
  including independent snapshots, revalidation, deterministic race semantics,
  and existing approval error routing (`FORM-024..029`).

## [3.6.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.6.0` and keeps C# at full library parity: 310/310
conformance IDs covered.

### Added

- `RaiseCanExecuteChanged()` on `RelayCommand`, `RelayCommand<T>`, and
  `AsyncRelayCommand`, with exact additive and post-dispose semantics
  (`CMD-014..019`).

### Changed

- Built-in relay builders now return concrete relay commands while preserving
  the existing `ICommandBuilder` interfaces, so relay-specific capabilities do
  not require a cast.

## [3.5.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.5.0` and keeps C# at full library parity: 304/304
conformance IDs covered.

### Added

- `IVmCollection<VM>` and `ISelectableVmCollection<VM>` capabilities shared by
  groups and composites.
- Atomic identity-preserving `Move(fromIndex, toIndex)` with one standard
  `NotifyCollectionChangedAction.Move` event (`COL-032..039`).

## [3.4.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.4.0` and keeps C# at full library parity: 296/296
conformance IDs covered.

### Added

- Cross-cutting disposal conformance for lifecycle owners, commands, hubs,
  interaction owners, reactive helpers, and collection/projection helpers
  (`DISP-001..006`).
- A public disposal-surface inventory documenting completion, owned teardown,
  post-dispose behavior, and second-call behavior.

## [3.3.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.3.0` and keeps C# at full library parity: 290/290
conformance IDs covered.

### Added

- Protected `NotifyPropertyChanged` for emitting one hub
  `PropertyChangedMessage` followed by one local property-change notification
  (`CVM-007..009`).

### Changed

- Component, modeled-component, composite, aggregate, and flagship Notes
  Showcase emission sites now use the shared dual-channel helper.

## [3.2.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.2.0` and keeps C# at full library parity: 287/287
conformance IDs covered.

### Added

- `ITransactionalMessageHub` and `MessageHub.Batch(Action)` for nested,
  lossless FIFO transactions (`HUB-008..013`).
- Iterative re-entrant delivery, serialized concurrent producers, and a
  debug-only publish-cycle diagnostic that reports involved message types.

### Changed

- `NullMessageHub` implements the additive transaction capability, executing
  the body while continuing to publish nothing.

## [3.1.0] — source version of 2026-07-01, not tagged

Implements `spec-v3.1.0` and keeps C# at full library parity: 281/281
conformance IDs covered.

### Added

- `RelayCommand` / `RelayCommand<T>` disposed-state inertness (`CMD-013`).
- `TokenPagedComposition`, filtered/scored composite views, declarative
  `FormVM` validation, VM-backed modal presentation, hierarchical child-cache
  invalidation, and `DiscriminatorVM`.

### Changed

- Clarified serviced collection ownership and per-instance property-change
  surfaces in docs/spec comments.
- Pinned common options-factory conformance (`BLD-006`) and group-child
  non-selection semantics (`GRP-011`).

### Fixed

- `ConstructAsync()` / `DestructAsync()` now complete when a background hook
  failure rolls back to the prior settled lifecycle state instead of waiting
  only for the happy-path terminal state.
- Concurrent `Dispose()` calls invoke `OnDispose()` at most once.
- `TokenPagedComposition` skips in-flight load/refresh mutation and notifications
  if it is disposed before the fetch completes.
- Group children no longer report enabled child selection into a group, and
  composite/group lifecycle cascades snapshot children before invoking hooks.
- `AsyncRelayCommand.Execute` fire-and-forget fault routing no longer reads the
  disposed flag off-lock: a concurrent `Dispose()` can no longer make the
  faulted continuation emit on a disposed `Errors` subject (which
  `System.Reactive` throws on) and surface as an unobserved task exception.
- `TokenPagedComposition` now re-raises both commands' `CanExecuteChanged` when a
  change driven by one command (e.g. `RefreshCommand` restoring `HasMore`) should
  re-enable the other, matching Python/TypeScript/Swift.

## [3.0.0] — source version of 2026-06-28, not tagged

The **v3 framework overhaul** — a breaking release that hardens the
lifecycle/dispose concurrency path and reconciles the public surface across
flavors. Implements `spec-v3.0.0`. See ADRs 0047–0058 and
`docs/audit/2026-06-27-vmx-merged-critique.md`.

### Added

- Positional-options construction for the common VMs — a static `Create(options)`
  factory alongside the unchanged fluent builders, taking an options `record`:
  `ComponentVM.Create(new ComponentVMOptions { … })`,
  `ComponentVM<M>.Create(new ComponentVMOptions<M> { … })`,
  `CompositeVM<VM>.Create(new CompositeVMOptions<VM> { … })`,
  `GroupVM<VM>.Create(new GroupVMOptions<VM> { … })`. Delegates to the builder, so
  required-field validation (`BuilderValidationException`) and the resulting VM are
  identical to the fluent path (ADR-0055; VMX-020).
- `IAsyncCommand` / `AsyncRelayCommand` — an additive async command that flows a
  `CancellationToken` into a long-running task and adds a `Cancel()` method,
  closing the cancellation gap the synchronous `RelayCommand` had. Cancellation is
  non-throwing to the caller by default with an opt-in throwing mode; fire-and-forget
  task faults route to an `Errors` observable. `RelayCommand` is unchanged
  (ADR-0056; CMD-012; VMX-052).
- `FormVM<TM>` surfaces approve-path persister failures on a new `ApproveErrors`
  observable instead of swallowing them; `IsDirty` uses the model's own value
  equality and the default snapshot is a deep value-copy (`System.Text.Json`
  round-trip), both injectable; `OnApproved` is pinned to the persisted value
  (ADR-0048; FORM-015).

### Removed

- **BREAKING:** Removed `VMx.Extensions.LinqHelpers`
  (`CartesianProduct`/`Sample`/`Product`) — general-purpose LINQ combinators
  unrelated to the viewmodel domain, referenced by nothing but their own tests
  (ADR-0052; VMX-068). Inline the one-line LINQ equivalents in the consuming
  project if needed.

### Changed

- **BREAKING:** `ConfirmationDecoratorCommand.Execute()` (synchronous
  fire-and-forget) now surfaces a rejecting `confirm` delegate or a throwing inner
  command on a new `Errors` observable instead of swallowing them — the C# swallow
  is fixed for cross-flavor parity; the awaitable `ExecuteAsync()` keeps its throw
  behavior (ADR-0049; CMDD-010). `ModeledCrudCommands` Update/Delete `CanExecute`
  is now reactive to current-selection change so bound buttons refresh
  (ADR-0049; VMX-011).
- Relicensed from MIT to **Apache-2.0** (ADR-0043). Effective from this point
  forward; the already-published 2.6.0 artifact remains MIT-licensed.

### Fixed

- **Lifecycle/dispose concurrency cluster (ADR-0047):** status transitions are
  atomic and dispose-safe behind a per-VM guard; background lifecycle completions
  marshal their terminal emission onto `IDispatcher.Foreground`; a post-dispose
  `IsCurrent` change is a silent no-op; and a throwing `OnConstruct`/`OnDestruct`
  hook rolls `Status` back to the prior settled state (LIFE-008, the new LIFE-014).
- Aligned aggregate/composite/group message-emission order with the Python and
  TypeScript flavors (no spec or conformance dependency on the relative order):
  `AggregateVM6` now emits the hub `PropertyChangedMessage` before the local
  `PropertyChanged` for each component slot (matching arities 1–5); the
  `CompositeVMBase`/`GroupVMBase` indexer setter now auto-constructs the
  replacement child *between* the `Remove` and `Add` collection-changed events
  rather than before the `Remove`.

## [2.6.0] — 2026-06-13

Implements `spec-v2.6.0`. Adds two declarative selection hooks to the
composite builders, plus four ADRs capturing absorption-audit decisions.

### Added

- `CompositeVMBuilder<VM>.Current(Func<IEnumerable<VM>, VM?> selector)` —
  declarative initial-current selector (ADR-0042, COMP-025).
- `CompositeVMBuilder<VM>.OnCurrentChanged(Action<VM?> callback)` —
  synchronous post-change selection callback (ADR-0042, COMP-026).
- Same hooks on the modeled `CompositeVMOfMBuilder<M, VM>`.

### Documentation

- ADR-0039 — `INotifyPropertyChanging` not supported (teaching).
- ADR-0040 — `IProperty<T>` reactive backing-field not adopted (teaching).
- ADR-0041 — Single disposable lifecycle, no two-tier bags (teaching).
- ADR-0042 — `CompositeVMBuilder.Current` + `OnCurrentChanged` (behavior change).

### Companion packages

- `VMx.Notifications` — `MinSpecVersion` bumped 2.5.0 → 2.6.0; package
  `Version` unchanged at 1.2.0 (no behavior change; companion follows its
  independent release line per ADR-0009 / ADR-0013).
- `VMx.Extensions.DependencyInjection` — unchanged (Version 2.1.0,
  MinSpecVersion 2.1.0). DI surface has not required updates since v2.1.0.

## [2.5.0] — source version of 2026-06-10, not tagged

Implements `spec-v2.5.0` (ADR-0037). `VMx.Notifications` companion bumps to
1.2.0 (min spec 2.5.0).

### Fixed

- `ConstructAsync`/`DestructAsync` on an already-Constructed/Destructed
  background VM hung forever and leaked the hub subscription; they now
  short-circuit and also complete when the VM is disposed mid-flight.
- A background construct/destruct racing `Dispose()` could resurrect the VM
  (`Disposed → Constructed`) and publish post-dispose status messages;
  `Disposed` is now terminal in `SetStatus` and the scheduled work
  (spec/02 invariant 3).
- `MessageHub.Send` racing `Dispose` no longer surfaces
  `ObjectDisposedException`.
- `NotificationHub` emits pending snapshots and completes its subject inside
  the lock, closing out-of-order-snapshot and emit-after-dispose windows.
- `FormVM` dispose-during-approve no longer throws in an unobserved task.
- `ObservableList.Clear()` emits `PropertyChanged("Count")` after `Reset`
  when the count changed (spec/21 §3.3).
- Post-2.4.0 maintenance backfill: `AggregateVM6` walk reachability and
  dispose ordering (LIFE-013), `NotificationHub` Post-after-Dispose race,
  and `ServicedObservableCollection.Move` silent corruption.
- The HIER-018 reparent guard compares by reference identity, not
  `Equals` — a `TVM` overriding `Equals` no longer falsely rejects a
  legal reparent (Python/TS already used identity).
- `LinqHelpers.Sample` validates its interval eagerly instead of on first
  enumeration.
- `SearchableState.Filtered`, `ExpandableState.IsExpandedChanged`,
  `NotificationHub.Pending`, and `FormVM.OnApproved` are wrapped with
  `AsObservable()` so callers can no longer downcast to the live subject
  (matches `DerivedProperty.ValueChanged`).
- `FormVM`'s deny path is a no-op after `Dispose()` (previously it
  reverted the model and re-published hub messages on a disposed form),
  and `ApproveAsync()` on a disposed form no longer invokes the
  persister.

### Added

- `FORM-014` conformance coverage: a disposed `FormVM` is inert — approve
  never invokes the persister, deny does not revert (ADR-0038; pins the
  guards shipped earlier in this release).

- `HierarchicalVM.ReparentChild` rejects self- and ancestor-reparenting with
  `InvalidOperationException` instead of silently corrupting the tree
  (HIER-018).

- `NOTIF-017` conformance coverage for the hub's dispose semantics (now
  normative across flavors).

## [2.4.0] — 2026-06-02

Implements spec v2.4.0 — umbrella publication-readiness + Swift flavor
sibling + example-app theming scenario contract + test-coverage backfill
(ADR-0036). Purely additive at the surface level; no behaviour changes
to existing C# APIs.

### Added

- **ThemeVM scenario contract** (example apps): the v2.4.0
  `spec-v2.4.0` cycle defines a normative shape for example-app
  theming (`ThemeModel` + `ThemeVM : ComponentVM<ThemeModel>` +
  per-framework `ThemeAdapter`) built from the existing core
  primitives (`ComponentVM<M>`, `DerivedProperty<TValue>`,
  `RelayCommand`, `MessageHub`). No new core types are introduced;
  the contract is implemented by the Avalonia Notes-Showcase flagship
  under `examples/csharp/avalonia/NotesShowcase/`. See
  `spec/proposals/2026-06-02-theme-vm-scenario.md` + ADR-0036 §2.C.

### Fixed

- **Forwarding decorator coverage backfill.** `ForwardingComponentVM<M>`
  and `ForwardingCompositeVM<VM>` line coverage raised from ~70% and
  ~8% (respectively) to **100%** by adding targeted unit tests for the
  full delegating surface, including selective-override edge cases,
  hub-rebroadcast paths, and dispose-cascade ordering. No production
  code changed; tests only.

### Conformance

- 5 new IDs (`THEME-001..005`); running total goes from 227 to **232**.
  The C# flavor implements `THEME-001..005` as part of the Avalonia
  Notes-Showcase flagship's conformance suite (the contract is
  scenario-level, not a core library addition).

### Min spec version

- 2.4.0 (previously 2.3.0).

## [2.3.0] — 2026-05-31

Implements spec v2.3.0 — builder pattern audit follow-through (ADR-0035).
Purely additive at the surface level. One behaviour change brings
`CompositeVMBuilder<VM>` and `GroupVMBuilder<VM>` into compliance with
the existing spec §3 contract (see Fixed below); callers that were
relying on the previously-lazy validation were already buggy.

### Added

- **`FormVMBuilder<TM>`** (`VMx.Forms`) — fluent immutable builder for
  `FormVM<TM>` with `.Initial(...)` and `.Persister(...)` (or
  `.WithFormPersister(IFormPersister<TM>)`) required, and optional
  `.Hub(...)`, `.Strict(bool)`, `.Snapshotter(...)`. Validates at
  `Build()`. Conformance: `FORM-011..013`. See ADR-0035 §FV1/FV2.
- **`HierarchicalVMBuilder<TModel, TVM>`** (`VMx.Hierarchical`) — fluent
  immutable builder for `HierarchicalVM<TModel, TVM>` with `.Model(...)`,
  `.ChildrenFactory(...)`, `.Services(hub, dispatcher)` required, and
  optional `.Name(...)`, `.Hint(...)`, `.EagerChildren(bool)`. Validates
  at `Build()`. Conformance: `HIER-015..017`. See ADR-0035 §H1/H2/H3.
- New `HierarchicalVMConstructionContext` exposed to children factories.

### Fixed

- `CompositeVMBuilder<VM>.Build()` and `GroupVMBuilder<VM>.Build()` now
  raise `BuilderValidationException` when `Children` is unset, matching
  the spec/10 §3 contract and the TypeScript flavor's existing behaviour.
  Previously these flavors silently accepted a missing `Children` factory
  and raised later at `OnConstruct`. See ADR-0035 §CP1/GR2.

### Conformance

- 7 new IDs (`BLD-005`, `FORM-011..013`, `HIER-015..017`); running total
  goes from 220 to 227. Note: `FORM-011` and `HIER-015` are each split
  into multiple per-missing-field tests, so the test count delta is
  greater than the ID count delta.

### Min spec version

- 2.3.0 (previously 2.2.0).

## [2.2.0] — 2026-05-30

### Added

- `AggregateVM6` and `AggregateVM6.Builder` — sixth-arity heterogeneous
  aggregate. Conformance: `AGG-006`. See ADR-0034.

### Conformance

- 1 new ID (`AGG-006`); running total: 220.

### Min spec version

- 2.2.0 (previously 2.1.0).

## [2.1.0] — 2026-05-28

Implements spec v2.1.0. Purely additive — no breaking changes from v2.0.x.

### Added

- **`HierarchicalVM<TModel, TVM>`** (`VMx.Hierarchical`) — first-class recursive
  tree VM with lazy/eager child loading, depth-first construction, materialized
  path, parent-change and structural-change hub messages.
  `TreeStructureChangedMessage` new message type. (ADR-0028; HIER-001..014)
- **`IDialogService`** + **`NullDialogService`** (`VMx.Dialogs`) — host-side
  contract for modal interactions (file pick, confirm prompt, severity-tagged
  notify) distinct from `INotificationHub`. (ADR-0029; DIA-001..008)
- **`FormVM<TM>`** (`VMx.Forms`) — snapshot/revert edit lifecycle (ORM-agnostic).
  `DenyCommand`, `ApproveCommand`, `OnApproved` event, optional strict mode.
  `FormRevertedMessage` new type. (ADR-0030; FORM-001..010)
- **`NotificationVM`** + **`ConfirmationVM`** (`VMx.Notifications`) — render-side
  VMs with auto-dismiss (60s/300s default), opacity decay, dismiss/approve/reject
  commands. (ADR-0031; NOTIF-011..016)
- **`ServicedObservableCollection<T>`** (`VMx.Collections`) — observable collection
  with hub publication. (ADR-0024; COL-001..004)
- **`ObservableList<T>`** (`VMx.Collections`) — granular per-mutation events
  (ItemAdded/Removed/Replaced/Reset) with batch suppression. (ADR-0026;
  COL-005..009, COL-023)
- **`ObservableDictionary<K1, K2, V>`** (`VMx.Collections`) — composite-key
  observable dictionary with observable Keys1/Keys2 views and hub publication.
  (ADR-0025; COL-010..015, COL-022)
- **`PagedComposition<TVM>`** (`VMx.Collections`) — paging decorator over any
  composition implementing `IPageable`. (ADR-0023; COL-016..021)
- **`IFilterable<T>`** + **`IPageable`** (`VMx.Capabilities`) — two new
  capability micro-interfaces. (ADR-0022, ADR-0023; CAP-021, CAP-022)
- **Fluent command extensions** (`VMx.Commands`) — `Confirm(…)`, `PrecedeWith`,
  `SucceedWith`, `WrapWith` over `ICommand`. (ADR-0027; CMD-008..011)
- **`PropertyValueChangedMessagesFor`** helper (`VMx.Messages`) —
  extension method on `IMessageHub` that filters `PropertyChangedMessage`
  events for a given sender + property name and returns
  `IObservable<TProperty>` snapshots of the property value.
  (ADR-0032; informative)
- **LINQ helpers** (`VMx.Extensions`) — `CartesianProduct`, `Sample`, `Product`
  extension methods. (ADR-0033; C# only)
- `RxDispatcher.Immediate()` — static factory returning a dispatcher with
  `ImmediateScheduler.Instance` on both Foreground and Background. Cross-flavor
  parity with Python `RxDispatcher.immediate()` and TypeScript
  `RxDispatcher.immediate()`.
- **Conformance**: 67 new IDs (total 219).

### Fixed

- `CompositeVMBase<VM>` indexer setter (`this[i] = newItem`) now clears
  `Current` to null when the replaced slot held the current selection,
  mirroring `RemoveAt`. Previously `_current` would silently dangle on
  the no-longer-present old child.
- `AggregateVM1..5.OnConstruct` now disposes the previous slot instance
  before invoking the factory on Reconstruct, so the old VM's hub
  subscriptions and command Subjects are released instead of lingering
  until the hub itself is disposed.
- `SearchableState<TItem>.SearchTerm` setter no longer pushes the new
  value through the debounce/recompute pipeline when it equals the
  current value (spec wording: "emission on a new value").
- `DecoratorCommand.Execute` now wraps the inner `Execute` call in
  try/finally so the `postExecute` callback always runs — a "busy" flag
  set in `preExecute` no longer gets stuck when the inner command
  throws.

### Changed

- `ServiceCollectionExtensions.AddVMx` now captures
  `SynchronizationContext.Current` at the time of the `AddVMx` call,
  rather than lazily at the first `IDispatcher` resolution. This binds
  the default dispatcher to the correct UI thread even when the
  singleton is first resolved on a worker thread. Fall back to
  `RxDispatcher.CreateForCurrentContext()` when no `SynchronizationContext`
  is present at `AddVMx`-time, preserving the legacy console/test path.
- `VMx.Tree.Tree.Walk` / `WalkExpanded` no longer use reflection to
  enumerate aggregate component slots; they pattern-match on a new
  internal `IAggregateSlots` interface implemented by each AggregateVMN.

## [2.0.0] — 2026-05-25

Implements spec v2.0.0 — capability micro-interfaces, derived properties,
search/filter, expand/collapse, modeled-CRUD commands, null-object services,
opt-in notifications sub-package, and a localization hook.

### Added

- **Capabilities** (`VMx.Capabilities`): 20 opt-in micro-interfaces —
  `ISelectable`, `IDeselectable`, `ISelectionTogglable`, `IExpandable`,
  `ICollapsible`, `IExpansionTogglable`, `ISearchable`, `IClosable`,
  `IApprovable`, `ICancelable`, `INewCreatable`, `IDeletable`,
  `IUpdatable`, `ISavable`, `ICurrentDeletable`, `ICurrentUpdatable`,
  `IManagable`, `IConstructable`, `IDestructable`, `IReconstructable`
  (see `src/VMx/Capabilities/`).
- **Helpers** (`VMx.Capabilities`): `SearchableState<TItem>` (trailing-edge
  debounce, configurable scheduler), `ExpandableState`.
- **Derived properties** (`VMx.Properties`): `DerivedProperty<TValue>` plus
  strongly-typed `From<T1..T5,TValue>` overloads and an untyped `FromMany`
  for arbitrary N.
- **Commands**: `ConfirmationDecoratorCommand` + the abstract `DecoratorCommand`
  base, `MakeConfirm` helper, `ModeledCrudCommands<M, VM>` for the CRUD trio.
- **Null-object services** (per ADR-0017): `NullMessageHub`, `NullDispatcher`,
  `NullLocalizer`, plus `NullNotificationHub` (in the notifications package).
- **Localization** (`VMx.Localization`): `ILocalizer` interface and
  `NullLocalizer` (identity translator).
- **Notifications sub-package** (`VMx.Notifications`, separate NuGet package,
  versioned independently per ADR-0013): `Notification`, `NotificationType`,
  `NotificationReaction`, `INotificationHub` + `NotificationHub` reference
  impl + `NullNotificationHub`.
- **Tree utilities**: `Tree.WalkExpanded(root)` variant that descends only
  into expanded composites.
- **Conformance**: 77 new IDs added (total 152).

### Internal

- `BuilderValidationException.Require([NotNull])` rolled out to the new
  v2.0 builders (CRUD, expandable, searchable, derived) for consistent
  null-check shapes.
- All v2.0 helpers (`SearchableState`, `ModeledCrudCommands`,
  `DerivedProperty`, `ExpandableState`) implement `IDisposable` and are
  idempotent.

## [1.2.0] — source version of 2026-05-23, not tagged

### Added

- Non-modeled `ComponentVM` class + `ComponentVMBuilder` for parity with the
  Python and TypeScript flavors. Existing `ComponentVM<M>` continues to ship
  alongside it (additive change, no consumer impact).
- `BuilderValidationException.Require([NotNull] object?, string)` static helper.
  All 41 in-place null-check throws across the aggregate, composite, group, and
  component builders are migrated to call it; the `[NotNull]` annotation lets
  the C# flow analyser narrow the field as non-null after a successful call.
- `System.Diagnostics.CodeAnalysis.NotNullAttribute` polyfill for the
  netstandard2.0 target (existing `IsExternalInit` polyfill pattern).

### Removed

- `ComponentVMBuilder<M>.AsyncSelection(bool)` setter — the parameter was stored
  on the builder but never forwarded to the constructed `ComponentVM<M>` (only
  `CompositeVMBuilder<…>.AsyncSelection` is honoured at runtime, and that setter
  is unchanged). No test referenced the component-level setter.

### Internal

- Comment polish on `ComponentVMBase.IsCurrent` idempotent-set guard,
  `LifecycleTransitionValidator` `Lazy<T>` thread-safety, and
  `Directory.Packages.props` central transitive pinning.

## [1.1.0] — source version of 2026-05-23, not tagged

### Added

- Implements spec-v1.1.0 on top of the v1.0.0 surface.
- `CompositeVM` / `CompositeVMOf` / `GroupVM`: new `.AutoConstructOnAdd(bool)` builder option. When `true`, a child added after the container reaches `Constructed` is automatically constructed before the `CollectionChanged(Add)` event fires.
- `CompositeVM` / `CompositeVMOf` / `GroupVM`: new `BatchUpdate()` method returns an `IDisposable` that suppresses per-mutation `CollectionChanged` events. The outermost `Dispose` emits a single `CollectionChanged(Reset)` event iff any mutations occurred.
- New `VMx.Tree` namespace with `Tree.Walk(root)` (lazy DFS pre-order) and `Tree.Find(root, predicate)` (short-circuiting first-match).
- Async lifecycle wrappers `ConstructAsync()` / `DestructAsync()` / `ReconstructAsync()` on `IComponentVM` (.NET TAP convention; spec-neutral — see ADR-0008).
- New conformance IDs: COMP-012, COMP-013, GRP-005, GRP-006, UTIL-001, UTIL-002, UTIL-003 (89 conformance test methods; 75 catalog IDs covered).

## [1.0.0] — 2026-05-22

### Added

- Full implementation of spec-v1.0.0:
  - Lifecycle: `ConstructionStatus` + `StatusTransitionException` + transition validator
  - Messages: `IMessage` hierarchy + `PropertyChangedMessage` + `ConstructionStatusChangedMessage`
  - Services: `IMessageHub`/`MessageHub` + `IDispatcher`/`RxDispatcher`
  - Commands: `RelayCommand` + `RelayCommand<T>` with reactive triggers and immutable builders
  - Components: `ComponentVM<M>` + `ReadonlyComponentVM<M>` with full lifecycle, modeled hint, and built-in commands
  - Composites: `CompositeVM<VM>` + `CompositeVM<M, VM>` with selection contract, IList + INotifyCollectionChanged, async-selection dispatch
  - Groups: `GroupVM<VM>` (children-as-peers; retains SelectCommand/DeselectCommand for self-selection in parent)
  - Aggregates: `AggregateVM1`..`AggregateVM5` fixed-arity tuples with parallel construction
  - Forwarding: `ForwardingComponentVM<M>` + `ForwardingCompositeVM<VM>` decorators
  - Background option (`Background(true)`) dispatches construct/destruct on `IDispatcher.Background`
  - Optional DI companion package `VMx.Extensions.DependencyInjection` with `AddVMx()`
- 68 conformance IDs covered (82 test methods) — LIFE-001..013, HUB-001..007, PROP-001..004, CMD-001..007, CVM-001..006, COMP-001..011, GRP-001..004, AGG-001..005, FWD-001..003, BLD-001..004, THR-001..004 — all pass.
- 194 unit tests across all modules — all pass.
- Multi-target `netstandard2.0;net8.0`. Test runner targets `net9.0`.
- Examples: `examples/csharp/HelloVMx/` (console) and `examples/csharp/WpfTodoApp/` (WPF binding, Windows-only build).
- Getting-started tutorial at `docs/getting-started/csharp.md`.
