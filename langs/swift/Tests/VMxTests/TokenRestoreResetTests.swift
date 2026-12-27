//
// TokenRestoreResetTests.swift — COL-099..COL-101: `restore` and `reset` of a
// token pager (spec 21 §6.2, ADR-0454).
//
import Combine
import XCTest

@testable import VMx

final class TokenRestoreResetTests: XCTestCase {
    private typealias Pager = TokenPagedComposition<Int, String>
    private typealias Page = ([Int], String?)

    private struct Offline: Error {}

    /// A list that is safe to update from any thread.
    private final class Log<Entry>: @unchecked Sendable {
        private let lock = NSLock()
        private var _entries: [Entry] = []
        var entries: [Entry] { lock.withLock { _entries } }
        func append(_ entry: Entry) { lock.withLock { _entries.append(entry) } }
        func take() -> [Entry] {
            lock.withLock {
                defer { _entries = [] }
                return _entries
            }
        }
    }

    /// Serves `[1, 2]` first, then `[3]`, and records each requested token.
    private final class Backend: @unchecked Sendable {
        let requested = Log<String?>()

        func fetch(_ token: String?) -> Page {
            requested.append(token)
            return token == nil ? ([1, 2], "t1") : ([3], nil)
        }
    }

    /// Holds one fetch until the test settles it.
    private final class Gate: @unchecked Sendable {
        private let lock = NSLock()
        private var waiting: CheckedContinuation<Page, Error>?
        private let started: XCTestExpectation

        init(started: XCTestExpectation) { self.started = started }

        func fetch() async throws -> Page {
            try await withCheckedThrowingContinuation { continuation in
                lock.withLock { waiting = continuation }
                started.fulfill()
            }
        }

        func settle(_ result: Result<Page, Error>) {
            let continuation = lock.withLock { () -> CheckedContinuation<Page, Error>? in
                defer { waiting = nil }
                return waiting
            }
            continuation?.resume(with: result)
        }
    }

    /// The pager of a test whose fetch function calls it.
    private final class Holder: @unchecked Sendable {
        var pager: Pager?
    }

    /// One of the two operations, and the state that it leaves.
    private struct Case {
        let name: String
        let run: (Pager) -> Void
        let items: [Int]
        let token: String?
    }

    private let cases = [
        Case(name: "restore", run: { $0.restore([7], nextToken: "t2") }, items: [7], token: "t2"),
        Case(name: "reset", run: { $0.reset() }, items: [], token: nil),
    ]

    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    private func pager(_ backend: Backend) -> Pager {
        Pager(fetchNext: { backend.fetch($0) }, pagesEqual: { $0 == $1 })
    }

    /// A pager with the given fetch and a log of the items that it releases.
    private func pager(released: Log<Int>, fetchNext: @escaping Pager.FetchNext) -> Pager {
        Pager(
            fetchNext: fetchNext,
            autoConstructOnAdd: false,
            pagesEqual: { $0 == $1 },
            cleanupItem: { released.append($0) }
        )
    }

    private func record(_ sut: Pager) -> Log<String> {
        let trace = Log<String>()
        sut.collectionChanged.sink { event in
            trace.append(event.action == .reset ? "reset" : "\(event.action)")
        }.store(in: &cancellables)
        sut.propertyChanged.sink { trace.append($0) }.store(in: &cancellables)
        sut.loadMoreCommand.canExecuteChanged
            .sink { trace.append("load re-signal") }.store(in: &cancellables)
        sut.refreshCommand.canExecuteChanged
            .sink { trace.append("refresh re-signal") }.store(in: &cancellables)
        return trace
    }

    /// Combine does not fix the order of a subject's subscribers, so the two re-signals can
    /// come in either order.
    private func assertSteps(
        _ entries: [String], reset: Bool, _ message: String = "", line: UInt = #line
    ) {
        let first = (reset ? ["reset"] : []) + ["items", "currentToken", "hasMore"]
        XCTAssertEqual(Array(entries.prefix(first.count)), first, message, line: line)
        XCTAssertEqual(
            entries.dropFirst(first.count).sorted(), ["load re-signal", "refresh re-signal"],
            message, line: line)
    }

    private func assertState(
        _ sut: Pager, _ items: [Int], _ token: String?, hasMore: Bool, _ message: String = "",
        line: UInt = #line
    ) {
        XCTAssertEqual(sut.items, items, message, line: line)
        XCTAssertEqual(sut.currentToken, token, message, line: line)
        XCTAssertEqual(sut.hasMore, hasMore, message, line: line)
    }

    /// COL-099 — restore installs the items and the token without a fetch.
    func testCol099RestoreInstallsItemsAndTokenWithoutAFetch() async throws {
        let backend = Backend()
        let sut = pager(backend)
        try await sut.loadMoreCommand.executeAsync()
        let trace = record(sut)

        sut.restore([7, 8], nextToken: "t2")

        assertState(sut, [7, 8], "t2", hasMore: true)
        assertSteps(trace.entries, reset: true)
        XCTAssertEqual(backend.requested.entries, [nil])

        try await sut.loadMoreCommand.executeAsync()
        XCTAssertEqual(backend.requested.entries, [nil, "t2"])
        assertState(sut, [7, 8, 3], nil, hasMore: false)
    }

    /// COL-099 — a terminal token leaves nothing to load, and equal values are announced again.
    func testCol099RestoreWithATerminalTokenLeavesNothingToLoad() {
        let sut = pager(Backend())
        let trace = record(sut)

        for _ in 0..<2 {
            sut.restore([7], nextToken: nil)
            assertState(sut, [7], nil, hasMore: false)
            XCTAssertFalse(sut.loadMoreCommand.canExecute())
            assertSteps(trace.take(), reset: true)
        }
    }

    /// COL-099 — no items into an empty pager publishes no Reset.
    func testCol099RestoreOfNoItemsIntoAnEmptyPagerPublishesNoReset() async throws {
        let backend = Backend()
        let sut = pager(backend)
        let trace = record(sut)

        sut.restore([], nextToken: "t5")

        assertState(sut, [], "t5", hasMore: true)
        assertSteps(trace.entries, reset: false)
        try await sut.loadMoreCommand.executeAsync()
        XCTAssertEqual(backend.requested.entries, ["t5"])
    }

    /// COL-099 — a refresh compares its page with the restored head.
    func testCol099ARefreshComparesItsPageWithTheRestoredHead() async throws {
        let sut = pager(Backend())
        sut.restore([1, 2, 9], nextToken: "t9")
        let trace = record(sut)

        try await sut.refreshCommand.executeAsync()
        assertState(sut, [1, 2, 9], "t9", hasMore: true)
        XCTAssertFalse(trace.entries.contains("reset"))

        sut.restore([5, 2, 9], nextToken: "t9")
        try await sut.refreshCommand.executeAsync()
        assertState(sut, [1, 2], "t1", hasMore: true)
    }

    /// COL-099 — restore does not construct its items.
    func testCol099RestoreDoesNotConstructItsItems() throws {
        let item = try ComponentVM.builder().name("item").withNullServices().build()
        let sut = TokenPagedComposition<ComponentVM, String>(
            fetchNext: { _ in ([], nil) }, autoConstructOnAdd: true)

        sut.restore([item], nextToken: nil)

        XCTAssertTrue(sut.items.first === item)
        XCTAssertEqual(item.status, .destructed)
    }

    /// COL-100 — reset returns to the never-loaded state.
    func testCol100ResetReturnsToTheNeverLoadedState() async throws {
        let backend = Backend()
        let sut = pager(backend)
        try await sut.loadMoreCommand.executeAsync()
        try await sut.loadMoreCommand.executeAsync()
        XCTAssertFalse(sut.loadMoreCommand.canExecute())
        let trace = record(sut)

        sut.reset()

        assertState(sut, [], nil, hasMore: true)
        assertSteps(trace.entries, reset: true)
        XCTAssertTrue(sut.loadMoreCommand.canExecute())

        try await sut.loadMoreCommand.executeAsync()
        XCTAssertEqual(backend.requested.entries, [nil, "t1", nil])
        assertState(sut, [1, 2], "t1", hasMore: true)
    }

    /// COL-100 — reset of a never-loaded pager publishes no Reset.
    func testCol100ResetOfANeverLoadedPagerPublishesNoReset() {
        let sut = pager(Backend())
        let trace = record(sut)

        sut.reset()

        assertSteps(trace.entries, reset: false)
        assertState(sut, [], nil, hasMore: true)
    }

    /// COL-101 — a superseded load or refresh commits and publishes nothing, whether its fetch
    /// succeeds or fails.
    func testCol101ARunInFlightIsSuperseded() async throws {
        for testCase in cases {
            for isLoad in [true, false] {
                for fails in [false, true] {
                    try await assertSuperseded(testCase, isLoad: isLoad, fails: fails)
                }
            }
        }
    }

    private func assertSuperseded(_ testCase: Case, isLoad: Bool, fails: Bool) async throws {
        let message = "\(testCase.name), load: \(isLoad), fails: \(fails)"
        let released = Log<Int>()
        let started = expectation(description: "fetch started")
        let gate = Gate(started: started)
        let sut = pager(released: released) { _ in try await gate.fetch() }
        sut.restore([1], nextToken: "t1")
        let command = isLoad ? sut.loadMoreCommand : sut.refreshCommand
        let run = Task { try await command.executeAsync() }
        await fulfillment(of: [started], timeout: 10)
        let trace = record(sut)
        // The callback runs after the re-signal step.
        let releasedAtReSignal = Log<[Int]>()
        let atReSignal = [sut.loadMoreCommand, sut.refreshCommand].map {
            $0.canExecuteChanged.sink { releasedAtReSignal.append(released.entries) }
        }

        testCase.run(sut)

        assertState(sut, testCase.items, testCase.token, hasMore: true, message)
        assertSteps(trace.take(), reset: true, message)
        XCTAssertEqual(releasedAtReSignal.entries, [[], []], message)
        XCTAssertEqual(released.entries, [1], message)
        XCTAssertTrue(command.isExecuting, "VMx does not cancel the superseded run")

        atReSignal.forEach { $0.cancel() }
        gate.settle(fails ? .failure(Offline()) : .success(([4], "t4")))
        do {
            try await run.value
            XCTAssertFalse(fails, message)
        } catch is Offline {
            XCTAssertTrue(fails, message)
        }

        assertState(sut, testCase.items, testCase.token, hasMore: true, message)
        // The superseded command signals its own end, and nothing else is published.
        XCTAssertEqual(
            trace.entries, [isLoad ? "load re-signal" : "refresh re-signal"], message)
        XCTAssertEqual(released.entries, fails ? [1] : [1, 4], message)
    }

    /// COL-101 — a call from the fetch function supersedes the load that runs it.
    func testCol101ACallFromTheFetchFunctionSupersedesItsOwnLoad() async throws {
        for testCase in cases {
            let holder = Holder()
            let sut = Pager(fetchNext: { _ in
                if let pager = holder.pager { testCase.run(pager) }
                return ([4], "t4")
            })
            holder.pager = sut

            try await sut.loadMoreCommand.executeAsync()

            assertState(sut, testCase.items, testCase.token, hasMore: true, testCase.name)
            holder.pager = nil
        }
    }

    /// COL-101 — a call from a notification commits, and the state of the last call stands.
    func testCol101ACallFromANotificationCommits() {
        for testCase in cases {
            for step in ["reset", "items", "currentToken", "hasMore"] {
                let message = "\(testCase.name) from \(step)"
                let released = Log<Int>()
                let sut = pager(released: released) { _ in ([], nil) }
                sut.restore([1], nextToken: "t1")
                var ran = 0
                let nested = { (name: String) in
                    guard name == step, ran == 0 else { return }
                    ran += 1
                    testCase.run(sut)
                }
                sut.collectionChanged.sink { _ in nested("reset") }.store(in: &cancellables)
                sut.propertyChanged.sink { nested($0) }.store(in: &cancellables)

                sut.restore([5, 6], nextToken: "t5")

                XCTAssertEqual(ran, 1, message)
                assertState(sut, testCase.items, testCase.token, hasMore: true, message)
                XCTAssertEqual(released.entries.sorted(), [1, 5, 6], message)
                cancellables.removeAll()
            }
        }
    }

    /// COL-101 — after dispose both calls change and publish nothing, and restore releases its
    /// items.
    func testCol101BothCallsAreInertAfterDispose() async throws {
        let released = Log<Int>()
        let backend = Backend()
        let sut = pager(released: released) { backend.fetch($0) }
        try await sut.loadMoreCommand.executeAsync()
        let trace = record(sut)
        sut.dispose()
        _ = trace.take()

        sut.restore([7, 8], nextToken: "t2")
        sut.reset()

        assertState(sut, [1, 2], "t1", hasMore: true)
        XCTAssertEqual(trace.entries, [])
        XCTAssertEqual(released.entries, [1, 2, 7, 8])
    }
}
