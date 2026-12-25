# 6.2.2. Choosing A Type

Use this page when a screen, service or workflow needs a shipped type and you
need the right one. It gives one decision tree, one spelling key and one
comparison table. The tree and the table use the spec spelling of each type.
The spelling key below gives the names that differ in each flavor, and
[Cross-Language Naming](../../flavors/cross-language-naming.md) gives the full
translation table. The [ViewModel Families](index.md) page explains each family
in more depth.

## 6.2.2.1. Decision Tree

Answer the questions in order. An answer either names a type or sends you to
another step. Each type name links to the page that covers it.

1. What does the object represent?

   - An action the user starts: [`RelayCommand`](../command-families.md) or
     [`AsyncRelayCommand`](../command-families.md)
   - A value computed from other values: [`DerivedProperty`](../state-reactive-helpers.md)
   - A piece of screen state: go to 2

1. Is it a container of child view-models, not a leaf with 1 to 3 members?

   - No: go to 3
   - Yes: go to 6

1. Is its whole job one workflow?

   - Load one value with loading, error, retry and cancel:
     [`AsyncResourceVM<T>`](../state-reactive-helpers.md#653-async-resource-state)
   - Edit a working copy, then approve or deny: [`FormVM<TM>`](specialized/form-vm.md),
     composed in a leaf
   - One active key of N panes, modes or routes:
     [`DiscriminatorVM<TKey>`](specialized/discriminator-vm.md), composed in a leaf
   - A custom modal with a typed result: [`ModalVM<T>`](specialized/modal-vm.md)
   - A host yes/no prompt or file pick: [`DialogService`](specialized/modal-vm.md)
   - A transient toast: [`NotificationVM`](specialized/notification-vm.md)
   - An in-app approve prompt: [`ConfirmationVM`](specialized/confirmation-vm.md)
   - None of these: go to 4

1. Does the leaf wrap one domain object?

   - Yes, replaced over time: [`ComponentVM<M>`](component-family.md)
   - Yes, never replaced: [`ReadonlyComponentVM<M>`](component-family.md)
   - No: [`ComponentVM`](component-family.md)
   - Then go to 5.

1. Does it need own properties, commands or 1 to 3 private member VMs?

   - Yes: subclass the [component base](component-family.md) (Rust: see the
     spelling key). Register resources with `own` and members with `ownMember`,
     spelled as the key shows. Drive members with the child-transition helper.
   - No: use the built leaf.

   Never wrap a built leaf in a plain class.

1. What shape do the children have?

   - A fixed set of 1 to 6 roles of different types:
     [`AggregateVM1` to `AggregateVM6`](aggregate-family.md)
   - The parent's own type, to any depth: [`HierarchicalVM<TModel, TVM>`](hierarchical-family.md),
     with [`TreeSelection`](hierarchical-family.md#6276-tracking-a-current-node) and
     [`ExpandableState`](../state-reactive-helpers.md#6553-expansion-commands)
   - A variable number of one type: go to 7

1. Are the items view-models with their own lifecycle?

   - No, rows or records: [`ObservableList`](../builders-collections-tree-utilities.md#675-choosing-a-collection),
     [`ServicedObservableCollection`](../builders-collections-tree-utilities.md#675-choosing-a-collection)
     or [`KeyedServicedObservableCollection`](../builders-collections-tree-utilities.md#675-choosing-a-collection)
   - Yes: go to 8

1. Is one child current at a time?

   - Yes: [`CompositeVM<VM>`](composite-family.md), or
     [`CompositeVMOfM<M, VM>`](composite-family.md) when children come from a model
     list, or
     [`KeyedCompositeVM<TKey, VM>`](composite-family.md#62634-opening-one-child-per-key)
     when each key opens its own child. Then go to 9.
   - No: [`GroupVM<VM>`](group-family.md)

1. Do you show a part of the composite?

   - A predicate subset with its own cursor: [`FilteredCompositeVM`](composite-family.md)
   - A ranked subset: [`ScoredFilteredCompositeVM`](composite-family.md)
   - A debounced search term over data: [`SearchableState<T>`](../state-reactive-helpers.md#654-reactive-search-sources)
   - Pages in memory: [`PagedComposition`](../builders-collections-tree-utilities.md#6710-paged-composition-sources)
   - Pages by continuation token: [`TokenPagedComposition`](../builders-collections-tree-utilities.md#6710-paged-composition-sources)

   A filtered view does not own its items; the composite keeps them.

## 6.2.2.2. Flavor Spellings

The key lists only the names that differ from the spec spelling. A name that is
not listed is the same in every flavor.

```text
Flavor spellings that differ from the spec spelling
  Rust type names end in "Vm": ComponentVm, ReadonlyComponentVm,
    AsyncResourceVm, FormVm, DiscriminatorVm, ModalVm, NotificationVm,
    ConfirmationVm, AggregateVm1..6, HierarchicalVm, CompositeVm, GroupVm,
    KeyedCompositeVm, FilteredCompositeVm.
  ComponentVM<M>
    Python, TypeScript, Swift: ComponentVMOf    Rust: ComponentVm<M>
  ReadonlyComponentVM<M>
    Python, TypeScript, Swift: ReadonlyComponentVMOf
    Rust: ReadonlyComponentVm<M>
  CompositeVMOfM<M, VM>
    C#: CompositeVMOfM    Python, TypeScript, Swift: CompositeVMOf
    Rust: ModeledCompositeVm
  ScoredFilteredCompositeVM
    Rust: no separate type; FilteredCompositeVm::scored(source, scorer)
  ModalVM<T>
    Swift: BasicModalVM<Result> (ModalVM is a protocol)
  DialogService
    C#, TypeScript: IDialogService    Swift: protocol    Rust: trait
  NotificationVM, ConfirmationVM
    C#: package VMx.Notifications    Python: module vmx.notifications
    TypeScript: @thekaveh/vmx/notifications    Swift: core VMx module
    Rust: feature "notifications" (on by default)
  component base
    C#, TypeScript, Swift: subclass ComponentVMBase
    Python: subclass ComponentVM or ComponentVMOf; containers bind to
      ComponentVMBase, exported from vmx and vmx.components
    Rust: a struct keeps a ComponentVm field and implements VmNode,
      forwarding each method to that field. A struct without
      VmNode is the plain wrapper of step 5.
  own, ownMember
    C#: Own, OwnMember    Python: _own, _own_member    Rust: own, own_member
  child-transition helper
    C#: TransitionChildrenAsync
    Python: _transition_children; pass its future to
      _complete_lifecycle_hook_after
    TypeScript, Swift: _transitionChildren
    Rust: on_construct_children and on_destruct_children, with
      ChildTransitions::transition for each member
```

## 6.2.2.3. Notes

**A.** A plain class that wraps a built leaf is not a container child. Its owner
must forward each lifecycle call by hand.

**C.** `CompositeVMOfM` builds its children from a model list. A composition root
with more than six typed members fits no aggregate. The
[Aggregate Family](aggregate-family.md) covers the fixed slots of `AggregateVM1`
to `AggregateVM6`.

## 6.2.2.4. Comparison Table

Each row is a type named in the decision tree, or one of the variants and other
shipped types that the tree does not name. Names use the spec spelling; see
[Cross-Language Naming](../../flavors/cross-language-naming.md) for the flavor
names. The container-child column says which types a container accepts. A type
marked No can still sit in a leaf, as the tree shows.

| Type                                             | Kind                       | Can be a container child    | Holds child view-models                                     | Selection                                                                                    | Choose when                                                                                                           | Prefer another type when                                                                                                                                   |
| ------------------------------------------------ | -------------------------- | --------------------------- | ----------------------------------------------------------- | -------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `RelayCommand`                                   | Command                    | No                          | No                                                          | None                                                                                         | An action the user starts. Start with it; add a decorator only when the workflow needs one.                           | A value computed from other values (`DerivedProperty`), or screen state (step 2).                                                                          |
| `AsyncRelayCommand`                              | Command                    | No                          | No                                                          | None                                                                                         | An action whose work is asynchronous.                                                                                 | `RelayCommand` when the action is synchronous.                                                                                                             |
| `DerivedProperty<TValue>`                        | Derived value              | No                          | No                                                          | None                                                                                         | A value computed from N sources.                                                                                      | An action (`RelayCommand`, `AsyncRelayCommand`), or screen state (step 2).                                                                                 |
| `AsyncResourceVM<T>`                             | Leaf, workflow             | Yes                         | No                                                          | Status: `Idle`, `Loading`, `Ready` or `Error`                                                | One value loaded asynchronously, with loading, error, retry and cancel. Retry is `ReloadCommand.WrapWith(predicate)`. | Another workflow in step 3 fits the job; step 4 when none does.                                                                                            |
| `FormVM<TM>`                                     | Coordinator, workflow      | No                          | No (embeds a model snapshot)                                | None                                                                                         | Edit a working copy, then approve or deny it, reverting to the last snapshot on deny.                                 | `ComponentVM<M>` when edits apply at once, with no approve or deny step.                                                                                   |
| `DiscriminatorVM<TKey>`                          | Coordinator                | No                          | No (state coordination, not child ownership)                | One active key: pane, mode, route, focus target or modal precedence                          | One source of truth for an active key, with modal precedence.                                                         | `CompositeVM` or `KeyedCompositeVM` when the panes are child view-models with one current child; `ModalVM` for a modal with a typed result.                |
| `ModalVM<T>`                                     | Leaf, modal                | No                          | No                                                          | None                                                                                         | A custom modal with a typed result, which a host presents and awaits.                                                 | `DialogService` for a host yes/no prompt or file pick; `NotificationVM` for a transient toast; `ConfirmationVM` for an in-app approve prompt.              |
| `DialogService`                                  | Host service (not a VM)    | No                          | No                                                          | None                                                                                         | A host yes/no prompt or file pick.                                                                                    | `ModalVM` for a custom modal with a typed result.                                                                                                          |
| `NotificationVM`                                 | Render-side VM             | No                          | No                                                          | None                                                                                         | A transient toast: pending notifications as bindable state, with auto-dismiss.                                        | `ConfirmationVM` when the message must stay until the user acts; `DialogService` for a host prompt.                                                        |
| `ConfirmationVM`                                 | Render-side VM             | No                          | No                                                          | None                                                                                         | An in-app prompt that stays visible until the user approves, rejects or dismisses it.                                 | `NotificationVM` for a transient message; `DialogService` for a host prompt.                                                                               |
| `ComponentVM`                                    | Leaf                       | Yes                         | No (keeps 1 to 3 member VMs in fields, step 5)              | None                                                                                         | A leaf with no domain model to wrap. Subclass the component base for own state or commands.                           | `ComponentVM<M>` when the leaf wraps a domain model.                                                                                                       |
| `ComponentVM<M>`                                 | Leaf, modeled              | Yes                         | No (member VMs only)                                        | None                                                                                         | A leaf that owns a domain payload that is replaced over time.                                                         | `ReadonlyComponentVM<M>` when the payload is fixed after construction; `ComponentVM` when no domain payload is wrapped.                                    |
| `ReadonlyComponentVM<M>`                         | Leaf, readonly model       | Yes                         | No (member VMs only)                                        | None                                                                                         | A leaf whose domain payload is fixed after construction.                                                              | `ComponentVM<M>` when the payload is replaced over time.                                                                                                   |
| `AggregateVM1` to `AggregateVM6`                 | Fixed container            | Yes                         | Yes: 1 to 6 typed slots                                     | None                                                                                         | The parent owns a fixed set of children of different types, each slot with a stable role.                             | `GroupVM` or `CompositeVM` when the children share one type; `HierarchicalVM` for a recursive tree. More than six typed members fit no aggregate (note C). |
| `HierarchicalVM<TModel, TVM>`                    | Recursive container        | Yes                         | Yes: a recursive subtree; the consumer owns child lifetimes | Consumer-defined, with `TreeSelection` on the root; a node cannot be a container's `Current` | The domain nests to any depth, such as folders, notebooks or comment threads.                                         | `CompositeVM` when the children form one flat list.                                                                                                        |
| `TreeSelection<TModel, TVM>`                     | Selection helper           | No                          | No                                                          | One current node, on a tree root                                                             | Track one current node in a `HierarchicalVM` tree.                                                                    | `CompositeVM` current child, for a flat list (step 7).                                                                                                     |
| `ExpandableState`                                | Expansion helper           | No                          | No                                                          | Expanded flag                                                                                | Expand, collapse and toggle state, with a command for each.                                                           | Another step 6 answer fits the children: `AggregateVM1` to `AggregateVM6` for fixed roles, or step 7 for a flat list.                                      |
| `ObservableList<T>`                              | Data collection            | No                          | No (rows)                                                   | None                                                                                         | Rows or records with no lifecycle, with granular item events, a `Count` channel and nested batch scopes.              | A child collection of `GroupVM` or `CompositeVM` when the items are view-model children.                                                                   |
| `ServicedObservableCollection<T>`                | Data collection (serviced) | No                          | No (rows; does not own its items)                           | None                                                                                         | Ordered items the caller owns, with local changes and optional hub publication.                                       | `KeyedServicedObservableCollection` when items need stable-key lookup; a `GroupVM` or `CompositeVM` child collection for view-model children.              |
| `KeyedServicedObservableCollection<TKey, TItem>` | Data collection (serviced) | No                          | No (rows; does not own its items)                           | None                                                                                         | The ordered serviced contract, plus lookup, upsert and deletion by a stable key.                                      | `ServicedObservableCollection` when positional access is enough; `ObservableDictionary` for a two-key dictionary.                                          |
| `CompositeVM<VM>`                                | Container                  | Yes                         | Yes: an ordered list of one type, owned by the parent       | One current child                                                                            | An ordered list of one child type with one current child, such as tabs or a selectable list.                          | `GroupVM` when no child is current; `HierarchicalVM` when children nest to any depth; `CompositeVMOfM` when children come from a model list.               |
| `CompositeVMOfM<M, VM>`                          | Container, modeled         | Yes                         | Yes: children built from a model list                       | One current child                                                                            | Children are projected from models during construction, not supplied directly.                                        | `CompositeVM` when children are supplied directly. Note C applies to a composition root.                                                                   |
| `KeyedCompositeVM<TKey, VM>`                     | Container, keyed           | Yes                         | Yes: one child per opened key, owned by the parent          | One current child, with its key                                                              | Each tab, mode or selected kind has its own child, which its first use creates and a switch or a close ends.          | `CompositeVM` when the parent knows its children in advance; `DiscriminatorVM` when only the key matters.                                                  |
| `GroupVM<VM>`                                    | Container                  | Yes                         | Yes: an ordered list of one type, owned by the parent       | None                                                                                         | An ordered list of peer children, where no child is current.                                                          | `CompositeVM` when one child is current; `AggregateVM1` to `AggregateVM6` for fixed roles of different types.                                              |
| `FilteredCompositeVM`                            | Filtered view              | No (does not own its items) | No                                                          | Own cursor, with a cursor policy                                                             | A predicate subset of a composite's children.                                                                         | `ScoredFilteredCompositeVM` for a ranked subset; `SearchableState<T>` for a debounced search term over data.                                               |
| `ScoredFilteredCompositeVM`                      | Filtered view              | No (does not own its items) | No                                                          | Own cursor, with a cursor policy                                                             | A ranked subset of a composite's children, ordered by a scorer.                                                       | `FilteredCompositeVM` for a predicate subset. Rust has no separate type: `FilteredCompositeVm::scored`.                                                    |
| `SearchableState<T>`                             | Search helper              | No                          | No                                                          | None (search term)                                                                           | A debounced search term over a data supplier.                                                                         | `FilteredCompositeVM` for a predicate subset of a composite's children.                                                                                    |
| `PagedComposition<TVM>`                          | Paging view                | No                          | No                                                          | Current page index                                                                           | Pages held in memory over a source.                                                                                   | `TokenPagedComposition` for pages fetched by continuation token.                                                                                           |
| `TokenPagedComposition<TVM, TToken>`             | Paging view                | No                          | No                                                          | Continuation token                                                                           | Pages fetched by continuation token.                                                                                  | `PagedComposition` when the pages are held in memory.                                                                                                      |
| `ForwardingComponentVM<M>`                       | Decorator                  | Yes                         | No (wraps one inner VM)                                     | Inherited from the wrapped VM                                                                | Instrument, adapt or selectively override a shipped leaf without rewriting its surface.                               | A subclass of the component base (step 5) when you add state or commands instead of decorating a shipped VM.                                               |
| `ForwardingCompositeVM<VM>`                      | Decorator                  | Yes                         | Wraps a composite; children are the wrapped VM's            | Inherited from the wrapped VM                                                                | Instrument, adapt or selectively override a shipped composite.                                                        | A subclass of the component base (step 5) when you add state or commands instead of decorating a shipped VM.                                               |
| `ObservableDictionary<TKey1, TKey2, TValue>`     | Data collection            | No                          | No (entries)                                                | None                                                                                         | A two-key dictionary whose public shape is entries, with live read-only key views.                                    | `ObservableList<T>` or `ServicedObservableCollection<T>` for an ordered list.                                                                              |
| `AggregateChangeStream<T>`                       | Fan-in helper              | No                          | No (does not own its items)                                 | None                                                                                         | One host adapter must invalidate for a live collection's membership and for a local stream from each current member.  | `AggregateVM1` to `AggregateVM6` for fixed roles; a `GroupVM` or `CompositeVM` child collection when the children are owned.                               |

## 6.2.2.5. Data Rows And View-Models

An item with no lifecycle is a data row. It belongs in a data collection such as
`ObservableList`, `ServicedObservableCollection` or
`KeyedServicedObservableCollection`. The serviced collections do not own their
items. An item with its own lifecycle is a view-model child. A `GroupVM` or
`CompositeVM` child collection owns it and drives its construction and
destruction. See [Choosing A Collection](../builders-collections-tree-utilities.md#675-choosing-a-collection)
for the rule in full.

## 6.2.2.6. Node Graphs

A node graph, such as a network diagram or a dataflow pipeline, is data rows
(§6.2.2.5). VMx ships no node, port or edge view-model
([ADR-0461](../../../../spec/ADRs/0461-node-graphs-are-data-rows.md)). A group
is a node that other nodes name as their `parent`. One view-model holds the
graph, the expanded groups, the visible graph and the selection. The visible
graph follows these rules:

- A node shows when every group above it is expanded.
- An edge end inside a collapsed group moves to the outermost collapsed group.
  An edge that moves and then has both ends on one node is hidden.
- Edges with the same two shown ends merge; `members` lists their ids.
- An edge with an end that is not in the graph is not drawn. A node whose parent
  is not in the graph shows at the top level.
- A graph with a parent cycle is refused before any change.

The inspector is the only node-level view-model. It is a member of the graph
view-model and follows the selected node. An edit replaces the whole graph, so an
undo stack keeps earlier graphs, as
[Undo And Redo In The Editor](specialized/form-vm.md#629286-undo-and-redo-in-the-editor)
shows. Layout, pan, zoom and rendering stay in the view. A selection keeps the
`visible` object, so a view computes its layout again only when that object
changes.

<!-- checked-snippet: langs/typescript/tests/unit/nodeGraphRecipe.test.ts#node-graph -->

```typescript
/** A node record. `parent` is the one group that contains it, or null. */
interface GraphNode<N> {
  readonly id: string;
  readonly parent: string | null;
  readonly data: N;
}

/** An edge record. Ports, shapes and labels are fields of `data`. */
interface GraphEdge<E> {
  readonly id: string;
  readonly source: string;
  readonly target: string;
  readonly data: E;
}

interface GraphModel<N, E> {
  readonly nodes: readonly GraphNode<N>[];
  readonly edges: readonly GraphEdge<E>[];
}

/** One drawn edge. More than one member is a merged edge. */
interface VisibleEdge {
  readonly source: string;
  readonly target: string;
  readonly members: readonly string[];
}

interface VisibleGraph {
  readonly nodes: readonly string[];
  readonly edges: readonly VisibleEdge[];
}

/** The nodes and edges to draw. Refuses a graph with a parent cycle. */
function visibleGraph<N, E>(
  graph: GraphModel<N, E>,
  expanded: ReadonlySet<string>,
): VisibleGraph {
  const parentOf = new Map(graph.nodes.map((node) => [node.id, node.parent]));
  /** The outermost collapsed group above `id`, or `id` itself. */
  const shownAs = (id: string): string => {
    let shown = id;
    let steps = 0;
    let up = parentOf.get(id) ?? null;
    while (up !== null && parentOf.has(up)) {
      steps += 1;
      if (steps > parentOf.size) throw new Error("the graph has a parent cycle");
      if (!expanded.has(up)) shown = up;
      up = parentOf.get(up) ?? null;
    }
    return shown;
  };
  const nodes = graph.nodes.filter((node) => shownAs(node.id) === node.id).map((node) => node.id);
  const merged = new Map<string, { source: string; target: string; members: string[] }>();
  for (const edge of graph.edges) {
    if (!parentOf.has(edge.source) || !parentOf.has(edge.target)) continue;
    const source = shownAs(edge.source);
    const target = shownAs(edge.target);
    const moved = source !== edge.source || target !== edge.target;
    if (moved && source === target) continue; // inside a collapsed group
    const key = JSON.stringify([source, target]);
    const entry = merged.get(key) ?? { source, target, members: [] };
    entry.members.push(edge.id);
    merged.set(key, entry);
  }
  return { nodes, edges: [...merged.values()] };
}

interface GraphViewState<N, E> {
  readonly graph: GraphModel<N, E>;
  readonly expanded: ReadonlySet<string>;
  readonly visible: VisibleGraph;
  readonly selected: string | null;
}

/** One view-model for the whole graph; nodes and edges stay data rows. */
class GraphViewVM<N, E> extends ComponentVMOf<GraphViewState<N, E>> {
  /** The only node-level view-model: it shows the selected node. */
  readonly inspector: ComponentVMOf<GraphNode<N> | null>;

  constructor(name: string, graph: GraphModel<N, E>, hub: IMessageHub, dispatcher: IDispatcher) {
    const expanded = new Set<string>();
    super({
      name,
      model: { graph, expanded, visible: visibleGraph(graph, expanded), selected: null },
      hub,
      dispatcher,
      // The inspector follows the selection. When a subscriber changes the
      // model again, this runs once, for the last change.
      onModelChanged: (state) => {
        this.inspector.model = state.graph.nodes.find((node) => node.id === state.selected) ?? null;
      },
    });
    this.inspector = this.ownMember(
      new ComponentVMOf<GraphNode<N> | null>({
        name: `${name}.inspector`,
        model: null,
        hub,
        dispatcher,
      }),
    );
  }

  toggleGroup(group: string): void {
    const expanded = new Set(this.model.expanded);
    if (!expanded.delete(group)) expanded.add(group);
    this.model = { ...this.model, expanded, visible: visibleGraph(this.model.graph, expanded) };
  }

  /** Selects a node of the graph. Null or an unknown id clears the selection. */
  selectNode(id: string | null): void {
    const selected = this.model.graph.nodes.some((node) => node.id === id) ? id : null;
    if (selected !== this.model.selected) this.model = { ...this.model, selected };
  }

  /** An edit replaces the whole graph. It clears the selection of a removed node. */
  replaceGraph(graph: GraphModel<N, E>): void {
    const { expanded, selected } = this.model;
    this.model = {
      graph,
      expanded,
      visible: visibleGraph(graph, expanded),
      selected: graph.nodes.some((node) => node.id === selected) ? selected : null,
    };
  }

  protected override _onConstruct(): void {
    super._onConstruct();
    this._transitionChildren([this.inspector], true);
  }

  protected override _onDestruct(): void {
    this._transitionChildren([this.inspector], false, () => super._onDestruct());
  }
}
```
