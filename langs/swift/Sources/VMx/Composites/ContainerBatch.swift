//
// ContainerBatch — the ref-counted collection-change batch shared by
// `CompositeVM` and `GroupVM` (spec/06-composite-vm.md §4.1, spec/07-group-vm.md §5;
// COMP-013, GRP-006). It owns the
// batch level and the dirty flag; each container member only forwards here.
//
import Foundation

/// A change inside an open batch only marks the batch dirty; the outermost
/// close delivers one `.reset` if any change occurred. Each call takes the
/// container's own delivery, so the batch holds no reference to it.
///
/// The level and the dirty flag share one lock, so a change that races the
/// outermost close is either seen by that close or delivered on its own.
/// Delivery runs with the lock released (#2289).
final class ContainerBatch {
    private let lock = NSLock()
    private var level = 0
    private var dirty = false

    /// True while a batch is open. A membership mutation then commits its
    /// native nodes without a settle of its own, and the outermost close
    /// settles them once, after its `.reset` (R15.2).
    var isOpen: Bool { lock.withLock { level > 0 } }

    /// Opens one batch level.
    func enter() {
        lock.withLock { level += 1 }
    }

    /// Closes one batch level. A close at level 0 is ignored. The outermost
    /// close delivers the pending `.reset`.
    func exit(deliver: (CollectionChangedEvent) -> Void) {
        let shouldReset = lock.withLock { () -> Bool in
            guard level > 0 else { return false }
            level -= 1
            guard level == 0 && dirty else { return false }
            dirty = false
            return true
        }
        if shouldReset {
            deliver(.reset())
        }
    }

    /// Delivers `event` now, or marks an open batch dirty.
    func emit(_ event: CollectionChangedEvent, deliver: (CollectionChangedEvent) -> Void) {
        let deliverNow = lock.withLock { () -> Bool in
            if level > 0 {
                dirty = true
                return false
            }
            return true
        }
        if deliverNow {
            deliver(event)
        }
    }
}
