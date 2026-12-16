//
// DisposalFlag — the disposal state of a command wrapper (ADR-0068, ADR-0134).
//
// Every command that can be disposed sets and reads its flag through this type.
// The flag is set once; a later `markDisposed()` reports that it was already set.
//
import Foundation

final class DisposalFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var disposed = false

    /// Re-reads disposal under the lock, so a `dispose()` on another thread is seen.
    var isDisposed: Bool {
        lock.withLock { disposed }
    }

    /// Sets the flag. Returns `true` only for the call that set it.
    func markDisposed() -> Bool {
        lock.withLock {
            let first = !disposed
            disposed = true
            return first
        }
    }
}
