//
// The threading of the reactive drain (phase 9, #2164): one drain per process
// (R18.1), foreign writes, sends and scopes with their refused waits (R18.2,
// R18.8), no lock around user code (R18.3), foreign reads (R18.4), deliveries
// on the drainer (R18.5) and frames per thread (R18.7). The lifecycle and the
// other library classes are in ReactiveThreadingLibraryTests.swift. Every wait
// is bounded, so a regression fails instead of hanging the suite.
//
import Combine
import XCTest

@testable import VMx

/// `b` is `a + 1`; `c` is a state that nothing derives from.
private final class Sum: ComponentVM {
    @Observed var a = 0
    @Observed var c = 0
    @Computed(\Sum.bValue) var b: Int

    private var bValue: Int { a + 1 }

    init(_ name: String = "v", hub: MessageHubProtocol = MessageHub()) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    var bNode: ReactiveDerived<Int> {
        _reactiveComputeds[0].node as! ReactiveDerived<Int>
    }
}

/// Computeds whose getters a test replaces.
private final class Scripted: ComponentVM {
    @Observed var trigger = 0
    @Observed var other = 10
    @Computed(\Scripted.firstValue) var first: Int
    @Computed(\Scripted.secondValue) var second: Int
    var onFirst: () -> Void = {}

    private var firstValue: Int {
        let value = trigger
        onFirst()
        return value
    }
    private var secondValue: Int { trigger + other }

    init(_ name: String = "s", hub: MessageHubProtocol = MessageHub()) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }
}

final class ReactiveThreadingTests: ReactiveThreadingTestCase {
    private var graph: ReactiveGraph { ReactiveGraph.shared }

    private func activated(_ name: String = "v", hub: MessageHubProtocol = MessageHub()) -> Sum {
        let vm = keep(Sum(name, hub: hub))
        Reactive.activate(vm)
        return vm
    }

    // ── Writes (R18.1, R18.2) ───────────────────────────────────────────

    func testTwoWritersAnnounceEveryWriteAndNoTwoObserverCallsOverlap() {
        // R18.1, R18.2, R9.4
        let vm = activated()
        let lock = NSLock()
        var running = 0
        var overlaps = 0
        var counts: [String: Int] = [:]
        let observe: (String) -> Void = { name in
            lock.withLock {
                running += 1
                if running > 1 { overlaps += 1 }
                counts[name, default: 0] += 1
            }
            // A second thread sometimes gets the chance to run into this call.
            if name == "a", vm.a % 64 == 0 { sched_yield() }
            lock.withLock { running -= 1 }
        }
        let subscription = vm.propertyChanged.sink(receiveValue: observe)

        let up = ReactiveWorker().start { for n in 1...10_000 { vm.a = n } }
        let down = ReactiveWorker().start { for n in 1...10_000 { vm.a = -n } }
        up.finish("the first writer")
        down.finish("the second writer")

        XCTAssertEqual(counts, ["a": 20_000, "b": 20_000])
        XCTAssertEqual(overlaps, 0)
        XCTAssertEqual(vm.b, vm.a + 1)
        withExtendedLifetime(subscription) {}
    }

    func testARefusedWriteCommitsAtOnceAndTheDrainerAnnouncesIt() {
        // R18.2, R18.4, R18.5, R6.3
        let hub = MessageHub()
        let vm = activated(hub: hub)
        let log = ReactiveThreadLog()
        let block = SharedValue<() -> Void>({})
        log.record(hub) { text in
            guard text == "v.b", vm.a == 1 else { return }
            block.value()
            log.append("the observer returns")
        }
        let read = SharedValue(0)

        let threads = besideBlockedDrainer(
            write: {
                block.value = $0
                vm.a = 1
            },
            beside: {
                vm.a = 5
                log.append("the write returned")
                // Before the drainer goes on, the write is committed for all.
                ReactiveWorker().start { read.value = vm.b }.finish("the reader")
            })

        XCTAssertEqual(decisions.decisions(of: threads.refused), [false])
        XCTAssertEqual(read.value, 6)
        XCTAssertEqual(
            log.items,
            ["v.a", "v.b", "the write returned", "the observer returns", "v.a", "v.b"])
        XCTAssertEqual(log.threads(of: "v.a"), [threads.drainer])
        XCTAssertEqual(log.threads(of: "v.b"), [threads.drainer])
        XCTAssertEqual(vm.b, 6)
    }

    func testAWriteWaitsUntilTheOpenChangeScopeOfAnotherThreadExits() {
        // R18.1, R7.2
        let hub = MessageHub()
        let vm = activated(hub: hub)
        let log = ReactiveThreadLog()
        log.record(hub) { text in if text == "v.b" { log.append("b is \(vm.b)") } }
        let isOpen = ReactiveLatch()
        let writer = ReactiveWorker()

        let scope = ReactiveWorker().start { [self] in
            try! vm.change {
                vm.a = 1
                isOpen.open()
                decisions.awaitWait(of: writer, "the write's wait")
                log.append("the scope exits")
            }
        }
        isOpen.wait("the open scope")
        writer.start { vm.a = 2 }
        writer.finish("the writer")
        scope.finish("the scope")

        XCTAssertEqual(
            log.items,
            ["the scope exits", "v.a", "v.b", "b is 2", "v.a", "v.b", "b is 3"])
        XCTAssertEqual(log.threads(of: "b is 2"), [scope.id])
        XCTAssertEqual(log.threads(of: "b is 3"), [writer.id])
    }

    func testARefusedChangeScopeCommitsEachWriteAndRequestsOneSettleAtItsExit() {
        // R18.2 (a refused scope entry), R9.2
        let hub = MessageHub()
        let vm = activated(hub: hub)
        let first = activated("w", hub: hub)
        let log = ReactiveThreadLog()
        let block = SharedValue<() -> Void>({})
        log.record(hub) { text in if text == "w.a" { block.value() } }
        let seen = SharedValue<[Int]>([])

        let threads = besideBlockedDrainer(
            write: {
                block.value = $0
                try! first.change {
                    first.a = 1
                    first.c = 1
                }
            },
            beside: { [self] in
                try! vm.change {
                    vm.a = 2
                    ReactiveWorker().start { seen.value = [vm.a, vm.b] }.finish("the reader")
                    XCTAssertEqual(graph.withLock { $0.settleRequests }, 0)
                    vm.c = 3
                    try! vm.change { vm.a = 4 }
                    XCTAssertEqual(graph.withLock { $0.settleRequests }, 0)
                }
                XCTAssertEqual(graph.withLock { $0.settleRequests }, 1)
                log.append("the scope returned")
            })

        XCTAssertEqual(decisions.decisions(of: threads.refused), [false], "only the entry waits")
        XCTAssertEqual(seen.value, [2, 3])
        XCTAssertEqual(
            log.items, ["w.a", "the scope returned", "w.c", "w.b", "v.a", "v.c", "v.b"])
        for text in ["v.a", "v.b", "v.c"] {
            XCTAssertEqual(log.threads(of: text), [threads.drainer])
        }
        XCTAssertEqual(vm.b, 5)
    }

    func testAWriteDuringAnEvaluationOfTheDrainerIsNotLost() {
        // R18.2: the getter read the old value; the node is evaluated again.
        let hub = MessageHub()
        let vm = keep(Scripted(hub: hub))
        Reactive.activate(vm)
        let log = ReactiveThreadLog()
        log.record(hub)
        let gateHub = MessageHub()
        let inBatch = ReactiveLatch()
        let drainer = ReactiveWorker()
        let writer = ReactiveWorker()
        vm.onFirst = {
            guard vm.trigger == 1 else { return }
            vm.onFirst = {}
            Reactive.untracked { gateHub.send(gateMessage(gateHub)) }
        }
        writer.start { [self] in
            try! gateHub.batch {
                inBatch.open()
                decisions.awaitWait(of: drainer, "the getter's wait")
                vm.trigger = 7
            }
        }
        inBatch.wait("the hub transaction")
        drainer.start { vm.trigger = 1 }
        writer.finish("the writer")
        drainer.finish("the drainer")

        XCTAssertEqual(vm.first, 7)
        XCTAssertEqual(vm.second, 17)
        XCTAssertEqual(log.items.filter { $0 == "s.first" }.count, 1)
        XCTAssertTrue(graph.withLock { $0.isIdle })
    }

    // ── User code (R18.3) ───────────────────────────────────────────────

    func testAGetterThatWaitsForAReaderOnAnotherThreadEnds() {
        // R18.3, R18.4
        let vm = keep(Scripted())
        Reactive.activate(vm)
        let reads = SharedValue<[Int]>([])
        vm.onFirst = {
            guard vm.trigger == 1 else { return }
            // A clean state, and a computed that this settle did not reach.
            ReactiveWorker().start { reads.value = [vm.other, vm.second] }.finish("the reader")
        }
        let writer = ReactiveWorker().start { vm.trigger = 1 }
        writer.finish("the settle")
        XCTAssertEqual(reads.value, [10, 11])
        XCTAssertEqual([vm.first, vm.second], [1, 11])
    }

    // ── Reads (R18.4) ───────────────────────────────────────────────────

    /// Runs `body` on another thread while this one holds a scope that wrote
    /// `vm.a = 5`.
    private func besideOpenScope(_ vm: Sum, _ body: @escaping () -> Void) {
        try! vm.change {
            vm.a = 5
            ReactiveWorker().start(body).finish("the reader")
        }
    }

    func testAForeignReadOfADirtyComputedStoresNothing() {
        // R18.4
        let vm = activated()
        let node = vm.bNode
        let before = (version: node.version, sources: node.sources.map(\.index))
        let runs = SharedValue<[Int]>([])
        besideOpenScope(vm) {
            runs.value = [vm.b, vm.b]
            XCTAssertEqual(node.value, 1, "the stored value is the old one")
            XCTAssertEqual(node.version, before.version)
            XCTAssertEqual(node.sources.map(\.index), before.sources)
            XCTAssertEqual(node.color, .dirty)
        }
        XCTAssertEqual(runs.value, [6, 6])
        XCTAssertEqual(vm.b, 6)
        XCTAssertEqual(node.version, before.version + 1, "the scope's settle stored it once")
        XCTAssertEqual(decisions.decisions(of: ThreadWaitGraph.currentThread), [])
    }

    func testAFrameOnAnotherThreadRecordsItsForeignReads() {
        // R18.4, R10.3: the raise comes from the drainer.
        let vm = activated()
        let node = vm.bNode
        let raises = ReactiveThreadLog()
        let save = vm.relayCommand({}, canExecute: { vm.b > 5 })
        let subscription = save.canExecuteChanged.sink { raises.append("raise") }
        let allowed = SharedValue(false)
        besideOpenScope(vm) {
            allowed.value = save.canExecute()
            XCTAssertEqual(save.core._dependencyCount, 1)
            XCTAssertEqual(node.liveFrameObservers.count, 1)
        }
        XCTAssertTrue(allowed.value)
        XCTAssertEqual(raises.threads(of: "raise"), [ThreadWaitGraph.currentThread])

        // The frame of a memo that nothing else needs follows it too.
        let memo = keepMemo(vm.memo { _ in vm.a * 10 })
        let load = vm.relayCommand({}, canExecute: { memo.value > 50 })
        XCTAssertFalse(load.canExecute())
        let changes = SharedValue(0)
        let second = load.canExecuteChanged.sink { changes.value += 1 }
        vm.a = 6
        XCTAssertEqual(changes.value, 1)
        withExtendedLifetime((subscription, second)) {}
    }

    private var memos: [Memo<Int>] = []
    private func keepMemo(_ memo: Memo<Int>) -> Memo<Int> {
        memos.append(memo)
        return memo
    }

    func testAReadWithNoDrainerStoresAMemoThatNothingElseReads() {
        // R3.9: a read takes the free drain.
        let vm = activated()
        var runs = 0
        let memo = keepMemo(
            vm.memo { _ in
                runs += 1
                return vm.a * 2
            })
        vm.a = 4
        XCTAssertEqual([memo.value, memo.value, memo.peek()], [8, 8, 8])
        XCTAssertEqual(runs, 1)
        XCTAssertTrue(graph.withLock { $0.isIdle }, "the read left the drain")
        XCTAssertEqual(decisions.decisions(of: ThreadWaitGraph.currentThread), [])
    }

    func testTwoThreadsThatEvaluateOnePredicateKeepTheReadsOfBoth() {
        // R10.2, R18.7
        let vm = keep(Scripted())
        Reactive.activate(vm)
        let firstIsIn = ReactiveLatch()
        let secondIsDone = ReactiveLatch()
        let key = SharedValue<UInt64>(0)
        let save = vm.relayCommand(
            {},
            canExecute: {
                guard ThreadWaitGraph.currentThread == key.value else { return vm.other > 0 }
                firstIsIn.open()
                secondIsDone.wait("the second evaluation")
                return vm.trigger == 0
            })
        let raises = SharedValue(0)
        let subscription = save.canExecuteChanged.sink { raises.value += 1 }
        let first = ReactiveWorker().start {
            key.value = ThreadWaitGraph.currentThread
            _ = save.canExecute()
        }
        firstIsIn.wait("the first evaluation")
        ReactiveWorker().start { _ = save.canExecute() }.finish("the second evaluation")
        secondIsDone.open()
        first.finish("the first evaluation")

        XCTAssertEqual(save.core._dependencyCount, 2)
        vm.other = 0
        XCTAssertEqual(raises.value, 1)
        withExtendedLifetime(subscription) {}
    }

    // ── Sends (R18.8) ───────────────────────────────────────────────────

    func testAForeignSendWaitsForTheQueuedAnnouncementsOfItsViewModel() {
        // R18.8, R9.8
        let hub = MessageHub()
        let first = activated("w", hub: hub)
        let vm = activated(hub: hub)
        let log = ReactiveThreadLog()
        let sender = ReactiveWorker()
        let isIn = ReactiveLatch()
        log.record(hub) { [self] text in
            guard text == "w.a" else { return }
            isIn.open()
            decisions.awaitWait(of: sender, "the send's wait")
        }
        let drainer = ReactiveWorker().start {
            try! first.change {
                first.a = 1
                vm.a = 1
            }
        }
        isIn.wait("the first announcement")
        sender.start { vm._notifyPropertyChanged("plain") }
        sender.finish("the sender")
        drainer.finish("the drainer")

        XCTAssertEqual(log.items, ["w.a", "v.a", "w.b", "v.b", "v.plain"])
        XCTAssertEqual(log.threads(of: "v.plain"), [sender.id])
    }

    func testARefusedSendGoesBehindTheQueuedAnnouncementsOfItsViewModel() {
        // R18.8, R18.2
        let hub = MessageHub()
        let first = activated("w", hub: hub)
        let vm = activated(hub: hub)
        let log = ReactiveThreadLog()
        let block = SharedValue<() -> Void>({})
        log.record(hub) { text in if text == "w.a" { block.value() } }

        let threads = besideBlockedDrainer(
            write: {
                block.value = $0
                try! first.change {
                    first.a = 1
                    vm.c = 1
                }
            },
            beside: {
                vm._notifyPropertyChanged("plain")
                // A write that is not settled yet comes before the next send.
                first.c = 2
                first._notifyPropertyChanged("plain")
                log.append("the sends returned")
            })

        XCTAssertEqual(
            log.items,
            ["w.a", "the sends returned", "v.c", "w.b", "v.plain", "w.c", "w.plain"])
        XCTAssertEqual(log.threads(of: "v.plain"), [threads.drainer])
    }

    func testARefusedSendOfAViewModelWithNothingQueuedIsMadeAtOnce() {
        // R18.8
        let first = activated("w")
        let hub = MessageHub()
        let vm = activated(hub: hub)
        let log = ReactiveThreadLog()
        let block = SharedValue<() -> Void>({})
        log.record(hub)
        let subscription = first.hub.messages.sink { _ in block.value() }

        let threads = besideBlockedDrainer(
            write: {
                let send = $0
                block.value = {
                    block.value = {}
                    send()
                }
                first.a = 1
            },
            beside: {
                vm._notifyPropertyChanged("plain")
                XCTAssertEqual(log.items, ["v.plain"])
            })
        XCTAssertEqual(log.threads(of: "v.plain"), [threads.refused])
        withExtendedLifetime(subscription) {}
    }

    // ── Frames (R18.7) ──────────────────────────────────────────────────

    func testASubscriberThatALibraryCallDrivesInsideAnEffectRecordsNothing() throws {
        // R18.7, R5.7, R5.8
        let hub = MessageHub()
        let vm = activated(hub: hub)
        let items = ObservableList<Int>()
        var inline = 0
        let subscriptions = [
            hub.messages.sink { _ in inline += vm.c },
            items.collectionChanged.sink { _ in inline += vm.c },
        ]
        var runs = 0
        vm.effect {
            runs += 1
            _ = vm.a
            hub.send(gateMessage(hub))
            items.append(runs)
        }
        try vm.construct()
        XCTAssertEqual(runs, 1)
        vm.c = 3
        XCTAssertEqual(runs, 1, "the effect does not depend on c")
        vm.a = 1
        XCTAssertEqual(runs, 2)
        XCTAssertGreaterThan(inline, 0)
        withExtendedLifetime(subscriptions) {}
    }

    // ── Diagnostics (R19.12) ────────────────────────────────────────────

    func testALaterCheckWaitsForTheDrain() {
        // R19.12, R18.1
        final class Untracked: ComponentVM {
            var plain = 0
            @Computed(\Untracked.valueOfPlain) var value: Int
            private var valueOfPlain: Int { plain }
        }
        let scheduler = VirtualTimeScheduler()
        let log = ReactiveThreadLog()
        Reactive.developmentDiagnostics = true
        Reactive.setDiagnosticsScheduler(scheduler)
        Reactive.reportSink = { log.append($0) }
        let vm = keep(
            Untracked(name: "u", hub: MessageHub(), dispatcher: ImmediateDispatcher.shared))
        Reactive.activate(vm)
        XCTAssertEqual(vm.value, 0)
        vm.plain = 1

        let later = ReactiveWorker()
        try! vm.change {
            later.start { scheduler.advance(by: .zero) }
            decisions.awaitWait(of: later, "the check's wait")
            log.append("the scope exits")
        }
        later.finish("the later task")
        XCTAssertEqual(
            log.items,
            ["the scope exits", "Untracked.value changed without a tracked dependency"])
        XCTAssertEqual(decisions.decisions(of: later.id), [true])
    }
}

/// A message that a test sends by hand.
func gateMessage(_ hub: MessageHub) -> PropertyChangedMessage {
    PropertyChangedMessage(sender: hub, senderName: "gate", propertyName: "x")
}
