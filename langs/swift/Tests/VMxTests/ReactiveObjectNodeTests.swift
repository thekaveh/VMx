//
// Native nodes of the library classes that are not view-models (phase 3b,
// #2135): every property that announces its changes on a library channel is
// tracked like state (R15.1), and the library commits it before it delivers
// anything (R15.2). One test per row of the ticket's table; each native node
// is read by a computed of its own, so a missing commit shows. Native
// tracking is on in each test (`ReactiveNativeTestCase`).
//
import Combine
import Foundation
import XCTest

@testable import VMx

/// A test error of a persister.
private struct Refused: Error {}

/// The command that its own body disposes.
private final class CommandHolder {
    weak var command: AsyncRelayCommand?
}

final class ReactiveObjectNodeTests: ReactiveNativeTestCase {
    private let hub = MessageHub()

    /// Appends `label(value)` to `log` for each value of `publisher`.
    private func record<P: Publisher>(
        _ publisher: P, in log: ReactiveLog<String>, _ label: @escaping (P.Output) -> String
    ) where P.Failure == Never {
        log.keep(publisher.sink { log.append(label($0)) })
    }

    // ── ExpandableState ─────────────────────────────────────────────────

    func testAComputedOverIsExpandedIsAnnouncedOnceAfterTheExpansionMessage() {
        // R15.1, R15.2
        let expansion = ExpandableState()
        let watcher = ReactiveTestVM("w", hub: hub)
        let expanded = watcher.computed("expanded") { expansion.isExpanded }
        let canExpand = watcher.computed("canExpand") { expansion.canExpand() }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(expansion.isExpandedChanged, in: log) { "state:\($0) fresh=\(expanded.peek())" }

        expansion.expand()
        XCTAssertEqual(log.take(), ["state:true fresh=true", "w.expanded", "w.canExpand"])
        expansion.toggleExpansion()
        XCTAssertEqual(log.take(), ["state:false fresh=false", "w.expanded", "w.canExpand"])
        expansion.setExpanded(false)
        XCTAssertEqual(log.take(), [], "no change, no commit")
        expansion.setExpanded(true)
        XCTAssertEqual(log.take(), ["state:true fresh=true", "w.expanded", "w.canExpand"])
        XCTAssertTrue(expanded.peek())
        XCTAssertFalse(canExpand.peek())
    }

    func testDisposingAnExpandableStateDropsItsNativeNode() {
        // R15.1, R17.1
        let expansion = ExpandableState()
        let watcher = ReactiveTestVM("w", hub: hub)
        let expanded = watcher.computed("expanded") { expansion.isExpanded }
        watcher.activate()
        XCTAssertNotNil(nativeNode("isExpanded", of: expansion))

        expansion.dispose()
        XCTAssertNil(nativeNode("isExpanded", of: expansion))
        let fresh = watcher.computed("fresh") { expansion.isExpanded }
        fresh.activate()
        XCTAssertNil(nativeNode("isExpanded", of: expansion), "a read after disposal makes no node")
        XCTAssertFalse(expanded.peek())
    }

    // ── DiscriminatorVM ─────────────────────────────────────────────────

    func testComputedsOverActiveKeyAndModalDepthAreAnnouncedOnceAfterEachChange() {
        // R15.1, R15.2: each change is one write; `modalDepth` commits at
        // each change of the modal stack.
        let mode = DiscriminatorVM(initial: "a")
        let watcher = ReactiveTestVM("w", hub: hub)
        let active = watcher.computed("active") { mode.activeKey }
        let depth = watcher.computed("depth") { mode.modalDepth }
        let isB = watcher.computed("isB") { mode.isActive("b") }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(mode.activeChanged, in: log) {
            "active:\($0) fresh=\(active.peek())/\(depth.peek())"
        }

        mode.setActiveKey("b")
        XCTAssertEqual(log.take(), ["active:b fresh=b/0", "w.active", "w.isB"])
        mode.modalOpen("m")
        XCTAssertEqual(log.take(), ["active:m fresh=m/1", "w.active", "w.depth", "w.isB"])
        mode.clearModals()
        XCTAssertEqual(log.take(), ["w.depth"], "a stack change without activeChanged")
        mode.modalOpen("n")
        XCTAssertEqual(log.take(), ["active:n fresh=n/1", "w.active", "w.depth"])
        mode.modalClose()
        XCTAssertEqual(log.take(), ["active:m fresh=m/0", "w.active", "w.depth"])
        mode.modalOpen("x")
        _ = log.take()
        mode.setActiveKey("y")
        XCTAssertEqual(
            log.take(), ["active:y fresh=y/0", "w.active", "w.depth"],
            "the cleared stack and the new key are one write")
        mode.modalOpen("z")
        _ = log.take()
        mode.dispose()
        XCTAssertEqual(log.take(), ["w.depth"])
        XCTAssertEqual(depth.peek(), 0)
        XCTAssertFalse(isB.peek())
    }

    // ── FormVM ──────────────────────────────────────────────────────────

    func testComputedsOverTheFormAreAnnouncedOnceAfterTheFormsMessages() {
        // R15.1, R15.2
        let form = FormVM(
            initial: "a", persister: { _ in }, hub: hub,
            validators: ["name": { $0.isEmpty ? "required" : nil }])
        let watcher = ReactiveTestVM("w", hub: hub)
        let model = watcher.computed("model") { form.model }
        let dirty = watcher.computed("dirty") { form.isDirty }
        let errors = watcher.computed("errors") { form.errors.keys.sorted() }
        let valid = watcher.computed("valid") { form.isValid }
        let field = watcher.computed("field") { form.fieldError("name") ?? "-" }
        let snapshot = watcher.computed("snapshot") { form.snapshot }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(form.errorsChanged, in: log) { "errors:\($0.count) fresh=\(errors.peek())" }
        // A hub observer of the form's own message, in any subscription order.
        let seen = ReactiveLog<String>()
        seen.keep(
            hub.messages.sink { message in
                guard message.senderObject === form,
                    (message as? PropertyChangedMessage)?.propertyName == "model"
                else { return }
                seen.append("\(model.peek())/\(dirty.peek())/\(valid.peek())/\(field.peek())")
            })

        form.setModel("")
        XCTAssertEqual(
            log.take(),
            [
                "errors:1 fresh=[\"name\"]", "FormVM.model", "w.model", "w.dirty", "w.errors",
                "w.valid", "w.field",
            ])
        XCTAssertEqual(seen.take(), ["/true/false/required"])
        form.denyCommand.execute()
        XCTAssertEqual(
            log.take(),
            [
                "errors:0 fresh=[]", "FormVM:FormRevertedMessage", "FormVM.model", "w.model",
                "w.dirty", "w.errors", "w.valid", "w.field",
            ])
        XCTAssertEqual(seen.take(), ["a/false/true/-"])
        form.reset("b")
        XCTAssertEqual(log.take(), ["FormVM.model", "w.model", "w.snapshot"])
        XCTAssertEqual(seen.take(), ["b/false/true/-"])
        XCTAssertEqual(snapshot.peek(), "b")
        form.dispose()
    }

    func testAnApprovalAnnouncesIsApprovingAtAdmissionAndItsSettlementOnce() async throws {
        // R15.1, R15.2
        let form = FormVM(initial: "a", persister: { _ in }, hub: hub)
        let watcher = ReactiveTestVM("w", hub: hub)
        let dirty = watcher.computed("dirty") { form.isDirty }
        let snapshot = watcher.computed("snapshot") { form.snapshot }
        let approving = watcher.computed("approving") { form.isApproving }
        watcher.activate()
        form.setModel("b")
        let log = reactiveMessageLog(hub)
        record(form.onApproved, in: log) { "approved:\($0) fresh=\(snapshot.peek())" }

        try await form.approveAsync()
        XCTAssertEqual(
            log.take(),
            ["w.approving", "approved:b fresh=b", "w.dirty", "w.snapshot", "w.approving"])
        XCTAssertFalse(approving.peek())
        XCTAssertFalse(dirty.peek())
        form.dispose()
    }

    func testAFailedApprovalAndADisposalCommitIsApproving() async {
        // R15.1, R15.2
        let failing = FormVM(initial: "a", persister: { _ in throw Refused() }, hub: hub)
        let watcher = ReactiveTestVM("w", hub: hub)
        let approving = watcher.computed("approving") { failing.isApproving }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        await XCTAssertThrowsErrorAsync(try await failing.approveAsync())
        XCTAssertEqual(log.take(), ["w.approving", "w.approving"])
        XCTAssertFalse(approving.peek())

        // An approval in flight that the disposal ends.
        let parked = FormVM(initial: "a", persister: { _ in }, hub: hub)
        let held = watcher.computed("held") { parked.isApproving }
        held.activate()
        parked.commandApprovalTaskStarter = { _ in }
        parked.approveCommand.execute()
        XCTAssertEqual(log.take(), ["w.held"])
        XCTAssertTrue(held.peek())
        parked.dispose()
        XCTAssertEqual(log.take(), ["w.held"])
        XCTAssertFalse(held.peek())
        failing.dispose()
    }

    // ── DerivedProperty ─────────────────────────────────────────────────

    func testAComputedOverADerivedValueIsAnnouncedOnceAfterValueChanged() throws {
        // R15.1, R15.2
        let source = CurrentValueSubject<Int, Never>(1)
        let derived = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 * 10 }
        let watcher = ReactiveTestVM("w", hub: hub)
        let value = watcher.computed("value") { (try? derived.value) ?? -1 }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(derived.valueChanged, in: log) { "changed:\($0) fresh=\(value.peek())" }

        source.send(2)
        XCTAssertEqual(log.take(), ["changed:20 fresh=20", "w.value"])
        source.send(2)
        XCTAssertEqual(log.take(), [], "an equal recompute commits nothing")
        XCTAssertEqual(value.peek(), 20)
        derived.dispose()
    }

    func testAComputedThatReadAValueBeforeTheSeedEvaluatesAgainAtTheSeed() {
        // R15.1, R15.2, §4.5: the read records the dependency also when it
        // throws `.noValueYet`, and the seed commits the node.
        let source = PassthroughSubject<Int, Never>()
        let derived = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 * 10 }
        let watcher = ReactiveTestVM("w", hub: hub)
        let value = watcher.computed("value") { (try? derived.value) ?? -1 }
        watcher.activate()
        XCTAssertEqual(value.peek(), -1)
        let log = reactiveMessageLog(hub)
        record(derived.valueChanged, in: log) { "changed:\($0)" }

        source.send(3)
        XCTAssertEqual(log.take(), ["w.value"], "the seed delivers nothing and commits the node")
        XCTAssertEqual(value.peek(), 30)
        derived.dispose()
    }

    func testValuesDeliversAfterTheCommitAndBeforeTheDrain() {
        // R15.2, also at the seed, which `valueChanged` does not deliver.
        let source = PassthroughSubject<Int, Never>()
        let derived = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 * 10 }
        let watcher = ReactiveTestVM("w", hub: hub)
        let value = watcher.computed("value") { (try? derived.value) ?? -1 }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(derived.values, in: log) { "values:\($0) fresh=\(value.peek())" }

        source.send(1)
        XCTAssertEqual(log.take(), ["values:10 fresh=10", "w.value"])
        source.send(2)
        XCTAssertEqual(log.take(), ["values:20 fresh=20", "w.value"])
        derived.dispose()
    }

    // ── SearchableState ─────────────────────────────────────────────────

    func testAComputedOverTheSearchTermIsAnnouncedOnceAfterEachTermChange() {
        // R15.1, R15.2
        let search = SearchableState(items: { ["apple", "berry"] }, predicate: { $0.contains($1) })
        let watcher = ReactiveTestVM("w", hub: hub)
        let term = watcher.computed("term") { search.searchTerm }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(search.filtered.dropFirst(), in: log) { "filtered:\($0) fresh=\(term.peek())" }

        search.searchTerm = "ap"
        XCTAssertEqual(log.take(), ["w.term"])
        search.searchTerm = "ap"
        XCTAssertEqual(log.take(), [], "an equal term changes nothing")
        search.search()
        XCTAssertEqual(log.take(), ["filtered:[\"apple\"] fresh=ap"])
        search.dispose()
        XCTAssertEqual(log.take(), ["w.term"], "the term reads empty once disposed")
        XCTAssertEqual(term.peek(), "")
    }

    // ── PagedComposition ────────────────────────────────────────────────

    func testComputedsOverThePageStateAreAnnouncedOnceAfterThePagesMessages() {
        // R15.1, R15.2
        let paged = PagedComposition(source: [1, 2, 3, 4, 5], pageSize: 2)
        let watcher = ReactiveTestVM("w", hub: hub)
        let size = watcher.computed("size") { paged.pageSize }
        let index = watcher.computed("index") { paged.currentPageIndex }
        let pages = watcher.computed("pages") { paged.pageCount }
        let enabled = watcher.computed("enabled") { paged.isPagingEnabled }
        let items = watcher.computed("items") { paged.items }
        let count = watcher.computed("count") { paged.count }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(paged.propertyChanged, in: log) { name in
            name == "items" ? "items fresh=\(items.peek())/\(count.peek())" : name
        }

        paged.moveToNextPage()
        XCTAssertEqual(
            log.take(), ["currentPageIndex", "items fresh=[3, 4]/2", "w.index", "w.items"])
        paged.moveToLastPage()
        XCTAssertEqual(
            log.take(),
            ["currentPageIndex", "items fresh=[5]/1", "w.index", "w.items", "w.count"])
        paged.pageSize = 0
        XCTAssertEqual(
            log.take(),
            [
                "pageSize", "isPagingEnabled", "pageCount", "currentPageIndex",
                "items fresh=[1, 2, 3, 4, 5]/5", "w.size", "w.index", "w.pages", "w.enabled",
                "w.items", "w.count",
            ])
        paged.setSource([1, 2, 3])
        XCTAssertEqual(log.take(), ["pageCount", "items fresh=[1, 2, 3]/3", "w.items", "w.count"])
        paged.currentPageIndex = 5
        paged.moveToFirstPage()
        XCTAssertEqual(log.take(), [], "a clamped move to the current page changes nothing")
        paged.pageSize = 1
        paged.currentPageIndex = 2
        _ = log.take()
        paged.moveToPreviousPage()
        XCTAssertEqual(
            log.take(), ["currentPageIndex", "items fresh=[2]/1", "w.index", "w.items"])
        XCTAssertEqual(
            [size.peek(), index.peek(), pages.peek(), count.peek()], [1, 1, 3, 1])
        XCTAssertTrue(enabled.peek())
        // With paging on, a new source changes only the page count here.
        paged.setSource([1, 2, 3, 4])
        XCTAssertEqual(log.take(), ["pageCount", "items fresh=[2]/1", "w.pages"])
        XCTAssertEqual(pages.peek(), 4)
        paged.dispose()
    }

    // ── TokenPagedComposition ───────────────────────────────────────────

    func testComputedsOverTheAccumulatorAreAnnouncedOnceAfterEachLoad() async throws {
        // R15.1, R15.2
        let paged = TokenPagedComposition<Int, Int>(fetchNext: { token in
            token == nil ? ([1, 2], 1) : ([3], nil)
        })
        let watcher = ReactiveTestVM("w", hub: hub)
        let items = watcher.computed("items") { paged.items }
        let token = watcher.computed("token") { paged.currentToken ?? -1 }
        let more = watcher.computed("more") { paged.hasMore }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(paged.collectionChanged, in: log) { _ in "reset fresh=\(items.peek())" }
        record(paged.propertyChanged, in: log) { $0 }

        try await paged.loadMoreCommand.executeAsync()
        XCTAssertEqual(
            log.take(),
            ["reset fresh=[1, 2]", "items", "currentToken", "hasMore", "w.items", "w.token"])
        try await paged.loadMoreCommand.executeAsync()
        XCTAssertEqual(
            log.take(),
            [
                "reset fresh=[1, 2, 3]", "items", "currentToken", "hasMore", "w.items",
                "w.token", "w.more",
            ])
        try await paged.refreshCommand.executeAsync()
        XCTAssertEqual(
            log.take(),
            [
                "reset fresh=[1, 2]", "items", "currentToken", "hasMore", "w.items", "w.token",
                "w.more",
            ])

        paged.restore([7], nextToken: nil)
        XCTAssertEqual(
            log.take(),
            [
                "reset fresh=[7]", "items", "currentToken", "hasMore", "w.items", "w.token",
                "w.more",
            ])
        paged.reset()
        XCTAssertEqual(
            log.take(),
            ["reset fresh=[]", "items", "currentToken", "hasMore", "w.items", "w.more"])
        paged.dispose()
    }

    // ── ServicedObservableCollection, KeyedServicedObservableCollection ──

    func testComputedsOverAServicedCollectionAreAnnouncedOnceAfterTheLocalEmission() throws {
        // R15.1, R15.2
        let collection = ServicedObservableCollection<Int>(hub: hub)
        let watcher = ReactiveTestVM("w", hub: hub)
        let count = watcher.computed("count") { collection.count }
        let items = watcher.computed("items") { collection.toArray() }
        let first = watcher.computed("first") { collection.at(0) ?? -1 }
        let iterated = watcher.computed("iterated") { collection.map { $0 } }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(collection.collectionChanged, in: log) {
            "local:\($0.action) fresh=\(count.peek())/\(items.peek())"
        }
        let message = "ServicedObservableCollection:CollectionChangedMessage<Int>"

        collection.append(1)
        XCTAssertEqual(
            log.take(),
            ["local:add fresh=1/[1]", message, "w.count", "w.items", "w.first", "w.iterated"])
        collection.replace(at: 0, with: 5)
        XCTAssertEqual(
            log.take(), ["local:replace fresh=1/[5]", message, "w.items", "w.first", "w.iterated"])
        collection.append(6)
        try collection.move(from: 0, to: 1)
        _ = log.take()
        XCTAssertEqual(first.peek(), 6)
        collection.clear()
        XCTAssertEqual(
            log.take(),
            ["local:reset fresh=0/[]", message, "w.count", "w.items", "w.first", "w.iterated"])
        XCTAssertEqual(iterated.peek(), [])
    }

    func testComputedsOverAKeyedCollectionAreAnnouncedOnceAfterTheLocalEmission() throws {
        // R15.1, R15.2
        let collection = KeyedServicedObservableCollection<String, String>(
            keyOf: { String($0.prefix(1)) }, hub: hub)
        let watcher = ReactiveTestVM("w", hub: hub)
        let count = watcher.computed("count") { collection.count }
        let byKey = watcher.computed("byKey") { collection.get("a") ?? "-" }
        let hasB = watcher.computed("hasB") { collection.containsKey("b") }
        let items = watcher.computed("items") { collection.toArray() }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(collection.collectionChanged, in: log) { "local:\($0.action) fresh=\(byKey.peek())" }
        let message = "KeyedServicedObservableCollection:CollectionChangedMessage<String>"

        try collection.append("apple")
        XCTAssertEqual(
            log.take(), ["local:add fresh=apple", message, "w.count", "w.byKey", "w.items"])
        try collection.upsert("avocado")
        XCTAssertEqual(log.take(), ["local:replace fresh=avocado", message, "w.byKey", "w.items"])
        try collection.append("berry")
        XCTAssertEqual(
            log.take(), ["local:add fresh=avocado", message, "w.count", "w.hasB", "w.items"])
        XCTAssertTrue(collection.delete("a"))
        XCTAssertEqual(
            log.take(), ["local:remove fresh=-", message, "w.count", "w.byKey", "w.items"])
        XCTAssertEqual(count.peek(), 1)
        XCTAssertTrue(hasB.peek())
        XCTAssertEqual(items.peek(), ["berry"])
    }

    // ── ObservableList, ReadOnlyObservableList ──────────────────────────

    func testComputedsOverAListAreAnnouncedOnceAfterItsEventsAndOnceAfterABatch() {
        // R15.1, R15.2
        let list = ObservableList<Int>()
        let view = ReadOnlyObservableList(list)
        let watcher = ReactiveTestVM("w", hub: hub)
        let count = watcher.computed("count") { list.count }
        let first = watcher.computed("first") { list.at(0) ?? -1 }
        let items = watcher.computed("items") { list.toArray() }
        let viewed = watcher.computed("viewed") { view.count }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(list.itemAdded, in: log) { "added:\($0.item) fresh=\(count.peek())" }
        record(list.reset, in: log) { _ in "reset fresh=\(items.peek())" }
        record(list.propertyChanged, in: log) { $0 }

        list.append(1)
        XCTAssertEqual(
            log.take(),
            ["added:1 fresh=1", "Count", "w.count", "w.first", "w.items", "w.viewed"])
        list.replace(at: 0, with: 4)
        XCTAssertEqual(log.take(), ["w.first", "w.items"])
        list.withBatch {
            list.append(2)
            list.insert(3, at: 0)
            XCTAssertEqual(count.peek(), 3, "a read inside the batch is fresh")
        }
        XCTAssertEqual(
            log.take(),
            ["reset fresh=[3, 4, 2]", "Count", "w.count", "w.first", "w.items", "w.viewed"],
            "the batch is one write, settled after its reset")
        list.clear()
        XCTAssertEqual(
            log.take(), ["reset fresh=[]", "Count", "w.count", "w.first", "w.items", "w.viewed"])
        XCTAssertEqual(viewed.peek(), 0)
    }

    func testAWriteInsideAListBatchIsAnnouncedBeforeTheWriteReturns() {
        // R6.7, R15.2: only the list's own messages hold the announcements.
        let list = ObservableList<Int>()
        let watcher = ReactiveTestVM("w", hub: hub)
        let size = watcher.state("size", 1)
        let double = watcher.computed("double") { size.read() * 2 }
        let count = watcher.computed("count") { list.count }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(list.reset, in: log) { _ in
            size.set(5)
            return "reset"
        }

        list.withBatch {
            size.set(3)
            XCTAssertEqual(log.take(), ["w.size", "w.double"])
            list.append(1)
            size.set(4)
            XCTAssertEqual(
                log.take(), ["w.size", "w.double", "w.count"],
                "the write settles the commit before it")
            list.append(2)
        }

        XCTAssertEqual(
            log.take(), ["reset", "w.size", "w.double", "w.count"],
            "a write of an observer waits until the list sent its messages")
        XCTAssertEqual(double.peek(), 10)
        XCTAssertEqual(count.peek(), 2)
    }

    func testAViewThatAHubBatchReachesInsideAContainerBatchKeepsWhatItRead() throws {
        // R7.2, R9.4: the view reads the title only when the hub delivers its
        // announcement. A value that is back at its settled value when the
        // outermost batch closes is not announced again. With the hub batch
        // outside, the view reads after it.
        for hubBatchOutside in [false, true] {
            let hub = MessageHub()
            func row(_ name: String) -> ComponentVM {
                ComponentVM(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
            }
            let rows = CompositeVM<ComponentVM>(
                name: "rows", hub: hub, dispatcher: ImmediateDispatcher.shared)
            rows.add(row("a"))
            rows.add(row("b"))
            let view = ReactiveTestVM("v", hub: hub)
            let filter = view.state("filter", 1)
            let title = view.computed("title") { "\(rows.count) rows \(filter.read())" }
            view.activate()
            var shown = ""
            let sink = hub.messages.sink { message in
                guard let change = message as? PropertyChangedMessage,
                    change.propertyName == "title"
                else { return }
                shown = title.peek()
            }
            func first() throws {
                try filter.write(2)
                rows.removeAt(1)
            }

            if hubBatchOutside {
                try hub.batch {
                    let batch = rows.batchUpdate()
                    try first()
                    rows.add(row("c"))
                    batch.dispose()
                }
            } else {
                let batch = rows.batchUpdate()
                try hub.batch { try first() }
                rows.add(row("c"))
                batch.dispose()
            }
            XCTAssertEqual(shown, hubBatchOutside ? "2 rows 2" : "1 rows 2")
            XCTAssertEqual(title.peek(), "2 rows 2")
            sink.cancel()
        }
    }

    func testAViewThatReadsInsideAListBatchMustReadAgainWhenTheBatchUndoesTheChange() {
        // R7.2
        let list = ObservableList<Int>()
        let watcher = ReactiveTestVM("w", hub: hub)
        let items = watcher.computed("items") { list.toArray() }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        var shown: [Int] = []

        list.withBatch {
            list.append(1)
            shown = items.peek()
            list.clear()
        }
        XCTAssertEqual(shown, [1])
        XCTAssertEqual(items.peek(), [])
        XCTAssertEqual(log.take(), [])
    }

    // ── SelectionSet ────────────────────────────────────────────────────

    func testComputedsOverASelectionAreAnnouncedOnceAfterChanged() {
        // R15.1, R15.2
        let selection = SelectionSet<String>()
        let watcher = ReactiveTestVM("w", hub: hub)
        let items = watcher.computed("items") { selection.items }
        let count = watcher.computed("count") { selection.count }
        let hasA = watcher.computed("hasA") { selection.contains("a") }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(selection.changed, in: log) { "changed:\($0) fresh=\(items.peek())" }

        XCTAssertTrue(selection.add("a"))
        XCTAssertEqual(
            log.take(), ["changed:[\"a\"] fresh=[\"a\"]", "w.items", "w.count", "w.hasA"])
        selection.addRange(["b"])
        XCTAssertEqual(
            log.take(), ["changed:[\"a\", \"b\"] fresh=[\"a\", \"b\"]", "w.items", "w.count"])
        selection.replace(["b", "a"])
        XCTAssertEqual(
            log.take(), ["changed:[\"b\", \"a\"] fresh=[\"b\", \"a\"]", "w.items"],
            "only the order changed")
        XCTAssertFalse(selection.toggle("a"))
        XCTAssertEqual(
            log.take(), ["changed:[\"b\"] fresh=[\"b\"]", "w.items", "w.count", "w.hasA"])
        selection.retain { _ in false }
        XCTAssertEqual(log.take(), ["changed:[] fresh=[]", "w.items", "w.count"])
        selection.add("c")
        _ = log.take()
        selection.dispose()
        XCTAssertEqual(log.take(), ["w.items", "w.count"], "the disposal empties the set")
        XCTAssertEqual(count.peek(), 0)
        XCTAssertFalse(hasA.peek())
    }

    // ── ChangeSet ───────────────────────────────────────────────────────

    func testComputedsOverAChangeSetAreAnnouncedOnceAfterAMarkOrATake() {
        // R15.1, R15.2
        let changes = ChangeSet<String>()
        let watcher = ReactiveTestVM("w", hub: hub)
        let count = watcher.computed("count") { changes.count }
        let empty = watcher.computed("empty") { changes.isEmpty }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(changes.pending, in: log) { "pending fresh=\(count.peek())/\(empty.peek())" }

        changes.markAdded("a")
        XCTAssertEqual(log.take(), ["pending fresh=1/false", "w.count", "w.empty"])
        changes.markChanged("a")
        XCTAssertEqual(log.take(), [], "the marks coalesce")
        changes.markChanged("b")
        XCTAssertEqual(log.take(), ["w.count"])
        changes.markRemoved("a")
        XCTAssertEqual(log.take(), ["w.count"], "an added key that is removed leaves")
        XCTAssertEqual(changes.take().changed, ["b"])
        XCTAssertEqual(log.take(), ["w.count", "w.empty"])
        changes.markAdded("c")
        _ = log.take()
        changes.dispose()
        XCTAssertEqual(log.take(), ["w.count", "w.empty"])
        XCTAssertTrue(empty.peek())
    }

    // ── ChoiceState ─────────────────────────────────────────────────────

    func testComputedsOverAChoiceAreAnnouncedOnceAfterCurrentChanged() throws {
        // R15.1, R15.2
        let choice = try ChoiceState(["a", "b"])
        let watcher = ReactiveTestVM("w", hub: hub)
        let current = watcher.computed("current") { choice.current }
        let enabled = watcher.computed("enabled") { choice.options.filter(\.isEnabled).count }
        let first = watcher.computed("first") { choice.options.first?.isCurrent }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(choice.currentChanged, in: log) { "changed:\($0) fresh=\(current.peek())" }

        choice.select("b")
        XCTAssertEqual(log.take(), ["changed:b fresh=b", "w.current", "w.first"])
        choice.selectCommand.execute("a")
        XCTAssertEqual(log.take(), ["changed:a fresh=a", "w.current", "w.first"])
        choice.select("a")
        XCTAssertEqual(log.take(), [])
        choice.dispose()
        XCTAssertEqual(log.take(), ["w.enabled"], "no option is enabled any more")
        XCTAssertEqual(enabled.peek(), 0)
        XCTAssertNil(nativeNode("current", of: choice))
        XCTAssertNotNil(first.peek())
    }

    // ── ObservableDictionary ────────────────────────────────────────────

    func testComputedsOverADictionaryAreAnnouncedOnceAfterItsMessages() throws {
        // R15.1, R15.2
        let dictionary = ObservableDictionary<String, Int, String>(hub: hub)
        let watcher = ReactiveTestVM("w", hub: hub)
        let size = watcher.computed("size") { dictionary.size }
        let value = watcher.computed("value") { dictionary.get("a", 1) ?? "-" }
        let hasB = watcher.computed("hasB") { dictionary.has("b", 2) }
        let entries = watcher.computed("entries") { dictionary.entries().map(\.value) }
        let keys1 = watcher.computed("keys1") { dictionary.keys1.toArray() }
        let keys2 = watcher.computed("keys2") { dictionary.keys2.count }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(dictionary.itemAdded, in: log) { "added:\($0.value) fresh=\(size.peek())" }
        let message =
            "ObservableDictionary:CollectionChangedMessage<DictionaryEntry<String, Int, String>>"

        dictionary.set("a", 1, "x")
        XCTAssertEqual(
            log.take(),
            [
                "added:x fresh=1", message, "w.size", "w.value", "w.entries", "w.keys1",
                "w.keys2",
            ])
        dictionary.set("a", 1, "y")
        XCTAssertEqual(log.take(), [message, "w.value", "w.entries"])
        try dictionary.add("b", 2, "z")
        XCTAssertEqual(
            log.take(),
            [
                "added:z fresh=2", message, "w.size", "w.hasB", "w.entries", "w.keys1",
                "w.keys2",
            ])
        XCTAssertTrue(dictionary.delete("a", 1))
        XCTAssertEqual(
            log.take(), [message, "w.size", "w.value", "w.entries", "w.keys1", "w.keys2"])
        dictionary.clear()
        XCTAssertEqual(
            log.take(), [message, "w.size", "w.hasB", "w.entries", "w.keys1", "w.keys2"])
        XCTAssertEqual(value.peek(), "-")
        XCTAssertEqual(keys1.peek(), [])
        XCTAssertEqual(keys2.peek(), 0)
    }

    // ── AsyncRelayCommand: isExecuting ──────────────────────────────────

    func testAComputedOverIsExecutingIsAnnouncedOnceAtTheStartAndOnceAtTheEnd() async throws {
        // R10.5, R15.1, R15.2: one thread; `executeAsync()` is awaited.
        let command = AsyncRelayCommand.builder().task {}.build()
        let watcher = ReactiveTestVM("w", hub: hub)
        let busy = watcher.computed("busy") { command.isExecuting }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(command.canExecuteChanged, in: log) { "raise fresh=\(busy.peek())" }

        try await command.executeAsync()
        XCTAssertEqual(log.take(), ["raise fresh=true", "w.busy", "raise fresh=false", "w.busy"])
        command.dispose()
        XCTAssertNil(nativeNode("isExecuting", of: command), "the disposal drops the node")
    }

    func testACommandDisposedDuringAnExecutionCommitsItsEndBeforeTheNodeIsDropped()
        async throws
    {
        // R10.5, R15.1, R15.2: the body disposes its own command, so the
        // disposal falls inside the execution; `executeAsync()` is awaited.
        let holder = CommandHolder()
        let command = AsyncRelayCommand.builder().task { holder.command?.dispose() }.build()
        holder.command = command
        let watcher = ReactiveTestVM("w", hub: hub)
        let busy = watcher.computed("busy") { command.isExecuting }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        try await command.executeAsync()
        XCTAssertFalse(command.isExecuting)
        XCTAssertFalse(busy.peek(), "the completion after the disposal commits the node")
        XCTAssertEqual(log.take(), ["w.busy", "w.busy"])
        XCTAssertNil(nativeNode("isExecuting", of: command), "and then drops it")
    }

    // ── Deferred commits (R15.2, R16.7) ─────────────────────────────────

    func testAStreamCommitInsideAnEvaluationIsMarkedWhenTheEvaluationReturns() throws {
        // R15.2, R16.7: a computed whose function feeds a derived property;
        // the property's commit joins the settle of the write.
        let feed = PassthroughSubject<Int, Never>()
        let derived = DerivedProperty<Int>.from(feed.eraseToAnyPublisher()) { $0 }
        let watcher = ReactiveTestVM("w", hub: hub)
        let x = watcher.state("x", 0)
        let feeder = watcher.computed("feeder") { () -> Int in
            let value = x.read()
            feed.send(value)
            return value
        }
        let follower = watcher.computed("follower") { (try? derived.value) ?? -1 }
        watcher.activate()
        XCTAssertEqual(follower.peek(), 0)
        let log = reactiveMessageLog(hub)

        try x.write(5)
        XCTAssertEqual(log.take(), ["w.x", "w.feeder", "w.follower"])
        XCTAssertEqual(feeder.peek(), 5)
        XCTAssertEqual(follower.peek(), 5)
        derived.dispose()
    }

    /// The native node `name` of `object`, if its table has one.
    private func nativeNode(_ name: String, of object: some ReactiveNativeObject)
        -> ReactiveVersion?
    {
        ReactiveObjectNodes.shared.withLock { object._reactiveNatives.table.node(name) }
    }
}

/// Asserts that `expression` throws.
private func XCTAssertThrowsErrorAsync<T>(
    _ expression: @autoclosure () async throws -> T, file: StaticString = #filePath,
    line: UInt = #line
) async {
    do {
        _ = try await expression()
        XCTFail("expected an error", file: file, line: line)
    } catch {}
}
