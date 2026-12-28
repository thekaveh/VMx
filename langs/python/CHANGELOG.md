# Changelog

All notable changes to the Python flavor are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [3.30.0] — unreleased source version

First PyPI release since 3.23.0. The 3.23.1 tag never reached PyPI, and 3.23.2
to 3.29.0 were source-only versions. This package contains every change listed
below for them.

Its notes hold `**BREAKING:**` entries, so README §6.1 and ADR-0231 require that this source ships
as the next major version, not as 3.30.0. The release-prep pull request sets that version, and the
release-tag check of `tools/check-version-consistency.py` rejects a tag that keeps major version 3.

### Added

- Conformance tests `DPROP-021` and `DISC-011`: a nested change of `value_changed` and of `active_changed` reaches every subscriber in order, and a disposal inside a delivery drops the waiting change (ADR-0509, #3262).

- Conformance test `LIFE-026` for a lifecycle call while a settled status is delivered (ADR-0487, #3162). No source change: Python already followed the rule (ADR-0469).

- Conformance test `COMP-071`: a composite, modeled or not, calls its children factory once per committed population (ADR-0505, #1896). No source change.

- Conformance test `NOTIF-028`: a duplicate post of a pending notification joins the first waiter (ADR-0499, #1775). No behavior change.

- Conformance test `DISC-010`: the modal calls of the discriminator emit only key changes, the stream does not replay, and disposal completes it once (ADR-0498, #1774). No source change.

- Conformance test `AGG-010`: a `construct()` after `destruct()` disposes the slot instances it replaces (ADR-0493, #1766). No source change.

- Conformance test `COL-102` for a failed token-pager load or refresh that a later run superseded (ADR-0476, #3152). No source change: Python already sent the failure to the command of the superseded run.

- Conformance test `HUB-018` for a hub that a subscriber disposes during a delivery (ADR-0473, #3153). No source change: Python already delivered the current message first.

- `children_of(node)` (in `vmx.tree` and `vmx`) yields the children that `walk`, `find` and `walk_expanded` visit below one node, in walk order. The walks read children only through it, so a custom tree view or parent map needs no copy of the child rule (spec/13 §2.1, ADR-0464, #1653, `UTIL-007`).

- `DerivedProperty` gains `values`, a stream that replays the current value to each new subscriber and then delivers each later value, the first one included. Each value arrives after its `value_changed` emission, in the order in which the property stored it, also when a subscriber changes a source during a delivery. The stream completes on `dispose()`, and a later subscriber receives completion only (spec/15 §4.3, ADR-0450, #364). Failures of its subscribers are logged on the channel `DerivedProperty.values`. `DPROP-018` to `DPROP-020` conformance tests cover it.

- `TokenPagedComposition.restore(items, next_token)` installs saved items and their token without a fetch, and `reset()` returns to the never-loaded state. Both supersede a load or refresh in flight and publish the steps of a replacing refresh, and neither changes a disposed pager. With `cleanup_item`, the pager owns the restored items (spec/21 §6.2, ADR-0454, `COL-099`..`COL-101`, #1624).

- `vmx.submit_background(coroutine)` (also in `vmx.services`) schedules a coroutine on the VMx shared background loop, the daemon thread `vmx-asyncio-runner`, and returns a `concurrent.futures.Future` (ADR-0429, #574). The loop's lifetime does not change.

- Conformance test `AGG-009` for an aggregate slot that refuses a registered member (ADR-0407, #2588).

- Conformance test `LIFE-025` for member registration refusals (ADR-0403, #2587).

- Conformance tests `DPROP-015` to `DPROP-017` for failing transforms and sources, and for equality (ADR-0358, #374).

- Conformance test `COL-098` for a failing `ChangeSet.Pending` or `SelectionSet.Changed` subscriber, which does not stop the others (ADR-0398, #2783).

- `HIER-052` and `UTIL-005` conformance tests: a tree node can also be a composite's child and `Current`, and `walk` yields a node once per path (ADR-0401, #1960).

- `UTIL-006` conformance test: `walk`, `find` and `walk_expanded` read the children of a view-model that is not a container from its `__iter__`, its tree-children hook, and a view-model without one is a leaf (spec/13 §2, ADR-0402, #1612).

- Conformance test `NOTIF-027` for a notification post from synchronous code (ADR-0406, #1857).

- Conformance tests `COMP-066` and `GRP-019` for a deferred batch `Reset` that fails after a failed operation (ADR-0408, #2592).

- `vmx.testing`: `ManualDispatcher`, `create_test_services()`, and property and collection change recorders (ADR-0351, #367). `ManualDispatcher` reports the items that still wait with `queued_count`, `foreground_queued_count` and `background_queued_count` (ADR-0475, #2996).

- `messages_of(hub, message_type)` in `vmx.messages` and `vmx`: the hub messages of one class as a typed `Observable` (spec 03 §7.5, informative, ADR-0347, #1582).

- `ComponentVMBase`, the public name of the component base class, exported from `vmx` and `vmx.components`; `_ComponentVMBase` stays importable from `vmx.components.base`. The API baseline records the nine supported subclass members as `protected` (#1578).

- `ComponentVMOf` accepts an optional `model_equals` in its constructor, in `create()` and as the builder step `model_equals(...)`. It is a `Callable[[M, M], bool]` called as `equals(current, candidate)` before each model assignment. A true result makes the assignment silent: the model, `modeled_hint`, notifications and `on_model_changed` stay as they were. Without it, `==` applies. A throwing equality reaches the caller with the model unchanged. Construction, `republish_model` and `ReadonlyComponentVMOf` never call it (spec chapter 05 §3.4, ADR-0338, `CVM-017`).

- `HierarchicalVM` gains the public materialized check `is_children_materialized` (a read-only property, true when the node holds a child cache) and the public read `materialized_subtree()`, which returns the node and its materialized descendants in pre-order as a new list. Neither calls a children factory, constructs a node or publishes a message, so a consumer can dispose or inspect the loaded part of a tree without loading more of it. Subclass conflict: a subclass that already declares `is_children_materialized` or `materialized_subtree` now shadows the new member, so rename that member before upgrading (spec chapter 18 §4.1, ADR-0337, `HIER-050` and `HIER-051`).

- `observe_property(source, property_name, getter=None, *, equality=None)` returns a typed value stream of one view-model property. Each subscription reads the VM-local `property_changed` surface, not the message hub, emits the property's current value before `subscribe` returns, then emits each changed value (default equality `==`, or `equality`). The stream completes when the source is disposed, and a getter or equality failure ends that subscription with an error. It is exported from `vmx` and `vmx.components` (spec chapter 05 §2.4, ADR-0335, #2176, `CVM-014` to `CVM-016`).

- `FormVM` gains `is_approving`, read-only and true from admission of an approval until its settlement, and `try_approve_async()`, which runs the approval like `approve_async()` and returns `True` only when the call's persister completed and its commit was applied. `is_approving` is announced through the existing `approve_command` notifications (spec chapter 20 §2 and §5.3, ADR-0334, #365, `FORM-051` and `FORM-052`).

- `FilteredCompositeVM` gains `move_to_first_visible()`, `move_to_last_visible()` and a settable `wrap` property (default `False`). The two moves select the first and last visible item, and with `wrap` on, next on the last visible item selects the first and previous on the first selects the last. All four moves assign through `set_current`, so `on_changed` fires once per effective change and setting `wrap` never fires it (spec chapter 06 §9, ADR-0333, #620, `COMP-062` to `COMP-065`).

- `FormVM.reset(initial)` replaces the model and the snapshot together, revalidates, and never persists, so a form can switch to another record without being rebuilt. A reset committed while an approval is in flight supersedes that approval's post-persist commit: the approval still settles and raises `on_approved` with the value it persisted, but it does not run `reset_on_approved` and does not advance the snapshot. Subclass conflict: a subclass that already declares `reset` now shadows the new method, so rename that member before upgrading (spec chapter 20 §5.6, ADR-0332, #617, `FORM-047` to `FORM-050`).

- `RelayCommand`, `RelayCommandOf` and `AsyncRelayCommand` take an optional reason function, set with the `blocked_reason(fn)` builder step or the optional `blocked_reason` constructor argument. A non-null reason makes `can_execute` false and blocks execution. `blocked_reason(parameter=None)` returns the reason, or `None` when the command is disposed or in flight, when the function returns `None`, or when it raises. The runtime-checkable protocol `ReasonedCommand` is exported from `vmx` and `vmx.commands`. Subclass conflict: these classes are open to subclassing, so a subclass that already declares `blocked_reason` now shadows the new method. Rename that member before upgrading (spec chapter 04 §5.1, ADR-0330, #616, `CMD-027` and `CMD-028`).

- `CompositeCommand`, `DecoratorCommand` and `ConfirmationDecoratorCommand` report a blocked reason. `blocked_reason(parameter=None)` returns the inner command's reason for a decorator, and for a composite the first child's reason once no child can execute. A disposed wrapper returns `None`, and the parameter reaches the inner reasons as it reaches `can_execute` (spec chapter 04 §8.1 to §8.3, ADR-0331, #2552, `CMDD-021` and `CMDD-022`).

- `with_parameter(command, parameter)` turns a parameterized command into a relay command that every wrapper accepts. The relay command reads `parameter()` at each `can_execute` and `execute`, and disposing it leaves `command` alone (spec chapter 04 §9.5, ADR-0329, #1842, `CMD-026`).

- `SelectionSet[K]` holds a keyed multi-selection beside `Current`, in selection order, with `items`, `count`, `contains`, `add`, `remove`, `toggle`, `add_range`, `replace`, `retain` and `clear`. Its `changed` stream emits the new `items` once per effective operation and never when nothing changed (ADR-0324, #1643, `COL-095`..`COL-097`, spec chapter 21 §11). A change that a subscriber makes during delivery reaches every subscriber in order. `dispose()` empties the set without emitting and completes `changed`, and later operations do nothing. The helper publishes nothing on a message hub and never changes `Current` or `IsCurrent`.

- `MessageHub.messages_from(sender)` returns the messages of one sender through a sender-keyed route, and `NullMessageHub.messages_from` returns an empty stream (spec 03 §3.7, ADR-0323, `HUB-016` and `HUB-017`, #1635). `when_property_changed`, `property_value_changed_messages_for` and `subscribe_value` use the route when the hub has `messages_from`, and filter `messages` otherwise. The content and order of `messages` do not change. Within one delivery, the keyed helpers now run together at the position of the hub's router, not in subscription order among `messages` subscribers (spec 03 §3.7 rule 3).

- `COL-094` conformance tests cover a failed token-page fetch: a failed load or refresh fails through its command, leaves `items`, `current_token` and `has_more` unchanged, and publishes nothing (spec 21 §6.2, #1894).

- `NotificationVM.without_expiry(notification, hub, scheduler)` builds a notification VM that never auto-dismisses and keeps full opacity (spec chapter 16 §6, ADR-0320, `NOTIF-026`, #1640). It arms no lifespan timer and no decay tick. `lifespan` is the 60 s default, `remaining_time` equals it and `opacity` is 1.0 at every read, also after resolution or disposal. The VM stays pending until `dismiss_command` or the hub resolves it. The constructor is unchanged.

- `ModalVM.dismissed` is a one-shot dismissal signal (ADR-0319, `DIA-014` and `DIA-015`, spec chapter 19 §3). It emits the result once inside `dismiss`, after the state is set and before `dismiss` returns, then completes. A `dispose()` on an undismissed modal emits the cancellation result. A later `dismiss` or `dispose` emits nothing. A late subscriber receives the stored result at once. A failing subscriber is logged and isolated (ADR-0191), and `dismiss` returns normally. A presenter can drop a dismissed modal from its stack in the same turn, without awaiting `wait_result`. Subclass conflict: `ModalVM` is open to subclassing, so a subclass that already declares `dismissed` now shadows the new property, and one that assigns `_dismissed` breaks `dismiss`. Rename that member before upgrading.

- `ReadOnlyObservableList(source)` is documented as the public way for a consumer to wrap a list it owns in a read-only facade. Spec 21 §3.7 now documents the public constructor (#1861, `COL-093`, ADR-0313). Python's constructor is unchanged.

- `GroupVM` gains `index`, slice indexing and `copy_to`; `CompositeVM` and `CompositeVMOf` gain `index_of`; `ForwardingCompositeVM` accepts a slice. All four container types now share one lookup surface (#1856).

- `ChangeSet[K]` and `ChangeSetDiff[K]` collect keyed `mark_added`, `mark_changed` and `mark_removed` marks that coalesce per key until the host calls `take()` (ADR-0309, #1658, `COL-088`..`COL-092`, spec chapter 21 §10). Marks of one key combine by the table in §10.1, and a key that changes kind keeps its place in the set's order. `take()` returns `added`, `changed` and `removed` tuples and empties the set, so a mark made during a flush belongs to the next take. `pending` is a hot stream without replay that emits when a mark makes the set non-empty. `count` and `is_empty` read the set. `dispose()` clears the set and completes `pending`, and a later mark does nothing. Every member is safe from any thread. The set publishes nothing on a message hub.

- `PagedComposition` has four helper-owned page commands, `move_to_first_page_command`, `move_to_previous_page_command`, `move_to_next_page_command` and `move_to_last_page_command` (ADR-0308, `COL-086`, spec chapter 21 §5.1 and §5.6). The first and previous commands run when `current_page_index` is above 0. The next and last commands run when it is below `page_count - 1`. Each command re-evaluates on the pager's `current_page_index` and `page_count` notifications and raises `can_execute_changed` after each. A command is built on first read and cached. `dispose()` disposes the commands that were read, and a command read after disposal is inert. The four move methods are unchanged.

- `PagedComposition.refresh()` re-reads a source the pager cannot observe, such as a factory or a plain sequence that changed in place (ADR-0308, `COL-087`, spec chapter 21 §5.2). It clamps `current_page_index`, then publishes `page_count`, `current_page_index` when the clamp moved it, and `items`. After `dispose()` it changes nothing and publishes nothing. Subclass conflict: `PagedComposition` is open to subclassing, so a subclass that already declares `refresh` or a `move_to_*_page_command` property now shadows the new member. Rename that member before upgrading.

- `FilteredCompositeVM.refresh()` reruns the current predicate over the source children, for a predicate that reads state outside the source (ADR-0307, `COMP-061`, spec chapter 06 §9). It reconciles `Current` by the cursor policy and publishes one `reset` and one `on_changed`, as `set_predicate` does. A `ScoredFilteredCompositeVM` reruns its scorer the same way, and `refresh_scores()` is unchanged. After `dispose()` it changes nothing. A throwing predicate leaves `Visible` and `Current` in place and propagates the error. Subclass conflict: `FilteredCompositeVM` is open to subclassing, so a subclass that already declares `refresh` now silently overrides the new member. Rename that member before upgrading.

- `FilteredCompositeVM` takes an optional comparer, `key` with `reverse`, at construction and through `set_key(key, *, reverse=False)` (ADR-0306, #2564, `COMP-059` and `COMP-060`, spec chapter 06 §9). The comparer orders the items that pass the predicate, and equal items keep source order. A `ScoredFilteredCompositeVM` orders by descending score, then by the comparer, then by source order, so the comparer breaks score ties. Setting or clearing the comparer is a projection recompute: it keeps `Current`, publishes one `reset` and fires one `on_changed`. It changes nothing after `dispose()`. A throwing key leaves the previous comparer, `Visible` and `Current` in place and propagates the error. Without a comparer the order is unchanged. Subclass conflict: `FilteredCompositeVM` is open to subclassing, so a subclass that already declares `set_key`, or assigns `_key` or `_reverse`, now conflicts with the new state. Rename that member before upgrading.

- `FilteredCompositeVM` is an observed paging source (ADR-0305, #1629, `COL-084` and `COL-085`, spec chapter 06 §9 and chapter 21 §5.5). The view is iterable and enumerates as its `Visible` sequence. After each projection recompute, after `Current` is reconciled and before `on_changed`, it publishes one `CollectionChangedEvent("reset")` on the new `on_collection_changed`. A change of `Current` alone publishes none, and `dispose()` completes the stream. `PagedComposition(view, page_size)` takes the view with no change: it pages `Visible` in view order, clamps its page index on each reset, and never reads or changes `Current` on the view or the source composite. After the view is disposed, the pager keeps paging its last `Visible`. Subclass conflict: `FilteredCompositeVM` is open to subclassing, so a subclass that already declares `__iter__` or `on_collection_changed` now shadows the new member. Rename that member before upgrading.

- `ObservableList.on_collection_changed` and `ReadOnlyObservableList.on_collection_changed` are one any-change stream under the name of the sibling container types (ADR-0304, spec chapter 21 §3, `COL-082` and `COL-083`). It emits `CollectionChangedEvent("reset")` once for each effective change (add, insert, remove, replace, an effective clear or `replace_all`), after the granular event and before `Count`. A batch emits it once, at the outermost exit that mutated the list, and a no-op emits nothing. `PagedComposition` subscribes to this stream alone when the source has it, so one mutation re-pages once. Subclass conflict: `ObservableList` is open to subclassing, so a subclass that already declares `on_collection_changed` now shadows the new stream. Rename that member before upgrading.

- `AsyncResourceVM.refresh()` and `ensure_loaded()` intents (ADR-0302, `ARES-014` and `ARES-015`, spec chapter 23 §4). `refresh()` loads from `Idle` and reloads from `Loading`, `Ready` or `Error`, superseding a load in progress. `ensure_loaded()` loads from `Idle`, retries from `Error`, and starts nothing in `Loading` or `Ready`. Neither adds a command, and both are silent no-ops after `dispose()`. Subclass conflict: `AsyncResourceVM` is open to subclassing, so a subclass that already declares `refresh` or `ensure_loaded` now silently overrides the new intent. Rename that member before upgrading.

- `AsyncResourceVM.reset()` intent returns a loaded, failed or loading resource to `Idle` and releases its value through the cleanup callback once (ADR-0303, #1622, `ARES-016` and `ARES-017`, spec chapter 23 §4). It adds no command. From `Idle` and after `dispose()` it is a silent no-op that never calls the loader. A late loader result is stale and cleaned. Subclass conflict: `AsyncResourceVM` is open to subclassing, so a subclass that already declares `reset` now conflicts with the new intent and silently overrides it. Rename that member before upgrading.

- `TokenPagedComposition` takes an optional `cleanup_item` keyword. The pager calls it once for each item it displaces, drops uncommitted or holds at `dispose()`, after the notification steps; a failing callback skips no later item. Without it, nothing changes. `COL-079`..`COL-081` (spec 21 §6.2, ADR-0301, #1627).

- `ARES-001` tests assert the construction hint (ADR-0296, #1589). This flavor already behaved this way.

- `CMD-024` conformance test: a raising predicate makes `CanExecute` return `false` (ADR-0293).

- `FORM-009` conformance test for the awaited approve of a clean strict form (ADR-0291, #1803).

- `DPROP-014` conformance test: a `DerivedProperty` read before every source has emitted raises the no-value error, and the first value is silent (ADR-0272, #1767).

- `CMDD-020` conformance test: a `CompositeCommand` stops at a child whose `Execute` throws (ADR-0269).

- `HIER-053` and `ARES-022` conformance tests: a `HierarchicalVM` node and an `AsyncResourceVM` report `ViewModelType.COMPONENT` (ADR-0465, #1654). No source change: Python already reported it.

- `ARES-021` conformance test: a `reset()` whose cleanup callback starts a load publishes one `state` change, the load's own (ADR-0410, #2747). No source change: Python already published only while the reset was the latest change.

- `HUB-014` conformance test: the development drain bound reports a publish cycle (ADR-0268).

- `HIER-045` conformance tests (ADR-0258, #1919). An eager `HierarchicalVM`
  skips a disposed child in `construct()` and `reconstruct()`, and the live
  sibling is constructed. Python already behaved this way, so the test passes
  with no source change.

- `LIFE-015` tests now assert the `construct()` outcome. An admitted dispose
  from the construct hook skips population: the factory runs 0 times and
  `construct()` does not raise. A dispose that a current publication defers
  during the hook still reaches population: the factory runs once and the attach
  raises `RuntimeError`. A `GroupVM` deferred case has the same test. This flavor
  already behaved this way (ADR-0252, #1805).

- `ARES-013` conformance tests (ADR-0228, #671). A discard-mode retry
  cancelled from a value-less `Error` restores that `Error`.

- `AGG-008` conformance tests (ADR-0224, ADR-0226, #1324). A refused
  `construct()` or `reconstruct()` disposes the fresh candidate and keeps the
  owned candidate's status and parent. Python already behaved this way.

- `COL-072`, `FWD-006` and `CMDD-019` conformance tests (ADR-0220, ADR-0221,
  ADR-0222). They cover the #1367, #1430, #1352 and #1459 changes under
  Changed and Fixed.

- `DelayedTask`: a disposable helper that holds at most one delayed action on
  an injected scheduler. `schedule` replaces a pending action and restarts its
  delay, `cancel` stops it, `is_pending` reports it, and `dispose` cancels it
  (ADR-0219, spec/11 §6.3, `DLY-001`..`DLY-005`, #670).

- `COMP-053` conformance tests (ADR-0218, #1312). The selector receives the
  live membership. This flavor already behaved this way.

- `COMP-040` tests now assert that the rollback error carries the original and
  the first compensation failure (ADR-0218, #1305). This flavor already
  behaved this way.

- `COMP-048` and `GRP-016` conformance tests (ADR-0187, #1314). A container
  membership change during another open membership transaction fails at once
  and changes nothing. Python already behaved this way.

- `ModeledCrudCommands` accepts an optional `current_changed` observable
  (#1346, ADR-0049, spec/04 §4.2). The helper wires it as a trigger on the
  Update and Delete commands, so their `can_execute_changed` fires when the
  selection changes. `dispose()` releases the trigger subscriptions. A helper
  built without the trigger behaves as before. Spec/06 §7 now lists all five
  flavors as accepting the trigger.

- `UTIL-004` conformance tests (#1435, ADR-0212). `walk`, the expanded walk
  and `find` report invalid children-factory output as a recoverable error,
  assign no parent and retry the factory on the next walk; `find` returns a
  match that it reaches before the failing node. Python follows the rule
  after the `TypeError` fix below.

- `DPROP-013`, `SRCH-009`, `CMD-021`, `COL-069` and `AGCH-011` conformance
  tests, and a stronger `HUB-007` test (ADR-0191, ADR-0192, #1304, #1310,
  #1311). A failing subscriber does not stop the delivery to the other
  subscribers or detach a subscription, and the subscribers of one
  `AggregateChangeStream` envelope receive it in subscription order. Python
  already delivered `AggregateChangeStream` envelopes in subscription order.

- `ARES-012` conformance tests (ADR-0199, #1353). A loader's own
  cancellation restores the saved stable state. Python already behaved this
  way.

- `COMP-050`, `COMP-051`, `COMP-052` and `LIFE-022` conformance tests
  (ADR-0188, ADR-0189).

- `CMD-020`, `CMDD-018` and `FORM-043` conformance tests (ADR-0195,
  ADR-0196, #1327). A fire-and-forget `AsyncRelayCommand` fault reaches
  `errors` after the completion notification, and `execute()` of
  `ConfirmationDecoratorCommand` never runs the inner command inside its own
  call. An update raises `approve_command.can_execute_changed` exactly once
  when it changes `is_valid`, or `is_dirty` in strict mode, also during an
  approval. Python already behaved this way.

- `ReadOnlyObservableList` is exported from `vmx` and `vmx.collections`, and
  `COL-070` conformance tests cover it (#1316, ADR-0193). `keys1` and `keys2`
  already returned this read-only view.

- `COL-067` conformance tests (#1176, ADR-0177). An `ObservableDictionary`
  mutation changes the entries and `count` first. Then it updates each key
  view that changes, emits the dictionary events and sends the hub message.
  The order of the two key-view notifications is not specified. Python already
  behaved this way.

- `ExpandableState.expand_command`, `collapse_command` and
  `toggle_expansion_command` (#660, ADR-0159, EXP-006..008). Each command's
  predicate is the matching `can_*` check, its task calls the verb, and its
  `can_execute_changed` fires on every expansion change. The helper builds each
  command on first read and owns it: `dispose()` disposes the commands, which
  are then inert. An owner re-exports a command instead of building one.

- `when_property_changed(hub, sender, property_name, *property_names)` accepts
  further property names: `when_property_changed(hub, chart, "plot", "range")`
  emits each message from `chart` whose property name is any of the names. It
  makes one hub subscription and emits each matching message once, in hub
  order. Pass a sequence as `*names`; a call with no names raises `TypeError`.
  A single-name call behaves as before (spec/03 §7.2, ADR-0160, #664).

- `GroupVMBuilder`, `CompositeVMBuilder` and `CompositeVMOfBuilder` gain
  `destruct_order(order)`, and `GroupVM.create` and `CompositeVM.create` gain
  the `destruct_order` keyword. The new `ChildOrder` enum is exported from
  `vmx`. `ChildOrder.REVERSE` makes `destruct()`, the destruct phase of
  `reconstruct()` and the `dispose()` cascade walk the children from the last
  index to the first. Construct order does not change, and every child is
  still disposed before the container (LIFE-013). The default,
  `ChildOrder.INSERTION`, keeps the current order (#662, ADR-0161, GRP-014,
  COMP-046).

- The child-transition helper is supported API for subclasses of the
  component base. A construct or destruct hook passes the future of
  `_transition_children(children, construct=..., after=...)` to
  `_complete_lifecycle_hook_after`. The walk goes in list order, joins a child
  already in transit, waits for a background child, runs `after` once and
  rolls the parent back when a child fails. Called outside a construct or
  destruct hook, either method raises `RuntimeError` and starts no child. The
  container-only parameters moved to an internal method (#661, ADR-0162,
  LIFE-016, LIFE-017, LIFE-019, LIFE-020).

- `_own_member(member)` registers a member VM and returns it. `dispose()`
  disposes the members in registration order before the parent publishes
  `Disposed`, after a container's own children. Every member is attempted
  and the first failure is raised after the teardown. A member registered
  after `Disposed` is disposed at once. Registering the VM itself raises
  `RuntimeError` (#661, ADR-0162, LIFE-018).

- `TreeSelection[TVM]` in `vmx.hierarchical` and `vmx` holds one current node
  of the materialized tree under a root node (#667, ADR-0164, spec/18 §10,
  HIER-033..HIER-040). It exposes `current`, `can_select(node)`,
  `select(node)`, `clear()`, `current_changed` and `dispose()`. `select`
  raises `ValueError` for a node that `can_select` rejects. The helper watches
  the hubs of the path from the current node to the root, and it clears the
  selection when that node leaves the tree: removal, a transfer out, an
  ancestor's cache invalidation, or disposal. A move inside the tree keeps the
  selection. The helper publishes nothing to a hub and never materializes or
  changes a node. `dispose()` releases the subscriptions and completes the
  stream without emitting.

- `FORM-044` conformance tests (#1415, ADR-0216). A failed send of an
  update's queue stops the later sends and releases a nested approval without
  calling its persister. Python already behaved this way.

- `AsyncResourceVM` takes an optional keyword-only `initial_value`. A seeded VM starts in
  `Ready` with that value, calls no loader and publishes nothing, so load is disabled, reload
  is enabled and cancel is disabled. Any seed counts, including `None` and `0`, and the first
  new value comes from a reload. With `cleanup_value`, the seed is cleaned once when a reload
  discards it, when a newer success replaces it, when `reset()` releases it, or at disposal;
  a failed construction does not clean it (spec chapter 23 §3, §8 and §9, ADR-0336, `ARES-018`
  and `ARES-019`).

- `ExpandableState.set_expanded(expanded)` sets the expansion from a Boolean: true runs `expand()`
  and false runs `collapse()`. A call with the current value emits nothing and raises no command
  `can_execute_changed`, and a call after `dispose()` changes nothing. `is_expanded` stays
  read-only (spec chapter 05 §8, ADR-0339, `EXP-010`).

- Python view-models support the `with` statement. `ComponentVM`, `ComponentVMOf`, `CompositeVM`, `GroupVM`, the aggregates, `HierarchicalVM`, `AsyncResourceVM`, the forwarding VMs, `NotificationVM`, `ConfirmationVM`, `FormVM`, `ModalVM`, `FilteredCompositeVM`, `ScoredFilteredCompositeVM` and `DiscriminatorVM` gain `__enter__` and `__exit__`. Entering returns the view-model and does not construct it. Leaving the block on any path, including an exception or `asyncio.CancelledError`, calls `dispose()`, and the exception is not suppressed (ADR-0346, ADR-0471).

- `value_or(fallback)` on each async resource state class returns the carried value or the fallback (spec/23 §2, ADR-0362, `ARES-020`, #378).

- `ChoiceState(values, initial=..., label=..., enabled=...)` holds one value among a fixed list, for a segmented control or a group of option cards. `select(value)` changes `current` and emits it on `current_changed`, `select_command` selects its parameter, and `options` gives one `ChoiceOption` for each value, with its label, its state and its place beside the current value. An `enabled` function can block values. The helper publishes nothing on a hub; its owner forwards `current_changed`. `CHOICE-001` to `CHOICE-005` cover it (spec/14 §5, ADR-0449, #2181).

- `reconcile(collection, items, item_key=..., child_key=..., create=..., update=...)` makes the children of a `CompositeVM` or a `GroupVM` equal a snapshot of items, matched by key: it removes the children without an item, moves and updates the known ones, and creates the new ones. One batch covers all changes, so the collection publishes one `reset`, or nothing when its members and their order stay. A kept child keeps its instance and `current`. Each removed child is destructed when it is Constructed, and then disposed, after the `reset`. Duplicate keys, a disposed collection and a nested reconcile are refused before any change. `COMP-067` to `COMP-069` cover it (spec/06 §4.5, ADR-0451, #578).

- `KeyedCompositeVM[K, VM]` is a composite that opens one child per key: a tab, a mode or a selected kind. `open(key, create)` selects the child of a key, or creates, adds, constructs and selects a new one. With the default `KeyedRetention.DISPOSE_INACTIVE`, the previous child is then removed, destructed when it is Constructed, and disposed; `RETAIN_ALL` keeps it. A failed create or construct keeps the previous child. `get(key)` and `active_key` read the keys, and `close(key)` ends a child. A child that leaves in another way loses its key and is not disposed. A reconstruct selects the active key again. `KEYED-001` to `KEYED-005` cover it (spec/06 §10, ADR-0452, #618).

- `AsyncRelayCommand.when_idle()` waits until the run in flight has settled: its body has ended, `is_executing` is False and the completion `can_execute_changed` was sent. It replaces a poll of `is_executing` before a restart or a disposal: call `cancel()`, await `when_idle()`, then `dispose()`. It never raises a failure of the run, returns at once on an idle or disposed idle command, and can be awaited on any event loop (spec/04 §10.7, ADR-0468, `CMD-029`, `CMD-030`, #1617).

- `NOTIF-025` conformance test: a `NotificationVM` decay tick raises `RemainingTime`, then `Opacity`, and no tick interval raises no tick change (ADR-0316, #1859).

### Changed

- The `HIER-011` conformance tests also check the removal of a node that is not a child (ADR-0497, #1773). No source change.

- `attach_many` walks a snapshot of the materialized subtree. A key selector that materializes children during the walk no longer extends the walk (ADR-0337).

- **BREAKING:** the tree walks read `components()` only from VMx aggregates; define `__iter__` to list a view-model's children (ADR-0402, #1612). Before, `walk`, `walk_expanded` and `find` also read a `components()` method from any view-model without `__iter__`; such a view-model that is not an aggregate is now a leaf (spec/13 §2).

- **BREAKING:** `HierarchicalVMBuilder.build()` requires `vm_factory`, as C#, TypeScript and Swift do (ADR-0404, #1592). Before, it fell back to `HierarchicalVM` and returned that object typed as the builder's node type, so a subclass builder without a factory returned the wrong class. Migration: add `.vm_factory(HierarchicalVM)` for plain nodes.

- **BREAKING:** `RelayCommandOf[T]`, its builder and `ParameterizedCommand[T]` type the parameter as `T`, and `execute`, `can_execute` and `blocked_reason` require an argument (ADR-0405, #1594). Migration: declare `RelayCommandOf[T | None]` when `None` is valid, and pass the argument. A parameterized command no longer matches the `Command` protocol statically, so wrapping one in a command wrapper takes a cast.

- `DecoratorCommand` now propagates the inner command's failure when the post-action also fails (spec 04 §8.4, `CMDD-023`).

- `ServicedObservableCollection` and `KeyedServicedObservableCollection` declare their own `pop()`, and `ServicedObservableCollection` also `extend()` and `+=` (#3101). Results, errors and messages stay those of the inherited methods, except that `pop(True)` on an empty collection now raises the `TypeError` of a `bool` index and not `IndexError`.

- The package publishes no extras. The maintainer dependencies `test`, `typing`, `lint`, `tools` and `dev` are now dependency groups (PEP 735), which are not part of the wheel or sdist metadata (#1869). `pip install "vmx[tools]"` and the other four forms now install `vmx` alone, with a pip warning. From a source checkout or sdist, install them with `uv sync --all-groups` or `uv sync --group <name>`, or with `pip install --group <name>` (pip 25.1+).

- The free-threaded build of CPython 3.14 (`3.14t`) runs the full test suite in an advisory CI job; it is not yet supported (#1867).

- Container membership checks use an identity index (#2503).

- The hub keeps one subscriber tuple that subscribe and unsubscribe replace, and a message's delivery reads it without a copy. `MessageHub.messages` is one cached observable, not a new one per read (#2499). Delivery order, detachment and the completion of late subscriptions (ADR-0310) are unchanged.

- Internal: `RelayCommand` and `RelayCommandOf` share one private core for the trigger, notification, predicate and disposal code, and `AsyncRelayCommand` reuses the ADR-0191 trigger-log helper. No public member or log record changes (#1932).

- `clear()` on an empty `ObservableDictionary`, `CompositeVM` or `GroupVM` no longer raises a local `Reset`, publishes a hub `Reset` or dirties a batch (ADR-0292, #1781).

- A `TokenPagedComposition` load whose page is empty no longer publishes a `Reset` collection event. It still publishes the `items`, `current_token` and `has_more` notifications and re-signals both commands (ADR-0287, spec/21 §6.2, `COL-078`, #2310).

- `COMP-057`: a disposed composite or group refuses membership changes (ADR-0285, #1800).

- Structural calls send the receiver's `TreeStructureChangedMessage` before the moved child's `Parent` message, so a change made by a `Parent` subscriber is published after the call's own structure message (ADR-0284, `HIER-049`, #1908). Counts and values are unchanged.

- Document that the caller owns `TokenPagedComposition` items; the pager never disposes them (ADR-0273, `COL-077`). No behavior change.

- Internal: the `isinstance(index, slice)` branches of four `__getitem__` methods, which had the same result as the other branch, are removed. The overloads stay. No public member changes (#1935).

- The development drain bound is opt-in (ADR-0256, #1910). `MessageHub` takes a
  keyword-only `development_diagnostics` option, and its default `None` enables
  the bound only under `python -X dev` (`sys.flags.dev_mode`). An ordinary run,
  with or without `-O`, no longer raises or drops a finite transaction of more
  than 10,000 messages. Pass `development_diagnostics=True` to keep the bound,
  for example where a test relies on it to detect a publish cycle.

- Disposing a live `CompositeCommand`, `DecoratorCommand` or
  `ConfirmationDecoratorCommand` now emits one `can_execute_changed`
  notification to the wrapper's own subscribers, as TypeScript and Swift do
  (#1459, spec/04 §8.4). Subscribers of the inner command receive nothing, and
  the inner stream's completion still passes through the wrapper stream.

- The construct walk of a composite or group now counts members only
  (ADR-0186, spec/06 §5.1, #1313). It checks membership before it starts or
  joins a child, and again after the child settles. A child that a removal or
  a failed add takes out during the walk does not roll the container back, and
  the walk does not construct a snapshot child removed before it reaches it.
  `COMP-047` and `GRP-015` cover the four removal cases.

- A `set_model` or deny made in the caller's own approval pre-publication
  window no longer waits for another thread's publication scope. It is queued
  at once (ADR-0215, spec/20 §5.5, #1426).

- A non-strict `FormVM` update no longer compares the model with the snapshot
  (ADR-0216, spec/20 §5.2, `FORM-045`, #1355). A non-strict `set_model` runs
  the equality once, and a non-strict deny not at all.

- **BREAKING:** `ObservableDictionary.add` raises `ValueError`, not `KeyError`, for a key
  pair that is already present (#1308, ADR-0214, `COL-071`). This is the
  duplicate-key type of `KeyedServicedObservableCollection`. The call changes
  nothing and emits nothing. Code that catches `KeyError` from a duplicate
  `add` must catch `ValueError`; `get` still raises `KeyError` for an absent
  key pair.

- **BREAKING:** A refused child `select()` or `deselect()` now changes nothing and raises
  nothing (ADR-0188, spec/05 §6, #1424). Before, it raised inside the caller's
  own uncommitted membership transaction and while disposal of the composite
  was pending.

- **BREAKING:** A `CollectionChangedMessage` from a `CompositeVM` or `GroupVM` now carries
  the container's `name` as its `sender_name` (#1309, ADR-0194). Before, it
  carried the runtime type name, such as `CompositeVM`. A hub filter on that
  type name must use the container's name or sender identity instead. Plain
  collections and dictionaries keep their type name. `sender_name` is now a
  keyword-only field. When it is not given, it defaults to the sender's type
  name. An explicit empty name, such as a container named `""`, stays empty.

- **BREAKING:** `MessageHub`, `MessageHubProto` and `TransactionalMessageHubProto`
  now default their type argument to `Message` (ADR-0231, #1903). A bare
  annotation, parameter or construction means `MessageHub[Message]`, so the
  `[Message]` annotation can be dropped. Explicit parameterisations and runtime
  behavior are unchanged. The change is a source break: under plain mypy, a bare
  `MessageHub`, `MessageHubProto` or `TransactionalMessageHubProto` parameter that
  accepted a hub of any message type now rejects a hub of another message type,
  such as `MessageHub[MyMessage]`. Under `mypy --strict`, a bare parameter whose
  `type-arg` error was suppressed with `# type: ignore[type-arg]` now rejects a
  hub of another message type, and an unannotated `hub = MessageHub()` infers
  `MessageHub[Message]`, so sending a non-`Message` to it is an error. Migration:
  annotate `MessageHub[Any]` where the old acceptance is needed. The package now
  declares `typing-extensions>=4.12.0` as a runtime dependency. The next Python
  release is a major version; the owner sets its number at release time.

- `CMD-023` conformance test and stream-fed start notifications (ADR-0276, #1909): a failing `CanExecuteChanged` observer on the execution-start notification no longer cancels an `AsyncRelayCommand` run, an `AsyncResourceVM` load or a `FormVM` approval.

- Stream-fed subscriber-failure log records carry a stable `vmx_channel` attribute (ADR-0279, #1636).

- A subscription made after disposal to a VMx-owned stream now receives
  completion only, instead of a disposed-object error or a raise at subscribe;
  subjects are still released (spec/01 §4, ADR-0310, `DISP-015`, #1839).

- Disposing an `AsyncRelayCommand` now sends one `can_execute_changed`
  notification once the command is inert, so a bound control shows the disabled
  state (spec/04 §10.2, ADR-0311, `CMD-025`, #1849).

- The lifecycle transition table loads from the package data only (ADR-0314, #1786). A missing `vmx/lifecycle/_data/lifecycle-transitions.json` raises `FileNotFoundError`; the validator no longer searches parent directories for `spec/fixtures/`.

- A property-change notification no longer allocates a closure and two lambdas per change: `_notify_property_changed` runs the hub send and the local `property_changed` notification in inline `try` blocks. The hub message, the order of the two halves, and the rethrow of the first error are unchanged (#2501).

- Internal: the builders of the component, composite, group, aggregate and hierarchical view models share one private base, `vmx.builders._serviced._ServicedBuilder`, for their `name`, `hint` and `services` setters and state (#1931). Public setter names, signatures and build validation do not change. The private `__init__` parameters of `ComponentVMOfBuilder`, `ReadonlyComponentVMOfBuilder` and `HierarchicalVMBuilder` now list the common fields first; keyword calls and `Builder()` work as before.

- Internal: `ForwardingComponentVM` and `ForwardingCompositeVM` share one set of component-surface forwarders in `_ForwardingMembership`, and the new `_is_disposed` forwarder reads the wrapped VM's state instead of raising `AttributeError` on a decorator. A test fails when a base member has neither a decorator override nor an allowlist entry (#1933).

- Internal: the container ownership code and child walk moved from `components/base.py` into private modules, builder and view-model modules follow one import rule, and batch-named unit tests moved to their area folders. The public API listing is unchanged (#1942). Runtime `typing.get_type_hints()` no longer resolves the builder return types of `builder()` or the view-model return types of `build()`; those names are imported for type checking only.

- **BREAKING:** `NotificationHub.post`, `NullNotificationHub.post` and
  `INotificationHub.post` return `NotificationFuture`, a thread-safe
  `concurrent.futures.Future` that can be awaited on any running event loop,
  instead of `asyncio.Future` (ADR-0406, spec/16 §2.1, `NOTIF-027`, #1857). `post`
  no longer needs a running event loop. Migration: `await hub.post(n)` is
  unchanged; `result()` on a pending future now blocks instead of raising
  `InvalidStateError`, so pass a timeout or check `done()` first; replace
  `asyncio.Future[NotificationReaction]` annotations with `NotificationFuture`;
  `get_loop()` no longer exists.

- `AsyncRelayCommand` documents that it ignores a passed parameter (ADR-0416, #1595).

- Document that an empty `FileFilter` extension list means no restriction
  (ADR-0444).

### Deprecated

- `from_many` is deprecated; use `from_sources` (ADR-0327, #1586). It warns with `DeprecationWarning` and is removed in the major release after the one that ships this marker.
- View-model constructors take the builder's option names: `model`, `children`, `current`, `child_model_to_child_view_model` and `component_1` to `component_6` (ADR-0325, #1593). The old keywords `initial_model`, `children_factory`, `current_selector`, `child_model_to_child_vm` and `factory1` to `factory6` still work and raise `DeprecationWarning`; the major release after the one that ships this warning removes them.
- `FilteredCursorPolicy.PRESERVE_IF_VISIBLE` is deprecated: it behaves exactly like `CLEAR`, so use `CLEAR`. A filtered or scored view that takes it warns with `DeprecationWarning`. `COMP-033` now covers all three policies (ADR-0443, #1764).

### Fixed

- Adding a view-model to a container refuses an owner that sits under one of its members. Before, the add checked only the container parents, so the owner cycle through the member was accepted. The refusal comes before any change (spec 02 §7.1, ADR-0510, `LIFE-027`, #3259).

- A change that a `DerivedProperty.value_changed` or `DiscriminatorVM.active_changed` subscriber makes while it receives a value is delivered after that value has reached every subscriber. Before, a later subscriber received the new value first and the old value last. A disposal inside such a delivery drops the waiting change (spec 15 §4.3, spec 22 §3, ADR-0509, `DPROP-021`, `DISC-011`, #3262).

- Two owners on two threads no longer both register one member, and a concurrent repeat by one owner no longer registers it twice or raises a false owned-member error. `_own_member` checks the member's owner and records the registration as one step, under a lock that all owners share (spec/02 §7.1, ADR-0403, `LIFE-025`, #2985).

- A subscription of `observe_property` delivers one value at a time and no older value after a newer one when the property changes on more than one thread, and its last value equals the property when no notification is in progress. Before, it dropped a change made during the first read, and it could deliver an older value last. A change that a subscriber makes is delivered after the value that it handles (spec 05 §2.4 rule 8, ADR-0478, #3025).

- A change that an `ExpandableState.is_expanded_changed` subscriber makes while it receives a value is delivered after that value has reached every subscriber. Before, a later subscriber received the new value first and the old value last. `is_expanded` still changes at once (spec 05 §8, ADR-0474, `EXP-011`, #3150).

- A value that reaches a `DerivedProperty` while another thread disposes it is dropped, as in Swift and Rust. Before, the call that made the source emit could raise reactivex's `DisposedException`, and the later subscribers of that source missed the value (#3151).

- A lifecycle call from another thread waits while the VM still publishes the settled status of its last transition, and the state after that transition decides it. Before, a thread that saw `Constructed` could get `StatusTransitionError` from its next `destruct()` or `reconstruct()`, because the in-flight guard clears only after the delivery. A call on the delivering thread, and a call whose wait would close a wait-for cycle, are still refused at once (spec 02 §2.4, #2850).

- A fixed aggregate slot refuses a view-model that another view-model registered with `_own_member`, with the `ValueError` of an owned component, before it changes any slot. A failed population, and a refused or failing `CompositeVMOf` projection, no longer disposes such a member: the candidate cleanup skips it (spec 08 §2, ADR-0407, `AGG-009`, #2588).

- `_own_member` refuses a view-model that has a composite, group or aggregate parent, or that another view-model registered, with `ValueError`, and an owner above the registering view-model with `RuntimeError`; a refused call registers nothing. Registering a member again from the same view-model keeps one registration, and each member records its owner until the owner takes its members for disposal (spec 02 §7.1, ADR-0403, `LIFE-025`, #2587).

- A container and a hierarchy refuse a view-model that another view-model registered with `_own_member`. `add()`, `insert()`, item assignment and a children population of `CompositeVM` and `GroupVM`, and `add_child()`, `reparent_child()` and the children factory of `HierarchicalVM`, raise `ValueError`; `attach_many()` rejects the item with `ATTACHMENT_FAILED`. A refused call changes neither the container nor the view-model: it is not attached or disposed, and it keeps its owner. Before, it got a parent and an owner at once. The owner-cycle check of `_own_member` now also goes up through the parents of a hierarchy, so a node that registers one of its ancestors gets `RuntimeError` (ADR-0236 §2.1, #2144).

- `DerivedProperty` keeps its last value and stays subscribed when its transform or source fails; the failure is reported on the stream-fed route (spec 15 §4.2, ADR-0358, #374).

- A `CompositeVMOf` population that the attach step refuses before any child construct starts now disposes its unowned candidates (#2299, ADR-0286, `COMP-058`).

- A null projected child fails with the null-child error. A null child from a plain `CompositeVM` children factory now fails with the same error, `ValueError`, before anything attaches. Plain factories still dispose nothing.

- A null child from a `GroupVM` children factory fails with the null-child error of a `CompositeVM`, `ValueError`, before anything attaches (#3164). Before, the duplicate check failed with a raw `AttributeError`.

- A confirmed modeled-CRUD Update or Delete runs only on the item current when the prompt opened; a selection change while the prompt is open skips the action (ADR-0283, `COMP-056`, #1906).

- A modeled leaf's setter prepares the hint, commits `Model` and `ModeledHint` together, then notifies. A failing hinter changes nothing, and a nested assignment supersedes the outer hint notification and callback (ADR-0282, `CVM-013`, #1879).

- Batch attachment: a structural root that gains a parent hands its parked items to the new structural root, and a resent parked instance is reported once (ADR-0281, `HIER-047`, `HIER-048`, #1880).

- A cross-thread notification-hub `Post`, `Resolve` or `Dispose` wait joins the wait-for graph. A cyclic wait is refused and returns at once; its snapshot is delivered later, in order (ADR-0280, `NOTIF-024`, #1877).

- `ConfirmationVM` and `NotificationVM` raise their resolution changes even when the hub's `Resolve` throws, as `Dismiss` does (ADR-0278, `NOTIF-023`, #1847).

- A `TreeSelection.CurrentChanged` subscriber that throws no longer stops later subscribers or detaches itself. `Select`, `Clear` and `Dispose` rethrow the first failure after every subscriber has run (#2302, ADR-0277, `HIER-046`).

- A failing `IsExpandedChanged` subscriber no longer stops the expansion commands' triggers, and the verb call returns normally (#1882, spec 03 §3.6).

- A failing `Pending` subscriber no longer drops the snapshots queued behind it. Each snapshot reaches every subscriber, and a caller raises only its own failure (ADR-0274, `NOTIF-022`).

- An externally cancelled `AsyncRelayCommand` run stays in flight until its body ends.
  Before, the awaiter released the in-flight state while the body could still
  run, so `can_execute()` returned `True` and a second call started a second
  body. The awaiter now waits for the body and re-raises the cancellation after
  it, as C#, TypeScript and Swift already do (spec/04 §10.2, ADR-0267, #1618,
  `CMD-022`).

- Nested structural calls during publication are refused, and every structural mutator
  of `CompositeVM` and `GroupVM` holds the membership transaction through its
  publication (ADR-0264, #1915, `GRP-018`, `COMP-055`). A subscriber that calls `remove`,
  `remove_at`, `clear`, `move`, `add` or an index replacement on its own container during
  that publication gets `RuntimeError` before anything changes. Before, group `remove`,
  `remove_at`, `clear` and `move`, and composite `move`, applied the nested change and
  sent its hub message before the outer one. A batch's outermost completion raises its
  `Reset` while it holds the transaction, and a `Reset` that finds another transaction
  open waits for that transaction to end (ADR-0266).

- `CompositeVM` and `GroupVM` guard their batch depth and dirty flag with one lock,
  so batches that open and close on several threads keep an exact depth, and a
  change that races the outermost close still produces its one reset (#2289; the
  same race was fixed in C# by #1344). Before, two closes at once could leave the
  depth above zero, which suppressed later change notices.

- `CollectionChangedMessage.sender_name` shows the placeholder `<sender type name>`
  in signatures and help, not `''` (#2292). The default is unchanged: an unset
  name is still the sender's type name, and an explicit `''` stays `''` (ADR-0194).

- `TreeSelection.select()` watches the new path before it changes `current`
  (spec/18 §10.2, #2288). A node whose hub is disposed is selected: `current`
  changes and one change is emitted, and the disposed hub is not watched. Before,
  the `DisposedException` from that hub's subscribe left `current` changed and the
  old watch torn down. Any other subscribe failure now leaves `current` and the
  old watch in place, and emits nothing.

- `TokenPagedComposition`: a load or refresh whose auto-construct fails raises the
  construct failure and destructs the items it constructed, in reverse order
  (spec/21 §6.2, ADR-0261, #1907, `COL-075`). A failed compensation is raised
  `from` the original failure. Before, the earlier items stayed `CONSTRUCTED`
  outside `items`.

- A child-transition walk that lists its own view-model, or that would join a
  child whose walk waits back on it, raises `RuntimeError` and starts no child.
  Before, `construct()` returned and every view-model on the cycle stayed
  `Constructing` (ADR-0255, `LIFE-023`, `LIFE-024`, #1962).

- `PagedComposition`: a page move clamps a stale `current_page_index` before it picks
  its target (ADR-0251, #1917). After an unobserved source shrinks,
  `move_to_last_page`, `move_to_next_page` and `move_to_previous_page` land on a page
  in range, where a stale index used to leave the pager on an empty page. A move that
  changes no index publishes nothing, as before.

- `AsyncResourceVM.load()` and `reload()` start no loader when they run from an
  observer of the `Disposed` publication. The VM's `status` already reads
  `DISPOSED` at that point, but the disposal flag was set later, so a
  synchronous observer that drove the load to completion started the loader.
  The start is now refused while `status` is `DISPOSED` (ADR-0244, #1851,
  `ARES-011`).

- `select_command` and `deselect_command` re-raise `can_execute_changed` when the VM's
  `is_current` flag or its `Parent` link changes. A select, a move of `Current`, or a
  container add or remove used to leave a bound control with a stale `can_execute()`
  until the next lifecycle transition (ADR-0242, #1755, `CVM-011`).

- `TokenPagedComposition` runs every notification step of a committed load or
  refresh, even when a subscriber fails. A failing `on_collection_changed` or
  `on_property_changed` subscriber used to stop the later steps, so `items`,
  `current_token`, `has_more` and the command re-signal could go unsent. The first
  failure still reaches the caller after the last step. The public API does not
  change (ADR-0239, #1883, `COL-073`).

- `when_property_changed`, `property_value_changed_messages_for` and
  `subscribe_value` match a forwarding decorator by its canonical ownership
  identity, through nested decorators. A helper given a decorator used to match
  no message, and its subscription stayed empty. The signatures are unchanged
  (ADR-0233, #1911, `FWD-007`).

- `SearchableState` releases its source_changes subscription when the
  constructor's post-subscribe reconcile raises. The caller still receives the
  original exception, and a later signal no longer runs the items callable or
  the predicate of the unreachable helper (ADR-0232, #1881, `SRCH-010`).

- Tree walks (`walk`, `walk_expanded`, `find`), `HierarchicalVM.depth` and
  path-cache invalidation no longer recurse once per level. A tree deeper than
  the interpreter recursion limit (about 1,000 levels) no longer raises
  `RecursionError`. Walk order and the timing of child reads are unchanged
  (spec/13, #1912).

- A container walk that waited for a background child or for a late add now
  continues on the container's own foreground dispatcher (ADR-0218, spec/02
  §6, #1326). Before, later sibling starts, the `Current` change and consumer
  callbacks ran on the dispatcher of the child that settled last. A walk whose
  children settle at once still finishes on the caller.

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

- `ObservableList` no longer skips the `"Count"` notification when a
  granular or reset subscriber raises (#1367, spec/21 §3.3). Every
  subscriber of the event runs, `"Count"` follows when the count changed, and
  the first failure is re-raised to the caller after the last step. This
  covers `append`, `insert`, `remove`, `remove_at`, `replace`, `clear`,
  `replace_all` and the batch exit.

- A raising `keys1` or `keys2` subscriber of `ObservableDictionary` no longer
  skips the other key view, the dictionary's own events or its hub message
  (#1430). The dictionary runs every step and then re-raises the first failure.
  After a failed `keys2` add, `keys1` now lists the new key.

- `ForwardingComponentVM` and `ForwardingCompositeVM` no longer raise
  `AttributeError` from `_notify_property_changed` and
  `_raise_property_changed` (#1352). Both helpers act on the wrapped VM: the
  hub message names the wrapped VM as its sender, and the decorator's
  `property_changed` emits the name once.

- A construct hook that raises after it started the container walk no longer
  lets the walk's commit step set `status` to `CONSTRUCTED` (ADR-0186,
  spec/06 §5.1, #1374). The commit step checks for an abandoned or stopped
  walk under the lock that writes the status. The check is bound to the
  hook that started the walk, so a stale walk never commits a later
  `construct()`.

- `can_select_component(None)` and `select_component(None)` no longer raise
  `AttributeError` (#1467). The predicate returns `False`, and
  `select_component` raises its predicate `ValueError`. A `None` value is never
  a child.

- `AsyncRelayCommand.execute()` raises `can_execute_changed` again when a
  start-notification observer throws (#1328, spec/04 §10.2). The command
  releases its admission, and observers that saw the start edge then see
  `is_executing == False` and `can_execute() == True`. The observer exception
  still reaches the caller, also when the release notification throws too.

- `ModalVM.dismiss()` from a worker thread wakes a `wait_result()` waiter at
  once (#1323, spec/19 §3). Before, the waiter resumed only on other loop
  activity, and in asyncio debug mode `dismiss()` raised `RuntimeError` and
  the waiter never resumed. The modal now claims the first result under a
  lock and wakes each waiter on its own event loop with
  `call_soon_threadsafe`. Racing `dismiss()` calls keep the first result.

- A population that fails before its commit now disposes the candidates it
  built (#1324). This covers a raising `AggregateVM2` to `AggregateVM6`
  factory on `construct()` or `reconstruct()`, a refused aggregate preflight,
  and a raising `CompositeVMOf` projector. The old slots and parent links
  stay. A candidate that has a parent, that another ownership transaction
  holds, or that owns the aggregate is not disposed. A `FilteredCompositeVM`
  or `ScoredFilteredCompositeVM` whose first recompute raises now detaches
  from its source before the error propagates.

- `GroupVM`, `CompositeVM` and `CompositeVMOf`, their builders and the
  `create` factories now raise `TypeError` for a `destruct_order` that is not
  a `ChildOrder` member, such as the string `"reverse"` (#1397). Before, the
  container walked its children in insertion order with no error.

- `attach_many` now indexes the materialized subtree of each attached item
  (#1320, ADR-0212, `HIER-042`..`HIER-044`). A later item in the same batch
  can name any node of that subtree as its parent; before, it became a
  `MISSING_PARENT` orphan. A descendant key that is already in the tree, or
  that an earlier item in the batch claimed, rejects the item as
  `DUPLICATE_EXISTING_KEY` or `DUPLICATE_BATCH_KEY`, so a batch no longer adds
  a second node for a key. An item that is a node of an earlier item's subtree
  is rejected as `ALREADY_ATTACHED` in either batch order, never as a
  duplicate, so `duplicates` never holds a live node. A parent key that names
  the item's own descendant is now a `CYCLE` rejection instead of a parked
  orphan. Children that `add_child` materializes from a lazy factory join the
  index in the next batch.

- `walk`, `walk_expanded` and `find` no longer catch a `TypeError` from
  `iter(node)` (#1434, ADR-0212, spec/13 §6.1). A `HierarchicalVM` whose
  children factory returned `None` or raised `TypeError` became a leaf, and the
  caller got no error. The error now propagates, as from a direct `children`
  read, and a later walk calls the factory again. A custom node whose
  `__iter__` raises `TypeError` is no longer walked through its `components()`
  slots instead.

- A failing subscriber no longer stops the delivery to the other subscribers
  or detaches a subscription (ADR-0191, spec/03 §3.6, #1304, #1311). This
  covers the hub helpers, `DerivedProperty` value changes,
  `SearchableState`, command `CanExecuteChanged` handlers and triggers, and the
  local collection and container channels. A failure from a stream-fed delivery
  no longer reaches the upstream publisher; it follows the hub's
  subscriber-error route. Collection, container and raise-call failures are
  still rethrown, after every subscriber has run. A failing `SearchableState`
  predicate keeps the last snapshot (`HUB-007`, `DPROP-013`, `SRCH-009`,
  `CMD-021`, `COL-069`).

- `NotificationVM` and `ConfirmationVM` keep `remaining_time` and `opacity`
  from their first resolution or disposal (ADR-0197, `NOTIF-019`, #1306).
  Before, both values kept decaying with the scheduler clock after resolution
  or `dispose()`, and no change notification reported the new values.
  After auto-dismiss both values are 0, even when the expiry timer fires while
  the clock still reads a little before expiry.

- A `pending` subscription made after `NotificationHub` disposal receives
  completion only, with no snapshot and no error (ADR-0197, `NOTIF-020`,
  #1476). Before, it received `DisposedException`, and a `NotificationVM`
  built over a disposed hub raised.

- `SearchableState` construction no longer starts a term debounce (ADR-0198,
  `SRCH-008`, #1307). Before, the seeded empty term emitted one filtered
  snapshot one debounce window after construction, with no term change or
  `search()` call.

- A disposed `HierarchicalVM` node now refuses `add_child`, `remove_child`,
  `reparent_child`, `invalidate_children`, `invalidate_subtree` and
  `attach_many`, also where the call would do nothing (ADR-0190, spec/18
  §7.1, #1318). A transfer out of a disposed parent refuses too. A refused
  call changes nothing and publishes nothing. `attach_many` rejects a
  candidate under a disposed parent, and `invalidate_subtree` skips a disposed
  descendant. A refused call raises `RuntimeError`.

- A `CompositeVM` or `GroupVM` now sends no `CollectionChangedMessage` once its
  disposal is requested, also when the disposal is deferred (ADR-0190, spec/01
  §1.4, #1351). A local subscriber or `on_current_changed` callback that
  disposes the container now suppresses the hub message of that change. In a
  transfer whose old container disposes itself, the hub receives only the new
  container's `Add`.

- `FormVM` no longer holds a lock while its equality, validators, snapshotter
  or `reset_on_approved` run (ADR-0215, spec/20 §5.4, #1427). A callback that
  waited for another thread that called the same form deadlocked. Another
  thread's reads now return the committed state at once, and its calls no
  longer wait for the callback. An update that another thread's commit
  overtakes runs again as a new call. A `dispose()` from another thread
  returns at once, and the update commits nothing.

- A `dispose()` whose wait for a publication scope is refused now wakes the
  waiting calls at once, and they find the form disposed (ADR-0215, spec/20
  §5.5, #1426). Before, they woke when the publisher's scope closed.

- `KeyedServicedObservableCollection.extend` and `+=` are atomic (#1321,
  ADR-0214). Each behaves as `collection[len(collection):] = values`: a
  duplicate key, a projector failure or an input iteration failure changes
  nothing and emits nothing. Before, the values before the failing one stayed
  committed and announced. Success emits one Reset on the local and hub
  channels; empty input emits nothing.

- `AggregateChangeStream` holds no gate while it calls the membership source's
  `subscribe_membership` and `snapshot()`, the item selector, a selected
  stream's `subscribe` or a subscription's `dispose()` (#1325, ADR-0214,
  `AGCH-012`). A source that raises its structural callback under its own lock
  no longer deadlocks the aggregate during construction, a structural
  reconciliation or `dispose()`.

- `ObservableDictionary` sends no hub `CollectionChangedMessage` after a local
  subscriber disposes it during delivery (#1431). This covers `add`, `remove`,
  replacement and `clear`. A failing subscriber of a live dictionary still
  does not suppress the hub message (`COL-066`).

- A terminal cleanup that a wait cycle deferred to an admitted hook's thread
  no longer loses its failure (ADR-0200, spec/02 §2.4 and §7, #1297). When the
  hook succeeds, the hook's `construct()`, `destruct()` or `reconstruct()` call
  now raises the cleanup's first failure, such as a failing child disposal. A
  hook failure stays first. The cycle-broken `dispose()` call returns normally.

- Disposing the current child of a composite now clears the composite's
  `current` before `dispose()` returns (ADR-0189, #1317). The composite
  publishes the change once and calls `on_current_changed` with `None` once.
  The disposed child reads `is_current` false. A disposed child can no longer
  become current: the setter raises the non-member `ValueError`.

- A composite, group or aggregate that holds a directly disposed child now
  destructs, constructs and reconstructs (ADR-0189, #1383). Container walks
  and the child-transition helper skip a disposed child. Before, every
  `destruct()` failed and the container stayed `Constructed`.

- A non-null selection while a composite is `Destructing` now changes nothing
  and raises nothing (ADR-0188, #1425). `destruct()` and `reconstruct()`
  therefore return with no current child, also when an `on_current_changed`
  callback or a child's destruct hook selects a child.

- Every command of a disposing `NotificationVM` or `ConfirmationVM` now
  reports `can_execute()` as `False` from the start of `dispose()` (ADR-0196,
  spec/16 §6.2, #1458, `NOTIF-018`). Before, a command that was not yet
  disposed reported `True` inside a disposal `can_execute_changed`
  notification, while its `execute()` did nothing.

- `ObservableDictionary` Remove and Replace hub messages now carry the entry's
  position in enumeration order (#1316, ADR-0193, `COL-068`). Remove sets
  `index` and `old_index` to the position before the removal, and `new_index` to
  -1. Replace sets all three to the entry's position when the message is sent,
  as Add does (#733). If a local subscriber removed the entry first, Replace
  sends -1. Before, both sent -1.

- `ServicedObservableCollection.reverse()` now sends one Reset (#1316,
  ADR-0193, spec/21 §2.3.6). Before, it sent one Replace for each position it
  wrote, and observers saw interim orders such as `[4, 2, 3, 4]`. Reversing
  zero or one item sends nothing.

- A `FormVM` call nested in a preparation callback or an `errors_changed`
  observer of `set_model` or deny now returns before its notifications
  (ADR-0180, spec/20 §5.4, #1173). This covers `set_model`, deny,
  `approve_async` and `approve_command.execute()`. The outermost update sends
  them before it returns, with no lock held: error maps first, in commit
  order, then the other notifications. A nested approval schedules its
  persister after that. A nested call no longer waits for another thread's
  publication scope; it takes the refused-wait result. Queued notifications
  are dropped once the form is disposed.

- A `dispose()` after an approval is admitted, but before its scheduled
  persister task starts, now prevents the persister call (ADR-0180, spec/20
  §10, #1173). The approval settles silently.

- `CompositeVM.__setitem__` keeps the replaced child owned until the commit
  (#1219). The commit now frees the child and clears `current` in one locked
  section. Before, the method freed the child first and cleared `current`
  only at the commit. A construct hook of the replacement could adopt the
  freed child into another composite and select it there. The commit then
  reset the child's `is_current` flag while the other composite kept it
  current. A hook that adopted the child and then failed left it in both
  composites. Now the adoption fails while the replacement is in progress. A
  failed replacement still restores the child and `current` with no
  notification.

- `select_component` now checks `CONSTRUCTED` again at the commit, under the
  coordination lane and the membership gate, also at an
  `async_selection(True)` delivery (spec/06 §3.1, #1220). Before, a destruct
  on another thread after `can_select_component`, or before the delivery,
  let the call select a `DESTRUCTED` child. Now the call raises its
  predicate `ValueError`, and the delivery does nothing. `select_component`
  no longer goes through the `current` property setter, as in C# and Swift.
  A subclass that overrides that setter no longer sees these selections.

- A child's `select()` no longer makes a member current that is not
  `CONSTRUCTED` (spec/05 §6, spec/06 §3.1, #1229). Before, `select_child`
  checked only membership, so `select()` on a `DESTRUCTED` member selected it.
  Now the call does nothing, as for a non-member and as in Swift and Rust. C#
  also refuses it, with its `SelectComponent` exception. The commit checks
  `CONSTRUCTED` again under the same locks as `select_component`. A destruct
  on another thread after the entry check makes the call raise the predicate
  `ValueError`. An `async_selection(True)` delivery drops such a child. The
  check runs before the disposing check. So while the composite disposes, the
  call no longer raises the disposing `RuntimeError`, as in Swift.

- Hub, container membership and child ownership-lock waits now record in one
  wait-for graph, `vmx._wait_for_graph.WAITS` (spec/03 §4.1, ADR-0172). A
  cycle that crosses these waits no longer hangs (#1157): when a hub drainer
  disposes a `CompositeVM` or `GroupVM` whose `add` or `append` waits in
  `send` for that drainer, the disposal is recorded for the transaction owner.
  A wait for another thread's child ownership lock now records an edge too
  (#1155). The wait that would close a cycle raises `RuntimeError` before the
  `add`, `append`, indexer, population or `AggregateVM` slot replacement
  changes anything, instead of hanging. A contested lock with no cycle is
  still waited for.

- A `MessageHub` waiter no longer takes a cycle escape for a cycle that has
  ended (#1181, `HUB-013`). The thread that releases a hub's batch, drain or
  borrowed scope removes the edges that name it before it wakes the waiters.
  Before, a `send` could return before delivery, a `dispose()` could drop
  another thread's batched messages, and a `batch()` could borrow the hub.

- A borrowed `MessageHub` batch scope is a wait-for owner (spec/03 §4.2,
  #1179). A wait for it records an edge to the borrower, so a cycle through it
  is refused instead of hanging. The borrower's own `send`, `batch()` and
  `dispose()` on that hub no longer wait for its own borrowed scope. After the
  borrower's `dispose()`, the last of the batch owner, the drainer and the
  borrowers to release the hub completes `messages`; a drain that ends first
  no longer completes it while the borrowed scope is open, as in the other
  flavors. A drainer with an empty queue releases the drain instead of waiting for a borrowed
  scope. A drainer with queued messages whose wait would close a cycle
  releases the drain, and the exit of the last borrowed scope delivers them,
  in FIFO order, on the borrower's thread.

- Lifecycle publication and hook-lease waits now record in the same wait-for
  graph, `vmx._wait_for_graph.WAITS`, keyed per publication and per hook lease
  (spec/02 §2.4, spec/03 §4.1, ADR-0172). The private lifecycle graph in
  `vmx.components.base` is gone.

  - `dispose()` no longer returns before another thread's admitted hook, or
    another thread's delivery of the view-model's `DISPOSED`, finishes because
    of a cycle that has ended (#1182, `LIFE-015`). The hook's thread, or the
    publication's drainer, removes its ownership before it wakes the waiters.
    Before, a stale edge made `dispose()` defer its cleanup to the other
    thread and drop a cleanup failure, or run `_on_dispose` before `DISPOSED`
    reached subscribers.
  - A cycle that crosses a lifecycle wait and a hub wait no longer hangs
    (#1202, `HUB-013`). For example, a hub drainer whose subscriber disposes a
    view-model while that view-model's `construct()` waits in `send` for the
    drainer: the `dispose()` leaves `DISPOSED` queued for the constructing
    thread and returns.

- A `construct()`, `destruct()` or `reconstruct()` call that starts during a
  view-model's inline dispose cascade now raises
  `StatusTransitionError(DISPOSED, operation)` (ADR-0175, spec/02 §7.2,
  LIFE-021, #1174). The cascade is the part of `dispose()` that disposes the
  children of a `CompositeVM`, `GroupVM` or `AggregateVM1`…`AggregateVM6`, or
  the `_own_member` members of a leaf, before the view-model publishes
  `DISPOSED`. The check runs before the idempotent no-op, so `construct()`
  from `CONSTRUCTED` also raises. The call publishes nothing, runs no hook and
  calls no slot factory. Before, it published `CONSTRUCTING` or `DESTRUCTING`,
  ran no hook and returned.

- A transition whose hook returned before a concurrent `dispose()` started
  its inline cascade no longer publishes `CONSTRUCTED` or `DESTRUCTED` over
  disposed children or members (#1167). Once `dispose()` has started, the
  settled commit, the rollback after a failed hook or child walk, the restore
  after a failed transient publication, a commit that a background
  transition queued on the foreground, and the construct phase of
  `reconstruct()` publish nothing. The call returns without a supersession
  error; a hook or walk failure that was already propagating still
  propagates.

- A container's child walk stops once a foreign `dispose()` has published
  `DISPOSED` (#1163, spec/02 §2.4, LIFE-015). Before, a `CompositeVM`,
  `GroupVM`, `AggregateVM1`…`AggregateVM6` or `_transition_children` walk
  still constructed or destructed the remaining children and ran the
  `current` selector, the `on_destruct` callback or `after` while the
  disposing thread waited for the hook. A child whose transition started
  before the dispose still finishes it. The walk's future then completes
  without error, as in C#, Swift and Rust.

- `FormVM` queues every `set_model` and deny that the approving thread makes in
  an approval's pre-publication window and replays them after `on_approved`
  (spec/20 §5.3, ADR-0174, FORM-039, FORM-040, #1168, #1050). The window now
  opens with the post-persist commit. Calls from `reset_on_approved`, the
  snapshotter, and the validators of that commit are queued, as are calls from
  the settlement `errors_changed` and `can_execute_changed` observers. Before,
  a call from `reset_on_approved` committed at once and the reset then
  overwrote it. A deny from a settlement observer also committed at once, so
  `on_approved` observers saw the reverted model. A queued call now runs its
  preparation when it is called, so a failing validator or `__eq__` raises to
  the caller and nothing is queued. Before, the failure surfaced only at
  replay and failed the settled approval. Each queued call replays as a new
  call, in call order. A replay failure no longer stops the later replays. The
  first one reaches the approval's own failure route after the last replay:
  the `approve_async` awaiter, or `approve_errors` once on the command path.
  A failure that the approval already carries wins. That is a failed reset, or
  a failure that a settlement or `on_approved` observer raises. After a failed
  reset, the calls it queued replay before the failure is routed. Only the
  approving thread's calls are queued. Another thread still waits only during
  the publication scope, and while the post-persist commit runs its approve is
  refused and the reset overwrites its `set_model`. Each queued update calls
  the validators once more, at call time.

- `ServicedObservableCollection`, `KeyedServicedObservableCollection` and
  `ObservableDictionary` now send the hub `CollectionChangedMessage` when a
  local subscriber raises (#1051, ADR-0171, COL-066). The change stays
  committed, and the first failure is re-raised after the hub send.

- `TokenPagedComposition`: a load that finds a terminal token when it starts now
  fetches nothing (#1161, ADR-0169). A refresh or another load could commit a
  terminal token after the load command was admitted. The load then refetched
  page 1 and appended it again, and `has_more` stayed true. The load now changes
  nothing and does not supersede an in-flight refresh.

- `CompositeVM` selection opens no membership transaction (ADR-0173, spec/06
  §4.3). The `current` setter, `select_component`, `deselect_component`, the
  child `select` and `deselect` paths and the `async_selection` setter commit
  under the coordination lane and the membership gate only. Before, they
  raised `RuntimeError` while another thread held a transaction, so a late
  child whose construct hook selected during another thread's `add` rolled its
  composite back (#1145). A child that `append`, `insert`, index assignment or
  a population attached but has not admitted is not a member for selection:
  the setter raises the non-member `ValueError`, `can_select_component`
  returns `False` and the construct walk ignores it. Before, a failed add or
  population left `current` on a child that was no longer a member (#1146,
  #1148). On the thread that owns such an uncommitted transaction, every
  selection call raises the "membership transaction is already in progress"
  `RuntimeError`, also a `None` clear, and the walk's assignment is a no-op;
  from the commit on, including the add's collection-changed publication, it
  commits. While disposal is requested or deferred, a non-`None` selection
  raises `RuntimeError`, also for the child that is already current, and a
  `None` clear now succeeds. Re-assigning the current child stays a no-op
  after `dispose()`. The child `select` and `deselect` paths also raise the
  "in progress" error on the owner thread when they would change nothing, as
  in C#. `can_select_component` returns `True` only if `select_component`
  would succeed now. `destruct()` and the destruct phase of `reconstruct()`
  clear `current` without a transaction and are never refused. Before, the
  clear raised while another thread held a transaction or while disposal was
  deferred, and the destruct rolled back (#1144). A disposal requested from
  the clear's callbacks still waits for them, and the destruct then walks no
  child. When `append`, `insert`, index assignment or a population moves a
  child from another parent, the destination now admits it after the old
  parent's detach commit. Before, another thread could select the child in
  the destination before that commit, and the commit then reset its
  `is_current` flag while it stayed `current` (`COMP-006`).

- A `FormVM` wait for another thread's publication scope now records an edge
  in `vmx._wait_for_graph.WAITS` (spec/20 §5.5, ADR-0176, #1170). Before, a
  form observer that sent on a hub could deadlock with that hub's drainer.
  This happened when the drainer's subscriber called `set_model`, deny or
  `dispose()` on the same form. Now the wait that would close the cycle is
  refused. A refused `set_model` or deny prepares, joins the publisher's
  queue, and returns before it takes effect. The publisher replays it when its
  scope ends. A refused `dispose()` marks the form disposed and returns, and
  the publisher runs the teardown when its scope ends. A refused approve call
  is admitted, and a refused settlement commits in its own scope. A wait that
  closes no cycle still blocks. `set_model` and deny now deliver
  `errors_changed` in an update scope, and `can_execute_changed` after it. No
  form notification is delivered while the form holds its state lock. The
  `approve_errors` delivery opens no scope, so a concurrent `dispose()`
  returns at once. Its teardown waits until the delivery returns. Each thread
  keeps its own publication state and queue.
  A failed settlement nested in an outer approval's notifications now keeps
  the outer pre-publication window. An update from its `can_execute_changed`
  observer is queued, as in C# and Rust.

- `ObservableDictionary`: `remove` and `clear` now update `keys2` before
  `keys1`, as `add` does (#1075). A `keys1` subscriber now sees the updated
  `keys2`. Before, an entry that a `keys1` subscriber added during `clear` was
  missing from `keys2`. If a `keys2` subscriber changes the entries, `keys1`
  then lists only the keys that the entries use. `keys1` is also updated when
  a `keys2` subscriber raises.

- `AggregateVM1`…`AggregateVM6` no longer dispose their slots while their
  admitted construct or destruct hook runs on another thread (#1063, LIFE-015).
  Before, a foreign `dispose()` during a construct hook also deadlocked. It held
  the aggregate lock while it waited for the hook, and the hook needed that
  lock. The slot cascade now runs at the admitted-hook boundary of the base
  `dispose()`. It reads the slots under the aggregate lock only when it starts,
  so it disposes the slots that the hook committed. With no foreign hook, the
  slots are still disposed before the aggregate publishes `DISPOSED` (LIFE-013).
  No hook of the aggregate is admitted while that cascade runs. Two aggregates
  whose slot factories dispose each other no longer deadlock. A second
  concurrent `dispose()` now returns at once, as it does for composites and
  groups.

- A cross-thread `dispose()` of a `CompositeVM` or `GroupVM` no longer hangs
  when its wait would close a wait-for cycle (ADR-0153, ADR-0166, #1059).
  Before, two threads that each held one container's membership transaction
  and disposed the other's container waited for each other forever. Membership
  transaction owners and disposal waits are now recorded in one process-wide
  wait-for graph. The disposal that would close a cycle records the intent and
  returns. The transaction owner disposes the container when its transaction
  ends. A disposal that closes no cycle still waits for the transaction.

- The construct walk of `CompositeVM` and `CompositeVMOf` assigns the
  `current(selector)` result without a membership transaction (spec/06 §3.2,
  ADR-0165, #1064). Before, the assignment raised `RuntimeError` while another
  thread held the composite's membership transaction. That happens, for
  example, inside an `append` `on_collection_changed` handler, and the
  composite then rolled back to `DESTRUCTED`. The selected child is now
  current before `CONSTRUCTED`, even when that other thread waits for the
  walk. The assignment is a silent no-op while the composite is disposing. It
  is also a no-op for a child that another `append`, `insert` or index
  assignment has attached but not yet admitted. A `dispose()` from any
  current-change callback returns at once. The disposal starts after that
  publication and any open membership transaction end. An `append`, `insert`
  or index assignment on another thread that has not admitted its child when
  `dispose()` is called fails with `RuntimeError` and rolls back. Before, the
  disposal waited for it. A transfer that detached the current child no longer
  clears a selection made after the detach.

- `CompositeVM`, `CompositeVMOf` and `GroupVM` `dispose()` now dispose the
  `on_collection_changed` subject when a completion observer raises, then
  re-raise that error. Before, a later subscriber received completion instead
  of `DisposedException` (#1072).

- `CompositeVM.append`/`add`/`insert` and `GroupVM.add`/`insert` re-raise a
  failed parent-transfer commit before a raising destination subscriber's
  error, as the indexer and population paths do (#727). Before, the
  destination error propagated and the commit error was lost. The add still
  publishes one local event and one hub message (#1054).

- `CompositeVM.append`/`add`/`insert`/`__setitem__` and `GroupVM.add`/
  `insert`/`__setitem__` raise `ValueError` for a `None` child and leave the
  children unchanged. Before, they raised `AttributeError` after they opened
  the membership transaction and never closed it. Every later membership
  change then raised `RuntimeError`, and a `dispose()` from another thread did
  not return. Another value without a `status`, such as a slice assignment,
  now also fails without leaving the transaction open (#1048).

- The `AsyncRelayCommand.execute` docstring now says that `execute()` admits
  the run before it returns and schedules it on the running event loop, or on
  the VMx background loop when none runs, without calling `execute_async`.
  Before, it said that `execute()` schedules `execute_async` (#792).

- `ObservableDictionary`: an entry added from a `keys1` subscriber no longer
  puts `keys2` out of first-appearance order. `keys2` now updates first, so a
  `keys1` subscriber already sees the new key2. When a `keys2` subscriber
  changes the entries, the new key1 goes to its first-appearance position in
  `keys1` (#772).

- `ExpandableState.dispose()`, `DiscriminatorVM.dispose()` and
  `PagedComposition.dispose()` now dispose their subject when a completion
  observer raises, then re-raise that error. Before, a later subscriber
  received `on_completed` instead of `DisposedException`.
  `PagedComposition.dispose()` also re-raises the first source-subscription
  disposal error instead of discarding it, after it runs every step (#768).

- The `eager_children` documentation on `HierarchicalVM` and
  `HierarchicalVMBuilder.eager_children()` no longer claims the entire subtree.
  The option applies to this node's children only. It continues deeper only
  through children that are eager themselves (#759, ADR-0156).

- A `CompositeVM`, `GroupVM` or aggregate disposed while its child walk
  waits for a background child no longer publishes a rollback status before
  `DISPOSED`. Before, with a foreground that runs work inline, `construct()`
  then `dispose()` published `CONSTRUCTING`, `DESTRUCTED`, `DISPOSED`, and
  `destruct()` or `reconstruct()` then `dispose()` published `DESTRUCTING`,
  `CONSTRUCTED`, `DISPOSED`. Disposal now abandons the pending walk before it
  disposes any child, as TypeScript does: the walk is cancelled, and a
  deferred completion publishes no status once disposal has started (#755).

- A container child walk cancelled after its loop check no longer takes a
  further step. Cancelled by the children iterator as it ends, it skips
  `after`; cancelled from inside `after`, it skips the commit step. Before,
  it completed the cancelled walk, which raised and logged
  `InvalidStateError`. Every completion in the walk now checks that the walk
  is not already done (#745).

- With `auto_construct_on_add=True`, a `CompositeVM` or `GroupVM` no longer
  publishes `CONSTRUCTED` while a child that an add started during
  `CONSTRUCTING` still constructs (spec/02 §6, spec/06 §5.1). Before, an add
  that read `CONSTRUCTING` after the construct walk's last scan started its
  child, and nothing waited for it. The walk's start records now stay open
  until its commit step. That step runs under the membership gate: it joins
  any child added since the last scan, then commits the `CONSTRUCTED` state in
  the same gated section. An add therefore either reads `CONSTRUCTING` and is
  joined, or reads `CONSTRUCTED` and follows the add-after-Constructed rule.
  The current selector still runs once. Between the commit step and the
  published `CONSTRUCTED` message, `status` already reads `CONSTRUCTED` while
  the transition is still in flight: `can_construct()`, `can_destruct()` and
  `can_reconstruct()` return `False`, `construct()` raises
  `StatusTransitionError` as during `CONSTRUCTING`, and joins wait until the
  publication starts. The walk tracks visited children by reference, so a
  freed child's id is never mistaken for a new member's (#744).

- With `auto_construct_on_add=True`, a `CompositeVM` or `GroupVM` construct
  walk no longer rolls the container back when it pulls a child that a
  cross-thread add attached but has not started yet (spec/06 §5.1). An add
  that will start its child while the container is `CONSTRUCTING` now
  registers a start record as it attaches the child, and marks it done right
  after its construct attempt, before it emits the collection change. The
  walk never starts a late child: it waits for that attempt, then joins the
  child, so the container reaches `CONSTRUCTED` only after it. If the add's
  construct fails, the add fails and is undone, and the container rolls
  back. The walk skips a late child that no add started. Records belong to
  the walk that was current when the add attached the child, so a failed or
  stale walk never takes or clears another walk's records, and a walk's
  records are dropped when it ends rather than at garbage collection (#743).

- A `CompositeVM` or `GroupVM` `dispose()` from another thread no longer
  cleans its children while the container's admitted `on_construct` or
  `on_destruct` hook still runs (LIFE-015). The child cascade now runs at the
  same hook-lease boundary as the base `dispose()`: the container publishes
  `DISPOSED`, waits for the hook to release its lease (or, on a wait-for
  cycle, defers the whole disposal to that release), and then disposes its
  children depth-first before its own cleanup. In that case the children's
  `DISPOSED` messages now follow the container's. With no foreign hook running,
  hook admission closes and the children are still disposed before the
  container publishes `DISPOSED`.
  A same-thread `dispose()` from inside the hook still runs immediately
  (#742).

- When an `approve_command.can_execute_changed` observer raises during
  approval admission, `FormVM` now raises `can_execute_changed` again after it
  releases the in-flight mark, so observers that saw the admission's `False`
  learn the form is approvable again. The observer's exception still reaches
  the caller, and a failure in the release notification does not replace it
  (#732).

- `AsyncRelayCommand.execute()` and the `FormVM` approve command no longer
  stay busy when their scheduled task is cancelled before its first step.
  The done callback now releases the admission and raises one completion
  `can_execute_changed` (spec/04 §10.2). For `FormVM`, it clears the in-flight
  mark and raises `can_execute_changed` before `approve_errors` receives the
  cancellation (spec/20 §5.3). If the loop task factory raises in
  `execute()`, the error reaches the caller and the command is idle again.
  The `AsyncResourceVM` and `TokenPagedComposition` commands inherit the
  fix (#731).

- A disposed `NotificationVM` or `ConfirmationVM` no longer resolves its
  notification on the hub. `_dismiss` and `_resolve_with` now return once the
  VM is disposed, as the C# and TypeScript resolution paths do (DISP-004).
  Before, a command executed from a teardown observer, or an expiry admitted
  before `dispose()`, still resolved the notification on the hub and
  set `is_resolved` to true (#730).

- A raising `on_collection_changed` subscriber no longer stops the rest of a
  committed change's publication in the `GroupVM` indexer or in the
  `GroupVM`, `CompositeVM` and `CompositeVMOf` population loops. Every local
  event and hub message still goes out, and the first failure re-raises, as
  the `CompositeVM` indexer already did (spec/01 §1.4). Before, `group[i] = x`
  published only `remove`, and a population published only its first `add`
  (#727).

- `_own()` on a `ForwardingComponentVM` or `ForwardingCompositeVM` subclass
  registers the resource on the wrapped component. It raised `AttributeError`
  before. The resource is released, in LIFO order with the wrapped component's
  other resources, when that component is disposed through any decorator or
  directly, and at once if it is already disposed (`FWD-005`, ADR-0151, spec
  3.30.0) (#650).

- `CompositeVM` and `GroupVM` raise the failure of a deferred `dispose()` after
  a successful structural operation also when the caller runs it inside an
  `except` block or a container `on_destruct` hook. This covers `__setitem__`,
  `insert`, `append`/`add`, `remove`, `remove_at`, `__delitem__`, `clear`,
  lazy population in `construct()` and a transfer out of a `GroupVM`. Before,
  each operation decided success from `sys.exc_info()`, which also reports an
  exception that a caller frame handles, so it dropped the failure. A lazy
  population then left the container `DISPOSED`, and `construct()` raised a
  `StatusTransitionError`. A failed operation still keeps its own error as the
  first failure (spec/06 §4.2) (#1152).

- `GroupVM` keeps a deferred `dispose()` pending until the handoff call at the
  end of the owner's membership transaction admits it, as `CompositeVM` does
  (#1064). Before, it cleared the deferral first, so another thread's `add`
  that started in between was admitted and then disposed, or the handoff
  waited for it. That `add` now raises the "container is disposing"
  `RuntimeError` (spec/06 §4.2, spec/07) (#1153).

- `HierarchicalVM` stores its tree root on every node (ADR-0247 §2.1, ADR-0248 R3).
  An attach, reparent, detach or children-factory materialization no longer walks
  the receiver's ancestors. A move between two trees costs O(1) for its cycle
  check, and a move within one tree walks only the receiver's ancestors. A
  top-down build of a chain used to be quadratic and is now linear.
  `invalidate_subtree` uses an explicit stack, so it no longer recurses once per
  level and raised `RecursionError` near 1,000 levels in Python. A tree root holds
  a reference to itself, so a standalone node is freed by the cyclic collector
  rather than at its last reference. Error texts and the public API do not change
  (#1912).

- `NotificationVM`: a timer or decay-tick failure from a `Pending` subscriber or a
  `PropertyChanged` handler is logged and no longer reaches the scheduler. Auto-dismiss
  still raises `IsResolved` when the hub resolve raises, and a decay tick reschedules
  after a handler failed (`NOTIF-021`, ADR-0257, #1875).

- A container construct or destruct walk no longer fails when another thread
  started the same child transition after the walk read the status, and that
  transition finished before the walk checked for it. The walk accepts the
  finished transition, as C#, Swift and Rust do (spec/02 §6, ADR-0227 §5,
  #2293).

- `MessageHub` completes every subscriber when one completion handler raises. `dispose()` no
  longer stops at the first failure or lets it escape, and the failure is logged on the
  `MessageHub.messages` channel (spec/03 §3.6, #2736).

- A modeled leaf publishes `modeled_hint` once when a nested assignment keeps the committed hint. The setter compares with the last hint published, not with the outer call's committed hint (ADR-0396, #2737).

- `attach_many` rejects a resent parked item once when its key or parent-key selector fails, in the classify phase and in the index phase. Before, the parked copy and the incoming copy each got a `SELECTOR_FAILED` rejection (`HIER-029`, ADR-0281, #2739).

- `DecoratorCommand.blocked_reason` and `ConfirmationDecoratorCommand.blocked_reason` return `None` when the inner reason read disposes the decorator. Before, they returned the inner reason (spec 04 §8.4, #2552, #2740).

- `FilteredCompositeVM` delivers its `Reset` and then `on_changed` to every subscriber when one raises, and raises the first failure after both steps. Before, one raising `Reset` subscriber skipped the later ones and `on_changed`, also when a source mutation caused the recompute (spec/06 §9, #2784).

- A `CompositeVM` or `GroupVM` batch `Reset` that waited for a membership transaction, and failed after the operation that ended the transaction failed, is now logged at level `ERROR` on the `CompositeVM.collection_changed` or `GroupVM.collection_changed` channel. The operation's own error is still the one raised. Before, the `Reset` failure was dropped (spec 06 §4.1, spec 07 §5, ADR-0408, `COMP-066`, `GRP-019`, #2592).

- `attach_many` rejects a repeated incoming instance once when a key selector fails while the existing tree is indexed. Before, each copy of the instance got a `SELECTOR_FAILED` rejection; the classify phase already rejected it once (`HIER-029`, ADR-0281 rule 2, #2983).

- `NotificationVM.opacity` stays within [0.0, 1.0], and `remaining_time`
  stays within \[0, `lifespan`\] (ADR-0262, spec/16 §6, #1860). Before, a
  scheduler clock that read before the start instant gave an `opacity`
  above 1.0. `NotificationVM` and `ConfirmationVM` also claim a resolution
  under one `threading.Lock`, so an expiry on a timer thread and a dismiss on
  another thread resolve the hub once and raise `is_resolved` once, and a
  `dispose()` on another thread no longer makes a change raise. The lock is
  never held while the hub or a `property_changed` subscriber runs.

## [3.29.0] — unreleased source version

### Added

- The keyword-only constructors default `hint` to `""`, as the builders do
  (spec/10 §4): the component base, `ComponentVM`, `ComponentVMOf`,
  `ReadonlyComponentVMOf`, the composite base, `CompositeVM`, `CompositeVMOf`,
  `GroupVM`, and `AggregateVM1` to `AggregateVM6`. `ComponentVMOf` and
  `ReadonlyComponentVMOf` also default `modeled_hinter` to an empty hint, and
  `ComponentVMOf` defaults `on_model_changed` to `None` (#663).

### Changed

- An awaited `execute_async()` on `ConfirmationDecoratorCommand` now completes
  when an asynchronous inner command (one with an awaitable `execute_async`, or
  a nested confirmation wrapper) finishes, not when it starts. After a true
  confirmation the decorator invokes the inner exactly once through its
  awaitable entry point, and an inner failure reaches the awaiter instead of the
  inner's `errors`. The fire-and-forget `execute()` still starts an asynchronous
  inner through the inner's own `execute()`, so its failures stay on the inner's
  `errors`; the decorator's `errors` carries only confirmation failures and
  synchronous-inner failures. The decorator adds no admission, cancellation, or
  ownership of the inner (`CMDD-014..017`, ADR-0145, spec 3.29.0) (#355).

### Fixed

- `_own` returns the type of the resource it receives, so
  `self.command: RelayCommand = self._own(...)` type-checks under
  `mypy --strict`. Before, the return type was the union of accepted shapes
  (spec/02 §2.3) (#652).

- An aggregate slot factory that returns `None` makes `construct()` raise
  `ValueError` before any slot is committed. Before, the aggregate constructed
  with an empty slot, which spec/08 §2 calls invalid.

- `AsyncRelayCommand.execute()` admits the run before it returns, so
  `is_executing` is `True` at once, the execution-started `can_execute_changed`
  fires at once, and a following `cancel()` cancels the run. The predicate now
  runs on the caller's thread. If a start-event observer raises, `execute()`
  releases the admission, so the command does not stay executing.
  Before, admission waited one event-loop turn and such a `cancel()` did
  nothing (spec/04 §10.2).

- A `ForwardingComponentVM` around a background component can be a
  factory-populated child: the composite joins it through the wrapped VM.
  Before, construct raised `AttributeError`.

- A `ForwardingCompositeVM` can now be added to a composite or group. Before
  this fix, `add` raised `AttributeError: _ownership_identity`. The decorator
  now shares one ownership identity and its parent link with the composite it
  wraps, as `ForwardingComponentVM` does. Selecting it sets `is_current`, and
  adding either the decorator or the wrapped composite to another container
  moves it out of the old one (spec/09 §1-2, FWD-002/FWD-004).

- A lifecycle hook that defers completion and then raises abandons that
  deferral. The next transition starts clean instead of staying in the
  transient state or raising "a lifecycle hook already deferred completion",
  and the abandoned child transition never runs its continuation. A future
  the hook supplied is dropped, not cancelled; VMx cancels only the child walks
  it created.

- `CompositeVM`, `GroupVM`, `AggregateVM*`, and `HierarchicalVM` wait for a
  background child in any position, including the last. The container
  publishes its terminal status after every child settles, and it rolls back
  when the last child fails to construct or destruct (spec/02 §6, LIFE-014).
  Before, a synchronous child that settled inline let the child walk finish
  early, so the container ignored a background child after it.

- A joined factory child is now checked and joined under its lifecycle lock.
  A child that settles between the check and the join is never started again,
  so its construct hook runs once.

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

- `FilteredCompositeVM.set_predicate` restores the previous predicate when the
  new one raises, so later source changes keep using the working predicate. A
  raising `on_changed` observer does not roll the predicate back.

- `FormVM.set_model(None)` raises `ValueError` to the caller during an
  approval's settlement, instead of being queued and surfacing later from
  `approve_async`.

- `CompositeVM.copy_to` validates the index and the target size before writing,
  like `List<T>.CopyTo`; a negative index no longer wraps silently.

- `ForwardingCompositeVM` delegates the rest of the wrapped composite's
  surface: `snapshot`, `subscribe_membership`, `__delitem__`, `append`,
  `index`, `copy_to`, `current_child`, `select_child`, `deselect_child`, and
  `supports_child_selection`. A forwarder can now be the source of an
  `AggregateChangeStream`, as in TypeScript (spec/09, FWD-001).

- A `bool` index raises `TypeError` before any mutation. Before, `True` and
  `False` were taken as `1` and `0` and appeared as indices in
  collection-changed payloads. The check covers `insert`, item assignment,
  `move`, and `remove_at`/`del` on `CompositeVM`, `GroupVM`,
  `ServicedObservableCollection`, and `KeyedServicedObservableCollection`;
  `replace` on the serviced collections; and `insert`, `remove_at`, and
  `replace` on `ObservableList`.

- A slice delete or assignment that selects nothing and inserts nothing on
  `ServicedObservableCollection` or `KeyedServicedObservableCollection` emits
  nothing, instead of a Reset, as TypeScript `splice` does (spec/21 §2.10).

- `ObservableDictionary` key views use dictionary-key equality (identity, then
  `==`), so one `NaN` key object appears once in `keys1`/`keys2`, and
  `nan in view` is true (spec/21 §4.1).

- `walk`, `walk_expanded`, and `find` accept and return the public
  `ComponentVMProto` instead of the private `_ComponentVMBase`, so a caller
  typed against the public protocol passes `mypy --strict` (spec/13 §4).

- `CompositeVM.create()` and `GroupVM.create()` without `children` raise
  `BuilderValidationError`, as `build()` does, instead of a `TypeError`
  (BLD-006, ADR-0055).

- `ConfirmationDecoratorCommand.can_execute` re-checks disposal after the inner
  predicate, which may dispose the wrapper, as the other wrappers do
  (spec/04 §8.4).

- `TokenPagedComposition` stops auto-constructing page items once a hook
  disposes it or starts a newer operation (spec/21 §6).

- A disposed view model's `select` and `deselect` are silent no-ops and
  `can_deselect` returns false, so a disposed child no longer changes its live
  parent's selection (spec/02 §3).

- A disposed `DerivedProperty` rejects writes: `can_set` returns false and
  `set_value` raises instead of running the write-back action (spec/15 §4).

- `ObservableDictionary`: the add index is captured before `keys1`/`keys2`
  update and the local event fires, so a key-view or local subscriber that adds
  another entry no longer shifts the first entry's reported hub index. If such
  a subscriber removes an entry or clears the dictionary, the hub message
  reports the key pair's current index, or -1 when the key pair is gone (#733).

- `CompositeVM.remove`, `remove_at`, `clear`, and item replacement emit
  their collection events even when `on_current_changed` raises, then
  re-raise. Before, the committed change reached no observer.

- Container builders and constructors accept any `MessageHubProto`, as
  component builders do, so `NULL_MESSAGE_HUB` or a custom hub type-checks.

- When a `pending` subscriber disposes the `NotificationHub` and then raises,
  `pending` still completes and its subject is disposed.

- `ObservableList.dispose` and `ObservableDictionary.dispose` complete and
  dispose every stream even when an observer raises, then re-raise the first
  failure.

- The README quick start and getting-started samples type-check under
  `mypy --strict`: the hub is `MessageHub[Message]` and builders name their
  model type.

- `DialogService.present` (the null base) returns the result of a modal that
  was already dismissed, because the first result wins. Before, it returned
  the cancellation result (spec/19 §3, DIA-012).

- `NotificationVM.notify_external_resolve()` is inert after `dispose()`
  (DISP-004).

- `NotificationHub.resolve` and `dispose` complete their waiters even when a
  `pending` subscriber raises. The waiters had already left the hub, so their
  `post` futures stayed pending forever.

- `ConfirmationDecoratorCommand` no longer calls `confirm` when the inner
  command's `can_execute` predicate disposes the decorator (spec/04 §8.4).

- `CompositeVM`, `GroupVM`, `AggregateVM1..6`, `HierarchicalVM`,
  `ForwardingComponentVM`, `ForwardingCompositeVM`, and `AsyncResourceVM`
  now satisfy `IConstructable`, `IDestructable`, and `IReconstructable` in
  `isinstance` checks; only the component classes were registered (spec/14
  rule 2).

- `ObservableDictionary` raises `TypeError` for a `None` key in `d[k1, k2]`
  and `(k1, k2) in d`, as every other accessor already did (spec/21 §4.4).

- A cancelled persister on the `approve_command` path is now reported on
  `approve_errors` as `asyncio.CancelledError`. Before, the cancellation reached
  no channel (spec/20 §5.3).

## [3.28.0] — unreleased source version

### Changed

- `FormVM` model updates are failure-atomic. `set_model` and deny run the
  equality comparison, the validators, and (for deny) the snapshotter on the
  candidate before changing anything; if one raises, the exception reaches the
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
  `approve_command.can_execute()` is false and any other approve call through
  `approve_async()` or `approve_command.execute()` does nothing: it does not
  call the persister, change state, raise, or emit on `on_approved` or
  `approve_errors`. Admission marks the approval in flight and captures the
  model before raising the approve command's can-execute notification once;
  settlement clears the mark first, then publishes `errors_changed` if needed,
  one can-execute notification, and the outcome, so an approval started by an
  outcome observer is admitted. `set_model` and deny are not blocked. A
  double-executed save now persists once; to save again after an in-flight
  approval, await it and approve again (`FORM-031..034`, ADR-0143, spec 3.27.0)
  (#327).

## [3.26.0] — unreleased source version

### Changed

- `CompositeVM`, `CompositeVMOf`, and `GroupVM` publish each local collection
  change to their message hub as a `CollectionChangedMessage` sent by the
  container, after the local `collection_changed` event. A batch publishes one
  `reset` when its outermost scope completes after a change, an ownership
  transfer publishes the old container's `remove` before the new container's
  `add`, and a rejected or rolled-back mutation, a disposed container, or a
  `ForwardingCompositeVM` publishes nothing. Hub transactions defer the
  messages like any other send. A failing local subscriber does not suppress
  the hub message for a committed change; its error is re-raised afterwards
  (`COMP-042..045`, `GRP-012..013`, ADR-0142, spec 3.26.0) (#579).

## [3.25.0] — unreleased source version

### Fixed

- `TokenPagedComposition` refresh keeps `items` and `current_token` describing
  one loaded prefix. A refreshed first page that matches a longer accumulator
  keeps the prior continuation, so the next `load_more_command` no longer
  refetches and duplicates page two. A matching page as long as the accumulator
  adopts the refreshed token, and an empty or terminal first page shorter than
  the accumulator replaces it (`COL-065`, ADR-0136, spec 3.25.0) (#326).
- `SearchableState`, `TokenPagedComposition`, `FilteredCompositeVM`,
  `NotificationVM`, `ConfirmationVM`, and `DerivedProperty` now run every
  teardown step when one raises, such as a completion observer that raises,
  and then re-raise the first failure, as `FormVM` and the component base
  already did. Previously the first failure stopped the rest, and because the
  disposed flag was already set, the remaining subjects, subscriptions, and
  commands leaked for good (#449).

## [3.24.0] — unreleased source version

### Fixed

- Disposed `CompositeCommand`, `DecoratorCommand`, and
  `ConfirmationDecoratorCommand` are now inert: `can_execute()` is false and
  `execute()` runs no inner command, predicate, pre/post action, or confirmation.
  Disposal observed during execution stops further inner work while an admitted
  pre/post pair stays balanced, and a confirmation that resolves after disposal
  runs nothing and emits nothing (`CMDD-011..013`, ADR-0134).

### Documentation

- The Textual recipe seeds its title and status on mount, follows lifecycle
  changes through the VM-local `property_changed` stream instead of hub
  `PropertyChangedMessage`s (which never carry `status`), and hands changes from
  any thread to the App thread with `post_message`. The embedded widget runs in
  the Textual Notes-Showcase tests on a live App (#341).

## [3.23.3] — unreleased source version

### Fixed

- `FormVM` teardown now attempts every owned step — the approval, error, and
  validation channels and both commands — even when a completion observer or
  owned disposable raises, then re-raises the first failure. A teardown deferred
  until an in-progress `set_model` or deny finishes no longer replaces the error
  that mutation is already raising (#336).
- `AsyncResourceVM` settles the current operation when the loader itself ends
  with `asyncio.CancelledError` — raised directly, from cancelling its own task,
  or from a cancelled operation it awaited. State returns to the saved stable
  state, awaiters and commands complete, nothing reaches Error or a command
  error channel, and a superseded loader's cancellation leaves newer work
  untouched (#334).
- `AsyncResourceVM` now performs loader-task cancellation, cancellation-future
  completion, and late-result registration on the operation's asyncio loop while
  preserving synchronous state invalidation. Completion admission, stable-state
  assignment, and each successful result's cleanup ownership are claimed
  atomically, so stale direct and deferred paths cannot publish or clean the same
  acquisition twice, including reference-identical returns (ADR-0133).
- Caller-owned event loops must stop admissions, cancel, and drain resource work
  while the operation loop can still run before closing it. A closed loop cannot
  finish pending work or force its `finally` blocks; terminal results can only be
  reclaimed through the documented best-effort path.

## [3.23.2] — unreleased source version

### Fixed

- `RxDispatcher.asyncio()` and the Textual adapter use RxPY's
  `AsyncIOThreadSafeScheduler` for foreground delivery from background
  lifecycle workers. The caller stops admissions and awaits admitted work while
  the loop remains responsive, then disposes its VMs and subscriptions and
  explicitly shuts down the independent background pool (ADR-0132).

## [3.23.1] — 2026-08-17

The `python-v3.23.1` tag and its GitHub Release exist, but this version was
never published to PyPI. It changed documentation only: it reconciled the
records of the public 3.23.0 release (#217, #295). The 3.30.0 package includes
this change.

## [3.23.0] — 2026-07-25

### Added

- `DiscriminatorVM` now exposes `modal_depth` and `clear_modals()` for explicit
  modal-history ownership (`DISC-007/008`, ADR-0128).

### Changed

- A public non-modal `set_active_key` releases every saved modal frame,
  including for a same-key notification no-op, while modal close preserves
  nested LIFO restoration (`DISC-009`, ADR-0128).

### Fixed

- `AsyncRelayCommand` now preserves the first cancellation channel, so an
  externally cancelled execution remains throwing even if command cancellation
  follows.
- Async-command predicate evaluation now detects an intervening admission,
  preventing a reentrant execution from completing before the outer execution
  is admitted while preserving concurrent predicate evaluation.
- Relay-command predicate disposal now invalidates both ordinary and
  parameterized execution admission.
- Async-command event delivery no longer holds the command state lock, and its
  independent notification and error channels no longer block one another
  across observer callbacks.

## [3.22.1] — source version of 2026-07-23, not tagged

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
- Async-resource disposal now attempts every terminal command step and releases
  its retained value before re-raising the first observer failure (ARES-011).
- Pre-owned and multiply decorated components now retain one canonical,
  transferable container identity (FWD-004, ADR-0124).
- Async-resource loaders now capture the full Python `BaseException` contract
  and register late-value cleanup exactly once; composite/group membership
  admission, transfer rollback, factory population, selection, and disposal
  snapshots now share one transaction boundary so concurrent or re-entrant
  mutation cannot escape cleanup; lifecycle compensation failures are surfaced.
- Lifecycle status observers and future continuations now drain outside the
  per-VM state guard. Ordinary foreign lifecycle calls still wait
  synchronously; only a proven cross-VM wait cycle defers publication.
- Membership commits now recheck destination disposal after auto-construction,
  and competing current assignments serialize through the membership gate so
  exactly one retained child remains current.
- CI now verifies Python 3.14 and audits the locked runtime dependency export.
- Built distributions now include the repository's byte-identical Apache-2.0
  `LICENSE` and `NOTICE` files and declare them through PEP 639 metadata.
- Python releases now pin the isolated Hatchling backend and install/smoke the
  exact local wheel before the irreversible PyPI upload.
- Common VM options factories now retain a supplied hub or dispatcher
  independently, so builder validation identifies the actual missing service
  counterpart (BLD-006, ADR-0112).
- Cross-hub sends, disposal, and batches now escape only actual thread wait
  cycles; unrelated busy targets still wait for synchronous calling-thread
  delivery, while cyclic batches borrow the target queue until their body exits.
- Message-hub disposal now serializes stream completion behind an active
  delivery, including reentrant disposal, so every current subscriber observes
  the in-flight message before its terminal notification.
- Cycle-breaking disposal of a batched message hub now claims deferred stream
  completion when the outermost batch exits, even when no drainer was active.
- Token pagination now treats reentrant disposal during page comparison,
  child construction, or reset notification as terminal without committing
  losing state or publishing through disposed subjects.
- Command and component disposal now attempts every terminal notification,
  subscription release, stream teardown, and owned command before rethrowing the
  first observer failure.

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
  observers until `on_approved` has observed the pristine committed state.
- Hierarchy cache invalidation now detaches discarded children so retained
  nodes have a truthful parent and can be attached again.
- `AsyncRelayCommand` now restores its execution state when invoking the task
  factory raises before returning an awaitable.
- A newer token-page refresh now supersedes an older in-flight load, preventing
  stale results from being appended after the refreshed first page.
- Container construction, destruction, and reconstruction now wait for
  background-dispatched child lifecycle transitions before the parent settles.
- Synchronous command entry points now schedule coroutine work on a shared
  background loop instead of blocking the caller with `asyncio.run`.

## [3.20.1] — source version of 2026-07-14, not tagged

Implements `spec-v3.20.1` with 391/391 library conformance IDs covered.

### Fixed

- Lazy composite children roll back a failed factory attempt so a later access
  can retry instead of retaining partial state.
- Component teardown always performs base cleanup after a throwing override,
  and composite, group, and aggregate disposal isolates child failures while
  still disposing every sibling and the parent.
- `ForwardingCompositeVM` now delegates `move` and `batch_update` alongside the
  rest of the mutable composite surface.
- `HierarchicalVM.add_child` rejects cycles and transfers attached children
  atomically (HIER-018, ADR-0105).
- `PagedComposition` snapshots one-shot iterators once so page count and items
  remain consistent, while reiterable sources stay live.
- Tree walking no longer swallows a `TypeError` raised during iteration.

## [3.20.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.20.0` and keeps Python at full library parity: 391/391
conformance IDs covered.

### Added

- `AsyncResourceVM[T]` models one cancellable async value with immutable
  Idle/Loading/Ready/Error state and load, reload, and cancel commands
  (`ARES-001..011`, ADR-0100).

### Changed

- Latest-start-wins admission rejects stale completion, optional retention
  keeps the accepted value visible, and acquisition-based cleanup releases
  discarded, replaced, stale, and terminal values exactly once.

## [3.19.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.19.0` and keeps Python at full library parity: 380/380
conformance IDs covered.

### Added

- `SearchableState[T]` accepts an optional `source_changes` observable that
  refreshes the current term after source mutations (`SRCH-001..007`,
  ADR-0099).

### Changed

- Source pulses bypass without resetting term debounce, preserve upstream batch
  boundaries and value-equal emissions, isolate signal failure/completion, and
  cancel only the helper-owned subscription on disposal.

## [3.18.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.18.0` and keeps Python at full library parity: 373/373
conformance IDs covered.

### Added

- `ObservableMembershipSource[T]` and `AggregateChangeStream[T]` follow
  committed membership in composites, groups, and both serviced collection
  families while reporting `initial`, `membership`, `item`, or `batch`
  provenance (`AGCH-001..010`, ADR-0098).
- `for_components` selects standard component property changes; the general
  selector can observe nested local state.

### Changed

- Duplicate occurrences of the same identity share one selected subscription;
  distinct identities each have their own. Explicit nested batches coalesce
  aggregate output, and idempotent disposal detaches only aggregate-owned
  subscriptions without owning source items.

## [3.17.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.17.0` and keeps Python at full library parity: 363/363
conformance IDs covered.

### Added

- `KeyedServicedObservableCollection[TKey, T]` adds captured-key `get`,
  `contains_key`, `upsert`, and `delete` while retaining the full mutable
  sequence surface and serviced delivery (`COL-056..064`, ADR-0097).
- Duplicate-key validation and final-result preflight make slice assignment,
  `replace_all`, reverse, and indexed rekeying atomic.

### Changed

- Key lookup and present-key upsert use the captured-key index; item lifecycle
  remains caller-owned and external transactions still defer only hub delivery.

## [3.16.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.16.0` and keeps Python at full library parity: 354/354
conformance IDs covered.

### Added

- `ServicedObservableCollection` adds idiomatic `remove_at`, `replace`,
  snapshot-based `replace_all`, and strict portable `move` operations while
  preserving list-style `remove` and negative indexed-operation behavior
  (`COL-048..055`, ADR-0096).
- Collection-change messages retain `index` and add precise `old_index` /
  `new_index` positions, including a single Move delivered locally before the
  optional hub sees the final state.

### Changed

- Empty clear, empty-to-empty replacement, and same-index move no-ops are
  notification-free; serviced mutations never acquire item lifecycle ownership.

## [3.15.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.15.0` and keeps Python at full library parity: 346/346
conformance IDs covered.

### Added

- `subscribe_value(...)` observes selected state from one fixed VM through its
  hub, supports default or custom equality and optional immediate delivery,
  reports current/previous values, and returns a `Disposable` teardown handle.
  Re-entrant ordering, batching, disposal, and subscriber failure behavior follow
  the existing hub contract (`SUBV-001..004`, ADR-0095).

## [3.14.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.14.0` and keeps Python at full library parity: 342/342
conformance IDs covered.

### Changed

- The declared current/minimum spec line advances to 3.14.0. The Python runtime
  surface is unchanged because ADR-0094 records TypeScript-only message
  predicate ergonomics and adds no language-neutral conformance requirement.

## [3.13.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.13.0` and keeps Python at full library parity: 342/342
conformance IDs covered.

### Added

- Writable, read-only, and forwarding modeled components expose
  `republish_model()`, which retains model and hint state, skips assignment,
  hinter, and callback work, and emits one ordinary `"model"` hub/local pair
  (`CVM-010`, ADR-0093).

## [3.12.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.12.0` and keeps Python at full library parity: 341/341
conformance IDs covered.

### Changed

- `FormVM.set_model` now uses model value equality to suppress a no-op
  candidate, then publishes exactly one model `PropertyChangedMessage` after
  model, validation, and approve-command state settle (`FORM-030`, ADR-0092).
- Compatibility: unequal edits are now visible on the configured hub, while a
  distinct value-equal candidate is retained silently instead of replacing the
  live model and rerunning validators.

## [3.11.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.11.0` and keeps Python at full library parity: 340/340
conformance IDs covered.

### Changed

- Modeled component assignment returns before equality, retained-state,
  hinting, callback, or notification work after disposal (`DISP-014`,
  ADR-0091). The existing `FormVM.set_model` terminal guard satisfies the same
  contract.

## [3.10.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.10.0` and keeps Python at full library parity: 339/339
conformance IDs covered.

### Added

- The component baseline exposes its injected shared `hub` read-only.
- `_ComponentVMBase._own(...)` registers callables or `dispose()` resources for
  exactly-once LIFO terminal cleanup (`DISP-007..013`).

## [3.9.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.9.0` and keeps Python at full library parity: 332/332
conformance IDs covered.

### Added

- `ObservableList.replace_all(...)` snapshots iterable input and emits one
  Reset plus cardinality-dependent `Count` (`COL-040..047`).

## [3.8.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.8.0` and keeps Python at full library parity: 324/324
conformance IDs covered.

### Added

- `attach_many(...)` with consumer key selectors, stable fixpoint resolution,
  non-replacing deduplication, park/reject orphan policy, structured rejection
  results, and root-owned disposal cleanup (`HIER-023..030`).

## [3.7.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.7.0` and keeps Python at full library parity: 316/316
conformance IDs covered.

### Added

- Immutable-builder `reset_on_approved(...)` for declarative post-persist
  reset, including independent snapshots, revalidation, deterministic race
  semantics, and existing approval error routing (`FORM-024..029`).

## [3.6.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.6.0` and keeps Python at full library parity: 310/310
conformance IDs covered.

### Added

- `raise_can_execute_changed()` on `RelayCommand`, `RelayCommandOf`, and
  `AsyncRelayCommand`, including exact live, repeated, trigger-additive,
  in-flight, and post-dispose behavior (`CMD-014..019`).

## [3.5.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.5.0` and keeps Python at full library parity: 304/304
conformance IDs covered.

### Added

- Shared `VmCollectionProto` and selection-specific
  `SelectableVmCollectionProto` capabilities.
- Atomic identity-preserving `move(from_index, to_index)` with one move event
  and explicit cross-flavor bounds (`COL-032..039`).

## [3.4.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.4.0` and keeps Python at full library parity: 296/296
conformance IDs covered.

### Added

- Cross-cutting disposal conformance for lifecycle owners, commands, hubs,
  interaction owners, reactive helpers, and collection/projection helpers
  (`DISP-001..006`).
- A public disposal-surface inventory documenting completion, owned teardown,
  post-dispose behavior, and second-call behavior.

## [3.3.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.3.0` and keeps Python at full library parity: 290/290
conformance IDs covered.

### Added

- Protected-style `_notify_property_changed` for emitting one hub
  `PropertyChangedMessage` followed by one local property-change notification
  (`CVM-007..009`).

### Changed

- Component, modeled-component, composite, aggregate, and flagship Notes
  Showcase emission sites now use the shared dual-channel helper.

## [3.2.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.2.0` and keeps Python at full library parity: 287/287
conformance IDs covered.

### Added

- `TransactionalMessageHubProto` and the `with hub.batch():` context manager
  for nested, lossless FIFO transactions (`HUB-008..013`).
- Iterative re-entrant delivery, serialized concurrent producers, and a
  debug-only publish-cycle diagnostic that reports involved message types.

### Changed

- `NullMessageHub` executes transaction bodies while continuing to publish
  nothing.

## [3.1.0] — 2026-07-01

Implements `spec-v3.1.0` and keeps Python at full library parity: 281/281
conformance IDs covered.

### Added

- `RelayCommand` / `RelayCommandOf` disposed-state inertness (`CMD-013`).
- `TokenPagedComposition`, filtered/scored composite views, declarative
  `FormVM` validation, VM-backed modal presentation, hierarchical child-cache
  invalidation, and `DiscriminatorVM`.

### Changed

- Clarified serviced collection ownership and per-instance property-change
  surfaces in docs/spec comments.
- Pinned existing common options-factory behavior (`BLD-006`) and group-child
  non-selection behavior (`GRP-011`) in conformance coverage.

### Fixed

- Lifecycle operation entry now serializes the status read, in-flight claim, and
  first transient status write under the per-VM lock, preventing a racing
  `dispose()` from winning before `construct()`/`destruct()` enters its hook.
- `AsyncRelayCommand` is now inert after disposal and no longer emits
  `can_execute_changed` into a disposed Rx subject when an in-flight task
  completes after disposal.
- `TokenPagedComposition` skips in-flight load/refresh mutation and notifications
  if it is disposed before the fetch completes.

## [3.0.0] — source version of 2026-06-28, not tagged

The **v3 framework overhaul** — a breaking release that hardens the
lifecycle/dispose concurrency path and reconciles the public surface across
flavors. Implements `spec-v3.0.0`. See ADRs 0047–0058 and
`docs/audit/2026-06-27-vmx-merged-critique.md`.

### Added

- Positional-options construction for the common VMs — a `create(...)` classmethod
  taking keyword-only arguments alongside the unchanged fluent builders:
  `ComponentVM.create(...)`, `ComponentVMOf.create(...)`, `CompositeVM.create(...)`,
  `GroupVM.create(...)`. Delegates to the builder, so required-field validation
  (`BuilderValidationError`) and the resulting VM are identical to the fluent path
  (ADR-0055; VMX-020).
- `AsyncRelayCommand` — an additive async command that flows asyncio task
  cancellation into a long-running coroutine and adds a `cancel()` method, closing
  the cancellation gap the synchronous `RelayCommand` had. Cancellation is
  non-throwing to the caller by default with an opt-in throwing mode;
  fire-and-forget task faults route to an `errors` observable. `RelayCommand` is
  unchanged (ADR-0056; CMD-012; VMX-052).
- `FormVM` surfaces approve-path persister failures on a new `approve_errors`
  observable instead of swallowing them; `is_dirty` uses the model's own value
  equality and the default snapshot is a deep value-copy (`copy.deepcopy`), both
  injectable; `on_approved` is pinned to the persisted value (ADR-0048; FORM-015).

### Removed

- **BREAKING:** Removed the legacy v1.0.0 `RelayCommandOfT` /
  `RelayCommandOfTBuilder` identity aliases (ADR-0052; VMX-095, deferral recorded
  in ADR-0009). Use the canonical `RelayCommandOf` / `RelayCommandOfBuilder`.
- **BREAKING:** Removed the legacy `AggregateVMBuilder1..6` identity aliases
  (ADR-0052; VMX-081). The concrete builders are the canonical
  `AggregateVM1Builder..6Builder`.
- **BREAKING:** Removed `null_message_hub_of` from the top-level `vmx` export
  (ADR-0052; VMX-081). It remains available as `from vmx.services import null_message_hub_of` for the narrow-typing case; the package root now offers a
  single null hub, `NULL_MESSAGE_HUB`.

### Changed

- **BREAKING:** `HierarchicalVM.__init__` now requires explicit `hub` and
  `dispatcher` arguments (the silent `MessageHub()` / `RxDispatcher.immediate()`
  defaults are removed) so a tree node can no longer acquire an isolated hub
  (ADR-0052; VMX-080). The builder is unchanged — it already required
  `services(hub, dispatcher)` and still offers `with_default_services()`.
- **BREAKING:** `ConfirmationDecoratorCommand.execute()` (synchronous
  fire-and-forget) now surfaces a rejecting `confirm` delegate or a throwing inner
  command on a new `errors` observable instead of swallowing them; the awaitable
  `execute_async()` keeps its raise behavior (ADR-0049; CMDD-010).
  `ModeledCrudCommands` update/delete `can_execute` is now reactive to
  current-selection change so bound buttons refresh (ADR-0049; VMX-011).
- Relicensed from MIT to **Apache-2.0** (ADR-0043). Effective from this point
  forward; the already-published 2.6.1 artifact remains MIT-licensed.

### Fixed

- **Lifecycle/dispose concurrency cluster (ADR-0047):** status transitions are
  atomic and dispose-safe behind a per-VM guard; background lifecycle completions
  marshal their terminal emission onto the foreground dispatcher; a post-dispose
  `is_current` change is a silent no-op; and a throwing `on_construct`/`on_destruct`
  hook rolls `status` back to the prior settled state (LIFE-008, the new LIFE-014).

## [2.6.1] — 2026-06-17

### Documentation

- **python:** RELEASING URL-validation checklist + bootstrap tag-ordering gotcha + PyPI badge ([#24](https://github.com/thekaveh/VMx/issues/24)) ([cef3629](https://github.com/thekaveh/VMx/commit/cef3629d623e694350989754c225de1a9c27f909))

## [2.6.0] — 2026-06-13

Implements `spec-v2.6.0`. Adds two declarative selection hooks to the
composite builders, plus four ADRs capturing absorption-audit decisions.

### Added

- `CompositeVMBuilder[VM].current(selector)` — declarative initial-current
  selector (ADR-0042, COMP-025).
- `CompositeVMBuilder[VM].on_current_changed(callback)` — synchronous
  post-change selection callback (ADR-0042, COMP-026).
- Same hooks on the modeled `CompositeVMOfBuilder[M, VM]`.

### Documentation

- ADR-0039 — `INotifyPropertyChanging` not supported (teaching).
- ADR-0040 — `IProperty[T]` reactive backing-field not adopted (teaching).
- ADR-0041 — Single disposable lifecycle, no two-tier bags (teaching).
- ADR-0042 — `CompositeVMBuilder.current` + `on_current_changed` (behavior change).

## [2.5.0] — source version of 2026-06-10, not tagged

Implements `spec-v2.5.0` (ADR-0037).

### Fixed

- `FormVM.dispose()` is idempotent — a second call raised reactivex
  `DisposedException` (rxjs no-ops, C# guards).
- `CompositeVM.clear()` routes through the current-selection setter; the old
  current child no longer keeps `is_current == True` with no notification.
- `PagedComposition` subscribes `on_item_replaced`; `replace()` on the
  current page refreshes `items`.
- `ObservableList.clear()` emits `PropertyChanged("Count")` after `Reset`
  when the count changed (spec/21 §3.3).
- `GroupVM` construct/destruct iterate a snapshot so a child lifecycle hook
  that mutates the group cannot skip siblings.
- A background construct/destruct racing `dispose()` could resurrect the
  VM and publish post-dispose status messages; `DISPOSED` is now terminal
  in `_set_status` and the scheduled work (spec/02 invariant 3).
- `FormVM.approve_async` no longer raises `DisposedException` when
  `dispose()` runs during the persister await (mirrors the C# guard).
- `NotificationHub.dispose()` tolerates waiters whose event loop is
  already closed instead of raising and skipping the remaining waiters.
- `ObservableList.remove_at`/`replace` normalize negative indexes before
  emitting, so the event payload carries the spec-mandated
  index-before-removal instead of a raw `-1` (spec/21 §3.2; TS/C# raise
  on negative indexes by design). Out-of-range negatives raise
  `IndexError` instead of wrapping to a valid index.
- `FormVM`'s deny path is a no-op after `dispose()` (previously it
  reverted the model and re-published hub messages on a disposed form;
  same guard added in C# and TS). `approve_async()` on a disposed form
  is likewise a full no-op — the persister is no longer invoked.
- `ObservableList.insert` emits the actual insertion index: in-range
  negatives normalize and out-of-range indexes clamp per stdlib
  `list.insert` semantics, instead of the raw argument leaking into the
  `ItemAdded` payload (spec/21 §3.2). The same normalization applies to
  `ServicedObservableCollection.insert`, `CompositeVM.insert`, and
  `GroupVM.insert` (catalogued vs the C#/TS fail-fast contracts in
  ADR-0009).
- `FormVM`'s `on_approved` now emits the value that was actually
  persisted rather than the live model (parity with C#'s captured
  payload under a racing `set_model`).
- `NotificationHub` emits pending snapshots inside the lock (ordering +
  dispose-race discipline, mirroring C#).
- Post-2.4.0 maintenance backfill: `AggregateVM1..6` dispose ordering
  (LIFE-013) and aggregates walk/dispose drift.
- `FormVM.builder()` raised `TypeError` on every call (subscripted
  instantiation of a frozen+slots dataclass); it was the only builder
  entrypoint no test had ever exercised.
- `SearchableState.can_search()` returned `False` when the first item was
  a legal `None` value (sentinel conflation; C#/TS were unaffected).
- `ConfirmationDecoratorCommand`'s fire-and-forget done-callback raised
  `CancelledError` into the event loop when the task was cancelled.
- `fluent.confirm()` now types its callback as
  `Callable[[], Awaitable[bool]]`, matching the constructor contract it
  forwards to (a sync callback previously passed mypy and failed at
  `await`).

### Added

- `FORM-014` conformance coverage: a disposed `FormVM` is inert — approve
  never invokes the persister, deny does not revert (ADR-0038; pins the
  guards shipped earlier in this release).

- `HierarchicalVM.reparent_child` rejects self- and ancestor-reparenting
  with `ValueError` instead of silently corrupting the tree (HIER-018).

- `NotificationHub.dispose()` — resolves in-flight waiters with `PENDING`,
  completes `pending`, refuses new enqueues, idempotent (NOTIF-017).

- The `Dispatcher` protocol is exported from the top-level `vmx` package
  (parity with TS `IDispatcher` / C# `IDispatcher`).

- Idempotent `dispose()` on `DecoratorCommand` and
  `ConfirmationDecoratorCommand` (teardown symmetry with the C#
  IDisposable surface; the decorators own no subscriptions).

## [2.4.0] — 2026-06-02

Implements spec v2.4.0 — umbrella publication-readiness + Swift flavor
sibling + example-app theming scenario contract + test-coverage backfill
(ADR-0036). Purely additive at the surface level; no behaviour changes
to existing Python APIs.

### Added

- **ThemeVM scenario contract** (example apps): the v2.4.0
  `spec-v2.4.0` cycle defines a normative shape for example-app
  theming (`ThemeModel` + `ThemeVM : ComponentVMOf[ThemeModel]` +
  per-framework `ThemeAdapter`) built from the existing core
  primitives (`ComponentVMOf[M]`, `DerivedProperty[T]`, `RelayCommand`,
  `MessageHub`). No new core types are introduced; the contract is
  implemented by the Textual Notes-Showcase flagship under
  `examples/python/textual/notes_showcase/`. See
  `spec/proposals/2026-06-02-theme-vm-scenario.md` + ADR-0036 §2.C.

### Fixed

- **Aggregate parametric test coverage backfill.** The
  `AggregateVM1..6` test suite was expanded with parametric
  per-arity cases for construction, destruction, modeled-hint
  propagation, and dispose-cascade ordering — bringing aggregate-family
  line coverage to **100%** across all six arities. Existing
  Notes-Showcase edge cases (filter / search / paging interaction,
  capability-aware action-bar gating) gained dedicated tests in the
  same pass. No production code changed; tests only.

### Conformance

- 5 new IDs (`THEME-001..005`); running total goes from 227 to **232**.
  The Python flavor implements `THEME-001..005` as part of the Textual
  Notes-Showcase flagship's conformance suite (the contract is
  scenario-level, not a core library addition).

### Min spec version

- 2.4.0 (previously 2.3.0).

## [2.3.0] — 2026-05-31

Implements spec v2.3.0 — builder pattern audit follow-through (ADR-0035).
Purely additive at the surface level. One behaviour change brings
`CompositeVMBuilder` and `GroupVMBuilder` into compliance with the
existing spec §3 contract (see Fixed below); callers that were relying
on the previously-lazy validation were already buggy.

### Added

- **`FormVMBuilder`** (`vmx.forms`) — fluent immutable builder for
  `FormVM` with `.initial(...)` and `.persister(...)` required, and
  optional `.hub(...)`, `.strict(bool)`, `.snapshotter(...)`. Validates
  at `build()`. Conformance: `FORM-011..013`. See ADR-0035 §FV1/FV2.
- **`HierarchicalVMBuilder`** (`vmx.hierarchical`) — fluent immutable
  builder for `HierarchicalVM` with `.model(...)`,
  `.children_factory(...)`, `.services(hub, dispatcher)` required, and
  optional `.name(...)`, `.hint(...)`, `.eager_children(bool)`. Adds
  `.with_default_services()` Wither for opt-in implicit defaults.
  Validates at `build()`. Conformance: `HIER-015..017`. See ADR-0035
  §H1/H2/H3.
- **`with_null_services()`** Wither extension on `ComponentVMBuilder`
  (and friends) — chainable convenience that wires
  `NULL_MESSAGE_HUB` + `NULL_DISPATCHER` in one call, for parity with
  the C# `WithNullServices()` extension. See ADR-0035 §SV1.
- **Typed-arity DerivedProperty factories** — `DerivedProperty.from_one`
  through `DerivedProperty.from_five` with per-source type inference;
  `DerivedProperty.from_many` retained as alias of the existing
  `from_sources(...)` for arbitrary-N consumers. See ADR-0035 §DP2.

### Fixed

- `CompositeVMBuilder.build()` and `GroupVMBuilder.build()` now raise
  `BuilderValidationError` when `children` is unset, matching the
  spec/10 §3 contract and the TypeScript flavor's existing behaviour.
  Previously the Python flavor silently accepted a missing `children`
  factory and raised later at `on_construct`. See ADR-0035 §CP1/GR2.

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

- **`HierarchicalVM`** (`vmx.hierarchical`) — first-class recursive tree VM with
  lazy/eager child loading, depth-first construction, materialized path,
  parent-change and structural-change hub messages. `TreeStructureChangedMessage`
  new type. (ADR-0028; HIER-001..014)
- **`DialogService`** + **`NullDialogService`** (`vmx.dialogs`) — host-side
  contract for modal interactions (file pick, confirm prompt, severity-tagged
  notify) distinct from `INotificationHub`. (ADR-0029; DIA-001..008)
- **`FormVM`** (`vmx.forms`) — snapshot/revert edit lifecycle (ORM-agnostic).
  `deny_command`, `approve_command`, `on_approved` event, optional strict mode.
  `FormRevertedMessage` new type. (ADR-0030; FORM-001..010)
- **`NotificationVM`** + **`ConfirmationVM`** (`vmx.notifications`) — render-side
  VMs with auto-dismiss (60s/300s default), opacity decay, dismiss/approve/reject
  commands. (ADR-0031; NOTIF-011..016)
- **`ServicedObservableCollection`** (`vmx.collections`) — observable collection
  with hub publication. (ADR-0024; COL-001..004)
- **`ObservableList`** (`vmx.collections`) — granular per-mutation events
  (item_added/removed/replaced/reset) with batch suppression. (ADR-0026;
  COL-005..009, COL-023)
- **`ObservableDictionary`** (`vmx.collections`) — composite-key observable
  dictionary with observable keys1/keys2 views and hub publication. (ADR-0025;
  COL-010..015, COL-022)
- **`PagedComposition`** (`vmx.collections`) — paging decorator over any
  composition implementing `Pageable`. (ADR-0023; COL-016..021)
- **`Filterable`** + **`Pageable`** (`vmx.capabilities`) — two new capability
  protocols. (ADR-0022, ADR-0023; CAP-021, CAP-022)
- **Fluent command helpers** (`vmx.commands`) — `confirm(…)`, `precede_with`,
  `succeed_with`, `wrap_with` extension helpers over commands. (ADR-0027;
  CMD-008..011)
- **`property_value_changed_messages_for`** helper (`vmx.messages`) —
  function that filters `PropertyChangedMessage` events for a given
  sender + property name and returns an observable stream of the
  property's value snapshots. (ADR-0032; informative)
- **Conformance**: 67 new IDs (total 219).

### Fixed

- `CompositeVM.__setitem__` now clears `current` to None when the
  replaced slot held the current selection, mirroring `_remove_at`.
  Previously `_current` would silently dangle on the removed child.
- `AggregateVM1.._on_construct` now disposes the previous slot
  instance before invoking the factory on Reconstruct, so the old
  VM's hub subscriptions and command Subjects are released instead of
  lingering until the hub itself is disposed. (Parity with the C# fix.)
- `NotificationHub.resolve()` now schedules `future.set_result` via
  `loop.call_soon_threadsafe`, making `resolve()` safe to call from a
  thread other than the future's owning event loop (`asyncio.Future`
  itself is not thread-safe).
- `CompositeCommand.dispose()` no longer iterates a permanently-empty
  `_subscriptions` list (dead state). The merged `can_execute_changed`
  observable is lazy; subscribers' own disposables tear down the
  merged chain when they unsubscribe.
- `SearchableState.search_term` setter no longer pushes the new value
  through the debounce/recompute pipeline when it equals the current
  value (spec wording: "emission on a new value").
- `SearchableState.can_search` now uses `next(iter(...), None) is not None`
  instead of `any(True for _ in ...)`, materialising one element
  instead of the entire iterable.
- `DecoratorCommand.execute` now wraps the inner `execute` call in
  try/finally so the `post_execute` callback always runs — a "busy"
  flag set in `pre_execute` no longer gets stuck when the inner
  command raises.

### Changed

- `DerivedProperty`, `SearchableState`, and `ExpandableState` `dispose()`
  methods now call `.dispose()` after `.on_completed()` on each Subject,
  matching the project-wide pattern in `MessageHub` and `RelayCommand`.
- `properties.derived._apply` uses `cast()` instead of
  `assert isinstance(values, tuple)` so the runtime guard is not
  stripped by `python -O`.

## [2.0.0] — 2026-05-25

Implements spec v2.0.0 — capability micro-interfaces, derived properties,
search/filter, expand/collapse, modeled-CRUD commands, null-object services,
opt-in notifications sub-package, and a localization hook.

### Added

- **Capabilities** (`vmx.capabilities`): 20 opt-in micro-interfaces —
  `ISelectable`, `IDeselectable`, `ISelectionTogglable`, `IExpandable`,
  `ICollapsible`, `IExpansionTogglable`, `ISearchable`, `IClosable`,
  `IApprovable`, `ICancelable`, `INewCreatable`, `IDeletable`,
  `IUpdatable`, `ISavable`, `ICurrentDeletable`, `ICurrentUpdatable`,
  `IManagable`, `IConstructable`, `IDestructable`, `IReconstructable`
  (see `src/vmx/capabilities/`).
- **Helpers** (`vmx.capabilities`): `SearchableState[TItem]` (debounced
  filter), `ExpandableState` (expand/collapse + observable change).
- **Derived properties** (`vmx.properties`): `DerivedProperty[TValue]` +
  `from_sources(*sources, transform)` factory for N-source computed values
  with `distinct_until_changed` + optional write-back.
- **Commands**: `ConfirmationDecoratorCommand` + the abstract
  `DecoratorCommand` base, `make_confirm` helper,
  `ModeledCrudCommands[M, VM]` for the CRUD trio
  (create / update_current / delete_current) on modeled composites.
- **Null-object services** (per ADR-0017): `NullMessageHub`, `NullDispatcher`,
  `NullLocalizer`, plus `NullNotificationHub` (in the notifications package).
- **Localization** (`vmx.localization`): `ILocalizer` Protocol and
  `NullLocalizer` (identity translator) — the only opinionated localizer
  shipped in core.
- **Notifications sub-package** (`vmx.notifications`, opt-in): `Notification`,
  `NotificationType`, `NotificationReaction`, `INotificationHub` +
  `NotificationHub` reference impl + `NullNotificationHub`.
- **Tree utilities**: `walk_expanded(root)` — variant of `walk` that only
  descends into expanded composites (uses the new `IExpandable` capability).
- **Conformance**: 77 new IDs (`CAP-NNN`, `DPROP-NNN`, `NOTIF-NNN`,
  `LOC-NNN`, `COMP-014..024`, `GRP-007..010`) — total now 152 IDs.

### Internal

- `vmx.builders._validation.require_field` / `require_services` return
  narrowed values for tighter mypy --strict downstream typing.
- Dispose paths across `Modeled*` / `Searchable*` / `Expandable*` /
  `Derived*` are guarded with `_disposed` for idempotence.

### Notes

- The legacy aliases `RelayCommandOfT` / `RelayCommandOfTBuilder` and
  `AggregateVMBuilder1..5` continue to ship in v2.0.0; their removal has
  been deferred to **vmx v3.0.0** (next major). See ADR-0009.

## [1.2.0] — source version of 2026-05-23, not tagged

### Added

- `RelayCommandOf` and `RelayCommandOfBuilder` are now the canonical names for
  the parameterised command + builder pair, matching the TypeScript flavor's
  `RelayCommandOf` / `RelayCommandOfBuilder`.
- `AggregateVM1Builder` through `AggregateVM5Builder` are now the canonical
  builder names for the aggregate VMs, matching the TypeScript flavor's
  `AggregateVMNBuilder` shape.

### Deprecated

- `RelayCommandOfT` and `RelayCommandOfTBuilder` remain as identity aliases for
  backward compatibility. Removal deferred to **vmx v3.0.0** (was originally
  targeted for v2.0.0; see v2.0.0 Notes and ADR-0009).
- `AggregateVMBuilder1` through `AggregateVMBuilder5` remain as identity aliases
  for backward compatibility. Removal deferred to **vmx v3.0.0** (was originally
  targeted for v2.0.0; see v2.0.0 Notes and ADR-0009).

### Internal

- Per-suppression rationale comments added at every `# type: ignore` in
  `vmx.forwarding.composite` and `vmx.components.builders` (10 + 2 sites).
- `vmx.builders._validation` now declares parameters as `object | None` instead
  of `Any`, with a module docstring explaining why a Hub/Dispatcher Protocol is
  intentionally not used.
- `vmx.components.base` empty B027-silenced override hooks now carry an inline
  reason in their `noqa` comment.

## [1.1.0] — source version of 2026-05-23, not tagged

### Added

- Implements spec-v1.1.0 on top of the v1.0.0 surface.
- `CompositeVM` / `CompositeVMOf` / `GroupVM`: new `.auto_construct_on_add(bool)` builder option. When `True`, a child added after the container reaches `Constructed` is automatically constructed before the `CollectionChanged(Add)` event fires.
- `CompositeVM` / `CompositeVMOf` / `GroupVM`: new `batch_update()` method returns a context manager / disposable that suppresses per-mutation `CollectionChanged` events. The outermost handle disposal emits a single `CollectionChanged(Reset)` event iff any mutations occurred during the batch.
- New `vmx.tree` module with `walk(root)` (DFS pre-order generator) and `find(root, predicate)` (short-circuiting first-match).
- New conformance IDs: COMP-012, COMP-013, GRP-005, GRP-006, UTIL-001, UTIL-002, UTIL-003 (75/75 catalog coverage).
- Top-level `vmx.collections` module hosting the canonical `CollectionChangedEvent` (unified across composites and groups).
- Top-level `vmx` re-exports for the most-used types (`from vmx import ComponentVMOf, MessageHub, RxDispatcher, walk, find`).

### Fixed

- `GroupVM.dispose()` now cascades depth-first, matching the spec's LIFE-013 contract and the C# behavior.
- `CompositeVM` factory children now emit `CollectionChanged(Add)` events (previously silent), matching C#.
- Removed a stale "scaffolding state / Phase 3" docstring from `vmx/__init__.py`.

## [1.0.0] — 2026-05-23

### Added

- Full implementation of spec-v1.0.0:
  - Lifecycle: `ConstructionStatus` IntEnum + `StatusTransitionError` + JSON-fixture-backed transition validator
  - Messages: `Message`/`TypedMessage` Protocols + `PropertyChangedMessage` + `ConstructionStatusChangedMessage` frozen dataclasses
  - Services: `MessageHub` (Subject-backed hot stream with per-subscription exception isolation) + `Dispatcher` Protocol + `RxDispatcher` (with `immediate()` and `asyncio(loop)` factories)
  - Commands: `RelayCommand` + `RelayCommandOfT[T]` with reactive triggers and immutable frozen-dataclass builders; Execute is gated on can_execute
  - Components: `ComponentVM`, `ComponentVMOf[M]`, `ReadonlyComponentVMOf[M]` with full lifecycle, modeled hint, 5 built-in commands, async variants
  - Composites: `CompositeVM[VM]` + `CompositeVMOf[M, VM]` with selection contract, MutableSequence + Observable[CollectionChangedEvent], async-selection dispatch
  - Groups: `GroupVM[VM]` (children-as-peers; no Current; retains SelectCommand/DeselectCommand)
  - Aggregates: `AggregateVM1`..`AggregateVM5` fixed-arity tuples
  - Forwarding: `ForwardingComponentVM[M]` + `ForwardingCompositeVM[VM]` decorators
  - Background option dispatches construct/destruct on `Dispatcher.background` scheduler
- 68 conformance tests covering LIFE-001..013, HUB-001..007, PROP-001..004, CMD-001..007, CVM-001..006, COMP-001..011, GRP-001..004, AGG-001..005, FWD-001..003, BLD-001..004, THR-001..004 — all pass.
- 376+ unit tests across all modules — all pass.
- Python 3.10–3.13 supported.
- `mypy --strict` clean across the entire `src/vmx/` tree.
- Examples: `examples/python/hello_vmx/` (console) and `examples/python/tk_todo_app/` (tkinter MVVM).
- Getting-started tutorial at `docs/getting-started/python.md`.
