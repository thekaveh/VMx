//
// The threading of the reactive drain at the library's operations (phase 9,
// #2164): container mutations (R18.8, R15.2), completions on another thread
// (R18.2, R10.5), activation, reactions and their stops (R18.5), the member
// walk (R18.9), status publications and the foreign dispose (R13.4). The graph
// core is in ReactiveThreadingTests.swift.
//
import Combine
import XCTest

@testable import VMx

/// A view-model whose construct hook and `_onDispose` a test observes.
private final class Hooked: ComponentVM {
    @Observed var x = 0
    var onConstructHook: () -> Void = {}
    var onDisposeHook: () -> Void = {}

    init(_ name: String = "v", hub: MessageHubProtocol = MessageHub()) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    override func _onConstruct() throws {
        try super._onConstruct()
        onConstructHook()
    }

    override func _onDispose() {
        onDisposeHook()
        super._onDispose()
    }
}

/// Computeds over native nodes; `derived` reads `source`.
private final class Reader: ComponentVM {
    @Observed var a = 0
    @Observed var other = 0
    @Computed(\Reader.derivedValue) var derived: Int
    var source: () -> Int = { 0 }

    private var derivedValue: Int { a + source() }

    init(_ name: String = "r", hub: MessageHubProtocol = MessageHub()) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }
}

final class ReactiveThreadingLibraryTests: ReactiveThreadingTestCase {
    private var graph: ReactiveGraph { ReactiveGraph.shared }

    // ── Containers (R18.8, R15.2) ───────────────────────────────────────

    private func makeComposite(
        _ hub: MessageHubProtocol
    ) -> (list: CompositeVM<ComponentVM>, reader: Reader, child: ComponentVM) {
        let list = keep(
            CompositeVM<ComponentVM>(
                name: "list", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let reader = keep(Reader(hub: hub))
        reader.source = { [unowned list] in list.count }
        let child = keep(
            ComponentVM(name: "child", hub: hub, dispatcher: ImmediateDispatcher.shared))
        return (list, reader, child)
    }

    func testAContainerMutationWaitsForTheOpenScopeAndItsMessageComesFirst() {
        // R18.8, R15.2
        let hub = MessageHub()
        let (list, reader, child) = makeComposite(hub)
        Reactive.activate(reader)
        let log = ReactiveThreadLog()
        log.record(hub)
        let mutator = ReactiveWorker()
        try! reader.change {
            mutator.start { list.add(child) }
            decisions.awaitWait(of: mutator, "the mutation's wait")
            XCTAssertEqual(list.count, 0)
            log.append("the scope exits")
        }
        mutator.finish("the mutation")
        XCTAssertEqual(
            log.items.filter { $0 != "child.parent" },
            ["the scope exits", "list:collection", "r.derived"])
        XCTAssertEqual(reader.derived, 1)
    }

    func testAContainerMutationTakesNoDrainWithNativeTrackingOff() {
        Reactive.nativeTracking = false
        let hub = MessageHub()
        let (list, reader, child) = makeComposite(hub)
        let mutator = ReactiveWorker()
        try! reader.change {
            mutator.start { list.add(child) }
            mutator.finish("the mutation")
            XCTAssertEqual(list.count, 1)
        }
        XCTAssertEqual(decisions.decisions(of: mutator.id), [])
    }

    // ── Completions on another thread (R18.2, R18.5, R10.5) ─────────────

    func testALoadThatCompletesDuringAScopeIsAnnouncedOnceAfterIt() {
        let hub = MessageHub()
        let isOpen = ReactiveLatch()
        let load: () async throws -> Int = {
            isOpen.wait("the open scope")
            return 5
        }
        let resource = keep(
            AsyncResourceVM<Int>(
                name: "resource", loader: load, hub: MessageHub(),
                dispatcher: ImmediateDispatcher.shared))
        let reader = keep(Reader(hub: hub))
        reader.source = { [unowned resource] in resource.state.value ?? 0 }
        Reactive.activate(reader)
        let loaded = expectation(description: "the load ended")
        let loading = ReactiveLatch()
        let states = resource.propertyChanged.sink { name in
            if name == "state" { loading.open() }
        }
        Task {
            await resource.load()
            loaded.fulfill()
        }
        loading.wait("the Loading state")
        let log = ReactiveThreadLog()
        log.record(hub) { [unowned reader] text in
            if text == "r.derived" { log.append("derived is \(reader.derived)") }
        }
        let this = ThreadWaitGraph.currentThread
        try! reader.change {
            isOpen.open()
            decisions.await("the completion's wait") { $0 != this }
            XCTAssertEqual(resource.state.status, .loading)
            log.append("the scope exits")
        }
        wait(for: [loaded], timeout: hangGuard)
        XCTAssertEqual(log.items, ["the scope exits", "r.derived", "derived is 5"])
        withExtendedLifetime(states) {}
    }

    func testAnAsyncCommandAnnouncesItsExecutionStateFromItsTask() async throws {
        // R10.5, R18.2
        let hub = MessageHub()
        let reader = keep(Reader(hub: hub))
        let command = reader.asyncRelayCommand({ await Task.yield() })
        reader.source = { [unowned command] in command.isExecuting ? 1 : 0 }
        Reactive.activate(reader)
        let log = ReactiveThreadLog()
        log.record(hub) { [unowned reader] _ in log.append("\(reader.derived)") }
        let raises = SharedValue(0)
        let subscription = command.canExecuteChanged.sink { raises.value += 1 }
        try await command.executeAsync()
        XCTAssertEqual(log.items, ["r.derived", "1", "r.derived", "0"])
        XCTAssertEqual(raises.value, 2)
        withExtendedLifetime(subscription) {}
    }

    // ── Activation and reactions (R4.1, R18.5, R12.3) ───────────────────

    func testARefusedActivationTakesItsBaselinesOnTheDrainer() {
        // R18.2, R18.5
        let hub = MessageHub()
        let first = keep(Reader("w", hub: hub))
        let quiet = keep(Reader("quiet", hub: hub))
        let written = keep(Reader("written", hub: hub))
        let alive = ReactiveThreadLog()
        quiet.reaction({ quiet.a }, { _, _ in alive.append("run") }, alive: true)
        let log = ReactiveThreadLog()
        let block = SharedValue<() -> Void>({})
        log.record(hub) { text in if text == "w.a" { block.value() } }
        quiet._bindReactiveWrappers()
        let quietNode = quiet._reactiveComputeds[0].node

        let threads = besideBlockedDrainer(
            write: {
                block.value = $0
                first.a = 1
            },
            beside: {
                Reactive.activate(quiet)
                XCTAssertEqual(quietNode.version, 0, "the drainer takes the baseline")
                XCTAssertEqual(quiet.derived, 0)
            })
        XCTAssertEqual(decisions.decisions(of: threads.refused).contains(true), false)
        XCTAssertEqual(quietNode.version, 1)
        XCTAssertEqual(log.items, ["w.a"], "a baseline announces nothing")
        quiet.a = 1
        XCTAssertEqual(alive.items, ["run"])

        // A write before the drainer takes the baseline is announced.
        besideBlockedDrainer(
            write: {
                block.value = $0
                first.a = 2
            },
            beside: {
                Reactive.activate(written)
                XCTAssertEqual(written.derived, 0)
                written.a = 3
            })
        XCTAssertEqual(
            log.items.filter { $0.hasPrefix("written") }.sorted(),
            [
                "written.a", "written.derived",
            ])
        XCTAssertEqual(written.derived, 3)
    }

    func testAStopWaitsForTheRunOfAnotherThreadAndEveryCleanupRunsOnce() throws {
        // R18.5, R12.3
        let vm = keep(Reader())
        let log = ReactiveThreadLog()
        let isIn = ReactiveLatch()
        let stopper = ReactiveWorker()
        let handle = vm.effect { [self] () -> (() -> Void)? in
            let run = vm.a
            if run == 1 {
                isIn.open()
                decisions.awaitWait(of: stopper, "the stop's wait")
            }
            log.append("run \(run) ends")
            return { log.append("cleanup \(run)") }
        }
        try vm.construct()
        let writer = ReactiveWorker().start { vm.a = 1 }
        isIn.wait("the second run")
        stopper.start { handle.remove() }
        stopper.finish("the removal")
        writer.finish("the writer")
        XCTAssertEqual(log.items, ["run 0 ends", "cleanup 0", "run 1 ends", "cleanup 1"])
        XCTAssertEqual(log.threads(of: "cleanup 1"), [stopper.id])
        vm.a = 2
        XCTAssertEqual(log.items.count, 4, "a removed effect does not run")
    }

    func testARefusedStopDuringARunLeavesItsCleanupToTheRun() throws {
        // R18.2, R12.3
        let vm = keep(Reader())
        let log = ReactiveThreadLog()
        let block = SharedValue<() -> Void>({})
        let handle = vm.effect { () -> (() -> Void)? in
            let run = vm.a
            if run == 1 { Reactive.untracked { block.value() } }
            log.append("run \(run) ends")
            return { log.append("cleanup \(run)") }
        }
        try vm.construct()
        let threads = besideBlockedDrainer(
            write: {
                block.value = $0
                vm.a = 1
            },
            beside: {
                handle.remove()
                log.append("the removal returned")
            })
        XCTAssertEqual(
            log.items,
            ["run 0 ends", "cleanup 0", "the removal returned", "run 1 ends", "cleanup 1"])
        XCTAssertEqual(log.threads(of: "cleanup 1"), [threads.drainer])
        vm.a = 2
        XCTAssertEqual(log.items.count, 5)
    }

    // ── Members (R18.9) ─────────────────────────────────────────────────

    func testAWalkBesideDisposalsReturnsEachMemberAtMostOnce() throws {
        // R18.9, R11.5
        for _ in 0..<1_000 {
            let owner = Reader("owner")
            let members = (0..<4).map { index in
                ComponentVM(
                    name: "m\(index)", hub: NullMessageHub.shared,
                    dispatcher: ImmediateDispatcher.shared)
            }
            for member in members { try owner.member(member) }
            let known = Set((members + [owner]).map(ObjectIdentifier.init))
            let disposer = ReactiveWorker().start {
                for member in members.reversed() { member.dispose() }
            }
            for _ in 0..<4 {
                let walked = try walk(owner).map(ObjectIdentifier.init)
                XCTAssertEqual(Set(walked).count, walked.count)
                XCTAssertTrue(known.isSuperset(of: walked))
            }
            disposer.finish("the disposals")
            XCTAssertEqual(try walk(owner).count, 1)
        }
    }

    // ── Status publications (R18.8, R15.2) ──────────────────────────────

    func testARefusedLifecycleCallPublishesBehindTheQueuedAnnouncements() {
        let hub = MessageHub()
        let first = keep(Reader("w", hub: hub))
        let vm = keep(Hooked(hub: hub))
        let log = ReactiveThreadLog()
        let block = SharedValue<() -> Void>({})
        log.record(hub) { text in if text == "w.a" { block.value() } }
        vm.onConstructHook = { log.append("the hook runs") }

        let threads = besideBlockedDrainer(
            write: {
                block.value = $0
                try! first.change {
                    first.a = 1
                    vm.x = 1
                }
            },
            beside: {
                try! vm.construct()
                XCTAssertEqual(vm.status, .constructed)
                log.append("construct returned")
            })
        XCTAssertEqual(
            log.items,
            [
                "w.a", "the hook runs", "construct returned", "v.x", "v:Constructing",
                "v:Constructed",
            ])
        XCTAssertEqual(log.threads(of: "v:Constructed"), [threads.drainer])
    }

    func testAComputedOverStatusIsAnnouncedAfterTheStatusMessage() throws {
        // R15.2, R18.8: no other thread settles between the two.
        let hub = MessageHub()
        let vm = keep(Hooked(hub: hub))
        let reader = keep(Reader(hub: hub))
        reader.source = { [unowned vm] in vm.status == .destructed ? 0 : 1 }
        Reactive.activate(reader)
        let log = ReactiveThreadLog()
        log.record(hub)
        let caller = ReactiveWorker()
        try reader.change {
            caller.start { try! vm.construct() }
            decisions.awaitWait(of: caller, "the lifecycle call's wait")
            log.append("the scope exits")
        }
        caller.finish("the construct")
        XCTAssertEqual(
            log.items, ["the scope exits", "v:Constructing", "r.derived", "v:Constructed"])
    }

    // ── The foreign dispose (R13.4) ─────────────────────────────────────

    /// `vm` constructs on a thread whose hook waits for `release`.
    private func blockedConstruct(
        _ vm: Hooked, _ log: ReactiveThreadLog, until release: ReactiveLatch
    ) -> ReactiveWorker {
        let isIn = ReactiveLatch()
        vm.onConstructHook = {
            isIn.open()
            release.wait("the release of the hook")
            log.append("the hook returns")
        }
        let worker = ReactiveWorker().start { try? vm.construct() }
        isIn.wait("the hook")
        return worker
    }

    func testAForeignDisposePublishesDisposedFirstAndDisposesTheMembersAfterTheHook() throws {
        // R13.4
        let hub = MessageHub()
        let vm = keep(Hooked(hub: hub))
        let member = keep(Hooked("member", hub: hub))
        try vm.member(member)
        let log = ReactiveThreadLog()
        let isDisposed = ReactiveLatch()
        vm.onDisposeHook = { log.append("onDispose") }
        let release = ReactiveLatch()
        let construct = blockedConstruct(vm, log, until: release)
        log.record(hub) { text in if text == "v:Disposed" { isDisposed.open() } }
        let disposer = ReactiveWorker().start { vm.dispose() }
        isDisposed.wait("Disposed")
        XCTAssertNotEqual(member.status, .disposed)
        // The dispose waits for the hook without the drain, so a write of
        // another thread goes on.
        decisions.awaitWait(of: disposer, "the wait for the hook")
        let other = keep(Reader())
        ReactiveWorker().start { other.a = 1 }.finish("a write beside the disposal")
        release.open()
        disposer.finish("the disposal")
        construct.finish("the construct")
        XCTAssertEqual(
            log.items, ["v:Disposed", "the hook returns", "member:Disposed", "onDispose"])
    }

    func testAHookThatReturnsDuringTheTeardownPublishesNoStatus() {
        // R13.4: the flag of step 1 is set before step 2.
        let hub = MessageHub()
        let vm = keep(Hooked(hub: hub))
        let log = ReactiveThreadLog()
        log.record(hub)
        let release = ReactiveLatch()
        let hasReturned = ReactiveLatch()
        // An alive reaction with a cleanup: the public kinds have none.
        _ = vm._registerReaction("test", kind: "alive-effect", alive: true) {
            ReactiveEffectBody {
                {
                    log.append("the cleanup")
                    release.open()
                    hasReturned.wait("the end of the construct")
                }
            }
        }
        let isIn = ReactiveLatch()
        vm.onConstructHook = {
            isIn.open()
            release.wait("the release of the hook")
        }
        let construct = ReactiveWorker().start {
            try? vm.construct()
            hasReturned.open()
        }
        isIn.wait("the hook")
        vm.dispose()
        construct.finish("the construct")
        XCTAssertEqual(log.items, ["v:Constructing", "the cleanup", "v:Disposed"])
    }

    func testARefusedDisposePublishesDisposedBehindTheQueuedAnnouncements() throws {
        // R13.4, R18.8
        let hub = MessageHub()
        let first = keep(Reader("w", hub: hub))
        // Bound first, so that its announcement comes first (R3.5).
        first._bindReactiveWrappers()
        let vm = keep(Hooked(hub: hub))
        let member = keep(Hooked("member", hub: hub))
        try vm.member(member)
        let log = ReactiveThreadLog()
        vm.onDisposeHook = { log.append("onDispose") }
        let release = ReactiveLatch()
        let construct = blockedConstruct(vm, log, until: release)
        let block = SharedValue<() -> Void>({})
        log.record(hub) { text in if text == "w.a" { block.value() } }

        let threads = besideBlockedDrainer(
            write: {
                block.value = $0
                try! first.change {
                    first.a = 1
                    vm.x = 1
                }
            },
            beside: {
                vm.dispose()
                log.append("dispose returned")
            })
        // The drainer left the members to the hook, for which it did not wait.
        XCTAssertEqual(log.items, ["w.a", "dispose returned", "v.x", "v:Disposed"])
        XCTAssertEqual(log.threads(of: "v:Disposed"), [threads.drainer])
        release.open()
        construct.finish("the construct")
        XCTAssertEqual(
            Array(log.items.dropFirst(4)), ["the hook returns", "member:Disposed", "onDispose"])
        XCTAssertEqual(vm.status, .disposed)
    }
}
