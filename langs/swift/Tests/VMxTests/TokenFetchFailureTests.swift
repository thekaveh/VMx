import Combine
//
// TokenFetchFailureTests.swift — COL-094 and COL-102: a failed token-page fetch
// fails through the command that triggered it, changes no state, and publishes
// nothing, also when a later run superseded it (spec 21 §6.2).
//
import XCTest

@testable import VMx

final class TokenFetchFailureTests: XCTestCase {
    private typealias Page = ([Int], String?)

    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    /// The first page loads once; the next fetch fails while `error` is set.
    private final class Backend: @unchecked Sendable {
        private let lock = NSLock()
        private var _error: Error?

        func setError(_ error: Error?) { lock.withLock { _error = error } }

        func fetch(_ token: String?) throws -> Page {
            try lock.withLock {
                if let _error { throw _error }
                return token == nil ? ([1, 2], "t2") : ([3, 4], "t3")
            }
        }
    }

    private struct Offline: Error {}

    /// Holds the first fetch until the test fails it, and serves the others at once.
    private final class HeldFirstFetch: @unchecked Sendable {
        private let lock = NSLock()
        private var waiting: CheckedContinuation<Page, Error>?
        private var fetches = 0
        private let started: XCTestExpectation

        init(started: XCTestExpectation) { self.started = started }

        func fetch(_ token: String?) async throws -> Page {
            let isFirst = lock.withLock { () -> Bool in
                fetches += 1
                return fetches == 1
            }
            guard isFirst else { return token == nil ? ([7], "t7") : ([2], "t2") }
            return try await withCheckedThrowingContinuation { continuation in
                lock.withLock { waiting = continuation }
                started.fulfill()
            }
        }

        func fail() {
            lock.withLock { waiting }?.resume(throwing: Offline())
        }
    }

    private func pager(_ backend: Backend) -> TokenPagedComposition<Int, String> {
        TokenPagedComposition<Int, String>(
            fetchNext: { token in try backend.fetch(token) },
            pagesEqual: { $0 == $1 }
        )
    }

    /// Records what the pager publishes. A command's own in-flight
    /// `canExecuteChanged` flips belong to the command (chapter 04), so each
    /// test records the other command's signal, which only a commit re-sends.
    private final class Trace: @unchecked Sendable {
        private let lock = NSLock()
        private var _entries: [String] = []
        var entries: [String] { lock.withLock { _entries } }
        func append(_ entry: String) { lock.withLock { _entries.append(entry) } }
    }

    private func record(_ sut: TokenPagedComposition<Int, String>) -> Trace {
        let trace = Trace()
        sut.collectionChanged
            .sink { event in trace.append("collection:\(event.action)") }
            .store(in: &cancellables)
        sut.propertyChanged
            .sink { trace.append("property:\($0)") }
            .store(in: &cancellables)
        return trace
    }

    /// COL-094 — a failed load fails through the load command and changes nothing.
    func testCol094FailedLoadFailsThroughTheCommandAndChangesNothing() async throws {
        let backend = Backend()
        let sut = pager(backend)
        try await sut.loadMoreCommand.executeAsync()
        backend.setError(Offline())
        let trace = record(sut)
        sut.refreshCommand.canExecuteChanged
            .sink { trace.append("refresh:canExecuteChanged") }
            .store(in: &cancellables)

        do {
            try await sut.loadMoreCommand.executeAsync()
            XCTFail("load should rethrow the fetch failure")
        } catch is Offline {}

        XCTAssertEqual(sut.items, [1, 2])
        XCTAssertEqual(sut.currentToken, "t2")
        XCTAssertTrue(sut.hasMore)
        XCTAssertEqual(trace.entries, [])
        XCTAssertFalse(sut.loadMoreCommand.isExecuting)
    }

    /// COL-094 — a failed refresh fails through the refresh command and changes nothing.
    func testCol094FailedRefreshFailsThroughTheCommandAndChangesNothing() async throws {
        let backend = Backend()
        let sut = pager(backend)
        try await sut.loadMoreCommand.executeAsync()
        backend.setError(Offline())
        let trace = record(sut)
        sut.loadMoreCommand.canExecuteChanged
            .sink { trace.append("loadMore:canExecuteChanged") }
            .store(in: &cancellables)

        do {
            try await sut.refreshCommand.executeAsync()
            XCTFail("refresh should rethrow the fetch failure")
        } catch is Offline {}

        XCTAssertEqual(sut.items, [1, 2])
        XCTAssertEqual(sut.currentToken, "t2")
        XCTAssertTrue(sut.hasMore)
        XCTAssertEqual(trace.entries, [])
        XCTAssertFalse(sut.refreshCommand.isExecuting)
    }

    /// COL-094 — a load after a failed fetch commits normally.
    func testCol094LoadAfterAFailedFetchCommitsNormally() async throws {
        let backend = Backend()
        let sut = pager(backend)
        try await sut.loadMoreCommand.executeAsync()
        backend.setError(Offline())
        do {
            try await sut.loadMoreCommand.executeAsync()
            XCTFail("load should rethrow the fetch failure")
        } catch is Offline {}
        backend.setError(nil)

        try await sut.loadMoreCommand.executeAsync()

        XCTAssertEqual(sut.items, [1, 2, 3, 4])
        XCTAssertEqual(sut.currentToken, "t3")
    }

    /// COL-102 — a superseded load or refresh that fails reaches its own command.
    func testCol102FailedSupersededRunReachesItsOwnCommand() async throws {
        for loadIsOlder in [true, false] {
            try await assertFailedSupersededRun(loadIsOlder: loadIsOlder)
        }
    }

    private func assertFailedSupersededRun(loadIsOlder: Bool) async throws {
        let started = expectation(description: "fetch started")
        let held = HeldFirstFetch(started: started)
        let sut = TokenPagedComposition<Int, String>(
            fetchNext: { token in try await held.fetch(token) },
            pagesEqual: { $0 == $1 }
        )
        sut.restore([1], nextToken: "t1")
        let older = loadIsOlder ? sut.loadMoreCommand : sut.refreshCommand
        let newer = loadIsOlder ? sut.refreshCommand : sut.loadMoreCommand
        let errors = Trace()
        let reported = expectation(description: "failure reported")
        older.errors.sink {
            errors.append("older:\(type(of: $0))")
            reported.fulfill()
        }.store(in: &cancellables)
        newer.errors.sink { errors.append("newer:\(type(of: $0))") }.store(in: &cancellables)
        older.execute()
        await fulfillment(of: [started], timeout: 10)
        try await newer.executeAsync()
        XCTAssertTrue(older.isExecuting, "VMx does not cancel the superseded run")
        let trace = record(sut)
        newer.canExecuteChanged
            .sink { trace.append("newer:canExecuteChanged") }
            .store(in: &cancellables)

        held.fail()
        await fulfillment(of: [reported], timeout: 10)
        await older.whenIdle()

        XCTAssertEqual(errors.entries, ["older:Offline"])
        XCTAssertEqual(sut.items, loadIsOlder ? [7] : [1, 2])
        XCTAssertEqual(sut.currentToken, loadIsOlder ? "t7" : "t2")
        XCTAssertTrue(sut.hasMore)
        XCTAssertEqual(trace.entries, [])
    }
}
