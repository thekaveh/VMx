//
// Native nodes of the view-model classes (phase 3a, #2130): every VMx
// library property that announces its changes is tracked like state (R15.1),
// and the library commits it where it stores the new value, before it
// delivers anything (R15.2). One test per class of the R15.1 table, the
// step 13 cases of the ticket, and the ports of `fix-r1` (R15.1 container
// membership), `fix-r2` (R15.2 state first) and `attack-r2-ordering` (OR1 to
// OR4). Native tracking is on in each test (`ReactiveNativeTestCase`).
//
import Combine
import Foundation
import XCTest

@testable import VMx

private let immediate = ImmediateDispatcher.shared

private func component(_ name: String, _ hub: MessageHubProtocol) -> ComponentVM {
    ComponentVM(name: name, hub: hub, dispatcher: immediate)
}

/// A tree node of the hierarchical tests.
private final class Node: HierarchicalVM<String, Node> {
    init(
        _ name: String, hub: MessageHubProtocol,
        children: @escaping (Node) -> [Node] = { _ in [] }
    ) {
        super.init(
            model: name, childrenFactory: children, hub: hub, dispatcher: immediate, name: name)
    }
}

/// A view-model whose computed derives from the `isConstructed` native node
/// (OR2).
private final class Lamp: ComponentVM {
    @Computed(\Lamp.labelValue) var label: String

    private var labelValue: String { isConstructed ? "on" : "off" }
}

/// An item whose computed derives from the `state` native node of a
/// resource it creates (OR1, OR3).
private final class Item: ComponentVM {
    let query: AsyncResourceVM<String>
    @Computed(\Item.statusTextValue) var statusText: String

    init(_ name: String, hub: MessageHubProtocol) {
        query = AsyncResourceVM(
            name: "query", loader: { "data" }, hub: hub, dispatcher: immediate)
        super.init(name: name, hub: hub, dispatcher: immediate)
    }

    private var statusTextValue: String { query.state.status.rawValue }
}

/// A view-model that runs `read` in its construct hook.
private final class Reading: ComponentVM {
    private let read: () -> Void

    init(_ name: String, hub: MessageHubProtocol, read: @escaping () -> Void) {
        self.read = read
        super.init(name: name, hub: hub, dispatcher: immediate)
    }

    override func _onConstruct() throws { read() }
}

/// Registered state that a hub observer copies into (fix-r2).
private final class Mirror: ComponentVM {
    @Observed var copy = 0
}

/// A view-model that notifies its `count` by hand.
private final class Legacy: ComponentVM {
    private(set) var count = 0

    func bump() {
        count += 1
        _notifyPropertyChanged("count")
    }
}

/// A reference model whose title changes in place; `republishModel()`
/// announces it (spec/05 §3.3).
private final class Document {
    var title: String

    init(_ title: String) {
        self.title = title
    }
}

final class ReactiveNativeNodeTests: ReactiveNativeTestCase {
    private let hub = MessageHub()

    // ── Every view-model: status and isConstructed ─────────────────────

    func testAComputedOverStatusAndIsConstructedIsAnnouncedAfterEachTransition() throws {
        // R15.1, R15.2
        let vm = keep(component("v", hub))
        let watcher = ReactiveTestVM("w", hub: hub)
        let status = watcher.computed("status") { vm.status.name }
        let constructed = watcher.computed("constructed") { vm.isConstructed }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        // One write per status transition; Constructing changes no
        // `isConstructed`.
        try vm.construct()
        XCTAssertEqual(
            log.take(),
            ["v:Constructing", "w.status", "v:Constructed", "w.status", "w.constructed"])
        XCTAssertEqual(status.peek(), "Constructed")
        XCTAssertTrue(constructed.peek())

        try vm.reconstruct()
        XCTAssertEqual(
            log.take(),
            [
                "v:Destructing", "w.status", "w.constructed", "v:Destructed", "w.status",
                "v:Constructing", "w.status", "v:Constructed", "w.status", "w.constructed",
            ])

        vm.dispose()
        XCTAssertEqual(log.take(), ["v:Disposed", "w.status", "w.constructed"])
        XCTAssertEqual(status.peek(), "Disposed")
    }

    func testWithTheSwitchOffANativePropertyIsNotTrackedAndNoOperationIsRefused() throws {
        // R15.1, R5.7, proposal §7.1: the switch keeps the library as it was.
        Reactive.nativeTracking = false
        let vm = keep(component("v", hub))
        let other = keep(component("other", hub))
        let watcher = ReactiveTestVM("w", hub: hub)
        let constructed = watcher.computed("constructed") { vm.isConstructed }
        let meddle = watcher.computed("meddle") { (try? other.construct()) != nil }
        watcher.activate()
        XCTAssertNil(nativeNode("isConstructed", of: vm), "the read made no node")
        let log = reactiveMessageLog(hub)

        try vm.construct()
        XCTAssertEqual(log.take(), ["v:Constructing", "v:Constructed"])
        XCTAssertFalse(constructed.peek(), "the memoized value: the read was not tracked")
        XCTAssertTrue(meddle.peek())
        XCTAssertEqual(other.status, .constructed)
    }

    // ── Every view-model: isCurrent ─────────────────────────────────────

    func testAComputedOverIsCurrentIsAnnouncedOnceAfterTheSelectionMessages() throws {
        // R15.1, R15.2
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        let a = component("a", hub)
        let b = component("b", hub)
        list.add(a)
        list.add(b)
        try list.construct()
        let watcher = ReactiveTestVM("w", hub: hub)
        let selected = watcher.computed("selected") { a.isCurrent }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        try list.selectComponent(a)
        XCTAssertEqual(log.take(), ["a.isCurrent", "list.current", "w.selected"])
        XCTAssertTrue(selected.peek())
        try list.selectComponent(b)
        XCTAssertEqual(log.take(), ["a.isCurrent", "b.isCurrent", "list.current", "w.selected"])
        XCTAssertFalse(selected.peek())

        // The dispose clear sends no `isCurrent`, and still commits it.
        let current = watcher.computed("current") { b.isCurrent }
        current.activate()
        XCTAssertTrue(current.peek())
        b.dispose()
        XCTAssertEqual(log.take(), ["b:Disposed", "list.current", "w.current"])
        XCTAssertFalse(current.peek())
    }

    // ── ComponentVMOf, ReadonlyComponentVMOf: model and modeledHint ─────

    func testAComputedOverModelAndModeledHintIsAnnouncedAfterTheModelMessages() {
        // R15.1, R15.2
        let doc = keep(
            ComponentVMOf<String>(
                name: "doc", initialModel: "a", modeledHinter: { $0.uppercased() }, hub: hub,
                dispatcher: immediate))
        let report = keep(
            ReadonlyComponentVMOf<String>(
                name: "report", initialModel: "x", modeledHinter: { "#\($0)" }, hub: hub,
                dispatcher: immediate))
        let watcher = ReactiveTestVM("w", hub: hub)
        let model = watcher.computed("model") { doc.model }
        let hint = watcher.computed("hint") { doc.modeledHint }
        let readonly = watcher.computed("readonly") { "\(report.model)\(report.modeledHint)" }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        doc.model = "b"
        XCTAssertEqual(log.take(), ["doc.model", "doc.modeledHint", "w.model", "w.hint"])
        XCTAssertEqual(model.peek(), "b")
        XCTAssertEqual(hint.peek(), "B")

        // The model assignment of a read-only view-model is internal.
        report._setModel("y")
        XCTAssertEqual(log.take(), ["report.model", "report.modeledHint", "w.readonly"])
        XCTAssertEqual(readonly.peek(), "y#y")
    }

    func testAHubObserverOfTheModelReadsAComputedOverTheModeledHintFresh() {
        // R15.2, ADR-0282: both native nodes commit before the `model` send.
        let doc = keep(
            ComponentVMOf<String>(
                name: "doc", initialModel: "a", modeledHinter: { "hint-\($0)" }, hub: hub,
                dispatcher: immediate))
        let watcher = ReactiveTestVM("w", hub: hub)
        let hint = watcher.computed("hint") { doc.modeledHint }
        watcher.activate()
        let seen = ReactiveLog<String>()
        seen.keep(
            hub.messages.sink { message in
                guard let change = message as? PropertyChangedMessage,
                    change.senderObject === doc, change.propertyName == "model"
                else { return }
                seen.append(hint.peek())
            })

        doc.model = "b"
        doc.model = "c"
        XCTAssertEqual(seen.take(), ["hint-b", "hint-c"])
    }

    func testRepublishModelInsideAComputedDeliversAndCommitsNothing() {
        // R15.1, R16.7
        let doc = keep(
            ComponentVMOf<Document>(
                name: "doc", initialModel: Document("a"), hub: hub, dispatcher: immediate))
        let watcher = ReactiveTestVM("w", hub: hub)
        let evaluations = ReactiveLog<String>()
        let title = watcher.computed("title") { () -> String in
            evaluations.append("title")
            return doc.model.title
        }
        watcher.activate()
        XCTAssertEqual(evaluations.take(), ["title"])
        let log = reactiveMessageLog(hub)

        // A getter that republishes: the message is delivered, and the
        // computed over `model` stays clean.
        let publisher = ReactiveTestVM("p", hub: hub)
        let republishing = publisher.computed("republishing") { () -> Int in
            doc.republishModel()
            return 1
        }
        publisher.activate()
        XCTAssertEqual(republishing.peek(), 1)
        XCTAssertEqual(log.take(), ["doc.model"])
        XCTAssertEqual(title.peek(), "a")
        XCTAssertEqual(evaluations.take(), [])

        // Outside every frame the explicit republish commits `model`.
        doc.model.title = "b"
        doc.republishModel()
        XCTAssertEqual(log.take(), ["doc.model", "w.title"])
        XCTAssertEqual(evaluations.take(), ["title"])
        XCTAssertEqual(title.peek(), "b")
    }

    // ── CompositeVM, CompositeVMOf: current ─────────────────────────────

    func testAComputedOverCurrentIsAnnouncedOnceAfterTheCurrentMessage() throws {
        // R15.1, R15.2
        let hub = hub
        let rows = keep(
            CompositeVMOf<String, ComponentVM>(
                name: "rows", hub: hub, dispatcher: immediate, childrenModels: { ["a", "b"] },
                childModelToChildViewModel: { component($0, hub) }))
        try rows.construct()
        let watcher = ReactiveTestVM("w", hub: hub)
        let current = watcher.computed("current") { rows.current?.name ?? "-" }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        try rows.selectComponent(rows.at(1))
        XCTAssertEqual(log.take(), ["b.isCurrent", "rows.current", "w.current"])
        XCTAssertEqual(current.peek(), "b")
        rows.current = nil
        XCTAssertEqual(log.take(), ["b.isCurrent", "rows.current", "w.current"])
        XCTAssertEqual(current.peek(), "-")
    }

    func testTheDestructClearIsOneWriteOfCurrentAndIsCurrent() throws {
        // R15.2: the clear commits both nodes, and they settle once, after
        // both messages.
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        let a = component("a", hub)
        list.add(a)
        try list.construct()
        try list.selectComponent(a)
        let watcher = ReactiveTestVM("w", hub: hub)
        let selected = watcher.computed("selected") {
            "\(list.current?.name ?? "-")/\(a.isCurrent)"
        }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        try list.destruct()
        XCTAssertEqual(
            log.take().filter { $0.contains(".") }, ["a.isCurrent", "list.current", "w.selected"])
        XCTAssertEqual(selected.peek(), "-/false")
    }

    func testARemovalOfTheCurrentChildIsOneWriteOfItsNativeNodes() throws {
        // R15.2: `count`, `current` and `isCurrent` settle once, after the
        // removal's own messages.
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        let a = component("a", hub)
        list.add(a)
        list.add(component("b", hub))
        try list.construct()
        try list.selectComponent(a)
        let watcher = ReactiveTestVM("w", hub: hub)
        let count = watcher.computed("count") { list.count }
        let current = watcher.computed("current") { list.current?.name ?? "-" }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        XCTAssertTrue(list.remove(a))
        XCTAssertEqual(
            log.take(),
            ["a.isCurrent", "list.current", "list:collection", "w.count", "w.current"])
        XCTAssertEqual(count.peek(), 1)
        XCTAssertEqual(current.peek(), "-")
    }

    // ── CompositeVM, CompositeVMOf, GroupVM: count, items, iteration ────

    func testComputedsOverACompositesMembershipFollowEachChange() throws {
        // R15.1, R15.2
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        try assertMembershipIsTracked(list)
    }

    func testComputedsOverAGroupsMembershipFollowEachChange() throws {
        // R15.1, R15.2
        let list = keep(GroupVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        try assertMembershipIsTracked(list)
    }

    func testAComputedOverACompositeOfModelsFollowsItsPopulation() throws {
        // R15.1, R15.2
        let hub = hub
        let rows = keep(
            CompositeVMOf<String, ComponentVM>(
                name: "rows", hub: hub, dispatcher: immediate, childrenModels: { ["a", "b"] },
                childModelToChildViewModel: { component($0, hub) }))
        let watcher = ReactiveTestVM("w", hub: hub)
        let count = watcher.computed("count") { rows.count }
        watcher.activate()

        try rows.construct()
        XCTAssertEqual(count.peek(), 2)
        XCTAssertEqual(
            watcherNames(watcher, in: reactiveMessageLog(hub)) { rows.clear() }, ["count"])
        XCTAssertEqual(count.peek(), 0)
    }

    /// Computeds over `count`, `snapshot()` (through iteration), `at(_:)` of
    /// `list` are announced after the collection message of each change, and
    /// a move announces only the ones whose value changed.
    private func assertMembershipIsTracked<List: VMCollection & ComponentVMBase>(
        _ list: List, file: StaticString = #filePath, line: UInt = #line
    ) throws where List.Child == ComponentVM {
        let watcher = ReactiveTestVM("w", hub: hub)
        let count = watcher.computed("count") { list.count }
        let names = watcher.computed("names") { list.map(\.name).joined(separator: ",") }
        let first = watcher.computed("first") { list.count > 0 ? list.at(0).name : "-" }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        list.add(component("a", hub))
        list.add(component("b", hub))
        XCTAssertEqual(
            log.take(),
            [
                "list:collection", "w.count", "w.names", "w.first",
                "list:collection", "w.count", "w.names",
            ], file: file, line: line)
        // `at(_:)` alone reads the node too.
        let head = watcher.computed("head") { list.at(0).name }
        head.activate()
        try list.move(from: 1, to: 0)
        XCTAssertEqual(
            log.take(), ["list:collection", "w.names", "w.first", "w.head"], file: file,
            line: line)
        XCTAssertEqual(head.peek(), "b", file: file, line: line)
        XCTAssertEqual(count.peek(), 2, file: file, line: line)
        XCTAssertEqual(names.peek(), "b,a", file: file, line: line)
        XCTAssertEqual(first.peek(), "b", file: file, line: line)
    }

    func testABatchOfACompositeIsOneWriteAnnouncedAfterItsReset() {
        // R15.2: a batch is one write; a read inside it is fresh.
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        assertBatchIsOneWrite(list)
    }

    func testABatchOfAGroupIsOneWriteAnnouncedAfterItsReset() {
        // R15.2
        let list = keep(GroupVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        assertBatchIsOneWrite(list)
    }

    private func assertBatchIsOneWrite<List: VMCollection & ComponentVMBase>(
        _ list: List, file: StaticString = #filePath, line: UInt = #line
    ) where List.Child == ComponentVM {
        let watcher = ReactiveTestVM("w", hub: hub)
        let count = watcher.computed("count") { list.count }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        let batch = list.batchUpdate()
        list.add(component("a", hub))
        list.add(component("b", hub))
        XCTAssertEqual(log.take(), [], file: file, line: line)
        XCTAssertEqual(count.peek(), 2, "a read inside the batch is fresh", file: file, line: line)
        batch.dispose()
        XCTAssertEqual(log.take(), ["list:collection", "w.count"], file: file, line: line)
    }

    func testAReconcileIsOneWriteAnnouncedAfterItsReset() throws {
        // R15.2, R5.7: its batch holds every change, and its reads are untracked.
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        list.add(component("a", hub))
        let watcher = ReactiveTestVM("w", hub: hub)
        let names = watcher.computed("names") { list.map(\.name).joined() }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        try list.reconcile(
            ["x", "y", "z"], itemKey: { $0 }, childKey: \.name,
            create: { component($0, self.hub) })

        XCTAssertEqual(
            log.take().filter { $0.hasSuffix(":collection") || $0 == "w.names" },
            ["list:collection", "w.names"])
        XCTAssertEqual(names.peek(), "xyz")
    }

    func testTheKeysOfAKeyedCompositeFollowItsMembersAndItsCurrent() throws {
        // R15.1: `activeKey` and `get(_:)` read `current` and the membership, once per change.
        let pages = keep(
            KeyedCompositeVM<String, ComponentVM>(
                name: "pages", hub: hub, dispatcher: immediate, retention: .retainAll))
        try pages.construct()
        let watcher = ReactiveTestVM("w", hub: hub)
        let active = watcher.computed("active") { pages.activeKey }
        let bridged = watcher.computed("bridged") {
            Reactive.read(pages, "activeKey") { pages.activeKey }
        }
        let found = watcher.computed("found") { pages.get("a")?.name }
        watcher.activate()
        let log = ReactiveLog<String>()
        log.keep(
            hub.messages.sink { message in
                guard let change = message as? PropertyChangedMessage,
                    change.senderObject === watcher
                else { return }
                let node = ["active": active, "bridged": bridged, "found": found]
                log.append("\(change.propertyName) \(node[change.propertyName]!.peek() ?? "nil")")
            })
        let create = { component($0, self.hub) }

        let a = try pages.open("a", create: create)
        try pages.open("b", create: create)
        XCTAssertTrue(pages.remove(a))
        try pages.open("a", create: create)
        pages.dispose()

        let items = log.take()
        let keys = ["a", "b", "a", "nil"]
        XCTAssertEqual(items.filter { $0.hasPrefix("active") }, keys.map { "active \($0)" })
        XCTAssertEqual(items.filter { $0.hasPrefix("bridged") }, keys.map { "bridged \($0)" })
        XCTAssertEqual(
            items.filter { $0.hasPrefix("found") }, ["a", "nil", "a", "nil"].map { "found \($0)" })
    }

    func testAComputedOverGetIsFreshAfterAReadBeforeTheKeyChanged() throws {
        // R15.2: the key changes after the children, and a construct hook reads in between.
        let pages = keep(
            KeyedCompositeVM<String, ComponentVM>(
                name: "pages", hub: hub, dispatcher: immediate, retention: .retainAll))
        try pages.construct()
        let other = keep(
            CompositeVM<ComponentVM>(
                name: "other", hub: hub, dispatcher: immediate, autoConstructOnAdd: true))
        try other.construct()
        let watcher = ReactiveTestVM("w", hub: hub)
        let found = watcher.computed("found") {
            ["a", "b"].map { pages.get($0)?.name ?? "-" }.joined()
        }
        _ = watcher.computed("size") { pages.count }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        let reading = { [hub] in Reading($0, hub: hub) { _ = found.peek() } }

        try pages.open("a", create: reading)
        XCTAssertEqual(found.peek(), "a-")
        pages.replace(at: 0, with: reading("n"))
        XCTAssertEqual(found.peek(), "--")
        let moved = try pages.open("b", create: reading)
        XCTAssertEqual(found.peek(), "-b")
        try moved.destruct()
        other.add(moved)  // constructs it again, before the transfer commits
        XCTAssertEqual(found.peek(), "--")
        let names = log.take()
        XCTAssertEqual(names.filter { $0 == "w.found" }.count, 4)
        // The commit of the keys announces no `count`: it is 1, 2 and 1.
        XCTAssertEqual(names.filter { $0 == "w.size" }.count, 3)
    }

    func testAComputedOverAContainersCountIsAnnouncedWhenAChildIsAdded() {
        // fix-r1 "R15.1 container membership": `count` is read directly.
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        let summary = ReactiveTestVM("summary", hub: hub)
        let rows = summary.computed("rows") { "\(list.count) rows" }
        summary.activate()

        let names = watcherNames(summary, in: reactiveMessageLog(hub)) {
            list.add(component("row", hub))
        }
        XCTAssertEqual(names, ["rows"])
        XCTAssertEqual(rows.peek(), "1 rows")
    }

    // ── HierarchicalVM: children, parent and the tree getters ───────────

    func testComputedsOverTheTreeGettersAreAnnouncedAfterTheStructureMessages() {
        // R15.1, R15.2, R5.2: the tree getters are tracked through `parent`
        // and `children`.
        let root = keep(Node("root", hub: hub))
        let a = keep(Node("a", hub: hub))
        let b = keep(Node("b", hub: hub))
        root.addChild(a)
        let watcher = ReactiveTestVM("w", hub: hub)
        let children = watcher.computed("children") { root.children.map(\.name) }
        let parent = watcher.computed("parent") { b.parent?.name ?? "-" }
        let depth = watcher.computed("depth") { b.depth }
        let isRoot = watcher.computed("isRoot") { b.isRoot }
        let isLeaf = watcher.computed("isLeaf") { root.isLeaf }
        let isFirst = watcher.computed("isFirst") { a.isFirst }
        let isLast = watcher.computed("isLast") { a.isLast }
        let path = watcher.computed("path") { b.path.map(\.name) }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        root.addChild(b)
        XCTAssertEqual(
            log.take(),
            [
                "root:tree", "b.parent", "w.children", "w.parent", "w.depth", "w.isRoot",
                "w.isLast", "w.path",
            ])
        XCTAssertEqual(children.peek(), ["a", "b"])
        XCTAssertEqual(parent.peek(), "root")
        XCTAssertEqual(depth.peek(), 1)
        XCTAssertFalse(isRoot.peek())
        XCTAssertFalse(isLeaf.peek())
        XCTAssertTrue(isFirst.peek())
        XCTAssertFalse(isLast.peek())
        XCTAssertEqual(path.peek(), ["root", "b"])
    }

    func testAReparentReAnnouncesAComputedOverAGrandchildsDepth() throws {
        // R15.2, R5.2: the grandchild's own parent does not change.
        let root = keep(Node("root", hub: hub))
        let other = keep(Node("other", hub: hub))
        let a = keep(Node("a", hub: hub))
        let grandchild = keep(Node("g", hub: hub))
        let deep = keep(Node("deep", hub: hub))
        root.addChild(a)
        a.addChild(grandchild)
        other.addChild(deep)
        let watcher = ReactiveTestVM("w", hub: hub)
        let depth = watcher.computed("depth") { grandchild.depth }
        let path = watcher.computed("path") { grandchild.path.map(\.name) }
        watcher.activate()
        XCTAssertEqual(depth.peek(), 2)
        XCTAssertEqual(path.peek(), ["root", "a", "g"])

        let names = try watcherNames(watcher, in: reactiveMessageLog(hub)) {
            try deep.reparentChild(a)
        }
        XCTAssertEqual(names, ["depth", "path"])
        XCTAssertEqual(depth.peek(), 3)
        XCTAssertEqual(path.peek(), ["other", "deep", "a", "g"])
    }

    func testAPathReadFromItsCacheStillDependsOnTheParentChain() throws {
        // R5.2, R15.1: a cache hit reads no parent, and still records them.
        let root = keep(Node("root", hub: hub))
        let a = keep(Node("a", hub: hub))
        let b = keep(Node("b", hub: hub))
        let other = keep(Node("other", hub: hub))
        root.addChild(a)
        a.addChild(b)
        XCTAssertEqual(b.path.map(\.name), ["root", "a", "b"], "fills the cache")
        let watcher = ReactiveTestVM("w", hub: hub)
        let path = watcher.computed("path") { b.path.map(\.name) }
        watcher.activate()

        // The computed read the path from the cache only: the parents it
        // recorded are its only sources.
        let names = try watcherNames(watcher, in: reactiveMessageLog(hub)) {
            try other.reparentChild(root)
        }
        XCTAssertEqual(names, ["path"])
        XCTAssertEqual(path.peek(), ["other", "root", "a", "b"])
    }

    func testARemovalReAnnouncesAComputedOverASiblingsIsFirst() {
        // R15.2, R5.2: the sibling's parent does not change.
        let root = keep(Node("root", hub: hub))
        let a = keep(Node("a", hub: hub))
        let b = keep(Node("b", hub: hub))
        root.addChild(a)
        root.addChild(b)
        let watcher = ReactiveTestVM("w", hub: hub)
        let isFirst = watcher.computed("isFirst") { b.isFirst }
        watcher.activate()
        XCTAssertFalse(isFirst.peek())
        let log = reactiveMessageLog(hub)

        root.removeChild(a)
        XCTAssertEqual(log.take(), ["root:tree", "a.parent", "w.isFirst"])
        XCTAssertTrue(isFirst.peek())
    }

    func testInvalidateChildrenReAnnouncesAComputedOverADetachedChildsParent() {
        // R15.2: the detached child's `parent` commits without a message.
        let hub = hub
        let detached = keep(Node("a", hub: hub))
        let root = keep(Node("root", hub: hub) { _ in [detached] })
        XCTAssertEqual(root.children.map(\.name), ["a"])
        let watcher = ReactiveTestVM("w", hub: hub)
        let parent = watcher.computed("parent") { detached.parent?.name ?? "-" }
        watcher.activate()
        XCTAssertEqual(parent.peek(), "root")
        let log = reactiveMessageLog(hub)

        root.invalidateChildren()
        XCTAssertEqual(log.take(), ["root.children", "w.parent"])
        XCTAssertEqual(parent.peek(), "-")
    }

    func testAMaterializationReAnnouncesAComputedOverTheParentOfANodeItAdopts() {
        // R15.2: the lazy factory may return a node that had no parent.
        let hub = hub
        let adopted = keep(Node("adopted", hub: hub))
        let root = keep(Node("root", hub: hub) { _ in [adopted] })
        let watcher = ReactiveTestVM("w", hub: hub)
        let parent = watcher.computed("parent") { adopted.parent?.name ?? "-" }
        watcher.activate()
        XCTAssertEqual(parent.peek(), "-")
        let log = reactiveMessageLog(hub)

        XCTAssertEqual(root.children.map(\.name), ["adopted"])
        XCTAssertEqual(log.take(), ["w.parent"])
        XCTAssertEqual(parent.peek(), "root")
    }

    func testAFirstReadOfChildrenInsideAComputedCommitsTheAdoptedNodesParent() {
        // R15.2, R5.7: the lazy factory runs inside the evaluation; its commit
        // of the adopted node's `parent` is marked when the evaluation returns.
        let hub = hub
        let adopted = keep(Node("adopted", hub: hub))
        let root = keep(Node("root", hub: hub) { _ in [adopted] })
        let watcher = ReactiveTestVM("w", hub: hub)
        let parent = watcher.computed("parent") { adopted.parent?.name ?? "-" }
        watcher.activate()
        XCTAssertEqual(parent.peek(), "-")
        let children = watcher.computed("children") { root.children.map(\.name) }
        let log = reactiveMessageLog(hub)

        XCTAssertEqual(children.peek(), ["adopted"])
        XCTAssertEqual(log.take(), ["w.parent"])
        XCTAssertEqual(parent.peek(), "root")
    }

    func testAMaterializationDuringActivationCommitsTheAdoptedNodesParent() {
        // R15.2: the same inside the baselines of an activation.
        let hub = hub
        let adopted = keep(Node("adopted", hub: hub))
        let root = keep(Node("root", hub: hub) { _ in [adopted] })
        let watcher = ReactiveTestVM("w", hub: hub)
        let parent = watcher.computed("parent") { adopted.parent?.name ?? "-" }
        let children = watcher.computed("children") { root.children.map(\.name) }

        watcher.activate()
        XCTAssertEqual(children.peek(), ["adopted"])
        XCTAssertEqual(parent.peek(), "root")
    }

    func testARematerializationDuringTheSettleOfInvalidateChildrenLeavesTheParentCurrent() {
        // R15.2: the settle evaluates the computed over `children`, whose
        // factory adopts the detached node again inside the evaluation.
        let hub = hub
        let detached = keep(Node("a", hub: hub))
        let root = keep(Node("root", hub: hub) { _ in [detached] })
        XCTAssertEqual(root.children.map(\.name), ["a"])
        let watcher = ReactiveTestVM("w", hub: hub)
        let parent = watcher.computed("parent") { detached.parent?.name ?? "-" }
        let children = watcher.computed("children") { root.children.map(\.name) }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        root.invalidateChildren()
        XCTAssertEqual(log.take(), ["root.children"], "parent and children ended unchanged")
        XCTAssertEqual(detached.parent?.name, "root")
        XCTAssertEqual(parent.peek(), "root")
        XCTAssertEqual(children.peek(), ["a"])
    }

    // ── AggregateVM1 to AggregateVM6: component1 to component6 ──────────

    func testComputedsOverTheSlotsOfEachAggregateAreAnnouncedAfterTheSlotMessages() throws {
        // R15.1, R15.2: the slots commit together, so each computed is
        // announced once, after the aggregate's own messages.
        let hub = hub
        let make = { (name: String) in { component(name, hub) } }
        let one = keep(
            AggregateVM1(name: "one", hub: hub, dispatcher: immediate, factory1: make("c1")))
        let two = keep(
            AggregateVM2(
                name: "two", hub: hub, dispatcher: immediate, factory1: make("c1"),
                factory2: make("c2")))
        let three = keep(
            AggregateVM3(
                name: "three", hub: hub, dispatcher: immediate, factory1: make("c1"),
                factory2: make("c2"), factory3: make("c3")))
        let four = keep(
            AggregateVM4(
                name: "four", hub: hub, dispatcher: immediate, factory1: make("c1"),
                factory2: make("c2"), factory3: make("c3"), factory4: make("c4")))
        let five = keep(
            AggregateVM5(
                name: "five", hub: hub, dispatcher: immediate, factory1: make("c1"),
                factory2: make("c2"), factory3: make("c3"), factory4: make("c4"),
                factory5: make("c5")))
        let six = keep(
            AggregateVM6(
                name: "six", hub: hub, dispatcher: immediate, factory1: make("c1"),
                factory2: make("c2"), factory3: make("c3"), factory4: make("c4"),
                factory5: make("c5"), factory6: make("c6")))
        let watcher = ReactiveTestVM("w", hub: hub)
        let slots: [(ComponentVMBase, ReactiveDerived<[String]>)] = [
            (one, watcher.computed("one") { [one.component1].map(slotName) }),
            (two, watcher.computed("two") { [two.component1, two.component2].map(slotName) }),
            (
                three,
                watcher.computed("three") {
                    [three.component1, three.component2, three.component3].map(slotName)
                }
            ),
            (
                four,
                watcher.computed("four") {
                    [four.component1, four.component2, four.component3, four.component4]
                        .map(slotName)
                }
            ),
            (
                five,
                watcher.computed("five") {
                    [
                        five.component1, five.component2, five.component3, five.component4,
                        five.component5,
                    ].map(slotName)
                }
            ),
            (
                six,
                watcher.computed("six") {
                    [
                        six.component1, six.component2, six.component3, six.component4,
                        six.component5, six.component6,
                    ].map(slotName)
                }
            ),
        ]
        watcher.activate()
        let log = reactiveMessageLog(hub)

        for (arity, (aggregate, computed)) in slots.enumerated() {
            try aggregate.construct()
            let names = (1...arity + 1).map { "c\($0)" }
            let slotMessages = names.indices.map { "\(aggregate.name).component\($0 + 1)" }
            let messages = log.take().filter { $0.contains(".") }
            XCTAssertEqual(messages, slotMessages + ["w.\(aggregate.name)"], aggregate.name)
            XCTAssertEqual(computed.peek(), names, aggregate.name)
        }

        // A reconstruct replaces the slots, which are announced again.
        let identity = ReactiveTestVM("identity", hub: hub)
        let slot = identity.computed("slot") { two.component1.map(ObjectIdentifier.init) }
        identity.activate()
        let first = try XCTUnwrap(two.component1)
        try two.reconstruct()
        XCTAssertNotIdentical(two.component1, first)
        XCTAssertEqual(slot.peek(), two.component1.map(ObjectIdentifier.init))
        XCTAssertEqual(
            log.take().filter { $0.contains(".") },
            ["two.component1", "two.component2", "identity.slot"])
    }

    // ── AsyncResourceVM: state ──────────────────────────────────────────

    func testAComputedOverAResourcesStateIsAnnouncedAfterEachStateMessage() async {
        // R15.1, R15.2
        let resource = keep(
            AsyncResourceVM<String>(
                name: "res", loader: { "data" }, hub: hub, dispatcher: immediate))
        let watcher = ReactiveTestVM("w", hub: hub)
        let status = watcher.computed("status") { resource.state.status.rawValue }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        await resource.load()
        XCTAssertEqual(log.take(), ["res.state", "w.status", "res.state", "w.status"])
        XCTAssertEqual(status.peek(), "Ready")
        resource.reset()
        XCTAssertEqual(log.take(), ["res.state", "w.status"])
        XCTAssertEqual(status.peek(), "Idle")
    }

    func testAHubObserverOfTheStateMessageReadsTheOwnersComputedFresh() async {
        // attack-r2-ordering OR1, R15.2: `await query.load()` drives the
        // resource the item created.
        let item = keep(Item("item", hub: hub))
        Reactive.activate(item)
        let seen = ReactiveLog<String>()
        seen.keep(
            hub.messages.sink { message in
                guard let change = message as? PropertyChangedMessage,
                    change.senderObject === item.query, change.propertyName == "state"
                else { return }
                seen.append("state=\(item.query.state.status.rawValue) text=\(item.statusText)")
            })

        await item.query.load()
        XCTAssertEqual(seen.take(), ["state=Loading text=Loading", "state=Ready text=Ready"])
    }

    func testALocalObserverOfTheResourceThatSubscribedFirstReadsTheOwnersComputedFresh() async {
        // attack-r2-ordering OR3, R15.2: the resource's observer subscribed
        // before the item was activated.
        let item = keep(Item("item", hub: hub))
        let seen = ReactiveLog<String>()
        seen.keep(
            item.query.propertyChanged.sink { name in
                guard name == "state" else { return }
                seen.append("state=\(item.query.state.status.rawValue) text=\(item.statusText)")
            })
        Reactive.activate(item)

        await item.query.load()
        XCTAssertEqual(seen.take(), ["state=Loading text=Loading", "state=Ready text=Ready"])
    }

    // ── State first (R15.2) ─────────────────────────────────────────────

    func testAHubObserverOfAStatusMessageReadsAComputedOverIsConstructedFresh() throws {
        // attack-r2-ordering OR2, R15.2
        let lamp = keep(Lamp(name: "lamp", hub: hub, dispatcher: immediate))
        Reactive.activate(lamp)
        let seen = ReactiveLog<String>()
        seen.keep(
            hub.messages.sink { message in
                guard let change = message as? ConstructionStatusChangedMessage,
                    change.senderObject === lamp
                else { return }
                seen.append(
                    "\(change.status.name): isConstructed=\(lamp.isConstructed) label=\(lamp.label)"
                )
            })

        try lamp.construct()
        try lamp.destruct()
        XCTAssertEqual(
            seen.take(),
            [
                "Constructing: isConstructed=false label=off",
                "Constructed: isConstructed=true label=on",
                "Destructing: isConstructed=false label=off",
                "Destructed: isConstructed=false label=off",
            ])
    }

    #if DEBUG
        func testAComputedOverAContainersIsConstructedIsFreshBetweenTheSealAndThePublication()
            throws
        {
            // R15.2: the construct seal flips the status before the
            // Constructed publication, and commits it there.
            let list = keep(
                CompositeVM<ComponentVM>(
                    name: "list", hub: hub, dispatcher: immediate, autoConstructOnAdd: true))
            list.add(component("row", hub))
            let watcher = ReactiveTestVM("w", hub: hub)
            let constructed = watcher.computed("constructed") { list.isConstructed }
            watcher.activate()
            let sealed = ReactiveLog<String>()
            list.lateChildProbeForTesting = { _, stage in
                guard case .sealed = stage else { return }
                sealed.append("status=\(list.status.name) computed=\(constructed.peek())")
            }
            let log = reactiveMessageLog(hub)

            try list.construct()
            XCTAssertEqual(sealed.take(), ["status=Constructed computed=true"])
            XCTAssertEqual(log.take().filter { $0.hasPrefix("w.") }, ["w.constructed"])
        }
    #endif

    func testAWriteByAHubObserverDuringAPublicationIsAnnouncedAfterTheLibrarysLocalEmission() {
        // fix-r2 R15.2: a publication holds the drain.
        let mirror = keep(Mirror(name: "mirror", hub: hub, dispatcher: immediate))
        let legacy = keep(Legacy(name: "legacy", hub: hub, dispatcher: immediate))
        let order = ReactiveLog<String>()
        order.keep(
            hub.messages.sink { message in
                guard message.senderObject === legacy else { return }
                mirror.copy = legacy.count
            })
        order.keep(legacy.propertyChanged.sink { order.append("legacy:\($0)") })
        order.keep(mirror.propertyChanged.sink { order.append("mirror:\($0)") })

        legacy.bump()
        XCTAssertEqual(order.take(), ["legacy:count", "mirror:copy"])
    }

    func testASelectionMoveDoesNotAnnounceAnUnchangedComputedOverTheRowsIsCurrent() throws {
        // attack-r2-ordering OR4, R15.2: the move is one write of `current`
        // and both `isCurrent` nodes.
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        let a = component("a", hub)
        let b = component("b", hub)
        list.add(a)
        list.add(b)
        try list.construct()
        try list.selectComponent(a)
        let summary = ReactiveTestVM("summary", hub: hub)
        let evaluations = ReactiveLog<Int>()
        let selected = summary.computed("selected") { () -> Int in
            let count = [a, b].filter(\.isCurrent).count
            evaluations.append(count)
            return count
        }
        summary.activate()
        XCTAssertEqual(evaluations.take(), [1])

        let names = try watcherNames(summary, in: reactiveMessageLog(hub)) {
            try list.selectComponent(b)
        }
        XCTAssertEqual(names, [], "selected stayed 1 across the move")
        XCTAssertEqual(evaluations.take(), [1], "evaluated once")
        XCTAssertEqual(selected.peek(), 1)
    }

    // ── The table (R15.1, R17.1, R17.2) ─────────────────────────────────

    func testReleaseNativeNodesEmptiesTheTableAndANewReadTracksANewNode() throws {
        // R15.1, R17.1
        let vm = keep(component("v", hub))
        let watcher = ReactiveTestVM("w", hub: hub)
        let constructed = watcher.computed("constructed") { vm.isConstructed }
        watcher.activate()
        let released = try XCTUnwrap(nativeNode("isConstructed", of: vm))

        vm.releaseNativeNodes()
        XCTAssertNil(nativeNode("isConstructed", of: vm))
        try vm.construct()
        XCTAssertFalse(constructed.peek(), "the released node is never committed again")

        // A new read makes a new node, which is committed.
        let fresh = watcher.computed("fresh") { vm.isConstructed }
        fresh.activate()
        let made = try XCTUnwrap(nativeNode("isConstructed", of: vm))
        XCTAssertNotIdentical(made, released)
        try vm.destruct()
        XCTAssertFalse(fresh.peek())
    }

    /// The native node `name` of `vm`, if its table has one.
    private func nativeNode(_ name: String, of vm: ComponentVMBase) -> ReactiveVersion? {
        vm._reactiveLock.withLock { vm._reactiveStorage?.native.node(name) }
    }

    /// The names that `watcher` announced while `body` ran, from `log`.
    private func watcherNames(
        _ watcher: ReactiveTestVM, in log: ReactiveLog<String>, _ body: () throws -> Void
    ) rethrows -> [String] {
        _ = log.take()
        try body()
        let prefix = "\(watcher.name)."
        return log.take().filter { $0.hasPrefix(prefix) }.map { String($0.dropFirst(prefix.count)) }
    }
}

/// The name of an aggregate slot, or `-`.
private func slotName(_ slot: ComponentVMBase?) -> String {
    slot?.name ?? "-"
}
