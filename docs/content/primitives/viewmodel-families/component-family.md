# 6.2.3. Component Family

## 6.2.3.1. When To Use It

Use `ComponentVM` for any addressable leaf VM that is not itself a container.
This is the default choice for note rows, notebook rows, status panels,
capability bars, and other single-node surfaces.

Reach for the modeled variant when the VM owns a domain payload, and the
readonly variant when the payload should be fixed after construction.

<img src="../../../assets/diagrams/component-family.svg" alt="Component Family Map" class="vmx-diagram" />

<p>
  <a href="../../../assets/diagrams/component-family.html">HTML</a>
  &middot;
  <a href="../../../assets/diagrams/component-family.svg">SVG</a>
  &middot;
  <a href="../../../assets/diagrams/component-family.png">PNG</a>
</p>

## 6.2.3.2. Shape And Ownership

The component family has three shipped variants:

| Variant                                               | Owns model | Model mutable | Typical use                  |
| ----------------------------------------------------- | ---------- | ------------- | ---------------------------- |
| `ComponentVM`                                         | No         | n/a           | simple leaf state            |
| `ComponentVM<M>` / `ComponentVMOf<M>`                 | Yes        | Yes           | editable or refreshable leaf |
| `ReadonlyComponentVM<M>` / `ReadonlyComponentVMOf<M>` | Yes        | No            | immutable projection         |

All variants share the same lifecycle base, built-in selection commands, and
per-instance property-changed surface. They also carry the internal `Parent`
back-reference used by selection predicates, but they never own children.

The injected hub is publicly readable on every component (`Hub` in C# and
`hub` elsewhere) but remains application-owned shared infrastructure. Disposing
a VM never disposes that hub.

## 6.2.3.3. Lifecycle And Messaging

Construction is leaf-local: there is no child orchestration. The family still
publishes the same status transitions and property-changed messages as every
other VM.

Important behavior from the spec:

- `Model` changes publish only on real value change.
- `ModeledHint` recomputes only when the model actually changes. The hint is computed
  before `Model` changes, so a failing hinter leaves both unchanged, and a `"model"`
  observer reads the new hint.
- A model assignment that begins after disposal is inert before equality,
  retained-state mutation, hint recomputation, callbacks, or either
  notification channel. The previous model and hint remain readable.
  Forwarding components and Swift's internal read-only update path inherit
  this guard.
- `SelectNextCommand` and `SelectPreviousCommand` exist for uniform surface,
  but the base leaf implementation is inert.
- `can_select()` depends on `Parent`, current-selection state, and the leaf
  being constructed.

## 6.2.3.4. Cross-Language Surface

| Concept                              | C#                       | Python                     | TypeScript                 | Swift                      | Rust                     |
| ------------------------------------ | ------------------------ | -------------------------- | -------------------------- | -------------------------- | ------------------------ |
| Unmodeled leaf                       | `ComponentVM`            | `ComponentVM`              | `ComponentVM`              | `ComponentVM`              | `ComponentVm`            |
| Modeled leaf                         | `ComponentVM<M>`         | `ComponentVMOf[M]`         | `ComponentVMOf<M>`         | `ComponentVMOf<M>`         | `ComponentVm<M>`         |
| Readonly leaf                        | `ReadonlyComponentVM<M>` | `ReadonlyComponentVMOf[M]` | `ReadonlyComponentVMOf<M>` | `ReadonlyComponentVMOf<M>` | `ReadonlyComponentVm<M>` |
| Builder entry                        | `Builder()`              | `builder()`                | `builder()`                | `builder()`                | `builder()`              |
| Property channel                     | `INotifyPropertyChanged` | `property_changed`         | `propertyChanged`          | `propertyChanged`          | `property_changed()`     |
| Shared hub                           | `Hub`                    | `hub`                      | `hub`                      | `hub`                      | `hub()`                  |
| Own until dispose                    | `Own(...)`               | `_own(...)`                | `own(...)`                 | `own(...)`                 | `own(...)`               |
| Republish model                      | `RepublishModel()`       | `republish_model()`        | `republishModel()`         | `republishModel()`         | `republish_model()`      |
| Model-change callback                | `OnModelChanged(...)`    | `on_model_changed(...)`    | `onModelChanged(...)`      | `onModelChanged(...)`      | `on_model_changed(...)`  |
| Model equality                       | `ModelEquals(...)`       | `model_equals(...)`        | `modelEquals(...)`         | `modelEquals(...)`         | `M: PartialEq`           |
| Assign and return the previous model | —                        | —                          | —                          | —                          | `replace_model(...)`     |

## 6.2.3.5. Explicitly Republishing The Retained Model

Use explicit republish when observable state reachable through the retained
model changed without a model replacement, and adapters refresh from the model
property notification. One call sends one ordinary model notification on both
channels. It does not compare or assign the model, recompute the hint, or run
`OnModelChanged` / `onModelChanged`.

Writable and read-only modeled leaves expose republish, and
`ForwardingComponentVM` delegates it to the wrapped VM. `FormVM` does not
expose it.

```typescript
// heightFields is external renderer state reachable through this cell VM.
heightFields.set(cell.coordKey, heightField);
cell.republishModel();
```

Do not use republish to hide a model replacement or a mutation that belongs in
the equality-gated setter. Assign through that setter instead. See spec/05 §3.3 for
the full contract, including disposal, null hubs, and re-entrant calls.

## 6.2.3.6. Owning Long-Lived Resources

Subclass authors can register subscriptions, commands, child view-models, and
cleanup callbacks that should live until terminal VM disposal. Swift and Rust
register a closure, for example `own { child.dispose() }` (spec 02 §2.3). The
registry drains once in LIFO order after the subclass disposal hook; one
cleanup failure is isolated, and registration after disposal cleans
immediately. Reconstruct does not drain the registry.

The view-model below owns a child resource view-model and a built command, and
subscribes to a tick stream for each construct:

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

- **Own built commands.** A command that is not owned stays executable after
  its view-model is disposed, and it keeps its trigger subscriptions until it is
  disposed itself. In Python, TypeScript, and Swift, a trigger on the owner's
  `propertyChanged` ends at disposal, because that stream completes; the C#
  `PropertyChanged` event does not. A disposed command is inert (ADR-0068).
- **Owned child view-models are disposed parent-first.** The parent publishes
  `Disposed`, runs its disposal hook, and then disposes its owned resources in
  reverse registration order. Containers do the opposite: they dispose their
  children before themselves (`LIFE-013`). To dispose a member view-model
  before the parent, register it as a member instead (§6.2.3.7).
- **Per-construct resources** start in `OnConstruct` and end in `OnDestruct`
  (or their flavor equivalents; ADR-0041 §2, §4). Disposal from Constructed does
  not run `OnDestruct` (spec 02 §2.2), so a per-construct resource is also
  released at disposal, through an owned cleanup or the disposal hook, as the
  snippet shows. A resource registered with `own` survives reconstruct. The
  helper deliberately does not expose two mutable lifetime bags.

## 6.2.3.7. Children Of A Leaf View-Model

A leaf that keeps member view-models in fields drives them with the
child-transition helper from its own construct and destruct hooks (spec 02
§6.1, ADR-0162). Do not write the loops by hand. A hand-written loop does not
wait for a background member and does not roll the parent back when a member
fails on a background scheduler. The helper:

- walks the members in the order you pass, one at a time;
- joins a member that is already constructing or destructing;
- waits for a background member before it starts the next one;
- rolls the parent back when a member fails, but does not undo members that
  already constructed;
- runs `after` once, after the members settle and before the parent publishes
  its status.

Only the construct and destruct hooks may call it. A call from anywhere else
raises the usage error. To destruct in reverse, pass the reversed list.

Register each member with the member-disposal helper. `dispose()` then
disposes the members in registration order before the parent publishes
`Disposed`, so the cascade stays depth-first (spec 02 §7.1).

While a construct or destruct hook of the parent runs on another thread, the
dispose is foreign and the parent publishes `Disposed` first. It disposes the
members after that hook returns, before its subclass dispose hook (spec 02 §7).
While the members are disposed inline, a construct, destruct, or reconstruct of
the parent fails with the lifecycle error for `Disposed` (spec 02 §7.2).

One failing member does not stop the others, and the first failure is reported
after the parent's teardown. Swift `dispose()` does not throw, so in Swift every
member is still attempted but a failing member is not reported.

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

| Flavor     | Transition helper                                                                      | Member registration        |
| ---------- | -------------------------------------------------------------------------------------- | -------------------------- |
| C#         | `CompleteLifecycleHookAfter(TransitionChildrenAsync(members, construct, after))`       | `OwnMember(member)`        |
| Python     | `self._complete_lifecycle_hook_after(self._transition_children(members, construct=…))` | `self._own_member(member)` |
| TypeScript | `this._transitionChildren(members, construct, after)`                                  | `this.ownMember(member)`   |
| Swift      | `try _transitionChildren(members, construct: …, after: …)`                             | `ownMember(member)`        |
| Rust       | <code>vm.on_construct_children(move \|walk\| walk.transition(&member))</code>          | `vm.own_member(&member)`   |

Rust has no subclassing. A Rust view-model type wraps a `ComponentVm` and gives
it walk closures with `on_construct_children` and `on_destruct_children`. Every
construct, destruct, reconstruct and reconstruct command then runs the walk
after the hook, on the background dispatcher for a background construct or
destruct. `construct_with_children`, `destruct_with_children` and
`reconstruct_with_children` run a walk for one call instead. The closure
receives a `ChildTransitions` handle: `transition(&member)` adds the next member
and `then(after)` adds the `after` step. A walk captures clones of the members,
never the component (ADR-0203).

Use a container instead when the children are a collection:

- `GroupVM` or `CompositeVM` for children of one type.
- `AggregateVM1` to `AggregateVM6` for up to six typed children. Built with
  factories, they run the factories on every construct, and reconstruct
  replaces the slots (spec 08 §2, §4).

The order in which a container constructs or destructs its children is
unspecified unless it is built with the `Reverse` destruct order (spec 02 §6,
ADR-0161).

## 6.2.3.8. Callbacks And Construction Order

- VMx calls some callbacks only after construction: an `AsyncResourceVM` loader,
  the children-models factory and mapper of a modeled composite, a `current`
  selector, and the `onCurrentChanged` callback of a composite (after each
  change of `current`). A `HierarchicalVM` children factory runs on the
  first read or structural change of `children`, or at `construct()` when
  `eagerChildren` is true. It receives the parent node, so it often needs no
  capture. Unless the subclass constructor itself calls `construct()` or
  `load()`, or reads `children`, these callbacks may capture `this` or `self`,
  including private fields.
- In Python and TypeScript, a `modeledHinter` runs inside the base constructor,
  before a subclass initializes its own fields. In every flavor, it should read
  only the model it receives. In TypeScript, a `this` capture in a hinter passed
  to `super()` compiles, but it throws a `ReferenceError`, because the hinter
  runs before `super()` returns.
- The `current` selector receives the composite in C#, Python, and
  TypeScript, an array of children in Swift, and a `Vec` of children in Rust.

The TypeScript example below reads a `#private` field from a `HierarchicalVM`
children factory passed to `super()`. No holder is needed:

<!-- checked-snippet: langs/typescript/tests/unit/componentAuthoringRecipes.test.ts#callback-capture -->

```typescript
class ListNodeVM extends HierarchicalVM<string, ListNodeVM> {
  readonly #items: readonly string[];

  constructor(name: string, items: readonly string[]) {
    super({
      model: name,
      name,
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
      // Runs on the first read of `children`, after this constructor returns,
      // so it can read #items. No holder is needed.
      childrenFactory: () => this.#items.map((item) => new ListNodeVM(item, [])),
    });
    this.#items = items;
  }

  override get type(): ViewModelType {
    return ViewModelType.Component;
  }
}
```

## 6.2.3.9. Authoring A Mutable Property

A component property has two audiences: cross-VM coordination through the
message hub and host binding through the VM's local property-change surface.
The subclass helper keeps those channels paired and ordered.

| Flavor     | Subclass helper            |
| ---------- | -------------------------- |
| C#         | `NotifyPropertyChanged`    |
| Python     | `_notify_property_changed` |
| TypeScript | `_notifyPropertyChanged`   |
| Swift      | `_notifyPropertyChanged`   |
| Rust       | `notify_property_changed`  |

The caller first determines that a change was accepted. A setter still owns its
equality check and assignment; a computed refresh runs only after its
underlying state changes. One helper call invokes exactly one hub
`PropertyChangedMessage` send, then exactly one local notification carrying the
current value. A call begun after disposal is inert, while a call admitted
before disposal completes both channels even if a hub observer disposes the VM.
Property names follow the flavor idiom (`ActiveTab`, `active_tab`, or
`activeTab`). The lower-level local-only raise primitive stays available for
framework lifecycle properties that deliberately do not publish to the hub. A
call to it after disposal is also a no-op (ADR-0223).

Ordinary top-level delivery is observed hub first. Inside a hub transaction or
re-entrant drain, the hub queues its delivery, so a local observer may run
before the queued hub observer even though the helper invoked the hub first.

```typescript
set activeTab(value: string) {
  if (this._activeTab === value) return;
  this._activeTab = value;
  this._notifyPropertyChanged("activeTab");
}
```

Do not wrap fields with a VMx property decorator or descriptor. Explicit
setters preserve each flavor's idioms and make equality, assignment, and
notification order visible at the mutation site.

The C#, Python, TypeScript, and Swift Notes Showcase viewmodels use this
helper.

## 6.2.3.10. Reacting To A Model Change

When an assignment to the model is accepted, the `onModelChanged` callback
runs, if one was passed when the VM was constructed or built. §6.2.3.4 lists
the spelling in each flavor. It runs after the `model` notification, and after the
`modeledHint` notification when the hint changed. It receives only the new
model, not the previous one. An assignment made during the `model` notification
supersedes the outer call, which then does not run the callback. See spec/05 §3.2 for
the contract.

It does not run for the initial model, for an equal assignment, for an
assignment after disposal, or for an explicit republish (§6.2.3.5).

Choose the smallest mechanism that fits:

- **Use the callback** when the reaction needs only the new model.
- **Override the setter** when the reaction must compare the previous model,
  for example to send a notification for each field that changed. Override the
  protected TypeScript `_setModel` or the protected Python `_set_model`. Read
  the previous model, call the base setter, and return when the model did not
  change. The base setter applies the disposal and equality guards, so the
  override does no work on a rejected assignment. C# keeps the setter private
  and Swift keeps it internal, so a subclass in another module cannot override
  it.

The callback runs inside the setter, so where it can read the instance depends
on the flavor:

- **TypeScript and Python** subclasses pass the callback to the base
  constructor. It may read the instance, because it runs only after
  construction. TypeScript passes an arrow function in the `super({ ... })`
  options, and Python passes a bound method to `super().__init__`.
- **C#** subclasses derive from `ComponentVMBaseOfM<M>` and pass
  `onModelChanged:` to its protected constructor. **Swift** subclasses pass
  `onModelChanged:` to `super.init` of `ComponentVMOf`. C# and Swift reject
  `this` and `self` in that argument, so the closure cannot read the instance.
  To react with instance state, subscribe after the base call to the VM's own
  property-change surface for the model: the C# `PropertyChanged` event for
  `Model`, or the Swift `propertyChanged` publisher for `model`. Keep the
  subscription with `Own(...)` or `own(...)`.
- **Rust** has no subclassing. A Rust type wraps a `ComponentVm` and sets
  `on_model_changed` on its builder. The callback receives the new model by
  reference.
  To compare the previous model, call `replace_model`, which returns it (`None`
  when the assignment was inert).

The TypeScript example below reads a `#private` field in its callback. The
field is assigned after `super()` returns, and the callback runs on each later
accepted assignment:

<!-- checked-snippet: langs/typescript/tests/unit/componentAuthoringRecipes.test.ts#model-change -->

```typescript
interface SearchIndex {
  search(query: string): void;
}

class QueryVM extends ComponentVMOf<string> {
  readonly #index: SearchIndex;

  constructor(index: SearchIndex, hub: IMessageHub, dispatcher: IDispatcher) {
    super({
      name: "query",
      model: "",
      hub,
      dispatcher,
      // Runs after each accepted assignment, with the new query only. It runs
      // after construction, so it can read #private state.
      onModelChanged: (query) => this.#index.search(query),
    });
    this.#index = index;
  }
}
```

## 6.2.3.11. Example

Representative modeled leaf shape across the five source flavors:

- `C#`: `ComponentVM<TabModel>.Builder().Name("home-tab").Model(model).Services(hub, dispatcher).Build()`
- `Python`: `ComponentVMOf[TabModel].builder().name("home-tab").model(model).services(hub, dispatcher).build()`
- `TypeScript`: `ComponentVMOf.builder<TabModel>().name("home-tab").model(model).services(hub, dispatcher).build()`
- `Swift`: `try ComponentVMOf<TabModel>.builder().name("home-tab").model(model).services(hub: hub, dispatcher: dispatcher).build()`
- `Rust`: `ComponentVm::with_model("home-tab", model, hub, dispatcher)`

The [Quickstart](../../getting-started/index.md) uses this pattern before
composing those leaves into a `CompositeVM`.

## 6.2.3.12. Common Pitfalls

- Using a component when the VM really owns a collection. Move up to
  `CompositeVM`, `GroupVM`, or `AggregateVM`.
- Expecting the built-in next/previous commands on a leaf to walk siblings.
  Container-driven navigation is the intended model.
- Subclassing the sealed concrete leaf (C# `ComponentVM` / `ComponentVM<M>`).
  Derive from the component base instead: `ComponentVMBase`, or
  `ComponentVMBaseOfM<M>` in C# when the VM owns a model.
- Forgetting that a detached leaf has no `Parent`, so selection predicates stay
  false until a container owns it.
- Disposing `vm.hub` from the VM. Public visibility does not transfer ownership.
- Registering per-construct work with `own`; it would survive reconstruct.
- Redeclaring a member that the base class owns: `status`, `isConstructed`,
  `isCurrent`, `name`, `hint`, `hub`, or `propertyChanged` (in the flavor's
  spelling). Containers read `child.status`. Swift rejects a redeclared
  `status`, a TypeScript `status` field does not compile, and C# only hides the
  non-virtual `Status`. A TypeScript `get status()` or Python `status` property
  override compiles silently, and a container that constructs the child then
  fails. In Python, assigning `self.status` raises `AttributeError`. Name a
  derived status differently, for example `panelStatus`, or expose it as
  `AsyncResourceVM` does with `state.status`.
- Treating the post-disposal model guard as task cancellation. Cancel upstream
  work to release resources; rely on the guard only to reject a late result.
- Overriding the model setter only to run work after an accepted change;
  pass `onModelChanged` instead.

## 6.2.3.13. Related Primitives

- [Composite Family](composite-family.md)
- [Group Family](group-family.md)
- [Aggregate Family](aggregate-family.md)
- [FormVM](specialized/form-vm.md)
- [State & Reactive Helpers](../state-reactive-helpers.md)
