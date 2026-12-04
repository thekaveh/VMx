//
// VirtualTimeScheduler — deterministic, time-advancing Combine `Scheduler`.
//
// See spec/16-notifications.md §6/§7 and ADR-0031. This is the Swift analogue
// of the TypeScript `FakeScheduler` (tests/unit/notifications/fakeScheduler.ts):
// it tracks a settable virtual `now` and fires scheduled work synchronously
// when `advance(to:)` / `advance(by:)` crosses the work's due time.
//
// Contrast with the `ManualScheduler` from ADR-0061 §2.7: that primitive
// BUFFERS all work and runs it on a flat `flush()` with no notion of time —
// it proves *deferral* for the threading tests. `VirtualTimeScheduler` instead
// models virtual TIME: each scheduled action carries a due virtual instant, and
// `advance(to:)` runs every action whose due time is ≤ the new `now`, in
// due-time order. The notification VMs read `now` to derive opacity decay and
// schedule their lifespan-expiry timer at `start + lifespan`.
//
// Time unit: SECONDS (Swift idiom; `TimeInterval`). The virtual instant and
// the `Stride` are both `Double` seconds, so a lifespan of `10` advanced to
// `5` yields opacity `0.5`. `SchedulerTimeIntervalConvertible.seconds(_:)`
// therefore maps 1:1; `milliseconds`/`microseconds`/`nanoseconds` scale down.
//
import Foundation
import Combine

/// A Combine `Scheduler` with a virtual, advance-only clock. Scheduled work is
/// enqueued keyed by its due virtual instant and run deterministically by
/// `advance(to:)` / `advance(by:)`. Used by `NotificationVM` / `ConfirmationVM`
/// for opacity decay and the lifespan auto-dismiss timer (NOTIF-011..016).
public final class VirtualTimeScheduler: Combine.Scheduler {

    // MARK: - Associated types

    /// Virtual instant, measured in seconds. `Strideable` so it satisfies the
    /// `Scheduler` associated-type requirement; advancing moves `now` forward.
    public struct SchedulerTimeType: Strideable {

        /// Virtual interval between two instants, in seconds. Must conform to
        /// `SignedNumeric` + `Comparable` (Strideable) AND
        /// `SchedulerTimeIntervalConvertible` (Combine `Scheduler`).
        public struct Stride: SchedulerTimeIntervalConvertible,
                              Comparable, SignedNumeric {

            /// The interval in seconds.
            public var value: Double

            public init(_ value: Double) { self.value = value }

            // ── SchedulerTimeIntervalConvertible ─────────────────────────
            // Seconds map 1:1; finer units scale down so a `.milliseconds(500)`
            // delay is 0.5 virtual seconds.
            public static func seconds(_ s: Int) -> Stride { Stride(Double(s)) }
            public static func seconds(_ s: Double) -> Stride { Stride(s) }
            public static func milliseconds(_ ms: Int) -> Stride {
                Stride(Double(ms) / 1_000)
            }
            public static func microseconds(_ us: Int) -> Stride {
                Stride(Double(us) / 1_000_000)
            }
            public static func nanoseconds(_ ns: Int) -> Stride {
                Stride(Double(ns) / 1_000_000_000)
            }

            // ── Comparable ───────────────────────────────────────────────
            public static func < (lhs: Stride, rhs: Stride) -> Bool {
                lhs.value < rhs.value
            }

            // ── AdditiveArithmetic ───────────────────────────────────────
            public static var zero: Stride { Stride(0) }
            public static func + (lhs: Stride, rhs: Stride) -> Stride {
                Stride(lhs.value + rhs.value)
            }
            public static func - (lhs: Stride, rhs: Stride) -> Stride {
                Stride(lhs.value - rhs.value)
            }

            // ── ExpressibleByIntegerLiteral / Numeric ────────────────────
            public init(integerLiteral value: Int) { self.value = Double(value) }
            public init?<T: BinaryInteger>(exactly source: T) {
                guard let v = Double(exactly: source) else { return nil }
                self.value = v
            }
            public typealias Magnitude = Double
            public var magnitude: Double { Swift.abs(value) }
            public static func * (lhs: Stride, rhs: Stride) -> Stride {
                Stride(lhs.value * rhs.value)
            }
            public static func *= (lhs: inout Stride, rhs: Stride) {
                lhs = lhs * rhs
            }
            // `SignedNumeric.negate()` / prefix `-` come from the protocol's
            // default implementations.
        }

        /// The instant, in seconds.
        public var seconds: Double

        public init(_ seconds: Double = 0) { self.seconds = seconds }

        public func distance(to other: SchedulerTimeType) -> Stride {
            Stride(other.seconds - seconds)
        }

        public func advanced(by n: Stride) -> SchedulerTimeType {
            SchedulerTimeType(seconds + n.value)
        }
    }

    public typealias SchedulerOptions = Never

    // MARK: - Queue

    /// One enqueued action. Every state transition occurs under `lock`, so
    /// cancellation either wins before execution is claimed or becomes a
    /// no-op after the action has started.
    private final class ScheduledItem {
        enum State {
            case pending
            case running
            case cancelled
            case completed
        }

        let dueTime: Double
        let seq: Int
        /// The action. Cleared on cancel or when the item starts, so a
        /// finished item keeps no captures in the queue.
        var work: (() -> Void)?
        var state: State = .pending

        init(dueTime: Double, seq: Int, work: @escaping () -> Void) {
            self.dueTime = dueTime
            self.seq = seq
            self.work = work
        }

        /// Marks a pending item cancelled and returns its action, so the caller
        /// releases it after the lock. Call with `lock` held.
        func cancelLocked() -> (() -> Void)? {
            guard state == .pending else { return nil }
            state = .cancelled
            let dropped = work
            work = nil
            return dropped
        }
    }

    private let lock = NSRecursiveLock()
    private var currentSeconds: Double = 0
    private var queue: [ScheduledItem] = []
    private var nextSeq = 0

    public init(now: Double = 0) {
        self.currentSeconds = now
    }

    // MARK: - Scheduler conformance

    public var now: SchedulerTimeType {
        lock.lock()
        defer { lock.unlock() }
        return SchedulerTimeType(currentSeconds)
    }

    public var minimumTolerance: SchedulerTimeType.Stride { SchedulerTimeType.Stride(0) }

    /// Immediate work — enqueued at the current virtual instant (mirrors the TS
    /// `FakeScheduler.schedule(work, 0)`), so it runs on the next `advance`.
    public func schedule(
        options: SchedulerOptions?,
        _ action: @escaping () -> Void
    ) {
        enqueueAtCurrentTime(action)
    }

    /// Delayed work — enqueued at the absolute due instant `date`.
    public func schedule(
        after date: SchedulerTimeType,
        tolerance: SchedulerTimeType.Stride,
        options: SchedulerOptions?,
        _ action: @escaping () -> Void
    ) {
        enqueue(dueTime: date.seconds, action)
    }

    /// Repeating work — the virtual clock never re-fires on its own, so the
    /// repeating schedule degenerates to a single action at `date`. The
    /// returned token cancels that pending action.
    public func schedule(
        after date: SchedulerTimeType,
        interval: SchedulerTimeType.Stride,
        tolerance: SchedulerTimeType.Stride,
        options: SchedulerOptions?,
        _ action: @escaping () -> Void
    ) -> Cancellable {
        cancellationToken(for: enqueue(dueTime: date.seconds, action))
    }

    // MARK: - Cancellable convenience

    /// Schedule `action` at the absolute virtual instant `date`, returning a
    /// cancellation token. Distinct from the protocol `schedule(after:…)`
    /// overloads (which return `Void`) so callers — e.g. the notification VMs'
    /// lifespan-expiry timer — can cancel a pending action. Keep the token:
    /// releasing it cancels the action, so the result is not discardable.
    public func schedule(
        at date: SchedulerTimeType,
        _ action: @escaping () -> Void
    ) -> AnyCancellable {
        cancellationToken(for: enqueue(dueTime: date.seconds, action))
    }

    private func enqueueAtCurrentTime(_ work: @escaping () -> Void) {
        lock.lock()
        _ = enqueueLocked(dueTime: currentSeconds, work)
        lock.unlock()
    }

    @discardableResult
    private func enqueue(
        dueTime: Double,
        _ work: @escaping () -> Void
    ) -> ScheduledItem {
        lock.lock()
        let item = enqueueLocked(dueTime: dueTime, work)
        lock.unlock()
        return item
    }

    private func enqueueLocked(
        dueTime: Double,
        _ work: @escaping () -> Void
    ) -> ScheduledItem {
        let item = ScheduledItem(dueTime: dueTime, seq: nextSeq, work: work)
        nextSeq += 1
        queue.append(item)
        // Stable order: by due time, then insertion sequence for ties.
        queue.sort { ($0.dueTime, $0.seq) < ($1.dueTime, $1.seq) }
        return item
    }

    private func cancellationToken(for item: ScheduledItem) -> AnyCancellable {
        AnyCancellable { [weak self, weak item] in
            guard let self, let item else { return }
            self.lock.lock()
            let dropped = item.cancelLocked()
            self.lock.unlock()
            // Released after the lock, so a capture's deinit never runs under it.
            withExtendedLifetime(dropped) {}
        }
    }

    // MARK: - Time advancement

    /// Advance the virtual clock to `newNow`, running every enqueued action
    /// whose due time is ≤ `newNow.seconds`, in due-time order. An action that
    /// schedules further work is picked up within the same advance if its due
    /// time is also ≤ the target. `now` is set to each fired action's due time
    /// just before it runs, and to `newNow` once the queue is drained — so work
    /// observes the correct virtual instant.
    public func advance(to newNow: SchedulerTimeType) {
        let target = newNow.seconds
        while true {
            lock.lock()
            guard let first = queue.first, first.dueTime <= target else {
                currentSeconds = Swift.max(currentSeconds, target)
                lock.unlock()
                return
            }
            queue.removeFirst()
            guard first.state == .pending else {
                lock.unlock()
                continue
            }
            first.state = .running
            currentSeconds = Swift.max(currentSeconds, first.dueTime)
            let work = first.work
            first.work = nil
            lock.unlock()
            work?()  // may enqueue more (re-locks via enqueue)
            lock.lock()
            first.state = .completed
            lock.unlock()
        }
    }

    /// Advance the virtual clock by `interval`, firing all newly-due work.
    public func advance(by interval: SchedulerTimeType.Stride) {
        let target: Double
        lock.lock()
        target = currentSeconds + interval.value
        lock.unlock()
        advance(to: SchedulerTimeType(target))
    }

    /// Ergonomic seconds-based variant of `advance(to:)`.
    public func advance(toSeconds seconds: Double) {
        advance(to: SchedulerTimeType(seconds))
    }
}
