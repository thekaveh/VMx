//
// ScheduleOnce — a cancellable one-shot action on any Combine `Scheduler`.
//
// See spec/11-threading.md §6.1 and ADR-0219. The Combine one-shot
// `schedule(after:)` returns no token, so this helper adds one. The
// notification clock and `DelayedTask` both use it.
//
import Foundation
import Combine

/// Runs `action` once on `scheduler` after `delay` seconds, unless the
/// returned token is cancelled first. A negative delay counts as zero.
/// Releasing the token also cancels the action.
func scheduleOnce<S: Scheduler>(
    on scheduler: S,
    after delay: TimeInterval,
    _ action: @escaping () -> Void
) -> AnyCancellable {
    let delay = Swift.max(0, delay)
    if let virtual = scheduler as? VirtualTimeScheduler {
        // The virtual queue keeps a cancelled item until its due time, but
        // cancelling drops the action, so its captures are released at once.
        return virtual.schedule(at: virtual.now.advanced(by: .seconds(delay)), action)
    }
    let token = OneShotToken(action)
    scheduler.schedule(after: scheduler.now.advanced(by: .seconds(delay))) {
        token.run()
    }
    return AnyCancellable { token.cancel() }
}

/// Holds the action of one scheduled call until it runs or is cancelled. The
/// scheduler can run the action on another thread, so the action is read and
/// cleared under a lock. Cancelling clears it at once, so the scheduler's
/// closure does not keep the action's captures alive until the due time.
private final class OneShotToken {
    private let lock = NSLock()
    private var action: (() -> Void)?

    init(_ action: @escaping () -> Void) {
        self.action = action
    }

    func cancel() {
        lock.lock()
        let dropped = action
        action = nil
        lock.unlock()
        // Released after the lock, so a capture's deinit never runs under it.
        withExtendedLifetime(dropped) {}
    }

    func run() {
        lock.lock()
        let pending = action
        action = nil
        lock.unlock()
        pending?()
    }
}
