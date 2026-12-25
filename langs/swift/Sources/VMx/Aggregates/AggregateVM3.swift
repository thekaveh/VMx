//
// AggregateVM3<C1, C2, C3> — arity-3 aggregate viewmodel.
//
// See spec/08-aggregate-vm.md.
//
import Foundation

open class AggregateVM3<
    C1: ComponentVMBase, C2: ComponentVMBase, C3: ComponentVMBase
>: ComponentVMBase {
    /// Set once in `init`, before the aggregate is shared, so threads never
    /// race to create it (a `lazy var` could create two, #1546).
    private var aggregateParent: AggregateParent!
    private let factory1: () -> C1
    private let factory2: () -> C2
    private let factory3: () -> C3
    /// Native nodes: a read of a slot inside a frame is tracked (R15.1).
    public var component1: C1? { _tracked("component1", slot1) }
    public var component2: C2? { _tracked("component2", slot2) }
    public var component3: C3? { _tracked("component3", slot3) }
    private var slot1: C1?
    private var slot2: C2?
    private var slot3: C3?

    public init(
        name: String, hint: String = "",
        hub: MessageHubProtocol, dispatcher: Dispatcher,
        factory1: @escaping () -> C1,
        factory2: @escaping () -> C2,
        factory3: @escaping () -> C3
    ) {
        self.factory1 = factory1
        self.factory2 = factory2
        self.factory3 = factory3
        super.init(name: name, hint: hint, hub: hub, dispatcher: dispatcher)
        aggregateParent = AggregateParent(owner: self) { [unowned self] in
            self.childComponents
        }
    }

    open override var type: ViewModelType { .aggregate }

    open override func _onConstruct() throws {
        try aggregateParent.withTransaction {
            try super._onConstruct()
            let c1 = factory1()
            let c2 = factory2()
            let c3 = factory3()
            let previous: [ComponentVMBase?] = [slot1, slot2, slot3]
            guard
                try installAggregateSlots(
                    parent: aggregateParent, previous: previous, next: [c1, c2, c3],
                    assign: {
                        slot1 = c1
                        slot2 = c2
                        slot3 = c3
                    })
            else { return }
            // Background components defer Constructed until each is (spec/02 §6).
            try _transitionContainerChildren([c1, c2, c3] as [ComponentVMBase], construct: true)
        }
    }

    open override func _onDestruct() throws {
        let components = childComponents
        try _transitionContainerChildren(components, construct: false) {
            try super._onDestruct()
        }
    }

    open override func dispose() {
        // LIFE-013 at the base's admitted-hook boundary (LIFE-015): a foreign
        // disposal disposes no slot while this aggregate's hook runs. The
        // slots are read when the cascade starts, so the snapshot waits for an
        // active slot replacement (spec/08 §4). A re-entrant or concurrent
        // dispose returns at once (spec/02 §7.1).
        _disposeWithChildren(snapshot: { [unowned self] in
            aggregateParent.slotSnapshot()
        })
    }

    public static func builder() -> AggregateVM3Builder<C1, C2, C3> {
        AggregateVM3Builder<C1, C2, C3>()
    }
}

// MARK: - _TreeContainer (nil slots skipped, UTIL-002)

extension AggregateVM3: _TreeContainer {
    var childComponents: [ComponentVMBase] {
        var out: [ComponentVMBase] = []
        if let c = component1 { out.append(c) }
        if let c = component2 { out.append(c) }
        if let c = component3 { out.append(c) }
        return out
    }
}
