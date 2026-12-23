//
// ReactiveWrappers — the `Observed` and `Computed` property wrappers of a
// view-model (R3.1, R3.2, §4.5), their binding through `Mirror`, the throwing
// forms `Reactive.set` and `Reactive.read`, and the private values `Signal`
// and `Memo` (R3.11).
//
// A wrapper has no `projectedValue`: a projected value takes the access level
// of the wrapped property, so it would publish a write path (ADR-0234 §2.2
// rule 1). Only the enclosing-instance subscript is used, which reaches the
// view-model. The view-model binds its wrappers at the first of: a helper
// call, its activation, or the first access through a wrapper.
//
import Foundation

/// A wrapper that a view-model binds (R3.1, R3.2).
protocol ReactiveWrapper: AnyObject {
    /// The nodes of this wrapper on `vm`, owned by `owner` and named `name`.
    /// It makes the nodes and changes nothing; `install` stores them.
    func binding(on vm: ComponentVMBase, owner: any ReactiveOwner, name: String)
        -> ReactiveWrapperBinding
}

/// The nodes of one wrapper, made outside the view-model's lock.
struct ReactiveWrapperBinding {
    /// Stores the nodes in the wrapper. It runs under the view-model's
    /// `_reactiveLock`.
    let install: () -> Void
    /// The published node: the state node, or the computed node.
    let node: ReactiveNode
    /// The entry of a computed wrapper.
    let computed: ReactiveComputedEntry?
}

/// Where one wrapper is stored: the class level (0 is the view-model's own
/// class, 1 its superclass, …), the stored property's index at that level,
/// and the name, the storage label without its leading `_` (§4.5).
struct ReactiveWrapperSlot {
    let level: Int
    let index: Int
    let name: String
}

/// The wrapper layout of each view-model class, found once per class: the
/// process-wide state of the binding, behind one leaf lock.
final class ReactiveRegistry: @unchecked Sendable {
    static let shared = ReactiveRegistry()

    private let lock = NSLock()
    /// The wrapper slots of each class, superclass first and in declaration
    /// order; empty for a class with no wrapper. Classes are never unloaded,
    /// so a class's identifier is never reused.
    private var layouts: [ObjectIdentifier: [ReactiveWrapperSlot]] = [:]

    func layout(of type: AnyClass) -> [ReactiveWrapperSlot]? {
        lock.withLock { layouts[ObjectIdentifier(type)] }
    }

    func record(_ layout: [ReactiveWrapperSlot], of type: AnyClass) {
        lock.withLock { layouts[ObjectIdentifier(type)] = layout }
        if !layout.isEmpty { ReactiveSwitchStorage.shared.update { $0.hasRegisteredNames = true } }
    }
}

/// Finds the wrappers of a view-model.
enum ReactiveWrappers {
    /// The wrappers that `vm`'s own classes declare, superclass first and in
    /// declaration order, each named by its storage label without the leading
    /// `_` (§4.5).
    ///
    /// The first view-model of each class is walked with `Mirror`, which
    /// reads every stored property of its own classes once; the walk stops at
    /// the first VMx library class, whose stored properties are guarded by
    /// its own locks and declare no wrapper. The walk records the class's
    /// layout. A later view-model of the class reads only its wrapper
    /// properties, which are never reassigned, and a class with no wrapper is
    /// not read at all. A `Mirror` read takes none of the locks that guard a
    /// property, so a view-model is bound before it is shared with another
    /// thread: on the thread that made it, at its first construct, local
    /// subscription, container add, wrapper access or helper call. Each
    /// view-model is bound once. #2164 (threading) owns any further hardening.
    static func declared(by vm: ComponentVMBase) -> [(name: String, wrapper: any ReactiveWrapper)] {
        let type: AnyClass = Swift.type(of: vm)
        if let layout = ReactiveRegistry.shared.layout(of: type) {
            return layout.isEmpty ? [] : read(layout, of: vm)
        }
        let found = discover(vm)
        ReactiveRegistry.shared.record(found.map(\.slot), of: type)
        return found.map { ($0.slot.name, $0.wrapper) }
    }

    /// The full walk of the first view-model of a class.
    private static func discover(
        _ vm: ComponentVMBase
    ) -> [(slot: ReactiveWrapperSlot, wrapper: any ReactiveWrapper)] {
        var levels: [Mirror] = []
        var level: Mirror? = Mirror(reflecting: vm)
        while let current = level, !isLibraryClass(current.subjectType) {
            levels.append(current)
            level = current.superclassMirror
        }
        var found: [(slot: ReactiveWrapperSlot, wrapper: any ReactiveWrapper)] = []
        for (depth, mirror) in levels.enumerated().reversed() {
            for (index, child) in mirror.children.enumerated() {
                guard let wrapper = child.value as? any ReactiveWrapper, let label = child.label
                else { continue }
                let name = label.hasPrefix("_") ? String(label.dropFirst()) : label
                found.append((ReactiveWrapperSlot(level: depth, index: index, name: name), wrapper))
            }
        }
        return found
    }

    /// Reads only the wrapper properties of `vm`, at the slots of its class.
    private static func read(
        _ layout: [ReactiveWrapperSlot], of vm: ComponentVMBase
    ) -> [(name: String, wrapper: any ReactiveWrapper)] {
        var levels = [Mirror(reflecting: vm)]
        let deepest = layout.map(\.level).max() ?? 0
        while levels.count <= deepest, let next = levels[levels.count - 1].superclassMirror {
            levels.append(next)
        }
        return layout.compactMap { slot in
            guard slot.level < levels.count else { return nil }
            // `children` is a lazy collection: only the indexed property is read.
            let children = levels[slot.level].children
            let child = children[children.index(children.startIndex, offsetBy: slot.index)]
            guard let wrapper = child.value as? any ReactiveWrapper else { return nil }
            return (slot.name, wrapper)
        }
    }

    private static func isLibraryClass(_ type: Any.Type) -> Bool {
        String(reflecting: type).hasPrefix("VMx.")
    }
}

/// Registered state (R3.1): `@Observed var isEmpty = false`. The initial
/// value is set before `super.init` and announces nothing. A read is tracked
/// (R5.1), and an assignment is one write (R6.1); an equal value is no write
/// (R6.2). Inside an evaluation frame an assignment traps (R16.7, §4.5);
/// `Reactive.set` is the throwing form.
@propertyWrapper
final class Observed<Value>: ReactiveWrapper {
    private let initial: Value
    private let equality: ReactiveEquality<Value>
    /// Stored once, when the view-model binds its wrappers. Read and written
    /// under the view-model's `_reactiveLock`.
    private var node: ReactiveSource<Value>?

    init(wrappedValue: Value) where Value: Equatable {
        self.initial = wrappedValue
        self.equality = .equatable
    }

    init(wrappedValue: Value, equals: @escaping (Value, Value) -> Bool) {
        self.initial = wrappedValue
        self.equality = ReactiveEquality(equals)
    }

    @available(*, unavailable, message: "accessed through the enclosing view-model")
    var wrappedValue: Value {
        get { fatalError("accessed through the enclosing view-model") }
        set { fatalError("accessed through the enclosing view-model") }
    }

    static subscript<VM: ComponentVMBase>(
        _enclosingInstance vm: VM,
        wrapped wrappedKeyPath: ReferenceWritableKeyPath<VM, Value>,
        storage storageKeyPath: ReferenceWritableKeyPath<VM, Observed<Value>>
    ) -> Value {
        get { vm[keyPath: storageKeyPath].read(on: vm) }
        set { vm[keyPath: storageKeyPath].source(on: vm).set(newValue) }
    }

    /// A tracked read (R5.1). A probe binds nothing (R19.1): a state that is
    /// not bound was never written, so it has its initial value.
    private func read(on vm: ComponentVMBase) -> Value {
        if let node = vm._reactiveLock.withLock({ node }) { return node.read() }
        if ReactiveTracking.isProbing { return initial }
        return source(on: vm).read()
    }

    /// The node of this wrapper on `vm`. The first access binds `vm`'s
    /// wrappers; later ones take only `vm`'s own lock.
    func source(on vm: ComponentVMBase) -> ReactiveSource<Value> {
        if let node = vm._reactiveLock.withLock({ node }) { return node }
        vm._bindReactiveWrappers()
        guard let node = vm._reactiveLock.withLock({ node }) else {
            preconditionFailure(ReactiveWrappers.unbound(vm))
        }
        return node
    }

    func binding(on vm: ComponentVMBase, owner: any ReactiveOwner, name: String)
        -> ReactiveWrapperBinding
    {
        let node = ReactiveSource(owner: owner, name: name, initial: initial, equality: equality)
        return ReactiveWrapperBinding(install: { self.node = node }, node: node, computed: nil)
    }
}

/// A registered computed (R3.2) over a function of the view-model, which
/// captures no `self` (SE-0249):
///
/// ```swift
/// @Computed(\SectionVM.collapsedValue) var collapsed: Bool
/// private var collapsedValue: Bool { isEmpty || !isExpanded }
/// ```
///
/// Before activation a read calls the function directly and memoizes nothing
/// (R3.10). From activation on, a read goes through the node: it is memoized
/// (R3.9), tracked (R5.4) and announced when it changes. An assignment traps.
/// Outside every evaluation, a read of a computed in error state traps
/// (R16.8); `Reactive.read` is the throwing form.
@propertyWrapper
final class Computed<Value>: ReactiveWrapper {
    private let evaluate: (ComponentVMBase) -> Value
    private let equality: ReactiveEquality<Value>
    /// Stored once, when the view-model binds its wrappers. Read and written
    /// under the view-model's `_reactiveLock`.
    private var node: ReactiveDerived<Value>?

    init<VM: ComponentVMBase>(_ evaluate: @escaping (VM) -> Value) where Value: Equatable {
        self.evaluate = Self.erase(evaluate)
        self.equality = .equatable
    }

    init<VM: ComponentVMBase>(
        _ evaluate: @escaping (VM) -> Value, equals: @escaping (Value, Value) -> Bool
    ) {
        self.evaluate = Self.erase(evaluate)
        self.equality = ReactiveEquality(equals)
    }

    @available(*, unavailable, message: "accessed through the enclosing view-model")
    var wrappedValue: Value {
        get { fatalError("accessed through the enclosing view-model") }
        set { fatalError("accessed through the enclosing view-model") }
    }

    static subscript<VM: ComponentVMBase>(
        _enclosingInstance vm: VM,
        wrapped wrappedKeyPath: ReferenceWritableKeyPath<VM, Value>,
        storage storageKeyPath: ReferenceWritableKeyPath<VM, Computed<Value>>
    ) -> Value {
        get { vm[keyPath: storageKeyPath].read(on: vm) }
        set { preconditionFailure("\(vm.reactiveLabel): a @Computed property is read-only") }
    }

    /// A plain read: memoized once activated (R3.9), else a direct call
    /// (R3.10). After Disposed an activated computed returns its last value,
    /// and one that was never activated calls its function (R5.6).
    func read(on vm: ComponentVMBase) -> Value {
        let node = derived(on: vm)
        guard node.isActivated else { return node.readUnactivated() }
        let value = node.read()
        ReactiveDiagnostics.noteRead(of: node, on: vm)
        return value
    }

    /// The throwing read (`Reactive.read`, R16.1, R16.8).
    func readThrowing(on vm: ComponentVMBase) throws -> Value {
        let node = derived(on: vm)
        guard node.isActivated else { return try node.readUnactivatedThrowing() }
        let value = try node.readThrowing()
        ReactiveDiagnostics.noteRead(of: node, on: vm)
        return value
    }

    /// The node of this wrapper on `vm`, as `Observed.source(on:)` finds it. A
    /// probe binds nothing (R19.1): it keeps a node of its own for a wrapper
    /// that is not bound, which detects a cycle as the bound one does.
    private func derived(on vm: ComponentVMBase) -> ReactiveDerived<Value> {
        if let node = vm._reactiveLock.withLock({ node }) { return node }
        if let probe = ReactiveThread.current.probe,
            let node = probe.node(of: self, { makeNode(on: vm, owner: vm, name: "computed").node })
                as? ReactiveDerived<Value>
        {
            return node
        }
        vm._bindReactiveWrappers()
        guard let node = vm._reactiveLock.withLock({ node }) else {
            preconditionFailure(ReactiveWrappers.unbound(vm))
        }
        return node
    }

    func binding(on vm: ComponentVMBase, owner: any ReactiveOwner, name: String)
        -> ReactiveWrapperBinding
    {
        let made = makeNode(on: vm, owner: owner, name: name)
        return ReactiveWrapperBinding(
            install: { self.node = made.node }, node: made.node,
            computed: ReactiveComputedEntry(
                name: name, node: made.node, invalidation: made.invalidation))
    }

    private func makeNode(
        on vm: ComponentVMBase, owner: any ReactiveOwner, name: String
    ) -> (node: ReactiveDerived<Value>, invalidation: ReactiveVersion) {
        let invalidation = ReactiveVersion(owner: owner, name: "\(name):invalidate")
        let evaluate = self.evaluate
        // The node holds the view-model weakly: the view-model holds the
        // wrapper, which holds the node. Only a read through the view-model
        // calls the function of a node whose owner is gone (R5.6).
        let node = ReactiveDerived(owner: owner, name: name, equality: equality) {
            [weak vm] (_: Value?) -> Value in
            invalidation.read()
            guard let vm else { preconditionFailure("the view-model of \(name) is gone") }
            return evaluate(vm)
        }
        return (node, invalidation)
    }

    private static func erase<VM: ComponentVMBase>(
        _ evaluate: @escaping (VM) -> Value
    ) -> (ComponentVMBase) -> Value {
        { vm in
            guard let typed = vm as? VM else {
                preconditionFailure("a @Computed over \(VM.self) is declared on \(type(of: vm))")
            }
            return evaluate(typed)
        }
    }
}

extension ReactiveWrappers {
    /// The trap of a wrapper that the view-model's `Mirror` did not list.
    static func unbound(_ vm: ComponentVMBase) -> String {
        "\(vm.reactiveLabel): a reactive wrapper was not bound; a view-model that declares one "
            + "must not replace its Mirror (CustomReflectable)"
    }
}

extension Reactive {
    /// The throwing form of an `Observed` assignment (§4.5, R6.1, R16.7):
    /// `try Reactive.set(\SectionVM._isEmpty, on: self, to: true)`. Inside an
    /// evaluation frame it throws `ReactiveError.write`, applies nothing and
    /// fails the frame.
    static func set<VM: ComponentVMBase, Value>(
        _ storage: ReferenceWritableKeyPath<VM, Observed<Value>>, on vm: VM, to value: Value
    ) throws {
        try ReactiveTracking.refuseInProbe("A write")
        try vm[keyPath: storage].source(on: vm).write(value)
    }

    /// The throwing form of a `Computed` read (§4.5, R16.1, R16.8): a computed
    /// in error state throws its error, and a read that closes a cycle throws
    /// `ReactiveError.cycle`.
    static func read<VM: ComponentVMBase, Value>(
        _ storage: KeyPath<VM, Computed<Value>>, on vm: VM
    ) throws -> Value {
        try vm[keyPath: storage].readThrowing(on: vm)
    }
}

/// A private signal of a view-model (R3.11). It is never announced.
final class Signal<Value> {
    let node: ReactiveSource<Value>
    /// The owner of a signal created after the disposal started (R3.4). The
    /// node holds its owner weakly, so the signal keeps it.
    private let releasedOwner: ReactiveReleasedOwner?

    init(_ node: ReactiveSource<Value>, releasedOwner: ReactiveReleasedOwner?) {
        self.node = node
        self.releasedOwner = releasedOwner
    }

    /// A tracked read (R5.1). An assignment is one write (R6.1); inside an
    /// evaluation frame it traps (R16.7, §4.5).
    var value: Value {
        get { node.read() }
        set { node.set(newValue) }
    }

    /// The value, recorded nowhere (R5.5).
    func peek() -> Value { node.peek() }
}

/// A private memo of a view-model (R3.11). It is evaluated lazily, when a
/// read finds it dirty, and never announced.
final class Memo<Value> {
    let node: ReactiveDerived<Value>
    private let invalidation: ReactiveVersion
    /// The owner of a memo created after the disposal started (R3.4).
    private let releasedOwner: ReactiveReleasedOwner?

    init(
        _ node: ReactiveDerived<Value>, invalidation: ReactiveVersion,
        releasedOwner: ReactiveReleasedOwner?
    ) {
        self.node = node
        self.invalidation = invalidation
        self.releasedOwner = releasedOwner
    }

    /// A tracked read that brings the memo up to date (R5.4).
    var value: Value { node.read() }

    /// Brings the memo up to date and records nothing (R5.5).
    func peek() -> Value { node.peek() }

    /// One write that makes the memo dirty (R6.1). Inside an evaluation
    /// frame it throws `ReactiveError.write` and applies nothing (R16.7).
    func invalidate() throws {
        try Reactive.bump([invalidation])
    }
}
