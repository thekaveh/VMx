//
// Members registered with an owner (phase 5, #2145): `member(_:)` and its
// factory form, the refusals and the containers that refuse an owned
// view-model (R11.1 to R11.3), the member walks of construct and destruct
// (R13.1 step 4, R13.2 step 4), the dispose order (R13.3 step 3), late
// registration (R11.4), removal at disposal (R11.5), and the member part of
// activation (R4.1 step 2, R4.2 c, d). Ports the cases of the prototype's
// `members.test.ts` and the R11.5 block of `fix-r2.test.ts`; each test names
// the rules it checks. The walks are in ReactiveMemberWalkTests.swift.
//
import Combine
import XCTest

@testable import VMx

private struct Boom: Error, Equatable {
    let name: String
}

/// A view-model that logs its hooks as `name.construct`, `name.destruct` and
/// `name.dispose`, and runs an optional step inside each.
private class Leaf: ComponentVMOf<Int> {
    let log: ReactiveLog<String>
    var failConstruct = false
    var failDestruct = false
    var whileConstructing: (() throws -> Void)?
    var whileDestructing: (() throws -> Void)?
    var whileDisposing: (() -> Void)?

    init(
        _ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol,
        dispatcher: Dispatcher = ImmediateDispatcher.shared, background: Bool = false
    ) {
        self.log = log
        super.init(
            name: name, initialModel: 0, hub: hub, dispatcher: dispatcher, background: background)
    }

    override func _onConstruct() throws {
        log.append("\(name).construct")
        try whileConstructing?()
        if failConstruct { throw Boom(name: name) }
    }

    override func _onDestruct() throws {
        log.append("\(name).destruct")
        try whileDestructing?()
        if failDestruct { throw Boom(name: name) }
    }

    override func _onDispose() {
        log.append("\(name).dispose")
        whileDisposing?()
        super._onDispose()
    }
}

/// A composite that logs its own hooks; its children log theirs.
private final class Shelf: CompositeVM<ComponentVMBase> {
    let log: ReactiveLog<String>

    init(_ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    override func _onConstruct() throws {
        log.append("\(name).construct")
        try super._onConstruct()
    }

    override func _onDestruct() throws {
        try super._onDestruct()
        log.append("\(name).destruct")
    }

    override func _onDispose() {
        log.append("\(name).dispose")
        super._onDispose()
    }
}

/// A hierarchical node.
private final class TreeNode: HierarchicalVM<Int, TreeNode> {
    init(
        _ name: String, model: Int = 0, hub: MessageHubProtocol,
        children: @escaping (TreeNode) -> [TreeNode] = { _ in [] }
    ) {
        super.init(
            model: model, childrenFactory: children, hub: hub,
            dispatcher: ImmediateDispatcher.shared, name: name)
    }
}

/// A view-model whose computed logs its name at each evaluation, so the log
/// records the order of the baselines of an activation.
private final class Probe: ComponentVM {
    let log: ReactiveLog<String>
    @Computed(\Probe.valueValue) var value: Int

    init(_ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var valueValue: Int {
        log.append(name)
        return 0
    }
}

/// A composite whose computed logs its name.
private final class ProbeShelf: CompositeVM<ComponentVMBase> {
    let log: ReactiveLog<String>
    @Computed(\ProbeShelf.valueValue) var value: Int

    init(_ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var valueValue: Int {
        log.append(name)
        return 0
    }
}

/// A computed that registers a member inside its own evaluation frame and
/// catches the error (R5.7, R16.7).
private final class Registrar: ComponentVM {
    @Observed var n = 0
    @Computed(\Registrar.registeringValue) var registering: Int
    var candidate: ComponentVMBase?
    var caught: [Error] = []

    private var registeringValue: Int {
        if let candidate {
            do {
                try member(candidate)
            } catch {
                caught.append(error)
            }
        }
        return n
    }
}

final class ReactiveMemberTests: ReactiveTestCase {
    private let hub = MessageHub()
    private let log = ReactiveLog<String>()
    private var statuses: [String] = []
    private var subscriptions: [AnyCancellable] = []

    override func setUp() {
        super.setUp()
        subscriptions.append(
            hub.messages
                .compactMap { $0 as? ConstructionStatusChangedMessage }
                .sink { [unowned self] in statuses.append("\($0.senderName):\($0.status)") })
    }

    override func tearDown() {
        subscriptions.removeAll()
        super.tearDown()
    }

    private func leaf(
        _ name: String, _ dispatcher: Dispatcher = ImmediateDispatcher.shared,
        background: Bool = false
    ) -> Leaf {
        Leaf(name, log: log, hub: hub, dispatcher: dispatcher, background: background)
    }

    /// Runs background hooks and their foreground completions until quiescent.
    private func pump(_ dispatcher: ManualDispatcher) {
        for _ in 0..<10 {
            dispatcher.flushBackground()
            dispatcher.flushForeground()
        }
    }

    private func names(_ vms: [ComponentVMBase]) -> [String] { vms.map(\.name) }

    private func assertUsage(
        _ body: @autoclosure () throws -> Any, _ message: String,
        file: StaticString = #filePath, line: UInt = #line
    ) {
        XCTAssertThrowsError(try body(), message, file: file, line: line) { error in
            guard case .usage = error as? ReactiveError else {
                return XCTFail("\(message): expected .usage, got \(error)", file: file, line: line)
            }
        }
    }

    private func assertInconsistentParent(
        _ result: Result<Void, ContainerOwnershipError>,
        file: StaticString = #filePath, line: UInt = #line
    ) {
        guard case .failure(.inconsistentParent) = result else {
            return XCTFail("expected .inconsistentParent, got \(result)", file: file, line: line)
        }
    }

    // ── Injection (R11.1, R11.2) ────────────────────────────────────────

    func testTheFactoryFormPassesTheOwnersHubAndDispatcherAndRegistersTheResult() throws {
        // R11.1, R11.2
        let dispatcher = ManualDispatcher()
        let owner = leaf("O", dispatcher)
        var services: (hub: MessageHubProtocol, dispatcher: Dispatcher)?
        let member = try owner.member { hub, dispatcher in
            services = (hub, dispatcher)
            return Leaf("M", log: self.log, hub: hub, dispatcher: dispatcher)
        }
        XCTAssertTrue(services?.hub === owner.hub)
        XCTAssertTrue(services?.dispatcher === dispatcher)
        XCTAssertTrue(member.hub === owner.hub)
        XCTAssertTrue(member._memberOwner === owner)
        XCTAssertEqual(names(owner._lifecycleMembers()), ["M"])
        XCTAssertTrue(try owner.member(member) === member, "a repeat returns the member")
        XCTAssertEqual(names(owner._lifecycleMembers()), ["M"], "a repeat registers nothing")
    }

    func testADecoratorRegistersOnItsIdentityAndADecoratedMemberFollowsItsIdentity() throws {
        // R3.8, R11.1, R11.3, R11.5
        let inner = leaf("I")
        let decorator = ForwardingComponentVM(inner)
        let member = try decorator.member { hub, dispatcher in
            Leaf("M", log: self.log, hub: hub, dispatcher: dispatcher)
        }
        XCTAssertTrue(member._memberOwner === inner)
        XCTAssertEqual(names(inner._lifecycleMembers()), ["M"])
        XCTAssertEqual(names(decorator._lifecycleMembers()), ["M"], "it answers for its identity")
        assertUsage(try inner.member(decorator), "the owner's own identity")

        let owner = leaf("O")
        let wrapped = leaf("W")
        let face = ForwardingComponentVM(wrapped)
        try owner.member(face)
        XCTAssertTrue(wrapped._memberOwner === owner, "the link is on the identity")
        XCTAssertTrue(try owner.member(wrapped) === wrapped)
        XCTAssertEqual(owner._lifecycleMembers().count, 1)
        XCTAssertTrue(owner._lifecycleMembers().first === face)
        let container = CompositeVM<ComponentVMBase>(
            name: "C", hub: hub, dispatcher: ImmediateDispatcher.shared)
        assertInconsistentParent(container.addResult(face))
        assertInconsistentParent(container.addResult(wrapped))
        try owner.construct()
        XCTAssertEqual(wrapped.status, .constructed)
        wrapped.dispose()
        XCTAssertTrue(owner._lifecycleMembers().isEmpty, "the decorated entry left the list")
        XCTAssertNil(wrapped._memberOwner)
    }

    // ── Refusals (R11.3, R5.7) ──────────────────────────────────────────

    func testEachRefusalThrowsTheUsageErrorAndRegistersNothing() throws {
        // R11.3
        let top = leaf("T")
        let owner = try top.member(leaf("O"))
        let first = try owner.member(leaf("M1"))
        let unchanged = { [unowned self] in
            XCTAssertEqual(self.names(owner._lifecycleMembers()), ["M1"])
            XCTAssertEqual(self.names(top._lifecycleMembers()), ["O"])
            XCTAssertTrue(owner._memberOwner === top)
            XCTAssertTrue(first._memberOwner === owner)
        }

        assertUsage(try owner.member(owner), "the owner itself")
        let decorated = ForwardingComponentVM(owner)
        assertUsage(try owner.member(decorated), "the owner's ownership identity")
        unchanged()

        let other = leaf("other")
        assertUsage(try other.member(first), "a view-model with another owner")
        let held = leaf("held")
        other.ownMember(held)
        assertUsage(try owner.member(held), "a view-model that ownMember registered")
        XCTAssertTrue(held._memberOwner === other)
        unchanged()

        let composite = CompositeVM<ComponentVMBase>(
            name: "C", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let child = leaf("child")
        composite.add(child)
        assertUsage(try owner.member(child), "a CompositeVM child")
        XCTAssertNil(child._memberOwner)
        let root = TreeNode("root", hub: hub)
        let node = TreeNode("node", hub: hub)
        _ = root.addChild(node)
        assertUsage(try owner.member(node), "a HierarchicalVM child")
        XCTAssertNil(node._memberOwner)
        unchanged()

        assertUsage(try owner.member(top), "the owner of the owner")
        assertUsage(try first.member(top), "an owner two levels up")
        unchanged()

        let outer = CompositeVM<ComponentVMBase>(
            name: "outer", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let inner = CompositeVM<ComponentVMBase>(
            name: "inner", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let contained = leaf("contained")
        inner.add(contained)
        outer.add(inner)
        assertUsage(try contained.member(inner), "a CompositeVM that contains the owner")
        assertUsage(try contained.member(outer), "one that contains it two levels up")
        XCTAssertTrue(contained._lifecycleMembers().isEmpty)
        XCTAssertNil(outer._memberOwner)
        let deep = TreeNode("deep", hub: hub)
        _ = node.addChild(deep)
        assertUsage(try deep.member(root), "a HierarchicalVM node that contains the owner")
        XCTAssertTrue(deep._lifecycleMembers().isEmpty)
        unchanged()
    }

    func testOwnMemberRefusesAHierarchicalNodeThatContainsItsOwnerAsACycle() {
        // R11.3 for both helpers: one owner-cycle walk (spec/02 §7.1).
        let root = TreeNode("root", hub: hub)
        let node = TreeNode("node", hub: hub)
        _ = root.addChild(node)
        let refusal = node.ownMemberRefusal(root)
        XCTAssertTrue(refusal?.contains("cycle") ?? false, "\(String(describing: refusal))")
    }

    func testMemberThrowsTheWriteErrorInsideAComputedsFrame() {
        // R5.7, R11.1, R16.7
        let registrar = keep(
            Registrar(name: "registrar", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let candidate = leaf("candidate")
        registrar.candidate = candidate
        Reactive.activate(registrar)
        XCTAssertEqual(registrar.caught.count, 1)
        guard case .write = registrar.caught.first as? ReactiveError else {
            return XCTFail("member() inside the baseline throws .write, got \(registrar.caught)")
        }
        XCTAssertTrue(registrar._lifecycleMembers().isEmpty)
        XCTAssertNil(candidate._memberOwner)
    }

    // ── Sequences (R13.1 step 4, R13.2 step 4, R13.3 step 3) ────────────

    func testConstructAndDestructRunTheMembersAroundTheOwnersHooks() throws {
        // R11.1, R13.1 step 4, R13.2 step 4
        let owner = leaf("O")
        try owner.member(leaf("M1"))
        try owner.member(leaf("M2"))
        try owner.construct()
        XCTAssertEqual(log.take(), ["O.construct", "M1.construct", "M2.construct"])
        XCTAssertEqual(
            statuses.filter { $0.hasSuffix("constructed") },
            ["M1:constructed", "M2:constructed", "O:constructed"])
        try owner.destruct()
        XCTAssertEqual(log.take(), ["M2.destruct", "M1.destruct", "O.destruct"])
        try owner.construct()
        _ = log.take()
        try owner.reconstruct()
        XCTAssertEqual(
            log.take(),
            [
                "M2.destruct", "M1.destruct", "O.destruct",
                "O.construct", "M1.construct", "M2.construct",
            ])
    }

    func testAContainerOwnersChildrenComeFirstAtConstructAndDisposeAndLastAtDestruct() throws {
        // R13.1 step 4, R13.2 step 4, R13.3 step 3
        let owner = Shelf("O", log: log, hub: hub)
        owner.add(leaf("C"))
        try owner.member(leaf("M1"))
        try owner.member(leaf("M2"))
        try owner.construct()
        XCTAssertEqual(log.take(), ["O.construct", "C.construct", "M1.construct", "M2.construct"])
        try owner.destruct()
        XCTAssertEqual(log.take(), ["M2.destruct", "M1.destruct", "C.destruct", "O.destruct"])
        owner.dispose()
        XCTAssertEqual(log.take(), ["C.dispose", "M1.dispose", "M2.dispose", "O.dispose"])
        XCTAssertEqual(
            statuses.filter { $0.hasSuffix("disposed") },
            ["C:disposed", "M1:disposed", "M2:disposed", "O:disposed"])
    }

    func testAFailingSecondMemberFailsTheConstructAndTheFirstStaysConstructed() throws {
        // R13.1 step 4, spec/02 §2.5, §6.1
        let owner = leaf("O")
        let first = try owner.member(leaf("M1"))
        let second = try owner.member(leaf("M2"))
        second.failConstruct = true
        XCTAssertThrowsError(try owner.construct()) { error in
            XCTAssertEqual(error as? Boom, Boom(name: "M2"))
        }
        XCTAssertEqual(owner.status, .destructed)
        XCTAssertEqual(first.status, .constructed)
        XCTAssertEqual(second.status, .destructed)
        XCTAssertEqual(statuses.filter { $0.hasPrefix("O:") }, ["O:constructing", "O:destructed"])
        second.failConstruct = false
        try owner.construct()
        XCTAssertEqual(owner.status, .constructed)
        XCTAssertEqual(second.status, .constructed)
    }

    func testAFailingMemberInDestructLeavesTheOwnerConstructed() throws {
        // R13.2 step 4, LIFE-014, §6 q12
        let owner = leaf("O")
        let first = try owner.member(leaf("M1"))
        let second = try owner.member(leaf("M2"))
        try owner.construct()
        _ = log.take()
        first.failDestruct = true
        XCTAssertThrowsError(try owner.destruct()) { error in
            XCTAssertEqual(error as? Boom, Boom(name: "M1"))
        }
        XCTAssertEqual(log.take(), ["M2.destruct", "M1.destruct"], "_onDestruct did not run")
        XCTAssertEqual(owner.status, .constructed)
        XCTAssertEqual(second.status, .destructed, "a destructed member stays Destructed")
        XCTAssertEqual(first.status, .constructed)
    }

    func testAMemberWalkThatADisposalStoppedRunsNoOnDestruct() throws {
        // R13.2 step 4, LIFE-015: a disposed owner runs no hook after its walk.
        let owner = leaf("O")
        let member = try owner.member(leaf("M"))
        try owner.construct()
        _ = log.take()
        member.whileDestructing = { [unowned owner] in owner.dispose() }
        try owner.destruct()
        XCTAssertEqual(log.take(), ["M.destruct", "M.dispose", "O.dispose"])
        XCTAssertEqual(owner.status, .disposed)
    }

    // ── Background members and owners (R13.1 step 4, R13.2 step 4) ──────

    func testABackgroundMemberKeepsTheOwnerConstructingUntilItSettles() throws {
        // R13.1 step 4, spec/02 §6.1
        let dispatcher = ManualDispatcher()
        let owner = leaf("O", dispatcher)
        let first = try owner.member(leaf("M1", dispatcher, background: true))
        let second = try owner.member(leaf("M2", dispatcher))
        try owner.construct()
        XCTAssertEqual(owner.status, .constructing)
        XCTAssertEqual(first.status, .constructing)
        XCTAssertEqual(second.status, .destructed, "the walk waits before the next member")
        pump(dispatcher)
        XCTAssertEqual(owner.status, .constructed)
        XCTAssertEqual(second.status, .constructed)
        XCTAssertEqual(log.take(), ["O.construct", "M1.construct", "M2.construct"])
        XCTAssertEqual(statuses.filter { $0.hasPrefix("O:") }, ["O:constructing", "O:constructed"])
    }

    func testABackgroundMemberKeepsTheOwnerDestructingAndOnDestructThenRunsUnderALease() throws {
        // R13.2 steps 4 and 5, spec/02 §6.1
        let dispatcher = ManualDispatcher()
        let owner = leaf("O", dispatcher)
        let helper = leaf("H", dispatcher)
        try owner.member(leaf("M", dispatcher, background: true))
        owner.whileConstructing = { [unowned owner] in
            try owner._transitionChildren([helper], construct: true)
        }
        owner.whileDestructing = { [unowned owner] in
            try owner._transitionChildren([helper], construct: false)
        }
        try owner.construct()
        pump(dispatcher)
        XCTAssertEqual(owner.status, .constructed)
        _ = log.take()

        try owner.destruct()
        XCTAssertEqual(owner.status, .destructing)
        XCTAssertEqual(log.take(), [], "the member destructs in the background")
        pump(dispatcher)
        XCTAssertEqual(owner.status, .destructed)
        XCTAssertEqual(helper.status, .destructed)
        XCTAssertEqual(log.take(), ["M.destruct", "O.destruct", "H.destruct"])

        try owner.construct()
        pump(dispatcher)
        _ = log.take()
        try owner.reconstruct()
        XCTAssertEqual(owner.status, .destructing)
        pump(dispatcher)
        XCTAssertEqual(owner.status, .constructed)
        XCTAssertEqual(
            log.take(),
            [
                "M.destruct", "O.destruct", "H.destruct",
                "O.construct", "H.construct", "M.construct",
            ])
    }

    func testABackgroundOwnerWalksItsMembersOnItsHookPath() throws {
        // R13.1 step 4, R13.2 step 4, ADR-0409
        let dispatcher = ManualDispatcher()
        let owner = leaf("O", dispatcher, background: true)
        try owner.member(leaf("M1", dispatcher))
        try owner.member(leaf("M2", dispatcher))
        try owner.construct()
        dispatcher.flushBackground()
        XCTAssertEqual(log.take(), ["O.construct", "M1.construct", "M2.construct"])
        XCTAssertEqual(owner.status, .constructing, "the commit waits for the foreground")
        pump(dispatcher)
        XCTAssertEqual(owner.status, .constructed)
        try owner.destruct()
        pump(dispatcher)
        XCTAssertEqual(owner.status, .destructed)
        XCTAssertEqual(log.take(), ["M2.destruct", "M1.destruct", "O.destruct"])
    }

    func testABackgroundOwnerRunsItsDeferredOnDestructOnTheBackground() throws {
        // R13.2 steps 4 and 5
        let dispatcher = ManualDispatcher()
        let owner = leaf("O", dispatcher, background: true)
        try owner.member(leaf("M", dispatcher, background: true))
        try owner.construct()
        pump(dispatcher)
        _ = log.take()
        try owner.destruct()
        dispatcher.flushBackground()
        dispatcher.flushForeground()
        XCTAssertEqual(log.take(), ["M.destruct"])
        XCTAssertEqual(dispatcher.backgroundQueuedCount, 1, "_onDestruct is scheduled")
        XCTAssertEqual(owner.status, .destructing)
        pump(dispatcher)
        XCTAssertEqual(log.take(), ["O.destruct"])
        XCTAssertEqual(owner.status, .destructed)
    }

    func testFailuresAfterAWaitRollTheOwnerBackAndAHookErrorIsReported() throws {
        // R13.1 step 4, R13.2 step 4, LIFE-014, ADR-0200 §2.1, ADR-0409
        let dispatcher = ManualDispatcher()
        let owner = leaf("O", dispatcher)
        var ownerErrors: [Boom] = []
        subscriptions.append(owner.backgroundErrors.sink { ownerErrors.append($0 as! Boom) })
        let failing = try owner.member(leaf("M", dispatcher, background: true))
        var memberErrors: [Boom] = []
        subscriptions.append(failing.backgroundErrors.sink { memberErrors.append($0 as! Boom) })
        failing.failConstruct = true
        try owner.construct()
        pump(dispatcher)
        XCTAssertEqual(owner.status, .destructed, "a background member that fails rolls back")
        XCTAssertEqual(memberErrors, [Boom(name: "M")], "the member reports its own hook")
        XCTAssertEqual(ownerErrors, [], "the owner's walk reports none, as for a child")

        failing.failConstruct = false
        try owner.construct()
        pump(dispatcher)
        owner.failDestruct = true
        try owner.destruct()
        pump(dispatcher)
        XCTAssertEqual(owner.status, .constructed, "a deferred _onDestruct failure rolls back")
        XCTAssertEqual(failing.status, .destructed)
        XCTAssertEqual(ownerErrors, [Boom(name: "O")], "destruct() had returned: no caller")

        let backgroundOwner = leaf("B", dispatcher, background: true)
        var reported: [Boom] = []
        subscriptions.append(
            backgroundOwner.backgroundErrors.sink { reported.append($0 as! Boom) })
        try backgroundOwner.member(leaf("BM", dispatcher, background: true))
        try backgroundOwner.construct()
        pump(dispatcher)
        backgroundOwner.failDestruct = true
        try backgroundOwner.destruct()
        pump(dispatcher)
        XCTAssertEqual(backgroundOwner.status, .constructed)
        XCTAssertEqual(reported, [Boom(name: "B")])

        let reconstructing = leaf("R", dispatcher)
        var channel: [Boom] = []
        subscriptions.append(
            reconstructing.reconstructCommand.errors.sink { channel.append($0 as! Boom) })
        try reconstructing.member(leaf("RM", dispatcher, background: true))
        try reconstructing.construct()
        pump(dispatcher)
        reconstructing.failDestruct = true
        reconstructing.reconstructCommand.execute()
        pump(dispatcher)
        XCTAssertEqual(reconstructing.status, .constructed)
        XCTAssertEqual(channel, [Boom(name: "R")], "ADR-0263 §2.2")
    }

    func testABackgroundOwnerReportsAMembersSynchronousFailure() throws {
        // R13.1 step 4, ADR-0409
        let dispatcher = ManualDispatcher()
        let owner = leaf("O", dispatcher, background: true)
        var reported: [Boom] = []
        subscriptions.append(owner.backgroundErrors.sink { reported.append($0 as! Boom) })
        let member = try owner.member(leaf("M", dispatcher))
        member.failConstruct = true
        try owner.construct()
        pump(dispatcher)
        XCTAssertEqual(owner.status, .destructed)
        XCTAssertEqual(reported, [Boom(name: "M")])
        member.failConstruct = false
        try owner.construct()
        pump(dispatcher)
        member.failDestruct = true
        try owner.destruct()
        pump(dispatcher)
        XCTAssertEqual(owner.status, .constructed)
        XCTAssertEqual(reported, [Boom(name: "M"), Boom(name: "M")])
    }

    // ── Late registration (R11.4) and removal (R11.5) ───────────────────

    func testLateRegistrationFollowsTheOwnersStatus() throws {
        // R11.4
        let owner = leaf("O")
        let early = try owner.member(leaf("early"))
        XCTAssertEqual(early.status, .destructed, "a Destructed owner constructs it later")
        var inHook: Leaf?
        owner.whileConstructing = { [unowned owner, unowned self] in
            inHook = try owner.member(self.leaf("inHook"))
            XCTAssertEqual(inHook?.status, .destructed, "it joins the walk")
        }
        try owner.construct()
        owner.whileConstructing = nil
        XCTAssertEqual(log.take(), ["O.construct", "early.construct", "inHook.construct"])
        XCTAssertEqual(inHook?.status, .constructed)

        let immediate = try owner.member(leaf("immediate"))
        XCTAssertEqual(immediate.status, .constructed, "a Constructed owner constructs at once")
        let failing = leaf("failing")
        failing.failConstruct = true
        XCTAssertThrowsError(try owner.member(failing)) { error in
            XCTAssertEqual(error as? Boom, Boom(name: "failing"))
        }
        XCTAssertTrue(owner._lifecycleMembers().contains { $0 === failing }, "it stays registered")

        try owner.destruct()
        let waiting = try owner.member(leaf("waiting"))
        XCTAssertEqual(waiting.status, .destructed)
        _ = log.take()
        failing.failConstruct = false
        try owner.construct()
        XCTAssertEqual(
            log.take(),
            [
                "O.construct", "early.construct", "inHook.construct", "immediate.construct",
                "failing.construct", "waiting.construct",
            ])

        owner.dispose()
        XCTAssertEqual(failing.status, .disposed)
        let afterDispose = leaf("afterDispose")
        XCTAssertTrue(try owner.member(afterDispose) === afterDispose)
        XCTAssertEqual(afterDispose.status, .disposed, "a Disposed owner disposes it at once")
    }

    func testAMemberRegisteredDuringTheWalkIsVisited() throws {
        // R11.4: the walk repeats until no unvisited member remains.
        let owner = leaf("O")
        let first = try owner.member(leaf("M1"))
        try owner.member(leaf("M2"))
        var nested: Leaf?
        first.whileConstructing = { [unowned owner, unowned self] in
            nested = try owner.member(self.leaf("N"))
            XCTAssertEqual(nested?.status, .destructed)
        }
        try owner.construct()
        XCTAssertEqual(log.take(), ["O.construct", "M1.construct", "M2.construct", "N.construct"])
        XCTAssertEqual(nested?.status, .constructed)
        first.whileConstructing = nil
    }

    func testARegistrationAfterTheWalkConstructsAtOnce() throws {
        // R11.4: Constructing, after the walk.
        let dispatcher = ManualDispatcher()
        let owner = leaf("O", dispatcher, background: true)
        try owner.member(leaf("M", dispatcher))
        try owner.construct()
        dispatcher.flushBackground()
        XCTAssertEqual(owner.status, .constructing)
        let late = try owner.member(leaf("late", dispatcher))
        XCTAssertEqual(late.status, .constructed)
        pump(dispatcher)
        XCTAssertEqual(owner.status, .constructed)
        XCTAssertEqual(log.take(), ["O.construct", "M.construct", "late.construct"])
    }

    func testAMemberAlreadyConstructingIsJoinedNotStartedAgain() throws {
        // R11.4, spec/02 §6.1
        let dispatcher = ManualDispatcher()
        let owner = leaf("O", dispatcher)
        try owner.construct()
        let member = leaf("M", dispatcher, background: true)
        try member.construct()
        XCTAssertEqual(member.status, .constructing)
        XCTAssertTrue(try owner.member(member) === member)
        pump(dispatcher)
        XCTAssertEqual(member.status, .constructed)
        XCTAssertEqual(log.take(), ["O.construct", "M.construct"], "M constructed once")
    }

    func testAnOwnerWhoseDisposalStartedDisposesANewMemberAtOnce() throws {
        // R11.4, spec/02 §7.1 rule 4
        let owner = leaf("O")
        let first = try owner.member(leaf("M1"))
        var late: Leaf?
        first.whileDisposing = { [unowned owner, unowned self] in
            late = try? owner.member(self.leaf("late"))
        }
        owner.dispose()
        XCTAssertEqual(late?.status, .disposed)
        XCTAssertEqual(log.take(), ["M1.dispose", "late.dispose", "O.dispose"])
    }

    func testAContainerWhoseDeferredDisposalStartedDisposesANewMemberAtOnce() throws {
        // R11.4, R13.3 step 1: the disposal starts at the dispose() call,
        // also when the add's membership transaction defers the rest.
        let owner = CompositeVM<ComponentVMBase>(
            name: "C", hub: hub, dispatcher: ImmediateDispatcher.shared)
        var statusAtOnce: ConstructionStatus?
        subscriptions.append(
            owner.collectionChanged.sink { [unowned owner, unowned self] _ in
                owner.dispose()
                statusAtOnce = (try? owner.member(self.leaf("late")))?.status
            })
        owner.add(leaf("child"))
        XCTAssertEqual(statusAtOnce, .disposed)
        XCTAssertEqual(owner.status, .disposed)
    }

    func testAViewModelWhoseDisposalStartedRegistersNothing() throws {
        // R11.5 (fix round 2)
        let owner = leaf("O")
        let done = leaf("done")
        done.dispose()
        XCTAssertTrue(try owner.member(done) === done)
        XCTAssertTrue(owner._lifecycleMembers().isEmpty)
        XCTAssertNil(done._memberOwner)
    }

    func testAMemberDisposedElsewhereLeavesTheListAndTheLifecycleSkipsIt() throws {
        // R11.5
        let owner = leaf("O")
        let first = try owner.member(leaf("M1"))
        let second = try owner.member(leaf("M2"))
        first.dispose()
        XCTAssertEqual(names(owner._lifecycleMembers()), ["M2"])
        XCTAssertNil(first._memberOwner)
        _ = log.take()
        try owner.construct()
        XCTAssertEqual(log.take(), ["O.construct", "M2.construct"])

        // An `ownMember` registration leaves the list the same way.
        let held = leaf("held")
        owner.ownMember(held)
        held.dispose()
        XCTAssertNil(held._memberOwner)
        owner.dispose()
        XCTAssertEqual(second.status, .disposed)
    }

    func testAnOwnMemberRegistrationJoinsTheLifecycleInItsPlace() throws {
        // R11.1: a view-model registered with both is a member.
        let owner = leaf("O")
        let a = owner.ownMember(leaf("a"))
        let b = owner.ownMember(leaf("b"))
        let c = owner.ownMember(leaf("c"))
        try owner.member(c)
        try owner.member(a)
        XCTAssertEqual(names(owner._lifecycleMembers()), ["a", "c"])
        let d = try owner.member(leaf("d"))
        XCTAssertTrue(owner.ownMember(d) === d)
        XCTAssertEqual(names(owner._lifecycleMembers()), ["a", "c", "d"])
        try owner.construct()
        XCTAssertEqual(log.take(), ["O.construct", "a.construct", "c.construct", "d.construct"])
        XCTAssertEqual(b.status, .destructed, "ownMember alone is disposal only")
        owner.dispose()
        XCTAssertEqual(
            log.take(), ["a.dispose", "b.dispose", "c.dispose", "d.dispose", "O.dispose"])
    }

    // ── Activation (R4.1 step 2, R4.2 c, d) ─────────────────────────────

    func testActivationReachesTheMembersBeforeTheChildren() throws {
        // R4.1 step 2, R4.2 c, R4.2 d
        let owner = keep(ProbeShelf("O", log: log, hub: hub))
        owner.add(keep(Probe("C", log: log, hub: hub)))
        let member = try owner.member(keep(Probe("M", log: log, hub: hub)))
        try member.member(keep(Probe("MM", log: log, hub: hub)))
        XCTAssertEqual(log.take(), [])
        Reactive.activate(owner)
        XCTAssertEqual(log.take(), ["MM", "M", "C", "O"])
        try owner.member(keep(Probe("late", log: log, hub: hub)))
        XCTAssertEqual(log.take(), ["late"], "a member of an activated owner is activated")
        let idle = keep(Probe("idle", log: log, hub: hub))
        try idle.member(keep(Probe("quiet", log: log, hub: hub)))
        XCTAssertEqual(log.take(), [], "an owner that is not activated activates nothing")
    }

    // ── Containers refuse an owned view-model (R11.3, §5.3) ─────────────

    func testCompositeAndGroupRefuseAnOwnedViewModelBeforeAnyChange() throws {
        // R11.3, §5.3 (chapters 06 and 07)
        let owner = leaf("O")
        let member = try owner.member(leaf("M"))
        let held = leaf("held")
        owner.ownMember(held)
        let composite = CompositeVM<ComponentVMBase>(
            name: "C", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let group = GroupVM<ComponentVMBase>(
            name: "G", hub: hub, dispatcher: ImmediateDispatcher.shared)
        composite.add(leaf("X"))
        group.add(leaf("Y"))
        for owned in [member, held] as [ComponentVMBase] {
            assertInconsistentParent(composite.addResult(owned))
            assertInconsistentParent(composite.insertResult(owned, at: 0))
            assertInconsistentParent(composite.replaceResult(at: 0, with: owned))
            assertInconsistentParent(group.addResult(owned))
            assertInconsistentParent(group.insertResult(owned, at: 0))
            assertInconsistentParent(group.replaceResult(at: 0, with: owned))
            XCTAssertNil(owned._parent)
            XCTAssertTrue(owned._memberOwner === owner)
        }
        XCTAssertEqual(names(composite.snapshot()), ["X"])
        XCTAssertEqual(names(group.snapshot()), ["Y"])
        XCTAssertEqual(names(owner._lifecycleMembers()), ["M"])
    }

    func testAPopulationThatReturnsAnOwnedViewModelFailsTheConstruct() throws {
        // R11.3, §5.3 (chapters 06 and 07)
        let owner = leaf("O")
        let member = try owner.member(leaf("M"))
        let fresh = leaf("fresh")
        let composite = CompositeVM<ComponentVMBase>(
            name: "C", hub: hub, dispatcher: ImmediateDispatcher.shared,
            childrenFactory: { [fresh, member] })
        let group = GroupVM<ComponentVMBase>(
            name: "G", hub: hub, dispatcher: ImmediateDispatcher.shared,
            childrenFactory: { [member] })
        for container in [composite, group] as [ComponentVMBase] {
            XCTAssertThrowsError(try container.construct()) { error in
                guard case .inconsistentParent? = error as? ContainerOwnershipError else {
                    return XCTFail("expected .inconsistentParent, got \(error)")
                }
            }
            XCTAssertEqual(container.status, .destructed)
        }
        XCTAssertEqual(composite.count, 0)
        XCTAssertEqual(group.count, 0)
        XCTAssertNil(fresh._parent)
        XCTAssertNil(member._parent)
        XCTAssertEqual(member.status, .destructed, "the member is not disposed")
        XCTAssertTrue(member._memberOwner === owner)
    }

    func testAnAggregateSlotFactoryReturningAMemberFailsThePopulationWithoutDisposingIt() throws {
        // R11.3, §5.3 (chapter 08), #1961
        let owner = leaf("O")
        let member = try owner.member(leaf("M"))
        let aggregate = AggregateVM1<ComponentVMBase>(
            name: "A", hub: hub, dispatcher: ImmediateDispatcher.shared, factory1: { member })
        XCTAssertThrowsError(try aggregate.construct()) { error in
            guard case .inconsistentParent? = error as? ContainerOwnershipError else {
                return XCTFail("expected .inconsistentParent, got \(error)")
            }
        }
        XCTAssertNil(aggregate.component1)
        XCTAssertEqual(member.status, .destructed)
        XCTAssertTrue(member._memberOwner === owner)
    }

    func testAHierarchicalNodeRefusesAnOwnedChild() throws {
        // R11.3, §5.3 (chapter 18)
        let owner = leaf("O")
        let member = try owner.member(TreeNode("m", model: 1, hub: hub))
        let root = TreeNode("root", hub: hub)
        guard case .failure(.invalidReparent) = root.addChild(member) else {
            return XCTFail("addChild refuses an owned child")
        }
        XCTAssertFalse(root.isChildrenMaterialized, "refused before anything materialized")
        XCTAssertThrowsError(try root.reparentChild(member)) { error in
            XCTAssertEqual(error as? HierarchyError, .invalidReparent)
        }
        let batch = root.attachMany([member], keyOf: { $0.model }, parentKeyOf: { _ in nil })
        XCTAssertEqual(batch.rejections.map(\.reason), [.attachmentFailed])
        XCTAssertTrue(batch.added.isEmpty)
        let lazy = TreeNode("lazy", hub: hub, children: { _ in [member] })
        guard case .failure(.invalidFactoryOutput) = lazy.tryChildren() else {
            return XCTFail("tryChildren refuses an owned child")
        }
        XCTAssertFalse(lazy.isChildrenMaterialized)
        XCTAssertTrue(root.children.isEmpty)
        XCTAssertNil(member.parent)
        XCTAssertTrue(member._memberOwner === owner)
    }
}
