//
// AggregateVM6<C1..C6> — arity-6 aggregate viewmodel.
//
// See spec/08-aggregate-vm.md (AGG-006 added in spec v2.2).
//
import Foundation

open class AggregateVM6<
    C1: ComponentVMBase, C2: ComponentVMBase,
    C3: ComponentVMBase, C4: ComponentVMBase,
    C5: ComponentVMBase, C6: ComponentVMBase
>: ComponentVMBase {
    /// Set once in `init`, before the aggregate is shared, so threads never
    /// race to create it (a `lazy var` could create two, #1546).
    private var aggregateParent: AggregateParent!
    private let factory1: () -> C1
    private let factory2: () -> C2
    private let factory3: () -> C3
    private let factory4: () -> C4
    private let factory5: () -> C5
    private let factory6: () -> C6
    /// Native nodes: a read of a slot inside a frame is tracked (R15.1).
    public var component1: C1? { _tracked("component1", slot1) }
    public var component2: C2? { _tracked("component2", slot2) }
    public var component3: C3? { _tracked("component3", slot3) }
    public var component4: C4? { _tracked("component4", slot4) }
    public var component5: C5? { _tracked("component5", slot5) }
    public var component6: C6? { _tracked("component6", slot6) }
    private var slot1: C1?
    private var slot2: C2?
    private var slot3: C3?
    private var slot4: C4?
    private var slot5: C5?
    private var slot6: C6?

    public init(
        name: String, hint: String = "",
        hub: MessageHubProtocol, dispatcher: Dispatcher,
        factory1: @escaping () -> C1,
        factory2: @escaping () -> C2,
        factory3: @escaping () -> C3,
        factory4: @escaping () -> C4,
        factory5: @escaping () -> C5,
        factory6: @escaping () -> C6
    ) {
        self.factory1 = factory1
        self.factory2 = factory2
        self.factory3 = factory3
        self.factory4 = factory4
        self.factory5 = factory5
        self.factory6 = factory6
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
            let c4 = factory4()
            let c5 = factory5()
            let c6 = factory6()
            let previous: [ComponentVMBase?] = [
                slot1, slot2, slot3, slot4, slot5, slot6,
            ]
            guard
                try installAggregateSlots(
                    parent: aggregateParent, previous: previous,
                    next: [c1, c2, c3, c4, c5, c6],
                    assign: {
                        slot1 = c1
                        slot2 = c2
                        slot3 = c3
                        slot4 = c4
                        slot5 = c5
                        slot6 = c6
                    })
            else { return }

            // Background components defer Constructed until each is (spec/02 §6).
            try _transitionContainerChildren(
                [c1, c2, c3, c4, c5, c6] as [ComponentVMBase], construct: true)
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

    public static func builder() -> AggregateVM6Builder<C1, C2, C3, C4, C5, C6> {
        AggregateVM6Builder<C1, C2, C3, C4, C5, C6>()
    }
}

// MARK: - _TreeContainer (nil slots skipped, UTIL-002)

extension AggregateVM6: _TreeContainer {
    var childComponents: [ComponentVMBase] {
        var out: [ComponentVMBase] = []
        if let c = component1 { out.append(c) }
        if let c = component2 { out.append(c) }
        if let c = component3 { out.append(c) }
        if let c = component4 { out.append(c) }
        if let c = component5 { out.append(c) }
        if let c = component6 { out.append(c) }
        return out
    }
}
