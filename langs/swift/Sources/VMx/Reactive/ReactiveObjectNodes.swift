//
// ReactiveObjectNodes — the native nodes of the library classes that are not
// view-models (phase 3b, internal): `ExpandableState`, `DiscriminatorVM`,
// `FormVM`, `DerivedProperty`, `SearchableState`, the paged compositions,
// the collections, `SelectionSet`, `ChangeSet`, `ChoiceState`,
// `AsyncRelayCommand`, `FilteredCompositeVM`, `TreeSelection`,
// `BasicModalVM` and `NotificationVM`. The view-model classes keep theirs in NativeNodes.swift.
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3: R15.1
// (native nodes and their table; a library object that is not a view-model
// drops its table when it is disposed), R15.2 (state first), R16.7 and R17.2.
//
// Each object keeps its table in its own `_reactiveNatives` field, which only
// `ReactiveObjectNodes` reads and writes, under its one process-wide leaf
// lock. With the switch off nothing here runs: a getter pays one read of the
// switch, and the field, an empty table, allocates nothing.
//
// Lock order: the lock is a leaf. A node is made outside it, because a node
// takes its index from the graph, and a commit marks the dependents after it.
// A class calls these functions with none of its own locks held.
//
import Foundation

/// The native nodes of one library object that is not a view-model (R15.1).
struct ReactiveObjectNatives {
    var table = ReactiveNativeTable()
    /// Set at the object's disposal: the table is empty from then on, a read
    /// records nothing and no node is made (R15.1, R17.1).
    var released = false
}

/// The leaf lock of every `_reactiveNatives` field.
final class ReactiveObjectNodes: @unchecked Sendable {
    static let shared = ReactiveObjectNodes()

    private let lock = NSLock()

    /// Runs `body` under the lock. `body` must not make a node, run user
    /// code or release a node.
    func withLock<R>(_ body: () -> R) -> R {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }
}

/// A library object that is not a view-model and has native nodes (R15.1).
protocol ReactiveNativeObject: ReactiveReadSource {
    /// The object's native nodes; read and written only by the functions
    /// below, under `ReactiveObjectNodes.shared`.
    var _reactiveNatives: ReactiveObjectNatives { get set }
}

/// A library object whose names for `Reactive.read(_:_:get:)` are its own
/// native nodes (R15.3).
protocol ReactiveNamedNatives: ReactiveNativeObject {
    /// Each name that `Reactive.read` takes, with the native node it reads
    /// (R15.1). A static table (`ReactiveNatives`), so a read builds none.
    static var _reactiveNativeNames: [String: String] { get }
}

extension ReactiveNativeObject {
    /// `value`, the native property `name`, with the read recorded in the
    /// running frame (R15.1, R5.1), before `value` is evaluated, as in
    /// NativeNodes.swift. With the switch off, outside every frame, or once
    /// the object is disposed, nothing is recorded. The node is made at the
    /// first recorded read.
    @inline(__always)
    func _tracked<Value>(_ name: String, _ value: @autoclosure () -> Value) -> Value {
        _trackNative(name)
        return value()
    }

    /// Records a read of the native property `name`; see `_tracked(_:_:)`.
    @inline(__always)
    func _trackNative(_ name: String) {
        if Reactive.nativeTracking { _recordNativeRead(name) }
    }

    /// The tracked read of `_trackNative(_:)` with the switch on.
    private func _recordNativeRead(_ name: String) {
        guard ReactiveTracking.isTracking else { return }
        _nativeNode(name)?.read()
    }

    /// The native node `name`, made now when the table has none; `nil` once
    /// the object is disposed.
    func _nativeNode(_ name: String) -> ReactiveVersion? {
        ReactiveNativeTable.node(name, kind: .native, owner: nil) { body in
            ReactiveObjectNodes.shared.withLock {
                _reactiveNatives.released ? nil : body(&_reactiveNatives.table)
            }
        }
    }

    /// Commits the native nodes `names` at their publication point, before
    /// anything is delivered (R15.2): call it inside the library operation
    /// that changes them, after the object's own locks are released. A
    /// property that no frame read has no node and costs one lookup. With
    /// the switch off `names` is not evaluated, so a mutation allocates
    /// nothing for it.
    @inline(__always)
    func _commitNative(_ names: @autoclosure () -> [String]) {
        if Reactive.nativeTracking { _commitNativeNodes(names()) }
    }

    /// The commit of `_commitNative(_:)`, for a caller that read the switch
    /// on already.
    func _commitNativeNodes(_ names: [String]) {
        guard !names.isEmpty else { return }
        let nodes = ReactiveObjectNodes.shared.withLock { () -> [ReactiveVersion] in
            let table = _reactiveNatives.table
            return table.isEmpty ? [] : names.compactMap { table.node($0) }
        }
        ReactiveLibrary.commitNative(nodes)
    }

    /// Drops the table at the object's disposal (R15.1, R17.1): the nodes
    /// are never committed again, and a later read records nothing.
    func _releaseNativeNodes() {
        guard Reactive.nativeTracking else { return }
        // The nodes are released after the lock.
        _ = ReactiveObjectNodes.shared.withLock { () -> [ReactiveVersion] in
            _reactiveNatives.released = true
            return _reactiveNatives.table.removeAll()
        }
    }

    /// The dependency of `Reactive.read` on the native node `node`: the node
    /// when `recording`, else nothing besides the getter (R15.3).
    func _nativeDependency(_ node: String, recording: Bool) -> ReactiveReadDependency {
        guard recording, let node = _nativeNode(node) else { return .getter }
        return .nodes([node])
    }
}

extension ReactiveNamedNatives {
    /// The dependency of `Reactive.read(self, name)`: the native node that
    /// `name` reads, or `nil` when `name` names none (R15.3).
    func _readDependency(_ name: String, recording: Bool) -> ReactiveReadDependency? {
        guard let node = Self._reactiveNativeNames[name] else { return nil }
        return _nativeDependency(node, recording: recording)
    }
}

/// The names that `Reactive.read(_:_:get:)` takes for each library class,
/// each with the native node it reads (R15.1, R15.3), built once.
enum ReactiveNatives {
    /// Every view-model.
    static let viewModel = names("status", "isConstructed", "isCurrent")
    static let modeled = names("model", "modeledHint")
    static let composite = names("current", "count")
    static let group = names("count")
    /// The derived tree getters read the `parent` or `children` node.
    static let hierarchical = names("children", "parent").merging(
        [
            "isLeaf": "children", "depth": "parent", "isRoot": "parent", "isFirst": "parent",
            "isLast": "parent", "path": "parent",
        ], uniquingKeysWith: { $1 })
    /// The slots of `AggregateVM1` to `AggregateVM6`, by arity minus one.
    static let aggregates = (1...6).map { arity in
        names((1...arity).map { "component\($0)" })
    }
    static let resource = names("state")

    static let expansion = names("isExpanded")
    static let discriminator = names("activeKey", "modalDepth")
    static let form = names("model", "snapshot", "isDirty", "errors", "isValid", "isApproving")
    static let derived = names("value")
    static let search = names("searchTerm")
    static let paged = names(
        "pageSize", "currentPageIndex", "pageCount", "isPagingEnabled", "items", "count")
    static let tokenPaged = names("items", "currentToken", "hasMore")
    /// The collections whose reads all read one node, `count`.
    static let counted = names("count")
    static let selection = ["items": "items", "count": "items"]
    static let changes = ["count": "count", "isEmpty": "count"]
    static let choice = names("current", "options")
    static let command = names("isExecuting")
    static let filteredView = [
        "visible": "visible", "visibleCount": "visible", "current": "current",
    ]
    static let treeSelection = names("current")
    static let modal = ["isDismissed": "isDismissed", "result": "isDismissed"]
    static let notification = [
        "isResolved": "isResolved", "remaining": "remaining", "opacity": "remaining",
    ]

    /// Names that are their own nodes.
    private static func names(_ names: String...) -> [String: String] {
        self.names(names)
    }

    private static func names(_ names: [String]) -> [String: String] {
        Dictionary(uniqueKeysWithValues: names.map { ($0, $0) })
    }
}
