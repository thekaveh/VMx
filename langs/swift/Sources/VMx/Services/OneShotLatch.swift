import Foundation

/// Resolves once. Waiters resume after the lock is released; a waiter that
/// arrives after resolution resumes at once.
final class OneShotLatch<Value: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value?
    private var waiters: [CheckedContinuation<Value, Never>] = []

    /// The resolved value, or nil while pending.
    var resolvedValue: Value? { lock.withLock { value } }

    /// Runs `body` under the lock and returns true while pending;
    /// returns false, without running `body`, once resolved.
    func whilePending(_ body: () -> Void) -> Bool {
        lock.withLock {
            guard value == nil else { return false }
            body()
            return true
        }
    }

    /// Resolves once: runs `body` under the lock, releases it, runs
    /// `beforeResume`, then resumes the waiters. Returns false, and runs
    /// nothing, when already resolved.
    @discardableResult
    func resolve(
        _ resolved: Value,
        _ body: () -> Void = {},
        beforeResume: () -> Void = {}
    ) -> Bool {
        let taken: [CheckedContinuation<Value, Never>]? = lock.withLock {
            guard value == nil else { return nil }
            value = resolved
            body()
            let taken = waiters
            waiters.removeAll()
            return taken
        }
        guard let taken else { return false }
        beforeResume()
        taken.forEach { $0.resume(returning: resolved) }
        return true
    }

    func wait() async -> Value {
        await withCheckedContinuation { continuation in
            let ready: Value? = lock.withLock {
                if let value { return value }
                waiters.append(continuation)
                return nil
            }
            if let ready { continuation.resume(returning: ready) }
        }
    }
}
