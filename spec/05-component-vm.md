# 05 — ComponentVM

`ComponentVM` is the leaf VM. Use it for any addressable VM that is not itself a
container.

## 1. Variants

| Variant                     | Has `Model` | `Model` mutable | Type identifier     |
| --------------------------- | ----------- | --------------- | ------------------- |
| `ComponentVM` (non-modeled) | no          | n/a             | `Component`         |
| `ComponentVM<M>` (modeled)  | yes         | yes             | `Component`         |
| `ReadonlyComponentVM<M>`    | yes         | no              | `ReadOnlyComponent` |

All three variants share the `IComponentVM` baseline (see `01-concepts.md`).

## 2. Members (every variant)

```
ComponentVM:
    Name : string                          # immutable post-construction
    Hint : string                          # immutable post-construction
    Type : ViewModelType                   # immutable, equals "Component" or "ReadOnlyComponent"
    IsCurrent : bool                       # parent-derived; raised through PropertyChanged
    IsConstructed : bool                   # equals Status == Constructed
    Status : ConstructionStatus            # see 02-lifecycle.md
    Hub : IMessageHub                      # public read-only; shared, not VM-owned
    PropertyChanged : per-instance stream  # flavor-idiomatic; see §2.1

    # Built-in commands
    SelectCommand : ICommand
    DeselectCommand : ICommand
    SelectNextCommand : ICommand
    SelectPreviousCommand : ICommand
    ReconstructCommand : ICommand

    # Lifecycle operations
    can_construct() : bool
    construct() : void  /  async
    can_destruct() : bool
    destruct() : void  /  async
    can_reconstruct() : bool
    reconstruct() : void  /  async
    dispose() : void

    # Selection operations
    can_select() : bool
    select() : void
    can_deselect() : bool
    deselect() : void
```

Every variant also holds an internal `Parent` back-reference (see `01-concepts.md`
§1.3 and §6.1 below). It is not a public, consumer-settable member and does not emit
a `PropertyChangedMessage`; it is listed here only because the selection predicates
in §6 read it.

### 2.1 Per-instance property change surface

Every component exposes a property-change surface scoped to that VM instance, so
views do not need to subscribe to a shared hub and filter by sender when they only
care about one VM:

| Flavor     | Surface                  | Payload                      |
| ---------- | ------------------------ | ---------------------------- |
| C#         | `INotifyPropertyChanged` | `PropertyChangedEventArgs`   |
| Python     | `property_changed`       | changed property name string |
| TypeScript | `propertyChanged`        | changed property name string |
| Swift      | `propertyChanged`        | changed property name string |
| Rust       | `property_changed()`     | changed property name string |

The shared hub `PropertyChangedMessage` path remains the cross-VM coordination
channel. The per-instance surface is the preferred binding target for a single
VM's view adapter.

### 2.2 Hub exposure and owned-resource registration

Every component exposes its injected hub as a public read-only baseline member
(`Hub` in C#, `hub` elsewhere). This removes consumer forwarding getters while
preserving constructor injection: callers cannot replace the reference, and VM
disposal never disposes the shared hub.

Subclass authors register disposal-lifetime subscriptions and other cleanup
through the single `Own` / `_own` / `own` helper defined in chapter 02 §2.3.
The helper is not a mutable public bag and does not replace the
`OnConstruct` / `OnDestruct` pair for per-construct resources. `Type` remains
required/abstract wherever the flavor can express that requirement; this
change does not infer a custom subclass's family.

### 2.3 Dual-channel property notification helper

Component bases expose one subclass-author helper for an accepted property
change:

| Flavor     | Helper                                    |
| ---------- | ----------------------------------------- |
| C#         | `NotifyPropertyChanged(propertyName)`     |
| Python     | `_notify_property_changed(property_name)` |
| TypeScript | `_notifyPropertyChanged(propertyName)`    |
| Swift      | `_notifyPropertyChanged(propertyName)`    |
| Rust       | `notify_property_changed(property_name)`  |

The helper does not own storage, compare values, capture old/new values, or
create a property wrapper. The caller MUST first determine that a change was
accepted. A setter performs its idiomatic equality guard and assignment before
calling the helper; a derived refresh calls it only after the underlying state
has changed. One helper call then:

1. publishes exactly one `PropertyChangedMessage` on the shared hub; and
1. emits exactly one property name on the VM-local surface from §2.1.

The helper invokes the hub send before emitting locally. For an ordinary
top-level send, the hub observer therefore runs before the local observer. A
hub transaction or re-entrant hub drain intentionally queues delivery (chapter
03 §3.3), so in those contexts a local observer can run before the
queued hub observer even though the hub message was enqueued first. Both
observers read the already-accepted state. The property name uses the flavor's
public member idiom: PascalCase in C#; snake_case in Python and Rust; camelCase
in TypeScript and Swift.

A helper call that begins after VM disposal is a no-op on both channels. A call
admitted before disposal completes both emissions, including when a hub
observer disposes the VM re-entrantly; external observers do not run while the
helper holds the VM lifecycle lock.

The established local-only raise primitive (`RaisePropertyChanged(propertyName)`
in C#, `_raise_property_changed(property_name)` in Python, and
`_raisePropertyChanged(propertyName)` in TypeScript and Swift) remains available
for lifecycle and computed properties that intentionally do not publish a hub
`PropertyChangedMessage`. Rust has no local-only primitive (chapter 09 §1,
ADR-0223). Subclass-authored settable properties SHOULD use the
dual-channel helper so a binding notification cannot be omitted accidentally.
A call of the local-only primitive that begins after VM disposal is also a
no-op (ADR-0223). The library's own terminal `Status` and `IsConstructed`
notifications are part of disposal and still reach local observers.

Today this helper is the only property-authoring convenience in VMx. No flavor
provides `IProperty` wrappers, decorators, implicit accessors, mutation history,
or automatic equality/old-value tracking (ADR-0040). ADR-0234 adopts registered
reactive state as the direction for view-model properties. No flavor
implements it yet. Under that direction a class will register its published
state and its computed properties once, VMx will track their dependencies, and
each accepted change will call this helper once per changed name, after the
equality check that the registered state owns. The helper keeps the contract
of this section: it neither compares nor assigns (ADR-0083 §4.4). Chapter 24
will define the normative rules when the flavors implement them, and this
paragraph changes then. A registered property keeps its value type on the
view-model's public surface: no `IProperty` wrapper, no implicit conversion and
no mutation history.

### 2.4 Typed property stream

A typed property stream is the value stream of one property of one VM. It starts
with the current value and then emits each changed value. The helper reads the
per-instance surface of §2.1, not the hub, so it works when the hub has no
subscriber. Each flavor ships one entry point. The value type comes from the name
or accessor that names the property: a `keyof` name in TypeScript, an expression
in C#, a key path in Swift, and a getter in Python and Rust.

| Flavor     | Shape                                                                                                                                        |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| TypeScript | `observeProperty(source, propertyName, options?)` returns `Observable<TSource[K]>`, where `K` is a `keyof` the source type                   |
| C#         | `source.ObserveProperty(property, equalityComparer?)` returns `IObservable<TProperty>`, where `property` is an expression                    |
| Python     | `observe_property(source, property_name, getter=None, *, equality=None)` returns `Observable[T]` with a getter and `Observable[Any]` without |
| Swift      | `observeProperty(source, propertyName, keyPath)` returns `AnyPublisher<Value, Never>` for an `Equatable` value, plus an `isEqual:` overload  |
| Rust       | `observe_property(source, property_name, get)` returns `PropertyValueObservable`, plus `observe_property_with(..., eq)` for custom equality  |

Equality is the default of the §7.4 table unless the caller passes a custom
equality: the `equality` option, the C# comparer, the Swift `isEqual:` overload,
or the Rust `observe_property_with` argument.

The helper follows these rules in every flavor.

1. **Attach, then emit the baseline.** Subscribing attaches to the §2.1 surface of
   the source first, then reads the property and emits that value before the
   subscribe call returns. This value is the baseline of the subscription.
1. **Changed values only.** For each §2.1 name equal to the property name (the
   flavor's member idiom, ADR-0006), the helper reads the property again. An equal
   value emits nothing. A different value becomes the baseline and is emitted.
1. **Other names read nothing.** A §2.1 name of another property emits nothing and
   does not read the property.
1. **Per-subscription baseline.** Each subscription has its own baseline. A second
   subscriber starts from the value current when it subscribes.
1. **Completion.** The stream completes when disposal of the source completes the
   §2.1 surface. Disposal raises `Status` and then `IsConstructed` as its last
   local notifications (§2.3). In C#, whose property-change event never completes,
   the helper applies rule 2 to each notification and completes after the
   `IsConstructed` notification raised when `source.Status` is
   `ConstructionStatus.Disposed`. A subscription made after disposal receives no
   value and completes at once.
1. **Detach.** Disposing a subscription detaches it from the §2.1 surface. The
   helper registers nothing on the VM, and the caller owns the subscription.
1. **Errors.** In C#, Python and TypeScript, a failing getter or equality ends that
   subscription with an error. A Swift key path cannot fail. In Rust, a panic at
   the first read propagates from `subscribe` after the helper detaches. A panic
   during delivery is caught by the property-change stream, the subscription stays
   attached, and the old baseline stays.
1. **Threads.** In C#, Python, Swift and Rust, the §2.1 notifications of one source
   can arrive on more than one thread. A subscription delivers one value at a time
   and delivers no older value after a newer one. When no notification is in
   progress, its last value equals the property. It can skip a value that a newer
   one replaced. A change made while the baseline is read is delivered after the
   baseline. When the source completes during a later read, the value of that read
   comes before the completion. The helper holds no lock while it calls the getter
   or the subscriber. A custom equality can run under the subscription lock, so it
   must not block (ADR-0478).

## 3. Modeled variant additions (`ComponentVM<M>`)

```
ComponentVM<M> : ComponentVM:
    Model : M                              # settable; setting fires PropertyChangedMessage("Model")
    ModeledHint : string                   # derived; recomputed when Model changes
    RepublishModel() : void                # explicit model notification without replacement
```

The setter for `Model`:

1. If assignment begins after `Status == Disposed`, return before evaluating the
   candidate value or performing any other work. The retained model and
   `ModeledHint` remain unchanged; no callback, local notification, or hub
   message occurs.
1. If the configured model equality reports the new value equal to the old (§3.4),
   do nothing: no message is emitted and no derived properties update.
1. Otherwise, the hinter runs on the new value first; a hinter failure propagates
   and changes nothing. Then the field and `ModeledHint` (see below) are committed
   together, `PropertyChangedMessage("Model")` is emitted, and
   `PropertyChangedMessage("ModeledHint")` is emitted only when the committed hint
   differs from the last hint published (ADR-0396). Then `OnModelChanged` runs (§3.2). A nested assignment that
   runs during the `"Model"` emission makes the outer call skip its `"ModeledHint"`
   emission and its `OnModelChanged` call. A local-handler failure is held until those
   steps have run, and then the first failure is raised (ADR-0282).

### 3.1 `ModeledHint`

`ModeledHint` is a derived string computed from `Model` via a `ModeledHinter`
function provided at build time:

```
ModeledHinter : (M) -> string
```

If no `ModeledHinter` is configured, `ModeledHint` returns the empty string.

### 3.2 `OnModelChanged`

The builder accepts an `OnModelChanged` callback (`(M) -> void`). When the model
setter accepts a new value, this callback is invoked AFTER the
`PropertyChangedMessage` is emitted. A nested assignment during that emission
supersedes the outer call, which then does not invoke it (ADR-0282). Use it to wire
model-driven side effects.

### 3.3 Explicit model republish

Every modeled leaf exposes one explicit operation for announcing that observable
state reachable through the retained model changed outside ordinary replacement:

| Flavor     | Operation           | Property name |
| ---------- | ------------------- | ------------- |
| C#         | `RepublishModel()`  | `"Model"`     |
| Python     | `republish_model()` | `"model"`     |
| TypeScript | `republishModel()`  | `"model"`     |
| Swift      | `republishModel()`  | `"model"`     |
| Rust       | `republish_model()` | `"model"`     |

One call retains the exact current `Model` reference/value and observable
`ModeledHint` value. Republish itself does not evaluate model equality, assign the
model, invoke the modeled hinter, or invoke `OnModelChanged`. Instead, it calls the §2.3
dual-channel helper exactly once for the flavor-idiomatic model name. For an
ordinary top-level call, observers therefore receive exactly one hub message
followed by exactly one VM-local notification, and both read the unchanged
modeled state. With a null/default hub, the hub send retains its null-object
behavior and the local notification still occurs once.

The helper's existing admission and queue rules are authoritative. A call that
begins after disposal is inert. A call admitted before re-entrant disposal
completes its pair. A republish invoked by a hub subscriber joins the lossless
iterative hub queue; as described in §2.3, its local notification can occur after
the nested hub message is enqueued but before that queued message drains. This
operation adds no recursive-delivery or global-order exception.

Use republish only when state reachable through the retained model changed
outside ordinary replacement. It MUST NOT conceal a model replacement or
mutation that should use the normal equality-gated assignment path.

### 3.4 Model equality

A writable modeled leaf accepts an optional model equality, a function
`equals(current, candidate)` that returns a Boolean for two models. Each flavor
names the option as follows. Without the option, the default equality in the
table applies.

| Flavor     | Option                        | Builder step       | Default when absent                                            |
| ---------- | ----------------------------- | ------------------ | -------------------------------------------------------------- |
| TypeScript | `modelEquals`                 | `modelEquals(fn)`  | `===`                                                          |
| C#         | `ModelEquals` (options)       | `ModelEquals(fn)`  | `EqualityComparer<M>.Default`                                  |
| Python     | `model_equals` (keyword)      | `model_equals(fn)` | `==`                                                           |
| Swift      | `modelEquals` (init, options) | `modelEquals(_:)`  | `==` for an `Equatable` model, `_defaultModelEquals` otherwise |
| Rust       | none                          | none               | the model type's `PartialEq`                                   |

The option follows these rules in every flavor.

1. The option is a function of two models returning a Boolean, called as
   `equals(current, candidate)`.
1. The setter calls it after the disposal guard (§3 rule 1) and before any
   assignment, once per admitted assignment (in Rust, the model type's `eq` can
   run again when a concurrent writer replaced the model first). The call
   precedes the commit of `Model` and `ModeledHint` (§3 rule 3, ADR-0282), so
   `CVM-013` still holds.
1. When it returns true, the assignment is silent: the model, `ModeledHint`,
   notifications and `OnModelChanged` stay as they are.
1. When it returns false, §3 rule 3 applies unchanged.
1. Rust has no option. Its equality is the model type's `PartialEq`, which every
   modeled `ComponentVm` requires.
1. If the function throws, the exception reaches the caller of the setter, the
   model stays unchanged, and nothing is announced. Unlike a registered equality
   (ADR-0234 §2.3), a throw is not treated as "not equal". A Swift closure cannot
   throw. A panic in a Rust `eq` unwinds before the model changes.
1. Construction, `RepublishModel` / `republish_model` and the read-only variants
   never call the option.

## 4. Readonly variant (`ReadonlyComponentVM<M>`)

Same surface as `ComponentVM<M>` minus the `Model` setter. The model is provided at
build time and its reference/value is final. `ModeledHint` remains derived but
stable. `RepublishModel` / `republish_model` remains available because read-only
replacement authority does not make a referenced object deeply immutable; calling
it does not add a setter or recompute the hint.

Swift's module-internal update path for this variant delegates to the same
guarded modeled setter, so framework-authored updates after disposal are inert.
Forwarding wrappers likewise delegate to the guarded instance. A modeled
composite's model configures its child factory rather than a settable retained
property, so it has no modeled-assignment surface to guard.

Forwarding modeled-component wrappers also delegate explicit republish to the
wrapped instance, preserving its sender identity, hub, local notification stream,
and disposal boundary. Modeled composites and `FormVM` do not gain the operation.

`Type` equals `ReadOnlyComponent`.

## 5. Built-in commands

| Command                 | Predicate                  | Task            |
| ----------------------- | -------------------------- | --------------- |
| `SelectCommand`         | `can_select()`             | `select()`      |
| `DeselectCommand`       | `can_deselect()`           | `deselect()`    |
| `SelectNextCommand`     | always `false` (see below) | no-op           |
| `SelectPreviousCommand` | always `false` (see below) | no-op           |
| `ReconstructCommand`    | `can_reconstruct()`        | `reconstruct()` |

`ReconstructCommand` reports a failure of its synchronous `reconstruct()` on the
failure channel of its flavor, once per failed execution. C#, Python and TypeScript
raise the failure out of `Execute`. In Swift and Rust, `Execute` returns normally,
and the command's error channel carries the failure: Swift `RelayCommand.errors` and
Rust `RelayCommand::error_stream()`. A successful `reconstruct()` reports nothing on
any channel. In every flavor the VM rolls back as chapter 02 §2.5 states. In Swift,
a construct phase that runs after a background child settles reports its failure on
the same channel. In Rust, that failure stays on `background_errors()` (chapter 11
§4). ADR-0263 records the decision, and ADR-0009 §2.38 records the flavor difference.

All five commands raise `CanExecuteChanged` on every relevant `Status` change of
the VM (via a trigger derived from `Status`); consumers re-read `CanExecute`
(chapter 04 §4).

`SelectCommand` and `DeselectCommand` also raise `CanExecuteChanged` when a
selection input of their predicates changes (§6): the VM's `IsCurrent` flag
(§6.1), which mirrors `Parent.Current == this`, and the `Parent` link (§6.1).
Their trigger merges the `Status` trigger with a selection trigger that fires on
those two inputs. `SelectNextCommand`, `SelectPreviousCommand` and
`ReconstructCommand` take the `Status` trigger alone, because their predicates
read no selection input. ADR-0242 records the trigger inputs and their reasons.

`SelectNextCommand` and `SelectPreviousCommand` are on the `IComponentVM`
baseline for a uniform surface. A leaf VM does not enumerate its parent's
children, so in all five flavors their predicate always returns `false` and
their task is a no-op. This inert behavior is the normative contract for the
base commands, and `GRP-002` asserts it for the group case.

Sibling navigation, when a host wants it, belongs to the container, which MAY
implement it. A "next" command moves the parent's `Current` to the next
sibling when one exists. A "previous" command moves it to the previous
sibling.

## 6. Selection predicates

```
can_select() returns true iff:
  - Parent is not null
  - Parent supports child selection (a CompositeVM parent does; a GroupVM parent does not)
  - Parent.Current != this
  - Status == Constructed

can_deselect() returns true iff:
  - Status != Disposed
  - Parent is not null
  - Parent.Current == this
```

`select()` asks the parent to select this VM, and `deselect()` asks it to
clear this VM as `Current`. Both run the checks of `select_component(this)`
and `deselect_component(this)` (chapter 06 §3.1, §4.3). If the parent refuses,
the call changes nothing and raises nothing, in every flavor (ADR-0188).
`can_select()` and `can_deselect()` check only the conditions above, so they do
not predict every refusal. `parent.can_select_component(this)`
tells a caller in advance whether the parent refuses `select()`. The selection
contract is defined in `06-composite-vm.md`.

`Parent.Current` denotes the container's `Current` slot, which only a `CompositeVM`
owns. A `GroupVM` has no selection slot, so `Parent.Current != this` holds for
every group child. The parent-supports-selection guard reads
`Parent.SupportsChildSelection` / `supports_child_selection`, which a `GroupVM`
reports as `false` and a `CompositeVM` as `true`, so a group child's
`can_select` is `false` in every flavor, as chapter 07 §1 requires. Rust's base
component and Swift's `ForwardingComponentVM` also apply the guard to
`can_deselect`. Other components do not need it there: a group has no current
child, so `Parent.Current == this` is false and a group child's `can_deselect`
is `false` in every flavor. The guard is unaffected by the `Parent` declaration
in §6.1.

### 6.1 The `Parent` back-reference

The selection predicates above and `IsCurrent` read an internal `Parent`
back-reference declared on the `IComponentVM` baseline (`01-concepts.md` §1.3):

- `Parent` is `null` for a VM that is not a member of any container.
- A container (`CompositeVM` / `GroupVM`) **sets** the child's `Parent` to itself
  when the child is added (`Add` / `Insert`, or wired as a child at build time) and
  **clears** it to `null` when the child is removed (`Remove` / `RemoveAt` /
  `Clear`) or re-parented into another container.
- `Parent` denotes exclusive ownership: the same component identity MUST NOT be
  present in more than one container or more than once in one container.
- Adding a child owned by another mutable container atomically removes it from
  that old container before adding it to the new one. The link is never cleared
  by a stale old-parent removal after transfer.
- The link MUST be usable internally for transfer coordination and MUST NOT
  retain an otherwise unreachable parent. Rust therefore stores a weak parent
  owner, not only an unresolvable numeric ID; `parent_id()` remains a derived
  compatibility view.
- `Parent` is not consumer-settable and is not observable: changing it does NOT emit
  a `PropertyChangedMessage`. Its effect is observed indirectly through the selection
  predicates (a freshly built, un-parented VM has `can_select() == false`; after it
  is added to a `CompositeVM` and constructed, `can_select()` becomes `true`; after
  removal it is `false` again) and through `select()` / `deselect()` delegating to
  the parent (a no-op once `Parent` is `null`).
- A write of `Parent` that changes the link re-raises `CanExecuteChanged` of
  `SelectCommand` and `DeselectCommand` (§5), because the link is an input of both
  predicates. A change of `IsCurrent` re-raises them in the same way. The `Parent`
  write itself still emits no `PropertyChangedMessage`. The re-raise runs after the
  container's membership change has ended, with no container lock held (chapter 06
  §4.3). ADR-0242 records the rule.

The set-on-add / clear-on-remove wiring is conformance-tested by `COMP-027`.
Atomic ownership and transfer are covered by `COMP-038` through `COMP-041`.

## 7. Construction

Construction in this variant amounts to publishing the status transitions. There is
no child orchestration (components have no children). Override hooks for user code
exist (`OnConstruct` / `OnDestruct` callbacks at build time) — see `10-builders.md`.
`ComponentVM` and `ComponentVM<M>` may be built either with the fluent builder or
the additive positional-options form (`Create`/`create` — see `10-builders.md §7`);
both validate the same required fields and produce an identical VM.

## 8. `IExpandable` integration (spec v2.0)

A consumer that wants a VM with expand/collapse semantics implements the
`IExpandable` capability (see `14-capabilities.md` and ADR-0015) and
supplies an `is_expanded` accessor. The base `ComponentVM` does NOT
implement `IExpandable`; this preserves the opt-in rule from chapter 14.

A convenience helper per flavor (`ExpandableState`) bundles the state +
toggle + change notification for VMs that want to opt in:

```
ExpandableState : IExpandable, ICollapsible, IExpansionTogglable:
    IsExpanded : bool                       # current state (read-only; mutate via Expand/Collapse/Toggle/SetExpanded)
    Expand() / Collapse() / ToggleExpansion()
    SetExpanded(value)                      # true = Expand(), false = Collapse() (spec v3.30, ADR-0339)
    IsExpandedChanged : Observable<bool>    # emits on every change
    ExpandCommand : Command                 # CanExpand() / Expand()            (spec v3.30, ADR-0159)
    CollapseCommand : Command               # CanCollapse() / Collapse()
    ToggleExpansionCommand : Command        # CanToggleExpansion() / ToggleExpansion()
```

`SetExpanded(value)` sets the state from a Boolean (ADR-0339). Its rules are:

1. `SetExpanded(true)` has the same effect as `Expand()`, and `SetExpanded(false)`
   the same effect as `Collapse()`.
1. A call with the current value changes nothing: no `IsExpandedChanged`
   emission and no `CanExecuteChanged` on the §8.1 commands.
1. An effective call emits the new value once on `IsExpandedChanged`, and the
   §8.1 commands raise `CanExecuteChanged` once through their trigger.
1. After `dispose()` the call does nothing, as the verbs do.
1. `IsExpanded` stays read-only; `SetExpanded` is a method, not a property setter.

`IsExpandedChanged` is a hot stream without replay. A subscriber may change the
expansion or dispose the helper while it receives a value (ADR-0474):

1. A change that a subscriber makes sets `IsExpanded` at once, and the call returns
   before its value is delivered. The helper finishes delivering the first value to
   every subscriber before it delivers the new one. Every subscriber receives the
   changes in order, and the last value it receives is `IsExpanded`.
1. In C#, Python and Swift, a change that another thread makes during a delivery
   waits in the same way. The thread that delivers sends its value.
1. A disposal completes the stream once. A subscriber that has not yet received the
   value in progress may miss it. C#, Python, TypeScript and Swift drop the changes
   that wait. Rust delivers them first, as every `ValueStream` does.

Rust exposes `IsExpandedChanged` as `expansion_changes()`, a hot
`ReadOnlyValueStream<bool>` that sends the new value once per effective change and does
not replay the current value to a new subscriber. Under concurrent changes, an
older value is skipped when a newer change commits before it publishes, so the
stream always ends on the current value (ADR-0206). Rust also keeps the
`expanded_changed()` hub, which publishes a `Message::Custom` whose `name` is
`"true"` or `"false"` on each effective change; the expansion commands use that
hub as their trigger (ADR-0206). The order of a nested change is a rule of
`expansion_changes()` only: a change that one of its subscribers makes reaches the
hub before the message of the first change.

The helper is composition-friendly: VMs that want expand/collapse hold an
`ExpandableState` and delegate the capability members to it. The
`walk_expanded` tree utility (see `13-tree-utilities.md`) recognizes any
`IExpandable` implementation and gates descent on `IsExpanded`.

### 8.1 Expansion commands

`ExpandableState` exposes one relay command (chapter 04) for each verb
(ADR-0159):

| Command                  | Predicate              | Task                |
| ------------------------ | ---------------------- | ------------------- |
| `ExpandCommand`          | `CanExpand()`          | `Expand()`          |
| `CollapseCommand`        | `CanCollapse()`        | `Collapse()`        |
| `ToggleExpansionCommand` | `CanToggleExpansion()` | `ToggleExpansion()` |

The names follow each flavor's idiom (ADR-0006): C# `ExpandCommand`, Python
`expand_command`, TypeScript and Swift `expandCommand`, and Rust
`expand_command()`. The other two commands follow the same pattern. A subscriber of
`IsExpandedChanged` that fails does not stop the triggers; the change stream follows
the stream-fed rules of chapter 03 §3.6.

1. The predicate of each command is the matching `can*` check, and its task
   calls the matching verb. The task runs only when the predicate is true
   (chapter 04).
1. The trigger of each command is the helper's change stream:
   `IsExpandedChanged`, or the `expanded_changed()` hub in Rust. So each
   command raises `CanExecuteChanged` once for every effective expansion
   change. A verb call that does not change the state raises nothing.
1. Every read of a command returns the same command. In Rust, every call
   returns a clone of the same command, and clones of the helper share it.
1. A flavor builds each command on its first read. A helper whose commands
   are never read holds no trigger subscriptions, and its disposal builds no
   command.
1. The helper owns its commands. Callers do not dispose them. The helper's
   `dispose()` disposes every command that was read, then completes or
   disposes the change stream. It runs every step. When a step fails, it
   rethrows the first failure after the last step. After that, each command
   is inert (ADR-0068): `CanExecute` is `false` and `Execute` does nothing. A command first read after the helper's
   disposal is already disposed.
1. The commands publish nothing to a message hub. The owning VM publishes
   `IsExpanded` changes (chapter 14 rule 6). It forwards `IsExpandedChanged`
   to its own property-change notification, as the
   [state and reactive helpers guide](../docs/content/primitives/state-reactive-helpers.md)
   shows.

## 9. Conformance

Chapter 12 §7 holds the `CVM` IDs, §22 the `EXP` IDs, and §30 the `DISP` IDs.
The table maps each ID to the rules of this chapter, and chapter 12 states the
behavior of each ID.

| IDs                             | Rules                                                                   |
| ------------------------------- | ----------------------------------------------------------------------- |
| `CVM-001`                       | §7 construction                                                         |
| `CVM-002`                       | §3 modeled variant                                                      |
| `CVM-003`                       | §4 readonly variant                                                     |
| `CVM-004`                       | §3.1 `ModeledHint`                                                      |
| `CVM-005`                       | §2 members                                                              |
| `CVM-006`                       | §5 built-in commands, §6 selection predicates                           |
| `CVM-007`..`CVM-009`            | §2.3 dual-channel property notification helper                          |
| `CVM-010`                       | §3.3 explicit model republish                                           |
| `CVM-011`                       | §5 built-in commands, §6.1 `Parent` back-reference                      |
| `CVM-012`                       | §5 built-in commands, `ReconstructCommand` failure channel              |
| `CVM-013`                       | §3 modeled setter commits `Model` and `ModeledHint` together (ADR-0282) |
| `CVM-014`..`CVM-016`            | §2.4 typed property stream                                              |
| `CVM-017`                       | §3 and §3.4 model equality (ADR-0338)                                   |
| `EXP-001`..`EXP-004`, `EXP-010` | §8 `IExpandable` integration, `SetExpanded` (ADR-0339)                  |
| `EXP-011`                       | §8 order of a nested change (ADR-0474)                                  |
| `EXP-006`..`EXP-009`            | §8.1 expansion commands                                                 |
| `DISP-007`..`DISP-013`          | §2.2 hub exposure and owned-resource registration (chapter 02 §2.3)     |
| `DISP-014`                      | §3 modeled assignment after disposal (chapter 02 §7)                    |
