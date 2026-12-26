//
// NativeNodes — the native nodes of the view-model classes (phase 3a,
// internal): the per-instance table, the tracked read of a native property,
// its commit at the publication point, and the library publication with its
// producer flush.
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3: R15.1
// (native nodes and their table), R15.2 (state first), R16.7 (a publication
// inside an evaluation frame commits nothing), R9.8 (producer order), R5.6,
// R17.1 and R17.2.
//
// Lock order: the table lives in the view-model's `ReactiveVMState`, under
// its leaf `_reactiveLock`. A commit takes that lock and then the graph lock,
// one after the other. Both are leaves, so a commit may run under the
// view-model's `lifecycleLock`, a container's `membershipGate` or a
// resource's `resourceLock`. There it only marks the dependents: it evaluates
// nothing and delivers nothing.
//
import Foundation

/// The native nodes of one library object, by property name (R15.1). A node
/// is created at the first tracked read of its property and committed at the
/// property's publication point. A node holds its dependents weakly, so the
/// table keeps none of them (R17.2).
struct ReactiveNativeTable {
    private var nodes: [String: ReactiveVersion] = [:]

    var isEmpty: Bool { nodes.isEmpty }

    /// The node of `name`; `nil` while no frame has read the property.
    func node(_ name: String) -> ReactiveVersion? { nodes[name] }

    /// Stores `node` for `name` unless the table has one, and returns the
    /// stored node.
    mutating func insert(_ node: ReactiveVersion, for name: String) -> ReactiveVersion {
        if let existing = nodes[name] { return existing }
        nodes[name] = node
        return node
    }

    /// Empties the table. The nodes are returned, so that they are released
    /// after the caller's lock.
    mutating func removeAll() -> [ReactiveVersion] {
        defer { nodes = [:] }
        return Array(nodes.values)
    }

    /// The node `name` of a table, made now when the table has none (R15.1,
    /// R15.3). `access` runs its body on the table under the table's lock,
    /// or returns `nil` when the table takes no node (a released table). The
    /// node is made outside the lock, because a node takes its index from
    /// the graph; when another thread stored one first, this one is dropped.
    static func node(
        _ name: String, kind: ReactiveNode.Kind, owner: (any ReactiveOwner)?,
        access: ((inout ReactiveNativeTable) -> ReactiveVersion?) -> ReactiveVersion??
    ) -> ReactiveVersion? {
        guard let found = access({ $0.node(name) }) else { return nil }
        if let found { return found }
        let created = ReactiveVersion(kind, owner: owner, name: name)
        return access({ $0.insert(created, for: name) }) ?? nil
    }
}

/// One emission of `name` on the VM-local surface of a view-model.
struct ReactiveSend {
    let name: String
    /// The switch of native tracking.
    let tracking: Bool
    /// The forwarding decorator that made the emission; `nil` for the
    /// view-model itself (R15.3).
    var decorator: ComponentVMBase?
    /// The graph's own announcement (R8.3).
    var byGraph = false

    /// A send that comes after the queued announcements of its view-model
    /// (R9.8).
    var followsAnnouncements: Bool { tracking && !byGraph }
}

extension ComponentVMBase {
    /// `value`, the native property `name` that the caller reads under its
    /// library lock, with the read recorded in the running frame (R15.1,
    /// R5.1). The read is recorded before `value` is evaluated: a commit of
    /// another thread in between finds the frame (R18.4). With the switch off,
    /// outside every frame, or once this view-model published Disposed (R5.6),
    /// nothing is recorded. The node is made at the first recorded read.
    ///
    /// It is inlined, so a getter with the switch off pays one read of the
    /// switch: an uncontended `OSAllocatedUnfairLock` (ReactiveLibrary.swift).
    @inline(__always)
    func _tracked<Value>(_ name: String, _ value: @autoclosure () -> Value) -> Value {
        _trackNative(name)
        return value()
    }

    /// Records a read of the native property `name` in the running frame;
    /// see `_tracked(_:_:)`.
    @inline(__always)
    func _trackNative(_ name: String) {
        if Reactive.nativeTracking { _recordNativeRead(name) }
    }

    /// The tracked read of `_trackNative(_:)` with the switch on.
    private func _recordNativeRead(_ name: String) {
        guard ReactiveTracking.isTracking, !hasPublishedDisposed else { return }
        _nativeNode(name)?.read()
    }

    /// The native node `name` of this view-model, made now when its table
    /// has none (R15.1).
    func _nativeNode(_ name: String) -> ReactiveVersion? {
        ReactiveNativeTable.node(name, kind: .native, owner: self) { body in
            _reactiveLock.withLock { body(&_reactiveStateLocked().native) }
        }
    }

    /// Commits the native nodes `names` of this view-model at their
    /// publication point, before anything is delivered (R15.2): call it where
    /// the library stores the new values. A property that no frame read has
    /// no node and costs one lookup. It only marks the dependents, so the
    /// caller may hold its leaf locks; the library operation around it
    /// settles them (`ReactiveLibrary`).
    ///
    /// Inside an evaluation frame a `publication` (an explicit republish)
    /// commits nothing (R16.7; Swift has no stream-fed route to report on,
    /// §4.7). The one library change that runs there, a lazy children
    /// factory, is marked when the outermost evaluation returns.
    func _commitNative(_ names: [String], publication: Bool = false) {
        guard Reactive.nativeTracking else { return }
        let nodes = _reactiveLock.withLock { () -> [ReactiveVersion] in
            guard let table = _reactiveStorage?.native, !table.isEmpty else { return [] }
            return names.compactMap { table.node($0) }
        }
        ReactiveLibrary.commitNative(nodes, publication: publication)
    }

    /// Empties this view-model's native-node table and removes the nodes'
    /// edges (R15.1, R17.1). The old nodes are never committed again. A
    /// disposal calls it after the dispose clear of its container, which
    /// still commits `isCurrent` (spec/06 §4.3 rule 9). With the switch off
    /// there is no table.
    func releaseNativeNodes() {
        guard Reactive.nativeTracking else { return }
        // The nodes are released after the lock.
        let nodes = _reactiveLock.withLock { _reactiveStorage?.native.removeAll() ?? [] }
        for node in nodes { node.release() }
    }

    /// Runs `deliver`, a library publication of this view-model. The
    /// publication holds the drain and its deliveries run untracked (R15.2,
    /// R5.8). A publication that emits a name on the VM-local surface,
    /// `announcing`, first commits the nodes that follow the emission (R15.3).
    /// With the switch off it runs `deliver` directly.
    func _libraryPublication(announcing send: ReactiveSend? = nil, _ deliver: () -> Void) {
        ReactiveLibrary.run(.publication, tracking: send?.tracking ?? Reactive.nativeTracking) {
            if let send { _commitEmission(send) }
            deliver()
        }
    }

    /// Runs `deliver`, a library publication that is a send of this
    /// view-model outside the graph: it comes after the queued announcements
    /// up to and including this view-model's last one (R9.8). It can run later
    /// on another thread (`ReactiveDrain.sendInOrder`, R18.8). With the switch
    /// off it runs `deliver` directly.
    func _librarySend(_ deliver: @escaping () -> Void) {
        guard Reactive.nativeTracking else { return deliver() }
        ReactiveDrain.sendInOrder(of: self) { self._libraryPublication(deliver) }
    }

    /// Prepares a send of `name` by the helper, or by the local-only raise
    /// (`byHelper` false), before it is admitted. In development a send of a
    /// registered name is reported (R19.3). With native tracking off, and with
    /// no wrapper in the process or the development diagnostics off, this
    /// costs one read of the switches.
    func _prepareSend(of name: String, byHelper: Bool) -> ReactiveSend {
        let switches = ReactiveSwitchStorage.shared.value
        var send = ReactiveSend(name: name, tracking: switches.nativeTracking)
        let diagnosed =
            switches.hasRegisteredNames && switches.developmentDiagnostics(for: self)
        guard send.tracking || diagnosed else { return send }
        // Both marks are taken before an observer can run.
        send.decorator = _takePassedSend(name)
        send.byGraph = byHelper && _takeGraphEmission(name)
        if send.byGraph { return send }
        if diagnosed { ReactiveDiagnostics.noteSend(of: name, on: self) }
        return send
    }

    /// True when the graph is delivering its announcement of `name` of this
    /// view-model through the helper now (R9.8): that is no send outside the
    /// graph, so it flushes nothing. The mark is taken, so a helper call that
    /// an observer makes during the delivery flushes.
    func _takeGraphEmission(_ name: String) -> Bool {
        let thread = ReactiveThread.current
        guard let emission = thread.graphEmission, emission.name == name,
            emission.identity == ObjectIdentifier(_ownershipIdentity)
        else { return false }
        thread.graphEmission = nil
        return true
    }
}
