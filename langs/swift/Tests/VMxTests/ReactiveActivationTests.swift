//
// Activation (phase 2, #2125): the triggers (a) to (e) of R4.2, silent
// baselines and memoization (R4.1), and the container parts: composite,
// group, aggregate and hierarchical children (R4.1 step 2, R4.2 c and d).
// Ports the activation cases of the prototype (`activation.test.ts`); each
// test names the rules it checks. Trigger (f) is #2135's.
//
import Combine
import Foundation
import XCTest

@testable import VMx

/// A view-model with state `n`.
private final class Source: ComponentVM {
    @Observed var n = 1
}

/// A computed over a source that logs each evaluation, and a hook that logs.
private final class Reader: ComponentVM {
    let source: Source
    let log: ReactiveLog<String>
    @Computed(\Reader.twiceValue) var twice: Int

    init(
        _ name: String, source: Source, log: ReactiveLog<String>, hub: MessageHubProtocol,
        dispatcher: Dispatcher = ImmediateDispatcher.shared, background: Bool = false
    ) {
        self.source = source
        self.log = log
        super.init(name: name, hub: hub, dispatcher: dispatcher, background: background)
    }

    private var twiceValue: Int {
        log.append("eval:\(source.n)")
        return source.n * 2
    }

    override func _onConstruct() throws {
        log.append("onConstruct")
        try super._onConstruct()
    }
}

/// A view-model whose computed logs its name at each evaluation, so the log
/// counts the baselines.
private class Counted: ComponentVM {
    let log: ReactiveLog<String>
    @Computed(\Counted.valueValue) var value: Int

    init(_ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var valueValue: Int {
        log.append(name)
        return 0
    }
}

/// A child that reports Constructed and does not construct, so that no
/// construct of its own activates it: only its container can (R4.2 c).
private final class Settled: Counted {
    override var status: ConstructionStatus { .constructed }

    override func construct() throws {}
}

/// A composite whose computed logs its name.
private final class CountedComposite: CompositeVM<ComponentVMBase> {
    let log: ReactiveLog<String>
    @Computed(\CountedComposite.valueValue) var value: Int

    init(_ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var valueValue: Int {
        log.append(name)
        return 0
    }
}

/// Two computeds, the first of which reads the second (R4.1 step 3).
private final class Chain: ComponentVM {
    let log: ReactiveLog<String>
    @Observed var n = 1
    @Computed(\Chain.topValue) var top: Int
    @Computed(\Chain.lowValue) var low: Int

    init(log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: "chain", hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var topValue: Int {
        log.append("top")
        return low + 1
    }

    private var lowValue: Int {
        log.append("low")
        return n
    }
}

/// A computed whose evaluation fails while the source is negative: it
/// catches the write error of a write in its own frame (R4.4, R16.7).
private final class Fragile: ComponentVM {
    let source: Source
    @Observed var marker = 0
    @Computed(\Fragile.valueValue) var value: Int

    init(source: Source, hub: MessageHubProtocol) {
        self.source = source
        super.init(name: "fragile", hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var valueValue: Int {
        if source.n < 0 { try? Reactive.set(\Fragile._marker, on: self, to: source.n) }
        return source.n
    }

    func readValue() throws -> Int {
        try Reactive.read(\Fragile._value, on: self)
    }
}

/// A hierarchical node whose computed logs its name.
private final class TreeNode: HierarchicalVM<Int, TreeNode> {
    let log: ReactiveLog<String>
    @Computed(\TreeNode.valueValue) var value: Int

    init(
        _ name: String, model: Int, log: ReactiveLog<String>, hub: MessageHubProtocol,
        children: @escaping (TreeNode) -> [TreeNode] = { _ in [] }
    ) {
        self.log = log
        super.init(
            model: model, childrenFactory: children, hub: hub,
            dispatcher: ImmediateDispatcher.shared, name: name)
    }

    private var valueValue: Int {
        log.append(name)
        return model
    }
}

/// Collects an error that a body on another thread throws.
private final class ThreadOutcome: @unchecked Sendable {
    var error: Error?
}

final class ReactiveActivationTests: ReactiveTestCase {
    private let hub = MessageHub()
    private let log = ReactiveLog<String>()

    // ── Trigger (a): construct (R4.2 a, R13.1 step 2) ───────────────────

    /// Logs the lifecycle statuses that `vm` publishes on its hub.
    private func logStatuses(of name: String) {
        log.keep(
            hub.messages.sink { [log] message in
                guard let message = message as? ConstructionStatusChangedMessage,
                    message.senderName == name
                else { return }
                log.append("status:\(message.status)")
            })
    }

    func testTheFirstConstructActivatesAfterConstructingAndBeforeOnConstruct() throws {
        // R4.2 a, R4.1, R13.1 steps 1 to 3
        let source = keep(Source(name: "source", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let reader = keep(Reader("reader", source: source, log: log, hub: hub))
        let names = reactiveHubLog(hub)
        logStatuses(of: "reader")
        source.n = 2
        XCTAssertEqual(names.take(), ["source.n"])
        XCTAssertEqual(log.take(), [], "nothing activated the reader")

        try reader.construct()
        XCTAssertEqual(
            log.take(), ["status:constructing", "eval:2", "onConstruct", "status:constructed"])
        XCTAssertEqual(names.take(), [], "activation announces nothing")
        source.n = 3
        XCTAssertEqual(names.take(), ["source.n", "reader.twice"])
        XCTAssertEqual(log.take(), ["eval:3"])
        try reader.destruct()
        try reader.construct()
        XCTAssertEqual(
            log.take().filter { $0.hasPrefix("eval") }, [],
            "a later construct takes no baseline again")
    }

    func testTheFirstConstructActivatesBeforeABackgroundOnConstruct() throws {
        // R4.2 a, R13.1 steps 1 to 3: the background path
        let dispatcher = ManualDispatcher()
        let source = keep(Source(name: "source", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let reader = keep(
            Reader(
                "reader", source: source, log: log, hub: hub, dispatcher: dispatcher,
                background: true))
        logStatuses(of: "reader")
        try reader.construct()
        XCTAssertEqual(log.take(), ["status:constructing", "eval:1"])
        dispatcher.flushBackground()
        dispatcher.flushForeground()
        XCTAssertEqual(log.take(), ["onConstruct", "status:constructed"])
    }

    func testADestructActivatesNothingAndADestructedViewModelKeepsAnnouncing() throws {
        // R4.2 a, R4.6: only a construct activates; once activated, a
        // destructed view-model keeps computing and announcing.
        let source = keep(Source(name: "source", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let reader = keep(Reader("reader", source: source, log: log, hub: hub))
        try reader.destruct()
        XCTAssertFalse(reader._reactiveActivated)
        try reader.construct()
        try reader.destruct()
        XCTAssertEqual(reader.status, .destructed)
        let names = reactiveHubLog(hub)
        source.n = 9
        XCTAssertEqual(names.take(), ["source.n", "reader.twice"])
        XCTAssertEqual(reader.twice, 18)
    }

    // ── Trigger (b): the local surface (R4.2 b) ─────────────────────────

    func testTheFirstSubscriptionToTheLocalSurfaceActivates() {
        // R4.2 b
        let source = keep(Source(name: "source", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let reader = keep(Reader("reader", source: source, log: log, hub: hub))
        let names = reactiveHubLog(hub)
        source.n = 5
        XCTAssertEqual(names.take(), ["source.n"])
        let subscription = reader.propertyChanged.sink { _ in }
        XCTAssertEqual(log.take(), ["eval:5"])
        let second = reader.propertyChanged.sink { _ in }
        XCTAssertEqual(log.take(), [], "a later subscription does not activate again")
        source.n = 6
        XCTAssertEqual(names.take(), ["source.n", "reader.twice"])
        subscription.cancel()
        second.cancel()
    }

    // ── Trigger (e) and idempotence (R4.2 e, R4.3) ──────────────────────

    func testActivateIsIdempotentAndRefusedOnceTheDisposalStarted() {
        // R4.2 e, R4.3
        let source = keep(Source(name: "source", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let reader = keep(Reader("reader", source: source, log: log, hub: hub))
        Reactive.activate(reader)
        Reactive.activate(reader)
        XCTAssertEqual(log.take(), ["eval:1"])
        let other = keep(Reader("other", source: source, log: log, hub: hub))
        other.dispose()
        Reactive.activate(other)
        XCTAssertFalse(other._reactiveActivated)
        let names = reactiveHubLog(hub)
        source.n = 2
        XCTAssertEqual(names.take(), ["source.n", "reader.twice"])
    }

    // ── Baselines and memoization (R4.1 step 3, R3.9) ───────────────────

    func testActivationAnnouncesNothingAndEvaluatesEachComputedOnce() {
        // R4.1 step 3, R3.9: `top` reads `low`, so `low`'s baseline finds it
        // up to date.
        let names = reactiveHubLog(hub)
        let chain = keep(Chain(log: log, hub: hub))
        Reactive.activate(chain)
        XCTAssertEqual(log.take(), ["top", "low"])
        XCTAssertEqual(names.take(), [])
        XCTAssertEqual(chain.top, 2)
        XCTAssertEqual(log.take(), [], "the values are memoized")
    }

    func testAnActivatedComputedIsMemoizedAndEvaluatedAgainOnlyAfterADependencyChanged() {
        // R3.9, R6.4
        let source = keep(Source(name: "source", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let unrelated = keep(
            Source(name: "unrelated", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let reader = keep(Reader("reader", source: source, log: log, hub: hub))
        Reactive.activate(reader)
        _ = log.take()
        for _ in 0..<5 { XCTAssertEqual(reader.twice, 2) }
        unrelated.n = 7
        XCTAssertEqual(log.take(), [])
        source.n = 3
        XCTAssertEqual(log.take(), ["eval:3"])
        XCTAssertEqual(reader.twice, 6)
        XCTAssertEqual(log.take(), [])
    }

    func testAFailingBaselineIsSilentAndItsRecoveryIsAnnounced() throws {
        // R4.1 step 3, R4.4, R16.3, R16.7
        let source = keep(Source(name: "source", hub: hub, dispatcher: ImmediateDispatcher.shared))
        source.n = -1
        let fragile = keep(Fragile(source: source, hub: hub))
        let names = reactiveHubLog(hub)
        Reactive.activate(fragile)
        XCTAssertEqual(names.take(), [], "no announcement")
        XCTAssertEqual(fragile.marker, 0, "the write applied nothing")
        XCTAssertThrowsError(try fragile.readValue())
        source.n = 4
        XCTAssertEqual(names.take(), ["source.n", "fragile.value"])
        XCTAssertEqual(fragile.value, 4)
    }

    // ── Trigger (c) and the cascade (R4.1 step 2, R4.2 c, d) ────────────

    func testAnAttachedChildOfAnActivatedCompositeOrGroupIsActivated() {
        // R4.2 c: add, insert, replace and transfer
        let composite = keep(
            CompositeVM<ComponentVM>(
                name: "composite", hub: hub, dispatcher: ImmediateDispatcher.shared))
        composite.add(keep(Counted("early", log: log, hub: hub)))
        XCTAssertEqual(log.take(), [])
        Reactive.activate(composite)
        XCTAssertEqual(log.take(), ["early"])
        composite.add(keep(Counted("added", log: log, hub: hub)))
        composite.insert(keep(Counted("inserted", log: log, hub: hub)), at: 0)
        composite.replace(at: 0, with: keep(Counted("replacing", log: log, hub: hub)))
        let elsewhere = keep(
            CompositeVM<ComponentVM>(
                name: "elsewhere", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let moved = keep(Counted("moved", log: log, hub: hub))
        elsewhere.add(moved)
        composite.add(moved)
        XCTAssertEqual(log.take(), ["added", "inserted", "replacing", "moved"])

        let group = keep(
            GroupVM<ComponentVM>(name: "group", hub: hub, dispatcher: ImmediateDispatcher.shared))
        group.add(keep(Counted("early", log: log, hub: hub)))
        XCTAssertEqual(log.take(), [])
        Reactive.activate(group)
        XCTAssertEqual(log.take(), ["early"])
        group.add(keep(Counted("added", log: log, hub: hub)))
        group.insert(keep(Counted("inserted", log: log, hub: hub)), at: 0)
        group.replace(at: 0, with: keep(Counted("replacing", log: log, hub: hub)))
        XCTAssertEqual(log.take(), ["added", "inserted", "replacing"])
    }

    func testTheCascadeActivatesContainerChildrenInContainerOrderDepthFirst() {
        // R4.1 step 2, R4.2 d
        let outer = keep(CountedComposite("outer", log: log, hub: hub))
        for (name, children) in [("inner1", ["a", "b"]), ("inner2", ["c"])] {
            let inner = keep(CountedComposite(name, log: log, hub: hub))
            for child in children { inner.add(keep(Counted(child, log: log, hub: hub))) }
            outer.add(inner)
        }
        XCTAssertEqual(log.take(), [])
        Reactive.activate(outer)
        XCTAssertEqual(log.take(), ["a", "b", "inner1", "c", "inner2", "outer"])
    }

    func testRolledBackAddActivatesNothing() {
        // R4.2 c: an activated composite O inside an unactivated composite P;
        // adding P to O would close a parent cycle.
        let parent = keep(CountedComposite("p", log: log, hub: hub))
        let owned = keep(CountedComposite("o", log: log, hub: hub))
        parent.add(owned)
        Reactive.activate(owned)
        XCTAssertEqual(log.take(), ["o"])
        guard case .failure(.cycle) = owned.addResult(parent) else {
            return XCTFail("the add should fail with .cycle")
        }
        XCTAssertEqual(log.take(), [])
        XCTAssertFalse(parent._reactiveActivated)
    }

    func testFailedPopulationActivatesNothing() {
        // R4.2 c: a children factory that returns one fresh child twice.
        let child = keep(Counted("twice", log: log, hub: hub))
        let composite = keep(
            CompositeVM<ComponentVM>(
                name: "composite", hub: hub, dispatcher: ImmediateDispatcher.shared,
                childrenFactory: { [child, child] }))
        XCTAssertThrowsError(try composite.construct()) { error in
            guard case .duplicate = error as? ContainerOwnershipError else {
                return XCTFail("expected .duplicate, got \(error)")
            }
        }
        XCTAssertEqual(log.take(), [])
        XCTAssertFalse(child._reactiveActivated)
    }

    func testEveryChildThatAPopulationAttachesIsActivatedOnce() throws {
        // R4.2 c: the children report Constructed, so the population
        // constructs none of them and only its own activation can activate
        // them.
        let composite = keep(
            CompositeVM<Counted>(
                name: "composite", hub: hub, dispatcher: ImmediateDispatcher.shared,
                childrenFactory: { [log, hub] in
                    [Settled("c1", log: log, hub: hub), Settled("c2", log: log, hub: hub)]
                }))
        try composite.construct()
        XCTAssertEqual(log.take(), ["c1", "c2"])
        XCTAssertTrue(composite.snapshot().allSatisfy { $0._reactiveActivated })

        let group = keep(
            GroupVM<Counted>(
                name: "group", hub: hub, dispatcher: ImmediateDispatcher.shared,
                childrenFactory: { [log, hub] in
                    [Settled("g1", log: log, hub: hub), Settled("g2", log: log, hub: hub)]
                }))
        try group.construct()
        XCTAssertEqual(log.take(), ["g1", "g2"])
    }

    func testThePopulatedSlotsOfAnActivatedAggregateAreActivatedBeforeTheirConstruct() throws {
        // R4.2 c: each slot takes its baseline before it publishes
        // Constructing, for every arity.
        log.keep(
            hub.messages.sink { [log] message in
                guard let message = message as? ConstructionStatusChangedMessage,
                    message.senderName.hasPrefix("s")
                else { return }
                log.append("\(message.senderName):\(message.status)")
            })
        let slot = { [log, hub] (name: String) in { Counted(name, log: log, hub: hub) } }
        let services = (hub: hub as MessageHubProtocol, dispatcher: ImmediateDispatcher.shared)
        let aggregates: [ComponentVMBase] = [
            AggregateVM1(
                name: "a1", hub: services.hub, dispatcher: services.dispatcher,
                factory1: slot("s1")),
            AggregateVM2(
                name: "a2", hub: services.hub, dispatcher: services.dispatcher,
                factory1: slot("s1"), factory2: slot("s2")),
            AggregateVM3(
                name: "a3", hub: services.hub, dispatcher: services.dispatcher,
                factory1: slot("s1"), factory2: slot("s2"), factory3: slot("s3")),
            AggregateVM4(
                name: "a4", hub: services.hub, dispatcher: services.dispatcher,
                factory1: slot("s1"), factory2: slot("s2"), factory3: slot("s3"),
                factory4: slot("s4")),
            AggregateVM5(
                name: "a5", hub: services.hub, dispatcher: services.dispatcher,
                factory1: slot("s1"), factory2: slot("s2"), factory3: slot("s3"),
                factory4: slot("s4"), factory5: slot("s5")),
            AggregateVM6(
                name: "a6", hub: services.hub, dispatcher: services.dispatcher,
                factory1: slot("s1"), factory2: slot("s2"), factory3: slot("s3"),
                factory4: slot("s4"), factory5: slot("s5"), factory6: slot("s6")),
        ]
        for (offset, aggregate) in aggregates.enumerated() {
            keep(aggregate)
            try aggregate.construct()
            let names = (1...offset + 1).map { "s\($0)" }
            let statuses = names.flatMap { ["\($0):constructing", "\($0):constructed"] }
            XCTAssertEqual(log.take(), names + statuses, "arity \(offset + 1)")
        }
    }

    // ── Hierarchical children (R4.1 step 2, R4.2 c, d) ──────────────────

    func testAHierarchicalChildAddedReparentedOrAttachedUnderAnActivatedNodeIsActivated() throws {
        // R4.2 c
        let root = keep(TreeNode("root", model: 0, log: log, hub: hub))
        Reactive.activate(root)
        XCTAssertEqual(log.take(), ["root"])
        root.addChild(keep(TreeNode("added", model: 1, log: log, hub: hub)))
        XCTAssertEqual(log.take(), ["added"])

        let other = keep(TreeNode("other", model: 10, log: log, hub: hub))
        let moved = keep(TreeNode("moved", model: 2, log: log, hub: hub))
        other.addChild(moved)
        XCTAssertEqual(log.take(), [], "the other tree is not activated")
        try root.reparentChild(moved)
        XCTAssertEqual(log.take(), ["moved"])

        // The nested item's parent is the other item of the batch.
        let batch = [
            keep(TreeNode("batched", model: 3, log: log, hub: hub)),
            keep(TreeNode("nested", model: 5, log: log, hub: hub)),
        ]
        let result = root.attachMany(
            batch, keyOf: { $0.model }, parentKeyOf: { $0.model == 5 ? 3 : nil },
            onMissingParent: .reject)
        XCTAssertEqual(result.added.count, 2)
        XCTAssertTrue(batch[1].parent === batch[0])
        XCTAssertEqual(log.take(), ["batched", "nested"])
    }

    func testAHierarchicalChildIsActivatedWhenItMaterializesUnderAnActivatedNode() {
        // R4.2 c, R4.2 d: the cascade does not materialize lazy children.
        let lazy = keep(
            TreeNode(
                "lazy", model: 0, log: log, hub: hub,
                children: { [log, hub] _ in [TreeNode("lazy-child", model: 1, log: log, hub: hub)] }
            ))
        Reactive.activate(lazy)
        XCTAssertEqual(log.take(), ["lazy"])
        XCTAssertFalse(lazy.isChildrenMaterialized)
        XCTAssertEqual(lazy.children.count, 1)
        XCTAssertEqual(log.take(), ["lazy-child"])

        let early = keep(
            TreeNode(
                "early", model: 0, log: log, hub: hub,
                children: { [log, hub] _ in [TreeNode("early-child", model: 1, log: log, hub: hub)]
                }
            ))
        XCTAssertEqual(early.children.count, 1)
        XCTAssertEqual(log.take(), [])
        Reactive.activate(early)
        XCTAssertEqual(log.take(), ["early-child", "early"])
    }

    func testTheHierarchicalCascadeActivatesEachNodeAfterItsChildren() {
        // R4.1 step 2
        let root = keep(TreeNode("r", model: 0, log: log, hub: hub))
        let a = keep(TreeNode("a", model: 1, log: log, hub: hub))
        root.addChild(a)
        a.addChild(keep(TreeNode("a1", model: 2, log: log, hub: hub)))
        a.addChild(keep(TreeNode("a2", model: 3, log: log, hub: hub)))
        root.addChild(keep(TreeNode("b", model: 4, log: log, hub: hub)))
        XCTAssertEqual(log.take(), [])
        Reactive.activate(root)
        XCTAssertEqual(log.take(), ["a1", "a2", "a", "b", "r"])
    }

    func testTheCascadeOverADeepTreeDoesNotRecursePerLevel() {
        // R4.1 step 2, ADR-0247 D3: 10,000 levels on a 512 KiB stack, which
        // a cascade with one call frame per level overflows.
        let levels = 10_000
        let log = log
        let hub = hub
        let outcome = ThreadOutcome()
        let finished = DispatchSemaphore(value: 0)
        let thread = Thread {
            func build(_ depth: Int) -> TreeNode {
                TreeNode(
                    "n\(depth)", model: depth, log: log, hub: hub,
                    children: { _ in depth + 1 == levels ? [] : [build(depth + 1)] })
            }
            let top = build(0)
            var chain = [top]
            while let next = chain[chain.count - 1].children.first { chain.append(next) }
            Reactive.activate(top)
            let order = log.take()
            if order.count != levels || order.first != "n\(levels - 1)" || order.last != "n0" {
                outcome.error = ReactiveError.usage("unexpected order of \(order.count) baselines")
            }
            // Released deepest first, so freeing the chain does not recurse.
            for node in chain.reversed() { node.invalidateChildren() }
            finished.signal()
        }
        thread.stackSize = 512 * 1024
        thread.start()
        XCTAssertEqual(finished.wait(timeout: .now() + hangGuard), .success)
        XCTAssertNil(outcome.error)
    }
}
