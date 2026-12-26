//
// ForwardingCompositeVM<Child> — transparent forwarding decorator for
// `CompositeVM<Child>`.
//
// Delegates every overridable member — the inherited component surface plus
// the composite collection/selection surface — to the wrapped composite by
// default (spec/09-forwarding.md §2). Subclasses override an individual member;
// the rest keep delegating. Mirrors `forwardingCompositeVM.ts`.
//
// `Sequence` conformance forwards iteration to the wrapped's children in order
// (FWD-003), so `Array(fwd)` / `for c in fwd` yield the wrapped children.
//
// Swift port note: this decorator forwards `collectionChanged`/`batchUpdate` and
// the typed component-selection surface (`canSelectComponent`/`selectComponent`/
// `deselectComponent`) and all concrete collection mutations to `_wrapped` — as
// an is-a subclass it cannot omit inherited members without leaving
// live-but-wrong ones. `name`/`hint` are `let` (see ForwardingComponentVM) and
// are copied at init.
//
// See spec/09-forwarding.md.
//
import Combine
import Foundation

open class ForwardingCompositeVM<Child: ComponentVMBase>: CompositeVM<Child> {
    /// The decorated composite. `public` so subclasses (and instrumentation)
    /// can reach the wrapped instance directly.
    public let _wrapped: CompositeVM<Child>

    public init(_ wrapped: CompositeVM<Child>) {
        self._wrapped = wrapped
        super.init(
            name: wrapped.name,
            hint: wrapped.hint,
            hub: wrapped.hub,
            dispatcher: wrapped.dispatcher
        )
        // R3.8: the identity's activation cascade reaches this decorator.
        _followReactiveIdentity()
    }

    // spec/09 §1-2 (FWD-002/FWD-004): the decorator and the wrapped composite
    // are one ownership identity, so a parent holding either one owns both and
    // single-parent transfer moves the decorator too. Mirrors
    // ForwardingComponentVM.
    override var _ownershipIdentity: ComponentVMBase { _wrapped._ownershipIdentity }
    override var _wrappedLayer: ComponentVMBase? { _wrapped }

    override var _transferOwnershipParent: OwnershipParentVM? {
        _ownershipParent ?? _ownershipIdentity._transferOwnershipParent
    }

    override func _ownershipParentDidChange(to newParent: OwnershipParentVM?) {
        // Runs under this decorator's link lock and takes only the wrapped
        // identity's (#1546).
        _ownershipIdentity._updateForwardingOwner(newParent != nil ? self : nil, decorator: self)
    }

    // ── Identity / kind ─────────────────────────────────────────────────
    open override var type: ViewModelType { _wrapped.type }

    // ── State ───────────────────────────────────────────────────────────
    open override var status: ConstructionStatus { _wrapped.status }
    open override var isConstructed: Bool { _wrapped.isConstructed }
    open override var isCurrent: Bool { _wrapped.isCurrent }
    open override var propertyChanged: AnyPublisher<String, Never> {
        _wrapped.propertyChanged
    }
    /// The wrapped VM runs the lifecycle hooks, so its publisher carries a
    /// background hook failure (ADR-0409).
    open override var backgroundErrors: AnyPublisher<Error, Never> {
        _wrapped.backgroundErrors
    }

    /// Raises `propertyName` on the wrapped VM's local channel only. The
    /// decorator's `propertyChanged` is the wrapped VM's publisher, so the
    /// helper acts on the wrapped VM (#1352).
    public override func _raisePropertyChanged(_ propertyName: String) {
        _passOn(propertyName) { _wrapped._raisePropertyChanged(propertyName) }
    }

    /// Publishes through the wrapped VM: the hub message names the wrapped VM
    /// as its sender, and its `propertyChanged` emits once (#1352).
    public override func _notifyPropertyChanged(_ propertyName: String) {
        _passOn(propertyName) { _wrapped._notifyPropertyChanged(propertyName) }
    }

    // The parent commits the flag on the decorator it holds; route it to the
    // wrapped composite so `isCurrent` (which reads `_wrapped`) stays truthful.
    override func _commitIsCurrent(_ value: Bool) -> Bool {
        _wrapped._commitIsCurrent(value)
    }

    override func _publishIsCurrent() {
        _wrapped._publishIsCurrent()
    }

    // ── Built-in commands (override the getters to delegate) ────────────
    // FWD-001: the decorator's commands ARE the wrapped VM's commands. When
    // the decorator is parented, the wrapped VM's selection routes through
    // the decorator's parent (ComponentVMBase._forwardingSelectionOwner), so
    // executing them selects/deselects the decorator.
    open override var selectCommand: RelayCommand { _wrapped.selectCommand }
    open override var deselectCommand: RelayCommand { _wrapped.deselectCommand }
    open override var selectNextCommand: RelayCommand { _wrapped.selectNextCommand }
    open override var selectPreviousCommand: RelayCommand { _wrapped.selectPreviousCommand }
    open override var reconstructCommand: RelayCommand { _wrapped.reconstructCommand }

    // ── Lifecycle ───────────────────────────────────────────────────────
    open override func canConstruct() -> Bool { _wrapped.canConstruct() }
    open override func construct() throws { try _wrapped.construct() }
    open override func canDestruct() -> Bool { _wrapped.canDestruct() }
    open override func destruct() throws { try _wrapped.destruct() }
    open override func canReconstruct() -> Bool { _wrapped.canReconstruct() }
    open override func reconstruct() throws { try _wrapped.reconstruct() }
    open override func own(_ cleanup: @escaping () throws -> Void) { _wrapped.own(cleanup) }
    open override func own(_ cancellable: any Cancellable) { _wrapped.own(cancellable) }
    open override func dispose() { _wrapped.dispose() }

    // A parent waits on the wrapped instance's in-flight transition.
    override func _awaitSettle(
        from transient: ConstructionStatus,
        _ callback: @escaping () -> Void
    ) -> UInt64? {
        _wrapped._awaitSettle(from: transient, callback)
    }
    override func _cancelSettleWait(_ id: UInt64) { _wrapped._cancelSettleWait(id) }
    override func _isInTransition(_ transient: ConstructionStatus) -> Bool {
        _wrapped._isInTransition(transient)
    }

    // ── Selection (ComponentVMBase) ─────────────────────────────────────
    // Parented, the decorator is the child its parent holds: select through
    // the parent with the decorator itself (mirrors ForwardingComponentVM).
    open override func canSelect() -> Bool {
        ForwardingSelection.canSelect(self, wrapped: _wrapped)
    }
    open override func select() { ForwardingSelection.select(self, wrapped: _wrapped) }
    open override func canDeselect() -> Bool {
        ForwardingSelection.canDeselect(self, wrapped: _wrapped)
    }
    open override func deselect() { ForwardingSelection.deselect(self, wrapped: _wrapped) }

    // ── ParentVM ────────────────────────────────────────────────────────
    open override var supportsChildSelection: Bool { _wrapped.supportsChildSelection }
    open override var currentChild: ComponentVMBase? { _wrapped.currentChild }
    open override func selectChild(_ vm: ComponentVMBase) { _wrapped.selectChild(vm) }
    open override func deselectChild(_ vm: ComponentVMBase) { _wrapped.deselectChild(vm) }

    // Typed component-selection surface: forward to the wrapped composite.
    // Without these, the decorator's own (empty) base children would make
    // canSelectComponent → false and selectComponent/deselectComponent throw
    // CompositeMembershipError for every legitimate wrapped child.
    open override func canSelectComponent(_ vm: Child) -> Bool { _wrapped.canSelectComponent(vm) }
    open override func selectComponent(_ vm: Child) throws { try _wrapped.selectComponent(vm) }
    open override func deselectComponent(_ vm: Child) throws { try _wrapped.deselectComponent(vm) }

    // ── Collection surface ──────────────────────────────────────────────
    open override var count: Int { _wrapped.count }
    open override func at(_ index: Int) -> Child { _wrapped.at(index) }
    override func _childIfPresent(at index: Int) -> Child? { _wrapped._childIfPresent(at: index) }
    // Forward snapshot() too: every mutation goes to _wrapped, so the inherited
    // CompositeVM.snapshot() (which reads this decorator's own always-empty
    // children array) would report zero members and break the
    // ObservableMembershipSource contract — e.g. AggregateChangeStream would see
    // no members while structural pulses still arrive via collectionChanged.
    open override func snapshot() -> [Child] { _wrapped.snapshot() }

    open override var current: Child? {
        get { _wrapped.current }
        set { _wrapped.current = newValue }
    }
    open override func canSetCurrent(_ value: Child?) -> Bool {
        _wrapped.canSetCurrent(value)
    }
    open override func setCurrent(_ value: Child?) throws {
        try _wrapped.setCurrent(value)
    }

    open override func add(_ child: Child) { _wrapped.add(child) }
    open override func addResult(_ child: Child) -> Result<Void, ContainerOwnershipError> {
        _wrapped.addResult(child)
    }
    open override func insert(_ child: Child, at index: Int) { _wrapped.insert(child, at: index) }
    open override func insertResult(
        _ child: Child,
        at index: Int
    ) -> Result<Void, ContainerOwnershipError> {
        _wrapped.insertResult(child, at: index)
    }
    open override func remove(_ child: Child) -> Bool { _wrapped.remove(child) }
    open override func removeAt(_ index: Int) { _wrapped.removeAt(index) }
    @discardableResult
    open override func removeAtResult(_ index: Int) -> Result<Void, ContainerOwnershipError> {
        _wrapped.removeAtResult(index)
    }
    open override func replace(at index: Int, with child: Child) {
        _wrapped.replace(at: index, with: child)
    }
    open override func replaceResult(
        at index: Int,
        with child: Child
    ) -> Result<Void, ContainerOwnershipError> {
        _wrapped.replaceResult(at: index, with: child)
    }
    open override func clear() { _wrapped.clear() }
    open override func move(from fromIndex: Int, to toIndex: Int) throws {
        try _wrapped.move(from: fromIndex, to: toIndex)
    }

    open override func makeIterator() -> AnyIterator<Child> {
        let wrapped = _wrapped
        var index = 0
        return AnyIterator {
            guard index < wrapped.count else { return nil }
            defer { index += 1 }
            return wrapped.at(index)
        }
    }

    // Forward the collection-changed stream and batch coalescing to the wrapped
    // composite. As an is-a subclass the decorator inherits its own (never-fed)
    // subject / batch counter; without these overrides subscribers to
    // `decorator.collectionChanged` would silently receive no events and
    // `decorator.batchUpdate()` would coalesce nothing (see ADR-0059 §2.1).
    open override var collectionChanged: AnyPublisher<CollectionChangedEvent, Never> {
        _wrapped.collectionChanged
    }
    open override func subscribeMembership(
        _ callback: @escaping () -> Void
    ) -> AnyCancellable {
        _wrapped.subscribeMembership(callback)
    }
    open override func batchUpdate() -> BatchUpdateHandle { _wrapped.batchUpdate() }
}
