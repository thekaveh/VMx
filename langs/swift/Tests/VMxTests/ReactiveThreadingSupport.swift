//
// Test support for the threading of the reactive drain (phase 9, #2164): a
// log that several threads write, a worker thread with a known key, the
// decisions of the wait-for graph, and a hub that a worker holds.
//
import Combine
import XCTest

@testable import VMx

/// A log that several threads write, with the thread of each entry.
final class ReactiveThreadLog: @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [(text: String, thread: UInt64)] = []
    private var subscriptions: [AnyCancellable] = []

    func append(_ text: String) {
        lock.withLock { entries.append((text, ThreadWaitGraph.currentThread)) }
    }

    var items: [String] { lock.withLock { entries.map(\.text) } }

    /// The keys of the threads that wrote `text`.
    func threads(of text: String) -> Set<UInt64> {
        lock.withLock { Set(entries.filter { $0.text == text }.map(\.thread)) }
    }

    /// Records the messages of `hub` as `reactiveMessageText` prints them, and
    /// calls `onMessage` after each entry.
    func record(_ hub: MessageHubProtocol, onMessage: @escaping (String) -> Void = { _ in }) {
        let subscription = hub.messages.sink { [unowned self] message in
            let text = reactiveMessageText(message)
            append(text)
            onMessage(text)
        }
        lock.withLock { subscriptions.append(subscription) }
    }
}

/// One thread of a test.
final class ReactiveWorker: @unchecked Sendable {
    private let done = DispatchSemaphore(value: 0)
    private let key = SharedValue<UInt64>(0)

    /// The thread's key in the wait-for graph, once it started.
    var id: UInt64 { key.value }

    /// Runs `body` on a new thread and returns once that thread runs.
    @discardableResult
    func start(_ body: @escaping () -> Void) -> ReactiveWorker {
        let started = DispatchSemaphore(value: 0)
        Thread.detachNewThread { [self] in
            key.value = ThreadWaitGraph.currentThread
            started.signal()
            body()
            done.signal()
        }
        started.wait()
        return self
    }

    /// Fails unless the body returned within the bound.
    func finish(
        _ name: String, file: StaticString = #filePath, line: UInt = #line
    ) {
        XCTAssertEqual(
            done.wait(timeout: .now() + 2 * hangGuard), .success, "\(name) hung", file: file,
            line: line)
    }
}

/// A gate that a test opens once and that every thread can wait for.
final class ReactiveLatch: @unchecked Sendable {
    private let condition = NSCondition()
    private var isOpen = false

    func open() {
        condition.lock()
        isOpen = true
        condition.broadcast()
        condition.unlock()
    }

    /// Fails when the latch does not open within the bound.
    func wait(_ name: String, file: StaticString = #filePath, line: UInt = #line) {
        condition.lock()
        let deadline = Date().addingTimeInterval(hangGuard)
        while !isOpen, condition.wait(until: deadline) {}
        let opened = isOpen
        condition.unlock()
        XCTAssertTrue(opened, "\(name) did not happen", file: file, line: line)
    }
}

/// The decisions of the process-wide wait-for graph while a test runs.
final class ReactiveWaitDecisions: @unchecked Sendable {
    private let condition = NSCondition()
    private var decisions: [(caller: UInt64, accepted: Bool)] = []

    func install() {
        ThreadWaitGraph.shared.onWaitDecidedForTesting = { [self] caller, accepted in
            condition.lock()
            decisions.append((caller, accepted))
            condition.broadcast()
            condition.unlock()
        }
    }

    /// The decisions about the waits of `thread`, in order.
    func decisions(of thread: UInt64) -> [Bool] {
        condition.lock()
        defer { condition.unlock() }
        return decisions.filter { $0.caller == thread }.map(\.accepted)
    }

    /// Waits until a wait that `matches` was decided as `accepted`.
    func await(
        accepted: Bool = true, _ name: String, file: StaticString = #filePath, line: UInt = #line,
        _ matches: (UInt64) -> Bool
    ) {
        condition.lock()
        let deadline = Date().addingTimeInterval(hangGuard)
        var found = false
        repeat {
            found = decisions.contains { $0.accepted == accepted && matches($0.caller) }
        } while !found && condition.wait(until: deadline)
        condition.unlock()
        XCTAssertTrue(found, "\(name) was not decided", file: file, line: line)
    }

    /// Waits until a wait of `worker` was accepted.
    func awaitWait(
        of worker: ReactiveWorker, _ name: String, file: StaticString = #filePath,
        line: UInt = #line
    ) {
        self.await(accepted: true, name, file: file, line: line) { $0 == worker.id }
    }
}

/// The base of the threading tests: both switches are on, and the wait
/// decisions are recorded.
class ReactiveThreadingTestCase: ReactiveCommandTestCase {
    let decisions = ReactiveWaitDecisions()

    override func setUp() {
        super.setUp()
        decisions.install()
    }

    override func tearDown() {
        ThreadWaitGraph.shared.onWaitDecidedForTesting = nil
        super.tearDown()
    }

    /// Runs `body` on a thread that a wait for the drain would lock in a
    /// cycle: it holds a transaction of a hub, and the drainer, inside the
    /// observer of the write that `write` makes, waits for that hub. `beside`
    /// returns before the drainer goes on. Returns the two threads.
    @discardableResult
    func besideBlockedDrainer(
        write: @escaping (_ block: @escaping () -> Void) -> Void,
        beside body: @escaping () -> Void
    ) -> (drainer: UInt64, refused: UInt64) {
        let gateHub = MessageHub()
        let holds = ReactiveLatch()
        let drainer = ReactiveWorker()
        let refused = ReactiveWorker()
        refused.start { [self] in
            try! gateHub.batch {
                holds.open()
                decisions.awaitWait(of: drainer, "the drainer's wait for the hub")
                body()
            }
        }
        holds.wait("the hub transaction")
        drainer.start {
            write {
                gateHub.send(
                    PropertyChangedMessage(sender: gateHub, senderName: "gate", propertyName: "x"))
            }
        }
        refused.finish("the refused thread")
        drainer.finish("the drainer")
        return (drainer.id, refused.id)
    }
}
