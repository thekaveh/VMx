//
// The construct and destruct sequences with reactions (phase 6, #2150): the
// reaction scope opens before Constructed is published (R13.1 step 5), the
// reactions pause before Destructing is published and stop before the
// members destruct (R13.2), registrations during a transition, the order of
// members and reactions, and library calls inside an effect, which add no
// dependency (R5.7). Ports the cases of the prototype's `fix-r1.test.ts`
// ("R11.4, R12.9, R13.2 and R13.3 lifecycle windows"),
// `attack-r1-lifecycle.test.ts` and `attack-r2-lifecycle.test.ts`; each test
// names the rules it checks and the case it ports.
//
import Combine
import XCTest

@testable import VMx

private struct Boom: Error {}

/// A view-model with the state `n` and a log; `setup` runs at the end of
/// the initializer.
private class Host: ComponentVM {
    @Observed var n = 0
    var log: [String] = []

    init(
        _ name: String = "host", hub: MessageHubProtocol,
        dispatcher: Dispatcher = ImmediateDispatcher.shared, background: Bool = false,
        setup: (Host) -> Void = { _ in }
    ) {
        super.init(name: name, hub: hub, dispatcher: dispatcher, background: background)
        setup(self)
    }

    /// The status, read untracked: a run that logs it does not follow it.
    var untrackedStatus: String { Reactive.untracked { status.name } }
}

/// A view-model that logs its hooks into a shared log, and runs `onDestruct`
/// inside its `_onDestruct`.
private class Leaf: ComponentVM {
    let log: ReactiveLog<String>
    var onDestruct: () throws -> Void = {}

    init(_ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    override func _onConstruct() throws { log.append("construct:\(name)") }

    override func _onDestruct() throws {
        log.append("destruct:\(name)")
        try onDestruct()
    }
}

/// A member whose `open` flag follows its own construct and destruct.
private class Connection: ComponentVM {
    let log: ReactiveLog<String>
    var open = false

    init(_ name: String = "connection", log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    override func _onConstruct() throws {
        open = true
        log.append("\(name):open")
    }

    override func _onDestruct() throws {
        open = false
        log.append("\(name):close")
    }
}

final class ReactiveSequenceTests: ReactiveNativeTestCase {
    private let hub = MessageHub()
    private let log = ReactiveLog<String>()

    private func component(_ name: String) -> ComponentVM {
        ComponentVM(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    /// Logs the status messages of `sender` as `sender:Status`.
    private func logStatuses(of sender: String) {
        log.keep(
            hub.messages.compactMap { $0 as? ConstructionStatusChangedMessage }
                .filter { $0.senderName == sender }
                .sink { [log] in log.append("\($0.senderName):\($0.status.name)") })
    }

    // ── Lifecycle windows (fix-r1) ──────────────────────────────────────

    func testR13_1_aReactionRegisteredInOnConstructStartsBeforeConstructedIsPublished() throws {
        // R12.2, R13.1 step 5; ports fix-r1.test.ts "lifecycle windows" case 1
        final class Starter: Host {
            override func _onConstruct() throws {
                effect { [unowned self] in log.append(untrackedStatus) }
            }
        }
        let host = Starter(hub: hub)
        try host.construct()
        XCTAssertEqual(host.log, ["Constructing"])
        XCTAssertEqual(host.status, .constructed)
    }

    func testR13_2_aReactionRegisteredDuringADestructThatFailsStartsWhenTheRollbackIsPublished()
        throws
    {
        // R12.2, R13.2; ports fix-r1.test.ts "lifecycle windows" case 2
        final class Failing: Host {
            var registered = false

            override func _onDestruct() throws {
                if !registered {
                    registered = true
                    effect { [unowned self] in log.append(untrackedStatus) }
                }
                throw Boom()
            }
        }
        let host = Failing(hub: hub)
        try host.construct()
        XCTAssertThrowsError(try host.destruct())
        XCTAssertEqual(host.status, .constructed)
        XCTAssertEqual(host.log, ["Constructed"])
    }

    func testR13_2_anOwnerHookFailingAfterItsMembersRollsBackAndThePausedEffectRunsOnce()
        throws
    {
        // R13.2; ports fix-r1.test.ts "lifecycle windows" case 4
        final class Owner: Host {
            var part: ComponentVM!

            override func _onDestruct() throws { throw Boom() }
        }
        let owner = Owner(hub: hub)
        owner.part = try owner.member(component("part"))
        owner.effect { [unowned owner] in owner.log.append(String(owner.part.isConstructed)) }
        try owner.construct()
        XCTAssertEqual(owner.log, ["true"])
        XCTAssertThrowsError(try owner.destruct())
        XCTAssertEqual(owner.status, .constructed)
        // Spec 02 §6.1: a member that reached Destructed is not undone.
        XCTAssertEqual(owner.part.status, .destructed)
        XCTAssertEqual(
            owner.log, ["true", "false"], "paused, then resumed once after the rollback")
    }

    func testR5_7_aReconstructIssuedByAnotherViewModelsEffectAddsNoDependency() throws {
        // R5.7, R13.1, R13.2; ports fix-r1.test.ts "lifecycle windows" case 5
        var setups = 0
        let target = Host("target", hub: hub) { target in
            target.whileConstructed { () -> (() -> Void)? in
                setups += 1
                return nil
            }
        }
        var runs = 0
        let driver = Host("driver", hub: hub) { driver in
            driver.effect { [unowned driver] in
                runs += 1
                if driver.n > 0 { try? target.reconstruct() }
            }
        }
        try target.construct()
        try driver.construct()
        driver.n = 1
        XCTAssertEqual(setups, 2)
        XCTAssertEqual(runs, 2)
        try target.destruct()
        try target.construct()
        XCTAssertEqual(runs, 2, "the target's transitions do not run the driver's effect again")
    }

    func testR13_3_theOwnerStillAnnouncesWhileItsMembersAreDisposedAndNothingAfterDisposed() throws
    {
        // R9.5, R13.3 steps 3 to 6; ports fix-r1.test.ts "lifecycle windows"
        // case 6
        final class Member: ComponentVM {
            var onDispose: () -> Void = {}
            override func _onDispose() { onDispose() }
        }
        final class Owner: Host {
            @Computed(\Owner.labelValue) var label: String
            private var labelValue: String { "n=\(n)" }
            override func _onDispose() { n = 6 }
        }
        let owner = Owner(hub: hub)
        let member = try owner.member(
            Member(name: "member", hub: hub, dispatcher: ImmediateDispatcher.shared))
        member.onDispose = { [unowned owner] in owner.n = 5 }
        try owner.construct()
        let names = reactiveHubLog(hub)
        owner.dispose()
        XCTAssertEqual(names.items, ["host.n", "host.label"])
        XCTAssertEqual(owner.n, 5)
        XCTAssertEqual(owner.label, "n=5")
    }

    // ── Registration during a transition (attack-r1-lifecycle) ──────────

    func testR11_4_aMemberThatAnEffectsFirstRunRegistersIsConstructedWithTheOwner() throws {
        // R11.4, R13.1 step 5; ports attack-r1-lifecycle.test.ts L1a
        var child: ComponentVM?
        let host = Host(hub: hub) { [hub] host in
            host.effect { [unowned host] in
                if child == nil {
                    child = try? host.member(
                        ComponentVM(name: "late", hub: hub, dispatcher: ImmediateDispatcher.shared))
                }
            }
        }
        try host.construct()
        XCTAssertEqual(host.status, .constructed)
        XCTAssertEqual(child?.status, .constructed)
    }

    func testR11_4_aMemberThatASetupRegistersIsConstructedWithTheOwner() throws {
        // R11.4, R12.6; ports attack-r1-lifecycle.test.ts L1b
        var child: ComponentVM?
        let host = Host(hub: hub) { [hub] host in
            host.whileConstructed { [unowned host] () -> (() -> Void)? in
                if child == nil {
                    child = try? host.member(
                        ComponentVM(name: "late", hub: hub, dispatcher: ImmediateDispatcher.shared))
                }
                return nil
            }
        }
        try host.construct()
        XCTAssertEqual(child?.status, .constructed)
    }

    func testR11_4_aMemberRegisteredInOnConstructJoinsTheWalk() throws {
        // R11.4, R13.1 step 4; ports attack-r1-lifecycle.test.ts L1c and L1d
        final class Registering: Host {
            var child: ComponentVM?
            override func _onConstruct() throws {
                if child == nil {
                    child = try member(
                        ComponentVM(name: "late", hub: hub, dispatcher: ImmediateDispatcher.shared))
                }
            }
        }
        let host = Registering(hub: hub)
        try host.construct()
        XCTAssertEqual(host.status, .constructed)
        XCTAssertEqual(host.child?.status, .constructed)
    }

    func testR12_2_anEffectRegisteredInOnDestructDoesNotRunWhileDestructing() throws {
        // R12.2, R13.2 step 2; ports attack-r1-lifecycle.test.ts L2
        final class Late: Host {
            var registered = false
            override func _onDestruct() throws {
                guard !registered else { return }
                registered = true
                effect { [unowned self] in log.append(untrackedStatus) }
            }
        }
        let host = Late(hub: hub)
        try host.construct()
        try host.destruct()
        XCTAssertEqual(host.log, [], "an effect ran during the destruct")
    }

    // ── Library calls inside an effect (attack-r1-lifecycle) ────────────

    func testR5_7_anEffectThatDisposesAViewModelItReadRunsOncePerCause() throws {
        // R5.7, R13.3; ports attack-r1-lifecycle.test.ts T1a
        let item = Host("item", hub: hub)
        var runs = 0
        let host = Host(hub: hub) { host in
            host.effect {
                runs += 1
                if item.n > 0 { item.dispose() }
            }
        }
        try host.construct()
        item.n = 1
        XCTAssertEqual(runs, 2, "the first run, then the run that the write caused")
    }

    func testR5_7_anEffectThatConstructsAChildWithAMemberIgnoresTheChildsLaterDestruct() throws {
        // R5.7; ports attack-r1-lifecycle.test.ts T1b (no stream-fed route)
        let child = component("child")
        try child.member(component("leaf"))
        var runs = 0
        let owner = Host("owner", hub: hub) { owner in
            owner.effect { [unowned owner] in
                runs += 1
                if owner.n == 0 { try? child.construct() }
            }
        }
        try owner.construct()
        XCTAssertEqual(runs, 1)
        try child.destruct()
        XCTAssertEqual(runs, 1)
        XCTAssertEqual(child.status, .destructed)
    }

    func testR5_7_anEffectThatRegistersAMemberIsNotRunAgainByTheOwnersConstructed() throws {
        // R5.7, R11.4; ports attack-r1-lifecycle.test.ts T1c
        var child: ComponentVM?
        let host = Host(hub: hub) { [hub] host in
            host.effect { [unowned host] in
                host.log.append("\(host.n)@\(host.untrackedStatus)")
                if host.n == 0 && child == nil {
                    child = try? host.member(
                        ComponentVM(name: "a", hub: hub, dispatcher: ImmediateDispatcher.shared))
                }
            }
        }
        try host.construct()
        XCTAssertEqual(host.log, ["0@Constructing"])
    }

    func testR5_7_anEffectThatAddsAChildToAContainerDoesNotFollowThatChildsStatus() throws {
        // R5.7, R9.2, R15.1; ports attack-r1-lifecycle.test.ts T1d. The
        // container's `count` is a native node (R15.1), so the add inside the
        // run changes a node that the run read before, and the effect runs
        // once more (R9.2).
        let list = CompositeVM<ComponentVM>(
            name: "list", hub: hub, dispatcher: ImmediateDispatcher.shared)
        var runs = 0
        let host = Host(hub: hub) { [hub] host in
            host.effect { [unowned host] in
                runs += 1
                if host.n > 0 && list.count == 0 {
                    list.add(
                        Host("row", hub: hub) { row in row.effect { [unowned row] in _ = row.n } })
                }
            }
        }
        try host.construct()
        host.n = 1
        XCTAssertEqual(runs, 3)
        try list.construct()
        XCTAssertEqual(runs, 3, "the container's construct of the row ran the effect again")
    }

    func testR13_2_anEffectThatReadsIsConstructedNeverRunsWhileDestructing() throws {
        // R13.2 step 2, R15.1; ports attack-r1-lifecycle.test.ts T2
        let host = Host(hub: hub) { host in
            host.effect { [unowned host] in
                host.log.append("\(host.isConstructed)@\(host.untrackedStatus)")
            }
        }
        try host.construct()
        try host.destruct()
        XCTAssertFalse(host.log.contains { $0.hasSuffix("@Destructing") }, "runs: \(host.log)")
        XCTAssertEqual(host.log, ["false@Constructing", "true@Constructed"])
    }

    // ── Member order (attack-r1-lifecycle) ──────────────────────────────

    func testR13_2_membersDestructInReverseOrderBeforeTheOwnersOnDestruct() throws {
        // R13.1 step 4, R13.2 step 4; ports attack-r1-lifecycle.test.ts L3
        final class Owner: ComponentVM {
            let log: ReactiveLog<String>
            var open = false
            init(log: ReactiveLog<String>, hub: MessageHubProtocol) {
                self.log = log
                super.init(name: "owner", hub: hub, dispatcher: ImmediateDispatcher.shared)
            }
            override func _onConstruct() throws {
                open = true
                log.append("construct:owner")
            }
            override func _onDestruct() throws {
                open = false
                log.append("destruct:owner")
            }
        }
        let owner = Owner(log: log, hub: hub)
        try owner.member(Leaf("first", log: log, hub: hub))
        let second = try owner.member(Leaf("second", log: log, hub: hub))
        second.onDestruct = { [unowned owner] in
            // A member that uses an owner resource during its own destruct.
            if !owner.open { throw Boom() }
        }
        try owner.construct()
        XCTAssertEqual(log.take(), ["construct:owner", "construct:first", "construct:second"])
        try owner.destruct()
        XCTAssertEqual(log.take(), ["destruct:second", "destruct:first", "destruct:owner"])
        XCTAssertEqual(owner.status, .destructed)
    }

    func testR13_1_aMemberConstructedBeforeItsOwnerIsNotConstructedAgain() throws {
        // R13.1 step 4, R13.2 step 4; ports attack-r1-lifecycle.test.ts L4
        let early = Leaf("early", log: log, hub: hub)
        let owner = component("owner")
        try owner.member(early)
        try early.construct()
        try owner.construct()
        try owner.destruct()
        try owner.construct()
        XCTAssertEqual(log.items, ["construct:early", "destruct:early", "construct:early"])
    }

    func testR13_2_aMemberDestructedOnItsOwnIsSkippedAndRebuiltByTheOwner() throws {
        // R13.1 step 4, R13.2 step 4; ports attack-r1-lifecycle.test.ts L5
        let member = Leaf("member", log: log, hub: hub)
        let owner = component("owner")
        try owner.member(member)
        try owner.construct()
        try member.destruct()
        try owner.destruct()
        try owner.construct()
        XCTAssertEqual(log.items, ["construct:member", "destruct:member", "construct:member"])
        XCTAssertEqual(member.status, .constructed)
    }

    func testR13_3_aDisposeFromConstructedRunsNoOnDestructAndTearsTheReactionsDown() throws {
        // R13.3 step 2; ports attack-r1-lifecycle.test.ts L6
        final class Owner: Host {
            override func _onDestruct() throws { log.append("destruct:owner") }
        }
        let owner = Owner(hub: hub)
        try owner.member(Leaf("member", log: log, hub: hub))
        owner.whileConstructed { [unowned owner] in { owner.log.append("teardown") } }
        try owner.construct()
        owner.dispose()
        XCTAssertEqual(owner.log, ["teardown"])
        XCTAssertEqual(log.items, ["construct:member"], "no member destructed")
    }

    func testR13_1_nestedConstructOrderRunsEachMembersHookAndEffectBeforeTheOwnersEffect() throws {
        // R13.1 steps 3 to 5; ports attack-r1-lifecycle.test.ts L7
        final class Part: Leaf {
            override init(_ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol) {
                super.init(name, log: log, hub: hub)
                effect { [unowned self] in self.log.append("effect:\(name)") }
            }
        }
        let owner = Part("owner", log: log, hub: hub)
        try owner.member(Part("a", log: log, hub: hub))
        try owner.member(Part("b", log: log, hub: hub))
        try owner.construct()
        XCTAssertEqual(
            log.items,
            [
                "construct:owner", "construct:a", "effect:a", "construct:b", "effect:b",
                "effect:owner",
            ])
    }

    // ── Owner reactions against its members (attack-r2-lifecycle) ───────

    func testR13_2_anOwnerEffectsCleanupRunsWhileTheMemberItUsedIsStillConstructed() throws {
        // R12.7, R13.2 step 3; ports attack-r2-lifecycle.test.ts LC1
        let owner = component("owner")
        let connection = try owner.member(Connection(log: log, hub: hub))
        owner.effect { [log] () -> (() -> Void)? in
            log.append("effect:subscribe(open=\(connection.open))")
            return { log.append("effect:unsubscribe(open=\(connection.open))") }
        }
        try owner.construct()
        try owner.destruct()
        XCTAssertEqual(
            log.items,
            [
                "connection:open", "effect:subscribe(open=true)",
                "effect:unsubscribe(open=true)", "connection:close",
            ])
    }

    func testR13_2_aSetupsTeardownRunsWhileTheMemberItUsedIsStillConstructed() throws {
        // R12.6, R13.2 step 3; ports attack-r2-lifecycle.test.ts LC2
        let owner = component("owner")
        let connection = try owner.member(Connection(log: log, hub: hub))
        owner.whileConstructed { [log] in
            log.append("setup(open=\(connection.open))")
            return { log.append("teardown(open=\(connection.open))") }
        }
        try owner.construct()
        try owner.destruct()
        XCTAssertEqual(
            log.items,
            ["connection:open", "setup(open=true)", "teardown(open=true)", "connection:close"])
    }

    func testR13_3_anOwnerEffectsCleanupRunsBeforeItsMemberIsDisposed() throws {
        // R13.3 steps 2 and 3; ports attack-r2-lifecycle.test.ts LC3
        final class Member: ComponentVM {
            var onDispose: () -> Void = {}
            override func _onDispose() { onDispose() }
        }
        let owner = component("owner")
        let part = try owner.member(
            Member(name: "member", hub: hub, dispatcher: ImmediateDispatcher.shared))
        part.onDispose = { [log] in log.append("member:dispose") }
        owner.effect { [log] () -> (() -> Void)? in
            { log.append("effect:cleanup(member=\(Reactive.untracked { part.status.name }))") }
        }
        try owner.construct()
        owner.dispose()
        XCTAssertEqual(log.items, ["effect:cleanup(member=Constructed)", "member:dispose"])
    }

    func testR12_1_anEffectsFirstRunSeesConstructingThenItRunsAgainAtConstructed() throws {
        // R12.1, R15.1; ports attack-r2-lifecycle.test.ts LC6
        let poller = Host("poller", hub: hub) { poller in
            poller.effect { [unowned poller] in
                poller.log.append("\(poller.untrackedStatus):\(poller.isConstructed)")
            }
        }
        try poller.construct()
        XCTAssertEqual(poller.log, ["Constructing:false", "Constructed:true"])
    }

    func testR12_10_anEffectRegisteredInOnConstructBelongsToThatConstructSoOneCopyRuns() throws {
        // R12.10; ports attack-r2-lifecycle.test.ts LC7
        final class Scoped: Host {
            var runs = 0
            override func _onConstruct() throws {
                effect { [unowned self] in
                    _ = n
                    runs += 1
                }
            }
        }
        let host = Scoped(hub: hub)
        try host.construct()
        try host.reconstruct()
        try host.reconstruct()
        host.runs = 0
        host.n = 1
        XCTAssertEqual(host.runs, 1, "one live copy of the effect")
    }

    func testR11_4_aMemberRegisteredByAnotherMembersOnDestructIsConstructedAtTheNextConstruct()
        throws
    {
        // R11.4, R13.2 step 4; ports attack-r2-lifecycle.test.ts LC4
        final class First: Connection {
            weak var owner: ComponentVMBase?
            var late: Connection?
            override func _onDestruct() throws {
                try super._onDestruct()
                if late == nil, let owner {
                    late = try owner.member(Connection("late", log: log, hub: owner.hub))
                }
            }
        }
        let owner = component("owner")
        let first = try owner.member(First("first", log: log, hub: hub))
        first.owner = owner
        try owner.construct()
        try owner.destruct()
        XCTAssertEqual(first.late?.status, .destructed)
        try owner.construct()
        XCTAssertEqual(first.late?.status, .constructed)
        XCTAssertEqual(log.items, ["first:open", "first:close", "first:open", "late:open"])
    }

    func testR13_1_reconstructRestartsEachMemberAndEachEffectOnceInConstructOrder() throws {
        // R13.1, R13.2; ports attack-r2-lifecycle.test.ts LC5
        let owner = component("owner")
        try owner.member(Connection("a", log: log, hub: hub))
        try owner.member(Connection("b", log: log, hub: hub))
        owner.effect { [log] () -> (() -> Void)? in
            log.append("effect:start")
            return { log.append("effect:stop") }
        }
        try owner.construct()
        _ = log.take()
        try owner.reconstruct()
        XCTAssertEqual(owner.status, .constructed)
        XCTAssertEqual(
            log.items, ["effect:stop", "b:close", "a:close", "a:open", "b:open", "effect:start"])
    }

    // ── New cases (#2150 step 18) ───────────────────────────────────────

    func testR13_1_aBackgroundViewModelStartsItsReactionsBeforeConstructedIsPublished() throws {
        // R12.1, R13.1 step 5: the starts run on the foreground completion,
        // before the commit publishes Constructed
        let dispatcher = ManualDispatcher()
        logStatuses(of: "host")
        let host = Host(hub: hub, dispatcher: dispatcher, background: true) { [log] host in
            host.effect { [unowned host] () -> (() -> Void)? in
                log.append("effect:start@\(host.untrackedStatus)")
                return { log.append("effect:stop@\(host.untrackedStatus)") }
            }
        }
        try host.construct()
        dispatcher.flushBackground()
        XCTAssertEqual(log.take(), ["host:Constructing"], "nothing starts before the hook ran")
        dispatcher.flushForeground()
        XCTAssertEqual(log.take(), ["effect:start@Constructing", "host:Constructed"])
        // R13.2 step 3: a background destruct stops them on the calling
        // thread, before its hook runs.
        try host.destruct()
        XCTAssertEqual(log.take(), ["host:Destructing", "effect:stop@Destructing"])
        dispatcher.flushBackground()
        dispatcher.flushForeground()
        XCTAssertEqual(log.take(), ["host:Destructed"])
    }

    func testR13_1_aContainerStartsItsReactionsBeforeItsSealFlipsTheStatus() throws {
        // R12.1, R13.1 step 5, R15.2: a composite that constructs added
        // children seals its walk by flipping the status to Constructed under
        // its membership gate. The reactions start before that, so the first
        // run sees Constructing, and no user code runs between the flip and
        // its publication.
        logStatuses(of: "list")
        let list = CompositeVM<ComponentVMBase>(
            name: "list", hub: hub, dispatcher: ImmediateDispatcher.shared,
            autoConstructOnAdd: true)
        list.add(component("child"))
        list.effect { [unowned list, log] in
            log.append("effect:\(list.isConstructed)@\(Reactive.untracked { list.status.name })")
        }
        try list.construct()
        XCTAssertEqual(
            log.items,
            [
                "list:Constructing", "effect:false@Constructing", "list:Constructed",
                "effect:true@Constructed",
            ])
    }

    func testR13_1_aConstructThatRollsBackAfterItsReactionsStartedStopsThem() throws {
        // R12.7, R13.1 step 5: the reactions start before the container seal,
        // so a seal that fails afterwards rolls the construct back and stops
        // them, last in first out. Here an effect's first run adds a
        // background child, which the seal joins and which fails.
        let dispatcher = ManualDispatcher()
        logStatuses(of: "list")
        let list = CompositeVM<ComponentVMBase>(
            name: "list", hub: hub, dispatcher: dispatcher, autoConstructOnAdd: true)
        let late = ComponentVM(
            name: "late", hub: hub, dispatcher: dispatcher, onConstruct: { throw Boom() },
            background: true)
        var added = false
        list.effect { [unowned list, log] () -> (() -> Void)? in
            if !added {
                added = true
                list.add(late)
            }
            log.append("effect:start")
            return { log.append("effect:stop") }
        }
        list.whileConstructed { [log] in { log.append("setup:stop") } }
        try list.construct()
        XCTAssertEqual(log.take(), ["list:Constructing", "effect:start"], "the seal waits")
        for _ in 0..<5 {
            dispatcher.flushBackground()
            dispatcher.flushForeground()
        }
        XCTAssertEqual(log.take(), ["setup:stop", "effect:stop", "list:Destructed"])
        XCTAssertEqual(list.status, .destructed)
    }

    func testR13_1_aReactionRegisteredAfterTheMemberWalkStartsBeforeConstructed() throws {
        // R12.2, R12.10, R13.1 step 5: a view-model's first reaction,
        // registered while it is Constructing after its member walk, finds the
        // reaction scope open and starts at once, before Constructed is
        // published. Here the construct runs inside a drain, a member writes
        // the owner's state, and the producer flush after step 5 delivers that
        // write to a local observer that registers the reaction.
        final class Writer: ComponentVM {
            var onConstruct: () -> Void = {}
            override func _onConstruct() throws { onConstruct() }
        }
        let owner = Host("owner", hub: hub)
        let writer = try owner.member(
            Writer(name: "writer", hub: hub, dispatcher: ImmediateDispatcher.shared))
        writer.onConstruct = { [unowned owner] in owner.n = 1 }
        let trigger = Host("trigger", hub: hub)
        log.keep(
            hub.messages.compactMap { $0 as? PropertyChangedMessage }
                .filter { $0.sender === trigger }
                .sink { [unowned owner] _ in try? owner.construct() })
        log.keep(
            owner.propertyChanged.filter { $0 == "n" }.sink { [unowned owner] _ in
                owner.effect { [unowned owner] in owner.log.append(owner.untrackedStatus) }
            })
        trigger.n = 1
        XCTAssertEqual(owner.status, .constructed)
        XCTAssertEqual(owner.log, ["Constructing"])
    }

    func testR12_2_aFirstReactionRegisteredDuringTheConstructedPublicationStartsAtOnce() throws {
        // R12.2: the reaction scope is open from step 5 on, also while
        // Constructed is being published
        let vm = Host(hub: hub)
        log.keep(
            hub.messages.compactMap { $0 as? ConstructionStatusChangedMessage }
                .filter { $0.status == .constructed }
                .sink { [unowned vm, log] _ in
                    vm.effect { [unowned vm] in log.append("first@\(vm.untrackedStatus)") }
                })
        try vm.construct()
        vm.effect { [log] in log.append("second") }
        XCTAssertEqual(log.items, ["first@Constructed", "second"])
    }

    func testR15_2_aConstructInsideADrainDeliversWhatItsStartsQueuedBeforeTheSeal() throws {
        // R9.8, R13.1 steps 5 and 6, R15.2: inside a drain, the writes of the
        // starts only queue their announcements; they are delivered before
        // the seal flips the status, so no observer sees Constructed before
        // it is published
        final class Shelf: CompositeVM<ComponentVMBase> {
            @Observed var n = 0
        }
        let list = Shelf(
            name: "list", hub: hub, dispatcher: ImmediateDispatcher.shared,
            autoConstructOnAdd: true)
        list.effect { [unowned list] in list.n = 1 }
        let trigger = Host("trigger", hub: hub)
        log.keep(
            hub.messages.compactMap { $0 as? PropertyChangedMessage }
                .filter { $0.sender === trigger }
                .sink { [unowned list] _ in try? list.construct() })
        log.keep(
            list.propertyChanged.filter { $0 == "n" }.sink { [unowned list, log] _ in
                log.append("n@\(Reactive.untracked { list.status.name })")
            })
        trigger.n = 1
        XCTAssertEqual(list.status, .constructed)
        XCTAssertEqual(log.items, ["n@Constructing"])
    }

    func testR13_2_reconstructStopsRemovesAndRestartsTheReactionsInOrder() throws {
        // R12.7, R12.10, R13.1, R13.2: the destruct phase stops the
        // reactions last in first out before the members, Destructed removes
        // the construct-scoped one, and the construct phase starts the
        // reactions in index order after `_onConstruct` and the members
        final class Owner: ComponentVM {
            let log: ReactiveLog<String>
            var registrations = 0
            init(log: ReactiveLog<String>, hub: MessageHubProtocol) {
                self.log = log
                super.init(name: "owner", hub: hub, dispatcher: ImmediateDispatcher.shared)
                effect { [log] () -> (() -> Void)? in
                    log.append("instance:start")
                    return { log.append("instance:stop") }
                }
            }
            override func _onConstruct() throws {
                log.append("owner:construct")
                registrations += 1
                let copy = registrations
                effect { [log] () -> (() -> Void)? in
                    log.append("scoped\(copy):start")
                    return { log.append("scoped\(copy):stop") }
                }
            }
            override func _onDestruct() throws { log.append("owner:destruct") }
        }
        logStatuses(of: "owner")
        let owner = Owner(log: log, hub: hub)
        try owner.member(Leaf("member", log: log, hub: hub))
        try owner.construct()
        XCTAssertEqual(
            log.take(),
            [
                "owner:Constructing", "owner:construct", "construct:member", "instance:start",
                "scoped1:start", "owner:Constructed",
            ])
        try owner.reconstruct()
        XCTAssertEqual(
            log.take(),
            [
                "owner:Destructing", "scoped1:stop", "instance:stop", "destruct:member",
                "owner:destruct", "owner:Destructed", "owner:Constructing", "owner:construct",
                "construct:member", "instance:start", "scoped2:start", "owner:Constructed",
            ])
        XCTAssertEqual(
            owner._reactions.count, 2,
            "the first construct's reaction was removed")
    }
}
