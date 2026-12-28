//
// DiscriminatorVM — owns one active key with modal precedence helpers.
//
// Registered reactive state (phase 3b, behind the internal switch):
// `activeKey` and `modalDepth` are native nodes (R15.1). Each change is one
// library mutation that commits them before `activeChanged` delivers (R15.2):
// `modalDepth` commits at each change of the modal stack, also when the
// active key stays (`setActiveKey(_:)`, `modalOpen(_:)` and `clearModals()`
// can change it without `activeChanged`). Inside an evaluation frame each
// mutation traps (R5.7).
//
import Combine
import Foundation

public final class DiscriminatorVM<Key: Equatable> {
    private var activeChangedSubject = PassthroughSubject<Key, Never>()
    /// Guards the two fields below. It is never held while a key is delivered.
    private let lock = NSLock()
    /// The key changes that wait for delivery, in order (ADR-0474, spec/22).
    private var pendingKeys: [Key] = []
    private var delivering = false
    private var modalStack: [Key] = []
    private var disposed = false
    private var currentKey: Key
    /// The native nodes (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    /// A native node: a read inside a frame is tracked (R15.1).
    public var activeKey: Key { _tracked("activeKey", currentKey) }

    public init(initial: Key) {
        self.currentKey = initial
    }

    public var activeChanged: AnyPublisher<Key, Never> {
        activeChangedSubject.eraseToAnyPublisher()
    }

    /// A native node: a read inside a frame is tracked (R15.1).
    public var modalDepth: Int {
        _tracked("modalDepth", modalStack.count)
    }

    public func isActive(_ key: Key) -> Bool {
        activeKey == key
    }

    public func setActiveKey(_ key: Key) {
        ReactiveLibrary.trapping("setActiveKey(_:)", .publication) {
            guard !disposed else { return }
            clearModalStack()
            setActiveKeyPreservingModals(key)
        }
    }

    private func setActiveKeyPreservingModals(_ key: Key) {
        guard key != currentKey else { return }
        currentKey = key
        _commitNative(["activeKey"])
        emitKey(key)
    }

    /// Delivers a key change in order: one that a subscriber makes while a key is
    /// delivered waits until that key has reached every subscriber.
    private func emitKey(_ key: Key) {
        lock.withLock { pendingKeys.append(key) }
        while let next = takePendingKey() {
            activeChangedSubject.send(next)
            lock.withLock { delivering = false }
        }
    }

    private func takePendingKey() -> Key? {
        lock.withLock {
            guard !delivering, !pendingKeys.isEmpty else { return nil }
            delivering = true
            return pendingKeys.removeFirst()
        }
    }

    public func modalOpen(_ modalKey: Key) {
        ReactiveLibrary.trapping("modalOpen(_:)", .publication) {
            guard !disposed else { return }
            modalStack.append(currentKey)
            _commitNative(["modalDepth"])
            setActiveKeyPreservingModals(modalKey)
        }
    }

    public func modalClose() {
        ReactiveLibrary.trapping("modalClose()", .publication) {
            guard !disposed, let previous = modalStack.popLast() else { return }
            _commitNative(["modalDepth"])
            setActiveKeyPreservingModals(previous)
        }
    }

    public func clearModals() {
        ReactiveLibrary.trapping("clearModals()", .mutation) {
            guard !disposed else { return }
            clearModalStack()
        }
    }

    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .mutation) {
            guard !disposed else { return }
            disposed = true
            // The key changes that wait are dropped (ADR-0474 §2).
            lock.withLock { pendingKeys.removeAll() }
            clearModalStack()
            activeChangedSubject.send(completion: .finished)
            _releaseNativeNodes()
        }
    }

    /// Empties the modal stack, committing `modalDepth` when it changes.
    private func clearModalStack() {
        guard !modalStack.isEmpty else { return }
        modalStack.removeAll()
        _commitNative(["modalDepth"])
    }
}

extension DiscriminatorVM: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.discriminator }
}
