//
// The drain of the reactive graph core (R8.2, R9, R19.11, R19.13): the
// TypeScript drain cases, the producer-flush cases of #3022, and the Swift
// overflow report (§4.5) (#2120).
//
import Combine
import XCTest

@testable import VMx

private let overflowPrefix =
    "Reactive drain processed one entry more than 10000 times; cycle involving: "

final class ReactiveDrainTests: ReactiveTestCase {
    private func queuedAnnouncements(of owner: any ReactiveOwner) -> Int {
        ReactiveGraph.shared.withLock { $0.queuedAnnouncements(of: owner) }
    }

    private var queuedEntries: Int {
        ReactiveGraph.shared.withLock { $0.queuedEntries }
    }

    func testARunIsSkippedWhenNoNodeItReadHasANewerVersion() throws {
        // R9.2
        let vm = ReactiveTestVM("skip")
        let x = vm.state("x", 0)
        let y = vm.state("y", 0)
        var seen: [Int] = []
        var runs = 0
        let writesThenReads = vm.effectFrame {
            runs += 1
            let value = x.read()
            if value > 0 { y.set(value * 2) }
            seen.append(y.read())
        }
        writesThenReads.start()
        try x.write(1)
        // The run read its own write, so the run that the write queued is skipped.
        XCTAssertEqual(runs, 2)
        XCTAssertEqual(seen, [0, 2])

        // A reaction that read a value before its own write changed it runs again.
        let z = vm.state("z", 0)
        let w = vm.state("w", 0)
        var reads: [Int] = []
        let readsThenWrites = vm.effectFrame {
            let before = w.read()
            reads.append(before)
            let trigger = z.read()
            if trigger > 0 && before != trigger * 2 { w.set(trigger * 2) }
        }
        readsThenWrites.start()
        try z.write(1)
        XCTAssertEqual(reads, [0, 0, 2])
    }

    func testAWriteDuringTheDrainAppendsItsEntriesAndDeliveryNeverRecurses() throws {
        // R9.3, R8.2 (prototype: settle)
        let vm = ReactiveTestVM("chain")
        let n = vm.state("n", 0)
        let next = vm.computed("next") { n.read() + 1 }
        vm.activate()
        var order: [String] = []
        var depth = 0
        var deepest = 0
        let observer = vm.onLocal { name in
            depth += 1
            deepest = max(deepest, depth)
            order.append("\(name)=\(name == "n" ? n.peek() : next.peek())")
            if name == "n" && n.peek() < 5 { n.set(n.peek() + 1) }
            depth -= 1
        }

        try n.write(1)
        XCTAssertEqual(
            order,
            ["n=1", "next=3", "n=2", "next=4", "n=3", "next=5", "n=4", "next=6", "n=5", "next=6"])
        XCTAssertEqual(deepest, 1)
        // The outermost write returned with an empty queue.
        XCTAssertEqual(queuedEntries, 0)
        observer.cancel()
    }

    /// A view-model whose observer writes `count` again on each of its
    /// announcements, until `limit`, and eleven other nodes on every second
    /// one. The other nodes are created first, and are delivered first, so
    /// neither creation order nor first delivery matches the repeat counts.
    private func runaway(
        _ vm: ReactiveTestVM, limit: Int
    ) -> (ReactiveSource<Int>, [ReactiveSource<Int>], AnyCancellable) {
        let others = (0..<11).map { vm.state("s\($0)", 0) }
        let count = vm.state("count", 0)
        let observer = vm.onLocal { name in
            let next = count.peek() + 1
            guard name == "count", next <= limit else { return }
            var writes = [count.assign(next)]
            if next % 2 == 0 { writes += others.map { $0.assign(next) } }
            _ = try? Reactive.write(writes)
        }
        return (count, others, observer)
    }

    func testOverTheBoundTheDrainReportsTheMostRepeatedEntriesOnceAndAbandonsTheQueue() throws {
        // R9.6, §4.5
        Reactive.developmentDiagnostics = true
        let vm = ReactiveTestVM("runaway")
        let (count, others, observer) = runaway(vm, limit: .max)

        try Reactive.write(others.map { $0.assign(1) } + [count.assign(1)])
        XCTAssertEqual(overflows.all.count, 1, "reported once")
        let report = try XCTUnwrap(overflows.all.first)
        XCTAssertEqual(report.limit, 10_000)
        XCTAssertEqual(report.messageTypes.count, 10, "at most ten entries")
        // The most repeated entry comes first, although it was created and
        // first delivered last; ties keep their first-delivery order.
        XCTAssertEqual(report.messageTypes[0], "ReactiveTestVM(runaway).count x10001")
        XCTAssertEqual(report.messageTypes[1], "ReactiveTestVM(runaway).s0 x5001")
        XCTAssertEqual(report.messageTypes[9], "ReactiveTestVM(runaway).s8 x5001")
        XCTAssertTrue(ReactiveError(overflow: report).description.hasPrefix(overflowPrefix))
        // The rest of the queue was abandoned, and the per-owner count is back to zero.
        XCTAssertEqual(queuedAnnouncements(of: vm), 0)
        XCTAssertEqual(queuedEntries, 0)

        // The graph still works.
        observer.cancel()
        let names = vm.names()
        try count.write(0)
        XCTAssertEqual(names.take(), ["runaway.count"])
        XCTAssertEqual(overflows.all.count, 1)
    }

    func testAnEffectThatWritesWhatItReadsOverflowsAndTheReportNamesTheEffect() throws {
        // R9.6, R16.9 (prototype: errors, with a graph-level effect)
        Reactive.developmentDiagnostics = true
        let vm = ReactiveTestVM("runaway")
        let go = vm.state("go", false)
        let count = vm.state("count", 0)
        let effect = vm.effectFrame {
            if go.read() { count.set(count.read() + 1) }
        }
        effect.start()

        try go.write(true)
        let report = try XCTUnwrap(overflows.all.first)
        XCTAssertEqual(overflows.all.count, 1)
        XCTAssertEqual(
            report.messageTypes.first, "ReactiveTestVM(runaway):effect#\(effect.index) x10001")
        // The rest of the queue was abandoned; the graph still works.
        let before = count.peek()
        try go.write(false)
        XCTAssertEqual(count.peek(), before)
    }

    func testWithTheOverrideOffAnEntryThatRepeats12000TimesCompletesAndNothingIsReported() throws {
        // R9.6, R19.13
        Reactive.developmentDiagnostics = false
        let vm = ReactiveTestVM("bounded")
        let (count, _, observer) = runaway(vm, limit: 12_000)

        try count.write(1)
        XCTAssertEqual(count.peek(), 12_000)
        XCTAssertEqual(overflows.all.count, 0)
        observer.cancel()
    }

    func testWithTheOverrideOnAWriteThatQueues10500DistinctAnnouncementsDeliversAllOfThem() throws {
        // R9.6, R19.13: the bound counts repetitions of one entry, not deliveries.
        Reactive.developmentDiagnostics = true
        let vm = ReactiveTestVM("wide")
        let nodes = (0..<10_500).map { vm.state("s\($0)", 0) }
        var delivered = 0
        let observer = vm.onLocal { _ in delivered += 1 }

        XCTAssertTrue(try Reactive.write(nodes.map { $0.assign(1) }))
        XCTAssertEqual(delivered, 10_500)
        XCTAssertEqual(overflows.all.count, 0)
        observer.cancel()
    }

    func testAFanOutToManyOwnersWithOneLabelAndOneNameIsDeliveredInFull() throws {
        // R9.6 (#3022): the bound counts by entry identity, not by its name.
        Reactive.developmentDiagnostics = true
        var delivered = 0
        let gates = (0...10_000).map { _ in ReactiveTestGate("Row(row)") { _ in delivered += 1 } }
        let nodes = gates.map { ReactiveSource(owner: $0, name: "s", initial: 0) }

        // Nodes hold their owners weakly, so the owners must outlive the write.
        try withExtendedLifetime(gates) {
            XCTAssertTrue(try Reactive.write(nodes.map { $0.assign(1) }))
            XCTAssertEqual(delivered, 10_001)
            XCTAssertEqual(overflows.all.count, 0)
        }
    }

    func testTheBoundFollowsTheBoundOwnerAndAReentrantWriteOfAnotherOwnerKeepsIt() throws {
        // R19.11, R9.6: the override is nil, so each owner's switch decides.
        let quiet = ReactiveTestVM("quiet", developmentDiagnostics: false)
        let loud = ReactiveTestVM("loud", developmentDiagnostics: true)
        let start = quiet.state("start", false)
        let count = loud.state("count", 0)
        let loop = loud.onLocal { name in
            let current = count.peek()
            if name == "count" && current < 12_000 { count.set(current + 1) }
        }
        let trigger = quiet.onLocal { name in
            if name == "start" { count.set(1) }
        }

        // The quiet owner's write starts the drain; the loud owner's writes in it
        // keep the quiet owner as the bound owner.
        try start.write(true)
        XCTAssertEqual(count.peek(), 12_000)
        XCTAssertEqual(overflows.all.count, 0)

        // A drain that the loud owner starts reports the overflow.
        try count.write(0)
        XCTAssertEqual(overflows.all.count, 1)
        XCTAssertEqual(overflows.all.first?.messageTypes, ["ReactiveTestVM(loud).count x10001"])
        loop.cancel()
        trigger.cancel()
    }

    func testTheFirstNodeThatAChangeScopeCommitsNamesTheBoundOwner() throws {
        // R19.11: the owner of the first node that the scope commits is the
        // bound owner, also when another owner's node commits after it.
        let quiet = ReactiveTestVM("quiet", developmentDiagnostics: false)
        let loud = ReactiveTestVM("loud", developmentDiagnostics: true)
        let start = quiet.state("start", false)
        let count = loud.state("count", 0)
        let loop = loud.onLocal { name in
            let current = count.peek()
            if name == "count" && current < 12_000 { count.set(current + 1) }
        }

        try Reactive.change {
            try start.write(true)
            try count.write(1)
        }
        XCTAssertEqual(count.peek(), 12_000)
        XCTAssertEqual(overflows.all.count, 0)
        loop.cancel()
    }

    func testADrainStartedByANodeWithNoOwnerFollowsTheDebugDefault() throws {
        // R19.11, R19.13: the effect's owner has the switch off, so a bound that
        // followed the owner of a delivered entry instead would report nothing.
        let vm = ReactiveTestVM("ownerless", developmentDiagnostics: false)
        let go = ReactiveSource(owner: nil, name: "go", initial: false)
        let n = ReactiveSource(owner: nil, name: "n", initial: 0)
        let effect = vm.effectFrame {
            if go.read() && n.read() < 12_000 { n.set(n.read() + 1) }
        }
        effect.start()

        try go.write(true)
        #if DEBUG
            XCTAssertEqual(overflows.all.count, 1)
        #else
            XCTAssertEqual(overflows.all.count, 0)
            XCTAssertEqual(n.peek(), 12_000)
        #endif
    }

    /// Each delivery of `p1` writes `p1` again; the `q1` observer flushes `p`,
    /// so the loop runs inside one producer flush.
    private func flushLoop(_ diagnostics: Bool) throws -> Int {
        Reactive.developmentDiagnostics = diagnostics
        let q = ReactiveTestVM("q")
        let p = ReactiveTestVM("p")
        let q1 = q.state("q1", 0)
        let p1 = p.state("p1", 0)
        let flush = q.onLocal { name in
            if name == "q1" { ReactiveDrain.flushProducer(p) }
        }
        let loop = p.onLocal { name in
            let current = p1.peek()
            if name == "p1" && current < 12_000 { p1.set(current + 1) }
        }
        try Reactive.write([q1.assign(1), p1.assign(1)])
        flush.cancel()
        loop.cancel()
        return p1.peek()
    }

    func testAProducerFlushCountsItsDeliveriesTowardTheDevelopmentBound() throws {
        // R9.6, R9.8 (#3022)
        _ = try flushLoop(true)
        XCTAssertEqual(overflows.all.count, 1)
        XCTAssertEqual(
            overflows.all.first.map { ReactiveError(overflow: $0).description },
            overflowPrefix + "ReactiveTestVM(p).p1 x10001")

        XCTAssertEqual(try flushLoop(false), 12_000)
        XCTAssertEqual(overflows.all.count, 1)
    }

    func testAProducerFlushDeliversUpToTheOwnersLastAnnouncementAndLeavesRaisesAndRuns() throws {
        // R9.8
        let events = ReactiveLog<String>()
        let q = ReactiveTestVM("q")
        let p = ReactiveTestVM("p")
        let r = ReactiveTestVM("r")
        let q1 = q.state("q1", 1)
        let p1 = p.state("p1", 1)
        let p3 = p.state("p3", 0)
        let r1 = r.state("r1", 0)
        _ = p.computed("p2") { p1.read() + 1 }
        p.activate()
        let command = q.command { events.append("raise") }
        XCTAssertEqual(try command.evaluate { q1.read() > 0 }.get(), true)
        let effect = p.effectFrame {
            _ = p1.read()
            events.append("effect")
        }
        effect.start()
        _ = events.take()
        events.keep(
            q.onLocal { name in
                events.append("Q:\(name)")
                guard name == "q1" else { return }
                ReactiveDrain.flushProducer(p)
                events.append("sent")
            })
        // An announcement of `p` that an observer queues during the flush is
        // delivered too; one of `r` queued after `p`'s last one waits for the send.
        events.keep(
            p.onLocal { name in
                events.append("P:\(name)")
                if name == "p1" { p3.set(1) }
                if name == "p2" { r1.set(1) }
            })
        events.keep(r.onLocal { events.append("R:\($0)") })

        try Reactive.write([q1.assign(2), p1.assign(2)])
        XCTAssertEqual(
            events.take(), ["Q:q1", "P:p1", "P:p2", "P:p3", "sent", "raise", "effect", "R:r1"])
    }

    func testAProducerFlushDeliversOtherOwnersAnnouncementsQueuedBeforeTheOwnersLastOne() throws {
        // R9.8: the flush delivers the queue up to the owner's last announcement.
        let events = ReactiveLog<String>()
        let q = ReactiveTestVM("q")
        let r = ReactiveTestVM("r")
        let p = ReactiveTestVM("p")
        let q1 = q.state("q1", 0)
        let r1 = r.state("r1", 0)
        let p1 = p.state("p1", 0)
        events.keep(
            q.onLocal { name in
                events.append("Q:\(name)")
                ReactiveDrain.flushProducer(p)
                events.append("sent")
            })
        events.keep(p.onLocal { events.append("P:\($0)") })
        events.keep(r.onLocal { events.append("R:\($0)") })

        try Reactive.write([q1.assign(1), r1.assign(1), p1.assign(1)])
        XCTAssertEqual(events.take(), ["Q:q1", "R:r1", "P:p1", "sent"])
    }

    func testAProducerFlushDeliversUntracked() throws {
        // R5.8, R9.8: a flush inside a reaction's run records nothing into it.
        let q = ReactiveTestVM("q")
        let p = ReactiveTestVM("p")
        let trigger = q.state("trigger", 0)
        let p1 = p.state("p1", 0)
        let seen = p.state("seen", 0)
        let observer = p.onLocal { _ in _ = seen.read() }
        let effect = q.effectFrame {
            guard trigger.read() > 0 else { return }
            p1.set(trigger.read())
            ReactiveDrain.flushProducer(p)
        }
        effect.start()

        try trigger.write(1)
        XCTAssertEqual(p1.peek(), 1)
        XCTAssertEqual(effect.sources.map(\.name), ["trigger"])
        XCTAssertEqual(seen.observerCount, 0)
        observer.cancel()
    }

    func testProducerFlushesNestAtMost32Deep() throws {
        // R9.8
        let q = ReactiveTestVM("q")
        let p = ReactiveTestVM("p")
        let q1 = q.state("q1", 0)
        let nodes = (0..<40).map { p.state("s\($0)", 0) }
        var active = 0
        var deepest = 0
        var delivered: [String] = []
        let flush = {
            active += 1
            ReactiveDrain.flushProducer(p)
            active -= 1
        }
        let qObserver = q.onLocal { _ in flush() }
        let pObserver = p.onLocal { name in
            deepest = max(deepest, active)
            delivered.append(name)
            flush()
        }

        try Reactive.write([q1.assign(1)] + nodes.map { $0.assign(1) })
        XCTAssertEqual(deepest, 32)
        XCTAssertEqual(delivered, (0..<40).map { "s\($0)" })
        qObserver.cancel()
        pObserver.cancel()
    }

    func testAProducerFlushForAnOwnerWithNothingQueuedDeliversNothingAndLeavesTheQueue() throws {
        // R9.8
        let events = ReactiveLog<String>()
        let q = ReactiveTestVM("q")
        let p = ReactiveTestVM("p")
        let r = ReactiveTestVM("r")
        let q1 = q.state("q1", 0)
        let r1 = r.state("r1", 0)
        let command = p.command { events.append("raise") }
        _ = command.evaluate { q1.read() }
        var counts: [Int] = []
        events.keep(
            q.onLocal { _ in
                counts += [self.queuedAnnouncements(of: p), self.queuedEntries]
                ReactiveDrain.flushProducer(p)
                counts += [self.queuedAnnouncements(of: p), self.queuedEntries]
                events.append("sent")
            })
        events.keep(r.onLocal { events.append("R:\($0)") })

        ReactiveDrain.flushProducer(p)
        // The raise of `p`'s command and the announcement of `r` keep their places.
        try Reactive.write([q1.assign(1), r1.assign(1)])
        XCTAssertEqual(counts, [0, 2, 0, 2])
        XCTAssertEqual(events.take(), ["sent", "R:r1", "raise"])
    }

    func testOneQueueDeliversAnnounceRunAndRaiseEntriesInFIFOOrder() {
        // R9.1, R9.2
        var order: [String] = []
        let gate = ReactiveTestGate("Gate(queue)") { order.append($0) }
        let node = ReactiveSource(owner: gate, name: "announce", initial: 0)
        let run = ReactiveReactionFrame(owner: gate, kind: "effect") { order.append("run") }
        let raise = ReactiveCommandFrame(owner: gate) { order.append("raise") }
        let announce = ReactiveEntry(kind: .announce, owner: gate, identity: node) {
            gate.announce(node.name)
        }

        ReactiveDrain.enqueue([announce] + [run.affected(), raise.affected()].compactMap { $0 })
        XCTAssertEqual(queuedAnnouncements(of: gate), 1)
        ReactiveDrain.drain()
        XCTAssertEqual(order, ["announce", "run", "raise"])
    }

    func testTheQueuedEntriesOfAnOwnerThatPublishedDisposedAreDropped() throws {
        // R9.2, R9.5, R6.2
        // The drop of the graph core: with native tracking on, the disposal
        // first flushes `b` (R9.5), which ReactiveProducerOrderTests covers.
        let savedNativeTracking = Reactive.nativeTracking
        Reactive.nativeTracking = false
        defer { Reactive.nativeTracking = savedNativeTracking }
        let vm = ReactiveTestVM("gone")
        let a = vm.state("a", 0)
        let b = vm.state("b", 0)
        let names = vm.names()
        let observer = vm.onLocal { name in
            if name == "a" { vm.dispose() }
        }

        try Reactive.write([a.assign(1), b.assign(1)])
        XCTAssertEqual(names.take(), ["gone.a"])
        XCTAssertEqual(queuedAnnouncements(of: vm), 0)
        // A later write is ignored without an error.
        XCTAssertFalse(try b.write(2))
        XCTAssertEqual(b.peek(), 1)
        observer.cancel()

        // An entry that was queued before the disposal is dropped too.
        var announced: [String] = []
        let gate = ReactiveTestGate("Gate(gone)") { announced.append($0) }
        let node = ReactiveSource(owner: gate, name: "queued", initial: 0)
        ReactiveDrain.enqueue([
            ReactiveEntry(kind: .announce, owner: gate, identity: node) { gate.announce("queued") }
        ])
        gate.hasPublishedDisposed = true
        ReactiveDrain.drain()
        XCTAssertEqual(announced, [])
        XCTAssertEqual(queuedAnnouncements(of: gate), 0)
    }
}
