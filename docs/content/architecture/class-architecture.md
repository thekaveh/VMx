# 5.3. Class Architecture

The class map shows the core VM lineage, the wrappers and specialized
companions, and the commands, paging, and notification adapters. It does not
draw the message hub, the dispatcher, derived properties, collections, or
searchable state; the [System Architecture](system-architecture.md) page covers
them.

<img src="../../assets/diagrams/class-architecture.svg" alt="Class Architecture Map" class="vmx-diagram" />

<p>
  <a href="../../assets/diagrams/class-architecture.html">Open standalone diagram</a>
  &middot;
  <a href="../../assets/diagrams/class-architecture.png">PNG</a>
</p>

The diagram draws these relationships:

- `ComponentVM<M>` extends `ComponentVMBase`.
- `CompositeVM` extends `ComponentVMBase`.
- `GroupVM` extends `ComponentVMBase`.
- `AggregateVM1..6` extends `ComponentVMBase`.
- `HierarchicalVM` extends `ComponentVMBase`.
- `ComponentVM<M>` implements `IComponentVM<M>`.
- `CompositeVM` implements `ICompositeVM<VM>`.
- `ForwardingComponentVM` wraps `IComponentVM<M>`.
- `ForwardingCompositeVM` wraps `ICompositeVM<VM>`.
- `FormVM` owns `Approve / Deny`.
- `FormVM` owns `Persister + validation`.
- `ConfirmationVM` extends `NotificationVM`.
- `RelayCommand` implements `ICommand`.
- `DecoratorCommand` decorates `ICommand`.
- `ConfirmationDecoratorCommand` decorates `ICommand`.
- `ConfirmationDecoratorCommand` owns `Confirm delegate`.
- `PagedComposition` implements `IPageable`.
- `ConfirmHelper` adapts `Confirm delegate`.

Use this page when you want to understand which concepts are peers, which are
wrappers, and which are extension layers rather than base primitives.
