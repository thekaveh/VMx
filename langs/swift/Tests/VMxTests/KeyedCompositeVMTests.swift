//
// KeyedCompositeVMTests.swift — KEYED-001..KEYED-005, and the edge cases of
// `KeyedCompositeVM` that no conformance ID covers.
//
// See spec/06-composite-vm.md §10 and ADR-0452.
//
import Combine
import XCTest

@testable import VMx

private struct PageFailure: Error, Equatable {
    let reason: String
}

/// A child that records its construct, destruct and dispose hooks.
private final class Page: ComponentVM {
    var failsConstruct = false
    var failsDestruct = false
    var onDestruct: (() throws -> Void)?
    var onDispose: (() -> Void)?
    private let log: ReactiveLog<String>

    init(_ name: String, hub: MessageHub, log: ReactiveLog<String>) {
        self.log = log
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    override func _onConstruct() throws {
        log.append("construct \(name)")
        if failsConstruct { throw PageFailure(reason: "construct \(name)") }
    }

    override func _onDestruct() throws {
        log.append("destruct \(name)")
        if failsDestruct { throw PageFailure(reason: "destruct \(name)") }
        try onDestruct?()
    }

    override func _onDispose() {
        log.append("dispose \(name)")
        onDispose?()
    }
}

private typealias Pages = KeyedCompositeVM<String, Page>

final class KeyedCompositeVMTests: XCTestCase {
    private let hub = MessageHub()
    private let log = ReactiveLog<String>()
    private var created: [String] = []
    private var cancellables = Set<AnyCancellable>()

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    private func page(_ name: String) -> Page { Page(name, hub: hub, log: log) }

    private func create(_ key: String) -> Page {
        created.append(key)
        return page(key)
    }

    /// A Constructed composite, whose hub messages go to the log.
    private func pages(_ retention: KeyedRetention? = nil) throws -> Pages {
        let immediate = ImmediateDispatcher.shared
        let pages =
            retention.map { Pages(name: "pages", hub: hub, dispatcher: immediate, retention: $0) }
            ?? Pages(name: "pages", hub: hub, dispatcher: immediate)
        try pages.construct()
        hub.messages
            .sink { [log, weak pages] message in
                guard let pages, message.senderObject === pages else { return }
                if let change = message as? CollectionChangedMessage<ComponentVMBase> {
                    log.append("\(change.action)")
                }
                if let change = message as? PropertyChangedMessage {
                    log.append(change.propertyName)
                }
            }
            .store(in: &cancellables)
        return pages
    }

    private func composite() -> CompositeVM<Page> {
        CompositeVM(name: "other", hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private func assertPages(
        _ pages: CompositeVM<Page>, _ expected: [Page], file: StaticString = #filePath,
        line: UInt = #line
    ) {
        XCTAssertTrue(
            pages.snapshot().elementsEqual(expected, by: { $0 === $1 }),
            "the children are \(pages.map(\.name))", file: file, line: line)
    }

    /// Runs `action` once, at the next `current` message of `pages`.
    private func atNextCurrent(_ pages: Pages, _ action: @escaping (Pages) -> Void) {
        var done = false
        hub.messages
            .sink { [weak pages] message in
                guard !done, let pages, message.senderObject === pages,
                    (message as? PropertyChangedMessage)?.propertyName == "current"
                else { return }
                done = true
                action(pages)
            }
            .store(in: &cancellables)
    }

    private func assertBusy(_ pages: Pages, file: StaticString = #filePath, line: UInt = #line) {
        let busy = KeyedCompositeError.operationInProgress
        XCTAssertThrowsError(try pages.open("d", create: create), file: file, line: line) {
            XCTAssertEqual($0 as? KeyedCompositeError, busy, file: file, line: line)
        }
        XCTAssertThrowsError(try pages.close("a"), file: file, line: line) {
            XCTAssertEqual($0 as? KeyedCompositeError, busy, file: file, line: line)
        }
    }

    // ── KEYED-001 ───────────────────────────────────────────────────────

    /// KEYED-001 — Open selects the child of a key, or creates, adds and selects a new one
    func testKeyed001OpensFindsAndSelectsOneChildPerKey() throws {
        let pages = try pages(.retainAll)
        var seen: [Page?] = []
        pages.collectionChanged
            .sink { [unowned pages] _ in seen.append(pages.get("a")) }
            .store(in: &cancellables)

        let a = try pages.open("a", create: create)

        XCTAssertEqual(created, ["a"])
        assertPages(pages, [a])
        XCTAssertEqual(a.status, .constructed)
        XCTAssertTrue(pages.current === a)
        XCTAssertEqual(pages.activeKey, "a")
        XCTAssertTrue(pages.get("a") === a)
        XCTAssertEqual(seen.count, 1)
        XCTAssertTrue(seen.first.flatMap { $0 } === a)
        XCTAssertNil(pages.get("b"))

        try pages.open("b", create: create)
        XCTAssertEqual(pages.activeKey, "b")
        XCTAssertTrue(try pages.open("a", create: create) === a)
        XCTAssertEqual(created, ["a", "b"])
        XCTAssertTrue(pages.current === a)
        XCTAssertEqual(pages.activeKey, "a")

        let unkeyed = page("u")
        pages.add(unkeyed)
        pages.current = unkeyed
        XCTAssertNil(pages.activeKey)

        pages.current = nil
        XCTAssertNil(pages.activeKey)
        XCTAssertEqual(pages.map(\.name), ["a", "b", "u"])
        pages.dispose()
    }

    /// KEYED-001 — a key can open before the construct
    func testKeyed001OpensAKeyBeforeTheConstruct() throws {
        let pages = Pages(name: "pages", hub: hub, dispatcher: ImmediateDispatcher.shared)

        let a = try pages.open("a", create: create)
        XCTAssertTrue(pages.current === a)
        XCTAssertEqual(a.status, .destructed)

        try pages.construct()
        XCTAssertTrue(pages.current === a)
        XCTAssertEqual(a.status, .constructed)
        pages.dispose()
    }

    // ── KEYED-002 ───────────────────────────────────────────────────────

    /// KEYED-002 — DisposeInactive ends the previous child after the switch, and RetainAll keeps it
    func testKeyed002EndsThePreviousChildAfterTheSwitch() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        _ = log.take()

        let b = try pages.open("b", create: create)

        XCTAssertEqual(
            log.take(), ["construct b", "add", "current", "remove", "destruct a", "dispose a"])
        XCTAssertEqual(a.status, .disposed)
        assertPages(pages, [b])
        XCTAssertNil(pages.get("a"))
        XCTAssertTrue(pages.current === b)
        pages.dispose()
    }

    /// KEYED-002 — an open ends only the child that it replaces
    func testKeyed002EndsOnlyTheChildThatAnOpenReplaces() throws {
        let pages = try pages()
        let b = try pages.open("b", create: create)
        pages.current = nil
        let c = try pages.open("c", create: create)
        XCTAssertEqual(b.status, .constructed)
        XCTAssertTrue(pages.get("b") === b)

        pages.current = b
        XCTAssertEqual(c.status, .constructed)
        XCTAssertTrue(pages.get("c") === c)

        created = []
        XCTAssertTrue(try pages.open("c", create: create) === c)
        XCTAssertEqual(created, [])
        XCTAssertEqual(b.status, .disposed)
        assertPages(pages, [c])

        var returned = false
        hub.messages
            .sink { [unowned pages] message in
                guard !returned, message.senderObject === pages, message is PropertyChangedMessage
                else { return }
                returned = true
                pages.current = c
            }
            .store(in: &cancellables)
        let d = try pages.open("d", create: create)
        XCTAssertTrue(pages.current === c)
        XCTAssertEqual(c.status, .constructed)
        XCTAssertEqual(pages.activeKey, "c")
        assertPages(pages, [c, d])
        pages.dispose()
    }

    /// KEYED-002 — an open ends the child that was active before a destruct
    func testKeyed002EndsTheChildThatWasActiveBeforeADestruct() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        try pages.destruct()
        let b = try pages.open("b", create: create)
        try pages.construct()

        XCTAssertEqual(a.status, .disposed)
        assertPages(pages, [b])
        XCTAssertNil(pages.get("a"))
        XCTAssertTrue(pages.current === b)
        XCTAssertEqual(b.status, .constructed)
        pages.dispose()
    }

    /// KEYED-002 — RetainAll keeps the previous child and its key
    func testKeyed002RetainAllKeepsThePreviousChild() throws {
        let pages = try pages(.retainAll)
        let a = try pages.open("a", create: create)
        let b = try pages.open("b", create: create)

        XCTAssertEqual(a.status, .constructed)
        XCTAssertTrue(pages.current === b)
        assertPages(pages, [a, b])
        XCTAssertTrue(pages.get("a") === a)
        pages.dispose()
    }

    // ── KEYED-003 ───────────────────────────────────────────────────────

    /// KEYED-003 — A failed create or construct keeps the previous child
    func testKeyed003AFailedCreateOrAddKeepsThePreviousChild() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        let other = composite()
        let owned = page("owned")
        owned.failsConstruct = true
        other.add(owned)
        let failing = page("b")
        failing.failsConstruct = true

        func isConstructFailure(_ error: Error, _ name: String) -> Bool {
            guard case ContainerOwnershipError.attachmentFailed(let inner) = error else {
                return false
            }
            return inner as? PageFailure == PageFailure(reason: "construct \(name)")
        }
        let cases: [(create: (String) throws -> Page, isExpected: (Error) -> Bool)] = [
            (
                { _ in throw PageFailure(reason: "create") },
                { $0 as? PageFailure == PageFailure(reason: "create") }
            ),
            ({ _ in failing }, { isConstructFailure($0, "b") }),
            (
                { _ in a },
                {
                    if case ContainerOwnershipError.duplicate = $0 { return true }
                    return false
                }
            ),
            ({ _ in owned }, { isConstructFailure($0, "owned") }),
        ]
        for (create, isExpected) in cases {
            _ = log.take()
            XCTAssertThrowsError(try pages.open("b", create: create)) {
                XCTAssertTrue(isExpected($0), "\($0)")
            }

            assertPages(pages, [a])
            XCTAssertTrue(pages.current === a)
            XCTAssertEqual(a.status, .constructed)
            XCTAssertEqual(pages.activeKey, "a")
            XCTAssertTrue(pages.get("a") === a)
            XCTAssertNil(pages.get("b"))
            XCTAssertTrue(Set(log.take()).isDisjoint(with: ["add", "remove", "current"]))
        }

        XCTAssertEqual(failing.status, .disposed)
        XCTAssertNil(failing._ownershipParent)
        assertPages(other, [owned])
        XCTAssertEqual(owned.status, .destructed)
        pages.dispose()
        other.dispose()
    }

    /// KEYED-003 — a failure of the leave is thrown when the switch is complete
    func testKeyed003AFailureOfTheLeaveIsThrownAfterTheSwitch() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        a.failsDestruct = true

        XCTAssertThrowsError(try pages.open("b", create: create)) {
            XCTAssertEqual($0 as? PageFailure, PageFailure(reason: "destruct a"))
        }

        XCTAssertEqual(pages.map(\.name), ["b"])
        XCTAssertEqual(pages.activeKey, "b")
        XCTAssertNotNil(pages.current)
        XCTAssertTrue(pages.current === pages.get("b"))
        XCTAssertEqual(a.status, .disposed)
        pages.dispose()
    }

    // ── KEYED-004 ───────────────────────────────────────────────────────

    /// KEYED-004 — Close ends a child, and a child that leaves in another way loses its key
    func testKeyed004CloseEndsAChildAndOtherLeavesDropTheKey() throws {
        let pages = try pages(.retainAll)
        let opened = try "abcdef".map { try pages.open(String($0), create: create) }
        let (a, b, c, d, e, f) = (opened[0], opened[1], opened[2], opened[3], opened[4], opened[5])
        _ = log.take()

        XCTAssertFalse(try pages.close("x"))
        XCTAssertTrue(try pages.close("a"))
        XCTAssertTrue(try pages.close("f"))
        XCTAssertEqual(
            log.take(),
            [
                "remove", "destruct a", "dispose a", "current", "remove", "destruct f",
                "dispose f",
            ])
        XCTAssertEqual([a.status, f.status], [.disposed, .disposed])
        assertPages(pages, [b, c, d, e])
        XCTAssertNil(pages.current)
        XCTAssertNil(pages.activeKey)

        XCTAssertTrue(pages.remove(b))
        XCTAssertNil(pages.get("b"))
        pages.replace(at: 0, with: page("n"))
        XCTAssertNil(pages.get("c"))
        let other = composite()
        other.add(d)
        XCTAssertNil(pages.get("d"))
        XCTAssertTrue(pages.get("e") === e)
        pages.clear()
        XCTAssertNil(pages.get("e"))
        XCTAssertTrue([b, c, d, e].allSatisfy { $0.status == .constructed })

        for page in [b, c, d, e] { pages.add(page) }
        pages.current = d
        XCTAssertTrue("bcde".allSatisfy { pages.get(String($0)) == nil })
        XCTAssertNil(pages.activeKey)
        created = []
        try pages.open("b", create: create)
        XCTAssertEqual(created, ["b"])

        pages.dispose()
        XCTAssertNil(pages.get("b"))
        XCTAssertNil(pages.activeKey)
        XCTAssertFalse(try pages.close("b"))
        let late = page("late")
        XCTAssertThrowsError(try pages.open("b", create: { _ in late })) {
            guard case ContainerOwnershipError.attachmentFailed(let inner) = $0 else {
                return XCTFail("\($0)")
            }
            XCTAssertTrue(inner is ContainerDisposalAdmissionError)
        }
        XCTAssertEqual(late.status, .disposed)
        other.dispose()
    }

    // ── KEYED-005 ───────────────────────────────────────────────────────

    /// KEYED-005 — One Open or Close at a time, and a reconstruct restores the active key
    func testKeyed005OneOpenOrCloseRunsAtATime() throws {
        let pages = try pages(.retainAll)
        let a = try pages.open("a", create: create)

        let b = try pages.open("b") {
            assertBusy(pages)
            return create($0)
        }
        XCTAssertEqual(created, ["a", "b"])
        XCTAssertTrue(pages.get("a") === a)
        XCTAssertTrue(pages.current === b)

        let shared = SharedValue(pages)
        let failures = SharedValue<[KeyedCompositeError?]>([])
        try pages.open("c") {
            let done = DispatchSemaphore(value: 0)
            Thread.detachNewThread {
                let calls: [() throws -> Void] = [
                    { try shared.value.open("d") { _ in throw PageFailure(reason: "create ran") } },
                    { try shared.value.close("a") },
                ]
                failures.value = calls.map { call in
                    do { try call() } catch { return error as? KeyedCompositeError }
                    return nil
                }
                done.signal()
            }
            XCTAssertEqual(done.wait(timeout: .now() + hangGuard), .success)
            assertPages(pages, [a, b])
            return create($0)
        }
        XCTAssertEqual(failures.value, [.operationInProgress, .operationInProgress])
        XCTAssertEqual(pages.activeKey, "c")
        XCTAssertEqual(created, ["a", "b", "c"])
        pages.dispose()
    }

    /// KEYED-005 — a reconstruct restores the active key
    func testKeyed005AReconstructRestoresTheActiveKey() throws {
        let pages = try pages(.retainAll)
        let a = try pages.open("a", create: create)
        let b = try pages.open("b", create: create)

        try pages.open("a", create: create)
        try pages.reconstruct()
        XCTAssertTrue(pages.current === a)
        XCTAssertEqual(pages.activeKey, "a")
        XCTAssertEqual([a.status, b.status], [.constructed, .constructed])

        pages.current = nil
        try pages.reconstruct()
        XCTAssertNil(pages.current)

        try pages.open("a", create: create)
        try pages.destruct()
        XCTAssertTrue(pages.remove(a))
        try pages.construct()
        XCTAssertNil(pages.current)
        pages.dispose()
    }

    // ── Edge cases ──────────────────────────────────────────────────────

    func testADisposedCandidateLeavesAgain() throws {
        let pages = Pages(name: "idle", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let a = try pages.open("a", create: create)
        let dead = page("dead")
        dead.dispose()

        XCTAssertThrowsError(try pages.open("b", create: { _ in dead })) {
            XCTAssertTrue($0 is CompositeMembershipError)
        }

        assertPages(pages, [a])
        XCTAssertTrue(pages.current === a)
        XCTAssertNil(pages.get("b"))
        pages.dispose()
    }

    func testAChildThatDisposedItselfKeepsItsKeyUntilClose() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        a.dispose()

        XCTAssertNil(pages.activeKey)
        XCTAssertThrowsError(try pages.open("a", create: create)) {
            XCTAssertTrue($0 is CompositeMembershipError)
        }
        XCTAssertTrue(try pages.close("a"))
        XCTAssertFalse(try pages.open("a", create: create) === a)
        pages.dispose()
    }

    func testTheBatchOfTheCallerClosesAfterTheLeave() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        var events: [String] = []
        pages.collectionChanged
            .sink { events.append("\($0.action) \(a.status)") }
            .store(in: &cancellables)

        let batch = pages.batchUpdate()
        try pages.open("b", create: create)
        XCTAssertEqual(events, [])
        batch.dispose()

        XCTAssertEqual(events, ["reset disposed"])
        pages.dispose()
    }

    func testAPreviousChildWithANewOwnerIsNotDisposed() throws {
        let pages = try pages()
        let other = composite()
        let a = try pages.open("a", create: create)
        pages.collectionChanged
            .sink { if $0.action == .remove { other.add(a) } }
            .store(in: &cancellables)

        try pages.open("b", create: create)

        assertPages(other, [a])
        XCTAssertEqual(a.status, .constructed)
        pages.dispose()
        other.dispose()
    }

    func testOtherChangesKeepOrDropTheKeys() throws {
        let pages = try pages(.retainAll)
        let a = try pages.open("a", create: create)
        let b = try pages.open("b", create: create)
        try pages.move(from: 0, to: 1)
        let closed = composite()
        closed.dispose()
        guard case .failure = closed.addResult(b) else { return XCTFail("the add succeeded") }
        XCTAssertTrue(pages.get("a") === a)
        XCTAssertTrue(pages.get("b") === b)
        XCTAssertEqual(pages.activeKey, "b")

        try pages.reconcile(["b", "c"], itemKey: { $0 }, childKey: \.name, create: page)

        XCTAssertEqual(pages.map(\.name), ["b", "c"])
        XCTAssertNil(pages.get("a"))
        XCTAssertTrue(pages.get("b") === b)
        XCTAssertNil(pages.get("c"))
        XCTAssertEqual(a.status, .disposed)

        pages.removeAt(0)
        XCTAssertNil(pages.get("b"))
        XCTAssertEqual(b.status, .constructed)
        pages.dispose()
    }

    func testAFilteredViewReadsItAsAnyComposite() throws {
        let pages = try pages(.retainAll)
        let view = FilteredCompositeVM(pages, predicate: { $0.name != "a" })
        try pages.open("a", create: create)
        try pages.open("b", create: create)
        XCTAssertEqual(view.visible.map(\.name), ["b"])
        view.dispose()
        pages.dispose()
    }

    func testADisposalDuringTheOpenDisposesTheNewChild() throws {
        let pages = try pages()
        let late = page("late")
        let a = try pages.open("a", create: create)
        XCTAssertThrowsError(
            try pages.open("b") { _ in
                pages.dispose()
                return late
            }
        ) { XCTAssertTrue($0 is ContainerOwnershipError) }
        XCTAssertEqual([a.status, late.status, pages.status], [.disposed, .disposed, .disposed])

        let kept = try self.pages()
        kept.collectionChanged.sink { [unowned kept] _ in kept.dispose() }.store(in: &cancellables)
        let added = page("added")
        XCTAssertThrowsError(try kept.open("b", create: { _ in added })) {
            XCTAssertTrue($0 is CompositeMembershipError)
        }
        XCTAssertEqual([added.status, kept.status], [.disposed, .disposed])
    }

    func testASelectionMadeWhileDestructedWins() throws {
        let pages = try pages(.retainAll)
        try pages.open("a", create: create)
        try pages.destruct()
        let b = try pages.open("b", create: create)

        try pages.construct()

        XCTAssertTrue(pages.current === b)
        XCTAssertEqual(b.status, .constructed)
        pages.dispose()
    }

    func testARefusedRemovalKeepsThePreviousChildAndIsThrown() throws {
        // A subscriber of a plain add runs inside the add's transaction, so the
        // selection of an open key succeeds there and the leave does not.
        let pages = try pages()
        let b = try pages.open("b", create: create)
        pages.current = nil
        let a = try pages.open("a", create: create)
        var failure: Error?
        pages.collectionChanged
            .sink { [unowned pages] _ in
                guard failure == nil else { return }
                do { try pages.open("b") { _ in fatalError("create ran") } } catch {
                    failure = error
                }
            }
            .store(in: &cancellables)

        pages.add(page("u"))

        XCTAssertTrue(failure is ContainerOwnershipError)
        XCTAssertTrue(pages.current === b)
        XCTAssertEqual(a.status, .constructed)
        XCTAssertTrue(pages.get("a") === a)
        pages.dispose()
    }

    func testAChildThatDisposedItselfIsNoLongerActive() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        a.dispose()
        try pages.reconstruct()
        XCTAssertNil(pages.current)

        let b = try pages.open("b", create: create)

        assertPages(pages, [a, b])
        XCTAssertTrue(pages.get("a") === a)
        pages.dispose()
    }

    func testAChildThatDisposedItselfWhileDestructedLeavesAtTheNextOpen() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        try pages.destruct()
        a.dispose()

        let b = try pages.open("b", create: create)

        assertPages(pages, [b])
        XCTAssertNil(pages.get("a"))
        pages.dispose()
    }

    /// Removes and adds `child` again, once, after a call found it by its key
    /// and before the call selects or removes it, as another thread can.
    private func takeTheKeyAfterTheLookup(_ pages: Pages, _ child: Page) {
        pages.beforeKeyedChangeForTesting = { [unowned pages] in
            pages.beforeKeyedChangeForTesting = nil
            XCTAssertTrue(pages.remove(child))
            pages.add(child)
        }
    }

    func testCloseEndsNoChildThatLostItsKeyAfterTheLookup() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        takeTheKeyAfterTheLookup(pages, a)

        XCTAssertFalse(try pages.close("a"))

        assertPages(pages, [a])
        XCTAssertEqual(a.status, .constructed)
        XCTAssertNil(pages.get("a"))
        pages.dispose()
    }

    func testOpenEndsNoPreviousChildThatLostItsKey() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        takeTheKeyAfterTheLookup(pages, a)

        let b = try pages.open("b", create: create)

        assertPages(pages, [b, a])
        XCTAssertEqual(a.status, .constructed)
        XCTAssertTrue(pages.current === b)
        pages.dispose()
    }

    func testOpenCreatesAChildWhenTheFoundOneLostItsKey() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        pages.current = nil
        takeTheKeyAfterTheLookup(pages, a)
        var selected: Page?
        atNextCurrent(pages) { selected = $0.current }

        let opened = try pages.open("a", create: create)

        XCTAssertTrue(selected === opened, "the child without the key was current")
        XCTAssertFalse(opened === a)
        assertPages(pages, [a, opened])
        XCTAssertTrue(pages.get("a") === opened)
        XCTAssertTrue(pages.current === opened)
        XCTAssertEqual(a.status, .constructed)
        pages.dispose()
    }

    func testACurrentChildWithoutAKeyIsNotEnded() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        let unkeyed = page("u")
        pages.add(unkeyed)
        pages.current = unkeyed

        let b = try pages.open("b", create: create)

        XCTAssertTrue(pages.current === b)
        XCTAssertEqual(unkeyed.status, .constructed)
        assertPages(pages, [a, unkeyed, b])
        pages.dispose()
    }

    func testThePreviousChildEndsWhenAHandlerSelectsAThirdOne() throws {
        let pages = try pages()
        let c = try pages.open("c", create: create)
        pages.current = nil
        let a = try pages.open("a", create: create)
        atNextCurrent(pages) { $0.current = c }

        let b = try pages.open("b", create: create)

        XCTAssertTrue(pages.current === c)
        XCTAssertTrue(pages.get("b") === b)
        XCTAssertEqual(b.status, .constructed)
        XCTAssertEqual(a.status, .disposed)
        assertPages(pages, [c, b])
        pages.dispose()
    }

    func testAnotherChildThatACallbackAddsGetsNoKey() throws {
        let pages = try pages(.retainAll)
        let (x, y) = (page("x"), page("y"))
        atNextCurrent(pages) { $0.add(y) }

        let b = try pages.open("b") { [unowned pages] key in
            pages.add(x)
            return page(key)
        }

        assertPages(pages, [x, b, y])
        XCTAssertTrue(pages.get("b") === b)
        for child in [x, y] {
            pages.current = child
            XCTAssertNil(pages.activeKey)
        }
        pages.dispose()
    }

    func testAChildThatAFailedCandidateAddsGetsNoKey() throws {
        let pages = try pages(.retainAll)
        let (failing, z) = (page("failing"), page("z"))
        failing.failsConstruct = true
        failing.onDispose = { [unowned pages] in pages.add(z) }

        XCTAssertThrowsError(try pages.open("b") { _ in failing })

        assertPages(pages, [z])
        XCTAssertNil(pages.get("b"))
        pages.dispose()
    }

    func testOnlyTheAddOfTheOpenGivesTheKey() throws {
        let pages = try pages(.retainAll)
        let addAgain: (Pages) -> Void = { pages in
            guard let child = pages.current else { return XCTFail("nothing is current") }
            XCTAssertTrue(pages.remove(child))
            pages.add(child)
            pages.current = child
        }

        atNextCurrent(pages, addAgain)
        let b = try pages.open("b", create: create)
        assertPages(pages, [b])
        XCTAssertNil(pages.get("b"))

        let a = try pages.open("a", create: create)
        pages.current = b
        XCTAssertNil(pages.activeKey)
        atNextCurrent(pages, addAgain)
        XCTAssertTrue(try pages.open("a", create: create) === a)
        assertPages(pages, [b, a])
        XCTAssertNil(pages.get("a"))
        XCTAssertTrue(pages.current === a)
        pages.dispose()
    }

    func testASwitchThatACallbackMadeCompletesAndTheFirstFailureIsThrown() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        a.failsDestruct = true
        pages.collectionChanged
            .sink { [unowned pages] change in
                guard change.action == .add, let b = pages.get("b") else { return }
                pages.current = b
                b.dispose()
            }
            .store(in: &cancellables)

        // The refusal of the setter comes before the failure of the leave.
        XCTAssertThrowsError(try pages.open("b", create: create)) {
            XCTAssertTrue($0 is CompositeMembershipError, "\($0)")
        }

        XCTAssertEqual(a.status, .disposed)
        XCTAssertNil(pages.current)
        XCTAssertEqual(pages.map(\.name), ["b"])
        pages.dispose()
    }

    func testACurrentChildWithoutAKeyIsNotRemembered() throws {
        let pages = try pages(.retainAll)
        try pages.open("a", create: create)
        let unkeyed = page("u")
        pages.add(unkeyed)
        pages.current = unkeyed

        try pages.reconstruct()

        XCTAssertNil(pages.current)
        pages.dispose()
    }

    func testAnOpenWhileDestructingChangesNoSelection() throws {
        let pages = try pages()
        let a = try pages.open("a", create: create)
        var opened: Page?
        a.onDestruct = { [unowned pages, unowned self] in
            if opened == nil { opened = try pages.open("b", create: self.create) }
        }

        try pages.destruct()
        let b = try XCTUnwrap(opened)
        assertPages(pages, [a, b])
        XCTAssertNil(pages.current)

        try pages.construct()
        XCTAssertTrue(pages.current === a)
        XCTAssertTrue(pages.get("b") === b)
        pages.dispose()
    }

    func testTheRetentionIsSendable() {
        func value<T: Sendable>(_ value: T) -> T { value }
        XCTAssertEqual(value(KeyedRetention.retainAll), .retainAll)
    }

    /// The construct-time selector reads the remembered child while other
    /// threads select. ThreadSanitizer reports a read without the gate.
    func testAReconstructRunsBesideSelections() throws {
        let hub = NullMessageHub.shared
        let pages = KeyedCompositeVM<Int, ComponentVM>(
            name: "pages", hub: hub, dispatcher: ImmediateDispatcher.shared, retention: .retainAll)
        try pages.construct()
        let children = try (0..<2).map { key in
            try pages.open(key) {
                ComponentVM(name: "\($0)", hub: hub, dispatcher: ImmediateDispatcher.shared)
            }
        }
        let shared = SharedValue((pages, children))

        DispatchQueue.concurrentPerform(iterations: 3) { worker in
            let (pages, children) = shared.value
            for step in 0..<2_000 {
                // A selection during a reconstruct can be refused.
                if worker == 0 {
                    try? pages.reconstruct()
                } else {
                    try? pages.setCurrent(children[(step + worker) % 2])
                }
            }
        }

        try pages.open(0) { _ in fatalError("create ran") }
        try pages.reconstruct()
        XCTAssertEqual(pages.activeKey, 0)
        pages.dispose()
    }

    func testTheKeysFollowTheMembersUnderContention() throws {
        let hub = MessageHub()
        let pages = KeyedCompositeVM<Int, ComponentVM>(
            name: "pages", hub: hub, dispatcher: ImmediateDispatcher.shared)
        try pages.construct()
        let shared = SharedValue(pages)

        DispatchQueue.concurrentPerform(iterations: 4) { seed in
            let pages = shared.value
            for step in 0..<200 {
                let key = (seed + step) % 5
                if step % 3 == 0 {
                    _ = try? pages.close(key)
                } else {
                    _ = try? pages.open(key) {
                        ComponentVM(
                            name: "\($0)", hub: hub, dispatcher: ImmediateDispatcher.shared)
                    }
                }
                if step % 7 == 0, let current = pages.current { _ = pages.remove(current) }
            }
        }

        let members = pages.snapshot()
        XCTAssertTrue(members.allSatisfy { $0.status == .constructed })
        for key in 0..<5 {
            guard let child = pages.get(key) else { continue }
            XCTAssertTrue(members.contains { $0 === child })
            XCTAssertEqual(child.name, "\(key)")
        }
        XCTAssertNoThrow(try pages.close(0), "no call is left running")
        pages.dispose()
    }
}
