//
// KeyedCompositeVM<Key, Child> — a composite that opens one child per key.
//
// See spec/06-composite-vm.md §10, ADR-0452 and KEYED-001..KEYED-005.
//
import Foundation

/// What `KeyedCompositeVM.open(_:create:)` does with the child that was active
/// before it.
public enum KeyedRetention: Sendable, Equatable {
    /// The previous keyed child leaves: it is removed, destructed when it is
    /// Constructed, and disposed.
    case disposeInactive
    /// The previous child stays a member and keeps its key.
    case retainAll
}

/// The refusal of `KeyedCompositeVM.open(_:create:)` and `close(_:)`.
public enum KeyedCompositeError: Error, Equatable {
    /// Another `open` or `close` of the composite is running. Nothing changed.
    case operationInProgress
}

extension KeyedCompositeError: LocalizedError {
    public var errorDescription: String? {
        "The composite is already opening or closing a key."
    }
}

/// A composite that opens one child per key: a tab, a mode or a selected kind.
///
/// `open(_:create:)` selects the child of a key, or creates, adds, constructs
/// and selects a new one. The retention policy says what happens to the child
/// that was active before. The composite always constructs an added child
/// while it is Constructed, and it selects synchronously.
///
/// The inherited operations stay available. A child that they add has no key,
/// and a keyed child that they take out loses its key and is not disposed.
/// Selecting through `current` disposes nothing. `builder()` and `create(_:)`
/// make a plain `CompositeVM`.
open class KeyedCompositeVM<Key: Hashable, Child: ComponentVMBase>: CompositeVM<Child> {
    private let retention: KeyedRetention
    /// Guarded by `membershipGate`. The keys change only in the member hooks.
    private let state = KeyedState<Key, Child>()

    public init(
        name: String,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        retention: KeyedRetention = .disposeInactive
    ) {
        self.retention = retention
        super.init(
            name: name,
            hub: hub,
            dispatcher: dispatcher,
            currentSelector: { [state] _ in state.gate.withLock { state.lastActive } },
            autoConstructOnAdd: true
        )
        state.gate = membershipGate
    }

    // The keys change only with the members, and `activeKey` changes only with
    // `current`, so both read those native nodes (R15.1).

    /// The key of `current`, or `nil` when nothing or a child without a key is
    /// current.
    public var activeKey: Key? {
        guard let current, status != .disposed else { return nil }
        return membershipGate.withLock { state.keyOfChild[ObjectIdentifier(current)] }
    }

    /// The child of `key`, or `nil`.
    public func get(_ key: Key) -> Child? {
        _trackNative("count")
        guard status != .disposed else { return nil }
        return membershipGate.withLock { state.childOfKey[key] }
    }

    /// Makes the child of `key` current and returns it.
    ///
    /// A key without a child gets the one that `create` returns: it is added,
    /// constructed while this composite is Constructed, and then selected. With
    /// `.disposeInactive`, the child that was active before then leaves.
    ///
    /// The new child is constructed before the previous one leaves. When
    /// `create`, the add or the construct fails, the previous child stays
    /// current, a new child that nobody owns is disposed, and the failure is
    /// thrown. A failure after the selection, such as a throwing destruct of
    /// the previous child, is thrown when the switch is complete.
    ///
    /// - Throws: `KeyedCompositeError.operationInProgress` while another `open`
    ///   or `close` of this composite runs, the error of `create`, the
    ///   `ContainerOwnershipError` of a refused add or removal, the
    ///   `CompositeMembershipError` of a refused selection, or the error of the
    ///   previous child's `destruct()`.
    @discardableResult
    public func open(_ key: Key, create: (Key) throws -> Child) throws -> Child {
        try ReactiveLibrary.refusing("open(_:create:)", .call) {
            let operation = try begin(key)
            defer { end() }
            let child: Child
            var failure: Error?
            if let existing = get(key), selectExisting(existing, operation, &failure) {
                child = existing
            } else {
                child = try create(key)
                expect(child, adding: child, in: operation)
                if case .failure(let error) = addResult(child) {
                    disposeUnownedCandidates(parent: self, [child])
                    throw error
                }
                failure = select(child)
            }
            if let leaving = leavingAfterSelection(child, operation, refused: failure != nil) {
                _ = leave(leaving, operation, &failure)
            }
            if let failure { throw failure }
            return child
        }
    }

    /// Selects the child that the key already has. Returns `false`, and changes
    /// nothing, when the child lost the key after the lookup: the key then has
    /// no child (rule 2).
    private func selectExisting(
        _ child: Child, _ operation: KeyedOperation<Key, Child>, _ failure: inout Error?
    ) -> Bool {
        expect(child, adding: nil, in: operation)
        failure = changeKeyed(child, operation) { select(child) }
        return failure != nil || operation.kept
    }

    /// The child that `open` selects, which it adds first when it is new.
    private func expect(
        _ child: Child, adding: Child?, in operation: KeyedOperation<Key, Child>
    ) {
        membershipGate.withLock {
            operation.child = child
            operation.adding = adding
            operation.selected = false
        }
    }

    #if DEBUG
        /// Runs after a call found a child by its key, and before the call
        /// selects or removes it. Only tests set it.
        var beforeKeyedChangeForTesting: (() -> Void)?
    #endif

    /// Runs `change`, this call's own selection or removal of `child`, which
    /// does nothing when the child has lost its key by then (`_lostKeyLocked`).
    private func changeKeyed<T>(
        _ child: Child, _ operation: KeyedOperation<Key, Child>, _ change: () throws -> T
    ) rethrows -> T {
        #if DEBUG
            beforeKeyedChangeForTesting?()
        #endif
        operation.kept = false
        membershipGate.withLock { operation.acting = child }
        defer { membershipGate.withLock { operation.acting = nil } }
        return try change()
    }

    /// The child that leaves once `child` was selected or `refused`, if one
    /// does: the child that was active before a switch (rule 4), or a new child
    /// that the setter refused (rule 3).
    private func leavingAfterSelection(
        _ child: Child, _ operation: KeyedOperation<Key, Child>, refused: Bool
    ) -> Child? {
        membershipGate.withLock {
            var leaving: Child?
            if operation.selected || state.lastActive === child {
                // A callback can have made the previous child active again.
                if retention == .disposeInactive, operation.previous !== child,
                    operation.previous !== state.lastActive
                {
                    leaving = operation.previous
                }
            } else if refused && operation.admitted {
                leaving = child
            }
            guard let leaving, state.keyOfChild[ObjectIdentifier(leaving)] != nil else {
                return nil
            }
            return leaving
        }
    }

    /// Ends the child of `key`, under either retention policy: it leaves this
    /// composite, is destructed when it is Constructed, and is disposed.
    /// Returns `false` when the key has no child.
    ///
    /// - Throws: `KeyedCompositeError.operationInProgress` while another `open`
    ///   or `close` of this composite runs, the `ContainerOwnershipError` of a
    ///   refused removal, or the error of the child's `destruct()`.
    @discardableResult
    public func close(_ key: Key) throws -> Bool {
        try ReactiveLibrary.refusing("close(_:)", .call) {
            let operation = try begin(key)
            defer { end() }
            guard let child = get(key) else { return false }
            var failure: Error?
            let left = leave(child, operation, &failure)
            if let failure { throw failure }
            return left
        }
    }

    /// Rule 1: one `open` or `close` at a time, on any thread.
    private func begin(_ key: Key) throws -> KeyedOperation<Key, Child> {
        try membershipGate.withLock {
            guard state.running == nil else { throw KeyedCompositeError.operationInProgress }
            let operation = KeyedOperation(key, previous: state.lastActive)
            state.running = operation
            return operation
        }
    }

    private func end() {
        // A candidate that only the call still holds is released after the lock.
        _ = membershipGate.withLock { () -> KeyedOperation<Key, Child>? in
            defer { state.running = nil }
            return state.running
        }
    }

    /// Makes `child` current and returns the refusal. After Disposed, the
    /// assignment is inert and reports nothing (spec/06 §4.3), so this does.
    private func select(_ child: Child) -> Error? {
        do { try setCurrent(child) } catch { return error }
        guard status == .disposed else { return nil }
        return CompositeMembershipError(
            memberName: child.name, compositeName: name, reason: .disposing)
    }

    /// Removes `child` and ends its life. Returns `false` when this call did
    /// not remove it.
    private func leave(
        _ child: Child, _ operation: KeyedOperation<Key, Child>, _ failure: inout Error?
    ) -> Bool {
        do {
            let left = try changeKeyed(child, operation) { try _removeReporting(child) }
            guard left else { return false }
        } catch {
            failure = failure ?? error
            return false
        }
        retire(child, &failure)
        return true
    }

    // ── Member hooks (under `membershipGate`) ───────────────────────────

    override func _memberAdmittedLocked(_ child: Child) {
        // Only the add of the running `open` gives a key, and only once (rule 7).
        guard let operation = state.running, operation.adding === child,
            operation.thread == ThreadWaitGraph.currentThread
        else { return }
        operation.adding = nil
        operation.admitted = true
        state.childOfKey[operation.key] = child
        state.keyOfChild[ObjectIdentifier(child)] = operation.key
        commitKeysLocked()
    }

    override func _memberLeftLocked(_ child: Child) {
        if let key = state.keyOfChild.removeValue(forKey: ObjectIdentifier(child)) {
            state.childOfKey[key] = nil
            commitKeysLocked()
        }
        if state.lastActive === child { state.lastActive = nil }
    }

    override func _lostKeyLocked(_ child: Child) -> Bool {
        guard let operation = state.running, operation.acting === child,
            operation.thread == ThreadWaitGraph.currentThread
        else { return false }
        operation.acting = nil
        operation.kept = state.keyOfChild[ObjectIdentifier(child)] != nil
        return !operation.kept
    }

    override func _currentCommittedLocked(_ value: Child?) {
        if let value, let operation = state.running, operation.child === value {
            operation.selected = true
        }
        // The clear of a destruct keeps the child, so that the next construct
        // selects it again.
        if value == nil && status == .destructing { return }
        let keyed = value.map { state.keyOfChild[ObjectIdentifier($0)] != nil } ?? false
        state.lastActive = keyed ? value : nil
    }

    /// R15.2: a key can change later than the children, and `get(_:)` reads the
    /// membership node, so that node commits again here.
    private func commitKeysLocked() { _commitNative(["count"]) }
}

/// The keyed children of a `KeyedCompositeVM` and its running call. The
/// construct-time selector reads it without a reference to the composite.
private final class KeyedState<Key: Hashable, Child: ComponentVMBase> {
    /// The membership gate of the composite, which guards every other field. The
    /// initializer of the composite sets it, before anything else can read it.
    var gate = NSRecursiveLock()
    var childOfKey: [Key: Child] = [:]
    var keyOfChild: [ObjectIdentifier: Key] = [:]
    var running: KeyedOperation<Key, Child>?
    /// The keyed child that a reconstruct selects again (rule 8).
    var lastActive: Child?
}

/// A running `open` or `close`, and what the member hooks told it; guarded by
/// the membership gate.
private final class KeyedOperation<Key: Hashable, Child: ComponentVMBase> {
    let key: Key
    /// The child that was active when the call started.
    let previous: Child?
    let thread = ThreadWaitGraph.currentThread
    /// The child that `open` selects.
    var child: Child?
    /// The new child that `open` adds now, until the add admits it.
    var adding: Child?
    /// The child with a key that the call selects or removes now, until the
    /// change commits.
    var acting: Child?
    /// Whether `acting` still had its key where that change commits. Only the
    /// thread of the call uses it.
    var kept = false
    var admitted = false
    var selected = false

    init(_ key: Key, previous: Child?) {
        self.key = key
        self.previous = previous
    }
}
