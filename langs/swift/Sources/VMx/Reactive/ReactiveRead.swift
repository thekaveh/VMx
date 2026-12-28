//
// ReactiveRead — `Reactive.read(_:_:get:)` and announcement nodes (phase 3b,
// internal): a computed follows a view-model that still notifies by hand, or
// any library object by the name of one of its native nodes.
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3: R15.3
// (`read` and announcement nodes; §6 question 1: the graph's own announcement
// bumps them too), R15.4 (the migration bridge), R16.7 (a publication inside
// an evaluation frame commits nothing), R17.1 and §4.5, §4.7 (a plain object
// is a usage error, which traps).
//
// An announcement node belongs to one source, a view-model or a forwarding
// decorator, and lives in the source's `ReactiveVMState`, under its leaf
// `_reactiveLock`. An emission that a decorator makes bumps the decorator's
// node and not the one of the view-model it wraps. The helper
// `_notifyPropertyChanged` and the local-only raise `_raisePropertyChanged`
// bump it inside their library publication (`_libraryPublication`), before
// they deliver anything; the nodes are released when the VM-local surface
// completes. An announcement node does not subscribe to `propertyChanged`, so
// taking one activates nothing (R4.2 b).
//
import Foundation

/// What `Reactive.read(_:_:get:)` records for a name it accepts (R15.3).
enum ReactiveReadDependency {
    /// These nodes: the announcement node of each decorator layer that the
    /// read passes, outermost first, and then the node that the name resolves
    /// to, a registered state or computed, a native node or an announcement
    /// node. Never empty.
    case nodes([ReactiveNode])
    /// Nothing besides the getter's own reads: a registered computed that is
    /// not activated is a plain call (R3.10), and a disposed source records
    /// nothing (R5.6).
    case getter
}

/// A library object that is not a view-model and that `Reactive.read` takes
/// (R15.3).
protocol ReactiveReadSource: AnyObject {
    /// The dependency of `name`, or `nil` when `name` names no native node.
    /// Unless `recording`, it is `.getter` and no node is made.
    func _readDependency(_ name: String, recording: Bool) -> ReactiveReadDependency?
}

/// A view-model class whose native nodes go beyond `status`,
/// `isConstructed` and `isCurrent` (R15.1, the rows of phase 3a).
protocol ReactiveNativeRow: AnyObject {
    /// Each extra name that `Reactive.read` takes, with the native node it
    /// reads.
    var _reactiveNativeRow: [String: String] { get }
}

extension Reactive {
    /// Returns `get()`, and inside a frame records a dependency on `name` of
    /// `source` (R15.3, R15.4): the nodes that `ReactiveInterop.dependency`
    /// decides, also when `get` reads something else. `get` runs as part of
    /// the frame, so its own reads are recorded too (R5.3). The dependency is
    /// recorded before `get` reads the value, so a commit of another thread in
    /// between finds the frame (R18.4); a computed is recorded after it, with
    /// the version that `get` brought up to date. A source that has
    /// no dependency for `name`, such as a plain object, is a usage error and
    /// traps, inside or outside a frame (§4.5, §4.7). With the switch off, or
    /// outside every frame, it records nothing and makes no node.
    static func read<Source: AnyObject, Value>(
        _ source: Source, _ name: String, get: () -> Value
    ) -> Value {
        guard let dependency = ReactiveInterop.dependency(of: source, name) else {
            preconditionFailure(ReactiveInterop.usage(source, name))
        }
        guard case .nodes(let nodes) = dependency else { return get() }
        let live = nodes.filter { !$0.isOwnerDisposed }
        for node in live where !(node is ReactiveDerivedNode) { ReactiveTracking.track(node) }
        let value = get()
        for case let node as ReactiveDerivedNode in live { ReactiveTracking.track(node) }
        return value
    }
}

enum ReactiveInterop {
    /// The dependency that `Reactive.read(source, name)` records (R15.3), or
    /// `nil` for a usage error. It binds no wrapper and activates nothing.
    /// With the switch off, or outside every frame, it is `.getter` for every
    /// name it accepts, and it makes no node and no view-model storage, as
    /// the prototype's `read` does (`bridge.ts`).
    ///
    /// - A view-model: (a) its registered state or computed `name`, when its
    ///   wrappers are bound, then a native node of its class; (b) otherwise
    ///   the announcement node of (view-model, `name`).
    /// - A forwarding decorator can override a property or pass it on: its
    ///   registered node, else its announcement node and what the layer below
    ///   gives, down to the first layer that registered `name`.
    /// - A library object with native nodes: the node `name` reads; `nil`
    ///   for another name.
    /// - Any other object: `nil`.
    static func dependency(of source: AnyObject, _ name: String) -> ReactiveReadDependency? {
        let recording = Reactive.nativeTracking && ReactiveTracking.isTracking
        if let vm = source as? ComponentVMBase {
            return recording ? vm._readDependency(name) : .getter
        }
        if let object = source as? ReactiveReadSource {
            return object._readDependency(name, recording: recording)
        }
        return nil
    }

    /// The text of the usage error of `Reactive.read(source, name)`.
    static func usage(_ source: AnyObject, _ name: String) -> String {
        "Reactive.read(_:_:get:): \(type(of: source)) has no change stream for '\(name)' "
            + "(not a VMx object, or no native node of that name)"
    }
}

extension ComponentVMBase {
    /// The dependency of `Reactive.read(self, name)` inside a frame with the
    /// switch on (R15.3); see `ReactiveInterop.dependency(of:_:)`.
    func _readDependency(_ name: String) -> ReactiveReadDependency {
        // R5.6: a view-model that published Disposed records nothing.
        let disposed = hasPublishedDisposed
        var nodes: [ReactiveNode] = []
        var layer = self
        while true {
            if let node = layer._registeredNode(name) {
                // R3.10: a computed that is not activated is a plain call.
                let isPlain = (node as? ReactiveDerivedNode).map { !$0.isActivated } ?? false
                if !isPlain { nodes.append(node) }
                break
            }
            let below = layer._wrappedLayer
            let native = below == nil ? layer._nativeName(name) : nil
            if !disposed,
                let node = native.map(layer._nativeNode) ?? layer._announcementNode(name)
            {
                nodes.append(node)
            }
            guard let below else { break }
            layer = below
        }
        return nodes.isEmpty ? .getter : .nodes(nodes)
    }

    /// The native node that the library property `name` of this view-model
    /// reads (R15.1), or `nil` when `name` names none.
    private func _nativeName(_ name: String) -> String? {
        let row = (self as? ReactiveNativeRow)?._reactiveNativeRow
        return ReactiveNatives.viewModel[name] ?? row?[name]
    }

    /// The node of the registered state or computed `name`; `nil` while the
    /// wrappers are not bound, which this does not do.
    private func _registeredNode(_ name: String) -> ReactiveNode? {
        _reactiveLock.withLock {
            _reactiveFlags.isBound ? _reactiveStorage?.registered[name] : nil
        }
    }

    /// The announcement node of (`self`, `name`), made now when there is none
    /// (R15.3); `nil` once the VM-local surface completed.
    private func _announcementNode(_ name: String) -> ReactiveVersion? {
        ReactiveNativeTable.node(name, kind: .announcement, owner: self) { body in
            _reactiveLock.withLock {
                let state = _reactiveStateLocked()
                return state.announcementsReleased ? nil : body(&state.announcements)
            }
        }
    }

    /// Commits the nodes that follow the emission `send`, as part of the
    /// library publication that makes it on the VM-local surface of this
    /// view-model, before it delivers anything (R15.3): the announcement node
    /// of the source, when one exists. Also the graph's own announcement
    /// bumps it (§6 question 1). A decorator is a source of its own, so an
    /// emission of a decorator does not bump the node of this view-model: a
    /// computed of the decorator over the wrapped property of its name would
    /// otherwise run again without end. A decorator that sends a native name
    /// by hand overrides the property, so that send commits the native node.
    /// Inside an evaluation frame nothing is committed (R16.7), so a getter
    /// that notifies a name it reads cannot run itself again.
    func _commitEmission(_ send: ReactiveSend) {
        let source = send.decorator ?? self
        var nodes = [
            source._reactiveLock.withLock {
                source._reactiveStorage?.announcements.node(send.name)
            }
        ]
        if send.decorator != nil, !send.byGraph, let native = _nativeName(send.name) {
            nodes.append(_reactiveLock.withLock { _reactiveStorage?.native.node(native) })
        }
        ReactiveLibrary.commitNative(nodes.compactMap { $0 }, publication: true)
    }

    /// Passes the send of `name` by this forwarding decorator on to the
    /// view-model that it wraps (ADR-0221). The outermost decorator that
    /// sends is the source of the emission (R15.3).
    func _passOn(_ name: String, _ send: () -> Void) {
        guard Reactive.nativeTracking else { return send() }
        let thread = ReactiveThread.current
        let saved = thread.passedSend
        let identity = ObjectIdentifier(_ownershipIdentity)
        if saved?.identity != identity || saved?.name != name {
            thread.passedSend = (identity, name, self)
        }
        defer { thread.passedSend = saved }
        send()
    }

    /// The decorator that passes a send of `name` on to this view-model now.
    /// The mark is taken, so a send that an observer makes during the delivery
    /// has its own source.
    func _takePassedSend(_ name: String) -> ComponentVMBase? {
        let thread = ReactiveThread.current
        guard let passed = thread.passedSend, passed.name == name,
            passed.identity == ObjectIdentifier(self)
        else { return nil }
        thread.passedSend = nil
        return passed.decorator
    }

    /// Releases the announcement nodes at the graph release and when the
    /// VM-local surface completes, at the disposal (R15.3, R17.1): their
    /// edges are removed, they are never bumped again, and no new one is
    /// made. With the switch off there is nothing to release.
    func _releaseAnnouncementNodes() {
        guard Reactive.nativeTracking else { return }
        // The nodes are released after the lock.
        let nodes = _reactiveLock.withLock { () -> [ReactiveVersion] in
            guard let state = _reactiveStorage else { return [] }
            state.announcementsReleased = true
            return state.announcements.removeAll()
        }
        for node in nodes { node.release() }
    }
}

// ── The view-model rows of R15.1 (phase 3a) ─────────────────────────────

extension ComponentVMOf: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.modeled }
}

extension CompositeVM: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.composite }
}

extension GroupVM: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.group }
}

extension HierarchicalVM: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.hierarchical }
}

extension AggregateVM1: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.aggregates[0] }
}

extension AggregateVM2: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.aggregates[1] }
}

extension AggregateVM3: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.aggregates[2] }
}

extension AggregateVM4: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.aggregates[3] }
}

extension AggregateVM5: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.aggregates[4] }
}

extension AggregateVM6: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.aggregates[5] }
}

extension AsyncResourceVM: ReactiveNativeRow {
    var _reactiveNativeRow: [String: String] { ReactiveNatives.resource }
}
