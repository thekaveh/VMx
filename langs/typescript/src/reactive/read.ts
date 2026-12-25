/**
 * `read(source, name)` (R15.3, R15.4; internal until #2168): a tracked read of one property of a VMx object that a
 * computed does not own. It is the migration bridge: a computed follows a view-model that still notifies by hand
 * through an announcement node, and once that view-model registers the name, the same call reads the node.
 *
 * The rows below are the native names of each library class (R15.1). A direct read of a native property is tracked
 * without `read()`; the rows tell a native name from a hand-notified one.
 */
import { AggregateVM1 } from "../aggregates/aggregateVM1.js";
import { AggregateVM2 } from "../aggregates/aggregateVM2.js";
import { AggregateVM3 } from "../aggregates/aggregateVM3.js";
import { AggregateVM4 } from "../aggregates/aggregateVM4.js";
import { AggregateVM5 } from "../aggregates/aggregateVM5.js";
import { AggregateVM6 } from "../aggregates/aggregateVM6.js";
import { ChoiceState } from "../capabilities/choiceState.js";
import { ExpandableState } from "../capabilities/expandableState.js";
import { SearchableState } from "../capabilities/searchableState.js";
import { ChangeSet } from "../collections/changeSet.js";
import { KeyedServicedObservableCollection } from "../collections/keyedServicedObservableCollection.js";
import { ObservableDictionary } from "../collections/observableDictionary.js";
import { ObservableList } from "../collections/observableList.js";
import { PagedComposition } from "../collections/pagedComposition.js";
import { ReadOnlyObservableList } from "../collections/readOnlyObservableList.js";
import { SelectionSet } from "../collections/selectionSet.js";
import { ServicedObservableCollection } from "../collections/servicedObservableCollection.js";
import { TokenPagedComposition } from "../collections/tokenPagedComposition.js";
import { AsyncRelayCommand } from "../commands/asyncRelayCommand.js";
import { ComponentVMBase } from "../components/componentVMBase.js";
import { ComponentVMOf } from "../components/componentVMOf.js";
import { ReadonlyComponentVMOf } from "../components/readonlyComponentVMOf.js";
import { CompositeVMBase } from "../composites/compositeVMBase.js";
import { FilteredCompositeVM } from "../composites/filteredCompositeVM.js";
import { ModalVM } from "../dialogs/modalVM.js";
import { FormVM } from "../forms/formVM.js";
import type { ForwardingWrapper } from "../forwarding/forwardingParents.js";
import { GroupVM } from "../groups/groupVM.js";
import { HierarchicalVM } from "../hierarchical/hierarchicalVM.js";
import { TreeSelection } from "../hierarchical/treeSelection.js";
import { NotificationVM } from "../notifications/notificationVM.js";
import { DerivedProperty } from "../properties/derivedProperty.js";
import { AsyncResourceVM } from "../state/asyncResourceVM.js";
import { DiscriminatorVM } from "../state/discriminatorVM.js";
import { identityOf, isViewModel, viewModels } from "./activation.js";
import { isTracking } from "./graph.js";
import { trackAnnouncement } from "./native.js";
import { nativeTracking } from "./nativeSwitch.js";

type LibraryClass<T> = abstract new (...args: never) => T;
type Row = readonly [type: LibraryClass<object>, names: readonly string[]];

function row<T extends object>(type: LibraryClass<T>, ...names: (keyof T & string)[]): Row {
  return [type, names];
}

const NATIVE_NAMES: readonly Row[] = [
  row(ComponentVMBase, "status", "isConstructed", "isCurrent"),
  row(ComponentVMOf, "model", "modeledHint"),
  row(ReadonlyComponentVMOf, "model", "modeledHint"),
  row(CompositeVMBase, "current", "currentChild", "count"),
  row(GroupVM, "count"),
  row(HierarchicalVM, "children", "parent", "depth", "isRoot", "isLeaf", "isFirst", "isLast", "path"),
  row(AggregateVM1, "component1"),
  row(AggregateVM2, "component1", "component2"),
  row(AggregateVM3, "component1", "component2", "component3"),
  row(AggregateVM4, "component1", "component2", "component3", "component4"),
  row(AggregateVM5, "component1", "component2", "component3", "component4", "component5"),
  row(AggregateVM6, "component1", "component2", "component3", "component4", "component5", "component6"),
  row(AsyncResourceVM, "state"),
  row(ExpandableState, "isExpanded"),
  row(ChoiceState, "current", "options"),
  row(DiscriminatorVM, "activeKey", "modalDepth"),
  row(FormVM, "model", "snapshot", "isDirty", "errors", "isValid", "isApproving"),
  row(DerivedProperty, "value"),
  row(SearchableState, "searchTerm"),
  row(PagedComposition, "pageSize", "currentPageIndex", "pageCount", "isPagingEnabled", "items", "count"),
  row(TokenPagedComposition, "items", "currentToken", "hasMore"),
  row(ServicedObservableCollection, "length"),
  row(KeyedServicedObservableCollection, "length"),
  row(ObservableList, "length"),
  row(ReadOnlyObservableList, "length"),
  row(ObservableDictionary, "size", "keys1", "keys2"),
  row(SelectionSet, "items", "count"),
  row(ChangeSet, "count", "isEmpty"),
  row(AsyncRelayCommand, "isExecuting"),
  row(NotificationVM, "isResolved", "remainingMs", "opacity"),
  row(FilteredCompositeVM, "visible", "visibleCount", "current"),
  row(TreeSelection, "current"),
  row(ModalVM, "isDismissed", "result"),
];

/** True when `name` is a native property of the library class of `source` (R15.1). */
function isNativeName(source: object, name: string): boolean {
  return NATIVE_NAMES.some(([type, names]) => source instanceof type && names.includes(name));
}

/**
 * Returns `source[name]`, and inside a frame records a dependency (R15.3): on the node when `source` publishes `name`,
 * registered or native, and otherwise, for a view-model, on the announcement node of the view-model and `name`. A
 * forwarding decorator that has not registered the name can override the property or pass it on, so the read records
 * its announcement node and also what a read of the object that it wraps records. The dependency is recorded before the
 * read, so a getter that throws is followed too (R16.1).
 *
 * Any other source raises the usage error, inside or outside a frame: a plain object, or a VMx object without a native
 * node of that name. Outside every frame, nothing is recorded and no node is made.
 */
export function read<S extends object, K extends keyof S & string>(source: S, name: K): S[K] {
  if (isViewModel(source)) {
    if (isTracking()) recordRead(source, name);
  } else if (!isNativeName(source, name)) {
    const className = (source.constructor as { readonly name?: string } | undefined)?.name ?? "object";
    throw new Error(`read(): ${className} has no native node '${name}' (not a VMx object, or no such node)`);
  }
  // The getter of a native property records its own node.
  return source[name];
}

function recordRead(source: ComponentVMBase, name: string): void {
  const vms = viewModels();
  const identity = identityOf(source);
  // The layers of forwarding decorators, down to the first one that registered the name.
  for (let layer = source; ; layer = (layer as ForwardingWrapper).wrappedBase) {
    const entry = vms.stateOf(layer)?.entries.get(name);
    if (entry !== undefined) {
      // The accessor that the registration installed on `source` records its node.
      if (layer === source) return;
      try {
        entry.get();
      } catch {
        // The read is recorded (R16.1); the getter of `source` decides what `read()` returns.
      }
      return;
    }
    if (layer === identity) break;
    trackAnnouncement(layer, name);
  }
  // Also for an override of the getter that does not call the library's.
  if (isNativeName(identity, name)) nativeTracking?.track(identity, name);
  else trackAnnouncement(identity, name);
}
