# 09 — Forwarding decorators

VMx ships two forwarding decorators:

- `ForwardingComponentVM<M>` — wraps an `IComponentVM<M>`.
- `ForwardingCompositeVM<VM>` — wraps an `ICompositeVM<VM>`.

Forwarding decorators delegate every method and property of the wrapped VM to the
wrapped instance by default. Subclasses override individual members to customize
behavior. Use cases: lightweight proxies, caching wrappers, instrumentation,
logging.

Only the C# decorators are `abstract` classes. Python and TypeScript ship
concrete classes that a consumer can instantiate directly or subclass. Swift ships
`open class` decorators that subclass `ComponentVMOf` / `CompositeVM`. Rust has no
subclass overrides: `ForwardingComponentVm` exposes the builder-style
customization methods `with_hint_override` and `with_model_hint`, and
`ForwardingCompositeVm` exposes no override hooks. Both TypeScript decorators
derive from `ComponentVMBase` and expose the wrapped VM as the read-only
`wrappedBase` getter. The wrapped VM sends every hub message that the decorator
causes, so a view binding uses `wrappedBase` to match those messages to the
decorator (ADR-0213).

The generic `IComponentVM<M>` extends `IComponentVM` with a `Model : M` property (settable
on the modeled component, read-only on the readonly component — see `05-component-vm.md`).
The generic `ICompositeVM<VM>` is declared canonically in `06-composite-vm.md` §2.1: it
extends `IComponentVM` with the `IList<VM>` surface, the `Current : VM?` slot, and the
`select_component`/`deselect_component`/`can_select_component` methods. The forwarding
decorators delegate every member of these generic interfaces.

## 1. `ForwardingComponentVM<M>`

```
abstract ForwardingComponentVM<M> : IComponentVM<M>:
    _wrapped : IComponentVM<M>
    Name => _wrapped.Name
    Hint => _wrapped.Hint
    Type => _wrapped.Type
    IsCurrent => _wrapped.IsCurrent
    IsConstructed => _wrapped.IsConstructed
    Status => _wrapped.Status
    Model => _wrapped.Model
    ModeledHint => _wrapped.ModeledHint
    SelectCommand => _wrapped.SelectCommand
    DeselectCommand => _wrapped.DeselectCommand
    SelectNextCommand => _wrapped.SelectNextCommand
    SelectPreviousCommand => _wrapped.SelectPreviousCommand
    ReconstructCommand => _wrapped.ReconstructCommand
    construct() => _wrapped.construct()
    destruct() => _wrapped.destruct()
    reconstruct() => _wrapped.reconstruct()
    dispose() => _wrapped.dispose()
    select() => _wrapped.select()
    deselect() => _wrapped.deselect()
    can_*() => _wrapped.can_*()
```

A subclass customizes a forwarded member by overriding the member itself; there
are no separate hook methods. The `abstract` keyword above describes the C#
shape; the note at the top of this chapter gives each flavor's class shape. Each
flavor overrides as follows (ADR-0495):

| Flavor     | Mechanism                                    | `ForwardingComponentVM` examples        | `ForwardingCompositeVM` examples                 |
| ---------- | -------------------------------------------- | --------------------------------------- | ------------------------------------------------ |
| C#         | `override` of a `public virtual` member      | `Hint`, `ModeledHint`, `Type`           | `Hint`, `Type`, `Current`, `GetEnumerator()`     |
| Python     | redefine the property or method              | `hint`, `modeled_hint`, `type`          | `hint`, `type`, `current`, `__iter__`            |
| TypeScript | `override` of a getter or method             | `hint`, `modeledHint`, `type`           | `hint`, `type`, `current`, `[Symbol.iterator]()` |
| Swift      | `override` of an `open` member               | `modeledHint`, `type`                   | `type`, `current`, `makeIterator()`              |
| Rust       | no subclass overrides; builder-style methods | `with_hint_override`, `with_model_hint` | none                                             |

Swift decorators cannot override `name` or `hint`: they are `let` constants on
`ComponentVMBase`, and each decorator copies them from the wrapped VM when it is
created (ADR-0059 §2.1). A Swift subclass that needs a computed hint overrides
`modeledHint`, which `ComponentVMOf` declares and `ForwardingComponentVM` makes
`open` (`FWD-002`).

The decorator MAY be added to a composite or group anywhere its component type
is accepted. The wrapped component and every forwarding decorator around it
share one canonical ownership identity. Attaching any one of those public
identities therefore removes the previously retained component or decorator
from its composite or group before the new attachment commits. The destination
retains the exact decorator supplied by the caller, while parent ownership,
lifecycle, current flags, and built-in selection commands remain transparent to
the wrapped component. Multiple decorators MUST NOT make the wrapped component
a child of more than one container.

A decorator's owned-resource helper (`02-lifecycle.md` §2.3) registers each
resource with the canonical ownership identity, not with the decorator. The
resource is released when the wrapped component is disposed, through any
decorator or directly, in the LIFO order shared by every registration on that
identity (`DISP-007`). A registration through a decorator whose wrapped
component is already disposed releases the resource at once (`DISP-010`). A
decorator that overrides `dispose()` without forwarding keeps its registrations
until the wrapped component is disposed.

A decorator's property notification helpers (`05-component-vm.md` §2.3) also
act on the canonical ownership identity (ADR-0221):

- One call of the dual-channel helper sends one `PropertyChangedMessage` whose
  sender is the wrapped component. The decorator's property-changed stream,
  which is the wrapped component's stream, emits the name once.
- One call of the local-only raise primitive emits the name once on that
  stream and sends no hub message. Rust has no local-only primitive.
- After the wrapped component is disposed, neither helper emits on any
  channel (`05-component-vm.md` §2.3, ADR-0223).

The hub subscription helpers of `03-messages.md` §7 follow the same identity. Their
sender filter compares the canonical ownership identity of the VM that they are
given, so a decorator, through any number of layers, matches the messages of the
wrapped component (`FWD-007`, ADR-0233). A decorator over an object that is not a
VM has that object as its identity, so the helpers match no message and do not fail.

C# decorators expose the helpers as protected `NotifyPropertyChanged` and
`RaisePropertyChanged`. In C#, Python, and TypeScript, a decorator can wrap a
component that does not derive from the VMx base class; such a decorator cannot
register resources or report a property change, and the call fails.

## 2. `ForwardingCompositeVM<VM>`

Same pattern, but additionally forwards the `IList<VM>` surface (Add, Remove,
indexer, iterator, Count, …), the `Current` property, and the selection methods.

A subclass customizes the composite decorator the same way as §1 states, by
overriding the forwarded member; the §1 table lists the composite members.

Subclasses MUST forward `dispose()` to the wrapped instance unless they explicitly
own the wrapped's lifetime. Repeated wrapper disposal can reach the wrapped
instance more than once at the call boundary. The wrapped VM still performs
its terminal work at most once observably (chapter 01 §4, `DISP-001`).

A forwarding composite used as a child of another container follows the §1
ownership rules: one ownership identity with the wrapped composite, and
transparent parent and current flags. Its owned-resource and property
notification helpers follow §1 in C#, Python, TypeScript, Swift, and Rust. The
Rust `ForwardingCompositeVm` implements `VmNode` by forwarding every node method
to the wrapped composite, so a composite, group, or aggregate accepts it as a
child (ADR-0205).

## 3. Conformance

Chapter 12 §11 holds the `FWD` IDs. The table maps each ID to the rules of this
chapter, and chapter 12 states the behavior of each ID.

| IDs                  | Rules                                                 |
| -------------------- | ----------------------------------------------------- |
| `FWD-001`, `FWD-002` | §1 `ForwardingComponentVM<M>` delegation and override |
| `FWD-003`            | §2 `ForwardingCompositeVM<VM>`                        |
| `FWD-004`, `FWD-005` | §1 ownership identity and owned resources             |
| `FWD-006`            | §1 notification helpers (ADR-0221, ADR-0223)          |
| `FWD-007`            | §1 hub subscription helpers (ADR-0233)                |
| `DISP-001`           | §2 forwarded disposal (chapter 01 §4)                 |
