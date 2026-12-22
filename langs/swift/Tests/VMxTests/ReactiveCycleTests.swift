//
// Cycles of the reactive graph core (R16.8, §6 question 18): the prototype's
// `attack-r1-cycles`, `attack-r2-cycles` and `errors` cycle cases at graph
// level, and the Swift rule for plain reads (#2120); C1 and CC3 close their
// cycles through a command predicate (phase 4, #2140).
//
// A plain read that closes a cycle traps when the node has no last value
// (R16.8), and so does a plain read of a node in error state outside every
// evaluation; traps cannot be tested, so those cases are left out.
//
import XCTest

@testable import VMx

final class ReactiveCycleTests: ReactiveTestCase {
    private func assertCycle<T>(
        _ read: @autoclosure () throws -> T, file: StaticString = #filePath, line: UInt = #line
    ) {
        XCTAssertThrowsError(try read(), file: file, line: line) { error in
            guard case .cycle = error as? ReactiveError else {
                return XCTFail("not a cycle error: \(error)", file: file, line: line)
            }
        }
    }

    func testACycleClosedByAStateThrowsTheCycleErrorAndBothNodesRecoverWhenItOpens() throws {
        // R16.8, its Swift clause: p reads q, and q reads p while `loop` is true.
        let vm = ReactiveTestVM("cycle")
        let loop = vm.state("loop", false)
        var q: ReactiveDerived<Int>!
        let p = vm.computed("p") { q.read() + 1 }
        q = vm.computed("q") { loop.read() ? p.read() + 1 : 1 }
        vm.activate()
        XCTAssertEqual(try p.readThrowing(), 2)
        XCTAssertEqual(try q.readThrowing(), 1)

        try loop.write(true)
        XCTAssertThrowsError(try p.readThrowing()) { error in
            XCTAssertEqual(
                error as? ReactiveError,
                .cycle("ReactiveTestVM(cycle).p was read during its own evaluation"))
        }
        let names = vm.names()

        try loop.write(false)
        XCTAssertEqual(try p.readThrowing(), 2)
        XCTAssertEqual(try q.readThrowing(), 1)
        XCTAssertEqual(names.take(), ["cycle.loop", "cycle.q", "cycle.p"])
    }

    func testAPlainReadThatClosesACycleFailsEveryFrameOfTheCycle() throws {
        // R16.8 (Swift): the read returns the last value, and each frame from the
        // reader down to the node that was read again ends in error state, also
        // one whose function caught the error of a throwing read.
        let vm = ReactiveTestVM("frames")
        let flag = vm.state("flag", false)
        var b: ReactiveDerived<Int>!
        var c: ReactiveDerived<Int>!
        let a = vm.computed("a") { flag.read() ? b.read() + 1 : 0 }
        b = vm.computed("b") { () -> Int in
            _ = flag.read()
            return (try? c.readThrowing()) ?? -1
        }
        c = vm.computed("c") { flag.read() ? a.read() + 1 : 0 }
        XCTAssertEqual(a.peek(), 0)
        XCTAssertEqual(b.peek(), 0)
        XCTAssertEqual(c.peek(), 0)

        try flag.write(true)
        // a evaluates b, b evaluates c, and c's plain read of a closes the cycle.
        assertCycle(try a.readThrowing())
        let cycle = ReactiveError.cycle(
            "ReactiveTestVM(frames).a was read during its own evaluation")
        XCTAssertEqual(a.error, cycle)
        XCTAssertEqual(b.error, cycle, "b caught the throwing read and still failed")
        XCTAssertEqual(c.error, cycle)

        try flag.write(false)
        XCTAssertEqual(try a.readThrowing(), 0)
        XCTAssertEqual(try b.readThrowing(), 0)
        XCTAssertEqual(try c.readThrowing(), 0)
    }

    func testTwoCycleErrorsWithTheSameTextAreOneErrorState() throws {
        // R16.2, R6.5: a node that fails with the same error again is not announced again.
        let vm = ReactiveTestVM("same")
        let other = vm.state("other", 1)
        var failing: ReactiveDerived<Int>!
        failing = vm.computed("failing") { () -> Int in
            _ = other.read()
            return (try? failing.readThrowing()) ?? 0
        }
        vm.activate()
        let names = vm.names()
        let version = failing.version
        assertCycle(try failing.readThrowing())

        try other.write(2)
        XCTAssertEqual(names.take(), ["same.other"])
        XCTAssertEqual(failing.version, version)
        assertCycle(try failing.readThrowing())
    }

    func testAfterATransientCycleIsBrokenEveryNodeOfItRecoversAndIsAnnounced() throws {
        // R16.8 (prototype: attack-r1-cycles C2)
        let hub = MessageHub()
        let a = ReactiveTestVM("a", hub: hub)
        let b = ReactiveTestVM("b", hub: hub)
        let flag = a.state("flag", false)
        let bx = a.state("bx", 0)
        let fallback = a.state("fallback", 0)
        var d: ReactiveDerived<Int>!
        let c = a.computed("c") { flag.read() ? d.read() : fallback.read() }
        d = b.computed("d") { bx.read() + c.read() + 1 }
        a.activate()
        b.activate()
        let names = a.names()

        // One write closes the cycle (flag) and dirties the inner node directly (bx).
        try Reactive.write([flag.assign(true), bx.assign(1)])
        // Order not asserted: after the failed evaluations the heights of c and d differ.
        XCTAssertEqual(names.take().sorted(), ["a.bx", "a.c", "a.flag", "b.d"])
        assertCycle(try d.readThrowing())

        // The cycle is broken: c = fallback = 0, so d = 1 + 0 + 1 = 2.
        try flag.write(false)
        XCTAssertEqual(names.take(), ["a.flag", "a.c", "b.d"])
        XCTAssertEqual(d.peek(), 2)

        try fallback.write(5)
        XCTAssertEqual(names.take(), ["a.fallback", "a.c", "b.d"])
        XCTAssertEqual(d.peek(), 7)
    }

    /// Closes a ping/pong cycle with a state, reads `reads` while it is closed,
    /// and returns the names that opening it announces.
    private func closeReadOpen(_ reads: [String]) throws -> [String] {
        let vm = ReactiveTestVM("loop")
        let closed = vm.state("closed", false)
        let n = vm.state("n", 1)
        var pong: ReactiveDerived<Int>!
        let ping = vm.computed("ping") { closed.read() ? pong.read() + 1 : n.read() }
        pong = vm.computed("pong") { ping.read() + 1 }
        vm.activate()
        XCTAssertEqual(pong.peek(), 2)

        try closed.write(true)
        for name in reads { assertCycle(try (name == "ping" ? ping : pong).readThrowing()) }
        let names = vm.names()
        try closed.write(false)
        return names.take()
    }

    func testOpeningACycleClosedByAStateAnnouncesBothNodes() throws {
        // R16.8 (prototype: attack-r1-cycles C3a, C3b)
        XCTAssertEqual(
            try closeReadOpen(["ping", "pong"]), ["loop.closed", "loop.ping", "loop.pong"])
        XCTAssertEqual(try closeReadOpen(["ping"]), ["loop.closed", "loop.ping", "loop.pong"])
    }

    func testACycleFailsWithTheCycleErrorBeforeAndAfterActivation() throws {
        // R16.8 (prototype: attack-r2-cycles CC1, errors). Plain reads need last
        // values (R16.8), so the cycle closes after a first read.
        let vm = ReactiveTestVM("loop")
        let closed = vm.state("closed", false)
        var pong: ReactiveDerived<Int>!
        let ping = vm.computed("ping") { pong.read() + 1 }
        pong = vm.computed("pong") { closed.read() ? ping.read() + 1 : 1 }
        XCTAssertEqual(ping.peek(), 2)

        try closed.write(true)
        assertCycle(try ping.readThrowing())
        vm.activate()
        assertCycle(try ping.readThrowing())
        assertCycle(try pong.readThrowing())
    }

    func testAMemoThatReadsItselfFailsWithTheCycleError() {
        // R16.8, R3.11 (prototype: errors)
        let vm = ReactiveTestVM("self")
        var own: ReactiveDerived<Int>!
        own = vm.memoNode { (_: Int?) in ((try? own.readThrowing()) ?? 0) + 1 }

        assertCycle(try own.readThrowing())
    }

    func testACycleThroughAMemoOfOneViewModelAndAComputedOfAnotherRecovers() throws {
        // R16.8, R3.11 (prototype: attack-r2-cycles CC2)
        let hub = MessageHub()
        let left = ReactiveTestVM("left", hub: hub)
        let right = ReactiveTestVM("right", hub: hub)
        let linked = left.state("linked", false)
        let base = left.state("base", 1)
        var total: ReactiveDerived<Int>!
        let mirror = left.memoNode { (_: Int?) in linked.read() ? total.read() : base.read() }
        total = right.computed("total") { mirror.read() + 10 }
        right.activate()
        XCTAssertEqual(total.peek(), 11)

        try linked.write(true)
        assertCycle(try total.readThrowing())
        let names = right.names()

        try linked.write(false)
        XCTAssertEqual(total.peek(), 11)
        XCTAssertEqual(names.take().filter { $0.hasPrefix("right.") }, ["right.total"])

        try base.write(2)
        XCTAssertEqual(total.peek(), 12)
    }

    func testASelfReadThroughUntrackedIsStillACycle() {
        // R16.8 (prototype: attack-r2-cycles CC4)
        let vm = ReactiveTestVM("self")
        var value: ReactiveDerived<Int>!
        value = vm.computed("value") {
            Reactive.untracked { (try? value.readThrowing()) ?? 0 } + 1
        }
        vm.activate()

        assertCycle(try value.readThrowing())
    }

    func testTwoEffectsThatWriteEachOthersInputsConvergeWithoutTheBound() throws {
        // R9.2 (prototype: attack-r2-cycles CC5, with graph-level effects)
        Reactive.developmentDiagnostics = true
        let vm = ReactiveTestVM("pair")
        let celsius = vm.state("celsius", 0.0)
        let fahrenheit = vm.state("fahrenheit", 32.0)
        var runs = 0
        let toFahrenheit = vm.effectFrame {
            runs += 1
            fahrenheit.set(celsius.read() * 9 / 5 + 32)
        }
        let toCelsius = vm.effectFrame {
            runs += 1
            celsius.set((fahrenheit.read() - 32) * 5 / 9)
        }
        toFahrenheit.start()
        toCelsius.start()
        runs = 0

        try celsius.write(100)
        XCTAssertEqual(fahrenheit.peek(), 212)
        XCTAssertEqual(celsius.peek(), 100)
        XCTAssertLessThanOrEqual(runs, 4)

        try fahrenheit.write(32)
        XCTAssertEqual(celsius.peek(), 0)
        XCTAssertEqual(overflows.all.count, 0)
    }

    // ── Cycles through a command predicate (phase 4, #2140) ─────────────

    func testACycleBetweenAComputedAndACommandPredicateFailsBothWithTheCycleError() throws {
        // R10.4, R16.8 (Swift); ports attack-r1-cycles.test.ts C1. A plain
        // read needs a last value (R16.8), so the cycle closes after a first
        // evaluation.
        var switches = ReactiveSwitches()
        switches.turnOn()
        defer { switches.restore() }
        final class Sharer: ComponentVM {
            @Observed var enabled = false
            @Computed(\Sharer.showsShareValue) var showsShare: Bool
            private(set) var shareCommand: RelayCommand!

            init(hub: MessageHubProtocol) {
                super.init(name: "sharer", hub: hub, dispatcher: ImmediateDispatcher.shared)
                shareCommand = relayCommand(
                    {}, canExecute: { [unowned self] in enabled && showsShare })
            }

            private var showsShareValue: Bool { shareCommand.canExecute() }

            func showsShareThrowing() throws -> Bool {
                try Reactive.read(\Sharer._showsShare, on: self)
            }
        }
        let vm = keep(Sharer(hub: MessageHub()))
        Reactive.activate(vm)
        XCTAssertFalse(vm.showsShare)

        vm.enabled = true
        assertCycle(try vm.showsShareThrowing())
        XCTAssertFalse(vm.shareCommand.canExecute(), "the predicate frame failed too")
        vm.enabled = false
        XCTAssertFalse(try vm.showsShareThrowing(), "the cycle opened")
    }

    func testACycleClosedThroughAParameterizedPredicateSurfacesAndRecovers() throws {
        // R10.2, R16.8 (Swift); ports attack-r2-cycles.test.ts CC3
        var switches = ReactiveSwitches()
        switches.turnOn()
        defer { switches.restore() }
        final class Row: ComponentVM {
            @Observed var locked = false
            @Observed var looped = false
        }
        final class Listing: ComponentVM {
            let row: Row
            @Computed(\Listing.canRemoveValue) var canRemove: Bool
            private(set) var remove: RelayCommandOf<Row>!

            init(row: Row, hub: MessageHubProtocol) {
                self.row = row
                super.init(name: "listing", hub: hub, dispatcher: ImmediateDispatcher.shared)
                remove = relayCommandOf(
                    { _ in },
                    canExecute: { [unowned self] row in !row.locked && (!row.looped || canRemove) })
            }

            private var canRemoveValue: Bool { remove.canExecute(row) }

            func canRemoveThrowing() throws -> Bool {
                try Reactive.read(\Listing._canRemove, on: self)
            }
        }
        let hub = MessageHub()
        let row = keep(Row(name: "row", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let listing = keep(Listing(row: row, hub: hub))
        Reactive.activate(listing)
        XCTAssertTrue(listing.canRemove)

        row.looped = true
        assertCycle(try listing.canRemoveThrowing())
        let names = reactiveHubLog(hub)
        row.looped = false
        XCTAssertTrue(try listing.canRemoveThrowing())
        XCTAssertEqual(names.take().filter { $0.hasPrefix("listing.") }, ["listing.canRemove"])
        row.locked = true
        XCTAssertFalse(listing.canRemove)
    }
}
