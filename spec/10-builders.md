# 10 — Builders

The component, composite, group, aggregate, form and hierarchical VMs and the
relay and async relay commands can each be constructed via a fluent immutable builder.
`AsyncResourceVM` is constructor-only (chapter 23 §3). `KeyedCompositeVM`,
`DiscriminatorVM`, `ModalVM`, `NotificationVM`, `ConfirmationVM`,
`FilteredCompositeVM`, `ScoredFilteredCompositeVM`, `ForwardingComponentVM`,
`ForwardingCompositeVM`, `CompositeCommand`, `DecoratorCommand` and
`ConfirmationDecoratorCommand` have no builder either; their chapters define their
constructors.

This document describes the shared builder semantics; specific builder fields are
documented in each VM's spec file. The common leaf/container VMs additionally
offer a positional-options construction form (§7) as an additive shortcut over the
builder — the builder remains the canonical, fully-general path.

## 1. Immutability

A builder is immutable. Every setter returns a NEW builder instance with the updated
field. Example pseudo-code:

```
b1 = ComponentVM<M>.Builder()
b2 = b1.Name("user-vm")
b1 == b2  ?  # false; b2 is a different instance with Name set
```

Implementations MAY use a "frozen dataclass" pattern (Python), a `record`-like value
type (C#), or any structurally-immutable construct.

## 2. Fluent flow

```
ComponentVM<M>.Builder()
    .Name("user-vm")
    .Hint("Logged-in user")
    .Type(ViewModelType.Component)   // optional; derived from VM class if omitted
    .Model(currentUser)
    .ModeledHinter(u => $"User: {u.DisplayName}")
    .OnModelChanged(m => Console.WriteLine($"model changed to {m.Id}"))
    .Services(messageHub, dispatcher)
    .Build()
```

Order of fluent calls is irrelevant. Repeated calls to the same setter overwrite
the prior value (e.g., calling `.Name("a").Name("b")` results in `Name == "b"`).
The one exception is additive setters like `Triggers` on `RelayCommand` — see
`04-commands.md`.

A flavor whose type system cannot infer a generic builder's type arguments from later setters may accept the carrying setter values as optional arguments of the builder entry, for example TypeScript `ComponentVMOf.builder(model)` (ADR-0328). The result equals calling those setters on the empty builder.

## 3. Validation

`Build()` MUST validate required fields:

| VM type                                                                        | Required fields                                                                                                                                                       |
| ------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ComponentVM`, `ReadonlyComponentVM`, `CompositeVM`, `GroupVM`, `AggregateVMN` | `Name`, `Services(IMessageHub, IDispatcher)`                                                                                                                          |
| `ComponentVM<M>`, `ReadonlyComponentVM<M>`, `CompositeVM<M, VM>`               | additionally: a model source (model setter for modeled; `Model(...)` for readonly; `ChildrenModels(...)` and `ChildModelToChildViewModel(...)` for modeled composite) |
| `CompositeVM<VM>`, `GroupVM<VM>`                                               | additionally: `Children(() -> ...)` factory                                                                                                                           |
| `AggregateVMN`                                                                 | additionally: every `ComponentI` factory for `I = 1..N`                                                                                                               |
| `FormVM<TM>`                                                                   | `Initial(TM)`, `Persister(Func<TM, Task>)` (the typed `IFormPersister<TM>` overload is offered via a Wither in C#)                                                    |
| `HierarchicalVM<M, VM>`                                                        | `Model(M)`, `ChildrenFactory(self -> children)`, `Services(IMessageHub, IDispatcher)`; the VM factory where the flavor has one (chapter 18 §2.1)                      |
| `AsyncResourceVM<T>`                                                           | no builder; constructor-only (chapter 23 §3)                                                                                                                          |
| `RelayCommand`, `RelayCommand<T>`                                              | (no required fields; a no-op command is valid)                                                                                                                        |
| `AsyncRelayCommand`                                                            | (no required fields; a no-op command is valid)                                                                                                                        |

If a required field is missing, `Build()` raises a `BuilderValidationError`
(Python / TS / Swift) / `BuilderValidationException` (C#, sealed subclass of
`InvalidOperationException`) / returns `Err(VmxError::BuilderValidation(..))`
(Rust) whose message identifies the missing field.

This table governs `Build()` and the options form of §7. Public constructors follow §7.1.

## 4. Default values

Optional fields have these defaults if not set:

- `Hint` → empty string
- `Type` → derived from the VM class (e.g., `Composite` for `CompositeVM.Builder()`)
- `AsyncSelection` → false (composites only)
- `AutoConstructOnAdd` → `false` (composite and group builders)
- `OnCurrentChanged` → no callback (composite builders)
- `DestructOrder` → `Insertion` (`GroupVM` and both `CompositeVM` builders;
  `Reverse` makes destruct and dispose walk the children last child first,
  ADR-0161)
- `Background` → `false` (component VM builders, including modeled/read-only
  variants; enables async `construct()`/`destruct()` on
  `IDispatcher.Background`)
- `EagerChildren` → `false` (`HierarchicalVM`, chapter 18 §2.1)
- `OnConstruct`, `OnDestruct` → no-op callbacks
- `ModeledHinter` → `(m) -> ""` (modeled variants only)
- `OnModelChanged` → no-op callback (modeled variants only)
- `Strict` → `false`, `Snapshotter` → the flavor's copy of chapter 20 §3,
  `ResetOnApproved` → no reset (`FormVM`, chapter 20 §2 and §5.1)
- `ModelEquals` → the flavor's default equality (writable modeled variants; Rust uses `M: PartialEq` and has no step; chapter 05 §3.4)
- `Predicate` (commands) → returns `true`
- `Task` (commands) → no-op
- `Triggers` (commands) → empty set
- `ThrowOnCancel` (async commands) → off; a cancellation does not throw (chapter 04
  §10.3)

## 5. Repeated identical calls

Calling `Build()` twice on the same fully-configured builder MUST produce two VMs
that are functionally equivalent (the SAME `Name`, same `Hint`, same wired services,
etc.) but DISTINCT instances. Builders themselves are reusable.

## 6. Conformance

Chapter 12 §12 holds the `BLD` IDs. The table maps each ID to the rules of this
chapter, and chapter 12 states the behavior of each ID.

| IDs       | Rules                            |
| --------- | -------------------------------- |
| `BLD-001` | §1 immutability                  |
| `BLD-002` | §3 validation                    |
| `BLD-003` | §5 repeated identical calls      |
| `BLD-004` | §4 default values                |
| `BLD-005` | §2 additive setters              |
| `BLD-006` | §7 positional options (ADR-0079) |

## 7. Additional construction form — positional options (additive)

The fluent builder's four-call-plus-`Build()` happy path is heavy ceremony for the
trivial case. For the **common VM types** — `ComponentVM` / `ComponentVM<M>`,
`CompositeVM<VM>`, and `GroupVM<VM>` — implementations therefore offer an
**additive positional-options construction form** alongside the builder. The
builder is **not** removed or deprecated; it remains the canonical path. The
less-common VMs (readonly, modeled-composite, aggregate, form and hierarchical)
have no options form. §7.1 covers the public constructors of Python, TypeScript
and Swift. The public `FormVM` constructors of every flavor, Rust `FormVm::new`
and `FormVm::with_options` included, are a supported path beside the builder
(chapter 20 §2, ADR-0327).

Each flavor exposes the form idiomatically:

- **C#** — a static `Create(...)` factory taking an options `record` (`new ComponentVMOptions { Name = …, Hub = …, Dispatcher = …, Model = … }`).
- **Python** — a `create(...)` classmethod taking keyword arguments
  (`ComponentVMOf.create(name=…, hub=…, dispatcher=…, model=…)`).
- **TypeScript** — a static `create(options)` factory taking an options object
  (`ComponentVMOf.create({ name, hub, dispatcher, model })`).
- **Swift** — a static `create(_:)` factory taking an options value
  (`ComponentVMOf.create(ComponentVMOfOptions(name: ..., model: ..., hub: ..., dispatcher: ...))`).
- **Rust** — `ComponentVm::create`, `CompositeVm::create`, and `GroupVm::create`,
  each taking an options struct (`ComponentVmOptions`, `CompositeVmOptions`,
  `GroupVmOptions`) and returning `VmxResult<Self>`. These factories exist only
  for the null-dispatcher form (`NullDispatcher`).

The optional fields include the `GroupVM<VM>` and `CompositeVM<VM>`
destruct-order field (`DestructOrder` in C#, `destruct_order` in Python and
Rust, `destructOrder` in TypeScript and Swift; ADR-0161). It defaults to
`Insertion`, like the builder setter.

The form is **semantically identical** to the builder: implementations MUST route
it through the same builder (or shared validation) so that

1. the **same required fields** are validated — a missing `Name`/`Services`
   (and `Children` for `CompositeVM<VM>`/`GroupVM<VM>`) raises the same
   `BuilderValidationError` / `BuilderValidationException` as `Build()` (§3); and
1. the produced VM is **indistinguishable** from one built via the fluent path
   with the same inputs (same `Name`, `Hint`, `Type`, wired services, model,
   children, callbacks, and lifecycle behaviour).

Required vs optional fields follow the §3 table exactly. The model source on the
modeled `ComponentVM<M>` form is supplied as a normal field/parameter (the "must
call `Model(...)`" requirement is a fluent-path concern); all other required
fields are validated identically to the builder.

When an options representation can carry `Hub`/`hub` and
`Dispatcher`/`dispatcher` independently, the factory MUST retain each supplied
field until builder validation. A partial pair therefore reports the absent
counterpart in flavors with field-specific service errors; flavors whose builder
uses one combined `services` error retain that combined diagnostic. Validation
order remains identical to `Build()` / `build()` (ADR-0112).

This is a public-surface addition only (ADR-0055). No behaviour of the
existing builders changes, and the equivalence above is pinned by the `BLD-006`
conformance ID (added in ADR-0079; it was originally left to per-flavor
construction-equivalence tests before Swift parity required an explicit catalog ID).

### 7.1 Constructors

Python, TypeScript and Swift expose public constructors (initializers) for
`ComponentVM<M>`, `ReadonlyComponentVM<M>`, `CompositeVM<VM>`,
`CompositeVM<M, VM>`, `GroupVM<VM>` and `AggregateVMN`, because subclasses call
them. A constructor MUST name each option as the builder setter names it, in the
flavor's idiom (ADR-0006): `model`, `children`, `current`,
`childModelToChildViewModel` (`child_model_to_child_view_model` in Python), and
`component1` to `component6` (`component_1` to `component_6` in Python). A
flavor MAY keep an earlier constructor name as a deprecated alias until its next
major version. A call that passes both a name and its alias fails. C#
constructors of these types are not public, and Rust constructors are
positional, so this rule does not apply to them.

A constructor without a children source constructs a `CompositeVM<VM>` or
`GroupVM<VM>` with no children. The builder (§3) and the options form (§7)
still require `Children`.

A field that a flavor's options type requires at compile time cannot be
missing. The `BuilderValidationError` rule of §7 therefore applies to each
required field that the flavor's options type lets a caller omit (ADR-0325
records these fields per flavor).
