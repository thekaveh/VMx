import Combine
//
// Background-child lifecycle tests (spec/02-lifecycle.md §6).
//
// A composite / group / aggregate reaches Constructed only once every child
// has reached Constructed, and Destructed only once every child has reached
// Destructed — including children whose hooks run on the background
// dispatcher. A background child that fails rolls the parent back; disposing
// a parent while it waits publishes nothing further. `ManualDispatcher` pumps
// the background work deterministically.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest

@testable import VMx

final class BackgroundChildLifecycleTests: XCTestCase {
    private struct Boom: Error {}

    private var hub: MessageHub!
    private var dispatcher: ManualDispatcher!
    private var statusLog: [String] = []
    private var cancellable: AnyCancellable?

    override func setUp() {
        super.setUp()
        hub = MessageHub()
        dispatcher = ManualDispatcher()
        statusLog = []
        cancellable = hub.messages
            .compactMap { $0 as? ConstructionStatusChangedMessage }
            .sink { [unowned self] in statusLog.append("\($0.senderName):\($0.status)") }
    }

    override func tearDown() {
        cancellable?.cancel()
        cancellable = nil
        super.tearDown()
    }

    private func background(_ name: String, failing: Bool = false) -> ComponentVM {
        var builder = ComponentVM.builder()
            .name(name)
            .services(hub: hub, dispatcher: dispatcher)
            .background(true)
        if failing { builder = builder.onConstruct { throw Boom() } }
        return try! builder.build()
    }

    /// Runs background hooks and their foreground completions until quiescent.
    private func pump() {
        for _ in 0..<10 {
            dispatcher.flushBackground()
            dispatcher.flushForeground()
        }
    }

    private func statuses(of name: String) -> [String] {
        statusLog.filter { $0.hasPrefix(name + ":") }
    }

    // ── Construct / destruct wait for background children ──────────────

    func testCompositeWaitsForBackgroundChildren() throws {
        let c1 = background("c1")
        let c2 = background("c2")
        let composite = CompositeVM<ComponentVM>(name: "comp", hub: hub, dispatcher: dispatcher)
        composite.add(c1)
        composite.add(c2)

        try composite.construct()
        XCTAssertEqual(composite.status, .constructing)
        XCTAssertEqual(c1.status, .constructing)
        pump()
        XCTAssertEqual(composite.status, .constructed)
        XCTAssertEqual(c1.status, .constructed)
        XCTAssertEqual(c2.status, .constructed)

        try composite.destruct()
        XCTAssertEqual(composite.status, .destructing)
        pump()
        XCTAssertEqual(composite.status, .destructed)
        XCTAssertEqual(c1.status, .destructed)
        XCTAssertEqual(c2.status, .destructed)
        XCTAssertEqual(
            statuses(of: "comp"),
            [
                "comp:constructing", "comp:constructed",
                "comp:destructing", "comp:destructed",
            ])
    }

    func testGroupWaitsForBackgroundChildren() throws {
        let g1 = background("g1")
        let g2 = background("g2")
        let group = GroupVM<ComponentVM>(name: "grp", hub: hub, dispatcher: dispatcher)
        group.add(g1)
        group.add(g2)

        try group.construct()
        XCTAssertEqual(group.status, .constructing)
        pump()
        XCTAssertEqual(group.status, .constructed)
        XCTAssertEqual(g1.status, .constructed)
        XCTAssertEqual(g2.status, .constructed)

        try group.destruct()
        XCTAssertEqual(group.status, .destructing)
        pump()
        XCTAssertEqual(group.status, .destructed)
        XCTAssertEqual(g1.status, .destructed)
        XCTAssertEqual(g2.status, .destructed)
    }

    /// A container waits for a forwarding decorator whose wrapped VM runs
    /// its hooks in the background (spec/02 §6, spec/09 §1).
    func testCompositeWaitsForBackgroundChildBehindDecorator() throws {
        let inner = try ComponentVMOf<Int>.builder()
            .name("c1")
            .model(1)
            .services(hub: hub, dispatcher: dispatcher)
            .background(true)
            .build()
        let child = ForwardingComponentVM(inner)
        let parent = CompositeVM<ComponentVMBase>(name: "comp", hub: hub, dispatcher: dispatcher)
        parent.add(child)

        try parent.construct()
        XCTAssertEqual(parent.status, .constructing)
        pump()
        XCTAssertEqual(parent.status, .constructed)
        XCTAssertEqual(child.status, .constructed)

        try parent.destruct()
        XCTAssertEqual(parent.status, .destructing)
        pump()
        XCTAssertEqual(parent.status, .destructed)
        XCTAssertEqual(child.status, .destructed)
    }

    /// A group waits for a forwarding decorator whose wrapped VM runs its
    /// hooks in the background (spec/02 §6, spec/09 §1).
    func testGroupWaitsForBackgroundChildBehindDecorator() throws {
        let inner = try ComponentVMOf<Int>.builder()
            .name("g1")
            .model(1)
            .services(hub: hub, dispatcher: dispatcher)
            .background(true)
            .build()
        let child = ForwardingComponentVM(inner)
        let parent = GroupVM<ComponentVMBase>(name: "grp", hub: hub, dispatcher: dispatcher)
        parent.add(child)

        try parent.construct()
        XCTAssertEqual(parent.status, .constructing)
        pump()
        XCTAssertEqual(parent.status, .constructed)
        XCTAssertEqual(child.status, .constructed)

        try parent.destruct()
        XCTAssertEqual(parent.status, .destructing)
        pump()
        XCTAssertEqual(parent.status, .destructed)
        XCTAssertEqual(child.status, .destructed)
    }

    /// A composite waits for a decorated composite whose leaf runs its hooks
    /// in the background (spec/02 §6, spec/09 §1).
    func testCompositeWaitsForDecoratedCompositeWithBackgroundLeaf() throws {
        let leaf = background("leaf")
        let inner = CompositeVM<ComponentVM>(name: "inner", hub: hub, dispatcher: dispatcher)
        inner.add(leaf)
        let decorated = ForwardingCompositeVM(inner)
        let outer = CompositeVM<ComponentVMBase>(name: "outer", hub: hub, dispatcher: dispatcher)
        outer.add(decorated)

        try outer.construct()
        XCTAssertEqual(outer.status, .constructing)
        pump()
        XCTAssertEqual(outer.status, .constructed)
        XCTAssertEqual(decorated.status, .constructed)
        XCTAssertEqual(leaf.status, .constructed)
    }

    func testAggregateWaitsForBackgroundComponents() throws {
        let aggregate = AggregateVM2<ComponentVM, ComponentVM>(
            name: "agg", hub: hub, dispatcher: dispatcher,
            factory1: { [unowned self] in background("a1") },
            factory2: { [unowned self] in background("a2") }
        )

        try aggregate.construct()
        XCTAssertEqual(aggregate.status, .constructing)
        pump()
        XCTAssertEqual(aggregate.status, .constructed)
        XCTAssertEqual(aggregate.component1?.status, .constructed)
        XCTAssertEqual(aggregate.component2?.status, .constructed)

        try aggregate.destruct()
        XCTAssertEqual(aggregate.status, .destructing)
        pump()
        XCTAssertEqual(aggregate.status, .destructed)
        XCTAssertEqual(aggregate.component1?.status, .destructed)
        XCTAssertEqual(aggregate.component2?.status, .destructed)
    }

    func testNestedCompositeWaitsForBackgroundLeaf() throws {
        let leaf = background("leaf")
        let inner = CompositeVM<ComponentVM>(name: "inner", hub: hub, dispatcher: dispatcher)
        inner.add(leaf)
        let outer = CompositeVM<CompositeVM<ComponentVM>>(
            name: "outer", hub: hub, dispatcher: dispatcher
        )
        outer.add(inner)

        try outer.construct()
        XCTAssertEqual(outer.status, .constructing)
        XCTAssertEqual(inner.status, .constructing)
        pump()
        XCTAssertEqual(outer.status, .constructed)
        XCTAssertEqual(inner.status, .constructed)
        XCTAssertEqual(leaf.status, .constructed)
    }

    /// COMP-025 — the selector runs once every child is Constructed.
    func testComp025CompositeSelectorRunsAfterBackgroundChildrenConstruct() throws {
        let t1 = background("t1")
        let t2 = background("t2")
        let composite = CompositeVM<ComponentVM>(
            name: "comp", hub: hub, dispatcher: dispatcher,
            currentSelector: { $0.last }
        )
        composite.add(t1)
        composite.add(t2)

        try composite.construct()
        XCTAssertNil(composite.current)
        pump()
        XCTAssertTrue(composite.current === t2)
        XCTAssertEqual(composite.status, .constructed)
    }

    func testCompositeReconstructWaitsForBackgroundChildren() throws {
        let r1 = background("r1")
        let r2 = background("r2")
        let composite = CompositeVM<ComponentVM>(name: "comp", hub: hub, dispatcher: dispatcher)
        composite.add(r1)
        composite.add(r2)
        try composite.construct()
        pump()
        statusLog.removeAll()

        try composite.reconstruct()
        XCTAssertEqual(composite.status, .destructing)
        pump()
        XCTAssertEqual(composite.status, .constructed)
        XCTAssertEqual(r1.status, .constructed)
        XCTAssertEqual(r2.status, .constructed)
        XCTAssertEqual(
            statuses(of: "comp"),
            [
                "comp:destructing", "comp:destructed",
                "comp:constructing", "comp:constructed",
            ])
    }

    // ── A failing background child rolls the parent back ─────

    func testFailingBackgroundChildRollsBackComposite() throws {
        let ok = background("ok")
        let bad = background("bad", failing: true)
        let composite = CompositeVM<ComponentVM>(name: "comp", hub: hub, dispatcher: dispatcher)
        composite.add(ok)
        composite.add(bad)

        try composite.construct()
        pump()
        XCTAssertEqual(composite.status, .destructed)
        XCTAssertEqual(bad.status, .destructed)
        XCTAssertTrue(composite.canConstruct(), "the rolled-back composite stays recoverable")
        XCTAssertEqual(statuses(of: "comp"), ["comp:constructing", "comp:destructed"])
    }

    func testFailingBackgroundChildRollsBackGroup() throws {
        let bad = background("bad", failing: true)
        let group = GroupVM<ComponentVM>(name: "grp", hub: hub, dispatcher: dispatcher)
        group.add(bad)

        try group.construct()
        pump()
        XCTAssertEqual(group.status, .destructed)
        XCTAssertEqual(bad.status, .destructed)
    }

    func testFailingBackgroundComponentRollsBackAggregate() throws {
        let aggregate = AggregateVM1<ComponentVM>(
            name: "agg", hub: hub, dispatcher: dispatcher,
            factory1: { [unowned self] in background("bad", failing: true) }
        )

        try aggregate.construct()
        pump()
        XCTAssertEqual(aggregate.status, .destructed)
        XCTAssertEqual(aggregate.component1?.status, .destructed)
    }

    // ── Dispose while waiting publishes no stray settle ────────────────

    func testDisposeWhileWaitingPublishesNoSettle() throws {
        let w1 = background("w1")
        let w2 = background("w2")
        let composite = CompositeVM<ComponentVM>(name: "comp", hub: hub, dispatcher: dispatcher)
        composite.add(w1)
        composite.add(w2)
        try composite.construct()
        composite.dispose()
        pump()
        XCTAssertEqual(composite.status, .disposed)
        XCTAssertEqual(w1.status, .disposed)
        XCTAssertEqual(w2.status, .disposed)
        XCTAssertEqual(statuses(of: "comp"), ["comp:constructing", "comp:disposed"])

        let g1 = background("g1")
        let group = GroupVM<ComponentVM>(name: "grp", hub: hub, dispatcher: dispatcher)
        group.add(g1)
        try group.construct()
        group.dispose()
        pump()
        XCTAssertEqual(g1.status, .disposed)
        XCTAssertEqual(statuses(of: "grp"), ["grp:constructing", "grp:disposed"])

        let aggregate = AggregateVM1<ComponentVM>(
            name: "agg", hub: hub, dispatcher: dispatcher,
            factory1: { [unowned self] in background("a1") }
        )
        try aggregate.construct()
        aggregate.dispose()
        pump()
        XCTAssertEqual(aggregate.component1?.status, .disposed)
        XCTAssertEqual(statuses(of: "agg"), ["agg:constructing", "agg:disposed"])
    }

    // ── Auto-construct-on-add while the container is Constructing ──────

    /// A child added while the container waits on a background child is
    /// constructed at add time and joined by the walk (spec/02 §6), whether
    /// it settles synchronously or on its own background dispatcher.
    func testAutoConstructOnAddDuringBackgroundWaitIsJoined() throws {
        for kind in ["composite", "group"] {
            let first = background("first")
            let lateDispatcher = ManualDispatcher()
            let lateForeground = try ComponentVM.builder()
                .name("lateForeground")
                .services(hub: hub, dispatcher: dispatcher)
                .build()
            let lateBackground = try ComponentVM.builder()
                .name("lateBackground")
                .services(hub: hub, dispatcher: lateDispatcher)
                .background(true)
                .build()
            let construct: () throws -> Void
            let status: () -> ConstructionStatus
            let add: (ComponentVM) -> Void
            if kind == "composite" {
                let root = CompositeVM<ComponentVM>(
                    name: "root", hub: hub, dispatcher: dispatcher,
                    childrenFactory: { [first] }, autoConstructOnAdd: true
                )
                construct = root.construct
                status = { root.status }
                add = { root.add($0) }
            } else {
                let root = GroupVM<ComponentVM>(
                    name: "root", hub: hub, dispatcher: dispatcher,
                    childrenFactory: { [first] }, autoConstructOnAdd: true
                )
                construct = root.construct
                status = { root.status }
                add = { root.add($0) }
            }

            try construct()
            XCTAssertEqual(status(), .constructing, kind)
            add(lateForeground)
            XCTAssertEqual(lateForeground.status, .constructed, kind)
            add(lateBackground)
            XCTAssertEqual(lateBackground.status, .constructing, kind)

            pump()  // the original child settles; the late one has not
            XCTAssertEqual(first.status, .constructed, kind)
            XCTAssertEqual(lateBackground.status, .constructing, kind)
            XCTAssertEqual(status(), .constructing, kind)

            lateDispatcher.flushBackground()
            lateDispatcher.flushForeground()
            pump()
            XCTAssertEqual(lateBackground.status, .constructed, kind)
            XCTAssertEqual(status(), .constructed, kind)
        }
    }

    // ── Factory population joins background children ───────────────────

    /// Runs the newest background work first; foreground work runs inline.
    private final class LifoDispatcher: Dispatcher {
        private var work: [() -> Void] = []
        func scheduleForeground(_ work: @escaping () -> Void) { work() }
        func scheduleBackground(_ work: @escaping () -> Void) { self.work.append(work) }
        func runAll() { while let next = work.popLast() { next() } }
    }

    /// Population starts every factory child before the child walk runs. A
    /// later child that fails while the walk waits on an earlier one is final:
    /// it is joined, never restarted, and the container rolls back.
    private func assertLaterFailingFactoryChildIsJoined(
        _ makeContainer: (MessageHub, Dispatcher, [ComponentVM]) -> ComponentVMBase
    ) throws {
        let lifo = LifoDispatcher()
        var badHookRuns = 0
        let ok = try ComponentVM.builder()
            .name("ok").services(hub: hub, dispatcher: lifo).background(true).build()
        let bad = try ComponentVM.builder()
            .name("bad").services(hub: hub, dispatcher: lifo).background(true)
            .onConstruct {
                badHookRuns += 1
                throw Boom()
            }
            .build()
        let container = makeContainer(hub, lifo, [ok, bad])

        try container.construct()
        XCTAssertEqual(ok.status, .constructing)
        XCTAssertEqual(bad.status, .constructing)
        lifo.runAll()

        XCTAssertEqual(badHookRuns, 1, "a joined child is never restarted")
        XCTAssertEqual(bad.status, .destructed)
        XCTAssertEqual(container.status, .destructed)
        XCTAssertTrue(container.canConstruct())
    }

    func testCompositeJoinsFactoryChildThatFailsWhileEarlierChildIsPending() throws {
        try assertLaterFailingFactoryChildIsJoined { hub, dispatcher, children in
            CompositeVM<ComponentVM>(
                name: "comp", hub: hub, dispatcher: dispatcher, childrenFactory: { children }
            )
        }
    }

    func testGroupJoinsFactoryChildThatFailsWhileEarlierChildIsPending() throws {
        try assertLaterFailingFactoryChildIsJoined { hub, dispatcher, children in
            GroupVM<ComponentVM>(
                name: "grp", hub: hub, dispatcher: dispatcher, childrenFactory: { children }
            )
        }
    }
}
