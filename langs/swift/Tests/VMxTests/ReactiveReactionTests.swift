//
// The reactions of a view-model (phase 6, #2150): effect, reaction,
// whileConstructed and alive reactions, their timing and registration scopes
// (R12.1 to R12.5, R12.10), the handles, the restart after a destruct that
// rolls back (R13.2), a forwarding decorator's reactions (R3.8), and the
// frame check of registrations and handle calls (R16.7). Ports the cases of
// the prototype's `reactions.test.ts`, the R3.8 reaction part of
// `rules.test.ts`, and the R12.10 and R13.2 blocks of `fix-r2.test.ts`; each
// test names the rules it checks and the case it ports.
//
import Combine
import XCTest

@testable import VMx

private struct Boom: Error {}

/// A view-model with the state `n` and a log. `setup` runs at the end of the
/// initializer, so a reaction it registers is registered in `init`.
private class Host: ComponentVM {
    @Observed var n = 0
    var log: [String] = []

    init(_ name: String = "host", hub: MessageHubProtocol, setup: (Host) -> Void = { _ in }) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
        setup(self)
    }

    /// The status, read untracked: a run that logs it does not follow it.
    var untrackedStatus: String { Reactive.untracked { status.name } }
}

/// A host whose `_onDestruct` writes `n` and throws while `fail` is set.
private final class Stubborn: Host {
    var fail = true

    override func _onDestruct() throws {
        n = 42
        if fail { throw Boom() }
    }
}

/// A view-model whose `_onDestruct` always throws.
private final class Fragile: ComponentVM {
    override func _onDestruct() throws { throw Boom() }
}

/// A host whose effect removes itself through its own handle when `n` is 1,
/// and whose computed calls the handle inside its evaluation frame.
private final class Meddler: Host {
    @Computed(\Meddler.meddleValue) var meddle: Int
    var stop: ReactionHandle?
    var caught: [Error] = []

    init(hub: MessageHubProtocol) {
        super.init(hub: hub)
        stop = effect { [unowned self] () -> (() -> Void)? in
            let n = self.n
            if n == 1 { stop?.remove() }
            return { self.log.append("cleanup:\(n)") }
        }
    }

    private var meddleValue: Int {
        do {
            try stop?.removeChecked()
        } catch {
            caught.append(error)
        }
        return 0
    }

    func readMeddle() throws -> Int { try Reactive.read(\Meddler._meddle, on: self) }
}

/// A computed that checks a registration inside its evaluation frame.
private final class Registrar: Host {
    @Computed(\Registrar.registeringValue) var registering: Int
    var caught: [Error] = []

    private var registeringValue: Int {
        do {
            try ReactiveReactions.refuseInEvaluation("effect()")
        } catch {
            caught.append(error)
        }
        return n
    }

    func readRegistering() throws -> Int { try Reactive.read(\Registrar._registering, on: self) }
}

/// A forwarding decorator with a computed over the wrapped model and an
/// effect that logs it (R3.8).
private final class Doubling: ForwardingComponentVM<Int> {
    @Computed(\Doubling.doubledValue) var doubled: Int
    var log: [Int] = []

    override init(_ wrapped: ComponentVMOf<Int>) {
        super.init(wrapped)
        effect { [unowned self] in log.append(doubled) }
    }

    private var doubledValue: Int { model * 2 }
}

/// A value whose equality compares only its `id`.
private struct Tagged {
    let id: Int
    let label: String
}

final class ReactiveReactionTests: ReactiveNativeTestCase {
    private let hub = MessageHub()

    // ── The reaction scope and registration timing (R12.1, R12.2) ──────

    func testR12_2_registeredInInitStartsAtConstructNotBefore() throws {
        // R12.1, R12.2; ports reactions.test.ts case 1
        let vm = Host(hub: hub) { host in
            host.effect { [unowned host] in host.log.append("effect:\(host.n)") }
        }
        vm.n = 1
        XCTAssertEqual(vm.log, [])
        try vm.construct()
        XCTAssertEqual(vm.log, ["effect:1"])
    }

    func testR12_2_registeredWhileConstructedStartsAtOnceWhileDestructedAtTheNextConstruct() throws
    {
        // R12.2, R12.10; ports reactions.test.ts case 2
        let vm = Host(hub: hub)
        try vm.construct()
        vm.effect { [unowned vm] in vm.log.append("now:\(vm.n)") }
        XCTAssertEqual(vm.log, ["now:0"])
        try vm.destruct()
        vm.effect { [unowned vm] in vm.log.append("later:\(vm.n)") }
        XCTAssertEqual(vm.log, ["now:0"])
        try vm.construct()
        XCTAssertEqual(vm.log, ["now:0", "now:0", "later:0"])
        vm.dispose()
        let ignored = vm.effect { [unowned vm] in vm.log.append("never") }
        XCTAssertEqual(
            vm._reactions.count, 0,
            "nothing was installed")
        ignored.remove()
        ignored.remove()
        XCTAssertFalse(vm.log.contains("never"))
    }

    // ── effect (R12.3) ──────────────────────────────────────────────────

    func testR12_3_anEffectRerunsAfterItsCleanupMayWriteAndCleansUpAtItsStop() throws {
        // R9.2, R12.3, R13.2; ports reactions.test.ts case 3
        let vm = Host(hub: hub)
        let mirror = vm.signal(0)
        vm.effect { [unowned vm] () -> (() -> Void)? in
            let n = vm.n
            vm.log.append("run:\(n)")
            mirror.value = n * 10
            return { vm.log.append("cleanup:\(n)") }
        }
        try vm.construct()
        vm.n = 1
        XCTAssertEqual(mirror.peek(), 10)
        try vm.destruct()
        vm.n = 2
        XCTAssertEqual(vm.log, ["run:0", "cleanup:0", "run:1", "cleanup:1"])
        try vm.construct()
        XCTAssertEqual(Array(vm.log.dropFirst(4)), ["run:2"])
        XCTAssertEqual(mirror.peek(), 20)
    }

    func testR12_1_effectsRunOnlyWhileConstructedAndTheFirstRunSeesConstructing() throws {
        // R12.1, R12.3; ports reactions.test.ts case 4
        let vm = Host(hub: hub)
        vm.effect { [unowned vm] in vm.log.append("run:\(vm.n)@\(vm.untrackedStatus)") }
        vm.n = 1
        try vm.construct()
        vm.n = 2
        try vm.destruct()
        vm.n = 3
        XCTAssertEqual(vm.log, ["run:1@Constructing", "run:2@Constructed"])
    }

    // ── reaction (R12.4) ────────────────────────────────────────────────

    func testR12_4_aReactionDeliversValueAndPreviousAndARestartTakesANewReference() throws {
        // R12.4; ports reactions.test.ts case 5
        let vm = Host(hub: hub)
        vm.reaction(
            { [unowned vm] in vm.n % 10 },
            { [unowned vm] value, previous in vm.log.append("\(previous)->\(value)") })
        try vm.construct()
        vm.n = 1
        vm.n = 11
        vm.n = 2
        try vm.destruct()
        vm.n = 3
        try vm.construct()
        vm.n = 4
        XCTAssertEqual(vm.log, ["0->1", "1->2", "3->4"])
    }

    func testR12_4_anImmediateReactionDeliversAtEachStartWithTheLastDeliveredValueAsPrevious()
        throws
    {
        // R12.4; ports reactions.test.ts case 6
        let vm = Host(hub: hub)
        vm.reaction(
            { [unowned vm] in vm.n },
            { [unowned vm] value, previous in vm.log.append("\(previous)->\(value)") },
            equals: { $0 == $1 }, immediate: true)
        try vm.construct()
        vm.n = 5
        try vm.destruct()
        vm.n = 7
        try vm.construct()
        XCTAssertEqual(vm.log, ["0->0", "0->5", "5->7"])
    }

    func testR12_4_aReactionComparesWithItsEquality() throws {
        // R6.10, R12.4; the equality clause of the reaction draft (§5.2)
        let vm = Host(hub: hub)
        // The signal changes with its label; the reaction follows the id.
        let tagged = vm.signal(Tagged(id: 1, label: "a")) { $0.label == $1.label }
        vm.reaction(
            { tagged.value }, { [unowned vm] value, _ in vm.log.append(value.label) },
            equals: { $0.id == $1.id })
        try vm.construct()
        tagged.value = Tagged(id: 1, label: "b")
        XCTAssertEqual(vm.log, [], "the same id is no change")
        tagged.value = Tagged(id: 2, label: "c")
        XCTAssertEqual(vm.log, ["c"])
    }

    // ── Alive reactions (R12.5) ─────────────────────────────────────────

    func testR12_5_anAliveReactionRunsFromActivationInEveryStatusUntilTheDisposalStarts() throws {
        // R12.5; ports reactions.test.ts case 7 and the disposal clause of
        // the alive-reaction draft (§5.2)
        final class Writer: Host {
            override func _onConstruct() throws { n = 11 }
        }
        let vm = Writer(hub: hub)
        let member = try vm.member(Host("member", hub: hub))
        vm.reaction(
            { [unowned vm] in vm.n },
            { [unowned vm] value, _ in vm.log.append("alive:\(value)@\(vm.untrackedStatus)") },
            immediate: true, alive: true)
        vm.n = 1
        XCTAssertEqual(vm.log, [], "not active before activation")
        Reactive.activate(vm)
        vm.n = 2
        try vm.construct()
        vm.n = 21
        try vm.destruct()
        vm.n = 3
        // The owner still accepts writes while its members are disposed
        // (R13.3 step 3), and the alive reaction no longer runs.
        member.effect { [unowned vm] () -> (() -> Void)? in { vm.n = 9 } }
        try member.construct()
        vm.dispose()
        XCTAssertEqual(vm.n, 9, "the write during the disposal was accepted")
        XCTAssertEqual(
            vm.log,
            [
                "alive:2@Destructed", "alive:11@Constructing", "alive:21@Constructed",
                "alive:3@Destructed",
            ])
    }

    func testR9_2_aQueuedRunOfAReactionThatAnEarlierRunRemovedIsDropped() throws {
        // R9.2, R12.10: both runs are queued by one write; the first removes
        // the second, whose run is then dropped
        let vm = Host(hub: hub)
        var second: ReactionHandle?
        vm.effect { [unowned vm] in
            if vm.n > 0 { second?.remove() }
        }
        second = vm.effect { [unowned vm] in vm.log.append("second:\(vm.n)") }
        try vm.construct()
        vm.n = 1
        XCTAssertEqual(vm.log, ["second:0"])
        XCTAssertEqual(vm._reactions.count, 1)
    }

    // ── Construct and destruct failures (R12.7, R13.1, R13.2) ───────────

    // R16.6: a throwing setup or first run has no Swift case, since reaction
    // closures cannot throw (§4.5).

    func testR13_2_aThrowingOnDestructRollsBackAndRestartsTheEffectOnce() throws {
        // R13.2; ports reactions.test.ts case "a throwing _onDestruct"
        let vm = Stubborn(hub: hub)
        vm.effect { [unowned vm] in vm.log.append("effect:\(vm.n)@\(vm.untrackedStatus)") }
        try vm.construct()
        XCTAssertThrowsError(try vm.destruct())
        XCTAssertEqual(vm.status, .constructed)
        XCTAssertEqual(vm.log, ["effect:0@Constructing", "effect:42@Constructed"])
        vm.n = 43
        XCTAssertEqual(Array(vm.log.dropFirst(2)), ["effect:43@Constructed"])
    }

    func testR13_2_aMemberThatFailsToDestructRestartsTheOwnersReactions() throws {
        // R11.3, R13.2; ports reactions.test.ts case "a member that fails to
        // destruct"
        let vm = Host(hub: hub)
        try vm.member(Fragile(name: "fragile", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let raw = PassthroughSubject<Int, Never>()
        vm.whileConstructed { [unowned vm] in raw.sink { vm.log.append("raw:\($0)") } }
        try vm.construct()
        raw.send(1)
        XCTAssertThrowsError(try vm.destruct())
        XCTAssertEqual(vm.status, .constructed)
        raw.send(2)
        XCTAssertEqual(vm.log, ["raw:1", "raw:2"])
    }

    func testR13_2_aWhileConstructedSetupThatTheDestructToreDownRunsAgainAfterTheRollback()
        throws
    {
        // R12.6, R13.2; ports fix-r2.test.ts "R13.2 a destruct that rolls
        // back restarts the reactions it stopped"
        let vm = Stubborn(hub: hub)
        vm.whileConstructed { [unowned vm] in
            vm.log.append("setup")
            return { vm.log.append("teardown") }
        }
        try vm.construct()
        XCTAssertThrowsError(try vm.destruct())
        XCTAssertEqual(vm.log, ["setup", "teardown", "setup"])
    }

    // ── Forwarding decorators (R3.8) ────────────────────────────────────

    func testR3_8_aDecoratorsEffectFollowsTheWrappedViewModel() throws {
        // R3.8, R12.1; ports rules.test.ts "R3.8 forwarding decorators
        // follow the canonical identity" (the reaction part)
        let wrapped = ComponentVMOf<Int>(
            name: "wrapped", initialModel: 1, hub: hub, dispatcher: ImmediateDispatcher.shared)
        let decorator = Doubling(wrapped)
        try decorator.construct()
        XCTAssertEqual(decorator.log, [2])
        wrapped.model = 5
        XCTAssertEqual(decorator.log, [2, 10])
        let doubled = try XCTUnwrap(
            decorator._reactiveLock.withLock { decorator._reactiveStorage?.registered["doubled"] }
                as? ReactiveDerivedNode)
        decorator.dispose()
        wrapped.model = 6
        XCTAssertEqual(decorator.log, [2, 10])
        // R17.1: the graph release of the wrapped view-model releases the
        // decorator's nodes.
        XCTAssertTrue(doubled.isReleased)
        XCTAssertTrue(doubled.sources.isEmpty)
    }

    // ── Registration scopes and handles (R12.10) ────────────────────────

    func testR12_10_eachHandleRemovesItsReactionForGoodAndIsIdempotent() throws {
        // R12.10; ports fix-r2.test.ts "R12.10" case 1
        let vm = Host(hub: hub)
        let stopEffect = vm.effect { [unowned vm] () -> (() -> Void)? in
            vm.log.append("effect:\(vm.n)")
            return { vm.log.append("cleanup") }
        }
        let stopReaction = vm.reaction(
            { [unowned vm] in vm.n },
            { [unowned vm] value, _ in vm.log.append("reaction:\(value)") })
        let stopSetup = vm.whileConstructed { [unowned vm] in { vm.log.append("teardown") } }
        try vm.construct()
        vm.n = 1
        for handle in [stopEffect, stopReaction, stopSetup] {
            handle.remove()
            handle.cancel()
        }
        vm.n = 2
        try vm.destruct()
        try vm.construct()
        vm.n = 3
        XCTAssertEqual(
            vm.log, ["effect:0", "cleanup", "effect:1", "reaction:1", "cleanup", "teardown"])
    }

    func testR12_10_aReactionThatARunRegisteredEndsWithThatRunAndTheNextStartRegistersItAgain()
        throws
    {
        // R12.10; ports fix-r2.test.ts "R12.10" case 2
        var inner: [Int] = []
        let vm = Host(hub: hub)
        vm.effect { [unowned vm] in
            vm.effect { [unowned vm] in inner.append(vm.n) }
        }
        try vm.construct()
        vm.n = 1
        try vm.destruct()
        vm.n = 2
        try vm.construct()
        vm.n = 3
        XCTAssertEqual(inner, [0, 1, 2, 3], "exactly one inner effect at any time")
    }

    func testR12_10_aRemovalRemovesTheReactionsThatItsRunsRegisteredTheDeepestAndLastFirst()
        throws
    {
        // R12.7, R12.10: the reactions that a run registered, and theirs, are
        // removed before the reaction's own cleanup, deepest and last first
        var log: [String] = []
        func cleanup(_ name: String) -> () -> (() -> Void)? {
            { () -> (() -> Void)? in { log.append(name) } }
        }
        let vm = Host(hub: hub)
        let outer = vm.effect { [unowned vm] () -> (() -> Void)? in
            vm.effect(cleanup("first"))
            vm.effect { [unowned vm] () -> (() -> Void)? in
                vm.effect(cleanup("second.inner"))
                return { log.append("second") }
            }
            return { log.append("outer") }
        }
        try vm.construct()
        XCTAssertEqual(vm._reactions.count, 4)
        outer.remove()
        XCTAssertEqual(log, ["second.inner", "second", "first", "outer"])
        XCTAssertEqual(vm._reactions.count, 0)
    }

    func testR12_10_anAliveReactionThatARunRegisteredEndsWhenThatRunsEffectStops() throws {
        // R12.5, R12.10: an alive reaction in a run's scope is not stopped by
        // the destruct, but it ends with the effect whose run registered it
        let vm = Host(hub: hub)
        vm.effect { [unowned vm] in
            vm.reaction(
                { [unowned vm] in vm.n },
                { [unowned vm] value, _ in
                    vm.log.append("alive:\(value)")
                }, alive: true)
        }
        try vm.construct()
        vm.n = 1
        try vm.destruct()
        vm.n = 2
        XCTAssertEqual(vm.log, ["alive:1"])
        XCTAssertEqual(vm._reactions.count, 1)
    }

    func testR12_10_aCleanupThatARunReturnsAfterRemovingItsReactionRunsAtOnce() throws {
        // R12.3, R12.10, R16.7; ports fix-r2.test.ts "R12.10" case 3, with
        // the throwing check for the handle in a computed (§4.5)
        let host = Meddler(hub: hub)
        try host.construct()
        XCTAssertThrowsError(try host.readMeddle()) { error in
            guard case .write = error as? ReactiveError else {
                return XCTFail("expected .write, got \(error)")
            }
        }
        XCTAssertFalse(host.caught.isEmpty)
        host.n = 1
        host.n = 2
        XCTAssertEqual(
            host.log, ["cleanup:0", "cleanup:1"],
            "each cleanup ran once; the removed effect ran no more")
    }

    func testR12_10_anOnConstructReactionSurvivesARollbackAndADestructRemovesIt()
        throws
    {
        // R12.10, R13.2; ports fix-r2.test.ts "R12.10" case 4
        final class Scoped: Host {
            var fail = true
            var runs = 0

            override func _onConstruct() throws {
                effect { [unowned self] in
                    _ = n
                    runs += 1
                }
            }

            override func _onDestruct() throws {
                if fail { throw Boom() }
            }
        }
        let host = Scoped(hub: hub)
        try host.construct()
        XCTAssertThrowsError(try host.destruct())
        XCTAssertEqual(host.status, .constructed)
        host.runs = 0
        host.n = 1
        XCTAssertEqual(host.runs, 1, "the rollback restarted the one effect")
        host.fail = false
        try host.destruct()
        try host.construct()
        host.runs = 0
        host.n = 2
        XCTAssertEqual(host.runs, 1, "the completed destruct removed it; _onConstruct added one")
    }

    // ── The frame check (R16.7, §4.5) ───────────────────────────────────

    func testR16_7_theRegistrationCheckThrowsTheWriteErrorInsideAComputed() throws {
        // R12.10, R16.7: the one check that registrations and handle calls
        // make; the members that cannot throw trap with its error
        let vm = Registrar(hub: hub)
        Reactive.activate(vm)
        XCTAssertThrowsError(try vm.readRegistering()) { error in
            guard case .write = error as? ReactiveError else {
                return XCTFail("expected .write, got \(error)")
            }
        }
        XCTAssertEqual(vm.caught.count, 2, "the baseline and the read each refused")
        XCTAssertNoThrow(try ReactiveReactions.refuseInEvaluation("effect()"))
    }

    // ── The switch (proposal §7.1) ──────────────────────────────────────

    func testR12_2_withTheSwitchOffARegistrationInstallsNothing() throws {
        // R12.2, §7.1: the reaction layer runs with native tracking on
        Reactive.nativeTracking = false
        let vm = Host(hub: hub)
        try vm.construct()
        let handle = vm.effect { [unowned vm] in vm.log.append("run") }
        handle.remove()
        Reactive.nativeTracking = true
        vm.n = 1
        XCTAssertEqual(vm.log, [])
        XCTAssertTrue(vm._reactions.isEmpty)
    }
}
