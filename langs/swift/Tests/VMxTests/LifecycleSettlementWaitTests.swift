//
// LifecycleSettlementWaitTests.swift — lifecycle calls while a transition
// publishes its settled status (spec/02 §2.4, #3162).
//
// In that window a call on the delivering thread is refused, or is a no-op
// (spec/02 §4). A call on another thread waits until the transition ended, and
// the state it then finds decides it. A wait that would close a wait-for cycle
// is refused. While the hook or the child walk still runs, every call is
// refused at once (LIFE-008). Claimed ID: LIFE-026. Every wait is bounded, so
// a regression fails instead of hanging.
//
import Combine
import Foundation
import XCTest

@testable import VMx

/// The threads whose waits the wait-for graph accepted, and the calls that
/// returned.
private final class WaitWatch: @unchecked Sendable {
    private let condition = NSCondition()
    private var waiting = Set<UInt64>()
    private var finished = Set<UInt64>()

    /// Records each wait decision until the test clears the seam.
    func start() {
        ThreadWaitGraph.shared.onWaitDecidedForTesting = { [self] caller, accepted in
            if accepted { note(caller, in: \.waiting) }
        }
    }

    func finish(_ thread: UInt64) { note(thread, in: \.finished) }

    private func note(_ thread: UInt64, in set: ReferenceWritableKeyPath<WaitWatch, Set<UInt64>>) {
        condition.lock()
        self[keyPath: set].insert(thread)
        condition.broadcast()
        condition.unlock()
    }

    /// Returns `true` once `thread` waited, or `false` once its call returned.
    func waits(_ thread: UInt64) -> Bool {
        condition.lock()
        defer { condition.unlock() }
        let deadline = Date().addingTimeInterval(hangGuard)
        while !waiting.contains(thread), !finished.contains(thread) {
            guard condition.wait(until: deadline) else {
                XCTFail("the call neither waits nor returns")
                return false
            }
        }
        return waiting.contains(thread)
    }
}

/// Runs one call on its own thread and keeps its error.
private final class ForeignCall: @unchecked Sendable {
    private let watch: WaitWatch
    private let done = DispatchSemaphore(value: 0)
    private let failure = SharedValue<Error?>(nil)
    let thread: UInt64

    init(_ watch: WaitWatch, _ call: @escaping () throws -> Void) {
        self.watch = watch
        let started = DispatchSemaphore(value: 0)
        let identity = SharedValue<UInt64>(0)
        let body = UncheckedSendableBox(call)
        let done = self.done
        let failure = self.failure
        Thread.detachNewThread {
            let current = ThreadWaitGraph.currentThread
            identity.value = current
            started.signal()
            do { try body.value() } catch { failure.value = error }
            watch.finish(current)
            done.signal()
        }
        started.wait()
        thread = identity.value
    }

    var error: Error? { failure.value }

    func waits() -> Bool { watch.waits(thread) }

    func join(_ line: UInt = #line) {
        XCTAssertEqual(
            done.wait(timeout: .now() + hangGuard), .success, "the call hangs", line: line)
    }
}

/// Runs foreground work inline and queues background work.
private final class QueueDispatcher: Dispatcher, @unchecked Sendable {
    private let work = SharedValue<[() -> Void]>([])

    func scheduleForeground(_ work: @escaping () -> Void) { work() }
    func scheduleBackground(_ work: @escaping () -> Void) { self.work.value += [work] }

    func runAll() {
        while let next = work.value.first {
            work.value.removeFirst()
            next()
        }
    }
}

private enum Kind: CaseIterable { case inline, background, deferred }

private enum Operation {
    case construct, destruct, reconstruct

    func run(_ vm: ComponentVMBase) throws {
        switch self {
        case .construct: try vm.construct()
        case .destruct: try vm.destruct()
        case .reconstruct: try vm.reconstruct()
        }
    }
}

private let constructStatuses: [ConstructionStatus] = [.constructing, .constructed]
private let destructStatuses: [ConstructionStatus] = [.destructing, .destructed]

/// A VM whose transitions end inline, on the background, or after a child settles.
private final class Subject {
    let hub = MessageHub()
    let dispatcher = QueueDispatcher()
    let vm: ComponentVMBase
    private let log = SharedValue<[ConstructionStatus]>([])
    private let duringDelivery = SharedValue<(() throws -> Void)?>(nil)
    private var subscription: AnyCancellable?

    init(_ kind: Kind, onConstruct: @escaping () throws -> Void = {}) throws {
        let leaf = try ComponentVM.builder()
            .name(kind == .deferred ? "child" : "vm")
            .services(hub: hub, dispatcher: dispatcher)
            .background(kind != .inline)
            .onConstruct(onConstruct)
            .build()
        if kind == .deferred {
            vm = try CompositeVM<ComponentVM>.builder()
                .name("vm")
                .services(hub: hub, dispatcher: dispatcher)
                .children { [leaf] }
                .build()
        } else {
            vm = leaf
        }
        let vm = self.vm
        subscription = hub.messages
            .compactMap { $0 as? ConstructionStatusChangedMessage }
            .filter { $0.sender === vm }
            .sink { [log, duringDelivery] message in
                log.value += [message.status]
                guard message.status == .constructed || message.status == .destructed,
                    let action = duringDelivery.value
                else { return }
                duringDelivery.value = nil
                do { try action() } catch { XCTFail("the action threw \(error)") }
            }
    }

    var statuses: [ConstructionStatus] { log.value }

    /// Runs `operation` to its end, and `action` while its status is delivered.
    func settle(_ operation: Operation, during action: (() throws -> Void)? = nil) throws {
        duringDelivery.value = action
        defer { dispatcher.runAll() }
        try operation.run(vm)
    }

    func finish(_ call: ForeignCall) {
        call.join()
        dispatcher.runAll()
    }
}

final class LifecycleSettlementWaitTests: XCTestCase {
    private var watch = WaitWatch()
    private var cancellables = Set<AnyCancellable>()

    override func setUp() {
        super.setUp()
        watch = WaitWatch()
        watch.start()
    }

    override func tearDown() {
        ThreadWaitGraph.shared.onWaitDecidedForTesting = nil
        cancellables.removeAll()
        super.tearDown()
    }

    private func foreign(_ call: @escaping () throws -> Void) -> ForeignCall {
        ForeignCall(watch, call)
    }

    private func forEachKind(_ body: (Kind) throws -> Void) rethrows {
        for kind in Kind.allCases {
            try XCTContext.runActivity(named: "\(kind)") { _ in try body(kind) }
        }
    }

    // MARK: - The delivering thread

    /// LIFE-026 — inside the delivery of a settled status, `destruct()` and
    /// `reconstruct()` throw and `construct()` is a no-op. A call from another
    /// thread waits for the end of the transition and then runs.
    func testLife026ALifecycleCallDuringTheDeliveryOfASettledStatus() throws {
        for operation in [Operation.destruct, .reconstruct] {
            let subject = try Subject(.inline)
            var refusal: Error?
            try subject.settle(.construct) {
                do { try operation.run(subject.vm) } catch { refusal = error }
            }
            XCTAssertTrue(refusal is StatusTransitionError)
            XCTAssertEqual(subject.statuses, constructStatuses)
            try subject.vm.destruct()
            XCTAssertEqual(subject.statuses, constructStatuses + destructStatuses)
        }

        let repeated = try Subject(.inline)
        try repeated.settle(.construct) { try repeated.vm.construct() }
        XCTAssertEqual(repeated.statuses, constructStatuses)

        let waited = try Subject(.inline)
        var call: ForeignCall?
        try waited.settle(.construct) {
            call = self.foreign { try waited.vm.destruct() }
            XCTAssertEqual(call?.waits(), true)
            XCTAssertEqual(waited.vm.status, .constructed)
        }
        call?.join()
        XCTAssertNil(call?.error)
        XCTAssertEqual(waited.statuses, constructStatuses + destructStatuses)
    }

    func testAReentrantCallDuringTheSettledDeliveryIsRefused() throws {
        let cases: [(Operation, Operation)] = [
            (.construct, .destruct), (.construct, .reconstruct), (.destruct, .construct),
        ]
        try forEachKind { kind in
            for (settlesBy, operation) in cases {
                let subject = try Subject(kind)
                if settlesBy == .destruct { try subject.settle(.construct) }
                var refusal: Error?

                try subject.settle(settlesBy) {
                    do { try operation.run(subject.vm) } catch { refusal = error }
                }

                XCTAssertTrue(refusal is StatusTransitionError)
                let expected =
                    settlesBy == .construct
                    ? constructStatuses : constructStatuses + destructStatuses
                XCTAssertEqual(subject.statuses, expected)
                // The guard is clear once the call returned.
                try subject.settle(operation)
                XCTAssertGreaterThan(subject.statuses.count, expected.count)
            }
        }
    }

    func testAReentrantRepeatOfTheSettledOperationChangesNothing() throws {
        try forEachKind { kind in
            let subject = try Subject(kind)
            try subject.settle(.construct) { try subject.vm.construct() }
            XCTAssertEqual(subject.statuses, constructStatuses)
            try subject.settle(.destruct) { try subject.vm.destruct() }
            XCTAssertEqual(subject.statuses, constructStatuses + destructStatuses)
        }
    }

    // MARK: - Another thread

    func testAnotherThreadsCallWaitsForTheEndOfTheTransition() throws {
        let cases: [(Operation, Operation, [ConstructionStatus])] = [
            (.construct, .construct, []),
            (.construct, .destruct, destructStatuses),
            (.construct, .reconstruct, destructStatuses + constructStatuses),
            (.destruct, .construct, constructStatuses),
            (.destruct, .destruct, []),
        ]
        try forEachKind { kind in
            for (settlesBy, operation, published) in cases {
                let subject = try Subject(kind)
                if settlesBy == .destruct { try subject.settle(.construct) }
                var call: ForeignCall?

                try subject.settle(settlesBy) {
                    call = self.foreign { try operation.run(subject.vm) }
                    XCTAssertEqual(call?.waits(), true)
                    XCTAssertEqual(
                        subject.vm.status, settlesBy == .construct ? .constructed : .destructed)
                }
                subject.finish(try XCTUnwrap(call))

                XCTAssertNil(call?.error)
                let before =
                    settlesBy == .construct
                    ? constructStatuses : constructStatuses + destructStatuses
                XCTAssertEqual(subject.statuses, before + published)
            }
        }
    }

    func testTheStateAfterTheWaitRefusesAnIllegalCall() throws {
        try forEachKind { kind in
            let subject = try Subject(kind)
            try subject.settle(.construct)
            var call: ForeignCall?

            try subject.settle(.destruct) {
                call = self.foreign { try subject.vm.reconstruct() }
                XCTAssertEqual(call?.waits(), true)
            }
            subject.finish(try XCTUnwrap(call))

            XCTAssertTrue(call?.error is StatusTransitionError)
            XCTAssertEqual(subject.statuses, constructStatuses + destructStatuses)
        }
    }

    func testAnotherThreadCanRetryAfterARollback() throws {
        struct HookError: Error {}
        try forEachKind { kind in
            let hookRuns = SharedValue(0)
            let subject = try Subject(kind) {
                hookRuns.value += 1
                if hookRuns.value == 1 { throw HookError() }
            }
            var call: ForeignCall?

            var failure: Error?
            do {
                try subject.settle(.construct) {
                    call = self.foreign { try subject.vm.construct() }
                    XCTAssertEqual(call?.waits(), true)
                }
            } catch { failure = error }
            subject.finish(try XCTUnwrap(call))

            XCTAssertEqual(failure is HookError, kind == .inline)
            XCTAssertNil(call?.error)
            XCTAssertEqual(
                subject.statuses, [.constructing, .destructed] + constructStatuses)
        }
    }

    /// A composite whose child runs its lifecycle in the background.
    private func composite(
        childHub: MessageHub, hub: MessageHub, dispatcher: QueueDispatcher
    ) throws -> (child: ComponentVM, parent: CompositeVM<ComponentVM>) {
        let child = try ComponentVM.builder().name("child")
            .services(hub: childHub, dispatcher: dispatcher).background(true).build()
        let parent = try CompositeVM<ComponentVM>.builder().name("parent")
            .services(hub: hub, dispatcher: dispatcher).children { [child] }.build()
        return (child, parent)
    }

    func testAParentThatJoinedTheTransitionContinuesBeforeTheWaitingCall() throws {
        let hub = MessageHub()
        let dispatcher = QueueDispatcher()
        let (child, parent) = try composite(childHub: hub, hub: hub, dispatcher: dispatcher)
        let statuses = SharedValue<[String]>([])
        let call = SharedValue<ForeignCall?>(nil)
        hub.messages.compactMap { $0 as? ConstructionStatusChangedMessage }
            .sink { [watch] message in
                statuses.value += ["\(message.senderName):\(message.status)"]
                guard message.sender === child, message.status == .constructed else { return }
                let destruct = ForeignCall(watch) { try child.destruct() }
                XCTAssertTrue(destruct.waits())
                call.value = destruct
            }
            .store(in: &cancellables)

        try parent.construct()
        // A continuation of the transition runs while the call still waits for
        // this thread, so a wait of this thread for the call closes a cycle.
        let marker = NSObject()
        let callWaits = SharedValue<Bool?>(nil)
        let registered = child._awaitSettle(from: .constructing) {
            guard let waiting = call.value?.thread else { return }
            let current = ThreadWaitGraph.currentThread
            callWaits.value = !ThreadWaitGraph.shared.beginWait(
                caller: current, owner: waiting, resource: ObjectIdentifier(marker))
            ThreadWaitGraph.shared.endWait(caller: current)
        }
        XCTAssertNotNil(registered)
        dispatcher.runAll()
        let destruct = try XCTUnwrap(call.value)
        destruct.join()
        dispatcher.runAll()

        XCTAssertNil(destruct.error)
        XCTAssertEqual(callWaits.value, true)
        let settled = try XCTUnwrap(statuses.value.firstIndex(of: "parent:constructed"))
        let next = try XCTUnwrap(statuses.value.firstIndex(of: "child:destructing"))
        XCTAssertLessThan(settled, next)
        XCTAssertEqual(parent.status, .constructed)
        XCTAssertEqual(child.status, .destructed)
    }

    func testAnotherThreadsWalkWaitsForAChildThatPublishesItsSettledStatus() throws {
        // On its own hub, the parent publishes while the child's hub delivers.
        let childHub = MessageHub()
        let dispatcher = QueueDispatcher()
        let (child, parent) = try composite(
            childHub: childHub, hub: MessageHub(), dispatcher: dispatcher)
        try parent.construct()
        dispatcher.runAll()
        try child.destruct()
        dispatcher.runAll()
        let call = SharedValue<ForeignCall?>(nil)
        childHub.messages.compactMap { $0 as? ConstructionStatusChangedMessage }
            .filter { $0.status == .constructed }
            .sink { [watch] _ in
                let destruct = ForeignCall(watch) { try parent.destruct() }
                XCTAssertTrue(destruct.waits())
                call.value = destruct
            }
            .store(in: &cancellables)

        try child.construct()
        dispatcher.runAll()
        let destruct = try XCTUnwrap(call.value)
        destruct.join()
        dispatcher.runAll()

        XCTAssertNil(destruct.error)
        XCTAssertEqual(child.status, .destructed)
        XCTAssertEqual(parent.status, .destructed)
    }

    /// The disposal ends the transition for the waiting call too.
    func testAWaitingCallFailsAfterADisposalInsideTheDelivery() throws {
        try forEachKind { kind in
            let subject = try Subject(kind)
            var call: ForeignCall?

            try subject.settle(.construct) {
                call = self.foreign { try subject.vm.destruct() }
                XCTAssertEqual(call?.waits(), true)
                subject.vm.dispose()
            }
            subject.finish(try XCTUnwrap(call))

            let error = try XCTUnwrap(call?.error as? StatusTransitionError)
            XCTAssertEqual(error.currentStatus, .disposed)
            XCTAssertEqual(subject.statuses, constructStatuses + [.disposed])
        }
    }

    // MARK: - A transition that still runs

    func testAnotherThreadsCallIsRefusedAtOnceWhileTheTransitionRuns() throws {
        try forEachKind { kind in
            for operation in [Operation.construct, .destruct, .reconstruct] {
                let vm = SharedValue<ComponentVMBase?>(nil)
                let call = SharedValue<ForeignCall?>(nil)
                // The hook of the VM, or for `.deferred` the hook of the child
                // that it waits for.
                let subject = try Subject(kind) { [watch] in
                    guard let vm = vm.value else { return }
                    let foreign = ForeignCall(watch) { try operation.run(vm) }
                    XCTAssertFalse(foreign.waits())
                    foreign.join()
                    call.value = foreign
                }
                vm.value = subject.vm

                try subject.settle(.construct)

                XCTAssertTrue(call.value?.error is StatusTransitionError)
                XCTAssertEqual(subject.statuses, constructStatuses)
            }
        }
    }

    func testAnotherThreadsConstructIsRefusedAtOnceBetweenTheReconstructPhases() throws {
        try forEachKind { kind in
            let subject = try Subject(kind)
            try subject.settle(.construct)
            var call: ForeignCall?

            try subject.settle(.reconstruct) {
                call = self.foreign { try subject.vm.construct() }
                XCTAssertEqual(call?.waits(), false)
                call?.join()
            }

            XCTAssertTrue(call?.error is StatusTransitionError)
            XCTAssertEqual(
                subject.statuses, constructStatuses + destructStatuses + constructStatuses)
        }
    }

    // MARK: - Wait-for cycles

    private func marker(_ name: String) -> PropertyChangedMessage {
        PropertyChangedMessage(sender: watch, senderName: "marker", propertyName: name)
    }

    /// The delivering thread sends on a hub that the calling thread drains.
    /// When the send waits first, the call is refused. When the call waits
    /// first, the send is refused and queues its message for the calling
    /// thread's drain.
    func testAWaitThatClosesACycleIsRefused() throws {
        try forEachKind { kind in
            for callWaitsFirst in [false, true] {
                watch = WaitWatch()
                watch.start()
                let subject = try Subject(kind)
                let otherHub = MessageHub()
                let delivering = ThreadWaitGraph.currentThread
                let draining = DispatchSemaphore(value: 0)
                let pings = SharedValue(0)
                let refusal = SharedValue<Error?>(nil)
                let subscription = otherHub.messages
                    .compactMap { $0 as? PropertyChangedMessage }
                    .sink { [watch] message in
                        if message.propertyName == "ping" {
                            pings.value += 1
                            return
                        }
                        draining.signal()
                        if !callWaitsFirst { XCTAssertTrue(watch.waits(delivering)) }
                        do { try subject.vm.destruct() } catch { refusal.value = error }
                    }
                var call: ForeignCall?

                try subject.settle(.construct) {
                    let first = self.marker("call")
                    let ping = self.marker("ping")
                    call = self.foreign { otherHub.send(first) }
                    XCTAssertEqual(draining.wait(timeout: .now() + hangGuard), .success)
                    if callWaitsFirst { XCTAssertEqual(call?.waits(), true) }
                    otherHub.send(ping)
                }
                subject.finish(try XCTUnwrap(call))

                XCTAssertEqual(pings.value, 1)
                if callWaitsFirst {
                    XCTAssertNil(refusal.value)
                    XCTAssertEqual(subject.statuses, constructStatuses + destructStatuses)
                } else {
                    XCTAssertTrue(refusal.value is StatusTransitionError)
                    XCTAssertEqual(subject.statuses, constructStatuses)
                }
                subscription.cancel()
            }
        }
    }
}
