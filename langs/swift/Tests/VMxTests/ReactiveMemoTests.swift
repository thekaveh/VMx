//
// Memoization with fresh values (R3.9, R6.4, R6.5, R7.2): the graph-level
// cases of the prototype's `attack-r1-memo` and `attack-r2-memo` (#2120).
// Swift has no shallow equality (§4.7): a class value's `==` plays its part,
// and `===` plays the part of `Object.is` on a fresh object.
//
import XCTest

@testable import VMx

/// A fresh object on every evaluation, equal by content.
private final class Fresh<Value: Equatable>: Equatable {
    let value: Value

    init(_ value: Value) {
        self.value = value
    }

    static func == (lhs: Fresh, rhs: Fresh) -> Bool { lhs.value == rhs.value }
}

final class ReactiveMemoTests: ReactiveTestCase {
    func testAnEqualFreshValueIsAnnouncedUnderIdentityAndKeptUnderEquality() throws {
        // R6.4, R6.5 (prototype: attack-r1-memo M1)
        let vm = ReactiveTestVM("lists")
        let n = vm.state("n", 1)
        let noise = vm.state("noise", 0)
        let fresh = vm.computed("fresh", equals: ===) { () -> Fresh<Int> in
            _ = noise.read()
            return Fresh(n.read())
        }
        let stable = vm.computed("stable") { () -> Fresh<Int> in
            _ = noise.read()
            return Fresh(n.read())
        }
        vm.activate()
        let (firstFresh, firstStable) = (fresh.peek(), stable.peek())
        XCTAssertTrue(fresh.peek() === firstFresh, "memoized: reads return one instance")
        let names = vm.names()

        try noise.write(1)
        XCTAssertEqual(names.take(), ["lists.noise", "lists.fresh"])
        XCTAssertFalse(fresh.peek() === firstFresh)
        XCTAssertTrue(stable.peek() === firstStable)
    }

    func testAReadOfAMemoizedComputedDoesNotRunItsFunctionAgain() {
        // R3.9 (prototype: attack-r1-memo M3; its development part is the
        // staleness check of phase 8, #2160)
        let vm = ReactiveTestVM("counted")
        let n = vm.state("n", 1)
        var calls = 0
        let twice = vm.computed("twice") { () -> Int in
            calls += 1
            return n.read() * 2
        }
        vm.activate()
        calls = 0
        for _ in 0..<5 { XCTAssertEqual(twice.read(), 2) }
        XCTAssertEqual(calls, 0)
    }

    func testAScopeWhoseWritesCancelOutStillAnnouncesAFreshValueUnderIdentity() throws {
        // R7.2 (prototype: attack-r1-memo M4)
        let vm = ReactiveTestVM("box")
        let x = vm.state("x", 0)
        _ = vm.computed("point", equals: ===) { Fresh(x.read()) }
        _ = vm.computed("label") { "x=\(x.read())" }
        vm.activate()
        let names = vm.names()

        try Reactive.change {
            try x.write(1)
            try x.write(0)
        }
        XCTAssertEqual(names.take(), ["box.point"])
    }

    func testADiamondWhoseFreshBranchItsEqualityKeepsEvaluatesAndAnnouncesTheJoinOnce() throws {
        // R6.4, R6.9 (prototype: attack-r2-memo MM3)
        let vm = ReactiveTestVM("diamond")
        let n = vm.state("n", 1)
        let parity = vm.computed("parity") { Fresh(n.read() % 2 == 0 ? "even" : "odd") }
        let size = vm.computed("size") { n.read() }
        var evaluations = 0
        let joined = vm.computed("joined") { () -> String in
            evaluations += 1
            return "\(parity.read().value):\(size.read())"
        }
        vm.activate()
        let first = parity.peek()
        evaluations = 0
        let names = vm.names()

        try n.write(3)
        XCTAssertTrue(parity.peek() === first, "the equality kept the old instance")
        XCTAssertEqual(evaluations, 1)
        XCTAssertEqual(names.take(), ["diamond.n", "diamond.size", "diamond.joined"])
        XCTAssertEqual(joined.peek(), "odd:3")
    }

    // Left out (prototype: attack-r1-memo M2, attack-r2-memo MM1 and MM2): the
    // development staleness check belongs to phase 8 (#2160).
}
