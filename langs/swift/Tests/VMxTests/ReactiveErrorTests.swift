//
// Equalities and errors of the reactive graph core (R6.10, R16): the
// prototype's `errors` cases at graph level and the TypeScript error cases
// (#2120).
//
// Swift computed functions cannot throw (§4.5), so a node enters error state
// through a write in its evaluation frame (R16.7) or a cycle (R16.8). Swift has
// no stream-fed route (§4.7), so the report cases of R16.3, R16.10 and R16.11
// are left out. The non-throwing setter traps inside an evaluation frame, and
// traps cannot be tested, so the tests use the throwing forms.
//
import XCTest

@testable import VMx

final class ReactiveErrorTests: ReactiveTestCase {
    private func isWriteError(_ error: Error?) -> Bool {
        guard case .write = error as? ReactiveError else { return false }
        return true
    }

    func testACustomEqualityRunsUntracked() {
        // R6.10
        let vm = ReactiveTestVM("equality")
        let gate = vm.state("gate", 1)
        let target = vm.state("target", 1) { a, b in
            _ = gate.read()
            return a == b
        }
        let effect = vm.effectFrame { target.set(2) }

        effect.start()
        XCTAssertEqual(effect.sources.map(\.name), [])
        XCTAssertEqual(gate.observerCount, 0)
        XCTAssertEqual(target.peek(), 2)
    }

    func testAWriteInsideAnEqualityThrowsTheWriteErrorAndTheEqualityStillDecides() throws {
        // R6.10, R16.7
        let vm = ReactiveTestVM("equality")
        let other = vm.state("other", 1)
        var refused: [Error] = []
        let writing = vm.state("writing", 1) { _, _ in
            do {
                try other.write(2)
            } catch {
                refused.append(error)
            }
            return true
        }
        let names = vm.names()

        // The equality says "equal", so the write is not accepted.
        XCTAssertFalse(try writing.write(2))
        XCTAssertEqual(writing.peek(), 1)
        XCTAssertEqual(other.peek(), 1)
        XCTAssertEqual(refused.count, 1)
        XCTAssertTrue(isWriteError(refused.first))
        XCTAssertEqual(names.take(), [])
    }

    func testAWriteInsideTheEqualityOfAPulledNodeFailsNoFrame() throws {
        // R6.10, R16.7: the equality of a node that a computed pulls runs inside
        // the computed's evaluation frame, in a context of its own.
        let vm = ReactiveTestVM("pulled")
        let s = vm.state("s", 1)
        let t = vm.state("t", 1)
        let other = vm.state("other", 1)
        var refused: [Error] = []
        let inner = ReactiveDerived(
            .computed, owner: vm, name: "inner",
            equality: ReactiveEquality { (a: Int, b: Int) in
                do {
                    try other.write(9)
                } catch {
                    refused.append(error)
                }
                return a == b
            }
        ) { _ in t.read() }
        let outer = vm.computed("outer") { s.read() + inner.read() }
        vm.activate()
        let names = vm.names()

        try Reactive.write([s.assign(2), t.assign(2)])
        // The settle evaluated outer to a value: its frame did not fail.
        XCTAssertNil(outer.error)
        XCTAssertEqual(outer.value, 4)
        XCTAssertEqual(names.take(), ["pulled.s", "pulled.t", "pulled.outer"])
        XCTAssertEqual(try outer.readThrowing(), 4)
        XCTAssertEqual(refused.count, 1)
        XCTAssertTrue(isWriteError(refused.first))
        XCTAssertEqual(other.peek(), 1)
    }

    func testAnEqualityThatReadsItsOwnNodeReadsThePreviousValue() throws {
        // R6.10: the node is clean, with its previous value, while its equality runs.
        let vm = ReactiveTestVM("selfeq")
        let s = vm.state("s", 1)
        var n: ReactiveDerived<Int>!
        var seen: [Int] = []
        let equals: (Int, Int) -> Bool = { a, b in
            seen.append(n.peek())
            return a == b
        }
        n = vm.computed("n", equals: equals) { s.read() }
        vm.activate()
        let names = vm.names()

        try s.write(2)
        XCTAssertEqual(seen, [1])
        XCTAssertEqual(n.peek(), 2)
        XCTAssertEqual(names.take(), ["selfeq.s", "selfeq.n"])
    }

    func testAnEqualityThatReadsADownstreamNodeRunsOnce() throws {
        // R6.10, R6.4: the downstream node is checked, not evaluated, inside the
        // equality, and the settle brings it up to date afterwards.
        let vm = ReactiveTestVM("downeq")
        let a = vm.state("a", 1)
        var after: ReactiveDerived<Int>!
        var seen: [Int] = []
        let equals: (Int, Int) -> Bool = { x, y in
            seen.append(after.peek())
            return x == y
        }
        let n = vm.computed("n", equals: equals) { a.read() }
        after = vm.computed("after") { n.read() + 1 }
        vm.activate()
        let names = vm.names()

        try a.write(2)
        XCTAssertEqual(seen, [2])
        XCTAssertEqual(after.peek(), 3)
        XCTAssertEqual(names.take(), ["downeq.a", "downeq.n", "downeq.after"])
    }

    func testAWriteInsideAnEvaluationFrameThrowsAppliesNothingAndFailsTheFrame() throws {
        // R6.2, R16.7 (prototype: errors, the write and predicate parts of the first
        // case), in both settings of the switch
        for development in [true, false] {
            Reactive.developmentDiagnostics = development
            let vm = ReactiveTestVM("writer")
            let n = vm.state("n", 1)
            let armed = vm.state("armed", false)
            let external = ReactiveVersion(.announcement, owner: vm, name: "external")
            var caught: [Error] = []
            let writes = vm.computed("writes") { () -> Int in
                guard armed.read() else { return 0 }
                do {
                    try n.write(5)
                } catch {
                    caught.append(error)
                }
                return 0
            }
            let bumps = vm.computed("bumps") { () -> Int in
                do {
                    try Reactive.bump([external])
                } catch {
                    caught.append(error)
                }
                return 0
            }
            // A frame that reads the failed node with a plain read gets its last
            // value and fails with its error.
            let reader = vm.computed("reader") { writes.read() + 1 }
            vm.activate()
            XCTAssertEqual(reader.peek(), 1)
            try armed.write(true)
            let names = vm.names()

            var writeError: ReactiveError?
            XCTAssertThrowsError(try writes.readThrowing()) { writeError = $0 as? ReactiveError }
            XCTAssertTrue(isWriteError(writeError))
            XCTAssertThrowsError(try reader.readThrowing()) {
                XCTAssertEqual($0 as? ReactiveError, writeError)
            }
            XCTAssertThrowsError(try bumps.readThrowing()) { XCTAssertTrue(self.isWriteError($0)) }
            XCTAssertTrue(caught.allSatisfy(isWriteError))
            XCTAssertEqual(n.peek(), 1)
            XCTAssertEqual(external.version, 0)
            XCTAssertEqual(names.take(), [])

            // A predicate frame that writes fails too, so its command reads false (phase 4).
            let command = vm.command()
            let predicate = command.evaluate { () -> Bool in
                (try? n.write(5)) != nil
            }
            guard case .failure(let failure) = predicate else {
                return XCTFail("the write fails the frame")
            }
            XCTAssertTrue(isWriteError(failure))
            XCTAssertEqual(n.peek(), 1)
        }
    }

    func testANodeInErrorStateIsEvaluatedAgainOnEachRead() throws {
        // R16.1: an error is never memoized.
        let vm = ReactiveTestVM("errors")
        let level = vm.state("level", 1)
        let other = vm.state("other", 0)
        var calls = 0
        let reading = vm.computed("reading") { () -> Int in
            calls += 1
            let value = level.read()
            if value < 0 { _ = try? other.write(value) }
            return value
        }
        vm.activate()
        let names = vm.names()

        try level.write(-1)
        XCTAssertEqual(names.take(), ["errors.level", "errors.reading"])
        calls = 0
        XCTAssertThrowsError(try reading.readThrowing())
        XCTAssertThrowsError(try reading.readThrowing())
        XCTAssertEqual(calls, 2)
        XCTAssertEqual(other.peek(), 0)
    }

    func testAFailedNodeIsEvaluatedAgainAtMostOncePerSettle() throws {
        // R3.9, R6.4: two readers in one settle do not evaluate it again.
        let vm = ReactiveTestVM("once")
        let level = vm.state("level", 1)
        let other = vm.state("other", 0)
        var calls = 0
        let failing = vm.computed("failing") { () -> Int in
            calls += 1
            let value = level.read()
            if value < 0 { _ = try? other.write(value) }
            return value
        }
        _ = vm.computed("first") { (try? failing.readThrowing()) ?? 0 }
        _ = vm.computed("second") { (try? failing.readThrowing()) ?? 0 }
        vm.activate()
        calls = 0

        try level.write(-1)
        XCTAssertEqual(calls, 1)
        XCTAssertTrue(isWriteError(failing.error))
    }

    func testTransitionsIntoOutOfAndBetweenErrorsAreAnnouncedOnceEach() throws {
        // R6.5, R16.1, R16.2 (prototype: errors). Level -1 fails with a write
        // error, level -2 with a cycle error.
        let vm = ReactiveTestVM("source")
        let level = vm.state("level", 1)
        let other = vm.state("other", 0)
        var reading: ReactiveDerived<Int>!
        reading = vm.computed("reading") { () -> Int in
            let value = level.read()
            if value == -1 { _ = try? other.write(value) }
            if value == -2 { _ = try? reading.readThrowing() }
            return value
        }
        _ = vm.computed("label") { (try? reading.readThrowing()).map { "ok \($0)" } ?? "fault" }
        vm.activate()
        let names = vm.names()

        try level.write(-1)
        XCTAssertEqual(names.take(), ["source.level", "source.reading", "source.label"])
        XCTAssertTrue(isWriteError(reading.error))

        // Another error is a change; the label stays "fault".
        try level.write(-2)
        XCTAssertEqual(names.take(), ["source.level", "source.reading"])
        guard case .cycle = reading.error else {
            return XCTFail("\(String(describing: reading.error))")
        }

        try level.write(3)
        XCTAssertEqual(names.take(), ["source.level", "source.reading", "source.label"])
        XCTAssertEqual(try reading.readThrowing(), 3)
    }

    func testABaselineThatFailsLeavesAnErrorNodeWithNoAnnouncement() throws {
        // R16.3
        let vm = ReactiveTestVM("baseline")
        let other = vm.state("other", 0)
        let names = vm.names()
        let failing = vm.computed("failing") { () -> Int in
            _ = try? other.write(1)
            return 0
        }

        vm.activate()
        XCTAssertTrue(isWriteError(failing.error))
        XCTAssertEqual(names.take(), [])
    }

    // Left out (prototype: errors): a lifecycle call inside a computed needs the
    // library operations of phase 3 (#2130), `member()` the members of phase 5,
    // a model assignment the library mutations of phase 3, and failing effect
    // runs and handlers the reactions of phase 6 (#2150); Swift closures cannot
    // throw. A predicate that reads false is in ReactiveCommandTests (phase 4).
}
