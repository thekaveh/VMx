//
// Change scopes of the reactive graph core (R7): the prototype's `settle`
// cases of change scopes and hub transactions, and the TypeScript change
// cases (#2120).
//
import XCTest

@testable import VMx

private struct BodyFailure: Error, Equatable {}

final class ReactiveChangeScopeTests: ReactiveTestCase {
    private let all = ["diamond.a", "diamond.b", "diamond.c", "diamond.d"]

    func testWritesInsideAScopeSettleOnceAtTheOutermostExitAndReadsInsideItAreFresh() throws {
        // R7.1, R7.2 (prototype: settle)
        let diamond = ReactiveDiamond("diamond")
        let (vm, a, d) = (diamond.vm, diamond.a, diamond.d)
        let names = vm.names()
        var inside: [String] = []

        try Reactive.change {
            try a.write(2)
            inside.append(d.read())
            try a.write(3)
            try Reactive.change { try a.write(4) }
            // The writes commit without settling: nothing is announced yet.
            XCTAssertEqual(names.take(), [])
        }
        XCTAssertEqual(inside, ["3:20"])
        XCTAssertEqual(names.take(), all)
        XCTAssertEqual(d.peek(), "5:40")
    }

    func testAStateThatChangedAndChangedBackInsideAScopeIsNotAnnounced() throws {
        // R7.2 (prototype: settle)
        let diamond = ReactiveDiamond("diamond")
        let (vm, a, d) = (diamond.vm, diamond.a, diamond.d)
        let names = vm.names()

        try Reactive.change {
            try a.write(9)
            try a.write(1)
        }
        XCTAssertEqual(names.take(), [])
        XCTAssertEqual(d.peek(), "2:10")
    }

    func testAScopeReturnsTheResultOfItsBody() throws {
        // R7.1
        XCTAssertEqual(try Reactive.change { 42 }, 42)
    }

    func testAThrowingBodyKeepsItsWritesSettlesDrainsAndRethrowsItsOwnError() throws {
        // R7.1, R7.3 (prototype: settle)
        let diamond = ReactiveDiamond("diamond")
        let (vm, a, d) = (diamond.vm, diamond.a, diamond.d)
        let names = vm.names()

        XCTAssertThrowsError(
            try Reactive.change {
                try a.write(7)
                throw BodyFailure()
            }
        ) { error in
            XCTAssertEqual(error as? BodyFailure, BodyFailure())
        }
        XCTAssertEqual(a.peek(), 7)
        XCTAssertEqual(d.peek(), "8:70")
        XCTAssertEqual(names.take(), all)
    }

    func testAnOverflowInTheDrainOfAThrowingBodyDoesNotReplaceItsError() throws {
        // R7.3, R9.6: the overflow is reported, and the body's error is rethrown.
        Reactive.developmentDiagnostics = true
        let vm = ReactiveTestVM("runaway")
        let go = vm.state("go", false)
        let count = vm.state("count", 0)
        let effect = vm.effectFrame {
            if go.read() { count.set(count.read() + 1) }
        }
        effect.start()

        XCTAssertThrowsError(
            try Reactive.change {
                try go.write(true)
                throw BodyFailure()
            }
        ) { error in
            XCTAssertEqual(error as? BodyFailure, BodyFailure())
        }
        XCTAssertEqual(overflows.all.count, 1)
        XCTAssertEqual(count.peek(), 10_000)
    }

    func testChangeInsideAnEvaluationFrameThrowsTheWriteErrorAndRunsNothing() throws {
        // R7.4, R16.7 (prototype: settle)
        let vm = ReactiveTestVM("frame")
        var refused: [ReactiveError] = []
        var ran = false
        let bad = vm.computed("bad") { () -> Int in
            do {
                try Reactive.change { ran = true }
            } catch {
                refused.append(error as! ReactiveError)
            }
            return 0
        }
        vm.activate()

        guard case .write = refused.first else { return XCTFail("change() refused: \(refused)") }
        XCTAssertFalse(ran)
        // The computed whose function caught the error is in error state.
        XCTAssertThrowsError(try bad.readThrowing()) { error in
            guard case .write = error as? ReactiveError else { return XCTFail("\(error)") }
        }
    }

    func testAChangeScopeOpensNoHubBatch() throws {
        // R7.5 (prototype: settle)
        let diamond = ReactiveDiamond("diamond")
        let (vm, a) = (diamond.vm, diamond.a)
        let names = vm.names()

        try Reactive.change {
            try a.write(2)
            // A direct send inside the scope is delivered at once.
            vm.announce("manual")
            XCTAssertEqual(names.take(), ["diamond.manual"])
        }
        XCTAssertEqual(names.take(), all)
    }

    func testInsideAHubBatchTheLocalNamesGoAtOnceAndTheHubMessagesWait() throws {
        // R7.5, R8.3, R9.7 (prototype: settle)
        let hub = MessageHub()
        let diamond = ReactiveDiamond("diamond", hub: hub)
        let (vm, a) = (diamond.vm, diamond.a)
        let deliveries = vm.deliveries()

        try hub.batch {
            try a.write(2)
            XCTAssertEqual(
                deliveries.take(),
                ["local:diamond.a", "local:diamond.b", "local:diamond.c", "local:diamond.d"])
        }
        XCTAssertEqual(
            deliveries.take(),
            ["hub:diamond.a", "hub:diamond.b", "hub:diamond.c", "hub:diamond.d"])
    }

    func testAHubBatchOpensNoChangeScopeSoTwoWritesAreTwoSettles() throws {
        // R7.5, R6.9 (prototype: settle)
        let hub = MessageHub()
        let diamond = ReactiveDiamond("diamond", hub: hub)
        let (vm, a) = (diamond.vm, diamond.a)
        let names = vm.names()

        try hub.batch {
            try a.write(2)
            try a.write(3)
        }
        XCTAssertEqual(names.take().filter { $0 == "diamond.d" }.count, 2)
    }

    func testWithoutAScopeEachAcceptedWriteAnnouncesItsChangesAndNothingIsMerged() throws {
        // R7.6
        let vm = ReactiveTestVM("merge")
        let s = vm.state("s", 1)
        let names = vm.names()

        try s.write(2)
        try s.write(3)
        XCTAssertEqual(names.take(), ["merge.s", "merge.s"])
    }

    // Left out (prototype: settle, "spans only the synchronous run"): Swift's
    // `change` takes a synchronous closure, so its body cannot await (R7.4).
}
