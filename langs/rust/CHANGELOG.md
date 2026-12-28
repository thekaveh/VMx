# Changelog — VMx (Rust)

All notable changes to the Rust flavor of VMx are documented here. The format
is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this
project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.37.0] — unreleased source version

0.37.0 is the first `vmx-rs` release on crates.io. Versions 0.1.0 to 0.36.0
were not published to a registry, so this package also contains the changes in
the 0.1.0 to 0.36.0 sections below. It implements spec 3.30.0. The version
moves past 0.36.0 because 0.37.0 removes public API
([CONTRIBUTING §2.8](https://github.com/thekaveh/VMx/blob/main/CONTRIBUTING.md#28-public-api-baselines)).

### Added

- Conformance tests `DPROP-021` and `DISC-011`: the order of a nested change of `value_changes()` and `active_key_changes()`, and the disposal behavior of Rust, are pinned (ADR-0509, #3262). The library is unchanged.

- Conformance test `COMP-071`: a composite, modeled or not, calls its children factory once per committed population (ADR-0505, #1896). No source change.

- Conformance test `NOTIF-028`: a duplicate post of a pending notification joins the first waiter (ADR-0499, #1775). No behavior change.

- Conformance test `DISC-010`: the modal calls of the discriminator emit only key changes, the stream does not replay, and disposal completes it once (ADR-0498, #1774). No source change.

- Conformance test `AGG-010`: a `construct()` after `destruct()` disposes the slot instances it replaces (lazy slots) (ADR-0493, #1766). No source change.

- Conformance test `COL-102` for a failed token-pager load or refresh that a later run superseded (ADR-0476, #3152). No source change: Rust already sent the failure to the command of the superseded run.

- Conformance test `EXP-011` for a change that an `expansion_changes()` subscriber makes during a delivery (ADR-0474, #3150). No source change: Rust already delivered the changes in order.

- Conformance test `HUB-018` for a hub that a subscriber disposes during a delivery (ADR-0473, #3153). No source change: Rust already delivered the current message first.

- `UTIL-007` conformance test: `TreeNodeRef::try_children_nodes` is the tree child accessor, which lists the children that `walk`, `find` and `walk_expanded` visit below one node. Its signature and results do not change (spec/13 §2.1, ADR-0464, #1653).

- `DerivedProperty` gains `values()`, a stream that replays the current value to each new subscriber and then delivers each later value. Each value arrives after its `value_changes()` emission, in the order in which the property stored it, also when a subscriber changes a source during a delivery. The stream completes on `dispose()`, and a later subscriber receives completion only (spec/15 §4.3, ADR-0450, #364). It is a replaying view of the `value_changes()` stream. A subscriber that changes the value several times while it handles its replayed value receives only the last of those values. `DPROP-018` to `DPROP-020` conformance tests cover it.

- `TokenPagedComposition::restore(items, next_token)` installs saved items and their token without a call to the loader, and `reset()` returns to the never-loaded state. Both supersede a load or refresh in flight and publish the steps of a replacing refresh, and neither changes a disposed pager. With `with_cleanup_item`, the pager owns the restored items (spec/21 §6.2, ADR-0454, `COL-099`..`COL-101`, #1624). A call that cannot wait for another thread's commit, because the wait would close a wait-for cycle, commits at once and is not discarded.

- Conformance test `AGG-009` for an aggregate slot that refuses a registered member (ADR-0407, #2588).

- Conformance test `LIFE-025` for member registration refusals (ADR-0403, #2587).

- Conformance tests `DPROP-015` to `DPROP-017` for failing transforms and sources, and for equality (ADR-0358, #374).

- Conformance test `COL-098` for a failing `ChangeSet.Pending` or `SelectionSet.Changed` subscriber, which does not stop the others (ADR-0398, #2783).

- `HIER-052` and `UTIL-005` conformance tests: a tree node can also be a composite's child and `Current` in the other flavors, and `walk` yields a node once per path. Rust keeps its refusal: `CompositeVm::add` of a node that has a tree parent returns `Err(VmxError::InconsistentParent)`, and the node keeps its tree parent (ADR-0401, ADR-0009 §2.46, #1960).

- `UTIL-006` conformance test: `walk`, `find` and `walk_expanded` read the children of a view-model that is not a container from its `TreeNode::try_children_nodes`, its tree-children hook, and a view-model without one is a leaf (spec/13 §2, ADR-0402, #1612).

- Conformance test `NOTIF-027` for a notification post from synchronous code (ADR-0406, #1857).

- `CVM-017` tests the existing model equality.

- `HierarchicalVm::materialized_subtree()` returns the node and its materialized descendants in pre-order, as a new list on each call. It calls no children factory, constructs no node and publishes no message, and a disposed descendant stays in the list. `is_children_materialized()` is unchanged apart from its doc comment, which now states that it reports whether a node holds a child cache. The `HIER-050` and `HIER-051` conformance tests cover both reads (spec/18 §4.1, ADR-0337).

- `AsyncResourceVm::with_initial_value(name, hint, hub, dispatcher, loader, initial_value, retention, cleanup)` constructs a resource that starts in `Ready` with the seed, without a load and without a notification, so a view-model that already holds a value needs no fallback field. The seed is an accepted value: a discard-mode reload releases it when the reload starts, a retained reload keeps it through `Loading` and `Error`, and `reset` or disposal releases it through the cleanup callback exactly once. The `ARES-018` and `ARES-019` conformance tests cover it (spec/23 §3, §8, §9).

- `observe_property(source, property_name, get)` and `observe_property_with(source, property_name, get, equal)` return a `PropertyValueObservable`, a typed stream of one view-model property. Each subscription reads the property and emits its current value before `subscribe` returns, then emits each changed value; a notification of another name reads nothing. `subscribe` and `subscribe_with_completion` return a `PropertyValueSubscription` that detaches on `dispose()` and on drop. Disposal of the source completes each subscription, and a subscription made after disposal completes at once. The `CVM-014` to `CVM-016` conformance tests cover it (spec/05 §2.4, ADR-0335).

- `FormVm` gains `is_approving()`, which is true from an admitted approval until its settlement and false after disposal, and `try_approve()`, which runs the same approval as `approve()` and returns `Ok(true)` when this call's persister completed and its commit was applied. It returns `Ok(false)` when the call is refused, when disposal suppressed the commit, when a reset that commits during the approval supersedes it, and for a nested call, which is queued for the outermost update (ADR-0009). The `FORM-051` and `FORM-052` conformance tests cover them (spec/20 §5.3, ADR-0334, #365).

- `FilteredCompositeVm` has `move_first_visible()` and `move_last_visible()`, which select the first and the last visible item, and a settable `wrap` (`wrap()` and `set_wrap(bool)`, default `false`). With `wrap` on, next on the last visible item selects the first, and previous on the first selects the last; without it both moves clamp at the ends, as before. All four moves go through the path that `set_current` uses, so `changed()` fires once per effective change and never for `set_wrap`. A disposed view ignores the moves. The `COMP-062` to `COMP-065` conformance tests cover it (spec/06 §9, ADR-0333, #620).

- Relay and async commands take an optional reason that explains why they are blocked. `RelayCommand::with_blocked_reason`, `RelayCommandOf::with_blocked_reason`, `AsyncRelayCommand::with_blocked_reason` and the `blocked_reason` builder steps set a function that returns the text, or `None`. While it returns `Some`, `can_execute` is `false` and `blocked_reason()` returns the text. A disposed or in-flight command reports no reason. The `Command` and `CommandOf<T>` traits gain a provided `blocked_reason` method that returns `None`, so existing implementers compile unchanged; `with_parameter` does not forward the reason yet. The `CMD-027` and `CMD-028` conformance tests cover it (spec/04 §5.1, ADR-0330, #616).

- Decorators and composites forward the blocked reason. `DecoratorCommand` and `ConfirmationDecoratorCommand` return their inner command's reason, and a disposed one returns none. `CompositeCommand` returns no reason while any child can execute, and otherwise the first child's reason in child order. The `CMDD-021` and `CMDD-022` conformance tests cover it (spec/04 §8.1 to §8.3, ADR-0331, #2552).

- `RelayCommandOf::with_parameter(parameter)` returns a `RelayCommand` that runs the parameterized command with the value `parameter` returns at call time, so every wrapper accepts it. Its predicate and action read the value on each call, and disposing the result leaves the parameterized command usable. The `CMD-026` conformance test covers it (spec/04 §9.5, ADR-0329, #1842).

- `SelectionSet<TKey>` is a keyed multi-selection beside `Current`, with `add`, `remove`, `toggle`, `add_range`, `replace`, `retain`, `clear`, `contains`, `items` (in selection order) and `count`. `changed()` is a hot `ValueStream<Vec<K>>` that emits the new items once per effective operation and nothing when an operation changes nothing; a change made during delivery reaches every subscriber in order. `dispose` empties the set without emitting and completes `changed()`. The helper is `Send + Sync`, publishes nothing on a message hub and never changes `Current` or `IsCurrent` (spec/21 §11, ADR-0324, `COL-095`..`COL-097`, #1643).

- `MessageHub::subscribe_sender(sender_id, handler)` subscribes to one sender's messages through a sender-keyed route, so a send runs only that sender's keyed handlers. `subscribe_value` subscribes through it, so its handler no longer runs for other senders' messages. Keyed and unkeyed subscribers of one delivery run in no fixed order (spec/03 §3.6), and `subscribe` is unchanged. The `HUB-016` and `HUB-017` conformance tests cover the route (spec/03 §3.7, ADR-0323, #1635).

- `COL-094` conformance tests: a failed token-page fetch through each command, through `load_more`, `load_next` and `refresh`, changes nothing and publishes nothing; a panicking loader resumes on the blocking caller; a failed fetch supersedes an operation in flight (ADR-0321, #1894).

- `NotificationVm::without_expiry(notification, hub, scheduler)` builds a notification that never auto-dismisses. It arms no lifespan timer and no decay tick, so `with_tick_interval` arms none either. Its `remaining_time_ms()` stays at the 60 000 ms lifespan and its `opacity()` at `1.0` at every read, also after the notification is resolved or the VM is disposed. The `NOTIF-026` conformance test covers it (spec/16 §6, ADR-0320, #1640).

- The `DIA-014` and `DIA-015` conformance tests cover the modal dismissal signal (ADR-0319, #1638). Rust adds no API: `ModalVm::completion().map` is its form, and it runs inside `dismiss`, once, after the result is stored.

- `MessageHub::with_development_diagnostics(bool)` turns the development drain bound on or off per hub in any build; `MessageHub::new()` keeps the `debug_assertions` default (ADR-0317, #2502).

- `NotificationVm` and `ConfirmationVm` have `lifespan_ms()`, `property_changes()` and `with_tick_interval(interval_ms)`. `property_changes()` is a hot `ValueStream<&'static str>` of the changed property names: the first resolution sends `"is_resolved"`, `"remaining_time_ms"` and `"opacity"`, each decay tick sends `"remaining_time_ms"` and `"opacity"`, and disposal completes it. `with_tick_interval` starts the decay tick, and its default `0` sends no ticks (spec/16 §6, #1859).

- `FormVm::error_map_changes()` returns a hot `ValueStream<BTreeMap<String, String>>` that sends the committed error map once per effective change of the errors, in the same publication scope as the `errors_changed` hub message. `FormVm::approve_error_stream()` returns a `CommandErrorStream` that delivers each approval persister failure as the original `VmxError`, as `ApproveErrors` does in the other flavors (spec/20 §2, ADR-0315, #1858). `error_map()` is the Rust name for the spec's `Errors` map.

- `ReadOnlyObservableList::new` is public, so a consumer can wrap an `ObservableList` it owns in a read-only view (spec/21 §3.7, ADR-0313, `COL-093`, #1861). The view reads through to the list and stays attached to it, so create one view per list.

- `ChangeSet<TKey>` collects keyed marks, `mark_added`, `mark_changed` and `mark_removed`, that coalesce per key until `take` returns them as a `ChangeSetDiff` with `added`, `changed` and `removed` lists in the set's order, and empties the set. A mark made after `take` belongs to the next take. `pending()` is a hot `ValueStream<()>` that emits when a mark makes the empty set non-empty, so a host can schedule one flush. `dispose` clears the set and completes `pending()`. The set is standalone and publishes nothing on a message hub (ADR-0309, spec 21 §10, `COL-088`..`COL-092`, #1658).

- `PagedComposition` has four page commands: `move_to_first_page_command`, `move_to_previous_page_command`, `move_to_next_page_command` and `move_to_last_page_command`. Each returns a relay command, built on its first read and cached. The first and previous commands are enabled when `current_page_index > 0`, and the next and last commands when `current_page_index < page_count - 1`. They follow the pager's own `current_page_index` and `page_count` notifications through a private hub, never the hub passed to `with_hub`. `dispose` disposes the commands read so far, and a command read after dispose is inert. The `COL-087` test checks that a shrinking `set_source` clamps the index and publishes the refresh notifications; Rust adds no `refresh` method (ADR-0308, spec 21 §5.1, §5.2 and §5.6, `COL-086`, `COL-087`, #1628).

- `FilteredCompositeVm::refresh` has a `COMP-061` conformance test: a predicate that reads a flag outside the source sees the new flag only after `refresh`, which reruns the predicate, reconciles `current` by the cursor policy and sends one `changed()` notification. The method already existed; this adds the test (ADR-0307, spec 06 §9, #1631).

- `FilteredCompositeVm` orders its visible items with an optional comparer that returns `std::cmp::Ordering`. `with_order(compare)` sets one at construction and returns the view, so no existing constructor changes; `set_order(compare)` replaces it and `clear_order()` removes it. Each setter reconciles `current`, which the ordering does not change, and sends one `changed()` notification. Items that compare equal keep source order. On a scored view the order is descending score, then the comparer, then source order (ADR-0306, spec 06 §9, `COMP-059`, `COMP-060`, #2564).

- `FilteredCompositeVm` is an observed paging source. `visible_changed()` sends one `()` after each projection recompute, after `current` is reconciled and before `changed`; a cursor move alone sends nothing. `PagedComposition::from_filtered` and `from_filtered_with_hub` page the view's visible items and follow that stream, and the pager never reads or changes a `current` item. After the view is disposed, the pager keeps its last visible items (ADR-0305, spec 06 §9, spec 21 §5.5, `COL-084`, `COL-085`, #1629).

- `ObservableList::collection_changed` and `ReadOnlyObservableList::collection_changed` return the list's collection-change stream, under the name the sibling collection types use. It sends one `CollectionChangedMessage` for each effective change, after the granular event and before `Count`, and one `Reset` at the outermost batch exit; a no-op sends nothing. A list needs no hub to use it (ADR-0304, spec 21 §3.2, `COL-082`, `COL-083`, #1632).

- `AsyncResourceVm::reset` returns a loaded, failed or loading resource to `Idle` and releases its value through the cleanup callback once. It adds no command, and a reset from `Idle` or after disposal does nothing (ADR-0303, spec 23 §4 and §5, `ARES-016`, `ARES-017`, #1622).

- `AsyncResourceVm::refresh_async` loads from `Idle` and reloads from `Loading`, `Ready` or `Error`; `AsyncResourceVm::ensure_loaded_async` loads from `Idle`, retries from `Error`, and starts nothing in `Loading` or `Ready`. Neither adds a command, and both reject a disposed resource (ADR-0302, spec 23 §4, `ARES-014`, `ARES-015`).

- `TokenPagedComposition::with_cleanup_item` takes an optional callback that releases each item the pager displaces, does not commit, or holds at disposal, once each. A panicking callback skips no later item (ADR-0301, spec 21 §6.2, `COL-079`..`COL-081`, #1627).

- `AsyncResourceVm::with_hint` constructs a resource with a static hint, as the other flavors' constructors do (ADR-0296, #1589).

- `CMD-024` conformance test: a raising predicate makes `CanExecute` return `false` (ADR-0293).

- `COL-078` conformance test (ADR-0287, #2310). Rust already published no `Reset` for an empty page.

- `EXP-009` conformance test: a failing change subscriber does not stop the expansion command triggers (ADR-0275).

- `NOTIF-022` conformance test: a failing `Pending` subscriber drops no snapshot (ADR-0274).

- `DPROP-014` conformance test: a Rust `DerivedProperty` always has a value; `from_one` computes it at construction (ADR-0272, #1767).

- `CMDD-020` conformance test: a `CompositeCommand` stops at a child whose `Execute` throws (ADR-0269).

- `HIER-053` and `ARES-022` conformance tests: a `HierarchicalVm` node and an `AsyncResourceVm` report `ViewModelType::Component` (ADR-0465, #1654). No source change: Rust already reported it.

- `ARES-021` conformance test: a `reset` whose cleanup callback starts a load publishes one `state` change, the load's own (ADR-0410, #2747). No source change: Rust already published only while the reset was the latest change.

- `HUB-014` conformance test: the development drain bound reports a publish cycle (ADR-0268).

- `ForwardingCompositeVm` implements `TreeNode`. `walk`, `find` and
  `walk_expanded` cross a forwarding composite into the composite it wraps, and
  a container of forwarding composites walks too (ADR-0207, #2312).

- `own_member` on `ReadonlyComponentVm`, `ForwardingComponentVm`,
  `ForwardingCompositeVm`, `AsyncResourceVm` and `HierarchicalVm`; `own` on
  `AggregateVm1` and `AggregateVm2`; and `background_errors` on
  `ForwardingComponentVm` and `AsyncResourceVm` (#1955). The nine non-aggregate
  view-model families emit their baseline members and `VmNode` impl from one
  crate-internal macro, `impl_component_family!`. Five families (`ComponentVm`,
  `CompositeVm`, `GroupVm`, `ModeledCompositeVm` and `AsyncResourceVm`) write
  their own `own_member` or `background_errors` with their contract docs. The
  aggregates keep their existing macros. The tests are in
  `tests/conformance/baseline_members.rs`.

- `HierarchicalVm` exposes the component baseline (ADR-0259, #1853):
  `is_constructed`, `select`, `can_select`, `deselect`, `can_deselect`,
  `is_current`, `background_errors`, and the commands `select_command`,
  `deselect_command`, `select_next_command`, `select_previous_command` and
  `reconstruct_command`. `reconstruct_command` runs the eager child cascade. A
  `CompositeVm` selection now sets the node's `VmNode::is_current`. The tests are
  in `tests/conformance/hierarchical.rs`.

- `HIER-045` conformance tests (ADR-0258, #1919). An eager `HierarchicalVm`
  skips a disposed child in `construct()`, and the live sibling is constructed.
  Rust already behaved this way, so the test passes with no source change.

- `ARES-013` conformance tests (ADR-0228, #671). A discard-mode retry
  cancelled from a value-less `Error` restores that `Error`.

- `AGG-008` conformance tests (ADR-0224, ADR-0226, #1324). They cover the
  #1324 fix under Fixed.

- `COL-072`, `FWD-006` and `CMDD-019` conformance tests (ADR-0220, ADR-0221,
  ADR-0222). `CMDD-019` covers the #1459 change below. Rust already met
  `COL-072` and `FWD-006`: each subscriber runs inside `catch_unwind`, and the
  forwarding decorators' `notify_property_changed` already called the wrapped
  VM's helper.

- `COL-074` conformance tests (ADR-0251, #1917). After the stored copy shrinks
  through `set_source`, each of the four page moves lands on a page in range,
  and `current_page_index` stays in `[0, max(0, page_count - 1)]`. Rust already
  met the rule: `set_source` clamps the index on every write, so no Rust code
  changed.

- `NOTIF-021` conformance tests (ADR-0257, #1875). The expiry timeline holds with a
  panicking Pending subscriber or hub resolve: the clock advance returns, the
  notification resolves, and the `Post` waiter completes. The tests do not isolate
  which catch contains the panic. No Rust code changed.

- `DelayedTask`: a disposable helper that holds at most one delayed action on
  an injected scheduler. `schedule` replaces a pending action and restarts its
  delay, `cancel` stops it, `is_pending()` reports it, and disposal cancels it
  (ADR-0219, spec/11 §6.3, `DLY-001`..`DLY-005`, #670).

- The `Scheduler` trait, `ScheduledAction`, `SystemScheduler` and
  `VirtualTimeScheduler` (ADR-0219, spec/11 §6.1, #670).

- `SearchableState::with_debounce` and `SearchableState::with_scheduler`
  (#1261).

- `NotificationVm::with_scheduler` and `ConfirmationVm::with_scheduler` take an
  injected scheduler, as in the other flavors (ADR-0219, spec/16 §6, #1265).

- `RelayCommand::error_stream()` returns the command's `CommandErrorStream`. A
  built-in reconstruct command publishes a failed `reconstruct()` on it, once per
  failed `execute`. Other relay commands publish nothing, and the stream completes
  when the command is disposed (ADR-0263, spec/05 §5, #1920, `CVM-012`).

- `RelayCommandOf::<T>::builder()` with `task`, `predicate` and additive `trigger`
  steps. `dispose()` on `RelayCommand` and `RelayCommandOf` releases the trigger
  subscriptions, and `CommandOf<T>` gains a defaulted `can_execute_changed()` hub
  (#1604).

- `ModeledCompositeVm` forwards the `CompositeVm` membership, selection,
  expansion, command and lifecycle operations, implements `VmCollection` and
  `SelectableVmCollection`, and adds `as_composite()` for the filter, pager and
  forwarding decorator constructors (#1603).

- `CompositeVmBuilder`, `ModeledCompositeVmBuilder` and `GroupVmBuilder` gain
  `on_construct` and `on_destruct` steps; both composite builders gain
  `on_current_changed`; `HierarchicalVmBuilder` gains `name` (#2561).

- `ComponentVmOptions::new`, `CompositeVmOptions::new` and `GroupVmOptions::new`
  take only the required fields (#2562).

- `AsyncResourceCleanup<T>` names the cleanup type of `AsyncResourceVm::with_options`
  (#2562).

- `delegate_vm_node!` implements `VmNode`, `PartialEq` and `Eq` for wrapper view-models by forwarding to one field (ADR-0297, #1606).

- `trigger_when(hub, filter)` on `RelayCommandBuilder`, `AsyncRelayCommandBuilder` and
  `RelayCommandOfBuilder` adds a trigger that raises only for the messages the filter admits.
  `RelayCommand`, `CompositeCommand`, `DecoratorCommand` and `ConfirmationDecoratorCommand`
  gain inherent `can_execute()` and `execute()`, so a `use vmx::Command` that only those
  calls need now warns as unused (#2512).

- `ComponentVm::replace_model` and `ForwardingComponentVm::replace_model` set the model and
  return the model it replaced when the assignment took effect (#2513).

- `FormVm::reset(initial)` replaces the model and the snapshot together, revalidates and
  never persists, so a form whose target changes starts a new dirty baseline without being
  rebuilt. It always commits, publishes the model message once and no `FormReverted`
  message, and a reset that commits while an approval is in flight supersedes that
  approval's post-persist commit (spec 3.30.0 §5.6, #617, `FORM-047` to `FORM-050`).

- `ExpandableState::set_expanded(expanded)` sets the expansion from a `bool`: `true` behaves as `expand()` and `false` as `collapse()`. A call with the current value changes nothing, and a call after `dispose()` does nothing. The `EXP-010` conformance test covers it (spec/05 §8, ADR-0339).

- `ARES-020` conformance test for the value-or accessor (ADR-0362, #378). No source change.

- `ChoiceState<T>` holds one value among a fixed list, for a segmented control or a group of option cards. `select(value)` changes `current()` and emits it on `current_changed()`, `select_command()` selects its parameter, and `options()` gives one `ChoiceOption<T>` for each value, with its label, its state and its place beside the current value. `with_initial`, `with_label` and `with_enabled` set the initial value, the labels and the values that can be selected. The helper publishes nothing on a hub; its owner forwards `current_changed()`. `CHOICE-001` to `CHOICE-005` cover it (spec/14 §5, ADR-0449, #2181).

- `reconcile(&items, item_key, child_key, create, update)` on `CompositeVm`, `GroupVm`, `ModeledCompositeVm` and `ForwardingCompositeVm` makes the children equal a snapshot of items, matched by key: it removes the children without an item, moves and updates the known ones, and creates the new ones. One batch covers all changes, so the collection publishes one `Reset`, or nothing when its members and their order stay. A kept child keeps its instance and `current`. Each removed child is destructed when it is Constructed, and then disposed, after the `Reset`. Duplicate keys, a disposed collection and a nested reconcile are refused before any change. `COMP-067` to `COMP-069` cover it (spec/06 §4.5, ADR-0451, #578).

- `KeyedCompositeVm<K, T, D>` wraps a `CompositeVm` that opens one child per key: a tab, a mode or a selected kind. `open(key, create)` selects the child of a key, or creates, adds, constructs and selects a new one. With `KeyedRetention::DisposeInactive`, the default of the enum, the previous child is then removed, destructed when it is Constructed, and disposed; `RetainAll` keeps it. A failed create or construct keeps the previous child. `get_by_key(&key)` and `active_key()` read the keys, and `close(&key)` ends a child. A child that leaves in another way, also through `as_composite()`, loses its key and is not disposed. A reconstruct selects the active key again. `KEYED-001` to `KEYED-005` cover it (spec/06 §10, ADR-0452, #618).

- `AsyncRelayCommand::when_idle()` returns an `AsyncValue<()>` that resolves when the execution in flight has settled: its action has ended, `is_executing()` is false and the completion `can_execute_changed` message was sent. It replaces a poll of `is_executing()` before a restart or a disposal: call `cancel()`, wait for `when_idle()`, then `dispose()`. The handle carries no failure and no panic of the action, and it is already resolved on an idle or disposed idle command. Each call returns a handle of its own (spec/04 §10.7, ADR-0468, `CMD-029`, `CMD-030`, #1617).

- `NOTIF-025` conformance test: a `NotificationVm` decay tick raises `RemainingTime`, then `Opacity`, and no tick interval raises no tick change (ADR-0316, #1859).

### Changed

- **Breaking:** an observer of a settled status cannot start the next transition from inside the delivery. While `Constructed` or `Destructed` is delivered, a `construct()`, `destruct()` or `reconstruct()` on the delivering thread returns `VmxError::InvalidLifecycleTransition`, unless it repeats the settled operation. A call from another thread waits until the transition has ended, and the state it then finds decides it; a wait that would close a wait-for cycle returns that error too. `reconstruct()` of a container, a hierarchy node or a component with members lets no other lifecycle call start between its two phases (spec 02 §2.4 and §5, ADR-0487, `LIFE-026`, #3162).

- The `HIER-011` conformance tests also check the removal of a node that is not a child (ADR-0497, #1773). No source change.

- **Breaking:** a tree attach refuses a node that a container holds, and the node keeps its container. `HierarchicalVm::add_child` and `reparent_child` return `VmxError::InconsistentParent`, a children factory that returns such a node fails with `VmxError::InvalidArgument`, and `attach_many` rejects it with `AttachmentFailed`. Before, the attach returned `Ok` and the node could no longer be selected in its container (ADR-0470, #2981).

- Internal: `runtime.rs` is split into per-area modules (errors, lifecycle, messages, services, tree, membership, child walks, component core), the crate root re-exports each public item by name instead of a glob, the `FormVm` engine types moved to `forms/engine.rs`, the notification view-models to `notification_vms.rs` and `Localizer` to `localization.rs`. Public paths are unchanged (#1950).

- Conformance tests `COMP-066` and `GRP-019` for a deferred batch `Reset` that fails after a failed operation (ADR-0408, #2592). Rust already re-raises the deferred publication's panic after the transaction window closes; no source change.

- `FilteredCompositeVm::visible()` returns the projection of the last recompute, so a predicate or score input change shows only after `refresh()` or `refresh_scores()`, and `visible()` and `current()` always agree, as `COMP-061` requires. A source membership change still shows at once. Before, `visible()` re-ran the predicate on every read (#1631, #2742).

- `DecoratorCommand` now propagates the inner command's failure when the post-action also fails (spec 04 §8.4, `CMDD-023`).

- Container membership checks use an identity index (#2503).

- (breaking) A property change allocates no name strings in Rust (ADR-0322, #2501). The sender name is shared: `sender_name` is `Arc<str>` (was `String`) on `PropertyChangedMessage`, `CollectionChangedMessage`, `ConstructionStatusChangedMessage`, `TreeStructureChangedMessage`, `FormRevertedMessage` and `Message::Custom`, so every message from one view model shares one `Arc`. `property_name` is `Cow<'static, str>` (was `String`) on `PropertyChangedMessage` and `CollectionChangedMessage`. `notify_property_changed` takes `impl Into<Cow<'static, str>>` (was `impl Into<String>`) on the view models and aggregates. The source breaks: `message.sender_name == "x"` no longer compiles (use `&*message.sender_name == "x"`); a `notify_property_changed` argument that is a non-`'static` `&str` no longer compiles (pass a `String`); and binding `sender_name` as a `String` no longer compiles (use `.to_string()`). Building a message with `"x".into()` or `"x".to_string()` still compiles, and `.name()` still returns `String`. A literal property name is borrowed, so it allocates nothing.

- (breaking) Token pager loaders return `VmxResult<(Vec<T>, Option<Token>)>`; `refresh()`, `load_next()` and `load_more()` return `VmxResult<()>` (#1894). A failed fetch changes nothing and reaches the caller: `execute()` sends it to `error_stream()` once, `execute_async()` joins it, and `refresh()`, `load_next()` and `load_more()` return it. A loader panic resumes on the caller of `refresh()` and `load_next()` (ADR-0321, `COL-094`). The constructors `with_loader`, `with_loader_and_hub` and `with_auto_construct_loader` take the new loader type.

- A deny's `FormReverted` now names the form's component name, as its model message does; it named every form `"FormVm"` before. A `FormVmBuilder` form is still named `FormVm`.

- The Cargo `homepage` names the documentation site,
  `https://thekaveh.github.io/VMx/`, instead of the repository, and the crate
  README links its guide pages on the site (#1870). `repository` and
  `documentation` are unchanged.

- A trigger emission of `RelayCommand` now names the sender `RelayCommand`, as a raise does (was `RelayCommandBuilder`). `RelayCommand` and `RelayCommandOf` share one internal core, and the `can_execute_changed` message is built in one function (#1932).

- `COMP-057`: a disposed composite or group refuses membership changes (ADR-0285, #1800).

- Structural calls send the receiver's `TreeStructureChangedMessage` before the moved child's `Parent` message, so a change made by a `Parent` subscriber is published after the call's own structure message (ADR-0284, `HIER-049`, #1908). Counts and values are unchanged.

- Document that the caller owns `TokenPagedComposition` items; the pager never disposes them (ADR-0273, `COL-077`). No behavior change.

- `VmxError::ContainerRollback` displays as `lifecycle operation failed: {original}; lifecycle compensation also failed: {compensation}`, the text of Swift's `ContainerRollbackError` (#2384).
  The old text named a container change, which was wrong for a token-paged load or
  refresh (ADR-0261). The variant and its fields do not change.

- Internal: the auto-construct token pager shares its build path with the other
  pagers, and each serviced collection has a test for its sender name (#1954).

- `HierarchicalVm::destruct` and `HierarchicalVm::reconstruct` are inherent methods
  that return `VmxResult<()>`, a `#[must_use]` type. They shadow the `Destructable`
  and `Reconstructable` trait methods, which discarded results (ADR-0259, #1853).
  Source that calls `node.destruct();` or `node.reconstruct();` with a unit result
  now warns, and fails under `-D warnings`. Source that uses the call as a unit
  value, such as a unit function's tail expression or a closure that returns `()`,
  no longer compiles. Migrate by propagating the result with `?`, or by discarding it
  with `let _ = node.destruct();`. Calls through the trait, such as
  `Destructable::destruct(&node)`, keep their old signature.

- `SearchableState` now debounces term changes. A term change sends its
  `filtered` message after the debounce, 1 second by default, on the
  scheduler's thread. A zero debounce keeps the immediate message. `search()`
  and source-change messages stay immediate (ADR-0219, spec/06 §8, #1261).

- `NotificationVm::new`/`with_hub` and `ConfirmationVm::new`/`with_hub` use
  `SystemScheduler`, so a notification built with them now expires in real
  time (#1265). A notification VM stops its clock when it observes a hub
  resolution, not at the next read (ADR-0197).

- `CMD-021` disposal step and `NOTIF-023` conformance tests (#1847).

- **Breaking:** `ModeledCrudCommands` and its confirmation helper require `VM: PartialEq`. A confirmed Update or Delete runs only on the item that was current when the prompt opened; a selection change while the prompt is open skips the action (ADR-0283, `COMP-056`, #1906).

- `ObservableMultiDictionary::clear` on an empty dictionary no longer publishes a `Reset` (ADR-0292, #1781).

- Built-in commands refresh from a VM-local status trigger instead of a hub subscription, so a view-model adds no hub subscriber for its commands (ADR-0294, #1608). Each command still notifies once per status change, and now also inside a hub batch and on a null hub. `MessageHub::subscriber_count_for_testing` is a `test-seams` item only.

- The rustdoc of nine consuming `with_*` methods states that they change only
  the returned handle (#2562).

- `AggregateVm1` to `AggregateVm6` constructors and inherent impls come from one internal
  macro; the public API is unchanged (#1952, ADR-0295).

- `CompositeVm` and `GroupVm` no longer send a hub `PropertyChanged("Count")`
  after a membership change. They send only the `CollectionChangedMessage`, as
  the other flavors do; read `len()` after the change. `ObservableList::with_hub`
  still sends both messages (ADR-0298, #2505).

- `ComponentVm` reads the model with fewer clones: an equal assignment clones once, a changed
  model clones at most once without a callback or hinter, and `modeled_hint()` clones nothing
  without a hinter. The hinter no longer runs on an equal assignment (#2513).

- Built-in commands and the relay commands' eligibility hubs are created on first read, so a
  view-model that never reads them builds no command set and no hub (#2504).

- `DISP-015` conformance tests (#1839).

- Disposing an `AsyncRelayCommand` now sends one `can_execute_changed` message
  once the command is inert, so a bound control shows the disabled state (spec/04
  §10.2, ADR-0311, `CMD-025`, #1849).

- Internal: the three lifecycle transition paths share the transition start and the post-disposal refusal (#1951).

- The hub drain reuses one subscriber snapshot until a subscriber is added or removed, instead of copying the list for every message (#2499).

- A token pager's commit wait that would close a wait-for cycle is refused
  (ADR-0260 §2, rules 2 and 4; #1923). `load_more()`, `load_next()` and
  `refresh()` then return without appending: the refused commit drops the page
  that the loader returned, including an ad-hoc loader's page from `load_more()`.
  The continuation token is not written, so the next load requests the same
  page. A `load_next()` or `refresh()` whose worker join is refused returns before
  its page is stored, and the worker's own commit may still store the page later.

- **Breaking:** Getters of private change channels return subscribe-only handles, so a caller can subscribe but can no longer `send` on or `dispose` a channel that the type owns (ADR-0399, #1846). The new `MessageStream` wraps a `MessageHub` (`subscribe`, `subscribe_with_completion`, `record`), and the new `ReadOnlyValueStream<T>` wraps a `ValueStream<T>` (`value`, `subscribe`, `subscribe_with_completion`); each converts from the writable type with `From`. Getters that returned `MessageHub` now return `MessageStream`: `can_execute_changed()` on `RelayCommand`, `RelayCommandOf<T>` and `AsyncRelayCommand`, the deprecated `errors()` on `AsyncRelayCommand` and `ConfirmationDecoratorCommand`, `collection_changed()` on `ObservableList`, `ReadOnlyObservableList`, `ServicedObservableCollection`, `KeyedServicedObservableCollection`, `ObservableMultiDictionary`, `CompositeVm`, `ModeledCompositeVm` and `GroupVm`, `DerivedProperty::value_changed()`, `ExpandableState::expanded_changed()`, the deprecated `FormVm::errors_changed()` and `FormVm::approve_errors()`, `SearchableState::filtered_changed()`, `DiscriminatorVm::active_changed()` and `NotificationHub::pending_changed()`. Getters that returned `ValueStream<T>` now return `ReadOnlyValueStream<T>`: `DerivedProperty::value_changes()`, `ExpandableState::expansion_changes()`, `FilteredCompositeVm::changed()` and `visible_changed()`, `FormVm::error_map_changes()`, `DiscriminatorVm::active_key_changes()`, `TreeSelection::current_changed()`, `pending_stream()` on `NotificationHub` and `NullNotificationHub`, `property_changes()` on `NotificationVm` and `ConfirmationVm`, `SelectionSet::changed()` and `ChangeSet::pending()`. The trait methods `Command::can_execute_changed`, `CommandOf<T>::can_execute_changed` and `NotificationHubApi::pending_stream` change the same way. The `trigger` and `trigger_when` steps of the three command builders take `impl Into<MessageStream>`, and `DerivedProperty::from_one` to `from_five`, `from_sources` and `from_sources_with_write_back` take `impl Into<ReadOnlyValueStream<S>>` sources, so a `MessageHub`, a `ValueStream` or a returned handle is accepted. The `hub()` getters still return the shared `MessageHub`.

- `FileFilter::extensions` holds wildcard patterns such as `*.rs`, as in the
  other flavors. An empty list means no restriction (ADR-0444).

- `CompositeVm::replace` and `GroupVm::replace` publish `Remove`, then `Add`, at the replaced index instead of one `Replace` (spec/06 §4, ADR-0496, #1770, `COMP-070`).

### Deprecated

- `FilteredCursorPolicy::PreserveIfVisible` is deprecated: it behaves exactly like `Clear`, so use `Clear`. `COMP-033` now covers all three policies (ADR-0443, #1764).

- `FormVm::errors_changed()` and `FormVm::approve_errors()` are deprecated since 0.37.0. The first carries no map and the second only the error text. Both still send. Use `error_map_changes()` and `approve_error_stream()` (ADR-0315, #1858).

### Removed

- `NotificationVm::advance_by_ms` and `ConfirmationVm::advance_by_ms`. Advance
  a `VirtualTimeScheduler` instead (ADR-0219, #1265).

### Fixed

- Adding a view-model to a container refuses an owner that sits under one of its members. Before, the add checked only the container parents, so the owner cycle through the member was accepted. The refusal comes before any change (spec 02 §7.1, ADR-0510, `LIFE-027`, #3259).

- Two owners on two threads no longer both register one member. `own_member` holds the member's ownership claim, and returns `VmxError::OwnershipTransactionInProgress` when another ownership transaction holds it. The members of an owner that is dropped without `dispose()` are free again, so another owner or a container can take them. Before, such a member stayed owned for the life of the process (spec/02 §7.1, ADR-0403, `LIFE-025`, #2985).

- A subscription of `observe_property` delivers one value at a time and no older value after a newer one when the property changes on more than one thread, and its last value equals the property when no notification is in progress. Before, it could deliver an older value last, or call the handler on two threads at once. A change that a subscriber makes is delivered after the value that it handles (spec 05 §2.4 rule 8, ADR-0478, #3025).

- `FilteredCompositeVm::set_order` keeps the previous comparer, the visible items and the current item when the new comparer panics. The panic still resumes on the caller. Before, the view kept the new comparer, so a later `refresh()` panicked again (spec/06 §9, ADR-0477, `COMP-059`, #3149).

- A fixed aggregate slot refuses a view model that another view model registered with `own_member`, with `VmxError::InconsistentParent`, before it changes any slot. A refused population, a panicking slot factory, and a refused or panicking `ModeledCompositeVm` projection no longer dispose such a member: the candidate cleanup skips it (spec 08 §2, ADR-0407, `AGG-009`, #2588).

- A composite, a group and a hierarchical node refuse a view model that another view model registered with `own_member`, before they change anything. An add, insert or replace on a composite or group, `HierarchicalVm::add_child` and `reparent_child`, and a children factory that returns such a view model fail with `VmxError::InvalidArgument`; `attach_many` rejects the item as `AttachmentFailed`. Before, the view model got a second owner. The owner-cycle check of `own_member` now also goes up through a hierarchical parent, so it returns `VmxError::OwnershipCycle` for every ancestor of the registering node (ADR-0236 §2.1, #2146).

- `own_member` returns `VmxError::InconsistentParent` for a view model that has a composite, group or aggregate parent, or that another view model registered, and `VmxError::OwnershipCycle` for an owner above the registering view model, so an ancestor member no longer forms a strong reference cycle; a refused call registers nothing. Each member records its owner until the owner takes its members for disposal (spec 02 §7.1, ADR-0403, `LIFE-025`, #2587).

- The shared child-transition helper joins a child construct that another
  thread started after the walk read the status, as it joins a raced destruct.
  A `ComponentVm` leaf walk or an aggregate construct no longer fails with
  `InvalidLifecycleTransition { from: Constructing }` in that window (spec/02
  §6, ADR-0227 §5, #2293).

- A hook, current selector or current-changed callback that captured its own view-model kept it alive after `dispose()`. Disposal now releases them, and a closure set after disposal is dropped (ADR-0289, #1605).

- A slot factory of `AggregateVm1` to `AggregateVm6` that panics during `construct()` or `reconstruct()`, and a `ModeledCompositeVm` projector that panics during `construct()`, dispose the fresh candidates that nobody owns before the panic resumes. Before, their `on_dispose` hooks and `own()` cleanups never ran (ADR-0288, #2317).

- A `CompositeVMOf` population that the attach step refuses before any child construct starts now disposes its unowned candidates (#2299, ADR-0286, `COMP-058`).

- A modeled leaf's setter prepares the hint, commits `Model` and `ModeledHint` together, then notifies. A failing hinter changes nothing, and a nested assignment supersedes the outer hint notification and callback (ADR-0282, `CVM-013`, #1879).

- Batch attachment: a structural root that gains a parent hands its parked items to the new structural root, and a resent parked instance is reported once (ADR-0281, `HIER-047`, `HIER-048`, #1880).

- A cross-thread notification-hub `Post`, `Resolve` or `Dispose` wait joins the wait-for graph. A cyclic wait is refused and returns at once; its snapshot is delivered later, in order (ADR-0280, `NOTIF-024`, #1877).

- `AsyncResourceVm::state` and `value` run `T::clone` with no machine lock held, so a `Clone`
  may read the VM (#1925). Each value is kept behind a private handle, and the reads copy the
  handle under the lock. `AsyncResourceVm<Cell<u32>>` stays `Send` and `Sync`.

- A `CompositeVm` whose destruct hook fails keeps the destruct clear: after the rollback to
  `Constructed`, `current()` is `None`, as spec/06 §5 and the other flavors require. The clear
  now runs before the hook (ADR-0173, #2340).

- `ObservableDictionary` and `ObservableMultiDictionary` store each key behind an `Arc`. A write
  made while a lookup holds its key snapshot copies handles, so it runs no key `Clone` under
  the dictionary lock, and a `Clone` that reads the dictionary no longer deadlocks (#2321).

- A structural call on a group or composite made during that container's own
  publication is refused with `OwnershipTransactionInProgress` before it changes
  anything. Every structural mutator holds the membership transaction through
  its publication, and a batch's outermost `Reset` is sent under the transaction,
  or after the open one ends (ADR-0264, ADR-0266, #1915, GRP-018, COMP-055).

- The `TokenPagedComposition` rustdoc of `load_next()` and `refresh()` states
  that a failed load or refresh is discarded outside a reentrant context, until
  #1894 decides the route (ADR-0261, #2290). No behavior changes.

- With async selection, a delivered `CompositeVm` selection whose publication
  fails (a deferred dispose that fails) reports the error on
  `background_errors()`, once. Before, the delivery dropped it, although the
  synchronous path returns it to the caller (ADR-0200 §2.1, #2298).

- `ObservableMultiDictionary::add` and `insert` deliver their Add before they
  drop the key snapshots that the write displaced (spec/21 §2.5, #1295,
  #2303). Before, a key whose `Drop` panicked during that drop lost the Add:
  the change was applied, but neither the local stream nor the hub received it.

- `TokenPagedComposition::with_auto_construct_loader`: a load or refresh whose
  auto-construct fails destructs the items it constructed, in reverse order, and
  returns the construct failure through `execute()` and `execute_async()` (spec/21
  §6.2, ADR-0261, #1907, `COL-075`). A failed compensation returns
  `VmxError::ContainerRollback`. Before, the page was committed and the error was
  dropped. `load_next()` and `refresh()` still discard the failure until #1894
  decides their route. A page item that is `Disposed` now fails the load too, as it
  already does in Python (`StatusTransitionError`).

- `walk()`, `walk_expanded()`, `find()`, `HierarchicalVm::depth()` and
  `HierarchicalVm::path()` no longer recurse once per tree level. A tree deeper
  than the thread's stack no longer overflows it. Walk order, the timing of
  child reads and the factory error rule (ADR-0170) are unchanged (spec/13,
  #1912).

- A `CompositeVm` or `GroupVm` whose construct hook's dispose is deferred now
  calls its children factory once, and `construct()` returns
  `Err(VmxError::Disposed)`, the disposing error, for a dispose deferred by a
  membership transaction or, for a composite, by a current publication. Before,
  a composite's deferred population was skipped and `construct()` returned
  `Ok(())`, and a group's membership deferral returned
  `Err(VmxError::OwnershipTransactionInProgress)`. Only an admitted dispose
  supersedes the construct hook, as in the other flavors (ADR-0252, #1805,
  `LIFE-015`).

- `HierarchicalVm::invalidate_subtree()` no longer recurses once per tree level,
  so a deep materialized chain no longer overflows the thread's stack. Every
  materialized descendant is still invalidated, in the same order. Each node now
  holds a weak link to its tree root (ADR-0247, #1912). An attach, move or
  detach restamps the moved subtree in O(materialized subtree). A cycle check
  costs O(1) while the stored tree roots are live, and a released root is found
  through the parent links (ADR-0248, ADR-0249).

- `select_command()` and `deselect_command()` re-raise `can_execute_changed` when the VM's
  current flag or its parent link changes. A select, a move of `Current`, or a
  container add or remove used to leave a bound control with a stale `can_execute()`
  until the next lifecycle transition (ADR-0242, #1755, `CVM-011`).

- An `ObservableList` batch no longer loses a change, or its `Count` change,
  when another thread's batch closes at the same moment. The batch depth, dirty
  flag and last announced item count now change under one lock. The closing
  `Reset` reaches the local stream and the hub, and an empty batch publishes
  nothing. `CompositeVm` and `GroupVm` inherit the fix (spec/06 §4.1,
  spec/21 §3.5, #1924). The regression tests are
  `observable_list_batch_threading.rs`.

- An `ObservableList` change that commits just before another thread opens a
  batch now gets its `Count` notification when that batch closes. The batch
  close compares the length with the last announced count, not with the count
  at its open. `CompositeVm` and `GroupVm` inherit the fix (spec/21 §3.3,
  §3.5, #2308).

- A container destruct (`CompositeVm`, `GroupVm`, and `AggregateVm1` to
  `AggregateVm6`) joins a child destruct that another thread started after the
  walk read the status, instead of failing and rolling back to `Constructed`.
  The shared child-transition helper, which the `ComponentVm` leaf walk also
  uses, joins it the same way (ADR-0227, ADR-0218 rule 6, spec/02 §6, #1569).
  When the joined destruct is still running when the walk registers its join,
  and then fails, the call returns `Ok`, the container rolls back to
  `Constructed`, and `background_errors()` reports the failure. When the walk
  learns of a failure before its call returns, the call returns the settle
  error. A refusal from the inline dispose cascade is not joined and keeps its
  error. A walk that waits on a child no longer loses the child's failure when
  the walk ends during the check (ADR-0227 §2.8). The regression tests are
  `destruct_start_race.rs`.

- `ObservableList::remove_at` and `ObservableList::replace` publish a committed
  change before they drop the displaced snapshot, as `push`, `insert` and
  `remove` do. This completes #1295 for these two methods. An item whose `Drop`
  panics no longer suppresses the local and hub notifications of `remove_at`
  or `replace`. The panic still reaches the caller (spec/21 §2.5, #1926). The
  regression tests are the two `..._with_a_reader_snapshot` tests in
  `drop_panic_publication.rs`.

- `PagedComposition` paging and source calls are inert after `dispose()`, as in
  the other flavors. `set_page_size`, the page-index writes and move calls,
  `set_source`, `push` and `remove_at` no longer change the page state after
  disposal, and `remove_at` returns `None`. Before, they changed the state
  silently, and the `COL-031` test pinned that (ADR-0254, ADR-0214 rule 1,
  spec/21 §5.6, #1783).

- A child-transition walk that would wait on itself now fails with
  `VmxError::OwnershipCycle` and starts no child. That covers a walk that lists
  its own component, a walk whose child's walk waits back on it, and a container
  whose member's walk lists the container. Before, the walk joined the child and
  every component on the cycle stayed `Constructing` until one was disposed. The
  walking component rolls back, and the others settle (ADR-0255, spec/02 §6.1,
  `LIFE-023`, `LIFE-024`, #1962).

- `VmxError::OwnershipCycle` has a new `Display` text: "the operation would
  create an ownership or walk cycle". The old text described only ownership
  cycles. The variant is otherwise unchanged; no variant is added (ADR-0255).

- The Rust serviced collections' mutations, the token pager's commit and
  dispose waits, its `load_next()` and `refresh()` joins, and a hierarchy's
  children materialization now join the wait-for graph (ADR-0260, spec/03
  §4.1), so a wait cycle through them no longer hangs. A refused serviced
  mutation commits and queues its change for the delivering thread. A refused
  pager commit is discarded. A refused join returns without waiting for its
  worker. A refused `try_children()` returns the overlap error, and `children()`
  panics with it (#1923).

- A batch attach that races a dispose of the structural root no longer leaves
  an item parked on the disposed root. `dispose()` takes the parked items after
  the node's status changes. `attach_many` keeps an item pending only while the
  root is live, checking under the parked-items lock. A refused item is reported
  as an `AttachmentFailed` rejection. Before, the item stayed parked, and the
  disposed root kept strong handles to it (spec/18 §7.1, `HIER-041`, #2325).

- A refused `AggregateVm1` to `AggregateVm6` `construct()` or `reconstruct()`
  now disposes each fresh lazy-slot candidate that nobody owns (ADR-0224,
  ADR-0226, spec/08 §2 and §4, #1324). Before, the ownership preflight
  returned its error and left those candidates live. The cleanup skips a
  candidate that has a parent, that another ownership claim holds, or that is
  an owner on the aggregate's ancestor chain, and it disposes each identity
  once. An eager slot keeps its value. The preflight error still propagates.

- A `HierarchicalVm` node builds one command set. Before, each node also built
  a second command set for its inner component, with a hub subscription that no
  API could reach, so a tree of N nodes built 2N command sets (#2328). No public
  behavior changes. The regression test is
  `a_node_subscribes_to_its_hub_only_for_its_own_commands` in `hierarchical.rs`.

- Dropping the root of a deep `HierarchicalVm` chain no longer overflows the
  stack. Before, each node dropped its children inside its own drop, so a
  chain of N levels recursed N times, and a 10,000-level chain aborted the
  process (#2204). The drop now moves the children onto a work list. No public
  behavior changes. The regression test is
  `deep_chain_root_drop_does_not_overflow_the_stack` in
  `langs/rust/tests/deep_tree.rs`.

- `ModeledCompositeVm` attaches its children once when two first constructs
  overlap (#2287). The second overlapping construct fails at once with
  `InvalidLifecycleTransition` from `Constructing`, and the projector runs
  once. The construct hook now runs before the children are projected and
  constructed, as `CompositeVm` does (spec/06 §5, ADR-0204). Before, it ran
  after them.

- A builder's population (`CompositeVmBuilder` and `GroupVmBuilder`) rolls its
  earlier children back in reverse order when a later child's construct fails,
  as spec chapter 06 §4.2 requires (#2418). Before, the earlier children stayed
  attached. A foreign `dispose()` during that population now waits for the
  membership boundary, as it does for the other populations. In a builder's
  first construct, the children's construct hooks run inside the population,
  so:

  - a hook that adds, inserts, removes or selects in that container fails with
    `VmxError::OwnershipTransactionInProgress` (#2418), and the change is not
    made;
  - background children can start concurrently;
  - an already-`Disposed` child in the factory result fails the construct with
    `InvalidLifecycleTransition` from `Disposed`, as in the other flavors.

- The item `T::clone` of `ObservableList::get`, `ReadOnlyObservableList::get`,
  the `get` and `to_vec` of `ServicedObservableCollection` and
  `KeyedServicedObservableCollection`, and `PagedComposition::current_page` runs
  with no owner lock held. Before, a `Clone` that read its own collection or
  pager, or that waited for another thread to write a collection, deadlocked,
  because the read cloned under the lock (#1925). The three collections store
  each item behind an `Arc`, so a write that copies a snapshot copies pointers
  and runs no user `Clone` under the lock. `ObservableList::remove` and
  `remove_at` copy the removed item after the lock is released. A panic from
  that copy still publishes the removal before it reaches the caller. In that
  case no item event is sent, and the collection messages are. The item event's
  payload is also made after the lock is released. `ObservableList::replace`
  copies the new item before the replacement is committed, as it did before, so
  a panic from that copy publishes nothing: the list keeps its items, and no
  message is sent. The old item is copied after the replacement is published. A
  panic from that copy still publishes the replacement before it reaches the
  caller, and no `item_replaced` event is sent. A key view that discards a
  removed key does not copy it. `PagedComposition` keeps one lock per item,
  which keeps `Send` and `Sync` for a `Send`-only item, so a `current_page`
  clone still runs with that item's lock held. The regression tests are
  `read_clone_outside_lock.rs`.

  Documented residuals of #1925, not fixed. The claims that a `Clone`
  deadlocks are derived from the code and were not probed, unless a test below
  says otherwise:

  - `PagedComposition::remove_at` copies the removed item with `T::clone` under
    the item's lock when a page read holds it. That copy runs after the removal
    is published, so a panic reaches the caller after the publication. A removal
    waits for a clone of the same item that is still running, and waits for no
    other item (tested by `paged_remove_at_waits_for_no_other_items_clone`). A
    `Clone` of the removed item that calls `current_page` on the same pager
    returns, because the item has left the source (probed by
    `paged_remove_at_clone_of_the_removed_item_may_read_the_pager`). A `Clone`
    that removes its own item while a page read holds it deadlocks (derived from
    the code, not probed). `current_page` has the same limit for its own item.
  - `CompositeVm` and `GroupVm` membership: under the membership gate, a child's
    `Clone` runs in the rollback of a detach or a replace, which copies the
    child back into the collection. `CompositeVm` also copies the selected child
    under the gate in `commit_locked`, which runs for `select`, `set_current`,
    `select_component`, asynchronous selection, and the construct walk's
    selector result (`assign_selector_result`). The selector result copies its
    argument under the gate as well. Every other copy runs with no gate held:
    `add`, `insert`, `add_range` and `replace` copy their argument before the
    gate, `remove` and `clear` copy no child, and `remove_at`, `replace` and
    `dispose` copy the children they return or dispose after the gate is
    released. `CompositeVm::current()` copies the current child under the
    `current` mutex, not the gate. A `Clone` that calls `current()` on the same
    composite may deadlock (derived from the code, not probed).
  - `AsyncResourceVm`: the value is cloned with `T::clone` under the machine lock
    by the start of a load (the stable baseline, and the previous value under
    `RetainPrevious`), by the `Ok` completion of a load, by the error completion
    under `RetainPrevious`, by the rollback of a panicked loader, and by the
    cancellation restore. A `Clone` that calls back into the VM on one of those
    paths, for example `resource_status()`, may deadlock (derived from the code,
    not probed). The rustdoc of the type lists these paths.
    They are documented limits.

- A built-in reconstruct command no longer drops a failure of its `reconstruct()`.
  The component, composite, group, aggregate and hierarchical node commands
  publish the failure on the command's `error_stream()`, once per failed
  `execute`, and `execute` still returns normally. Before, the closures discarded
  the result with `let _ =` (ADR-0263, #1920, `CVM-012`). A deferred construct
  failure of a background component still reaches `background_errors()`, as
  before.

- A modeled leaf publishes `modeled_hint` once when a nested assignment keeps the committed hint. The setter compares with the last hint published, not with the outer call's committed hint (ADR-0396, #2737).

- A modeled leaf's first assignment computes the hint of the replaced initial model before it installs the new model, so a hinter that panics for the initial model changes nothing. Before, the new model stayed installed with no `model` notification and no `on_model_changed` call. The last published hint is now stored only for the current model generation, so two concurrent writers can no longer leave the hint of an older model stored (`CVM-013`, ADR-0396, #2982).

- A hub handler that a later handler detaches during the same message drops before the next subscriber runs, so a subscription it owns is skipped for that message, as the #766 rule requires. Before, the handler lived until the message ended, and that subscription still received it (`hub_drops_a_handler_detached_by_a_later_handler_before_the_next_subscriber_runs`, #2499, #2738).

- `attach_many` rejects a resent parked item once when its key or parent-key selector fails, in the classify phase and in the index phase. Before, the parked copy and the incoming copy each got a `SelectorFailed` rejection (`HIER-029`, ADR-0281, #2739).

- `CompositeCommand::blocked_reason` stops at the child whose reason read disposes the composite and returns `None`, so no later child reason is read. Before, it read every child first (spec 04 §8.4, #2552, #2740).

- `FilteredCompositeVm::with_order` ignores a call on a disposed view, and on a live view runs a projection recompute: it resets the current item to the start state and sends `visible_changed` and `changed`, so a `from_filtered` pager shows the new order. Before, it changed a disposed view's frozen current item, and a live reorder sent no notification (spec/06 §9, #2564, #2741).

- `attach_many` rejects a repeated incoming instance once when a key selector fails while the existing tree is indexed. Before, each copy of the instance got a `SelectorFailed` rejection; the classify phase already rejected it once (`HIER-029`, ADR-0281 rule 2, #2983).

## [0.36.0] — unreleased source version

0.36.0 implements spec 3.30.0.

### Added

- `COMP-053` conformance tests (ADR-0218, #1312). The selector receives the
  live membership. This flavor already behaved this way.

- `DPROP-013`, `SRCH-009`, `CMD-021`, `COL-069` and `AGCH-011` conformance
  tests, and a stronger `HUB-007` test (ADR-0191, ADR-0192, #1304, #1310,
  #1311). A failing subscriber does not stop the delivery to the other
  subscribers or detach a subscription, and the subscribers of one
  `AggregateChangeStream` envelope receive it in subscription order. Rust
  already behaved this way, also for the dictionary's local channel.
  `SearchableState` is pull-based, so a failing predicate panics in the caller
  of `filtered()`.

- `NOTIF-019` conformance tests (#1306, ADR-0197). `remaining_time_ms()` and
  `opacity()` keep their values from the first resolution or disposal. Rust
  already behaved this way.

- `SRCH-008` conformance tests (#1307, ADR-0198). Construction sends no
  `filtered_changed` notification. Rust already behaved this way.

- `FilteredCompositeVm::changed()`, a hot `ValueStream<()>` (#1259,
  ADR-0207, spec/06 §9). It sends once after each source membership change,
  `set_predicate`, `refresh` and `refresh_scores`, and once when
  `set_current`, `move_next_visible` or `move_previous_visible` changes the
  current item. A subscriber reads the new `visible()` and `current()`.
  `dispose()` releases the source subscription and completes the stream, and
  later calls send nothing. The view now subscribes to the source's local
  membership stream and reconciles the current item at each source change,
  not at the next read. The subscription holds the view weakly.

- `FilteredCompositeVm::with_cursor_policy` and `scored_with_cursor_policy`
  take the cursor policy at construction (#1260, ADR-0207). A `Clear` or
  `PreserveIfVisible` view starts with no current item, as in the other
  flavors. `new` and `scored` keep `SnapToFirst`.

- `TreeNodeRef`, a type-erased handle that the tree walks yield (#1262,
  ADR-0207). It has `id()`, `status()`, `type_name()`, `is`, `downcast_ref`,
  `downcast`, `try_children_nodes()` and `expandable()`, and two handles are
  equal for the same node identity. `CompositeVm`, `ModeledCompositeVm` and
  `GroupVm` now list their children for `walk`, `walk_expanded` and `find`,
  `AggregateVm1` to `AggregateVm6` and `ForwardingComponentVm` implement
  `TreeNode`, and an aggregate lists its present components in slot order.

- `HierarchicalVm::compose_expansion(ExpandableState)` and `expansion()`
  (#1262, ADR-0207). `walk_expanded` yields a node whose composed state is
  collapsed but not its descendants. A second composition returns
  `VmxError::InvalidArgument`. The node does not dispose the state.

- `ForwardingCompositeVm` implements `VmNode`, `PartialEq` and `Eq` (#1271,
  ADR-0205, spec/09 §2). Each node method forwards to the wrapped composite,
  so a `CompositeVm`, `GroupVm` or aggregate accepts the decorator as a child.
  The decorator and the wrapped composite share one ownership identity, one
  current flag and one lifecycle. The decorator also forwards `is_current`,
  `can_select`, `select`, `can_deselect`, `deselect`, the select, deselect,
  select-next, select-previous and reconstruct commands, `expand`,
  `collapse`, `toggle_expansion`, `is_expanded`, `on_current_changed`,
  `background_errors`, `set_current_selector`, `set_auto_construct_on_add`
  and `set_async_selection`.

- `ComponentVmBuilder::on_model_changed` and the optional
  `ComponentVmOptions::on_model_changed` field (#1252, ADR-0206). The callback
  receives the accepted model after the `model` notification and any
  `modeled_hint` notification. Equal assignments, assignments after
  `dispose()`, and `republish_model()` do not run it. The new
  `ModelChangedCallback<M>` type names the options field. Breaking: code that
  builds `ComponentVmOptions` with a struct literal must now set
  `on_model_changed`.

- `ModeledCompositeVmBuilder::hint` and the inherent `ModeledCompositeVm::id`,
  `name` and `hint` accessors (#1253, ADR-0206). An unset hint is `""`, as in
  `CompositeVmBuilder`. `ComponentVmBuilder::build()` now supplies the model
  `()` for an unmodeled `ComponentVm<()>`, so the builder needs only `name` and
  `services`, and a missing hub reports `hub is required`.
  `ReadonlyComponentVmBuilder` wraps that builder, so a
  `ReadonlyComponentVm<()>` builder also needs no `model(())` call.

- `ExpandableState::expansion_changes()`, a typed hot `ValueStream<bool>` for
  spec/05 §8 `IsExpandedChanged` (#1254, ADR-0206). It sends the new value once
  per effective change, does not replay the current value, and completes on
  `dispose()`. The `expanded_changed()` hub stays as the command trigger.

- `Localizer::localize_with_args(key, args: &[&dyn Display])`, the spec/17 §1
  args form (#1266, ADR-0206). Its default implementation returns
  `localize(key)`, so existing implementors compile unchanged and
  `NullLocalizer` returns the key.

- `ModeledCrudCommands::with_options` and the `NO_CONFIRM` constant (#1258,
  ADR-0210, `COMP-024`). The constructor takes optional `confirm_update` and
  `confirm_delete` gates of type `Fn() -> AsyncValue<bool>` and an optional
  `current_changed` trigger. A supplied gate wraps that command in a
  `ConfirmationDecoratorCommand`, so execution waits for the answer and only
  `true` runs the action. The trigger also refreshes a gated command.

- `ModeledCrudCommands::update_confirmation()`, `delete_confirmation()` and
  `dispose()` (#1258, ADR-0210). `Command` has no downcast, so the two
  accessors return the gated command as a
  `ConfirmationDecoratorCommand<RelayCommand>`, or `None` without a gate. Use
  them for `error_stream()`, where a fire-and-forget `execute()` reports a
  panicking gate or action, and for `execute_async()`. `dispose()` detaches the
  trigger, disposes the confirmation decorators and disposes the create,
  update and delete relays, as the helper's `Dispose` does in the other
  flavors.

- `DialogService::present`, a provided method that presents a `ModalVm<T>`
  and returns its result (#1267, ADR-0210, `DIA-009`, `DIA-010`). A host
  adapter overrides it. The default dismisses the modal with its cancellation
  result, so existing implementations compile unchanged. The method has a
  `where Self: Sized` bound: `dyn DialogService` stays usable for the other
  methods, but `present` needs a concrete or generic service type.
  `NullDialogService::present` remains and runs the trait default.

- `FormVm::subscribe_approved_with_completion(on_approved, on_completed)`
  (#1270, ADR-0210). Disposal calls `on_completed` once, after
  `errors_changed()` and `approve_errors()` complete, with no form lock held.
  A subscription on a disposed form completes at once and is inactive. A
  handle detached before disposal is not completed. A panicking completion is
  contained, and a panicking approval callback still propagates out of
  `approve()`. `subscribe_approved` keeps its signature.

- `FORM-045` conformance tests (#1355, ADR-0216). A strict `set_model` runs
  three equality comparisons and a strict revert two. A non-strict
  `set_model` runs one and a non-strict revert none.

- A regression test for a cycle-deferred disposal failure (ADR-0200,
  #1297). Rust already returned the failure from the hook thread's call.

- The `notifications` Cargo feature, which `default` includes (ADR-0211,
  #1264). It gates the notification sub-package of spec/16:
  `NotificationHub`, `NullNotificationHub`, `NotificationHubApi`,
  `make_confirm`, `Notification`, `NotificationType`, `NotificationReaction`,
  `NotificationWaiter`, `NotificationVm` and `ConfirmationVm`. A dependency
  with `default-features = false` builds the core without them. `ModalVm`
  stays in the core.

- The `NotificationHubApi` trait (ADR-0211, #1264). It declares
  `post_notification`, `resolve`, `pending` and `pending_stream`.
  `NotificationHub`, `NullNotificationHub` and `Arc<H>` for every implementer
  `H` implement it, so `Arc<dyn NotificationHubApi>` works.

- `UTIL-004` conformance tests (#1435, ADR-0212). `walk`, the expanded walk
  and `find` report invalid children-factory output as a recoverable error,
  assign no parent and retry the factory on the next walk; `find` returns a
  match that it reaches before the failing node. A new test puts the failing
  node below the root.

- `COL-070` conformance tests (#1316, ADR-0193). An edit to a `keys1()` or
  `keys2()` snapshot does not change the dictionary. Rust already behaved this
  way.

- The `COMP-042` and `GRP-012` tests now assert that each container message
  carries the container's name (#1309, ADR-0194). Rust already behaved this
  way.

- `COL-071` and `AGCH-012` conformance tests (ADR-0214). A duplicate
  `ObservableMultiDictionary::add` already returned
  `Err(VmxError::InvalidArgument(_))` and changed nothing. The aggregate
  already called the source and the selector with no state lock held.

- `own_member` on `CompositeVm`, `ModeledCompositeVm`, `GroupVm` and
  `AggregateVm1` to `AggregateVm6` (#1289, ADR-0204). It follows the
  `ComponentVm::own_member` contract and rejects the container itself with
  `VmxError::OwnershipCycle`. `dispose()` disposes the children and then the
  registered members, before the container publishes `Disposed`. During a
  foreign dispose the container publishes `Disposed` first and disposes both
  after the hook returns (ADR-0179). A member registered after the disposal
  started is disposed by its registration.

- `CompositeVm::with_destruct_order` and `GroupVm::with_destruct_order`, public
  raw constructors that take a `ChildOrder` (#1287, ADR-0204). `new` and
  `with_services` keep `ChildOrder::Insertion`.

- `CompositeVm::collection_changed()`, `GroupVm::collection_changed()` and
  `ModeledCompositeVm::collection_changed()` return the local collection-change
  stream of the children (#1256, ADR-0208, `COMP-041`, `COMP-042`, `GRP-012`).
  The name matches `ServicedObservableCollection::collection_changed()`. Each
  effective mutation sends one `CollectionChangedMessage` here, then the same
  message to the hub. A hub batch never defers it, and a disposed container
  sends nothing.

- `ObservableList` local streams (#1257, ADR-0208, `COL-005` to `COL-009`):
  `item_added()`, `item_removed()`, `item_replaced()` and `reset()` return a
  typed `EventStream` with `ItemAddedEvent`, `ItemRemovedEvent` and
  `ItemReplacedEvent` payloads, and `property_changed()` sends `Count` after
  each granular event or `Reset` that changed the count. A batch suppresses
  the granular events and sends one `Reset`. `remove(&item)` removes the
  first equal item, sends `ItemRemoved` and returns `true`; with no equal item
  it returns `false` and sends nothing. New public types: `EventStream`,
  `EventSubscription`, `ItemAddedEvent`, `ItemRemovedEvent`,
  `ItemReplacedEvent` and `ReadOnlyObservableList`.

- `ObservableMultiDictionary::collection_changed()`, a local event that
  receives each change before the hub (#1257, ADR-0208, `COL-066`,
  `COL-067`). A panicking local subscriber does not stop the hub message.

- `PagedComposition` property notifications (#1269, ADR-0208, `COL-016` to
  `COL-018`, `COL-031`). The pager publishes `PropertyChangedMessage`s on its
  hub with the names `page_size`, `is_paging_enabled`, `page_count`,
  `current_page_index` and `items`, in the Swift order, and a call that
  changes nothing publishes nothing. `with_hub` takes the hub, and `new` makes
  a private one; `hub()` and `id()` return them.
  `PagedComposition::from_composite` and `from_composite_with_hub` page the
  children of a `CompositeVm` and replace the copy after each composite
  collection change. `dispose()` stops the observation and all publication.

- `COMP-050`, `COMP-051`, `COMP-052` and `LIFE-022` conformance tests
  (ADR-0188, ADR-0189). A refused child `select()` or `deselect()` already
  changed nothing and returned nothing in Rust (`COMP-052`).

- `COL-067` conformance tests (#1176, ADR-0177). A hub subscriber of
  `ObservableMultiDictionary` reads the updated entries, count, `keys1()` and
  `keys2()`. The tests cover add, insert, remove and clear, and mutations
  that change one key view or none (#1429). ADR-0208 later extended them to
  the key-view subscribers and the local event.

- `COL-066` conformance tests: a panicking local collection subscriber does
  not suppress the hub `CollectionChangedMessage` (#1051, ADR-0171). Rust
  already behaved this way.

- `TreeSelection<M>`, an opt-in helper that keeps one current node for the
  tree under a root `HierarchicalVm` (#667, ADR-0164, `HIER-033`..`HIER-040`).
  `TreeSelection::new(&root)` creates it. `can_select` walks parent links to
  the root and rejects a path with a disposed node, and it never reads
  children. `select` returns `VmxError::InvalidArgument` for a non-member and
  keeps the current node. `clear` clears it, and `current_changed()` is a hot
  `ValueStream` that emits once for every effective change. The helper
  watches the hubs of the path from the current node to the root and clears
  the selection when the node is removed, transferred out of the tree,
  dropped by an ancestor's `invalidate_children`, or disposed, or when an
  ancestor is. A move inside the tree keeps the selection. The helper
  publishes nothing to a hub, never navigates, and never disposes a node.
  Clones share one selection, and the type is `Send + Sync`: its lock is
  never held while it reads the tree, subscribes or emits, and a revision
  counter discards a stale re-check. `dispose()` releases the subscriptions,
  clears without emitting, completes the stream, and is idempotent.

- `ExpandableState::expand_command()`, `collapse_command()` and
  `toggle_expansion_command()`, and an inherent `can_toggle_expansion()`
  (#660, ADR-0159, EXP-006..008). Each command's predicate is the matching
  `can_*` check, its action calls the verb, and the `expanded_changed()` hub
  triggers its `can_execute_changed()`. The state builds each command on first
  read, under a lock, and owns it: every call returns a clone of the same
  command, clones of the state share it, and `dispose()` disposes it, after
  which it is inert.

- `GroupVmBuilder`, `CompositeVmBuilder` and `ModeledCompositeVmBuilder` have
  a `destruct_order(ChildOrder)` setter, and `GroupVmOptions` and
  `CompositeVmOptions` have a `destruct_order` field for `create`. With
  `ChildOrder::Reverse`, `destruct()`, the destruct phase of `reconstruct()`
  and `dispose()` walk the children from the last to the first. The default,
  `ChildOrder::Insertion`, keeps the current order. Construct order does not
  change, and every child is still disposed before its container (ADR-0161,
  `GRP-014`, `COMP-046`) (#662).

- A supported child-transition helper for consumer view-model types that
  compose a `ComponentVm` (#661, ADR-0162, `LIFE-016`..`LIFE-020`).
  `ComponentVm::construct_with_children`, `destruct_with_children` and
  `reconstruct_with_children` run the component's own transition and, after
  its hook, pass a new `ChildTransitions` handle to a walk closure.
  `ChildTransitions::transition` constructs or destructs one member at a time,
  in the order given. It skips a member already at the target and joins one
  already in transit. `ChildTransitions::then` runs a callback before the
  component publishes its terminal status. A background member keeps the
  component transient until it settles, and a failing member or callback rolls
  the component back. The handle borrows the transition, so the compiler
  rejects a use outside the closure.

- `ComponentVm::on_construct_children` and `on_destruct_children` store a
  member walk (#1288, ADR-0203). Every `construct()`, `destruct()`,
  `reconstruct()` and `reconstruct_command()` runs the stored walk after the
  hook, so a consumer type no longer needs its own reconstruct method or
  command. Clones share the walks. A walk captures the members, never the
  component.

- `HierarchicalVm`, `ModeledCompositeVm` and `ForwardingCompositeVm` have
  `on_construct`, `on_destruct` and `on_dispose` methods with the `ComponentVm`
  closure signature (#1250, ADR-0203). Each replaces the hook of the wrapped
  component or composite. A failing construct hook rolls the node back as it
  rolls a `ComponentVm` back, and an eager `HierarchicalVm` then constructs no
  child. The modeled composite's hooks also run in both phases of
  `reconstruct()`.

- `ComponentVm::own_member` registers a member view-model. `dispose()` now
  disposes the registered members in registration order before the component
  publishes `Disposed`, keeps the first failure, and returns it after the
  component's own teardown. A member registered after disposal began is
  disposed at once. Registering the component itself returns
  `VmxError::OwnershipCycle`. While the members are being disposed, any other
  `dispose()` of the component, re-entrant or from another thread, returns
  `Ok(())` at once without waiting, and the first call finishes the work. A
  component with no members disposes as before (#661, ADR-0162, `LIFE-018`).

- A walk runs where the hook runs (#1288, ADR-0203). For a component built
  with `background(true)`, the walk of a construct or destruct runs on the
  background dispatcher. The call returns with the component transient, and
  the component settles once the walk and its members settle; a failure
  reaches `background_errors()`. The terminal or rollback status publishes on
  the foreground dispatcher, also after a member failure that arrives while
  the walk still runs. A reconstruct runs both walks on the calling
  thread for every component, as `reconstruct()` runs its hooks. The walk
  closure of `construct_with_children` and `destruct_with_children` is
  therefore `Send + 'static`, and those methods run it in place of the stored
  walk. They no longer return `VmxError::InvalidArgument` for a background
  component.

- `NotificationVm::dispose()` and `ConfirmationVm::dispose()` (#1067,
  ADR-0178, `DISP-004`). Disposal disposes the dismiss, approve and reject
  commands, so a kept command clone reports `can_execute()` false and no
  longer resolves the hub. It does not resolve the notification, stops the
  lifespan clock, and keeps `is_resolved()` at its value at disposal. A first
  reaction stays authoritative, and a second call has no effect. Disposal
  never disposes the hub. Before this change, a kept command still resolved
  the hub after the host dropped the view model.

- `HierarchicalVm<M, N = ()>` takes a node-data type `N`, the Rust form of a
  `TVM` subclass (#1263, ADR-0202). `parent()`, `children()`, `path()`, the
  children factory and `attach_many` use `HierarchicalVm<M, N>`, and
  `node_data()` returns the node's own `N`. `HierarchicalVm::with_node_data`
  and `HierarchicalVmBuilder::with_node_data` create such nodes, and
  `TreeSelection<M, N = ()>` follows the node type. `N` defaults to `()`, so
  code that names `HierarchicalVm<M>` or `TreeSelection<M>` is unchanged.

### Changed

- **Breaking:** when a failed container change also fails its lifecycle
  compensation, the reported error now carries the original failure and the
  first compensation failure (ADR-0218, spec/06 §4.2, #1305, `COMP-040`).
  The change adds `VmxError::ContainerRollback { original, compensation }`.
  An exhaustive `match` on `VmxError` needs the new arm. Before, Rust
  returned only the compensation error.

- `DecoratorCommand` and `ConfirmationDecoratorCommand` now have their own
  change hub (#1459, spec/04 §8.4). It relays each change of the inner
  command's hub, and `dispose()` sends one more message on it and then disposes
  it, as `CompositeCommand` already did. Subscribers of the inner command's hub
  receive no disposal message. `can_execute_changed()` no longer returns the
  inner command's hub. As with `CompositeCommand`, each relayed message is a
  new `Message::Custom` named `"can_execute_changed"` with `sender_name`
  `"DecoratorCommand"` or `"ConfirmationDecoratorCommand"` and `sender_id` 0,
  not the inner command's message. When the inner hub completes, for example
  because the inner command was disposed, the decorator's hub completes too, so
  a `subscribe_with_completion` subscriber of the decorator still receives the
  completion.

- Breaking: `CompositeVm::clear()`, `GroupVm::clear()`,
  `ForwardingCompositeVm::clear()` and `VmCollection::clear()` now return
  `VmxResult<()>`, so a refused clear is reported. A container membership
  change never waits for another thread's membership transaction (ADR-0187,
  spec/06 §4.2, #1314). While any thread holds the transaction, add, insert,
  index replacement, population, transfer detach, remove, `remove_at` and
  `clear` fail at once with `VmxError::OwnershipTransactionInProgress` and
  change nothing. Disposal still waits. `COMP-048` and `GRP-016` cover the
  rule. Before, a refused `clear()` returned with no change and no error. It
  now also returns `VmxError::Disposed` after disposal.

- The construct walk of a composite or group now counts members only
  (ADR-0186, spec/06 §5.1, #1313). It checks membership before it starts or
  joins a child, and again after the child settles. A child that a removal or
  a failed add takes out during the walk does not roll the container back,
  and the walk does not construct a snapshot child removed before it reaches
  it. `COMP-047` and `GRP-015` cover the four removal cases. A failed add now
  ends its start attempt only after it undid the attach, so the walk sees a
  non-member.

- The test-only seams, `vmx::wait_registered_for_testing`,
  `vmx::container_wait_registered_for_testing`,
  `GroupVm::set_last_scan_probe_for_testing` and the
  `set_seal_probe_for_testing` seam of `GroupVm` and `CompositeVm`, now need
  the non-default `test-seams` Cargo feature (#1294). A default build no longer exports them.

- **Breaking:** `ObservableList::new(owner_id, hub)` is now
  `ObservableList::new(owner_id)`, which has no hub, and
  `ObservableMultiDictionary::new(owner_id, hub)` is now
  `ObservableMultiDictionary::new(owner_id)` (#1257, ADR-0208). Use
  `ObservableList::with_hub(owner_id, hub)` and
  `ObservableMultiDictionary::with_hub(owner_id, hub)` to keep the hub. The
  single-key `ObservableDictionary::new(owner_id, hub)` does not change.

- **Breaking:** `ObservableMultiDictionary::keys1()` and `keys2()` return a
  live, read-only `ReadOnlyObservableList` instead of a `Vec` snapshot (#1257,
  ADR-0208). Call `.to_vec()` for a snapshot. A view lists each distinct key
  in the order of its first appearance, so after a removal it can differ from
  the entry order that the snapshot used. The views change before the local
  event and the hub message (ADR-0177).

- `ObservableDictionary` and `ObservableMultiDictionary` find a key through a
  hash index beside the insertion order (#1296, ADR-0208). A build of n
  distinct keys makes O(n) key comparisons instead of n(n−1)/2, and a lookup,
  an update and a removal compare about one key. User `hash`, `eq` and `drop`
  code still runs with no VMx mutex held. A removal stays O(n).

- `ObservableMultiDictionary` mutations from several threads run one at a
  time: a writer waits while another thread delivers. A nested mutation from a
  key comparison or a subscriber commits at once and is delivered after the
  current change. An Add or Replace message carries the entry's position when
  it is sent, or `None` when a local subscriber removed the entry (#733,
  ADR-0193, ADR-0208).
  The writer's wait is recorded in the wait-for graph (spec/03 §4.1). When the
  delivering thread already waits for the writer, for example for the writer's
  open hub batch, the wait is refused: the writer commits and queues its change
  for the delivering thread instead of blocking.

- **Breaking:** `TreeNode::try_children_nodes` returns
  `VmxResult<Vec<TreeNodeRef>>`, and `TreeNode::children_nodes` is removed
  (#1262, ADR-0207). `walk` and `walk_expanded` return
  `VmxResult<Vec<TreeNodeRef>>`. `find` takes a `Fn(&TreeNodeRef) -> bool`
  predicate and returns `VmxResult<Option<TreeNodeRef>>`. A walk therefore
  crosses containers whose children have other types. Read a node through
  `TreeNodeRef::downcast`. A handle wraps the container's child type.

- `FilteredCompositeVm` reconciles the current item when the source
  membership changes, not at the next `visible()` or `current()` read
  (#1259, ADR-0207). A `changed()` notification caused by a source mutation
  runs inside that mutation, before the source hub's `CollectionChanged`. A
  subscriber that mutates the source there gets
  `VmxError::OwnershipTransactionInProgress`.

- `walk`, `walk_expanded` and `find` over a `CompositeVm` now visit its
  children (#1262, ADR-0207). Before, they yielded only the composite itself.

- Breaking: every illegal `construct`, `destruct` or `reconstruct` returns
  `VmxError::InvalidLifecycleTransition { from, operation }`, whose message
  names the state and the operation (#1249, ADR-0203, `LIFE-005`, `LIFE-006`,
  `LIFE-008`). A call from `Disposed` or during the inline dispose cascade
  returned `VmxError::Disposed`; it now reports `from: Disposed`. A call
  during another transition returned `VmxError::ConcurrentOperation`; it now
  reports the transient status. `VmxError::ConcurrentOperation` is removed.
  `VmxError::Disposed` stays for non-lifecycle operations on a disposed view
  model or a container whose disposal is pending.

- Breaking: every public `hint()` and `modeled_hint()` accessor now returns
  `String` instead of `Option<String>` (#1251, ADR-0206). Direct constructors
  report `""` instead of `None`, and the default modeled hinter returns `""`.
  `with_model_hint` and both builder `model_hint` setters take
  `Fn(&M) -> String`, and `ForwardingComponentVm::with_hint_override` takes
  `Fn() -> String`. Optional `hint` builder and options inputs stay
  `Option<String>`.

- `HierarchicalVmBuilder::services` accepts any `Dispatcher` instead of only
  `NullDispatcher` (#1268, ADR-0206). The built hierarchy keeps only the hub and
  drops the dispatcher, because it runs no dispatched work; ADR-0009 records
  the difference from C#. Existing `NullDispatcher` calls compile unchanged.

- Breaking: `walk`, `walk_expanded` and `find` no longer panic when they reach a
  `HierarchicalVm` whose lazy children factory returns invalid output (#1060,
  ADR-0170, spec/13 §6.1). `walk` and `walk_expanded` now return
  `VmxResult<Vec<T>>` and `find` returns `VmxResult<Option<T>>`, with the
  `try_children` error. They read children through the new provided method
  `TreeNode::try_children_nodes`, which defaults to `Ok(children_nodes())`.
  The node keeps no children cache, and a later walk retries the factory.
  `children` and `is_leaf` still panic on such output. Migration: handle or
  propagate the `VmxResult` at each call site (#1413).

- Breaking: `ModeledCrudCommands::update_current_command()` and
  `delete_current_command()` now return `Arc<dyn Command>` instead of
  `RelayCommand` (#1258, ADR-0210). A gated command is a
  `ConfirmationDecoratorCommand`; await it through `Command::as_async`. An
  ungated command is still the plain relay, and its `execute()` still runs at
  once. `ModeledCrudCommands::with_confirm_delete` and its synchronous
  `Fn() -> bool` gate are removed. Migration: call `with_options` with
  `Some(move || AsyncValue::ready(confirm()))` as `confirm_delete`, or with an
  asynchronous gate. The returned `Arc<dyn Command>` exposes only the
  `Command` methods. To dispose the commands, call
  `ModeledCrudCommands::dispose()` instead of `RelayCommand::dispose()`. To
  observe a gated command's errors or call `execute_async()`, use
  `update_confirmation()` or `delete_confirmation()`.

- A `set_model` or revert made in the caller's own approval pre-publication
  window no longer waits for another thread's publication scope. It is queued
  at once (ADR-0215, spec/20 §5.5, #1426).

- A strict `FormVm` update now runs both dirty comparisons also while the form
  is invalid (ADR-0216, spec/20 §5.2, `FORM-045`, #1355).

- Breaking: `NullNotificationHub` functions are instance methods that mirror
  `NotificationHub` (ADR-0211, #1264): `new`, `post_notification`, `post`,
  `post_with_waiter`, `resolve` (no effect), `pending` (always empty) and
  `pending_stream`. The type derives `Clone`, `Copy`, `Debug`, `Default`,
  `PartialEq` and `Eq`. Migration: `NullNotificationHub::post(notification)`
  becomes `NullNotificationHub.post_notification(notification)`,
  `NullNotificationHub::pending_stream()` becomes
  `NullNotificationHub.pending_stream()`, and the removed
  `NullNotificationHub::post_message(message)` becomes
  `NullNotificationHub.post_with_waiter(NotificationType::Notification, message)`.

- `make_confirm` accepts any `NotificationHubApi + Clone + 'static` hub, such
  as a `NullNotificationHub`, whose predicate completes with `true` at once
  (ADR-0211, #1264). A `NotificationHub` argument works as before.

- `NotificationHub` keeps no history of committed pending snapshots
  (ADR-0211, #1275). Before, each post, resolve and dispose kept a full copy
  of the pending list for the life of the hub, and `dispose()` did not clear
  them. One pending notification and 100,000 post and resolve pairs kept
  200,001 snapshots.

- Breaking: the fire-and-forget `execute()` of `ConfirmationDecoratorCommand`
  no longer runs the inner command inside its own call when the confirmation
  is already complete (ADR-0195, spec/04 §8.3.1, #1327, `CMDD-018`). The inner
  command now runs after `execute()` returns, or on another thread. A settled
  confirmation now runs the inner command on a VMx worker thread. Migration:
  code that needs the inner command to have run calls `execute_async()` and
  waits for it, or waits for the inner command. The post hook of an outer
  `wrap_with` decorator and a `succeed_with` successor now run before a
  confirmed inner command.

- The three test-only seams, `vmx::wait_registered_for_testing`,
  `vmx::container_wait_registered_for_testing` and
  `GroupVm::set_last_scan_probe_for_testing`, now need the non-default
  `test-seams` Cargo feature (#1294). A default build no longer exports them.
  The conformance tests that call them run with `--all-features`. This is not
  a breaking change: the seams are hidden test-only API, and no published
  release exported them.

- `PropertyChangedStream::subscriber_count_for_testing` is a fourth hidden
  test seam (#1300). Only the non-default `test-seams` feature exports it. It
  reports the live handler count of a property-changed stream, so AGCH-004 and
  AGCH-006 can detect a leaked item subscription. Like the other seams, it is
  not a breaking change.

- The rustdoc of `Reconstructable::reconstruct` now states which errors the
  trait method discards (#1284). It returns no admission error and no
  synchronous hook error. A background hook failure still goes to the
  `background_errors` stream of the node type. The inherent `reconstruct()`
  methods return these errors.

- Breaking: a container whose started background child does not forward
  `VmNode::when_lifecycle_settled` and publishes on the container's hub now
  stays Constructing or Destructing until that child settles, and rolls back
  when the child fails (#1274, ADR-0205). Before, it reached Constructed or
  Destructed while the child was still in flight.

- Breaking: `GroupVmOptions` and `CompositeVmOptions` have a new
  `destruct_order` field, so code that builds them with a struct literal must
  now set it (#662).

- The `reconstruct_command()` of `CompositeVm` and `GroupVm` now calls
  `reconstruct()`, as the aggregates' command does, instead of repeating its
  steps. A later fix to the walk therefore reaches the command too. The
  command now also applies the `reconstruct()` admission check, so a container
  that another thread destructs after the command's `can_execute` check is no
  longer constructed again by the command. The stored command holds its
  command table and its parent registration weakly. A command handle that
  outlives every handle to its container therefore does nothing, and it does
  not keep that container registered as its children's parent (#799).

- `ServicedObservableCollection`, `KeyedServicedObservableCollection`,
  `ObservableDictionary` and `ObservableMultiDictionary` now share one stored
  snapshot between concurrent readers, which run `PartialEq` on it (#765).
  These types are therefore `Send` and `Sync` only when their item and key
  types are `Sync` as well as `Send`. Before, `Send` items and keys were
  enough. `VmNode` types are already `Sync`, so collections of view-models are
  not affected.

- Implements spec 3.30.0. Forwarding decorators already registered owned
  resources on the wrapped component; `FWD-005` now covers it, including
  nested decorators and registration after disposal (ADR-0151) (#650).

- `CompositeVm` selection opens no membership transaction (spec/06 §4.3,
  ADR-0173, #1145). `set_current`, `select_component`, `deselect_component`
  and a child's `select` and `deselect` commit `current` and both current flags
  under the membership gate and publish after it. They no longer return
  `OwnershipTransactionInProgress` because another thread holds a transaction,
  or from the add's own `CollectionChanged` publication, so a subscriber can
  select the child that was just added. On the thread whose own add, insert,
  replacement, population or transfer has not committed, every selection call
  still returns `OwnershipTransactionInProgress`, also `set_current(None)`. A
  child that an add has attached but not admitted returns `NonChild`. While
  disposal is pending, a non-null selection returns `Disposed`, and clearing
  with `None` or `deselect_component` now succeeds. `can_select_component`
  answers whether `select_component` would succeed now, so another thread's
  transaction no longer makes it `false`. With `async_selection`, the call
  validates under the same rules and the delivery validates again. A
  disposal requested on another thread while a selection publishes returns at
  once and runs when the publication ends. The two `COMP-026` tests that were
  ignored for this gap run again.

- `VmNode` has two hidden methods with defaults, `commit_current_flag` and
  `publish_current_flag`. A container commits the current flag under its gate
  and publishes it afterwards, so two concurrent selections leave the flags
  in commit order. Wrapper nodes should forward both methods; the defaults
  keep the old behavior through `set_current_flag`.

- `NotificationVm::dismiss_command()`, `ConfirmationVm::approve_command()`,
  `reject_command()` and `dismiss_command()` return a clone of one command
  that the view model owns, not a new command for each call (#1067,
  ADR-0178). Clones of the view model share the commands. A command holds
  only the shared notification state, so a kept command makes no reference
  cycle.

- Breaking: `TokenPagedComposition` requires
  `Token: Clone + Send + Sync + 'static` and runs `Token::clone` with no pager
  lock held (#1278, ADR-0202). Clones of one stored token no longer take
  turns, and a clone that reads the cursor again on its own thread no longer
  blocks forever. A `Send`-only token, for example one that holds a `Cell`, no
  longer compiles. Wrap its state in a `Mutex` or an atomic.

### Deprecated

- `NotificationHub::pending_snapshots()`, which is now always empty
  (ADR-0211, #1275). Migration: subscribe to `pending_stream()` before the
  posts and resolutions to observe, and collect the values. The first value
  is the snapshot that is current at subscription.

### Fixed

- A container walk that waited for a background child or for a late add now
  continues on the container's own foreground dispatcher (ADR-0218, spec/02
  §6, #1326). Before, later sibling starts, the `Current` change and consumer
  callbacks ran on the dispatcher of the child that settled last. A walk whose
  children settle at once still finishes on the caller.

- An add now ends its start attempt after it ends its membership transaction
  (ADR-0218, spec/06 §5.1, #1371). A container that a late add resumes
  publishes `Constructed` outside that add's transaction, so a `Constructed`
  subscriber can add a child.

- A walk or an auto-construct add no longer fails when another thread starts
  the same child between its status check and its start call (ADR-0218,
  spec/02 §6, spec/06 §5.1, #1370). The walk joins that transition, and the
  add leaves it to the walk. This covers construct only. The container
  destruct walks still join no in-flight destruct (Rust parity ledger
  §12.14, closed in 0.37.0 by ADR-0227).

- A failed add, insert, replacement or population that started a background
  child now returns that child to `Destructed` once its construct settles
  `Constructed` with no parent (ADR-0218, spec/06 §4.2, #1372, `COMP-054`,
  `GRP-017`). Before, the child reached `Constructed` with no parent. A
  failure of that later `destruct()` goes to the child's own
  `background_errors()` stream, not to the container's.

- `NotificationHub::dispose()` sends no final empty snapshot (ADR-0197,
  #1476). It sends no value on `pending_stream()` and no `pending` message on
  `pending_changed()` before completion. A `pending_stream()` subscription
  made after dispose completes at once with no replay (`NOTIF-020`). Before,
  it replayed the final empty snapshot.

- `TreeSelection::dispose` resets the value that `current_changed()` retains
  to `None` before it completes the stream (#1286, ADR-0207). A kept stream
  clone no longer keeps the last selected node alive after disposal.

- A container now rolls back when a background child that does not forward
  `VmNode::when_lifecycle_settled` fails (#1274, ADR-0205, spec/11 §4,
  `LIFE-014`). The container waits for such a child when it started the child
  and, by the time the start call returned, its own hub delivered or queued
  the child's Constructing or Destructing status. A child that then settles
  at another status rolls the container back, and the failure reaches the
  container's `background_errors()` stream. A status of the child's earlier
  transition that the hub still holds does not end the wait. Before, the
  container accepted the child in flight: it stayed Constructed while the
  child ended Destructed. This is a breaking behavior change (see Changed). A
  child on another hub, or one joined while already in flight, is still
  accepted in flight, so the container never waits without limit.

- `AggregateVm1` to `AggregateVm6` now join a slot child that is already
  Constructing when `construct()` runs, as the composite and group walks do
  (#1273, spec/02 §6). Before, the aggregate called the child's `construct()`
  again, got `ConcurrentOperation` and rolled back to Destructed. A joined
  child that then fails rolls the aggregate back, and the failure reaches its
  `background_errors()` stream.

- `CompositeVm::clear()` no longer resets `is_current` on a removed child
  after it releases the membership gate (#1285, spec/06 §4.3). The detach
  clear already commits the previous current child's flag under the gate, as
  in C# and Python. Before, a composite that added and selected the removed
  child in that gap, from an `on_current_changed` subscriber or another
  thread, found the child's `is_current()` reset to `false`.

- A disposed `HierarchicalVm` node now refuses `add_child`, `remove_child`,
  `reparent_child`, `invalidate_children`, `invalidate_subtree` and
  `attach_many`, also where the call would do nothing (ADR-0190, spec/18 §7.1,
  #1318). A transfer out of a disposed parent refuses too. A refused call
  changes nothing and publishes nothing. `attach_many` rejects a candidate
  under a disposed parent, and `invalidate_subtree` skips a disposed
  descendant. A refused call returns `VmxError::Disposed`; `attach_many`
  rejects every item and the invalidation methods return without a change.

- A `CompositeVm` or `GroupVm` now sends no `CollectionChangedMessage` once its
  disposal is requested, also when the disposal is deferred (ADR-0190, spec/01
  §1.4, #1351). A local subscriber or `on_current_changed` callback that
  disposes the container now suppresses the hub message of that change. In a
  transfer whose old container disposes itself, the hub receives only the new
  container's `Add`. The `Count` message follows the same rule.

- `FormVm` no longer holds a lock while its equality, validators, snapshotter
  or `reset_on_approved` run (ADR-0215, spec/20 §5.4, #1427). A callback that
  waited for another thread that called the same form deadlocked. Another
  thread's calls no longer wait for the callback. An update that another
  thread's commit overtakes runs again as a new call. A `dispose()` from
  another thread during a preparation returns at once, and the teardown runs
  when the update returns.

- A `set_model` or revert from another thread while the reset model's
  validators run now commits at once, and the reset overwrites it (ADR-0215,
  spec/20 §5.3, #1452). Before, it committed after the approval subscribers,
  and its model stood.

- When a send of the outermost `FormVm` update's notifications fails, the
  later notifications are no longer sent. An approval started from a
  preparation callback or an `errors_changed` subscriber is released without
  calling its persister (ADR-0216, spec/20 §5.4, `FORM-044`, #1415). Before,
  the persister ran.

- A validator registration from a preparation callback or an
  `errors_changed` subscriber now returns before its notifications, and the
  outermost update sends them before it returns (ADR-0216, spec/20 §5.4,
  #1290).

- A current `AsyncResourceVm` loader that ends with its own cancellation now
  restores the saved stable state, as `cancel` does, instead of installing
  `Error` (ADR-0199, spec/23 §7, `ARES-012`, #1353). The cancellation can come
  from any source, such as a shared request that another owner cancels. A
  superseded loader's cancellation changes nothing. The signal is
  `Err(VmxError::Cancelled)`. `load_async` and `reload_async` return after the
  restore is published, as they do after a loader failure.

- `NotificationVm::is_resolved()` and `ConfirmationVm::is_resolved()` no
  longer change from `true` to `false` when `dispose()` races a hub
  `resolve` (ADR-0211, #1293). Both view models now read the hub under their
  flags lock, so `dispose()` reads the hub and sets `disposed` in one critical
  section, and `is_resolved()` returns a hub value only if no disposal
  completed between its `disposed` check and its hub read.

- `attach_many` now indexes the materialized subtree of each attached item
  (#1320, ADR-0212, `HIER-042`..`HIER-044`). A later item in the same batch
  can name any node of that subtree as its parent; before, it became a
  `MissingParent` orphan. A descendant key that is already in the tree, or
  that an earlier item in the batch claimed, rejects the item as
  `DuplicateExistingKey` or `DuplicateBatchKey`, so a batch no longer adds a
  second node for a key. An item that is a node of an earlier item's subtree
  is rejected as `AlreadyAttached` in either batch order, never as a
  duplicate, so `duplicates` never holds a live node. A parent key that names
  the item's own descendant is now a `Cycle` rejection instead of a parked
  orphan. Children that `add_child` materializes from a lazy factory join the
  index in the next batch.

- Every command of a disposing `NotificationVm` or `ConfirmationVm` now
  reports `can_execute()` false from the start of `dispose()` (ADR-0196,
  spec/16 §6.2, #1458, `NOTIF-018`). Before, a command that was not yet
  disposed reported true inside a disposal `can_execute_changed`
  notification, while its `execute` did nothing.

- A fire-and-forget `AsyncRelayCommand` fault now reaches `error_stream()`
  after the completion `can_execute_changed` message (ADR-0195, spec/04
  §10.4, #1327, `CMD-020`). An error subscriber now reads `is_executing()` as
  false.

- A `FormVm` update now raises the approve command's `can_execute_changed`
  exactly once when it changes validity, or dirty state in strict mode
  (ADR-0196, spec/20 §5.2, #1327, `FORM-043`). Before, Rust raised it only
  when the computed eligibility flipped, and never during an approval.

- `ObservableMultiDictionary` and `ObservableDictionary` Remove and Replace hub
  messages now carry the entry's position in enumeration order (#1316,
  ADR-0193, `COL-068`). Remove sends `old_index: Some(position)` and
  `new_index: None`. Replace sends `Some(position)` in both fields. Before,
  both sent `None`.

- Breaking: a `CompositeVm` or `GroupVm` from the builder or from
  `create(options)` has no children until its first `construct()` (#1255,
  ADR-0204, spec/06 §1, spec/07 §3). That construct calls the `children`
  factory once, inside the construct transition and after the construct hook,
  as in C# and TypeScript, and attaches the result before the construct walk;
  `build()` no longer calls it. A construct that starts while the factory runs
  fails with `VmxError::InvalidLifecycleTransition` from `Constructing`
  (ADR-0203). A refused population, such as
  `VmxError::DuplicateChild`, now fails the first `construct()` instead of
  `build()`: the container publishes `Constructing`, rolls back to
  `Destructed`, attaches nothing and keeps the factory for the next construct.
  A factory that panics also keeps its slot.

- A stored `reconstruct_command()` of `CompositeVm`, `GroupVm` and
  `AggregateVm1` to `AggregateVm6` reports `can_execute()` false once every
  container handle dropped, as in Swift; its `execute()` stays inert (#1483,
  ADR-0204). The aggregate command now holds the parent registration weakly,
  so the children of a dropped aggregate report no parent and can join
  another container while the command handle exists.

- The `FormVm::dispose()` rustdoc now states the deferred-teardown rule
  (#1292). After a refused wait, or while a delivery outside a publication
  scope is in progress, the teardown runs when no publication and no delivery
  remains on any thread, on the thread that ends the last one. Before, the
  rustdoc named the publishing or delivering thread that the disposal found.
  It also lists a validator registration's notifications as a delivery
  outside a scope. A new test keeps deliveries open on two threads and checks
  that the channels complete on the thread whose delivery ends last. The code
  does not change.

- The `FormVm` rustdoc now states the limit of a re-entrant model `Clone`
  (#1279). The form runs `M::clone` under the lock of the live model or the
  snapshot, and these locks are not re-entrant. A model `Clone` that calls a
  method of its own form that reads the model or the snapshot on the same
  thread never returns. Examples are `model()`, `snapshot()`, `is_dirty()`,
  `set_model()`, `approve()`, `revert()` and the approve and deny commands,
  and `can_approve()` in strict mode. A model `Clone` can read `is_valid()`,
  `errors()`, `error_map()` and `field_error()`. The code does not change.

- `KeyedServicedObservableCollection`, `ObservableDictionary` and
  `ObservableMultiDictionary` run user `Hash`, `Eq` and `Clone` code with no
  collection lock held (#1276). The keyed collection hashes each key once,
  with no lock held, when its membership is added, and its index finds
  memberships by that stored hash. `get_by_key`, `contains_key`, `push`,
  `replace`, `upsert`, `remove_key` and `replace_all` run `K::hash` and
  `K::eq` with no lock held, and `remove`, `remove_at` and `move_item` run no
  key code. `get_by_key` also clones its item from a snapshot. The
  dictionaries keep each value behind its own lock, which no write takes, so
  `get` and `ObservableMultiDictionary::entries` run `V::clone` (and `entries`
  runs `K::clone`) with no dictionary lock held. A key or value that reads its
  collection no longer deadlocks. Clones of one stored dictionary value take
  turns. While another thread clones a value that `remove` removes, `remove`
  waits for that clone and returns a clone of its own.

- `TokenPagedComposition` runs the item `T::clone` with no pager lock held
  (#1277). Each stored item has a copy for `items()` and a copy for the
  refresh comparison, behind their own locks, which no commit takes. A
  refresh compares and clones before its commit begins. An item clone in
  `items()` or in a refresh comparison can therefore wait for a load or
  refresh of the same pager on another thread. Each loaded item is cloned
  once more when its page is stored. The `items()` and `refresh()` rustdoc
  state the remaining limits: clones of one stored copy take turns, and an
  item clone must not call `items()` again on its own thread. The bounds stay
  `T: Clone + PartialEq + Send + 'static`.

- The collections publish a committed change before they drop the removed or
  replaced items (#1295, spec/21 §2.5). An item whose `Drop` panics no longer
  suppresses the local and hub notifications of `clear()`, `remove()`,
  `replace_all()` and the other mutations of `ServicedObservableCollection`,
  `KeyedServicedObservableCollection`, `ObservableList`,
  `ObservableDictionary` and `ObservableMultiDictionary`. The panic still
  reaches the caller. When a notification itself panics, the items drop
  before that panic resumes.

- A `ValueStream` `send` or `dispose()` that waits for another thread's
  delivery records the wait in the wait-for graph (#1298, ADR-0209, spec/03
  §4.1). A hub and a stream that send to each other from two threads no longer
  deadlock: the wait that closes the cycle is refused, and a refused stream
  wait returns with its value or terminal still queued for the drainer.

- A `DerivedProperty::recompute` that waits for another thread's recompute
  gate records the wait in the wait-for graph (#1463, ADR-0209, spec/03
  §4.1). A transform that sends on a hub whose drainer recomputes the same
  property no longer deadlocks. A refused gate wait runs its transform
  without the gate, and its result is discarded if another commit lands after
  its snapshot.

- Disposing the current child of a `CompositeVm` now clears the composite's
  `current` before `dispose()` returns (ADR-0189, #1317). The composite
  publishes the change once and calls `on_current_changed(None)` once. The
  disposed child reads `is_current()` false and publishes no change for it. A
  disposed child can no longer become current: `set_current` returns
  `VmxError::NonChild`. The composite's own dispose cascade does not clear
  `current`.

- A `CompositeVm`, `GroupVm` or fixed-arity aggregate that holds a directly
  disposed child now destructs, constructs and reconstructs (ADR-0189,
  #1383). Container walks and the child-transition helper skip a disposed
  child. A walk that waits for a background child that is disposed meanwhile
  now goes on. Before, every `destruct()` failed with `VmxError::Disposed`
  and the container stayed `Constructed`.

- A non-null selection while a `CompositeVm` is `Destructing` now changes
  nothing and returns `Ok(())` (ADR-0188, #1425). This covers `set_current`,
  `select_component`, the child `select()` path, and an async call and its
  delivery. `can_select_component` returns `false` meanwhile. `destruct()`
  and `reconstruct()` therefore return with no current child, also when
  `on_current_changed`, a child's destruct hook or another thread selects a
  child.

- A `FormVm` call nested in a preparation callback or an `errors_changed`
  subscriber of `set_model` or `revert` now returns before its notifications
  (ADR-0180, spec/20 §5.4, #1173). This covers `set_model`, `revert`,
  `approve()` and the approve command. The outermost update sends them before
  it returns, with no lock held: error maps first, in commit order, then the
  other notifications. A nested `approve()` returns `Ok(())` once admitted,
  and its persister runs after that; a failure goes to `approve_errors`. A
  nested call no longer commits while another thread holds a publication
  scope; it takes the refused-wait result. Queued notifications are dropped
  once the form is disposed.

- `CompositeVm::replace` now clears the replaced child as `current` before it
  frees the child, as `remove_at` does (#1219). Before, the commit freed the
  child first. Another thread could adopt the freed child into another
  composite and select it there. The clear then reset the child's current
  flag while the other composite kept it current (`COMP-006`).

- Every blocking wait between VMx resources now records in one process-wide
  wait-for graph, following ADR-0172 (spec/03 §4.1 and §4.2, spec/02 §2.4,
  `HUB-013`, #1158, #1180, #1183). Hub `send`, `batch` and `dispose` waits,
  a hub drainer's wait for a borrowed scope, a foreign `dispose()` wait for an
  admitted hook, and a container disposal's wait for a membership
  transaction now see one another. So a cross-thread container `dispose()`
  and the owner of that container's transaction no longer hang when they
  wait for each other through a hub drain or a hook, in either order. Each
  resource has a typed, address-derived key. The thread that ends a batch,
  releases a drain, leaves its borrowed scopes, or finishes a hook removes
  the edges that name it before it wakes the waiters. So an ended wait no
  longer makes `batch` borrow a hub, or a foreign `dispose()` defer its
  cleanup to a hook that has returned, and the dispose hook's failure now
  returns from that `dispose()`. A hub records each borrower thread: a
  borrower's own `send` enqueues for the drain at its last borrowed scope's
  exit, its `batch` nests another borrowed scope, and its `dispose` records
  terminal intent. None of them waits for its own borrow. Every wait on a
  borrowed scope records an edge, and a borrower that leaves its last scope
  while others remain wakes the waiters. A drainer whose queue is empty
  releases the drain to the last borrowed scope's exit instead of waiting.
  A drainer with queued messages whose wait would close a cycle also
  releases it, and that exit delivers the queue in FIFO order on the
  borrower's thread, after the drainer's `send` has returned (the documented
  `HUB-010` limitation). A `send` from inside a hub callback no longer skips
  its wait for a borrowed scope, so it stays synchronous unless its wait is
  refused. After a borrower's `dispose`, the last of the batch owner, the
  drainer, and the borrowers to release the hub completes it: a borrower's
  exit no longer completes a hub whose batch is still open, and a drainer
  stops waiting for the borrowed scopes once a disposal is requested (spec/03
  §4.2 rule 3). A borrower's exit also no longer completes the hub while
  another thread's drain is still delivering a message on it; that drain
  completes the hub when the delivery returns.
  `vmx::wait_registered_for_testing` is a new hidden test seam that reports
  any recorded wait.

- The thread that owns a `MessageHub` batch now waits for another thread's
  open borrowed scope before its nested `batch` closure runs (#1223,
  ADR-0172). The wait records an edge to the borrower, as the owner's `send`
  and `dispose` already did. Before this fix, the nested closure ran inside
  the other thread's borrowed scope. When the wait would close a cycle, the
  nested `batch` enters a borrowed scope (spec/03 §4.1 and §4.2 rule 3).

- `MessageHub` `send`, `batch` and `dispose` no longer wait for a hub owner
  once the hub is disposed or its disposal is requested (#1224, spec/03
  §3.3). A woken waiter stops waiting at the disposal. Before this fix, these
  calls waited for another thread's batch, drain or borrowed scope, and then
  did nothing. A `batch` on such a hub runs its closure and returns its
  value, but it no longer claims the batch owner. So a later call does not
  wait for that closure. A second `dispose` returns at once. C#, Python and
  Swift already behaved this way.

- The inline dispose cascade follows ADR-0175 (spec/02 §7.2, `LIFE-021`,
  #1174, #1167). Once `dispose()` closes hook admission and starts disposing
  children or members, `construct()`, `destruct()` and `reconstruct()` return
  `VmxError::Disposed` before the idempotent no-op and the legality check.
  So `construct()` from `Constructed` and `reconstruct()` from `Destructed`
  now fail too. The background form refuses in the same way, and a queued
  background hook does not run. A transition whose hook returned before the
  cascade started commits nothing more: no settled status, no rollback, no
  queued foreground commit, no deferred child-walk completion, and no
  construct phase of `reconstruct()`. The call returns the hook's own result;
  a container or leaf `reconstruct()` whose destruct phase ended before the
  cascade started returns `Ok(())`. The settled commit and its publication
  now run under one guard, so a cascade that starts in between drops both.
  `status()` can still read the transient or prior status until the cascade
  publishes `Disposed`. Because the settled status now commits inside that
  guard, it changes only after another thread's hub batch or drain ends: a
  `construct()` from inside that batch or drain returns
  `VmxError::ConcurrentOperation` instead of the idempotent `Ok(())`, and a
  subscriber that holds the hub while it waits for the status to settle
  waits forever.

- A leaf `ComponentVm` with `own_member` members disposes them at the same
  admitted-hook boundary as a container's children (#1164, LIFE-015). A
  `dispose()` from another thread while the leaf's construct or destruct hook
  runs publishes `Disposed` first and disposes the members after the hook
  returns. With no hook running on another thread, the members are still
  disposed before `Disposed`. A leaf without members disposes as before. The
  background construct and destruct paths and `reconstruct()` check closed
  hook admission, as `transition_with_body` already did.

- `TokenPagedComposition`: a load that finds a terminal token when it starts now
  fetches nothing (#1161, ADR-0169). A refresh or another load could commit a
  terminal token after the load command admitted the run. The load then
  refetched page 1 and appended it again, and `has_more()` stayed true. The load
  now changes nothing and does not supersede an in-flight refresh. The ad hoc
  `load_more(loader)` call is unchanged.

- `TokenPagedComposition` no longer deadlocks when a `Token::clone` waits for
  another load or refresh of the same pager (#1162). `current_token()` and
  each load cloned the stored token under the cursor lock. Every commit takes
  that lock, and since #1045 it holds the operation gate while it waits. So a
  clone that waited for a refresh to finish, or for a start while another
  commit waited, blocked forever. The pager now stores the token behind its
  own lock, which no commit takes. A reader takes the cursor lock only to copy
  that handle, and runs `Token::clone` after it releases the lock. #1278
  later removed the token lock in this release.

- The `CompositeVm` construct walk's `Current(selector)` assignment follows
  ADR-0165 (#1151). It skips a child that an add, insert, replacement or
  population has attached but not admitted, skips while disposal is pending,
  and skips on the thread whose own transaction of the composite has not
  committed. A disposal from its `on_current_changed` or current-flag
  callbacks returns at once and runs after the publication and any open
  membership transaction end, so the callback reads `Constructing` and a
  foreign add is refused meanwhile. A transfer commit clears `current` only
  while the moved child is still current, so it no longer clears a later
  selection and leaves its flag set.

- The `CompositeVm::destruct` clear holds the publication lease (#1144, Rust
  part). A disposal from `on_current_changed(None)` during destruct is
  deferred until the clear's publication ends instead of running inside the
  callback. The clear still runs while another thread holds a transaction,
  inside the composite's own transaction and while disposal is deferred.

- `FormVm` applies ADR-0174 rule 7 like the other threaded flavors, with
  the wait-for graph of ADR-0176 (spec/20 §5.5, #1160, #1170). Before,
  another thread's `approve()`, `set_model` and `revert()` ran during an
  approval's publication. Its `set_model` was queued, and its settlement
  replayed this thread's queued edits early. Now a `set_model`, `revert()`,
  approval admission, settlement or `dispose()` waits while another thread
  holds a publication scope on the form. An update holds one over its
  `errors_changed` send. A successful settlement holds one until its approval
  subscribers return. A failed settlement holds one over its eligibility
  change. An edit made in the caller's own pre-publication window also
  waits, and only then joins the caller's queue. Disposal ends every such
  wait. Each wait records an edge in the process-wide wait-for graph. A
  wait that would close a cycle does not wait. An example is a hub drainer
  that calls the form while the publisher sends on that hub. A refused
  `set_model` or `revert()` prepares, joins the publisher's queue and returns
  before it takes effect. A refused approval is admitted, and a refused
  settlement commits in its own scope. A refused `dispose()` marks the form
  disposed and returns. The last thread to end its publications tears the
  form down, and a panic in that teardown takes the replay failure route. Each
  thread keeps its own queue and replays it when its outermost publication
  ends. A `dispose()` from another thread now waits for the approval
  subscribers, so they all run. The test
  `another_threads_approval_replays_its_own_deferred_edit` is now
  `another_threads_approval_waits_and_replays_only_its_own_deferred_edit`.
  `disposal_during_an_emission_skips_the_callbacks_not_yet_invoked` now
  disposes from an approval subscriber on the approving thread.

- `FormVm::dispose` no longer completes the channels while another thread
  delivers a form notification outside a publication scope (spec/20 §5.5,
  ADR-0176, #1228). Such deliveries are an approval's admission eligibility
  change, an update's notifications after its `errors_changed` send, and the
  approve command's `approve_errors` send. Before, `dispose()` tore the form
  down at once. Now it marks the form disposed and returns. The delivering
  thread completes the hubs and disposes the commands when the delivery
  returns, as in C# and Python. A `dispose()` from that delivery's own
  observer defers in the same way.

- A validator registration on a live `FormVm` now revalidates as an update
  (spec/20 §5.5, ADR-0176, #1231). `with_validator`, `with_field_validator`,
  `with_model_validator` and `with_clearing_model_validator` revalidated at
  once, without waiting for another thread's publication scope. Their
  `errors_changed` send opened no scope. Now the revalidation waits like
  `set_model`, records its wait in the wait-for graph and sends in an update
  scope. When the wait would close a cycle, the revalidation joins the
  publisher's queue and replays there. The validator itself is registered at
  once.

- A `FormVm` approval started from another approval's settlement notification
  now runs its approval subscribers with model edits applied at once (#1160).
  Before, the outer approval's pre-publication window stayed active, so those
  subscribers' edits were deferred until the outer approval ended. Each
  settlement now saves the enclosing pre-publication state, clears it before
  its subscribers run and restores it when it ends, as C# and Python do. Edits
  made by the outer notification still wait for the outer subscribers.

- `FormVm` now queues every update made during an approval's
  pre-publication window (spec 3.30.0, ADR-0174, `FORM-039`, `FORM-040`)
  (#1168, #1050). The window opens when the post-persist commit starts. A
  `set_model` or `revert` (deny) from `reset_on_approved`, the snapshotter, a
  validator, or a settlement `errors_changed` or eligibility-change observer is
  queued and replays after the approval subscribers return. Before, a call
  from `reset_on_approved` committed at once and the reset overwrote it, and a
  deny from a settlement observer committed at once, so approval subscribers
  saw a reverted model. A queued call now prepares when it is called: a
  validator, `PartialEq` or snapshotter panic reaches the caller and queues
  nothing, and a model equal to the live one is still queued. Before, the
  call queued without preparing, so its panic surfaced only at replay, failed
  the settled approval and dropped the later queued updates. Each update now
  replays under its own unwind guard. After the last replay, the first replay
  panic resumes from `approve()`, unless a failed commit or a panicking
  approval subscriber wins. When the post-persist commit fails, the updates it
  queued replay after the failed settlement's eligibility change and before
  the failure is returned. Call-time preparation runs the validators once more
  for each queued update. Calls from other threads now wait for the
  publication instead of joining the queue (see the ADR-0176 entry).

- `CompositeVm`, `GroupVm` and `AggregateVm1`…`AggregateVm6` no longer dispose
  their children while their admitted construct or destruct hook runs on another
  thread (#1062, LIFE-015). The child cascade now runs at the hook boundary of
  the container's own disposal. A foreign `dispose()` publishes `Disposed`,
  waits for the hook, and then disposes the children. On a wait-for cycle, the
  hook's thread disposes them when the hook returns. That thread's `construct()`
  or `destruct()` then returns the first child failure, unless the call failed
  already. With no foreign hook, the children are still disposed before the
  container publishes `Disposed` (LIFE-013). A `construct()` or `destruct()` of
  the container during that cascade returns `VmxError::Disposed` and publishes
  nothing. A child walk of a disposed container starts no further child and does
  not run its selector. A `ComponentVm` child walk also stops: once the
  component is disposed, `ChildTransitions::transition` starts no member, `then`
  does not run, and both return `Ok(())`. A second `dispose()` of a
  `CompositeVm` or `GroupVm` returns `Ok(())` at once. So a child that disposes
  its parent no longer makes the parent publish `Disposed` before the remaining
  children.

- `TokenPagedComposition` no longer commits a refresh or load that a later load
  superseded (#1045). An operation started with no lock, so a load could start
  between a commit's last staleness check and its writes. The load then
  appended a page fetched for the old prefix to the new accumulator. A start
  now takes an operation gate. Each commit holds that gate from its final check
  until it has written the items and the cursor.

- `FormVm::is_dirty` on another thread no longer pairs a model and a
  snapshot that never coexisted (#1073). A reset approval replaces both in two
  steps, so a clean reset could read as dirty. An approval that advanced the
  snapshot after an edit could also read as clean. `is_dirty` now reads the
  pair again when an approval commit overlapped its reads. It still holds no
  lock while `PartialEq` runs.

- A `FormVm` approval with `reset_on_approved` now validates the reset model
  under the update lock, before it commits (#1046). Before, a validator
  registered on another thread during that validation was left out. The
  approval then committed stale errors, so an invalid reset model read as
  valid. A validator registered meanwhile now revalidates the committed model.
  A re-entrant registration during the validation makes it run again, until a
  run registers no validator.

- A `FormVm` approval started from an approval subscriber no longer applies
  the outer approval's deferred edits early (#1061). Before, the outer
  approval's later subscribers saw the edited, dirty model instead of the
  settled one. Only a thread's outermost settlement now applies the deferred
  edits, after its own subscribers have run, as C# does for nesting on one
  thread. An edit that a subscriber of the outermost approval makes still
  applies at once.

- `ServicedObservableCollection` and `KeyedServicedObservableCollection` no
  longer deliver a stale message after user code panics under a mutation
  (#1065). User code runs under a mutation: `PartialEq` in `remove`, and the
  `Drop` of an item or key that the mutation removes, replaces or clears. When
  that code mutated the collection and then panicked, the nested change stayed
  queued. The next mutation delivered it before its own change. The queued
  messages are now discarded, as they already were when a subscriber panics.

- `CompositeVm::add`, `CompositeVm::insert`, `GroupVm::add` and `GroupVm::insert`
  no longer deadlock when admission fails and a subscriber disposes the
  container (#1066). The rollback destructed the child while it held the
  membership gate. A subscriber that disposed the container from the child's
  destruct messages then waited for that gate on the same thread. The rollback
  now releases the gate first, as `replace` already did. The call returns
  `VmxError::Disposed`, and the container ends `Disposed`.

- A cross-thread `dispose()` of a `CompositeVm`, `GroupVm` or fixed aggregate
  no longer hangs when its wait would close a wait-for cycle (ADR-0153,
  ADR-0167, #1058). Before, two threads that each held one container's
  membership transaction and disposed the other's container waited for each
  other forever. Transaction owners and disposal waits are now recorded in one
  process-wide wait-for graph. The disposal that would close a cycle records
  the intent and returns, and the transaction owner disposes the container
  when its transaction ends. If that owner's `add` has not admitted its child
  yet, the `add` returns `VmxError::Disposed` and rolls the child back. A
  disposal that closes no cycle still waits for the transaction.

- The summary line of `ModalVm::open()` now says that the call has no effect
  and does not reopen a dismissed modal. Before, it said that the call marks
  the modal as open (#799).

- Rustdoc now matches current behavior (#790). The `ValueStream` type doc says
  that `ValueStream::new` replays the current value and `ValueStream::hot` does
  not, with a doctest. `AsyncRelayCommand::execute` (inherent and trait) points
  to `error_stream()` for failures. The `FormVm` type doc states that a
  validator registration after `dispose` has no effect. The `background_errors()`
  docs on the composites, the group and the aggregates describe the deferred
  failures the stream carries, not only those that settle after the call
  returns. The parity ledger limits "no join of an in-flight child" to
  `AggregateVm1`–`AggregateVm6`.

- A `FormVm` reader on another thread no longer pairs one model with another
  model's errors. Before, `set_model` and `revert` installed the model before
  its errors. An approval reset installed the errors before the model. So
  `is_valid()` could report the wrong validity. Now, once a reader sees the new
  model, `is_valid()`, `can_approve()`, `errors()`, `error_map()`, and
  `field_error()` report that model's errors, or a later model's. Readers still
  hold no lock while `PartialEq` or a validator runs (#770).

- `MessageHub` delivery no longer locks the hub before each subscriber to
  check that it is still attached. Each subscriber now carries an active
  flag. Unsubscribing, dropping the `Subscription` and disposing the hub clear
  the flag under the hub lock, and delivery reads it before each handler. A
  subscriber detached by an earlier handler of the same message is still
  skipped, and a handler that detaches itself still finishes its message.
  Delivery also marks the hub as delivering once per message instead of once
  per handler. A detached handler still drops right after its own turn,
  outside that mark, so its `Drop` sees the same state as before. A release `send` to 100 subscribers drops from about 1,650 ns
  to about 570 ns. Before #636 it cost about 540 ns (#766).

- `ObservableDictionary` and `ObservableMultiDictionary` lookups, and
  `remove(&item)` on `ServicedObservableCollection` and
  `KeyedServicedObservableCollection`, no longer copy every stored key or
  item on each call. They compare against a shared copy-on-write snapshot,
  still with no VMx mutex held, and a write copies only while a snapshot is
  in use. A release `get` over 5,000 `String` keys drops from about 87,000 ns
  to about 4,700 ns, the cost before #636. Inserting a key that is already
  present now drops the argument key after the lock is released (#765).

- The documentation of `HierarchicalVm::construct` and
  `HierarchicalVmBuilder::eager_children` no longer claims all descendants. The
  option applies to this node's children only. It continues deeper only
  through children that are eager themselves (#759, ADR-0156).

- `DiscriminatorVm::active_key_changes()` ends on the active key when a
  newer setter commits between a setter's commit and its publication: on
  another thread, or from the replaced key's `Drop`. The older setter's key
  is then skipped on the stream; `active_changed()` still sends one message
  per effective change (#752).

- `DerivedProperty::recompute` no longer loses an update that commits while
  its transform runs. Concurrent `recompute` calls now run one at a time, so
  each transform receives the previous result. A source update that commits
  during a transform wins over the transform's stale result. No lock is held
  while subscribers run, and the last value that `value_changes` publishes is
  the stored value. A commit no longer lands after `dispose()` returns (#751).

- A `CompositeVm`, `GroupVm`, or fixed-slot aggregate that waits for a
  background child no longer leaks when its last handle drops without
  `dispose()` and the child never settles. Queued child steps, the settle
  callback on the awaited child, the start-record waiter, the composite's
  selector step, and the deferred construct of `reconstruct()` and the
  reconstruct command now hold the container weakly. The container, not the
  callback, keeps the awaited child. Before, these references formed cycles,
  so the container and its children were never freed. A container that
  nothing references any more (no handle and no command) abandons its
  transition; the child still settles. A command handle alone still lets
  an aggregate's deferred reconstruct complete (#750).

- `CompositeVm::clear()` publishes the current child's `is_current` change
  after it releases the membership gate. Before, a hub or `property_changed()`
  subscriber that disposed the composite from that notification blocked on
  the gate its own thread held, and `clear()` never returned (#749).

- The blanket `Reconstructable::reconstruct` now waits for a deferred
  destruct and then constructs again, as the inherent `reconstruct` does.
  Before, it called `construct` while the destruct was still in flight,
  ignored the `ConcurrentOperation` error, and left a background component,
  or a container or aggregate with a background child, `Destructed` (#748).

- `ServicedObservableCollection::remove` and
  `KeyedServicedObservableCollection::remove` that find no match deliver a
  change their `PartialEq` made to the collection before they return. Before,
  that change waited in the delivery queue until a later mutation drained it,
  or was never delivered (#747).

- `ManualDispatcher::drain_foreground` and `drain_background` release the
  queue lock before each action runs, as `drain()` does. Before, an action
  that dispatched to the same queue, such as a background hook that
  constructs another background VM, blocked on that lock and the drain never
  returned (#746).

- `CompositeVm` and `GroupVm` with `auto_construct_on_add` no longer
  publish `Constructed` while a child added after the construct walk's last
  late scan is still `Constructing` (#744, spec/02 §6, spec/06 §5.1). Before,
  an add that read `Constructing` after that scan started its child with no
  record the walk would wait on. The walk's record scope now stays open
  until it seals: after the selector runs (once), the walk scans again under
  the membership gate and joins any child an add started meanwhile. With none
  left, it flips the container to `Constructed` in that same gated section,
  so a later add follows the add-after-`Constructed` rule, and the container
  publishes `Constructed` once, as before. Until that publication starts,
  `status()` reads `Constructed` but the transition is still in flight:
  `can_construct()`, `can_destruct()`, `can_reconstruct()` and the
  reconstruct command report `false`, and `construct()` and `destruct()`
  return `ConcurrentOperation`, as during `Constructing`.

- The construct walk of `CompositeVm` and `GroupVm` no longer rolls the
  container back when it reaches a child that a cross-thread add attached
  during `Constructing` but has not started yet (#743, spec/06 §5.1). Before,
  the walk found that child `Destructed` and failed. Now an add that will
  auto-start its child registers a start record as it attaches the child, and
  marks it done right after its construct attempt, before it publishes the
  collection change. The walk never starts a late child: it waits for that
  attempt and then joins the child. A late child without a record (for
  example, one added while `auto_construct_on_add` was off) is skipped. The
  walk no longer reads the flag at all, so `set_auto_construct_on_add(false)`
  during the walk no longer makes it fail on a child added later. A late child
  whose construct fails still rolls the container back, and its add fails
  and is undone. The walk scans for late children under the membership gate,
  so it never sees a child whose add has not registered its record yet. Each
  walk keeps its records in its own scope, which ends with that walk, so a
  failed or superseded walk never takes or clears a later walk's records, and
  an add after the walk's last scan keeps no record.

- `FormVm` replays a model edit deferred during an approval settlement even
  when an approval subscriber panics, then lets the panic continue to the
  `approve()` caller, as the other flavors do in `finally`. Before, the edit
  was skipped and the next successful approval replayed it over newer edits
  (#740).

- `RelayCommand`s built from clones of one `RelayCommandBuilder` share their
  action, but a nested call deferred between them now uses its own command's
  disposal state. Before, a deferred call ran after
  its own command was disposed, or was dropped when the outer command was
  disposed (#739).

- A component whose lifecycle hook panics now releases its settle waiters as
  the panic unwinds. Before, a `CompositeVm` or `GroupVm` waiting on a
  background child whose `on_dispose` hook panicked stayed `Constructing`,
  and its later `construct()` and `destruct()` returned
  `ConcurrentOperation`. `transition_with` and `reconstruct` release the
  waiters through a drop guard; the panic still reaches the caller (#738).

- A container no longer deadlocks when a background child settles and a
  queued child step owns the last handle to a view-model. Settling, starting a
  transition and rolling one back now drop the cleared settle queue after the
  hub and container locks are released. Before, dropping the composite while a
  failing background child settled, or removing a queued child and dropping
  its handle, blocked the hub (#701).

- `GroupVm::construct`, `reconstruct()` and the reconstruct command no longer
  deadlock when a child hook or hub subscriber adds a child or calls
  `set_auto_construct_on_add` during the construct walk. The group reads its
  auto-construct flag before the walk, as `CompositeVm` does. Before, the walk
  held the flag's lock, so the re-entrant call waited forever (#702).

- Disposing a `CompositeVm`, `GroupVm` or aggregate while it waits on a
  background child no longer deadlocks when a queued child step owns the last
  handle to a removed child whose model `Drop` reads the container. The
  abandoned settle queue now drops after the container's core lock is
  released (#741).

- `CompositeVm` no longer deadlocks when its current selector, its
  `on_current_changed` callback or a hub subscriber to `current` re-enters the
  composite. The selector and callback are cloned out before they run. A
  callback fired by `construct()`, `reconstruct()`, the reconstruct command or
  `destruct()` can now change the selector or the current child, and any
  callback can replace itself. A callback fired by `set_current` still gets
  `OwnershipTransactionInProgress` if it changes the current child
  (spec/06 §3.2). Before, each call ran under the mutex that stores it (#716).

- `FormVm::approve` no longer persists an invalid model while another thread
  calls `set_model`. Admission now checks validity, marks the approval in
  flight and captures the model under the form's update lock, which
  `set_model` also takes. Before, an edit could commit between the check and
  the capture, so the persister, the snapshotter and `on_approved` received a
  model the validators reject (#719).

- A `TokenPagedComposition` built with `with_auto_construct_loader` no longer
  commits a load or refresh that an item's construct hook superseded. The
  load and refresh tasks now check the operation generation and disposal
  before each item's construct and again before the commit. A stale operation
  constructs no further items, commits nothing and publishes nothing
  (spec/21 §6.2), and a construct hook that disposes the pager also stops the
  loop. Items it already constructed are dropped without a destruct, as in
  the other flavors. Before, the tasks checked the generation only before the
  construct loop (#720).

## [0.35.0] — unreleased source version

### Added

- `CompositeVm`, `GroupVm`, `ModeledCompositeVm`, and `AggregateVm1` to
  `AggregateVm6` expose `background_errors()`, like `ComponentVm`. The stream
  reports a background child failure that rolls the container back
  (spec/11 §2, ADR-0130).
- `VmNode::when_lifecycle_settled` and `LifecycleSettleCallback` are
  documented. A user `VmNode` wrapper can forward the hook so its container
  waits for a background child. A wrapper that does not forward it still works:
  the container accepts the child while it is in flight, as before.
- `DiscriminatorVm::active_key_changes()`, a `ValueStream<K>` that carries the
  new active key with each effective change, as DISC-002 requires. The
  existing `active_changed()` hub still signals changes but carries no key.
  The key stream publishes before the hub, so a hub subscriber that changes
  the key again leaves the stream on the active key.
- `ConfirmationVm::dismiss()`, `dismiss_command()`, `notification()`,
  `remaining_time_ms()`, `opacity()`, and `advance_by_ms()`. Dismissing a
  confirmation resolves it with `Approve`, and its lifespan expiring leaves it
  pending (spec/16 §7).
- `ObservableMultiDictionary::add()`, which rejects an existing key pair,
  `clear()`, which publishes one `Reset` (also when empty, as in every
  flavor), and `entries()`, an insertion-ordered snapshot (spec/21 §4).
  COL-010..012, COL-014, COL-015, and COL-022 now exercise the two-key
  dictionary instead of the single-key one.
- `Command::as_async()`, a provided trait method that returns a command's
  awaitable entry point, or `None` for a synchronous command. Calling it makes
  one execution attempt whose `AsyncValue` settles when the attempt completes;
  an attempt the command does not admit settles `Ok(())` at once.
  `AsyncRelayCommand` and `ConfirmationDecoratorCommand` provide it, and
  `Arc<T>` forwards it (ADR-0145) (#355).

### Changed

- An awaited `ConfirmationDecoratorCommand::execute_async()` now completes when
  an asynchronous inner command's operation finishes, invoking it exactly once
  through `as_async()`; a nested confirmation is awaited end to end. An inner
  failure reaches the awaiter instead of the inner's error stream:
  `ConfirmationExecution::join()` returns it as `Err(Box<VmxError>)`, which
  downcasts to the original error, and the decorator's `as_async()` entry point
  returns it as `Err(VmxError)`. The fire-and-forget `execute()` is unchanged
  (`CMDD-014..017`, ADR-0145, spec 3.29.0) (#355).

### Fixed

- A background child that fails before its `CompositeVm`, `GroupVm`, or
  `AggregateVm1`–`AggregateVm6` container's own construct or destruct action
  returns no longer leaves the container at its target status. The container
  previously published the rollback status and then its target status (for
  example `Constructing`, `Destructed`, `Constructed`). It now records the
  failure, skips the remaining child steps, and publishes one rollback status
  when the action returns. The failure goes to `background_errors()`, the same
  as a child that fails after the action returns.

- With `auto_construct_on_add(true)`, a child added to a `CompositeVm` or
  `GroupVm` while it is Constructing is no longer left Destructed while the
  container reaches Constructed (spec/02 §6). The add now constructs a
  Destructed child at once and leaves a Constructing or Constructed child
  alone. The construct walk, including the one `reconstruct` runs, joins
  without restarting it a member that is already Constructing, for example one
  added by the container's construct hook. It also joins each member added
  during the walk. The container stays Constructing until that child settles.
  If a child added during the walk fails, the container rolls back once and
  reports the failure. A child added after the walk ends is constructed but
  not awaited. Nothing changes with auto-construct off.

- Disposing a `MessageHub` subscription, dropping it, or disposing the hub no
  longer deadlocks when a subscriber's handler owns the last reference to
  another subscription on the same hub. Removed handlers, completions, and
  queued messages are now dropped after the hub's lock is released. The same
  applies to `ValueStream` subscriptions and disposal, and to the
  `property_changed()` stream.

- A user value or closure whose `Drop` reads or mutates its owner no longer
  deadlocks when VMx replaces, discards, or clears it. Replaced form field
  validators and disposed form validators, invalidated hierarchical children
  and parked batch items, replaced composite selectors, current-changed
  callbacks, filtered predicates and filtered current items, cleared composite
  and group children, removed `AggregateChangeStream` entries, replaced
  `PagedComposition` sources, replaced `ValueStream` and `DerivedProperty`
  values, and replaced `AsyncResourceVm` states are now dropped after the
  owning lock is released.

- A hub subscriber disposed by an earlier subscriber while a message is being
  delivered no longer receives that message, as in C#, Python, and
  TypeScript. A subscriber that disposes itself still finishes the message it
  is handling.

- Every published lifecycle status change (construct, destruct, reconstruct,
  dispose, and rollbacks) now raises the local `status` and then
  `is_constructed` notifications on `property_changed()` after the hub
  `ConstructionStatusChanged`, as the other flavors do (spec/01 §1, spec/02
  §6). They are local only; no hub `PropertyChanged` is sent for them.
  Before, Rust raised neither.

- `AggregateVm1` to `AggregateVm6` `reconstruct_command()` runs
  `reconstruct()`, so slot factories re-run and replaced children are
  disposed (spec/05 §5, spec/08 §4). Before, the command destructed and
  constructed the current slots in place.

- Fixed aggregates reject a factory candidate that is the aggregate itself or
  one of its ancestors with `VmxError::OwnershipCycle` before any slot commits
  (spec/08 §2, §4). Before, the aggregate became its own slot and parent,
  failed with `ConcurrentOperation`, and every later construct failed with
  `InconsistentParent`.

- `ObservableDictionary` and `ObservableMultiDictionary` hub `Add` messages
  carry the insertion index in `new_index`, as the other flavors do
  (spec/21 §2.4). Before, every action sent `None`.

- `DerivedProperty::set_value` reports a disposed property and a rejected value
  with separate messages. Before, both said "derived property is read-only".

- `FormVm::dispose` no longer publishes `ConstructionStatusChanged`
  (`Disposed`) on the form's hub. The hub carries only the spec/20 §8
  messages, the model `PropertyChanged` and `FormReverted`, as in the other
  flavors.

- `Reconstructable::reconstruct` does nothing outside Constructed, as the
  lifecycle rule and `can_reconstruct()` say. Before, it constructed a
  Destructed node (spec/14 §2.3).

- `reconstruct()` on a component, composite, group, or aggregate returns
  `ConcurrentOperation` during another transition and `Disposed` after
  disposal, as the lifecycle core does (spec/02 §2.1, LIFE-008). Before, these
  wrappers returned `InvalidLifecycleTransition` for both.

- `CompositeVm`, `GroupVm`, `ModeledCompositeVm`, and `AggregateVm1` to
  `AggregateVm6` stay Constructing or Destructing until every background child
  settles. Then they publish their own terminal status (spec/02 §6). Children
  still transition in order. The composite's current selector runs after the
  last child. A child that settles at any other status rolls the container
  back (LIFE-014). Disposing a container while it waits publishes no rollback
  and no terminal status. `reconstruct` constructs after a deferred destruct
  settles. All-synchronous emission order does not change. A synchronous child
  that returns `Ok` but is not at the target status now fails the container,
  as in C# and TypeScript (for example, an observer that destructs the child
  from its Constructed message).

- User `PartialEq` code no longer runs while a VMx mutex is held, so an `eq`
  that reads its owner returns instead of deadlocking. These operations now
  compare copies outside the lock: `ComponentVm::set_model`, serviced and keyed
  collection `remove`, `ObservableDictionary` and `ObservableMultiDictionary`
  key lookups, `DiscriminatorVm` key changes and `is_active`, and
  `TokenPagedComposition` refresh. Each commit checks a generation or revision
  and searches again if the state changed. Replaced and removed values are
  dropped after the lock is released. Semantics and emission order do not
  change.

- User `Drop` code no longer runs while a VMx mutex is held, so a value whose
  `drop` reads its owner returns instead of deadlocking.
  `DiscriminatorVm::clear_modals` and `dispose` release saved modal keys, and
  `ServicedObservableCollection::clear` and `replace_all`,
  `KeyedServicedObservableCollection::clear`, `replace_all`, `upsert`,
  `replace`, `remove_at`, and `remove_key`, and `ObservableList::clear` and
  `replace_all` release old items and captured keys, only after the lock is
  released. Emission order is unchanged.

- `NotificationVm::advance_by_ms` and `ConfirmationVm::advance_by_ms`
  saturate the elapsed clock. A large advance used to overflow: a panic in
  debug builds, and in release builds a wrapped clock that left the
  notification undismissed.

- `HierarchicalVm::try_children` returns an error when the children factory
  re-enters materialization on its receiver (for example through `is_leaf`),
  instead of panicking.

- Documented the panics of `HierarchicalVm::children`, `is_leaf`, `is_first`,
  `is_last`, and `TreeNode::children_nodes` (the fail-fast accessor of spec/18
  §4 and ADR-0127; `try_children` is the fallible one), and of
  `DerivedProperty::from_sources` and `from_sources_with_write_back` on an
  empty source list.

- `SearchableState::search` announces the projection on `filtered_changed`, as
  the pushed filtered output of the other flavors does, including after the
  source signal is disposed (SRCH-005).

- `DecoratorCommand` runs its post-action once when the inner command panics,
  then continues the panic (CMDD-013, spec/04 §8.4).

- `FormVm::with_validator` keys each registration's errors separately, so a
  second whole-model validator no longer replaces the first one's errors, and
  a registration after dispose is inactive (spec/20 §10).

- `HierarchicalVmBuilder` defaults an unset hint to `Some("")`, like the other
  builders (spec/10).

- Rustdoc for `AsyncRelayCommand::with_can_execute` (it replaces the predicate)
  and for `ValueStream` subscriptions on a hot stream (no replay) now matches
  the behavior.

- `CompositeVm` and `GroupVm` membership for `AggregateChangeStream` now comes
  from a local children stream that precedes the hub and is not deferred by a
  hub batch. Before, a member added and changed inside `hub.batch` lost its
  first item change (AGCH-002). A membership pulse now arrives inside the
  container's ownership transaction in a hub batch too, so an observer that
  mutates the container from that pulse gets
  `Err(OwnershipTransactionInProgress)`, as it already did outside a batch.

- A panic in a fire-and-forget `AsyncRelayCommand::execute()` run reaches
  `error_stream()` as `VmxError::Other("command panicked: …")`, as for
  `ConfirmationDecoratorCommand` (spec/04 §10.4, ADR-0137). Before, it was
  lost on the worker thread.

- `FilteredCompositeVm::current()` reconciles the selection when the source's
  membership changed since the last reconciliation, so a current item that
  the source removed or cleared follows the cursor policy (COMP-032,
  COMP-033). An explicit `set_current(None)` stays cleared until the next
  source change. `move_next_visible()` after such a removal now starts from
  the reconciled item, as in the subscribed flavors.

- `CompositeVm` and `GroupVm` collection and `Count` messages carry the
  container's name as `sender_name` instead of `"ObservableList"` (ADR-0120).

- An `AsyncRelayCommand` built with `trigger(...)` and dropped without
  `dispose()` is freed. Its trigger subscription captured a full clone of the
  command, so the trigger hub kept the command and its task alive. This also
  freed a dropped `TokenPagedComposition`.

- `DerivedProperty::recompute` releases the value lock before it runs the
  transform, so a transform that reads `value()` no longer deadlocks.

- A disposed `FilteredCompositeVm` ignores `set_predicate`, `set_current`,
  `set_cursor_policy`, `refresh`, `refresh_scores`, and the visible navigation
  methods, so it stays frozen as the disposal contract states (DISP-006).
  `dispose()` first applies an unread source change, and the cursor policy
  when the predicate now hides the current item, so the frozen current item
  is a member of the frozen projection.

- A disposed `CompositeVm` or `GroupVm` returns `Err(VmxError::Disposed)` from
  `remove`, `remove_at`, and the selection methods, and `clear()` does
  nothing, as `add`, `insert`, and `replace` already did (and `move_item`
  now does, see below). An async selection queued before `dispose()` does
  not run afterwards.

- `FormVm` validators registered after `dispose()` are inactive, as the type
  documentation states; before, they revalidated the disposed form.

- A disposed view model ignores `expand`, `collapse`, and
  `toggle_expansion` (disposal contract).

- An approval subscription disposed by an earlier subscriber during the same
  emission releases its captured state at once, not at the end of the
  emission (ADR-0139).

- A post to a disposed `NotificationHub` returns a pending result without
  replacing a stored terminal reaction (DISP-004).

- `NotificationHub` keeps pending notifications in post order. Before, it
  ordered them by creation identity (spec/16 §2.1).

- `NotificationVm::is_resolved` reports a hub-side resolve that used the
  `Pending` reaction (NOTIF-015). Hub disposal neither resolves nor
  unresolves the VM.

- `CompositeVm::move_item` and `GroupVm::move_item` return
  `Err(VmxError::Disposed)` after disposal instead of reordering the children.

- A disposal deferred behind an admitted lifecycle hook (same-thread or
  cyclic) now disposes the commands of `ComponentVm`, `CompositeVm`,
  `GroupVm`, and `AggregateVm1..6` only after the hook, owned resources, and
  streams finish, as on the immediate path (spec/02 §2.4, §7). A second,
  concurrent disposer also leaves them to the thread that completes the
  disposal.

- `FormVm::approve()` no longer calls the persister when an approve-command
  `can_execute_changed` handler disposes the form during admission. The
  approval is refused and its in-flight mark is cleared (spec/20 §5.3).

- `ModalVm` keeps its first result: `open()` no longer re-arms a dismissed
  modal, so a later `dismiss` cannot replace the stored result. The claim and
  the stored result now share one lock, so `is_dismissed()` never reports a
  dismissal before `result()` holds it (DIA-012).

- An eager `HierarchicalVm::construct()` now cascades into its children inside
  its own Constructing phase. A disposed or already-constructed parent
  constructs no child, a lazy factory failure returns an error instead of
  panicking, and the parent's Constructing message precedes its children's
  (spec/18 §3).

## [0.34.0] — unreleased source version

### Changed

- `FormVm` model updates are failure-atomic. `set_model` and deny run the
  equality comparison, the validators, and (for deny) the snapshotter on owned
  copies before changing anything; a panic in one of them unwinds to the caller
  with the model, snapshot, errors, dirty and valid state, and command state
  unchanged, no notification, and no lock poisoned or held. A failure is never
  turned into a validation error, and a panicking validator fails `build()`. A
  validator that reads the form sees the previous model. Updates are serialized
  per form by a re-entrant update lock, so another thread's edit, approval
  commit, or disposal waits for an update in progress; if a validator itself
  disposes the form or makes another edit, the interrupted update commits
  nothing and the newest edit stands (`FORM-035..038`, ADR-0144, spec 3.28.0)
  (#337).

### Fixed

- A same-thread re-entrant `execute()` on a `RelayCommand` or
  `RelayCommandOf<T>` no longer deadlocks. The command held its action's mutex
  while running it, so a nested call from the action, a `can_execute_changed`
  handler, or a hub subscriber (for example an `approve_command().execute()`
  from FormVM's approved callback, `approve_errors` subscriber, or settlement
  notification) blocked forever. Built-in commands now run a nested call inline,
  as the other flavors do. A command built from a user `FnMut` action defers an
  admitted nested call until its current action returns, still before the
  outermost `execute` returns; a call from another thread waits, a deferred call
  does not run after disposal, and a panicking action drops the calls deferred
  during it. Built-in commands called from several threads now run concurrently,
  like the methods they wrap.

## [0.33.0] — unreleased source version

### Changed

- `FormVm` admits one approval at a time. While an approval is in flight, the
  approve command's `can_execute()` is false and any other approve call through
  `approve()` or the approve command does nothing: it does not call the
  persister, change state, return an error, or emit on the approved callbacks or
  `approve_errors`. Admission marks the approval in flight and captures the
  model before raising its can-execute notification once; settlement clears the
  mark first, then publishes errors-changed if needed, one can-execute
  notification, and the outcome, so an approval started by an outcome observer
  is admitted. `set_model` and deny are not blocked. A double-executed save now
  persists once; to save again, approve after the in-flight approval returns
  (`FORM-031..034`, ADR-0143, spec 3.27.0) (#327).
- A panic in the persister or the reset settles the approval like a failure
  (the mark is cleared and one can-execute notification is raised) before the
  panic resumes on the caller (#327).

## [0.32.0] — unreleased source version

### Fixed

- A disposed `CompositeVm` or `GroupVm` no longer publishes collection changes.
  Removals, moves, clears, and a batch still open at disposal published
  `CollectionChanged` and `PropertyChanged("Count")` messages after `dispose()`;
  publication now stops when disposal starts. A disposal deferred by an
  in-progress membership transaction still publishes that transaction's
  committed changes first. The other flavors now publish container changes on
  the hub as Rust already did (`COMP-042..045`, `GRP-012..013`, ADR-0142, spec
  3.26.0) (#579).

## [0.31.0] — unreleased source version

### Added

- `MessageHub::record(capacity)` returns a `MessageRecorder` that keeps the
  newest `capacity` messages the hub accepts, records them at acceptance in
  delivery order, and counts evicted messages in `dropped()`. It never changes
  delivery, never keeps its hub alive, and stops recording when dropped,
  disposed, or when its hub is disposed (ADR-0141, #325).
- `FormVm::subscribe_approved` returns an `ApprovalSubscription`. Disposing or
  dropping it detaches that approval callback and releases its captures before
  the form is disposed, and `is_active()` reports whether it still receives
  approvals (ADR-0139, #357).
- `AsyncValuePanic`, with `AsyncValue::wait_result()` and
  `AsyncValue::try_result()`, reports the panic of the `map` or `and_then`
  callback that produced a handle (ADR-0138, #339).
- `CommandErrorStream`, returned by `AsyncRelayCommand::error_stream()` and
  `ConfirmationDecoratorCommand::error_stream()`, delivers each fire-and-forget
  failure once as the original `VmxError`. It is hot, isolates subscriber
  panics, and completes on disposal. An awaited `execute_async` still returns
  the failure and publishes nothing, and cancellation never appears. A panic
  caught by the confirmation decorator arrives as `VmxError::Other` carrying the
  panic message; `execute_async().join()` still returns the payload itself
  (ADR-0137, #330).

### Changed

- `MessageHub` no longer retains accepted messages. Before, every hub, including
  the private hubs inside commands, forms, collections, paging, and
  notifications, kept every message ever sent, even after disposal. Attach a
  `MessageRecorder` before the sends you need to inspect (ADR-0141, #325).
- `AsyncRelayCommand::execute()` starts no worker thread for a rejected call:
  no action, an execution already running, a false predicate, or a disposed
  command. `execute_async()` still returns `JoinHandle<VmxResult<()>>`; for a
  rejected call that handle comes from a short-lived thread and completes with
  `Ok(())`. `TokenPagedComposition::refresh()` and `load_next()` start no
  thread when their command rejects the call (ADR-0140, #356).
- An awaited `AsyncResourceVm` load blocks until its loader reports or the load
  is cancelled, superseded, or disposed, instead of polling every millisecond.
  Cancellation still completes the load at once while an uncooperative loader
  keeps running, and the loader's late value is still cleaned once
  (ADR-0140, #356).
- An approval callback registered after `FormVm::dispose()` is dropped at once
  instead of being retained, and a callback detached during an approval before
  its turn does not receive it (ADR-0139, #357).
- A panicking `AsyncValue::map` or `and_then` callback now settles the returned
  handle as panicked instead of leaving it pending forever. The panic propagates
  through compositions, every waker and other continuation still runs, `wait()`
  and `.await` re-raise it, and `try_get()` returns `None`.
  `ConfirmationDecoratorCommand::execute_async().join()` returns a panicked
  confirmation's payload instead of blocking, and fire-and-forget `execute`
  publishes it on `error_stream()` (ADR-0138, #339).

### Deprecated

- `MessageHub::history()`, which is now always empty; record with
  `MessageHub::record(capacity)` and read `MessageRecorder::messages()` (#325).
- `FormVm::on_approved`, which cannot be detached before the form is disposed;
  use `subscribe_approved()` (#357).
- `AsyncRelayCommand::errors()` and `ConfirmationDecoratorCommand::errors()`,
  whose `Message::Custom { name: "error" }` marker carries no cause. They still
  announce every failure; use `error_stream()` (#330).

### Fixed

- `TokenPagedComposition` refresh keeps `items()` and `current_token()`
  describing one loaded prefix. A refreshed first page that matches a longer
  accumulator keeps the prior continuation, so the next load no longer refetches
  and duplicates page two. A matching page as long as the accumulator adopts the
  refreshed token, and an empty or terminal first page shorter than the
  accumulator replaces it. A load or refresh that finishes after a later one
  started now commits nothing, in both constructor paths and in `load_more`, as
  in the other flavors (`COL-065`, ADR-0136, spec 3.25.0) (#326).

## [0.30.0] — unreleased source version

### Added

- `FormVm::with_clearing_model_validator` and
  `FormVmBuilder::clearing_model_validator` accept model validators returning
  `BTreeMap<String, Option<String>>`: `Some(error)` sets a field error, `None`
  clears an error from a field validator or an earlier model validator, and an
  omitted field keeps its entry. The string-map `with_model_validator` /
  `model_validator` remain as the compatibility path and wrap every entry in
  `Some` (#333).
- `AsyncRelayCommand` implements `Command`, so it can be stored as
  `Arc<dyn Command>` and wrapped by `CompositeCommand`, `DecoratorCommand`, and
  `ConfirmationDecoratorCommand`. The trait methods delegate to the inherent
  ones: `execute` starts fire-and-forget execution without waiting for the body,
  failures are reported once on `errors()`, and eligibility and
  `can_execute_changed` are shared with the inherent surface (#344).
- `CompositeCommand::dispose()` and `DecoratorCommand::dispose()` make the
  wrappers inert; clones share disposal state, as `ConfirmationDecoratorCommand`
  clones already do (ADR-0134).
- A `CommandExt` trait provides `confirm`, `precede_with`, `succeed_with`, and
  `wrap_with` on every `Command + Clone + 'static`, so the wrapper a fluent
  helper returns chains further. `Arc<T: Command + ?Sized>` implements
  `Command`, which lets non-`Clone` commands and `Arc<dyn Command>` use the
  helpers, and `NO_HOOK` / `NO_PREDICATE` make absent `wrap_with` arguments
  usable without type annotations. `RelayCommand`'s inherent helpers remain and
  delegate to the trait (#358).
- `TokenPagedComposition::dispose()` now terminally disables its owned
  load-more and refresh commands and prevents in-flight loaders from committing
  pager state; loader-returned items remain caller-owned.

### Changed

- `TokenPagedComposition` now exposes single-flight `AsyncRelayCommand`s for
  loading and refresh, publishes eligibility changes as token state changes,
  and always starts and refreshes from the canonical initial/terminal `None`
  token. The legacy constructor token argument remains accepted but is ignored.

### Fixed

- A disposed `ConfirmationDecoratorCommand` now reports `can_execute() == false`,
  and disposed composite and decorator wrappers run no inner work, keep an
  admitted pre/post pair balanced, and ignore a confirmation that resolves after
  disposal (`CMDD-011..013`, ADR-0134).
- Refresh deduplication once again compares a fresh first page with the matching
  accumulator head, preserving already accumulated later pages.

## [0.29.0] — source version of 2026-08-03, not tagged

### Added

- `Dispatcher::dispatch_background`, `DefaultDispatcher`, and independently
  drainable foreground/background `ManualDispatcher` channels.
- `ComponentVmBuilder::background` and options parity for asynchronous
  construct/destruct hooks with foreground terminal publication.
- Mutable and read-only component builders preserve reusable
  `on_construct`/`on_destruct` callbacks alongside background configuration.
- `ReadonlyComponentVmBuilder` background parity and the event-only, hot typed
  `background_errors()` lifecycle-failure stream.

### Fixed

- `THR-002` now exercises genuine background lifecycle work, including
  disposal supersession and foreground rollback publication.
- Synchronous construct/destruct publication completes before return, while
  reconstruction remains a synchronous atomic destruct/construct operation
  even when background hooks are enabled.
- Background rollback delivers its status, original error, and deferred stream
  completion in order under re-entrant disposal.
- Re-entrant disposal from a background hook preserves disposal-hook errors and
  converts disposal panics to a stable typed error before stream completion.
- Rejected background or foreground scheduling restores the prior state instead
  of stranding an in-flight lifecycle; default workers are created before VM
  admission for the same guarantee.
- Synchronous lifecycle panics now roll back before unwinding. Disposal hook
  errors or panics emit one terminal status, finish owned/stream/command cleanup,
  and cannot abort later siblings or parent cleanup in container cascades.

## [0.28.0] — source version of 2026-08-02, not tagged

### Changed

- **Breaking pre-publication correction:** `AsyncResourceVm<T, D>` now embeds
  the caller's dispatcher, exposes explicit shared-service constructors, and
  uses `status()` for ordinary component lifecycle state. Resource acquisition
  phase is available through `resource_status()` and `state().status()`.

### Fixed

- `AsyncResourceVm` now implements `VmNode` and leaf `TreeNode`, delegates the
  complete model-free component surface, publishes through its injected hub,
  and participates in composite ownership, selection, and atomic reparenting.
- Resource cleanup and command teardown now run only after the embedded
  component has admitted its terminal `Disposed` transition, so reentrant
  callbacks cannot reopen the lifecycle or observe an intermediate status.
  The consumer disposal hook is snapshotted at the same admission boundary,
  preventing command-teardown callbacks from replacing terminal work.

## [0.27.0] — source version of 2026-07-25, not tagged

### Added

- `DiscriminatorVm` now exposes `modal_depth()` and `clear_modals()` for
  explicit modal-history ownership (`DISC-007/008`, ADR-0128).
- Capability parity now includes predicate-based `Filterable<T>`, the complete
  `Pageable` navigation surface on `PagedComposition`, `Expandable::is_expanded`,
  mutable `Searchable`, and fully constructible/disposable `ExpandableState`.
- The VMx-owned reactive layer now includes typed, replaying, completion-aware
  `ValueStream<T>`; completion-aware message-hub subscriptions; and replaying
  notification pending streams, including immediate empty completion for null
  services.
- `DerivedProperty` now has one- through five-source constructors that own their
  subscriptions, automatically recompute on source changes, suppress equal
  outputs, and stop on disposal.
- `AsyncValue` now supports executor-neutral `map` and `and_then`
  continuations, with deterministic retained-continuation diagnostics.

### Changed

- A public non-modal `set_active_key` releases every saved modal frame,
  including for a same-key notification no-op, while modal close preserves
  nested LIFO restoration (`DISC-009`, ADR-0128).
- Explicit hierarchy reparenting of a detached child reports `Reparented`;
  removing a non-member from a hierarchy, group, or composite is a successful
  no-op; and fixed aggregates publish all populated-slot notifications before
  constructing any child.
- Direct form approval now gates on disposal and validity only. Strict/dirty
  gating remains on approve-command eligibility.
- The complete component VM family now exposes `view_model_type`, including
  groups, composite variants/wrappers, aggregate arities one through six,
  hierarchies, forms, and async-resource VMs. Component options and forwarding
  wrappers preserve or delegate the canonical value.
- **Breaking pre-publication correction:** confirmation-decorator
  `execute_async()` now returns the executor-neutral `ConfirmationExecution`
  future instead of `std::thread::JoinHandle<()>`, eliminating one retained
  operating-system thread per unresolved decision. Inferred `.join()` callers
  retain that call shape; explicitly typed callers must migrate to
  `ConfirmationExecution`, which also supports `.await` and `.is_finished()`.
  It intentionally has no `thread()` accessor because no native worker exists;
  `.join()` preserves the original boxed panic payload for downcasting.

### Fixed

- Expanded tree walking now uses the `Expandable` capability. Disposed
  searchable state reads as an empty term, and explicit search returns empty
  without invoking the item provider or predicate.
- Message, value, and notification streams now serialize value/terminal
  delivery, preserve synchronous resolver-thread continuation semantics, and
  isolate subscriber, continuation, mapper, and waker panics. Opposing
  cross-stream callbacks enqueue without waiting on a foreign drainer, avoiding
  callback cycles while ordinary foreign-thread sends and disposal remain
  synchronous.
- Concurrent multi-source `DerivedProperty` transforms now commit and publish
  through one serialized snapshot-revision stream, preventing an older delayed
  result from overwriting or publishing after the newer latest-at-emission
  value.
- Notification pending snapshots replay in committed order and publish before
  waiter completion. Confirmation helpers and decorators no longer retain one
  native thread per unresolved decision.
- Confirmation-decorator disposal now completes its error channel and guards
  later work. Relay-command disposal emits the optional final
  `can_execute_changed` notification before stream completion.
- Async-command predicate evaluation now reserves admission, preventing a
  reentrant execution from completing before the outer execution is admitted.
- Relay-command predicate disposal now invalidates both ordinary and
  parameterized execution admission without retaining the disposal lock across
  user code.
- The awaitable confirmation-decorator entry point now applies the inner
  eligibility gate before invoking the confirmation delegate.
- A taskless async command is now a true no-op and does not emit transient
  execution-state notifications.

## [0.26.0] — source version of 2026-07-23, not tagged

### Added

- Added the fallible `try_children()` accessor for reporting invalid lazy
  factory output without panicking.

### Fixed

- Hierarchy child factories now validate and commit their complete snapshot
  under the topology gate. `try_children()` reports duplicate, cyclic, or
  already-parented output without mutation and permits retry (HIER-031,
  ADR-0127).

- Factory hydration now clears prewarmed path caches for every attached
  descendant and rejects same-receiver structural re-entry atomically
  (HIER-031/032, ADR-0127).

- Direct reconstruction now rejects destructed, transient, and disposed VMs as
  required by the lifecycle fixture. The command, message-hub, and lifecycle
  fixture conformance tests now execute and assert every fixture scenario
  instead of merely loading those files beside marker-only examples.

- Fixed aggregates now share the same atomic per-child ownership claim as
  mutable groups and composites, preventing concurrent constructors or lazy
  reconstruction from retaining the same child under two parents. A factory
  that returns a currently owned slot is rejected before mutation. Lazy
  reconstruction also completes every validated slot swap, commits the new
  ownership registry, and publishes each slot change before returning the first
  prior-child disposal failure.

- Forwarding components now delegate the complete component surface, support
  real nested decorator layers and idiomatic hint overrides, and retain one
  canonical transferable container identity (FWD-001/002/004, ADR-0124).

- Composite transfers now finish old-remove and destination-add publication
  before resuming a failing old-current callback (COMP-041).

- Messages now expose the canonical diagnostic `sender_name` alongside Rust's
  ownership-safe `sender_id`, and async-resource replacement cleanup can start
  a newer reload without publishing the superseded completion afterward.

- Component selection now delegates through the owning selectable parent and
  exposes stable baseline commands with automatic lifecycle eligibility
  triggers; lifecycle capabilities apply to every VM node without implicitly
  opting core components into selection or expansion.

- Lifecycle publication and message-hub disposal now remain ordered and
  deadlock-free under opposing callbacks, queued completion versus disposal,
  and re-entrant terminal work. Cross-hub coordination now escapes only actual
  wait cycles and supports borrowed cyclic batches without weakening unrelated
  synchronous delivery.

- Async-resource loading revalidates its admitted operation after cleanup and
  notification. Composite/group admission, transfer rollback, population, and
  disposal snapshots share one transaction guard so concurrent/re-entrant
  mutation cannot escape; selection revalidates at dispatch, replacement
  rollback is identity-safe and non-panicking, and abandoned ownership
  transfers release their claim. Commits recheck destination disposal after
  auto-construction, and failed lifecycle compensation is returned instead of
  being hidden by the initiating population error.

- Packed crates now include the repository's byte-identical Apache-2.0
  `LICENSE` and `NOTICE` files.

- Hierarchy structural messages now include the mutation kind, affected child
  identity, and index, and parent-change notifications use Rust's `parent`
  property spelling.

- Children whose previous weak owner has been dropped can be attached to a new
  composite or group instead of retaining an unusable expired ownership handle.

- Serviced collections now serialize mutation commit with delivery admission,
  so concurrent Add positions publish in committed order without weakening
  same-thread re-entrant delivery or caller-thread hub publication.

## [0.25.0] — source version of 2026-07-14, not tagged

Implements `spec-v3.22.0` with 395/395 library conformance IDs covered.

### Added

- `AggregateVm1` through `AggregateVm6` now expose immutable builders with
  required lazy component factories, optional pre-construction slots, and the
  common name, hint, reconstruction, selection, and command surface.

### Changed

- Aggregate factories are invoked at construct time and again on reconstruct;
  all candidates are ownership-validated before any previous slot is replaced.
- Aggregate slot accessors now use idiomatic `component_1` through
  `component_6` names and return `Option<T>` because builder-created slots are
  empty before construction. The unnumbered aliases remain available.

### Fixed

- Hierarchical parent links now hold weak state, so dropping an unreachable
  materialized tree releases both parents and descendants without making
  hierarchy disposal own, detach, or dispose child lifetimes.
- Cached form and async-resource commands no longer form owner-retention
  cycles; dropping the VM and its external command handles releases captured
  persisters, loaders, validators, and cleanup resources.
- Modeled components now expose `modeled_hint()` separately from the immutable
  fixed `hint()`, so the builder's default empty fixed hint no longer masks
  model-derived text or causes CVM-004 to test the wrong property.
- Nested sends from one active message-hub callback to another hub now enqueue
  instead of waiting on the foreign drainer, preventing opposing-hub deadlocks
  while ordinary producers retain synchronous calling-thread delivery.
- The published crate now includes the repository's Apache-2.0 license text.

## [0.24.0] — source version of 2026-07-14, not tagged

Implements `spec-v3.22.0` with 395/395 library conformance IDs covered.

### Fixed

- Terminal disposal now attempts every child and the parent core before
  returning the first failure (LIFE-013, ADR-0108).
- `AggregateVm3` through `AggregateVm6` now expose every typed slot and the
  complete lifecycle, service, ownership, status, equality, and `VmNode`
  surfaces already provided by the lower arities.

## [0.23.0] — source version of 2026-07-14, not tagged

Implements `spec-v3.21.0` with 395/395 library conformance IDs covered.

### Changed

- `VmNode` parent state is now a real weak owner handle. Mutable composite and
  group attachment transfers ownership atomically; fixed aggregate slots reject
  transfers, duplicate identities, and ownership cycles (COMP-038..041,
  ADR-0107).
- `ReadonlyComponentVm` now exposes the component baseline directly and
  implements `VmNode`/`TreeNode` without revealing its writable inner VM.
- Component hints are construction-time state; the public post-construction
  `set_hint` mutation escape is removed.
- `FormVm` and `FormVmBuilder` now live in a focused forms module while
  retaining their crate-root exports.
- The disposable package consumer now recreates the crate with the committed
  lockfile enforced.

### Fixed

- Form reset publication now defers model edits requested by validation
  observers until approved callbacks have observed the pristine committed state.
- Hierarchy cache invalidation now detaches discarded children so retained
  nodes have a truthful parent and can be attached again.
- Failed lifecycle hooks publish the rolled-back construction status, and a
  failing dispose hook still completes the local property-change stream.
- Form commands are stable handles; form disposal closes commands, channels,
  callbacks, validators, and the underlying component deterministically.
- Model hints, form callbacks, validators, and snapshotters execute without
  holding their backing state locks, allowing safe reentrant reads or updates.
- Concurrent hierarchy materialization invokes its factory once, and
  concurrent reparenting preserves exactly one parent-child membership.

## [0.22.0] — source version of 2026-07-14, not tagged

Implements `spec-v3.20.1` with 391/391 library conformance IDs covered.

### Added

- `AsyncValue<T>` provides executor-neutral `Future` and blocking completion
  for dialog, notification, modal, and confirmation flows (ADR-0106).
- `make_confirm` adapts the notification hub to an async confirmation gate.

### Changed

- `DialogService`, `ModalVm::completion`, `NotificationWaiter`, and
  `ConfirmationDecoratorCommand` now model genuinely pending interactions.
- `ForwardingCompositeVm` delegates the complete collection and selection
  surface.

### Fixed

- Async-command cancellation cannot be lost during token admission.
- Command predicate panics map to `false` instead of unwinding through callers.
- Hierarchy attachment rejects cycles and transfers attached children without
  duplicating them across parents (HIER-018, ADR-0105).

## [0.21.0] — source version of 2026-07-13, not tagged

Implements `spec-v3.20.0` and keeps Rust at full library parity: 391/391
conformance IDs covered.

### Added

- `AsyncRelayCommandBuilder` now provides `task`, `predicate`, additive
  `trigger`, and opt-in `throw_on_cancel` setters.
- `AsyncRelayCommand::errors()` routes non-cancellation fire-and-forget faults;
  `VmxError::Cancelled` distinguishes the cooperative cancellation result.

### Changed

- Async command admission is atomic, panic-safe teardown always clears the
  in-flight state, default cancellation completes normally, and throwing mode
  returns `VmxError::Cancelled` through the join handle (ADR-0104).
- The Rust reactive primitive is documented and packaged as the directly
  implemented VMx-owned hot-stream facade; the unused `rxrust` and runtime-only
  `serde_json` dependencies are removed (ADR-0103).
- Application examples now commit lockfiles, enforce `--locked` CI execution,
  and declare an MSRV no lower than the library.
- A panicking async-resource loader restores the prior stable state and
  preserves the panic through the public load handle.

## [0.20.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.20.0` and keeps Rust at full library parity: 391/391
conformance IDs covered.

### Added

- `AsyncResourceVm<T>` models one cancellable async value with immutable
  Idle/Loading/Ready/Error state and load, reload, and cancel commands
  (`ARES-001..011`, ADR-0100).

### Changed

- Latest-start-wins admission rejects stale completion, optional retention
  keeps the accepted value visible, and acquisition-based cleanup releases
  discarded, replaced, stale, and terminal values exactly once.
- Corrected the declared MSRV from Rust 1.82 to 1.88 because the required
  `rxrust` 1.0.0-rc.5 uses edition-2024 let chains: Cargo 1.82 cannot parse its
  manifest and Rust 1.85 cannot compile it.
- Prepared the checked crates.io release channel with a strict package
  allowlist, Rust 1.88/stable consumers, tag/main/version gates, one-time
  bootstrap authentication, trusted-publishing migration, and public
  crates.io/docs.rs verification before release notes.

## [0.19.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.19.0` and keeps Rust at full library parity: 380/380
conformance IDs covered.

### Added

- `SearchableState::new_with_changes` and `from_items_with_changes` accept a
  `MessageHub` source signal; shared idempotent `dispose()` cancels the owned
  subscription (`SRCH-001..007`, ADR-0099).

### Changed

- Source pulses emit one `filtered_changed` invalidation without suppressing
  equal projections or owning the source/items. Source-hub disposal remains
  isolated from explicit pull search.

## [0.18.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.18.0` and keeps Rust at full library parity: 373/373
conformance IDs covered.

### Added

- `ObservableMembershipSource<T>` and `AggregateChangeStream<T>` follow
  committed membership in composites, groups, and both serviced collection
  families while reporting `Initial`, `Membership`, `Item`, or `Batch`
  provenance (`AGCH-001..010`, ADR-0098).
- `ObservablePropertySource` enables the `for_components` convenience; the
  general selector accepts custom `PropertyChangedStream` sources.

### Changed

- VM identity refcounts share one selected subscription, explicit nested
  batches coalesce aggregate output, and idempotent disposal detaches only
  aggregate-owned subscriptions without owning source items.

## [0.17.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.17.0` and keeps Rust at full library parity: 363/363
conformance IDs covered.

### Added

- `KeyedServicedObservableCollection<K, T>` adds captured-key `get_by_key`,
  `contains_key`, `upsert`, and `remove_key` while preserving indexed `get` and
  ordered serviced collection operations (`COL-056..064`, ADR-0097).
- Duplicate-key validation and final-result preflight make whole-list
  replacement and indexed rekeying atomic without requiring cloneable keys.

### Changed

- Key lookup and present-key upsert use the captured-key index; item lifecycle
  remains caller-owned and external transactions still defer only hub delivery.

## [0.16.0] — source version of 2026-07-12, not tagged

Implements `spec-v3.16.0` and keeps Rust at full library parity: 354/354
conformance IDs covered.

### Added

- A distinct `ServicedObservableCollection<T>` provides local and optional
  external hub delivery for push, first-match value removal, indexed removal,
  replacement, snapshot-based whole-list replacement, move, and clear; it is
  not an alias for `ObservableList<T>` (`COL-001..004`, `COL-048..055`,
  ADR-0096).
- Effective mutations publish the existing non-generic collection message with
  precise optional old/new positions after local observers see final state.

### Changed

- Empty clear, empty-to-empty replacement, and same-index move no-ops are
  notification-free; serviced mutations never acquire item lifecycle ownership.

## [0.15.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.15.0` and keeps Rust at full library parity: 346/346
conformance IDs covered.

### Added

- `MessageHub::subscribe_value(...)` observes selected state for one fixed sender
  ID, supports `PartialEq` or custom equality and optional immediate delivery,
  reports current/previous values, and returns a `Subscription` teardown handle.
  Re-entrant ordering, batching, unsubscription, and subscriber panic isolation
  follow the existing hub contract (`SUBV-001..004`, ADR-0095).

## [0.14.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.14.0` and keeps Rust at full library parity: 342/342
conformance IDs covered.

### Changed

- The package line advances to 0.14.0 with minimum spec 3.14.0. The Rust runtime
  surface is unchanged because ADR-0094 records TypeScript-only message
  predicate ergonomics and adds no language-neutral conformance requirement.

## [0.13.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.13.0` and keeps Rust at full library parity: 342/342
conformance IDs covered.

### Added

- Writable, read-only, and forwarding modeled components expose
  `republish_model()`, which retains model and observable hint state, skips
  assignment and hinter work, and emits one ordinary `"model"` hub/local pair
  (`CVM-010`, ADR-0093).

## [0.12.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.12.0` and keeps Rust at full library parity: 341/341
conformance IDs covered.

### Changed

- `FormVm::set_model` retains its `PartialEq` no-op gate and now publishes the
  model notification only after validation and approve-command state settle
  (`FORM-030`, ADR-0092).

### Fixed

- Deny now publishes one ordered `FormReverted` + idiomatic `"model"` pair
  instead of the embedded component's early `"model"` plus legacy `"Model"`;
  approval reset no longer leaks a component model notification.

## [0.11.0] — source version of 2026-07-11, not tagged

Implements `spec-v3.11.0` and keeps Rust at full library parity: 340/340
conformance IDs covered.

### Changed

- `ComponentVm::set_model` returns before equality, retained-state, hinting, or
  notification work after disposal (`DISP-014`, ADR-0091). The existing
  `FormVm::set_model` terminal guard satisfies the same contract.

## [0.10.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.10.0` and keeps Rust at full library parity: 339/339
conformance IDs covered.

### Added

- `ComponentVm::hub()` exposes the injected shared hub.
- `ComponentVm::own(...)` registers `FnOnce` cleanup for exactly-once LIFO
  terminal cleanup (`DISP-007..013`).

## [0.9.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.9.0` and keeps Rust at full library parity: 332/332
conformance IDs covered.

### Added

- `ObservableList::replace_all(...)` snapshots iterator input and emits one
  Reset plus cardinality-dependent `Count` (`COL-040..047`).

### Fixed

- `ObservableList::batch_update` now restores nesting after panics and suppresses
  `Count` for count-preserving batches before resuming the original panic.

## [0.8.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.8.0` and keeps Rust at full library parity: 324/324
conformance IDs covered.

### Added

- `attach_many(...)` with consumer key selectors, stable fixpoint resolution,
  non-replacing deduplication, park/reject orphan policy, structured rejection
  results, and root-owned disposal cleanup (`HIER-023..030`).

## [0.7.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.7.0` and keeps Rust at full library parity: 316/316
conformance IDs covered.

### Added

- Immutable-builder `reset_on_approved(...)` returning `VmxResult<M>` for
  declarative post-persist reset, including independent snapshots,
  revalidation, deterministic race semantics, and existing approval error
  routing (`FORM-024..029`).

## [0.6.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.6.0` and keeps Rust at full library parity: 310/310
conformance IDs covered.

### Added

- `raise_can_execute_changed()` on synchronous, parameterized, and async relay
  commands, with the previous `trigger_can_execute_changed()` retained as an
  alias (`CMD-014..019`).
- Async relay execution-start and execution-completion notifications on the
  existing command channel, completing the normative in-flight sequence.

## [0.5.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.5.0` and keeps Rust at full library parity: 304/304
conformance IDs covered.

### Added

- Shared `VmCollection<T>` and selection-specific
  `SelectableVmCollection<T>` traits.
- Atomic identity-preserving `move_item(from_index, to_index)`, `Move`
  collection actions with both indices, and VM wrapper replacement methods
  (`COL-032..039`).

## [0.4.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.4.0` and keeps Rust at full library parity: 296/296
conformance IDs covered.

### Added

- Cross-cutting disposal conformance for lifecycle owners, commands, hubs,
  interaction owners, reactive helpers, and collection/projection helpers
  (`DISP-001..006`).
- A public disposal-surface inventory documenting completion, owned teardown,
  post-dispose behavior, and second-call behavior.

### Fixed

- Lifecycle disposal now publishes its terminal `Disposed` transition exactly
  once instead of dispatching the identical intermediate and final state.
- `NotificationHub::dispose` now claims disposal atomically, so racing callers
  cannot complete subscriber snapshots more than once.

## [0.3.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.3.0` and keeps Rust at full library parity: 290/290
conformance IDs covered.

### Added

- `PropertyChangedStream` and `property_changed` accessors across component,
  container, hierarchy, aggregate, readonly, and forwarding handles provide
  the per-instance local notification surface.
- `ComponentVm::notify_property_changed` emits one hub
  `PropertyChangedMessage` followed by one local notification and becomes
  inert after disposal (`CVM-007..009`).

### Changed

- Internal component-family property setters now use the shared dual-channel
  helper after equality checks and assignment.

## [0.2.0] — source version of 2026-07-10, not tagged

Implements `spec-v3.2.0` and keeps Rust at full library parity: 287/287
conformance IDs covered.

### Added

- `MessageHub::batch` for nested, lossless FIFO transactions
  (`HUB-008..013`).
- Iterative re-entrant delivery, condition-variable serialization for
  concurrent producers, and a debug-only publish-cycle diagnostic naming
  message variants.

### Changed

- The null hub executes transaction closures while continuing to publish
  nothing.

## [0.1.0] — source version of 2026-07-09, not tagged

### Added

- Initial full-parity Rust source flavor with behavioral coverage for the 281
  library conformance IDs in `spec-v3.1.0`.
