//
// FilteredCompositeVM.swift — visible projection over a CompositeVM source.
//
// Registered reactive state (phase 3b, behind the internal switch): `visible`
// and `current` are native nodes, and `visibleCount` reads the node of
// `visible` (R15.1). Each recompute and each cursor change is one library
// publication that commits them where it stores the new values, before
// `collectionChanged` and `changed` deliver (R15.2). Inside an evaluation
// frame each mutation traps (R5.7). The cursor moves change `current` only
// through `setCurrentResult(_:)`.
//
import Combine

public enum FilteredCursorPolicy {
    case snapToFirst
    case clear
    @available(*, deprecated, message: "Behaves exactly like .clear; use .clear (ADR-0443).")
    case preserveIfVisible
}

open class FilteredCompositeVM<Child: ComponentVMBase> {
    let source: CompositeVM<Child>
    private var predicate: (Child) -> Bool
    /// The optional comparer that orders the visible items (ADR-0306). Read by
    /// `ScoredFilteredCompositeVM`, which breaks score ties with it.
    var order: ((Child, Child) -> Bool)?
    private let cursorPolicy: FilteredCursorPolicy
    private var visibleStorage: [Child] = []
    private var cancellables: Set<AnyCancellable> = []
    private var disposed = false
    private let changedSubject = PassthroughSubject<Void, Never>()
    private let collectionChangedSubject = PassthroughSubject<CollectionChangedEvent, Never>()
    private var currentStorage: Child?
    /// The native nodes (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    /// A native node: a read inside a frame is tracked (R15.1).
    public var visible: [Child] { _tracked("visible", visibleStorage) }
    /// Reads the native node of `visible` (R15.1).
    public var visibleCount: Int { _tracked("visible", visibleStorage.count) }
    /// A native node: a read inside a frame is tracked (R15.1).
    public var current: Child? {
        get { _tracked("current", currentStorage) }
        set { setCurrent(newValue) }
    }

    /// When `true`, next on the last visible item selects the first, and
    /// previous on the first selects the last. Off by default. Setting it
    /// never moves `current` or publishes `changed` (spec/06 §9, ADR-0333).
    public var wrap: Bool = false

    public var changed: AnyPublisher<Void, Never> {
        changedSubject.eraseToAnyPublisher()
    }

    /// One `reset` after each projection recompute, before `changed`. A change
    /// of `current` alone publishes nothing here. A `PagedComposition` built
    /// with `init(sourceFiltered:pageSize:)` follows this stream (spec/06 §9,
    /// spec/21 §5.5, ADR-0305). Completes at `dispose()`.
    public var collectionChanged: AnyPublisher<CollectionChangedEvent, Never> {
        collectionChangedSubject.eraseToAnyPublisher()
    }

    public init(
        _ source: CompositeVM<Child>,
        cursorPolicy: FilteredCursorPolicy = .snapToFirst,
        predicate: @escaping (Child) -> Bool = { _ in true }
    ) {
        self.source = source
        self.cursorPolicy = cursorPolicy
        self.predicate = predicate
        source.collectionChanged
            .sink { [weak self] _ in self?.recompute() }
            .store(in: &cancellables)
        recompute()
    }

    init(
        _ source: CompositeVM<Child>,
        cursorPolicy: FilteredCursorPolicy,
        predicate: @escaping (Child) -> Bool,
        deferInitialRecompute: Bool
    ) {
        self.source = source
        self.cursorPolicy = cursorPolicy
        self.predicate = predicate
        source.collectionChanged
            .sink { [weak self] _ in self?.recompute() }
            .store(in: &cancellables)
        if !deferInitialRecompute { recompute() }
    }

    /// Creates a view whose visible items are ordered by `areInIncreasingOrder`.
    /// Items that compare equal keep source order (spec/06 §9, ADR-0306).
    public convenience init(
        _ source: CompositeVM<Child>,
        cursorPolicy: FilteredCursorPolicy = .snapToFirst,
        predicate: @escaping (Child) -> Bool = { _ in true },
        areInIncreasingOrder: @escaping (Child, Child) -> Bool
    ) {
        self.init(
            source, cursorPolicy: cursorPolicy, predicate: predicate, deferInitialRecompute: true)
        order = areInIncreasingOrder
        recompute()
    }

    public func setPredicate(_ predicate: @escaping (Child) -> Bool) {
        ReactiveLibrary.trapping("setPredicate(_:)", .publication) {
            // A disposed projection stays frozen (disposal contract, DISP-006).
            guard !disposed else { return }
            self.predicate = predicate
            recompute()
        }
    }

    /// Runs the current predicate again over the current source children and
    /// reconciles `current` by the cursor policy, as `setPredicate(_:)` does.
    /// Use it when the predicate reads state outside the source, such as a
    /// search term. It publishes one reset and one `changed`. A disposed
    /// projection changes nothing (spec/06 §9, ADR-0307).
    public func refresh() {
        ReactiveLibrary.trapping("refresh()", .publication) { recompute() }
    }

    /// Sets the comparer that orders the visible items, or clears it with `nil`.
    /// Either change recomputes the projection once (spec/06 §9, ADR-0306).
    public func setOrder(_ areInIncreasingOrder: ((Child, Child) -> Bool)?) {
        ReactiveLibrary.trapping("setOrder(_:)", .publication) {
            // A disposed projection stays frozen (disposal contract, DISP-006).
            guard !disposed else { return }
            order = areInIncreasingOrder
            recompute()
        }
    }

    /// Moves the cursor to `item`, which must be `nil` or a visible item.
    /// Another item is a programmer error and traps, as the `current` setter
    /// does (ADR-0009). `setCurrentResult(_:)` is the catchable form
    /// (ADR-0217).
    public func setCurrent(_ item: Child?) {
        if case .failure(let error) = setCurrentResult(item) {
            preconditionFailure("current must be nil or a visible item: \(error)")
        }
    }

    /// Catchable form of `setCurrent(_:)` (ADR-0217). For a non-`nil` item
    /// that is not visible, it returns a `CompositeMembershipError` failure,
    /// changes nothing and emits nothing on `changed`. C#, Python and
    /// TypeScript `SetCurrent` raise for the same item. A disposed projection
    /// stays frozen and ignores the call.
    @discardableResult
    public func setCurrentResult(_ item: Child?) -> Result<Void, CompositeMembershipError> {
        ReactiveLibrary.trapping("setCurrentResult(_:)", .publication) { storeCurrent(item) }
    }

    private func storeCurrent(_ item: Child?) -> Result<Void, CompositeMembershipError> {
        guard !disposed else { return .success(()) }
        if let item, !visibleStorage.contains(where: { $0 === item }) {
            return .failure(
                CompositeMembershipError(
                    memberName: item.name, compositeName: source.name, reason: .notVisible
                ))
        }
        if currentStorage === item { return .success(()) }
        currentStorage = item
        _commitNative(["current"])
        changedSubject.send(())
        return .success(())
    }

    /// Moves to the next visible item. At the last item it clamps, or selects
    /// the first with `wrap`. With no current item, or a hidden one, it selects
    /// the first visible item. Each move goes through `setCurrent(_:)`, so
    /// `changed` fires only for an effective change (spec/06 §9, ADR-0333).
    public func moveToNextVisible() {
        guard !disposed else { return }
        guard !visibleStorage.isEmpty else {
            setCurrent(nil)
            return
        }
        guard let currentStorage,
            let index = visibleStorage.firstIndex(where: { $0 === currentStorage })
        else {
            setCurrent(visibleStorage[0])
            return
        }
        let last = visibleStorage.count - 1
        if index < last {
            setCurrent(visibleStorage[index + 1])
        } else {
            setCurrent(visibleStorage[wrap ? 0 : last])
        }
    }

    /// Moves to the previous visible item. At the first item it clamps, or
    /// selects the last with `wrap`. With no current item, or a hidden one, it
    /// selects the first visible item (spec/06 §9, ADR-0333).
    public func moveToPreviousVisible() {
        guard !disposed else { return }
        guard !visibleStorage.isEmpty else {
            setCurrent(nil)
            return
        }
        guard let currentStorage,
            let index = visibleStorage.firstIndex(where: { $0 === currentStorage })
        else {
            setCurrent(visibleStorage[0])
            return
        }
        if index > 0 {
            setCurrent(visibleStorage[index - 1])
        } else {
            setCurrent(visibleStorage[wrap ? visibleStorage.count - 1 : 0])
        }
    }

    /// Selects the first visible item in `visible` order, or `nil` on an empty
    /// projection (spec/06 §9, ADR-0333).
    public func moveToFirstVisible() {
        guard !disposed else { return }
        setCurrent(visibleStorage.first)
    }

    /// Selects the last visible item in `visible` order, or `nil` on an empty
    /// projection (spec/06 §9, ADR-0333).
    public func moveToLastVisible() {
        guard !disposed else { return }
        setCurrent(visibleStorage.last)
    }

    /// Reads the source once with `snapshot()`, so a removal on another thread
    /// cannot trap the read (ADR-0187). With a comparer, equal items keep their
    /// source order (ADR-0306); Swift's `sorted(by:)` is not guaranteed stable,
    /// so ties are broken by source offset.
    open func orderedVisible() -> [Child] {
        guard let order else { return source.snapshot().filter(predicate) }
        return source.snapshot().enumerated()
            .filter { predicate($0.element) }
            .sorted { lhs, rhs in
                if order(lhs.element, rhs.element) { return true }
                if order(rhs.element, lhs.element) { return false }
                return lhs.offset < rhs.offset
            }
            .map(\.element)
    }

    /// One library publication, also for a change of the source and for the
    /// first recompute (R5.7, R15.2).
    func recompute() {
        ReactiveLibrary.run(.publication) { publishProjection() }
    }

    private func publishProjection() {
        guard !disposed else { return }
        visibleStorage = orderedVisible()
        let previous = currentStorage
        if let currentStorage, !visibleStorage.contains(where: { $0 === currentStorage }) {
            self.currentStorage = cursorPolicy == .snapToFirst ? visibleStorage.first : nil
        } else if currentStorage == nil && cursorPolicy == .snapToFirst {
            currentStorage = visibleStorage.first
        }
        _commitNative(currentStorage === previous ? ["visible"] : ["visible", "current"])
        collectionChangedSubject.send(CollectionChangedEvent.reset())
        changedSubject.send(())
    }

    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .mutation) {
            guard !disposed else { return }
            disposed = true
            cancellables.removeAll()
            changedSubject.send(completion: .finished)
            collectionChangedSubject.send(completion: .finished)
            _releaseNativeNodes()
        }
    }
}

extension FilteredCompositeVM: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.filteredView }
}
