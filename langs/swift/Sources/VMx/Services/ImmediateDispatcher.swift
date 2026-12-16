//
// ImmediateDispatcher — test-friendly dispatcher that runs every
// scheduled closure synchronously on the calling thread.
//
// Equivalent to `RxDispatcher.immediate()` in TS / Python and
// `RxDispatcher.Immediate()` in C#.
//
import Foundation

public final class ImmediateDispatcher: Dispatcher, Sendable {
    /// The shared instance (ADR-0348). The dispatcher holds no state.
    public static let shared = ImmediateDispatcher()
    @available(*, deprecated, renamed: "shared")
    public static let INSTANCE = shared

    // Private init — construct only through `shared` (singleton parity with NullDispatcher).
    private init() {}

    public func scheduleForeground(_ work: @escaping () -> Void) {
        work()
    }

    public func scheduleBackground(_ work: @escaping () -> Void) {
        work()
    }
}
