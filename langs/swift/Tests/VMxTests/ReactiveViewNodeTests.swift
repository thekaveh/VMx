//
// Native nodes of the filtered view, the tree selection, the modal and the
// notification view-models (#3105): every property that announces its changes
// on a library channel is tracked like state (R15.1), and the library commits
// it before it delivers anything (R15.2). Native tracking is on in each test
// (`ReactiveNativeTestCase`).
//
import Combine
import Foundation
import XCTest

@testable import VMx

private final class Node: HierarchicalVM<String, Node> {
    init(_ name: String, hub: MessageHub) {
        super.init(
            model: name, childrenFactory: { _ in [] }, hub: hub,
            dispatcher: ImmediateDispatcher.shared, name: name)
    }
}

final class ReactiveViewNodeTests: ReactiveNativeTestCase {
    private let hub = MessageHub()

    /// Appends `label(value)` to `log` for each value of `publisher`.
    private func record<P: Publisher>(
        _ publisher: P, in log: ReactiveLog<String>, _ label: @escaping (P.Output) -> String
    ) where P.Failure == Never {
        log.keep(publisher.sink { log.append(label($0)) })
    }

    private func row(_ name: String) -> ComponentVM {
        ComponentVM(name: name, hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
    }

    /// A composite of plain rows, on a hub that no test watches.
    private func source(_ names: String...) -> CompositeVM<ComponentVM> {
        let source = CompositeVM<ComponentVM>(
            name: "source", hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
        for name in names { source.add(row(name)) }
        return source
    }

    private func names(_ rows: [ComponentVM]) -> String {
        rows.map(\.name).joined(separator: ",")
    }

    /// Whether `object` still has the native node `name`.
    private func hasNode(_ name: String, of object: some ReactiveNativeObject) -> Bool {
        ReactiveObjectNodes.shared.withLock { object._reactiveNatives.table.node(name) != nil }
    }

    // ── FilteredCompositeVM ─────────────────────────────────────────────

    func testComputedsOverAFilteredViewAreAnnouncedOnceAfterEachChange() {
        // R15.1, R15.2
        let list = source("a", "b")
        let view = FilteredCompositeVM(list)
        let watcher = ReactiveTestVM("w", hub: hub)
        let visible = watcher.computed("visible") { self.names(view.visible) }
        let count = watcher.computed("count") { view.visibleCount }
        let current = watcher.computed("current") { view.current?.name ?? "-" }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(view.collectionChanged, in: log) { _ in
            "reset \(visible.peek())/\(count.peek())/\(current.peek())"
        }
        record(view.changed, in: log) { _ in "changed \(current.peek())" }

        list.add(row("c"))
        XCTAssertEqual(
            log.take(), ["reset a,b,c/3/a", "changed a", "w.visible", "w.count"])
        view.setPredicate { $0.name != "a" }
        XCTAssertEqual(
            log.take(),
            ["reset b,c/2/b", "changed b", "w.visible", "w.count", "w.current"])
        view.setOrder { $0.name > $1.name }
        XCTAssertEqual(log.take(), ["reset c,b/2/b", "changed b", "w.visible"])
        view.moveToFirstVisible()
        XCTAssertEqual(log.take(), ["changed c", "w.current"])
        view.setCurrent(nil)
        XCTAssertEqual(log.take(), ["changed -", "w.current"])
        view.refresh()
        XCTAssertEqual(log.take(), ["reset c,b/2/c", "changed c", "w.current"])
        list.removeAt(2)
        XCTAssertEqual(
            log.take(), ["reset b/1/b", "changed b", "w.visible", "w.count", "w.current"])
    }

    func testAComputedOverAScoredViewFollowsRefreshScores() {
        // R15.1, R15.2
        var scores: [String: Double] = ["a": 1, "b": 2]
        let view = ScoredFilteredCompositeVM(source("a", "b"), scorer: { scores[$0.name] })
        let watcher = ReactiveTestVM("w", hub: hub)
        let visible = watcher.computed("visible") { self.names(view.visible) }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        scores["b"] = nil
        view.refreshScores()
        XCTAssertEqual(log.take(), ["w.visible"])
        XCTAssertEqual(visible.peek(), "a")
    }

    func testAFrameThatBuildsAFilteredViewDoesNotDependOnItsSourceOrPredicate() throws {
        // R5.7
        let list = source("a")
        let watcher = ReactiveTestVM("w", hub: hub)
        let limit = watcher.state("limit", 0)
        var evaluations = 0
        _ = watcher.computed("built") { () -> Bool in
            evaluations += 1
            return FilteredCompositeVM(list, predicate: { _ in limit.read() >= 0 }).wrap
        }
        watcher.activate()
        XCTAssertEqual(evaluations, 1)

        list.add(row("b"))
        try limit.write(1)
        XCTAssertEqual(evaluations, 1)
    }

    func testDisposingAFilteredViewDropsItsNativeNodes() {
        // R15.1, R17.1
        let view = FilteredCompositeVM(source("a"))
        let watcher = ReactiveTestVM("w", hub: hub)
        let count = watcher.computed("count") { view.visibleCount }
        watcher.activate()
        XCTAssertTrue(hasNode("visible", of: view))
        let log = reactiveMessageLog(hub)

        view.dispose()
        XCTAssertFalse(hasNode("visible", of: view))
        XCTAssertEqual(count.peek(), 1)
        XCTAssertEqual(log.take(), [], "the frozen projection does not change")
    }

    // ── TreeSelection ───────────────────────────────────────────────────

    func testAComputedOverATreeSelectionIsAnnouncedOnceAfterCurrentChanged() throws {
        // R15.1, R15.2: also when the current node leaves the tree, and at
        // the disposal.
        let tree = MessageHub()
        let root = Node("root", hub: tree)
        let child = Node("child", hub: tree)
        try root.addChild(child)
        let selection = TreeSelection(root: root)
        let watcher = ReactiveTestVM("w", hub: hub)
        let current = watcher.computed("current") { selection.current?.name ?? "-" }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(selection.currentChanged, in: log) {
            "node:\($0?.name ?? "-") fresh=\(current.peek())"
        }

        try selection.select(child)
        XCTAssertEqual(log.take(), ["node:child fresh=child", "w.current"])
        try selection.select(child)
        XCTAssertEqual(log.take(), [], "no change, no commit")
        try selection.select(root)
        XCTAssertEqual(log.take(), ["node:root fresh=root", "w.current"])
        selection.clear()
        XCTAssertEqual(log.take(), ["node:- fresh=-", "w.current"])
        try selection.select(child)
        _ = log.take()
        child.dispose()
        XCTAssertEqual(log.take(), ["node:- fresh=-", "w.current"])
        try selection.select(root)
        _ = log.take()
        selection.dispose()
        XCTAssertEqual(log.take(), ["w.current"])
        XCTAssertEqual(current.peek(), "-")
        XCTAssertFalse(hasNode("current", of: selection))
    }

    func testANodeThatLeavesTheTreeInsideAHubBatchClearsTheSelectionWhenTheHubDelivers() throws {
        // R15.2
        let tree = MessageHub()
        let root = Node("root", hub: tree)
        let child = Node("child", hub: tree)
        try root.addChild(child)
        let selection = TreeSelection(root: root)
        try selection.select(child)
        let watcher = ReactiveTestVM("w", hub: hub)
        let current = watcher.computed("current") { selection.current?.name ?? "-" }
        watcher.activate()
        let log = reactiveMessageLog(hub)

        try tree.batch {
            child.dispose()
            XCTAssertEqual(current.peek(), "child")
        }
        XCTAssertEqual(log.take(), ["w.current"])
        XCTAssertEqual(current.peek(), "-")
    }

    func testASelectionInsideAComputedThrowsTheRefusalAndChangesNothing() throws {
        // R5.7, R16.7
        let root = Node("root", hub: MessageHub())
        let selection = TreeSelection(root: root)
        let watcher = ReactiveTestVM("w", hub: hub)
        let probe = watcher.computed("probe") { () -> Int in
            try? selection.select(root)
            return 0
        }
        watcher.activate()

        XCTAssertThrowsError(try probe.readThrowing())
        XCTAssertNil(selection.current)
    }

    // ── BasicModalVM ────────────────────────────────────────────────────

    func testComputedsOverAModalAreAnnouncedOnceAtItsDismissal() {
        // R15.1, R15.2: by `dismiss(_:)`, and by `dispose()` with the
        // cancellation result.
        for (dismiss, result) in [
            ({ (modal: BasicModalVM<String>) in modal.dismiss("ok") }, "ok"),
            ({ (modal: BasicModalVM<String>) in modal.dispose() }, "cancelled"),
        ] {
            let modal = BasicModalVM(cancellationResult: "cancelled")
            let watcher = ReactiveTestVM("w", hub: hub)
            let dismissed = watcher.computed("dismissed") { modal.isDismissed }
            let shown = watcher.computed("shown") { modal.result ?? "-" }
            watcher.activate()
            let log = reactiveMessageLog(hub)
            record(modal.dismissed, in: log) {
                "dismissed:\($0) fresh=\(dismissed.peek())/\(shown.peek())"
            }

            dismiss(modal)
            XCTAssertEqual(
                log.take(),
                ["dismissed:\(result) fresh=true/\(result)", "w.dismissed", "w.shown"])
            modal.dismiss("late")
            XCTAssertEqual(log.take(), [])
            XCTAssertEqual(shown.peek(), result)
            XCTAssertFalse(hasNode("isDismissed", of: modal))
        }
    }

    // ── NotificationVM and ConfirmationVM ───────────────────────────────

    private struct Pending {
        let notifications = NotificationHub()
        let item = VMx.Notification(type: .confirmation, message: "sure?")
        let scheduler = VirtualTimeScheduler()

        init() { notifications.postWithoutWaiting(item) }
    }

    /// The resolutions of a notification; the last two need a `ConfirmationVM`.
    private enum Path: CaseIterable {
        case dismissCommand, dismiss, resolveWith, hub, expiry, approve, reject
    }

    private func viewModel(for path: Path, _ pending: Pending) -> NotificationVM {
        guard path == .approve || path == .reject else {
            return NotificationVM(
                notification: pending.item, hub: pending.notifications,
                scheduler: pending.scheduler, lifespan: 10)
        }
        return ConfirmationVM(
            notification: pending.item, hub: pending.notifications,
            scheduler: pending.scheduler, lifespan: 10)
    }

    private func resolve(_ vm: NotificationVM, by path: Path, _ pending: Pending) {
        let confirmation = vm as? ConfirmationVM
        switch path {
        case .dismissCommand: vm.dismissCommand.execute()
        case .dismiss: vm.dismiss()
        case .resolveWith: vm.resolveWith(.reject)
        case .hub: pending.notifications.resolve(pending.item, .reject)
        case .expiry: pending.scheduler.advance(toSeconds: 10)
        case .approve: confirmation?.approveCommand.execute()
        case .reject: confirmation?.rejectCommand.execute()
        }
    }

    func testIsResolvedIsAnnouncedOnceAfterEachResolutionAndBeforeTheHubResolves() {
        // R15.1, R15.2
        for path in Path.allCases {
            let pending = Pending()
            let vm = viewModel(for: path, pending)
            let watcher = ReactiveTestVM("w", hub: hub)
            let resolved = watcher.computed("resolved") { vm.isResolved }
            watcher.activate()
            let log = reactiveMessageLog(hub)
            record(vm.propertyChanged, in: log) { "\($0) \(resolved.peek())" }
            let snapshots = ReactiveLog<String>()
            record(pending.notifications.pending.dropFirst(), in: snapshots) {
                "\($0.count) \(resolved.peek())"
            }

            resolve(vm, by: path, pending)
            XCTAssertEqual(
                log.take(),
                ["isResolved true", "remaining true", "opacity true", "w.resolved"], "\(path)")
            // The view-model learns of a resolution by the hub from the same
            // stream, so another subscriber can come first there.
            if path != .hub { XCTAssertEqual(snapshots.take(), ["0 true"], "\(path)") }
            vm.dispose()
        }
    }

    func testRemainingAndOpacityAreAnnouncedOncePerDecayTick() {
        // R15.1, R15.2
        let pending = Pending()
        let vm = NotificationVM(
            notification: pending.item, hub: pending.notifications, scheduler: pending.scheduler,
            lifespan: 10, tickInterval: 2)
        let watcher = ReactiveTestVM("w", hub: hub)
        let remaining = watcher.computed("remaining") { vm.remaining }
        let opacity = watcher.computed("opacity") { vm.opacity }
        watcher.activate()
        let log = reactiveMessageLog(hub)
        record(vm.propertyChanged, in: log) { "\($0) \(remaining.peek())/\(opacity.peek())" }

        pending.scheduler.advance(toSeconds: 2)
        XCTAssertEqual(
            log.take(), ["remaining 8.0/0.8", "opacity 8.0/0.8", "w.remaining", "w.opacity"])
        pending.scheduler.advance(toSeconds: 5)
        XCTAssertEqual(
            log.take(), ["remaining 6.0/0.6", "opacity 6.0/0.6", "w.remaining", "w.opacity"])
        vm.dispose()
        XCTAssertFalse(hasNode("remaining", of: vm))
    }
}
