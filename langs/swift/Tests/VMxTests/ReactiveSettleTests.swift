//
// Writes, settles and ordering of the reactive graph core (R6, R8, R9.4):
// the prototype's `settle` cases at graph level and the TypeScript settle
// cases (#2120).
//
import Combine
import XCTest

@testable import VMx

/// A class value whose instances a test can watch for release.
private final class Payload: Equatable {
    let value: Int

    init(_ value: Int) {
        self.value = value
    }

    static func == (lhs: Payload, rhs: Payload) -> Bool { lhs.value == rhs.value }
}

final class ReactiveSettleTests: ReactiveTestCase {
    func testEachChangedValueIsOneHelperCallHubMessageFirst() throws {
        // R8.3, R6.6 a (prototype: settle)
        let diamond = ReactiveDiamond("diamond")
        let deliveries = diamond.vm.deliveries()

        try diamond.a.write(2)
        XCTAssertEqual(
            deliveries.take(),
            [
                "hub:diamond.a", "local:diamond.a", "hub:diamond.b", "local:diamond.b",
                "hub:diamond.c", "local:diamond.c", "hub:diamond.d", "local:diamond.d",
            ])
    }

    func testAnEqualReEvaluationKeepsItsVersionAndItsDependentsBecomeCleanWithoutAnEvaluation()
        throws
    {
        // R6.4, R6.5 (prototype: settle)
        let vm = ReactiveTestVM("parity")
        let n = vm.state("n", 1)
        let odd = vm.computed("odd") { n.read() % 2 == 1 }
        var textEvaluations = 0
        let text = vm.computed("text") { () -> String in
            textEvaluations += 1
            return odd.read() ? "odd" : "even"
        }
        vm.activate()
        let names = vm.names()
        let version = odd.version
        textEvaluations = 0

        try n.write(3)
        XCTAssertEqual(names.take(), ["parity.n"])
        XCTAssertEqual(odd.version, version)
        XCTAssertEqual(textEvaluations, 0)
        XCTAssertEqual(text.color, .clean)

        try n.write(4)
        XCTAssertEqual(names.take(), ["parity.n", "parity.odd", "parity.text"])
        XCTAssertEqual(odd.version, version + 1)
        XCTAssertEqual(textEvaluations, 1)
    }

    func testAWriteCallsAnEqualityAtMostOnceForOnePairOfValues() throws {
        // R6.5: the changed set reuses the comparison of the write and of the
        // evaluation.
        let vm = ReactiveTestVM("compare")
        var stateCalls = 0
        var computedCalls = 0
        let s = vm.state("s", 1) { a, b in
            stateCalls += 1
            return a == b
        }
        let counted: (Int, Int) -> Bool = { a, b in
            computedCalls += 1
            return a == b
        }
        _ = vm.computed("doubled", equals: counted) { s.read() * 2 }
        vm.activate()
        let names = vm.names()
        (stateCalls, computedCalls) = (0, 0)

        try s.write(2)
        XCTAssertEqual(names.take(), ["compare.s", "compare.doubled"])
        XCTAssertEqual(stateCalls, 1)
        XCTAssertEqual(computedCalls, 1)
    }

    func testOneWriteOfADiamondEvaluatesBCAndDOnceEachAndAnnouncesDOnce() throws {
        // R6.9 (prototype: settle)
        let diamond = ReactiveDiamond("diamond")
        _ = diamond.evaluations.take()
        let names = diamond.vm.names()

        try diamond.a.write(5)
        XCTAssertEqual(diamond.evaluations.take(), ["b", "c", "d 6/50"])
        XCTAssertEqual(diamond.d.peek(), "6:50")
        XCTAssertEqual(names.take().filter { $0 == "diamond.d" }.count, 1)
    }

    func testTwoWritesOfADiamondAreTwoSettlesAndAnnounceDTwice() throws {
        // R6.9, R7.6 (prototype: settle)
        let diamond = ReactiveDiamond("twice")
        let names = diamond.vm.names()

        try diamond.a.write(2)
        try diamond.a.write(3)
        XCTAssertEqual(names.take().filter { $0 == "twice.d" }.count, 2)
    }

    func testANameThatAnOuterAndANestedSettleBothChangeIsAnnouncedByBoth() throws {
        // R9.4 (prototype: settle)
        let diamond = ReactiveDiamond("lossless")
        let (a, d) = (diamond.a, diamond.d)
        var values: [String] = []
        let observer = diamond.vm.hub.messages.sink { message in
            guard let message = message as? PropertyChangedMessage else { return }
            if message.propertyName == "a" && a.peek() == 2 { a.set(3) }
            if message.propertyName == "d" { values.append(d.peek()) }
        }

        try a.write(2)
        XCTAssertEqual(values, ["4:30", "4:30"])
        observer.cancel()
    }

    func testOneSettleAnnouncesByHeightThenIndexThenRaisesCommandsThenRunsReactions() throws {
        // R6.6, R8.1 (prototype: settle)
        let vm = ReactiveTestVM("ordered")
        let events = ReactiveLog<String>()
        let x = vm.state("x", 1)
        let y = vm.state("y", 1)
        var low: ReactiveDerived<Int>!
        // Created before `low`, so it has the lower index; its height is higher.
        let top = vm.computed("top") { low.read() + 1 }
        low = vm.computed("low") { x.read() + y.read() }
        vm.activate()
        // The reaction has a lower index than the command, and still runs after the raise.
        let reaction = vm.effectFrame { events.append("reaction:\(top.read())") }
        let command = vm.command { events.append("raise") }
        XCTAssertEqual(try command.evaluate { x.read() > 0 }.get(), true)
        reaction.start()
        events.keep(
            vm.hub.messages.sink { message in
                guard let message = message as? PropertyChangedMessage else { return }
                events.append("hub:\(message.propertyName)")
            })
        _ = events.take()

        // The keys are written out of index order.
        try Reactive.write([y.assign(2), x.assign(3)])
        XCTAssertEqual(
            events.take(), ["hub:x", "hub:y", "hub:low", "hub:top", "raise", "reaction:6"])
    }

    func testTheEntriesOfSeparateSettlesKeepFIFOOrder() throws {
        // R8.2, R9.3
        let vm = ReactiveTestVM("fifo")
        let a = vm.state("a", 0)
        let b = vm.state("b", 0)
        let c = vm.state("c", 0)
        let names = vm.names()
        let observer = vm.onLocal { name in
            if name == "a" { c.set(1) }
        }

        // The settle that `a`'s observer starts appends `c` after the queued `b`.
        try Reactive.write([a.assign(1), b.assign(1)])
        XCTAssertEqual(names.take(), ["fifo.a", "fifo.b", "fifo.c"])
        observer.cancel()
    }

    func testBumpingAnInvalidationNodeReEvaluatesAndAnnouncesOnlyAChange() throws {
        // R6.1 (prototype: tracking)
        let vm = ReactiveTestVM("invalidate")
        var outside = 1
        let label = vm.computed("label") { "value \(outside)" }
        vm.activate()
        let names = vm.names()

        try vm.invalidate(label)
        XCTAssertEqual(names.take(), [])

        outside = 2
        try vm.invalidate(label)
        XCTAssertEqual(names.take(), ["invalidate.label"])
        XCTAssertEqual(label.peek(), "value 2")
    }

    func testInvalidatingSeveralComputedsAndBumpingAnAnnouncementNodeAreOneWriteEach() throws {
        // R6.1, R15.3 at graph level
        let vm = ReactiveTestVM("bumps")
        var outside = 1
        let external = ReactiveVersion(.announcement, owner: vm, name: "external")
        let first = vm.computed("first") { outside }
        let second = vm.computed("second") { outside * 10 }
        var bothEvaluations = 0
        _ = vm.computed("both") { () -> Int in
            bothEvaluations += 1
            return first.read() + second.read()
        }
        let watched = vm.computed("watched") { () -> Int in
            external.read()
            return outside
        }
        vm.activate()
        let names = vm.names()
        bothEvaluations = 0

        outside = 2
        try vm.invalidate(first, second)
        XCTAssertEqual(names.take(), ["bumps.first", "bumps.second", "bumps.both"])
        XCTAssertEqual(bothEvaluations, 1)

        XCTAssertEqual(watched.peek(), 1)
        try Reactive.bump([external])
        XCTAssertEqual(names.take(), ["bumps.watched"])
        XCTAssertEqual(watched.peek(), 2)
    }

    func testAfterOneRaiseACommandFrameHasNoSourcesUntilItIsEvaluatedAgain() throws {
        // R6.6 b, R10.3 at graph level
        let vm = ReactiveTestVM("command")
        let x = vm.state("x", 1)
        var raises = 0
        let command = vm.command { raises += 1 }

        XCTAssertEqual(try command.evaluate { x.read() > 0 }.get(), true)
        XCTAssertEqual(command.sources.map(\.name), ["x"])

        try x.write(2)
        XCTAssertEqual(raises, 1)
        XCTAssertEqual(command.sources.map(\.name), [])
        XCTAssertEqual(x.observerCount, 0)

        try x.write(3)
        XCTAssertEqual(raises, 1)

        XCTAssertEqual(try command.evaluate { x.read() > 0 }.get(), true)
        try x.write(4)
        XCTAssertEqual(raises, 2)
    }

    func testAWriteIsAcceptedOnlyWhenItChangesAValueOfALiveOwner() throws {
        // R6.2, R9.5
        var announced: [String] = []
        let gate = ReactiveTestGate("Gate(x)") { announced.append($0) }
        let s = ReactiveSource(owner: gate, name: "s", initial: 1)
        // The gate outlives the write, so the write meets a disposed owner, not a
        // released one.
        try withExtendedLifetime(gate) {
            gate.hasPublishedDisposed = true
            XCTAssertFalse(try s.write(2))
            XCTAssertEqual(s.peek(), 1)
            XCTAssertEqual(announced, [])
        }

        let vm = ReactiveTestVM("accept")
        let t = vm.state("t", 1)
        let names = vm.names()
        let version = t.version
        XCTAssertFalse(try t.write(1))
        XCTAssertEqual(t.version, version)
        XCTAssertEqual(names.take(), [])

        XCTAssertTrue(try t.write(2))
        XCTAssertEqual(t.version, version + 1)
        XCTAssertEqual(names.take(), ["accept.t"])
    }

    func testAnAcceptedWriteBumpsTheVersionAndBringsTheDependentsUpToDateBeforeItReturns() throws {
        // R6.3, R6.7
        let vm = ReactiveTestVM("commit")
        let s = vm.state("s", 1)
        let a = vm.computed("a") { s.read() }
        let b = vm.computed("b") { a.read() }
        vm.activate()
        let names = vm.names()
        let (sBefore, bBefore) = (s.version, b.version)

        try s.write(2)
        XCTAssertEqual(s.version, sBefore + 1)
        XCTAssertEqual(b.version, bBefore + 1)
        XCTAssertEqual(b.color, .clean)
        XCTAssertEqual(b.value, 2)
        XCTAssertEqual(names.take(), ["commit.s", "commit.a", "commit.b"])
    }

    func testAnEagerComputedIsEvaluatedOncePerWriteAndAMemoNoEagerNodeReadsStaysDirty() throws {
        // R6.4, R3.11
        let vm = ReactiveTestVM("eager")
        let s = vm.state("s", 1)
        var publishedRuns = 0
        var memoRuns = 0
        _ = vm.computed("published") { () -> Int in
            publishedRuns += 1
            return s.read()
        }
        let memo = vm.memoNode { (_: Int?) -> Int in
            memoRuns += 1
            return s.read()
        }
        vm.activate()
        XCTAssertEqual(memo.peek(), 1)
        (publishedRuns, memoRuns) = (0, 0)

        try s.write(2)
        XCTAssertEqual(publishedRuns, 1)
        XCTAssertEqual(memoRuns, 0)
        XCTAssertEqual(memo.color, .dirty)
        XCTAssertEqual(memo.read(), 2)
        XCTAssertEqual(memoRuns, 1)
    }

    func testANodeThatOnlyAReactionReadsIsBroughtUpToDateBySettles() throws {
        // R6.4 (iii): a memo in the dependency set of a reaction is eager.
        let vm = ReactiveTestVM("reaction")
        let x = vm.state("x", 1)
        let doubled = vm.memoNode { (_: Int?) in x.read() * 2 }
        var seen: [Int] = []
        let effect = vm.effectFrame { seen.append(doubled.read()) }
        effect.start()

        try x.write(2)
        XCTAssertEqual(seen, [2, 4])
    }

    func testANodeThatOnlyACommandReadsIsBroughtUpToDateBySettles() throws {
        // R6.4 (ii): a memo in the dependency set of a command is eager.
        let vm = ReactiveTestVM("command")
        let x = vm.state("x", 1)
        let doubled = vm.memoNode { (_: Int?) in x.read() * 2 }
        var raises = 0
        let command = vm.command { raises += 1 }
        XCTAssertEqual(try command.evaluate { doubled.read() > 0 }.get(), true)

        try x.write(2)
        XCTAssertEqual(raises, 1)
        XCTAssertEqual(doubled.color, .clean)
    }

    func testAStateNodeHasHeightZeroAndAComputedOneMoreThanItsDeepestDependency() {
        // R6.8
        let vm = ReactiveTestVM("height")
        let s = vm.state("s", 1)
        let a = vm.computed("a") { s.read() }
        let b = vm.computed("b") { a.read() }
        let none = ReactiveDerived(.memo, owner: vm, name: "none") { (_: Int?) in 0 }
        vm.activate()
        XCTAssertEqual(none.peek(), 0)
        XCTAssertEqual(s.height, 0)
        // The invalidation node that each computed reads first has height 0 too.
        XCTAssertEqual(a.height, 1)
        XCTAssertEqual(b.height, 2)
        XCTAssertEqual(none.height, 1)
    }

    func testASettleKeepsNoOldValueAlive() throws {
        // R6.5: the settled values are released once the changed set is known.
        let vm = ReactiveTestVM("retain")
        let s = vm.state("s", Payload(1))
        let mirror = vm.computed("mirror") { s.read() }
        vm.activate()
        weak var first = s.peek()
        XCTAssertNotNil(first)

        try s.write(Payload(2))
        XCTAssertNil(first, "no snapshot keeps the old value")
        XCTAssertEqual(mirror.peek().value, 2)
    }

    func testABaselineInsideAChangeScopeIsNoChange() throws {
        // R4.1 step 3 at graph level: activation inside a change scope takes the
        // baseline as the settled value, so only the write is announced.
        let vm = ReactiveTestVM("baseline")
        let s = vm.state("s", 1)
        let doubled = vm.computed("doubled") { s.read() * 2 }
        let names = vm.names()

        try Reactive.change {
            try s.write(2)
            vm.activate()
        }
        XCTAssertEqual(names.take(), ["baseline.s"])
        XCTAssertEqual(doubled.peek(), 4)
        try s.write(3)
        XCTAssertEqual(names.take(), ["baseline.s", "baseline.doubled"])
    }
}
