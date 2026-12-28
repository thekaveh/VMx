# 6.10. Patterns And Anti-Patterns

This page pairs each misuse with the shipped primitive that replaces it.
Entries 1 to 12 are anti-patterns. Each gives the code shape, the cost with a
citation, the replacement in every flavor and a corrected snippet. Entries 13 to
21 are patterns: each gives when to use the shape and a snippet or a rule list.
A snippet marked `checked-snippet` is compared with a tested source by
`make docs-check`. Code shapes are illustrations and are not checked.

Counts are scoped observations. Each names its repository, and a revision where
the study gives one. Each comes from one study that used a prototype scanner or a
text search. A count shows how
often a shape occurs. It does not show that a given use is a defect. A
replacement cell that reads "none" means the flavor ships no replacement for
that entry.

## 6.10.1. A Class That Wraps A Built Leaf

**Code shape.** A class builds a leaf VM and forwards its members to it by hand.

```text
class CrawlersVM:
    leaf = <a built component leaf>    # wrapped, not subclassed
    # each member of the leaf is re-declared here by hand
```

**Cost.** The wrapper copies the leaf's surface, so each copied member can drift
from the base. The forwarding wrapper page names re-implementing the whole VM as
a pitfall, and a wrapper must forward `dispose()` itself (docs §6.2.8.6). A VM
built on the component base already has the shared lifecycle, the selection
commands and the property surface (docs §6.2.3.2). A study scanner counted 38
such classes in aws-tui at fed196e. The scanner is not published.

**Replacement.** Subclass the component base. When the leaf already exists and
the class only decorates it, use the forwarding wrapper (docs §6.2.8).

| Flavor     | Spelling                                                                                   |
| ---------- | ------------------------------------------------------------------------------------------ |
| C#         | `ComponentVMBase`, subclassed; `ComponentVM` is sealed                                     |
| Python     | `ComponentVM`, subclassed                                                                  |
| TypeScript | `ComponentVMBase`, subclassed                                                              |
| Swift      | `ComponentVMBase`, subclassed                                                              |
| Rust       | `ComponentVm`, built with `builder()`; no subclass. A decorator is `ForwardingComponentVm` |

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/expandableStateRecipes.test.ts#expansion-forwarder -->

```typescript
class TreeNodeVM extends ComponentVMBase {
  readonly #expansion = this.own(new ExpandableState());
  // The helper owns its commands; the owner only re-exports them.
  readonly toggleCommand = this.#expansion.toggleExpansionCommand;

  constructor(name: string, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name, hub, dispatcher });
    // Declare the capability: hasCapability and walkExpanded read the marker (spec 14 §4).
    declareCapabilities(this, "IExpandable");
    // The one-line forwarder: the owner publishes isExpanded (spec 14 rule 6).
    this.own(
      this.#expansion.isExpandedChanged.subscribe(() => this._notifyPropertyChanged("isExpanded")),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get isExpanded(): boolean {
    return this.#expansion.isExpanded;
  }
}
```

## 6.10.2. Hand-Written Load State

**Code shape.** A VM holds `loading`, `error` and `data` fields and sets them
around its own fetch code.

**Cost.** A hand-written flag does not follow latest-start-wins. A second start
must cancel the first, and the late result of the first must be dropped (spec 23
§6). A cancelled reload must return to the previous state, not stay `Loading`
(spec 23 §7 and §8). The async resource section states the same rules (docs
§6.5.3). A study scanner counted 16 classes with hand-written load state in
aws-tui at fed196e. The scanner is not published.

**Replacement.** `AsyncResourceVM` owns the loader, the state and the retention
policy.

| Flavor     | Spelling          |
| ---------- | ----------------- |
| C#         | `AsyncResourceVM` |
| Python     | `AsyncResourceVM` |
| TypeScript | `AsyncResourceVM` |
| Swift      | `AsyncResourceVM` |
| Rust       | `AsyncResourceVm` |

**Corrected snippet.**

<!-- checked-snippet: langs/python/tests/unit/state/test_async_resource_cancellation_recipe.py#loader-cancellation -->

```python
async def load_profile() -> str:
    # Another owner may cancel the shared request. The CancelledError that
    # reaches this loader settles the VM like Cancel; it never stays Loading.
    return await profiles.shared_request()

profile = AsyncResourceVM(
    name="profile",
    loader=load_profile,
    hub=hub,
    dispatcher=dispatcher,
    retention=AsyncResourceRetention.RETAIN_PREVIOUS,
)
await profile.load()  # Ready("ada")
await profile.reload()  # the shared request is cancelled mid-flight

assert profile.state.status is AsyncResourceStatus.READY
assert profile.state.value == "ada"  # the retained value is restored
assert profile.reload_command.can_execute()  # the next reload is admitted
```

## 6.10.3. Lifecycle Forwarded To Members By Hand

**Code shape.** A leaf's construct and destruct hooks loop over its member VMs
and call each one's lifecycle method. The leaf registers each member by hand.

**Cost.** A hand-written loop does not wait for a background member and does not
roll the parent back when a member fails (docs §6.2.3.7). The child-transition
helper is specified in spec 02 §6.1. Only a member registered with the
member-disposal helper is disposed in registration order before the parent
publishes `Disposed` (docs §6.2.3.7).

**Replacement.** Call the child-transition helper from the construct and destruct
hooks, and register each member with the member-disposal helper.

| Flavor     | Child transition                                | Member registration |
| ---------- | ----------------------------------------------- | ------------------- |
| C#         | `TransitionChildrenAsync`                       | `OwnMember`         |
| Python     | `_transition_children`                          | `_own_member`       |
| TypeScript | `_transitionChildren`                           | `ownMember`         |
| Swift      | `_transitionChildren`                           | `ownMember`         |
| Rust       | `on_construct_children`, `on_destruct_children` | `own_member`        |

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/leafMemberChildrenRecipe.test.ts#leaf-member-children -->

```typescript
class PanelVM extends ComponentVMBase {
  // Members: disposed with the panel, before the panel publishes Disposed.
  readonly chart = this.ownMember(this.#member("chart"));
  readonly table = this.ownMember(this.#member("table"));

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get #members(): ComponentVMBase[] {
    return [this.chart, this.table];
  }

  protected override _onConstruct(): void {
    super._onConstruct();
    // The panel publishes Constructed after both members constructed.
    this._transitionChildren(this.#members, true);
  }

  protected override _onDestruct(): void {
    // Reverse order; the panel's own destruct hook runs last.
    this._transitionChildren([...this.#members].reverse(), false, () => super._onDestruct());
  }

  #member(name: string): ComponentVM {
    return ComponentVM.builder().name(name).services(this.hub, this._dispatcher).build();
  }
}
```

## 6.10.4. Members Disposed By Hand

**Code shape.** A VM keeps a list of resources or subscriptions and calls
`dispose()` on each one from its own `dispose` method.

**Cost.** Owned resources are released after the parent publishes `Disposed`, in
reverse registration order (docs §6.2.3.6). A hand-written list does not follow
that order. A per-construct resource must also be released at disposal, because
disposal from Constructed does not run the destruct hook (docs §6.2.3.6 and spec
02 §2.2).

**Replacement.** `own(...)` registers a resource or a cleanup. It is released at
disposal, in reverse registration order. The snippet shows three forms: a VM, a
cleanup callback and a command.

| Flavor     | Spelling    |
| ---------- | ----------- |
| C#         | `Own(...)`  |
| Python     | `_own(...)` |
| TypeScript | `own(...)`  |
| Swift      | `own(...)`  |
| Rust       | `own(...)`  |

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/componentAuthoringRecipes.test.ts#component-authoring -->

```typescript
class MetricVM extends ComponentVMBase {
  readonly #api: MetricApi;
  readonly resource: AsyncResourceVM<Metric[]>;
  readonly refreshCommand: RelayCommand;
  #tickSubscription: Subscription | null = null;

  constructor(api: MetricApi, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "metric", hub, dispatcher });
    this.#api = api;
    // The loader runs after construction, so it can read #private state.
    this.resource = this.own(
      new AsyncResourceVM({
        name: "metric-data",
        hub,
        dispatcher,
        loader: (signal) => this.#api.fetch(signal),
      }),
    );
    // Disposal does not run _onDestruct, so also release the subscription then.
    this.own(() => this.#tickSubscription?.unsubscribe());
    // Owned: disposing MetricVM disposes the command, which is then inert.
    this.refreshCommand = this.own(
      RelayCommand.builder()
        .task(() => void this.resource.load())
        .build(),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  // A per-construct subscription starts on construct and ends on destruct.
  protected override _onConstruct(): void {
    super._onConstruct();
    this.#tickSubscription = this.#api.ticks.subscribe(() => {
      void this.resource.load();
    });
  }

  protected override _onDestruct(): void {
    this.#tickSubscription?.unsubscribe();
    this.#tickSubscription = null;
    super._onDestruct();
  }
}
```

## 6.10.5. A Hub Stream Filtered By Message Type

**Code shape.** A subscriber filters the whole hub stream by message type and by
property name.

```text
hub.messages  filter: is PropertyChangedMessage and name in watched
```

**Cost.** A hand-written filter has to match the sender by identity and the name
exactly. `whenPropertyChanged` is the canonical helper for that match, and it
matches through forwarding decorators (spec 03 §7.2). A copy that gets either
check wrong misses messages without an error (inference).

**Replacement.** The named-property subscription helper.

| Flavor     | Spelling                                                  |
| ---------- | --------------------------------------------------------- |
| C#         | `WhenPropertyChanged(...)`, an extension on `IMessageHub` |
| Python     | `when_property_changed(hub, sender, name, *names)`        |
| TypeScript | `whenPropertyChanged(hub, sender, names)`                 |
| Swift      | `whenPropertyChanged(_:_:)`, on the message hub protocol  |
| Rust       | none: no named-property filter ships                      |

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#watch-properties -->

```typescript
class HeaderVM extends ComponentVMBase {
  readonly #editor: EditorVM;

  constructor(editor: EditorVM, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "header", hub, dispatcher });
    this.#editor = editor;
    // One owned hub subscription for both watched properties.
    this.own(
      whenPropertyChanged(editor.hub, editor, ["title", "dirty"]).subscribe(() =>
        this._notifyPropertyChanged("label"),
      ),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get label(): string {
    return this.#editor.dirty ? `${this.#editor.title} *` : this.#editor.title;
  }
}
```

## 6.10.6. The Whole Hub Stream As A Command Trigger

**Code shape.** A command's trigger is the hub's message stream itself, so every
message on the hub is a trigger.

```text
RelayCommand ... triggers(hub.messages)
```

**Cost.** On each emission of any trigger, the command fires `CanExecuteChanged`
(spec 04 §4). With the whole stream as the trigger, every message on the hub
raises the event, not only the change the command depends on.

**Replacement.** A trigger built from the named-property helper. Each flavor
converts the helper's output to its trigger type.

| Flavor     | Spelling                                                                                                        |
| ---------- | --------------------------------------------------------------------------------------------------------------- |
| C#         | `Triggers(...)` takes `IObservable<Unit>`: project `WhenPropertyChanged(...)` with `.Select(_ => Unit.Default)` |
| Python     | `triggers(...)` takes the `when_property_changed(...)` observable directly                                      |
| TypeScript | `triggers(...)` takes the `whenPropertyChanged(...)` observable directly                                        |
| Swift      | `triggers(_:)` takes `AnyPublisher<Void, Never>`: map the filter to `Void`                                      |
| Rust       | none. `trigger(hub)` takes a whole hub, and no named-property trigger ships                                     |

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#named-property-trigger -->

```typescript
const saveCommand = RelayCommand.builder()
  .task(() => {
    saves += 1;
    editor.dirty = false;
  })
  .predicate(() => editor.dirty)
  .triggers(whenPropertyChanged(editor.hub, editor, ["dirty"]))
  .build();
```

## 6.10.7. A Mode Field With Boolean Getters

**Code shape.** A VM stores its mode as several booleans, such as `isEditing` and
`isViewing`, and sets them together.

**Cost.** Several booleans can hold two true values, or none. The one-key
semantics and the modal stack must then be copied by hand. Spec 22 §3 defines
both, and the discriminator page names the same pitfall (docs §6.2.9.3.8). That
a hand-written copy drifts is an inference. A study found 4 classes in aws-tui that
keep a mode this way. The count needs type information, so it is a
study count, not a scanner count.

**Replacement.** `DiscriminatorVM` holds one active key.

| Flavor     | Spelling                                              |
| ---------- | ----------------------------------------------------- |
| C#         | `DiscriminatorVM<TKey>`: `ActiveKey`, `IsActive(key)` |
| Python     | `DiscriminatorVM`: `active_key`, `is_active(key)`     |
| TypeScript | `DiscriminatorVM`: `activeKey`, `isActive(key)`       |
| Swift      | `DiscriminatorVM`: `activeKey`, `isActive(_:)`        |
| Rust       | `DiscriminatorVm`: `active_key()`, `is_active(&key)`  |

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/connectionStateRecipe.test.ts#discriminator-mode -->

```typescript
type FeedMode = "connected" | "reconnecting" | "disconnected";
const mode = new DiscriminatorVM<FeedMode>("connected");
mode.setActiveKey("reconnecting");
// One key holds the mode, so no second flag can disagree with it.
expect(mode.isActive("reconnecting")).toBe(true);
expect(mode.activeKey).toBe("reconnecting");
```

**Detected by:** review. VMx ships no analyzer rule for this shape (ADR-0438).

## 6.10.8. An Index Or Selection Flag Beside A Composite

**Code shape.** A VM stores an index, or an `is_selected` flag for each child,
next to the composite that holds the children.

**Cost.** `Current` is `null` or a member of the children collection (spec 06
§3). The collection's change events carry the index of each insert, removal and
move (spec 06 §4). Those events do not update a field that a VM stores, so after
a change the stored index can name another child (inference). The composite
section states the same rule (docs §6.2.6.6).

**Replacement.** The composite's `Current` holds the selection, and a child asks
whether it is current.

| Flavor     | Selection   | Child asks     |
| ---------- | ----------- | -------------- |
| C#         | `Current`   | `IsCurrent`    |
| Python     | `current`   | `is_current`   |
| TypeScript | `current`   | `isCurrent`    |
| Swift      | `current`   | `isCurrent`    |
| Rust       | `current()` | `is_current()` |

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/compositeRestoreRecipe.test.ts#composite-cursor -->

```typescript
const tabs = CompositeVM.builder<ComponentVM>()
  .name("tabs")
  .services(hub, dispatcher)
  .children(() => [home, settings])
  .build();
tabs.construct();
// The composite owns the selection. Ask it, or ask the child: store no index.
tabs.selectComponent(settings);
expect(tabs.current).toBe(settings);
expect(settings.isCurrent).toBe(true);
```

**Detected by:** review. VMx ships no analyzer rule for this shape (ADR-0438).

## 6.10.9. An Own Disposed Flag

**Code shape.** A VM sets `_disposed = True` in its dispose method and checks the
flag before it does work.

**Cost.** The flag repeats the `Disposed` status. A second `dispose()` is already
a no-op (spec 02 §4), and the teardown section says not to add a consumer-side
disposed flag to serialize teardown paths (docs §6.8.6). All four VMx starters
keep such a flag, a count from a text search at this revision.

**Replacement.** Read the base `Status`. VMx adds no disposed predicate
(ADR-0418), so the `Status` check is the replacement.

| Flavor     | Spelling                                   |
| ---------- | ------------------------------------------ |
| C#         | `Status == ConstructionStatus.Disposed`    |
| Python     | `status is ConstructionStatus.DISPOSED`    |
| TypeScript | `status === ConstructionStatus.Disposed`   |
| Swift      | `status == .disposed`                      |
| Rust       | `status() == ConstructionStatus::Disposed` |

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/componentAuthoringRecipes.test.ts#disposed-status -->

```typescript
// Read disposal from the base status. A second dispose() is a no-op, so no flag is needed.
function isLive(vm: ComponentVMBase): boolean {
  return vm.status !== ConstructionStatus.Disposed;
}
```

**Detected by:** review, or a text search for the flag names. VMx ships no
inspection command (ADR-0439).

## 6.10.10. A Request Property Used As A Signal

**Code shape.** A command's task sets a `*_requested` property, and another
component reacts to that property later.

**Cost.** `Execute` runs the task and returns (spec 04 §3). When the task only
sets a flag, no in-flight state covers the work that follows, so `IsExecuting`
cannot track it (inference; spec 04 §10.2). A study found 8 emit sites in aws-tui
by a name search, which was reproduced, and 10 by the study's scanner.

**Replacement.** An `AsyncRelayCommand` whose task awaits the work. To tell
another component about a request, send an application message on the hub (docs
§6.6.3.1).

| Flavor     | Spelling                                |
| ---------- | --------------------------------------- |
| C#         | `AsyncRelayCommand`                     |
| Python     | `AsyncRelayCommand`                     |
| TypeScript | `AsyncRelayCommand`, with `isExecuting` |
| Swift      | `AsyncRelayCommand`                     |
| Rust       | `AsyncRelayCommand`                     |

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/asyncResourceRecipes.test.ts#async-command -->

```typescript
const exportCommand = AsyncRelayCommand.builder()
  .task(async () => {
    await api.exportNotes();
  })
  .build();
```

**Detected by:** review. VMx ships no analyzer rule for this shape (ADR-0438).

## 6.10.11. An Import From An Implementation Module

**Code shape.** A consumer imports a module below the package, which is not part
of the public surface.

```text
from vmx.services.null_message_hub import NullMessageHub
```

**Cost.** A file move inside `vmx` breaks such an import (#1677). The Python
public surface is the set of modules that declare `__all__`. The API check
(`tools/check-python-api.py`) treats every other module as an implementation
module and records only the public ones in the baseline (public API baselines,
docs §11.3). At this revision, the VMx Python examples hold 73 imports of
non-baseline modules in 42 files, from an AST count.

**Replacement.** Import from the package root.

| Flavor     | Spelling               |
| ---------- | ---------------------- |
| C#         | `using VMx.<Area>;`    |
| Python     | `from vmx import ...`  |
| TypeScript | `from "@thekaveh/vmx"` |
| Swift      | `import VMx`           |
| Rust       | `use vmx::...`         |

The rule applies to Python only. Python's public surface is module-based, and a
deep path to a module without `__all__` is not public. Elsewhere a deep path does
not resolve: the TypeScript export map lists the root and four named subpaths,
Rust declares its modules private, and C# and Swift hide internal types with
access control.

**Corrected snippet.**

<!-- checked-snippet: langs/python/tests/unit/state/test_connection_state_recipe.py#public-import -->

```python
from vmx import NULL_DISPATCHER, ComponentVMOf, Message, MessageHub, PropertyChangedMessage
```

**Detected by:** review, or a text search for `from vmx.` imports of modules that
are not in the API baseline. #1677 adds a check for the VMx samples. VMx ships no
inspection command (ADR-0439).

## 6.10.12. A Hub Created Inside A View-Model

**Code shape.** A VM creates its own hub, or falls back to one when no hub is
passed.

```text
hub = hub or MessageHub()
```

**Cost.** A fallback hub can put one VM tree on two hubs, so the tree's messages
split (inference). The messages section names one hub per VM tree as the common
pattern and allows shared root hubs (spec 03 §3.5). A study found 4 hub sites in
aws-tui at fed196e: 3 in view-models and 1 in a widget fallback.

**Replacement.** Inject the hub through the constructor, and pass the same hub to
each child. Where a VM must send nothing, use the null hub.

| Flavor     | Null hub                  |
| ---------- | ------------------------- |
| C#         | `NullMessageHub.Instance` |
| Python     | `NullMessageHub()`        |
| TypeScript | `NullMessageHub.INSTANCE` |
| Swift      | `NullMessageHub.shared`   |
| Rust       | `NullMessageHub::hub()`   |

A private hub is correct when the tree is deliberately isolated: its messages
must not reach the application hub. A staging hub that forwards one message type,
or a private hub that serves one private member, can be correct too. Each hit
needs reviewer judgment.

**Corrected snippet.**

<!-- checked-snippet: langs/typescript/tests/unit/hierarchicalServicesRecipe.test.ts#hierarchical-services -->

```typescript
interface NavItem {
  title: string;
  children: NavItem[];
}

class NavNodeVM extends HierarchicalVM<NavItem, NavNodeVM> {
  constructor(model: NavItem, hub: IMessageHub, dispatcher: IDispatcher) {
    super({
      model,
      hub,
      dispatcher,
      // Each child gets the same services, so its messages reach `hub`.
      childrenFactory: (parent) =>
        parent.model.children.map((item) => new NavNodeVM(item, hub, dispatcher)),
    });
  }
}
```

**Detected by:** review; each hub construction needs a judgment. VMx ships no
analyzer rule for this shape (ADR-0438).

## 6.10.13. Trigger A Command From Its Own Property Stream

**Use it when** the command's enabled state depends on the VM's own properties.
Pass the VM's property stream as the trigger, so `CanExecute` is re-checked on
each change. Spec 04 §4 gives this as the typical trigger.

<!-- checked-snippet: langs/typescript/tests/unit/componentAuthoringRecipes.test.ts#own-property-trigger -->

```typescript
class SaveVM extends ComponentVMBase {
  #dirty = false;
  readonly saveCommand: RelayCommand;

  constructor(hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "save", hub, dispatcher });
    // The trigger is this VM's own property stream. CanExecute re-checks on each change.
    this.saveCommand = this.own(
      RelayCommand.builder()
        .task(() => this.#markSaved())
        .predicate(() => this.#dirty)
        .triggers(this.propertyChanged)
        .build(),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  edit(): void {
    this.#dirty = true;
    this._notifyPropertyChanged("dirty");
  }

  #markSaved(): void {
    this.#dirty = false;
    this._notifyPropertyChanged("dirty");
  }
}
```

## 6.10.14. Subscribe, Then Read

**Use it when** a subscriber needs the current value and every later change. The
imperative bridge subscribes and delivers the current value in one call, so the
subscriber does not read first and subscribe after (docs §6.6.6, spec 03 §7.4).

<!-- checked-snippet: langs/typescript/tests/unit/imperativeBridgeRecipe.test.ts#imperative-bridge -->

```typescript
const exposureSubscription = subscribeValue(
  cameraVm,
  vm => vm.model.exposure,
  exposure => { material.uniforms.exposure.value = exposure; },
  { fireImmediately: true },
);
```

## 6.10.15. Host-Scoped Ownership In A UI Host

**Use it when** a UI host creates a bridge to a VM and must release the bridge
when the host unmounts. The host owns the subscription for its own lifetime. The
mount side is the snippet in the previous entry. Register every real teardown
path and dispose unconditionally (docs §6.8.6).

<!-- checked-snippet: langs/typescript/tests/unit/imperativeBridgeRecipe.test.ts#imperative-bridge-dispose -->

```typescript
exposureSubscription.unsubscribe();
```

## 6.10.16. One Batch Around A Bulk Child Replacement

**Use it when** replacing many children should produce one change for observers.
Open a batch, make the changes, and dispose the handle in a `finally` (spec 06
§4.1, docs §6.6.7.1).

<!-- checked-snippet: langs/typescript/tests/unit/compositeRestoreRecipe.test.ts#batch-replace -->

```typescript
// One batch: observers see the whole replacement, not one event per child.
const batch = tabs.batchUpdate();
try {
  tabs.clear();
  tabs.add(settings);
} finally {
  batch.dispose();
}
```

To keep unchanged children, reconcile by key instead (spec 06 §4.5, docs §6.9.10).

<!-- checked-snippet: langs/typescript/tests/unit/compositeReconcileRecipe.test.ts#keyed-reconcile -->

```typescript
// One batch: `home` keeps its view-model and its selection, `log` is disposed.
reconcile(tabs, models, {
  itemKey: (model) => model.id,
  childKey: (tab) => tab.model.id,
  create: (model) => createTab(model),
  update: (tab, model) => {
    tab.model = model;
  },
});
```

## 6.10.17. A Composite With An Initial Selector And A Filtered View

**Use it when** the composite must select a child when it is constructed, and a
view must show a subset with its own cursor. The initial selector runs on every
construct, including reconstruct (spec 06 §3.2, docs §6.2.6.3.2). The filtered
view is spec 06 §9.

<!-- checked-snippet: langs/typescript/tests/unit/compositeRestoreRecipe.test.ts#restore-current -->

```typescript
let lastCurrent: ComponentVM | null = null;
const tabs = CompositeVM.builder<ComponentVM>()
  .name("tabs")
  .services(hub, dispatcher)
  .children(() => [home, settings])
  // Destruct reports null. Record only a real selection.
  .onCurrentChanged((tab) => {
    if (tab !== null) lastCurrent = tab;
  })
  // Runs on every construct, including reconstruct().
  .current(() => lastCurrent)
  .build();
```

<!-- checked-snippet: langs/typescript/tests/unit/compositeRestoreRecipe.test.ts#filtered-view -->

```typescript
const tabs = CompositeVM.builder<ComponentVM>()
  .name("tabs")
  .services(hub, dispatcher)
  .children(() => [home, settings])
  .build();
tabs.construct();
// The view hides settings. It keeps its own cursor over the visible children.
const visible = new FilteredCompositeVM(tabs, {
  predicate: (tab) => tab.name !== "settings",
});
```

Map Home and End to `moveToFirstVisible()` and `moveToLastVisible()`. Set
`wrap` to `true` for a menu whose arrows wrap at the ends.

The view can also order its visible items. Each flavor takes an optional comparer
at construction (Rust sets it after `new`) and through a setter: `SetComparer` in
C#, `set_key` in Python, `setComparer` in TypeScript, `setOrder` in Swift and
`set_order` in Rust. The comparer orders the items that pass the predicate, and
equal items keep source order. On a scored view, the order is descending score,
then the comparer, then source order. Setting or clearing the comparer recomputes
the view and publishes one collection `Reset` and one `Changed`. Ordering runs
after the filter and before the pager, so a pager pages the sorted items (spec 06
§9, ADR-0306).

## 6.10.18. AsyncResourceVM With A Retained Previous Value

**Use it when** a reload must keep the last value on screen. Set the retention
policy to retain the previous value. The default policy discards it at reload
start (spec 23 §8).

<!-- checked-snippet: langs/typescript/tests/unit/asyncResourceRecipes.test.ts#polling-panel -->

```typescript
class MetricsPanelVM extends ComponentVMBase {
  readonly resource: AsyncResourceVM<Metric[]>;
  readonly retryCommand: DecoratorCommand;
  readonly #poll: DelayedTask;

  constructor(
    api: MetricsApi,
    hub: IMessageHub,
    dispatcher: IDispatcher,
    scheduler: SchedulerLike,
  ) {
    super({ name: "metrics-panel", hub, dispatcher });
    this.resource = this.own(
      new AsyncResourceVM({
        name: "metrics",
        hub,
        dispatcher,
        loader: (signal) => api.fetch(signal),
        // A reload keeps the last value visible instead of blanking the view.
        retention: AsyncResourceRetention.RetainPrevious,
      }),
    );
    // Retry is a reload, offered only after a failure.
    this.retryCommand = this.own(
      wrapWith(
        this.resource.reloadCommand,
        () => this.resource.state.status === AsyncResourceStatus.Error,
      ),
    );
    // The poll runs on the injected scheduler, never through the dispatcher.
    this.#poll = this.own(new DelayedTask(scheduler));
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  // Poll while constructed: load at once, then reload every 30 s.
  protected override _onConstruct(): void {
    super._onConstruct();
    this.#poll.schedule(0, this.#tick);
  }

  // Each tick schedules the next one.
  readonly #tick = (): void => {
    const { status } = this.resource.state;
    if (status === AsyncResourceStatus.Idle) void this.resource.load();
    // Skip a tick while a load runs; a reload would supersede it.
    else if (status !== AsyncResourceStatus.Loading) void this.resource.reload();
    this.#poll.schedule(30_000, this.#tick);
  };

  protected override _onDestruct(): void {
    this.#poll.cancel();
    this.resource.cancel();
    super._onDestruct();
  }
}
```

## 6.10.19. A Consumer Smoke Test Beside The Version Pin

**Use it when** a consumer repository pins a VMx version. One test loads the
public surface and checks the versions the package reports. Keep the test next to
the pin, so an upgrade that breaks the surface fails at once. The compatibility
matrix maps each flavor version to the spec version it implements
(`compatibility-matrix.md`).

<!-- checked-snippet: langs/typescript/tests/unit/componentAuthoringRecipes.test.ts#version-pin-smoke -->

```typescript
expect(__version__).toMatch(/^\d+\.\d+\.\d+$/);
expect(__minSpecVersion__).toMatch(/^\d+\.\d+\.\d+$/);
expect(ComponentVMBase).toBeTypeOf("function");
```

## 6.10.20. An Optimistic Change With A Checked Rollback

**Use it when** a view must show a change before the server confirms it.
Apply the change at once, then send it. On failure, roll back only when no
later change replaced the value: a revision counter that advances with
every change tells. The error still reaches the command's error stream.
VMx ships no optimistic-mutation adapter, and `FormVM` approval keeps
saving first
([ADR-0369](../../../spec/ADRs/0369-optimistic-change-is-a-recipe.md)).

<!-- checked-snippet: langs/typescript/tests/unit/optimisticChangeRecipe.test.ts#optimistic-change -->

```typescript
class NoteRowVM extends ComponentVMBase {
  readonly toggleStarCommand: AsyncRelayCommand;
  readonly #id: string;
  readonly #api: NotesApi;
  #starred: boolean;
  #revision = 0; // advances with every change of `starred`

  constructor(
    id: string,
    starred: boolean,
    api: NotesApi,
    hub: IMessageHub,
    dispatcher: IDispatcher,
  ) {
    super({ name: `note-row:${id}`, hub, dispatcher });
    this.#id = id;
    this.#api = api;
    this.#starred = starred;
    this.toggleStarCommand = this.own(
      AsyncRelayCommand.builder()
        .task(() => this.#toggleStar())
        .build(),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get starred(): boolean {
    return this.#starred;
  }

  /** A value pushed by the server replaces any optimistic value. */
  applyServerValue(starred: boolean): void {
    this.#set(starred);
  }

  async #toggleStar(): Promise<void> {
    const previous = this.#starred;
    const mine = this.#set(!previous); // show the change at once
    try {
      await this.#api.setStarred(this.#id, !previous);
    } catch (error) {
      // Roll back only when no later change replaced this one.
      if (this.#revision === mine && this.status !== ConstructionStatus.Disposed) {
        this.#set(previous);
      }
      throw error; // reaches toggleStarCommand.errors
    }
  }

  #set(starred: boolean): number {
    this.#revision += 1;
    if (starred !== this.#starred) {
      this.#starred = starred;
      this._notifyPropertyChanged("starred");
    }
    return this.#revision;
  }
}
```

## 6.10.21. View State Across Sessions

**Use it when** a user expects the last selection, tab or navigation target
back after a restart. VMx ships no store or capture contract (ADR-0426); the
host owns both. Follow these rules:

1. Capture plain data from public members: ids, keys and paths, never
   view-model references or indices.
1. Version the stored value. On a missing value, an unknown version or a parse
   failure, start from the defaults and log once.
1. Restore before you subscribe the writer that saves changes, so the restore
   does not write the same value back.
1. Resolve each saved id against the current data. Drop an id that no longer
   exists and keep the default for it.
1. Restore after the view-model is constructed, through the same members a
   user action uses, so its rules and messages apply.
1. A storage failure never breaks the view: catch it, log it and continue.
1. Throttle frequent writes with a `DelayedTask` (chapter 11 §6.3), as the
   draft-autosave recipe of the FormVM page does.
