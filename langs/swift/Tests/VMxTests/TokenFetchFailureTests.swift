import Combine
//
// TokenFetchFailureTests.swift — COL-094: a failed token-page fetch fails
// through the command that triggered it, changes no state, and publishes
// nothing (spec 21 §6.2).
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
}
