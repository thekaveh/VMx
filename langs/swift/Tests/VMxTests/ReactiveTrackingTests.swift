//
// Tracking of the reactive graph core (R5.1 to R5.6, R18.7): the prototype's
// `tracking` cases at graph level and the TypeScript tracking cases (#2120).
//
import XCTest

@testable import VMx

/// A value that another thread writes before the waiting thread reads it.
private final class ThreadResult {
    var value = 0
}

final class ReactiveTrackingTests: ReactiveTestCase {
    func testEachRunReplacesTheDependencySetAndRecordsTheVersionsItRead() throws {
        // R5.1, R5.2
        let vm = ReactiveTestVM("frame")
        let flag = vm.state("flag", true)
        let a = vm.state("a", 1)
        let b = vm.state("b", 2)
        var seen: [Int] = []
        let effect = vm.effectFrame { seen.append(flag.read() ? a.read() : b.read()) }

        effect.start()
        XCTAssertEqual(effect.sources.map(\.name), ["flag", "a"])
        XCTAssertEqual(effect.sourceVersions, [flag.version, a.version])

        try flag.write(false)
        XCTAssertEqual(seen, [1, 2])
        XCTAssertEqual(effect.sources.map(\.name), ["flag", "b"])
        XCTAssertEqual(a.observerCount, 0)
        XCTAssertEqual(b.observerCount, 1)
    }

    func testACallbackOptionAndASiblingStateBelongToTheRunningFrame() {
        // R5.3
        let owner = ReactiveTestVM("owner")
        let sibling = ReactiveTestVM("sibling")
        let label = owner.state("label", "a")
        let value = sibling.state("value", 1)
        let option: () -> String = { label.read() }
        var seen: [String] = []
        let effect = owner.effectFrame { seen.append("\(option())/\(value.read())") }

        effect.start()
        XCTAssertEqual(effect.sources.map(\.name), ["label", "value"])
        XCTAssertEqual(seen, ["a/1"])
    }

    func testAReadOfAnActivatedComputedRecordsOneEdgeToTheComputedWithTheVersionItRead() throws {
        // R5.4
        let vm = ReactiveTestVM("computed")
        let x = vm.state("x", 1)
        let double = vm.computed("double") { x.read() * 2 }
        vm.activate()
        var seen: [Int] = []
        let effect = vm.effectFrame { seen.append(double.read()) }

        effect.start()
        XCTAssertEqual(effect.sources.map(\.name), ["double"])
        XCTAssertEqual(effect.sourceVersions, [double.version])

        try x.write(2)
        XCTAssertEqual(seen, [2, 4])
    }

    func testUntrackedPeekAndReadsOutsideEveryFrameRecordNoEdge() {
        // R5.5
        let vm = ReactiveTestVM("untracked")
        let a = vm.state("a", 1)
        let b = vm.state("b", 2)
        let c = vm.computed("c") { a.read() + 1 }
        XCTAssertEqual(a.read(), 1)
        XCTAssertEqual(c.read(), 2)
        XCTAssertEqual(a.observerCount, 1, "only the computed reads `a`")
        XCTAssertEqual(c.observerCount, 0)

        var seen: [Int] = []
        let effect = vm.effectFrame {
            seen.append(Reactive.untracked { a.read() })
            seen.append(b.peek())
            seen.append(c.peek())
        }
        effect.start()
        XCTAssertEqual(effect.sources.map(\.name), [])
        XCTAssertEqual(seen, [1, 2, 2])
        XCTAssertEqual(b.observerCount, 0)
        XCTAssertEqual(c.observerCount, 0)
    }

    func testANodeNeverDependsOnItself() {
        // R5.5, R16.8: a memo that reads itself records no edge to itself.
        let vm = ReactiveTestVM("self")
        var own: ReactiveDerived<Int>!
        own = vm.memoNode { (_: Int?) in ((try? own.readThrowing()) ?? 0) + 1 }

        XCTAssertThrowsError(try own.readThrowing())
        XCTAssertEqual(own.sources.map(\.name), ["memo:invalidate"])
        XCTAssertEqual(own.observerCount, 0)
    }

    func testACallbackOptionAndAComputedOfAnotherViewModelAreTransparent() throws {
        // R5.3, R5.4 (prototype: tracking, at graph level)
        let hub = MessageHub()
        let owner = ReactiveTestVM("owner", hub: hub)
        let child = ReactiveTestVM("child", hub: hub)
        let mode = owner.state("mode", "light")
        let page = ReactiveSource(.signal, owner: owner, name: "page", initial: "home")
        let pageOption: () -> String = { page.read() }
        let label = child.computed("label") { pageOption().uppercased() }
        let summary = owner.computed("summary") { "\(label.read())/\(mode.read())" }
        child.activate()
        owner.activate()
        let names = owner.names()

        try page.write("settings")
        XCTAssertEqual(names.take(), ["child.label", "owner.summary"])
        XCTAssertEqual(summary.peek(), "SETTINGS/light")
        // The owner's computed depends on the other computed, not on the signal behind it.
        XCTAssertEqual(summary.sources.map(\.name), ["summary:invalidate", "label", "mode"])
    }

    func testTheStateOfASiblingViewModelIsTracked() throws {
        // R5.3 (prototype: tracking)
        let hub = MessageHub()
        let owner = ReactiveTestVM("owner", hub: hub)
        let sibling = ReactiveTestVM("sibling", hub: hub)
        let mode = owner.state("mode", "light")
        _ = sibling.computed("echo") { mode.read().uppercased() }
        sibling.activate()
        let names = owner.names()

        try mode.write("dark")
        XCTAssertEqual(names.take(), ["owner.mode", "sibling.echo"])
    }

    func testComputedsThatReadThroughUntrackedAndPeekRecordNothing() throws {
        // R5.5 (prototype: tracking)
        let hub = MessageHub()
        let owner = ReactiveTestVM("owner", hub: hub)
        let child = ReactiveTestVM("child", hub: hub)
        let mode = owner.state("mode", "light")
        let page = ReactiveSource(.signal, owner: owner, name: "page", initial: "home")
        let label = child.computed("label") { page.read().uppercased() }
        _ = owner.computed("summary") { "\(label.read())/\(mode.read())" }
        let peeked = owner.computed("peeked") { page.peek() }
        let hidden = owner.computed("hidden") { Reactive.untracked { mode.read() } }
        child.activate()
        owner.activate()
        let names = owner.names()

        try mode.write("dark")
        try page.write("about")
        XCTAssertEqual(
            names.take(), ["owner.mode", "owner.summary", "child.label", "owner.summary"])
        XCTAssertEqual(peeked.peek(), "home")
        XCTAssertEqual(hidden.peek(), "light")
    }

    /// A store outside the graph, and a view-model whose computed and memo read it.
    private func bookmark(_ hub: MessageHub) -> (
        ReactiveTestVM, ReactiveLog<String>, ReactiveDerived<Bool>, ReactiveDerived<String>
    ) {
        let vm = ReactiveTestVM("bookmark", hub: hub)
        let store = ReactiveLog<String>()
        let marked = vm.computed("marked") { store.items.contains("a") }
        let upper = vm.memoNode { (_: String?) in store.items.joined(separator: ",").uppercased() }
        _ = vm.computed("memoText") { upper.read() }
        return (vm, store, marked, upper)
    }

    func testMemoInvalidateReEvaluatesTheMemoAndItsDependents() throws {
        // R6.1, R3.11 (prototype: tracking)
        let hub = MessageHub()
        let (vm, store, _, upper) = bookmark(hub)
        vm.activate()
        let names = vm.names()

        store.append("b")
        try vm.invalidate(upper)
        XCTAssertEqual(names.take(), ["bookmark.memoText"])
        XCTAssertEqual(upper.peek(), "B")
    }

    func testInvalidateReachesTheReadersOfAComputedOfAViewModelThatIsNotActivated() throws {
        // R6.1, R6.4, R4.5 (prototype: tracking)
        let hub = MessageHub()
        let (bookmarkVM, store, marked, _) = bookmark(hub)
        let reader = ReactiveTestVM("reader", hub: hub)
        _ = reader.computed("text") { marked.read() ? "marked" : "free" }
        reader.activate()
        let names = reader.names()

        store.append("a")
        try bookmarkVM.invalidate(marked)
        XCTAssertEqual(names.take(), ["reader.text"])
    }

    func testReadsAfterDisposalReturnTheLastValueRecordNoEdgeAndWritesAreIgnored() throws {
        // R5.6, R6.2
        let vm = ReactiveTestVM("disposed")
        let x = vm.state("x", 1)
        let doubled = vm.computed("doubled") { x.read() * 2 }
        var calls = 0
        let never = vm.memoNode { (_: Int?) -> Int in
            calls += 1
            return x.read() + 1
        }
        vm.activate()
        XCTAssertEqual(doubled.peek(), 2)

        vm.dispose()
        XCTAssertEqual(vm.status, .disposed)
        // A write to a node of a disposed owner is ignored without an error.
        XCTAssertFalse(try x.write(5))
        XCTAssertEqual(x.peek(), 1)

        let reader = ReactiveTestVM("reader")
        var seen: [[Int]] = []
        let effect = reader.effectFrame { seen.append([doubled.read(), x.read(), never.read()]) }
        effect.start()
        XCTAssertEqual(seen, [[2, 1, 2]])
        XCTAssertEqual(effect.sources.map(\.name), [])
        XCTAssertEqual(doubled.observerCount, 0)

        // A memo that was never evaluated calls its function on each read, without memoizing.
        XCTAssertEqual(never.peek(), 2)
        XCTAssertEqual(calls, 2)
        XCTAssertNil(never.value)
    }

    func testAReadOfANeverEvaluatedNodeOfADisposedOwnerDuringItsOwnCallIsACycle() {
        // R5.6, R16.8: also when the function catches the error.
        let vm = ReactiveTestVM("gone")
        var own: ReactiveDerived<Int>!
        own = vm.memoNode { (_: Int?) in ((try? own.readThrowing()) ?? -1) + 1 }
        vm.dispose()

        XCTAssertThrowsError(try own.readThrowing()) { error in
            XCTAssertEqual(
                error as? ReactiveError,
                .cycle("ReactiveTestVM(gone).memo was read during its own evaluation"))
        }
    }

    func testAThreadStartedInsideAFrameRecordsNothingIntoIt() {
        // R18.7: frames are per thread.
        let vm = ReactiveTestVM("threads")
        let x = vm.state("x", 1)
        let y = vm.state("y", 2)
        let sum = vm.computed("sum") { () -> Int in
            let box = ThreadResult()
            let done = DispatchSemaphore(value: 0)
            Thread {
                box.value = x.read()
                done.signal()
            }.start()
            done.wait()
            return box.value + y.read()
        }
        vm.activate()

        XCTAssertEqual(sum.peek(), 3)
        XCTAssertEqual(sum.sources.map(\.name), ["sum:invalidate", "y"])
        XCTAssertEqual(x.observerCount, 0)
    }
}
