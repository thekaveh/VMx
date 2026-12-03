# 6.2.8. Forwarding & Wrapper Family

## 6.2.8.1. When To Use It

Use forwarding wrappers when you need to instrument, adapt, or selectively
override a shipped VM without rewriting its whole surface. Logging, policy
checks, caching, and host-specific decoration are the common cases.

<img src="../../../assets/diagrams/forwarding-wrapper-family.svg" alt="Forwarding Wrapper Family Map" class="vmx-diagram" />

<p>
  <a href="../../../assets/diagrams/forwarding-wrapper-family.html">HTML</a>
  &middot;
  <a href="../../../assets/diagrams/forwarding-wrapper-family.svg">SVG</a>
  &middot;
  <a href="../../../assets/diagrams/forwarding-wrapper-family.png">PNG</a>
</p>

## 6.2.8.2. Shape And Ownership

VMx ships two forwarding families:

- `ForwardingComponentVM<M>` around a component-shaped inner VM
- `ForwardingCompositeVM<VM>` around a composite-shaped inner VM

By default every property, method, command, and iterator call delegates to the
wrapped instance. You override only the members you need to change.

Flavor limits (spec/09 introduction and §2):

- Rust has no subclass overrides. `ForwardingComponentVm` offers
  `with_hint_override` and `with_model_hint`; `ForwardingCompositeVm` offers no
  override hooks.
- Both TypeScript decorators expose the wrapped VM as `wrappedBase`. The
  wrapped VM sends every hub message the decorator causes, so the React
  `useVm` hook uses it to re-render a component bound to a decorator
  (ADR-0213).

The wrapped component and every decorator around it have one canonical
ownership identity. Adding a decorator to a composite or group first removes
the wrapped identity from its previous container, even when that container
retained the bare component or a different decorator. The destination retains
the exact decorator it was given. This makes decoration transparent to
lifecycle and selection ownership without hiding which public child a consumer
added (`FWD-004`, ADR-0124).

The same identity owns resources. A decorator's owned-resource helper (`Own`,
`_own`, or `own`) registers the resource on the wrapped component, so the
resource is released when that component is disposed, through any decorator
or directly, in one LIFO order with its other resources. A registration after
that disposal is released at once (`FWD-005`, ADR-0151). In C#, Python, and
TypeScript, a decorator around a component that does not derive from the VMx
base class cannot register resources; the call throws.

A decorator subclass reports a property change through the same identity. The
dual-channel helper sends one hub message whose sender is the wrapped VM, and
the decorator's property-changed stream, which is the wrapped VM's stream,
emits the name once. The local-only raise primitive sends no hub message.
After the wrapped VM is disposed, neither helper emits anything. C#
decorators expose protected `NotifyPropertyChanged` and `RaisePropertyChanged`
(`FWD-006`, ADR-0221, ADR-0223).

## 6.2.8.3. Lifecycle And Messaging

Forwarding decorators do not add their own lifecycle semantics. They inherit the
inner VM's behavior unless an override changes it. In practice this means:

- property-changed and status behavior still originate from the wrapped VM
- iteration over forwarded composites still reflects the wrapped child list
- the wrapper must forward `dispose()` unless it owns the wrapped lifetime
- a wrapper that does not forward `dispose()` keeps its registered resources
  until the wrapped VM is disposed

## 6.2.8.4. Cross-Language Surface

| Concept                    | C#                                     | Python                        | TypeScript                      | Swift                            | Rust                                      |
| -------------------------- | -------------------------------------- | ----------------------------- | ------------------------------- | -------------------------------- | ----------------------------------------- |
| Component wrapper          | `ForwardingComponentVM<M>`             | `ForwardingComponentVM[M]`    | `ForwardingComponentVM<M>`      | `ForwardingComponentVM<Model>`   | `ForwardingComponentVm<M>`                |
| Composite wrapper          | `ForwardingCompositeVM<VM>`            | `ForwardingCompositeVM[VM]`   | `ForwardingCompositeVM<VM>`     | `ForwardingCompositeVM<Child>`   | `ForwardingCompositeVm<VM>`               |
| Canonical wrapped contract | `IComponentVM<M>` / `ICompositeVM<VM>` | component/composite protocols | component/composite base shapes | component/composite base classes | `ComponentVm<M>` / `CompositeVm<VM>`      |

## 6.2.8.5. Example

The key design point is that the wrapper changes behavior by composition, not by
copying or re-implementing the wrapped VM:

=== "C#"

    ```csharp
    private sealed class HintOverrideVM : ForwardingComponentVM<string>
    {
        public HintOverrideVM(IComponentVM<string> inner) : base(inner) { }
        public override string Hint => "OVERRIDE";
    }
    ```

=== "Python"

    ```python
    class HintOverrideVM(ForwardingComponentVM[str]):
        @property
        def hint(self) -> str:
            return "OVERRIDE"
    ```

=== "TypeScript"

    ```ts
    class HintOverrideVM extends ForwardingComponentVM<string> {
      override get hint(): string {
        return "OVERRIDE";
      }
    }
    ```

=== "Swift"

    ```swift
    final class ModeledHintOverrideVM: ForwardingComponentVM<String> {
        override var modeledHint: String { "OVERRIDE" }
    }
    ```

=== "Rust"

    ```rust
    let inner = ComponentVm::with_model(
        "inner",
        "model",
        MessageHub::new(),
        NullDispatcher::new(),
    );
    let first = ForwardingComponentVm::new(inner)
        .with_hint_override(|| "OVERRIDE".to_string());
    let forwarding = ForwardingComponentVm::wrap(first);

    assert_eq!(forwarding.hint(), "OVERRIDE");
    ```

Swift is the explicit divergence here: `name` and `hint` are stored `let`
properties on `ComponentVMBase`, so the nearest overridable analog is
`modeledHint`, not `hint`.

## 6.2.8.6. Common Pitfalls

- Re-implementing the entire VM instead of forwarding and overriding the one
  member that actually differs.
- Not forwarding `dispose()`. The wrapper must forward it unless the wrapper
  owns the wrapped lifetime.
- Treating two decorators around one component as independent children. Adding
  the later decorator transfers the one canonical wrapped identity.
- Treating forwarding as a new hierarchy root. It is a wrapper around an
  existing contract, not a separate primitive family.

## 6.2.8.7. Conformance

- `FWD-001` — transparent member, lifecycle, command, and selection delegation
- `FWD-002` — selective override without reimplementing the wrapped surface
- `FWD-003` — forwarded composite iteration preserves wrapped order
- `FWD-004` — bare and multiply decorated aliases retain one transferable owner
- `FWD-005` — resources registered through a decorator belong to the wrapped
  component
- `FWD-006` — decorator notification helpers emit through the wrapped
  component

## 6.2.8.8. Related Primitives

- Alternatives: a subclass of the [component base](component-family.md), as step 5
  of [Choosing A Type](choosing-a-type.md) describes, when you add state or
  commands instead of decorating a shipped VM.
- [Component Family](component-family.md)
- [Composite Family](composite-family.md)
- [Builders, Collections & Tree Utilities](../builders-collections-tree-utilities.md)
