//
// TokenPagedCompositionTests.swift — COL-024..COL-031.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import Combine
import XCTest

@testable import VMx

/// Errors a scripted COL-075 child throws from its construct or destruct hook.
private enum Col075Error: Error, Equatable {
    case constructFailed
    case destructFailed
}

/// A component whose construct or destruct hook throws on demand (COL-075).
private final class Col075Child: ComponentVMBase {
    init(_ name: String, constructError: Col075Error? = nil, destructError: Col075Error? = nil) {
        super.init(
            name: name,
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            onConstruct: { if let constructError { throw constructError } },
            onDestruct: { if let destructError { throw destructError } }
        )
    }
}

/// Hands out a scripted page sequence to the fetch of a COL-075 refresh test.
private final class Col075Pages: @unchecked Sendable {
    private let lock = NSLock()
    private var pages: [([ComponentVMBase], String?)]

    init(_ pages: [([ComponentVMBase], String?)]) {
        self.pages = pages
    }

    func next() -> ([ComponentVMBase], String?) {
        lock.withLock { pages.removeFirst() }
    }
}

/// A fixture item for the cleanupItem tests (COL-079..COL-081). Each instance is its own
/// ownership unit (ADR-0301).
private final class CleanupFixture {
    let name: String

    init(_ name: String) {
        self.name = name
    }
}

/// Records the cleanupItem calls and notifications of one test, in order.
private final class CleanupTrace: @unchecked Sendable {
    private let lock = NSLock()
    private var recorded: [String] = []

    func append(_ entry: String) {
        lock.withLock { recorded.append(entry) }
    }

    var entries: [String] {
        lock.withLock { recorded }
    }
}

final class TokenPagedCompositionTests: XCTestCase {
    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    /// COL-024 — token-paged initial state.
    func testCol024InitialState() {
        let sut = TokenPagedComposition<Int, String>(
            fetchNext: { token in token == nil ? ([1, 2], "next") : ([], nil) }
        )

        XCTAssertTrue(sut.items.isEmpty)
        XCTAssertNil(sut.currentToken)
        XCTAssertTrue(sut.hasMore)
        XCTAssertTrue(sut.loadMoreCommand.canExecute())
    }

    /// COL-025 — loadMore appends returned items and advances token.
    func testCol025LoadMoreAppendsAndAdvancesToken() async throws {
        var calls: [String?] = []
        let sut = TokenPagedComposition<Int, String>(fetchNext: { token in
            calls.append(token)
            return token == nil ? ([1, 2], "two") : ([3], nil)
        })

        try await sut.loadMoreCommand.executeAsync()
        XCTAssertEqual(sut.items, [1, 2])
        XCTAssertEqual(sut.currentToken, "two")
        XCTAssertTrue(sut.hasMore)

        try await sut.loadMoreCommand.executeAsync()
        XCTAssertEqual(sut.items, [1, 2, 3])
        XCTAssertNil(sut.currentToken)
        XCTAssertFalse(sut.hasMore)
        // Catalog COL-025: the later load passes the advanced token to fetchNext
        // (not merely "fetch ran twice").
        XCTAssertEqual(calls, [nil, "two"])
    }

    func testLoadMoreDoesNotMutateOrNotifyWhenDisposedDuringFetch() async throws {
        var continuation: CheckedContinuation<([Int], String?), Error>?
        let fetchStarted = expectation(description: "loadMore fetch started")
        let sut = TokenPagedComposition<Int, String>(fetchNext: { _ in
            try await withCheckedThrowingContinuation { cont in
                continuation = cont
                fetchStarted.fulfill()
            }
        })
        var collectionEvents = 0
        var propertyEvents = 0
        sut.collectionChanged.sink { _ in collectionEvents += 1 }.store(in: &cancellables)
        sut.propertyChanged.sink { _ in propertyEvents += 1 }.store(in: &cancellables)

        let run = Task { try await sut.loadMoreCommand.executeAsync() }
        await fulfillment(of: [fetchStarted], timeout: hangGuard)
        sut.dispose()
        continuation?.resume(returning: ([1, 2], "next"))
        try await run.value

        XCTAssertEqual(sut.items, [])
        XCTAssertNil(sut.currentToken)
        XCTAssertTrue(sut.hasMore)
        XCTAssertEqual(collectionEvents, 0)
        XCTAssertEqual(propertyEvents, 0)
    }

    func testAutoConstructReentrantDisposeDoesNotCommitOrFault() async throws {
        var sut: TokenPagedComposition<ComponentVM, String>!
        let child = try ComponentVM.builder()
            .name("child")
            .withNullServices()
            .onConstruct { sut.dispose() }
            .build()
        sut = TokenPagedComposition<ComponentVM, String>(
            fetchNext: { _ in ([child], "next") },
            autoConstructOnAdd: true
        )
        var collectionEvents = 0
        var propertyEvents = 0
        sut.collectionChanged.sink { _ in collectionEvents += 1 }.store(in: &cancellables)
        sut.propertyChanged.sink { _ in propertyEvents += 1 }.store(in: &cancellables)

        try await sut.loadMoreCommand.executeAsync()

        XCTAssertTrue(child.isConstructed)
        XCTAssertTrue(sut.items.isEmpty)
        XCTAssertNil(sut.currentToken)
        XCTAssertTrue(sut.hasMore)
        XCTAssertEqual(collectionEvents, 0)
        XCTAssertEqual(propertyEvents, 0)
    }

    /// COL-026 — terminal token disables loadMore.
    func testCol026TerminalTokenDisablesLoadMore() async throws {
        let sut = TokenPagedComposition<Int, String>(
            fetchNext: { _ in ([1], nil) }
        )

        try await sut.loadMoreCommand.executeAsync()

        XCTAssertFalse(sut.hasMore)
        XCTAssertFalse(sut.loadMoreCommand.canExecute())
    }

    /// Thread-safe fetch harness for the #1161 regressions (spec 21 §6.2,
    /// ADR-0169). Pages [1] and [101] load; then first-page fetches can be held.
    private final class TerminalAfterAdmissionHarness: @unchecked Sendable {
        let lock = NSLock()
        private var calls: [String?] = []
        private var holdFirstPages = 0
        private var held: [CheckedContinuation<([Int], String?), Error>] = []
        private var onHeld: [() -> Void] = []

        /// Holds the next first-page fetch and runs `started` once it is held.
        func holdNextFirstPage(_ started: @escaping () -> Void) {
            lock.withLock {
                holdFirstPages += 1
                onHeld.append(started)
            }
        }

        func fetch(_ token: String?) async throws -> ([Int], String?) {
            let hold = lock.withLock { () -> Bool in
                calls.append(token)
                guard token == nil, holdFirstPages > 0 else { return false }
                holdFirstPages -= 1
                return true
            }
            if hold {
                return try await withCheckedThrowingContinuation { continuation in
                    let started = lock.withLock { () -> () -> Void in
                        held.append(continuation)
                        return onHeld.removeFirst()
                    }
                    started()
                }
            }
            // Page 1. Before the fix a gated-out load refetched it here.
            return token == nil ? ([1], "1") : ([101], "2")
        }

        func takeHeld() -> CheckedContinuation<([Int], String?), Error>? {
            lock.withLock { held.isEmpty ? nil : held.removeFirst() }
        }

        var callCount: Int { lock.withLock { calls.count } }
        func calls(since start: Int) -> [String?] { lock.withLock { Array(calls[start...]) } }
    }

    /// Polls `condition` until it holds or `hangGuard` elapses, without
    /// blocking a Swift concurrency thread.
    private func eventually(_ condition: () -> Bool) async -> Bool {
        let deadline = Date().addingTimeInterval(hangGuard)
        while !condition() {
            if Date() >= deadline { return false }
            try? await Task.sleep(nanoseconds: 1_000_000)
        }
        return true
    }

    /// COL-026 / #1161 — after loadMore is admitted and before its body starts,
    /// a refresh commits a terminal page and a later refresh starts and holds
    /// its fetch. The gated-out load fetches nothing and supersedes nothing
    /// (spec 21 §6.2, ADR-0169), so the later refresh still commits its page.
    /// Before the fix the load refetched page 1, appended it and superseded
    /// the later refresh.
    ///
    /// `execute()` admits on the calling thread and fires `canExecuteChanged`
    /// there before the body task starts. A GCD thread calls it, so the
    /// admission window blocks that thread and never a Swift concurrency
    /// thread; the refreshes run on the cooperative pool meanwhile.
    func testCol026GatedOutLoadFetchesNothingAndDoesNotSupersedeALaterRefresh() async throws {
        let harness = TerminalAfterAdmissionHarness()
        let sut = TokenPagedComposition<Int, String>(fetchNext: harness.fetch)
        try await sut.loadMoreCommand.executeAsync()
        try await sut.loadMoreCommand.executeAsync()
        XCTAssertEqual(sut.items, [1, 101])
        XCTAssertEqual(sut.currentToken, "2")

        let callsBefore = harness.callCount
        let terminalHeld = expectation(description: "the terminal refresh fetch is held")
        harness.holdNextFirstPage { terminalHeld.fulfill() }
        sut.refreshCommand.execute()
        await fulfillment(of: [terminalHeld], timeout: hangGuard)

        let resets = SharedCounter()
        sut.collectionChanged.sink { _ in resets.increment() }.store(in: &cancellables)

        let window = WindowResults()
        var admission: AnyCancellable?
        admission = sut.loadMoreCommand.canExecuteChanged.sink { _ in
            // Runs on the admitting GCD thread. Leave the subject first, so
            // the refreshes' own notifications never wait for this window.
            admission?.cancel()
            harness.takeHeld()?.resume(returning: ([1, 101, 555], nil))
            window.terminalCommitted = Self.poll {
                !sut.refreshCommand.isExecuting && !sut.hasMore
            }
            let laterHeld = DispatchSemaphore(value: 0)
            harness.holdNextFirstPage { laterHeld.signal() }
            sut.refreshCommand.execute()
            window.laterRefreshHeld = laterHeld.wait(timeout: .now() + hangGuard)
        }
        defer { admission?.cancel() }

        let admitted = expectation(description: "loadMore was admitted")
        let boxedSut = UncheckedSendableBox(sut)
        DispatchQueue.global().async {
            boxedSut.value.loadMoreCommand.execute()
            admitted.fulfill()
        }
        await fulfillment(of: [admitted], timeout: hangGuard)
        XCTAssertEqual(window.terminalCommitted, true, "the terminal refresh did not commit")
        XCTAssertEqual(window.laterRefreshHeld, .success, "the later refresh did not start")
        let loadFinished = await eventually { !sut.loadMoreCommand.isExecuting }
        XCTAssertTrue(loadFinished, "the gated-out load did not finish")

        XCTAssertEqual(sut.items, [1, 101, 555])
        XCTAssertNil(sut.currentToken)
        XCTAssertFalse(sut.hasMore)
        XCTAssertEqual(
            harness.calls(since: callsBefore), [nil, nil],
            "only the two refreshes fetch; the gated-out load fetches nothing"
        )
        XCTAssertEqual(resets.value, 1, "only the terminal refresh has published a Reset")

        harness.takeHeld()?.resume(returning: ([7], "x"))
        let laterCommitted = await eventually {
            resets.value == 2 && !sut.refreshCommand.isExecuting
        }
        XCTAssertTrue(laterCommitted, "the later refresh did not commit")
        XCTAssertEqual(sut.items, [7])
        XCTAssertEqual(sut.currentToken, "x")
        XCTAssertTrue(sut.hasMore)
    }

    /// Polls `condition` on a non-concurrency thread until it holds or
    /// `hangGuard` elapses.
    private static func poll(_ condition: () -> Bool) -> Bool {
        let deadline = Date().addingTimeInterval(hangGuard)
        while !condition() {
            if Date() >= deadline { return false }
            Thread.sleep(forTimeInterval: 0.001)
        }
        return true
    }

    /// COL-027 — refresh clears and refetches first page.
    func testCol027RefreshRefetchesFirstPage() async throws {
        var pages: [([Int], String?)] = [([1, 2], "next"), ([9], nil)]
        let sut = TokenPagedComposition<Int, String>(fetchNext: { token in
            XCTAssertNil(token)
            return pages.removeFirst()
        })

        try await sut.loadMoreCommand.executeAsync()
        try await sut.refreshCommand.executeAsync()

        XCTAssertEqual(sut.items, [9])
        XCTAssertNil(sut.currentToken)
        XCTAssertFalse(sut.hasMore)
    }

    func testRefreshSupersedesAnOlderInFlightLoadMore() async throws {
        let gate = NSLock()
        var call = 0
        var loadContinuation: CheckedContinuation<([Int], String?), Error>?
        var refreshContinuation: CheckedContinuation<([Int], String?), Error>?
        let loadStarted = expectation(description: "loadMore fetch started")
        let refreshStarted = expectation(description: "refresh fetch started")
        let sut = TokenPagedComposition<Int, String>(fetchNext: { _ in
            try await withCheckedThrowingContinuation { continuation in
                gate.lock()
                defer { gate.unlock() }
                if call == 0 {
                    loadContinuation = continuation
                    loadStarted.fulfill()
                } else {
                    refreshContinuation = continuation
                    refreshStarted.fulfill()
                }
                call += 1
            }
        })

        let load = Task { try await sut.loadMoreCommand.executeAsync() }
        await fulfillment(of: [loadStarted], timeout: hangGuard)
        let refresh = Task { try await sut.refreshCommand.executeAsync() }
        await fulfillment(of: [refreshStarted], timeout: hangGuard)

        refreshContinuation?.resume(returning: ([9], "fresh"))
        try await refresh.value
        XCTAssertEqual(sut.items, [9])

        loadContinuation?.resume(returning: ([1], "stale"))
        try await load.value

        XCTAssertEqual(sut.items, [9])
        XCTAssertEqual(sut.currentToken, "fresh")
    }

    func testRefreshDoesNotMutateOrNotifyWhenDisposedDuringFetch() async throws {
        var continuation: CheckedContinuation<([Int], String?), Error>?
        let fetchStarted = expectation(description: "refresh fetch started")
        let sut = TokenPagedComposition<Int, String>(fetchNext: { _ in
            try await withCheckedThrowingContinuation { cont in
                continuation = cont
                fetchStarted.fulfill()
            }
        })
        var collectionEvents = 0
        var propertyEvents = 0
        sut.collectionChanged.sink { _ in collectionEvents += 1 }.store(in: &cancellables)
        sut.propertyChanged.sink { _ in propertyEvents += 1 }.store(in: &cancellables)

        let run = Task { try await sut.refreshCommand.executeAsync() }
        await fulfillment(of: [fetchStarted], timeout: hangGuard)
        sut.dispose()
        continuation?.resume(returning: ([9], nil))
        try await run.value

        XCTAssertEqual(sut.items, [])
        XCTAssertNil(sut.currentToken)
        XCTAssertTrue(sut.hasMore)
        XCTAssertEqual(collectionEvents, 0)
        XCTAssertEqual(propertyEvents, 0)
    }

    func testRefreshComparerReentrantDisposeDoesNotCommitOrDeadlock() async throws {
        var sut: TokenPagedComposition<Int, String>!
        sut = TokenPagedComposition<Int, String>(
            fetchNext: { _ in ([1], "next") },
            pagesEqual: { left, right in
                sut.dispose()
                return left == right
            }
        )

        try await sut.refreshCommand.executeAsync()

        XCTAssertEqual(sut.items, [])
        XCTAssertNil(sut.currentToken)
        XCTAssertTrue(sut.hasMore)
    }

    /// COL-028 — refresh dedup guard suppresses redundant mutation.
    func testCol028RefreshDedupSuppressesRedundantMutation() async throws {
        let sut = TokenPagedComposition<Int, String>(
            fetchNext: { _ in ([1, 2], "next") },
            pagesEqual: { $0 == $1 }
        )
        var events = 0
        sut.collectionChanged.sink { _ in events += 1 }.store(in: &cancellables)

        try await sut.loadMoreCommand.executeAsync()
        try await sut.refreshCommand.executeAsync()

        XCTAssertEqual(sut.items, [1, 2])
        XCTAssertEqual(events, 1)
    }

    /// COL-029 — collectionChanged uses reset events.
    func testCol029CollectionChangedUsesReset() async throws {
        let sut = TokenPagedComposition<Int, String>(
            fetchNext: { _ in ([1, 2], nil) }
        )
        var actions: [CollectionChangedAction] = []
        sut.collectionChanged.sink { actions.append($0.action) }.store(in: &cancellables)

        try await sut.loadMoreCommand.executeAsync()

        XCTAssertEqual(actions, [.reset])
    }

    func testCollectionObserverReentrantDisposeStopsLaterNotifications() async throws {
        let sut = TokenPagedComposition<Int, String>(
            fetchNext: { _ in ([1], nil) }
        )
        var propertyEvents: [String] = []
        sut.collectionChanged.sink { _ in sut.dispose() }.store(in: &cancellables)
        sut.propertyChanged.sink { propertyEvents.append($0) }.store(in: &cancellables)

        try await sut.loadMoreCommand.executeAsync()

        XCTAssertEqual(sut.items, [1])
        XCTAssertEqual(propertyEvents, [])
    }

    /// COL-030 — autoConstructOnAdd constructs component VMs added by a page.
    /// Catalog: the added VMs are constructed BEFORE subscribers observe the
    /// reset, so construction is checked inside the observer.
    func testCol030AutoConstructsAddedComponentVMs() async throws {
        let first = try ComponentVM.builder().name("first").withNullServices().build()
        let second = try ComponentVM.builder().name("second").withNullServices().build()
        let sut = TokenPagedComposition<ComponentVM, String>(
            fetchNext: { _ in ([first, second], nil) },
            autoConstructOnAdd: true
        )
        var resetsObserved = 0
        var constructedAtReset: [Bool] = []
        sut.collectionChanged.sink { event in
            guard event.action == .reset else { return }
            resetsObserved += 1
            constructedAtReset = [first.isConstructed, second.isConstructed]
        }.store(in: &cancellables)

        try await sut.loadMoreCommand.executeAsync()

        XCTAssertEqual(resetsObserved, 1)
        XCTAssertEqual(
            constructedAtReset, [true, true],
            "children must be Constructed before subscribers see the Reset")
        XCTAssertTrue(first.isConstructed)
        XCTAssertTrue(second.isConstructed)
    }

    /// COL-075 — a failed auto-construct load rolls the page back and publishes nothing.
    /// Catalog: the second of three construct hooks throws, so the load throws. The
    /// first item, which the load constructed, is Destructed and the third never
    /// constructs. Items, the token and hasMore are unchanged, and no Reset or
    /// property event is sent.
    func testCol075FailedAutoConstructLoadRollsBackThePage() async throws {
        let first = Col075Child("first")
        let second = Col075Child("second", constructError: .constructFailed)
        let third = Col075Child("third")
        let page: [ComponentVMBase] = [first, second, third]
        let sut = TokenPagedComposition<ComponentVMBase, String>(
            fetchNext: { _ in (page, "next") },
            autoConstructOnAdd: true
        )
        var resets = 0
        var propertyEvents: [String] = []
        sut.collectionChanged.sink { event in
            if event.action == .reset { resets += 1 }
        }.store(in: &cancellables)
        sut.propertyChanged.sink { propertyEvents.append($0) }.store(in: &cancellables)

        do {
            try await sut.loadMoreCommand.executeAsync()
            XCTFail("a failed construct must fail the load")
        } catch {
            XCTAssertEqual(error as? Col075Error, .constructFailed)
        }

        XCTAssertEqual(sut.items.count, 0)
        XCTAssertNil(sut.currentToken)
        XCTAssertTrue(sut.hasMore)
        XCTAssertEqual(resets, 0)
        XCTAssertEqual(propertyEvents, [])
        XCTAssertEqual(
            [first.status, second.status, third.status],
            [.destructed, .destructed, .destructed]
        )
    }

    /// COL-075 — a failed auto-construct refresh keeps the accumulator and publishes nothing.
    /// Catalog: a refresh that replaces the accumulator constructs its fresh page. When
    /// one construct throws, the refresh throws, the fresh items it constructed are
    /// Destructed, and Items, the token and the notifications are unchanged.
    func testCol075FailedAutoConstructRefreshKeepsTheAccumulator() async throws {
        let kept = Col075Child("kept")
        let fresh = [
            Col075Child("fresh-1"),
            Col075Child("fresh-2", constructError: .constructFailed),
            Col075Child("fresh-3"),
        ]
        let pages = Col075Pages([([kept], "next"), (fresh, nil)])
        let sut = TokenPagedComposition<ComponentVMBase, String>(
            fetchNext: { _ in pages.next() },
            autoConstructOnAdd: true
        )
        try await sut.loadMoreCommand.executeAsync()
        var resets = 0
        var propertyEvents: [String] = []
        sut.collectionChanged.sink { event in
            if event.action == .reset { resets += 1 }
        }.store(in: &cancellables)
        sut.propertyChanged.sink { propertyEvents.append($0) }.store(in: &cancellables)

        do {
            try await sut.refreshCommand.executeAsync()
            XCTFail("a failed construct must fail the refresh")
        } catch {
            XCTAssertEqual(error as? Col075Error, .constructFailed)
        }

        XCTAssertEqual(sut.items.count, 1)
        XCTAssertTrue(sut.items.first === kept)
        XCTAssertEqual(sut.currentToken, "next")
        XCTAssertEqual(resets, 0)
        XCTAssertEqual(propertyEvents, [])
        XCTAssertEqual(fresh.map(\.status), [.destructed, .destructed, .destructed])
        XCTAssertEqual(kept.status, .constructed)
    }

    /// COL-075 — a failed auto-construct load keeps an item constructed before it.
    /// Catalog: an item that was Constructed before the load keeps that status when a
    /// later construct fails. Only the item the load constructed is Destructed.
    func testCol075FailedAutoConstructLoadKeepsAnItemConstructedBeforeIt() async throws {
        let prior = Col075Child("prior")
        try prior.construct()
        let fresh = Col075Child("fresh")
        let bad = Col075Child("bad", constructError: .constructFailed)
        let sut = TokenPagedComposition<ComponentVMBase, String>(
            fetchNext: { _ in ([prior, fresh, bad], nil) },
            autoConstructOnAdd: true
        )

        do {
            try await sut.loadMoreCommand.executeAsync()
            XCTFail("a failed construct must fail the load")
        } catch {
            XCTAssertEqual(error as? Col075Error, .constructFailed)
        }

        XCTAssertEqual(sut.items.count, 0)
        XCTAssertEqual(prior.status, .constructed)
        XCTAssertEqual(fresh.status, .destructed)
        XCTAssertEqual(bad.status, .destructed)
    }

    /// COL-075 — a failed rollback throws the rollback failure once, with both errors.
    /// Catalog: the first item constructs, then the second construct fails. The rollback
    /// destruct of the first item also fails, so the load throws a ContainerRollbackError
    /// that keeps the construct failure as its original error and the destruct failure
    /// as its compensation error. Nothing is committed.
    func testCol075FailedRollbackThrowsTheRollbackFailureOnce() async throws {
        let stuck = Col075Child("stuck", destructError: .destructFailed)
        let bad = Col075Child("bad", constructError: .constructFailed)
        let sut = TokenPagedComposition<ComponentVMBase, String>(
            fetchNext: { _ in ([stuck, bad], "next") },
            autoConstructOnAdd: true
        )

        do {
            try await sut.loadMoreCommand.executeAsync()
            XCTFail("a failed rollback must fail the load")
        } catch let rollback as ContainerRollbackError {
            XCTAssertEqual(rollback.originalError as? Col075Error, .constructFailed)
            XCTAssertEqual(rollback.compensationError as? Col075Error, .destructFailed)
        } catch {
            XCTFail("expected ContainerRollbackError, got \(error)")
        }

        XCTAssertEqual(sut.items.count, 0)
        XCTAssertNil(sut.currentToken)
    }

    /// COL-031 — PagedComposition observes CompositeVM collection changes.
    func testCol031PagedCompositionObservesCompositeChanges() throws {
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("source")
            .withNullServices()
            .children { [] }
            .build()
        let sut = PagedComposition<ComponentVM>(sourceComposite: composite, pageSize: 2)
        var seen: [String] = []
        sut.propertyChanged.sink { seen.append($0) }.store(in: &cancellables)

        composite.add(try ComponentVM.builder().name("a").withNullServices().build())

        XCTAssertEqual(sut.pageCount, 1)
        XCTAssertTrue(seen.contains("items"))
    }

    /// COL-077 — a token pager never disposes the items it holds or drops.
    func testCol077TokenPagerNeverDisposesItsItems() async throws {
        let a1 = try ComponentVM.builder().name("a1").withNullServices().build()
        let a2 = try ComponentVM.builder().name("a2").withNullServices().build()
        let b1 = try ComponentVM.builder().name("b1").withNullServices().build()
        let b2 = try ComponentVM.builder().name("b2").withNullServices().build()
        var pages: [([ComponentVM], String?)] = [([a1, a2], "next"), ([b1, b2], nil)]
        let sut = TokenPagedComposition<ComponentVM, String>(
            fetchNext: { _ in pages.removeFirst() },
            autoConstructOnAdd: true
        )

        try await sut.loadMoreCommand.executeAsync()
        try await sut.refreshCommand.executeAsync()

        XCTAssertEqual(a1.status, .constructed)
        XCTAssertEqual(a2.status, .constructed)
        sut.dispose()
        sut.dispose()
        XCTAssertEqual(
            [a1, a2, b1, b2].map(\.status),
            [.constructed, .constructed, .constructed, .constructed])
    }

    /// COL-078 — a token-paged load of an empty page publishes no Reset.
    func testCol078EmptyPagePublishesNoReset() async throws {
        let sut = TokenPagedComposition<Int, String>(
            fetchNext: { _ in ([], nil) }
        )
        var events: [String] = []
        sut.collectionChanged.sink { _ in events.append("reset") }.store(in: &cancellables)
        sut.propertyChanged.sink { events.append($0) }.store(in: &cancellables)

        try await sut.loadMoreCommand.executeAsync()

        XCTAssertEqual(events, ["items", "currentToken", "hasMore"])
        XCTAssertFalse(sut.hasMore)
    }

    /// COL-079 — cleanupItem runs once for each displaced and each held item
    func testCol079CleanupItemRunsOncePerDisplacedAndHeldItem() async throws {
        let trace = CleanupTrace()
        var pages: [([CleanupFixture], String?)] = [
            ([CleanupFixture("a1"), CleanupFixture("a2")], "t1"),
            ([CleanupFixture("b1"), CleanupFixture("b2")], nil),
        ]
        let sut = TokenPagedComposition<CleanupFixture, String>(
            fetchNext: { _ in pages.removeFirst() },
            autoConstructOnAdd: false,
            pagesEqual: { _, _ in false },
            cleanupItem: { trace.append($0.name) }
        )

        try await sut.loadMoreCommand.executeAsync()
        try await sut.refreshCommand.executeAsync()
        XCTAssertEqual(trace.entries, ["a1", "a2"])

        sut.dispose()
        XCTAssertEqual(trace.entries, ["a1", "a2", "b1", "b2"])
        sut.dispose()
        XCTAssertEqual(trace.entries, ["a1", "a2", "b1", "b2"])
    }

    /// COL-080 — cleanupItem runs once for each fetched item that is not committed
    func testCol080RetainedRefreshPageIsReleasedOnce() async throws {
        let trace = CleanupTrace()
        var pages: [([CleanupFixture], String?)] = [
            ([CleanupFixture("a1"), CleanupFixture("a2")], "t1"),
            ([CleanupFixture("a1")], "t2"),
        ]
        let sut = TokenPagedComposition<CleanupFixture, String>(
            fetchNext: { _ in pages.removeFirst() },
            autoConstructOnAdd: false,
            pagesEqual: { fetched, held in fetched.map(\.name) == held.map(\.name) },
            cleanupItem: { trace.append($0.name) }
        )

        try await sut.loadMoreCommand.executeAsync()
        try await sut.refreshCommand.executeAsync()

        XCTAssertEqual(sut.items.map(\.name), ["a1", "a2"])
        XCTAssertEqual(sut.currentToken, "t1")
        XCTAssertEqual(trace.entries, ["a1"])
    }

    /// COL-080 — cleanupItem runs once for each fetched item that is not committed
    func testCol080StaleLoadPageIsReleasedOnce() async throws {
        let trace = CleanupTrace()
        let gate = NSLock()
        var call = 0
        var loadContinuation: CheckedContinuation<([CleanupFixture], String?), Error>?
        var refreshContinuation: CheckedContinuation<([CleanupFixture], String?), Error>?
        let loadStarted = expectation(description: "loadMore fetch started")
        let refreshStarted = expectation(description: "refresh fetch started")
        let sut = TokenPagedComposition<CleanupFixture, String>(
            fetchNext: { _ in
                try await withCheckedThrowingContinuation { continuation in
                    gate.lock()
                    defer { gate.unlock() }
                    if call == 0 {
                        loadContinuation = continuation
                        loadStarted.fulfill()
                    } else {
                        refreshContinuation = continuation
                        refreshStarted.fulfill()
                    }
                    call += 1
                }
            },
            autoConstructOnAdd: false,
            pagesEqual: { _, _ in false },
            cleanupItem: { trace.append($0.name) }
        )

        let load = Task { try await sut.loadMoreCommand.executeAsync() }
        await fulfillment(of: [loadStarted], timeout: hangGuard)
        let refresh = Task { try await sut.refreshCommand.executeAsync() }
        await fulfillment(of: [refreshStarted], timeout: hangGuard)

        refreshContinuation?.resume(
            returning: ([CleanupFixture("b1"), CleanupFixture("b2")], "fresh"))
        try await refresh.value
        loadContinuation?.resume(returning: ([CleanupFixture("s1")], "stale"))
        try await load.value

        XCTAssertEqual(sut.items.map(\.name), ["b1", "b2"])
        XCTAssertEqual(trace.entries, ["s1"])
    }

    /// COL-080 — cleanupItem runs once for each fetched item that is not committed
    func testCol080PostDisposePageIsReleasedOnce() async throws {
        let trace = CleanupTrace()
        var composition: TokenPagedComposition<CleanupFixture, String>?
        let sut = TokenPagedComposition<CleanupFixture, String>(
            fetchNext: { _ in
                composition?.dispose()
                return ([CleanupFixture("late")], "next")
            },
            autoConstructOnAdd: false,
            pagesEqual: { _, _ in false },
            cleanupItem: { trace.append($0.name) }
        )
        composition = sut

        // The fetch disposes the composition, so the command may report a cancellation.
        // The released page is the assertion here, not the command's result.
        _ = try? await sut.loadMoreCommand.executeAsync()

        XCTAssertEqual(sut.items.count, 0)
        XCTAssertEqual(trace.entries, ["late"])
    }

    /// COL-080 — cleanupItem runs once for each fetched item that is not committed
    func testCol080RolledBackAutoConstructPageIsReleasedAfterRollback() async throws {
        let trace = CleanupTrace()
        let first = Col075Child("first")
        let second = Col075Child("second", constructError: .constructFailed)
        let page: [ComponentVMBase] = [first, second]
        let sut = TokenPagedComposition<ComponentVMBase, String>(
            fetchNext: { _ in (page, "next") },
            autoConstructOnAdd: true,
            pagesEqual: { _, _ in false },
            cleanupItem: { item in
                let rolledBack = item.status == .destructed
                trace.append("\(item.name):\(rolledBack ? "rolled-back" : "live")")
            }
        )

        do {
            try await sut.loadMoreCommand.executeAsync()
            XCTFail("a failed construct must fail the load")
        } catch {
            XCTAssertEqual(error as? Col075Error, .constructFailed)
        }

        XCTAssertEqual(trace.entries, ["first:rolled-back", "second:rolled-back"])
    }

    /// COL-081 — a failing cleanupItem skips no later cleanup. Swift's callback cannot
    /// throw, so this test asserts the order of the calls only.
    func testCol081CleanupRunsAfterTheNotificationStepsInOrder() async throws {
        let trace = CleanupTrace()
        var pages: [([CleanupFixture], String?)] = [
            ([CleanupFixture("a1"), CleanupFixture("a2")], "t1"),
            ([CleanupFixture("b1"), CleanupFixture("b2")], "t2"),
        ]
        let sut = TokenPagedComposition<CleanupFixture, String>(
            fetchNext: { _ in pages.removeFirst() },
            autoConstructOnAdd: false,
            pagesEqual: { _, _ in false },
            cleanupItem: { trace.append("cleanup:\($0.name)") }
        )
        try await sut.loadMoreCommand.executeAsync()
        sut.collectionChanged.sink { _ in trace.append("reset") }.store(in: &cancellables)
        sut.propertyChanged.sink { trace.append("property:\($0)") }.store(in: &cancellables)

        try await sut.refreshCommand.executeAsync()

        XCTAssertEqual(
            trace.entries,
            [
                "reset",
                "property:items",
                "property:currentToken",
                "property:hasMore",
                "cleanup:a1",
                "cleanup:a2",
            ]
        )
        XCTAssertEqual(sut.items.map(\.name), ["b1", "b2"])
    }
}

/// A counter that is safe to update from any thread.
private final class SharedCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0

    var value: Int { lock.withLock { count } }
    func increment() { lock.withLock { count += 1 } }
}

/// What the admission window observed, read after the admitting thread
/// returns.
private final class WindowResults: @unchecked Sendable {
    private let lock = NSLock()
    private var _terminalCommitted: Bool?
    private var _laterRefreshHeld: DispatchTimeoutResult?

    var terminalCommitted: Bool? {
        get { lock.withLock { _terminalCommitted } }
        set { lock.withLock { _terminalCommitted = newValue } }
    }

    var laterRefreshHeld: DispatchTimeoutResult? {
        get { lock.withLock { _laterRefreshHeld } }
        set { lock.withLock { _laterRefreshHeld = newValue } }
    }
}
