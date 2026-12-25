//
// ModalVM — VM-backed modal result primitive.
//

import Combine
import Foundation

/// Result-bearing VM-backed modal contract.
public protocol ModalVM: AnyObject {
    associatedtype Result: Sendable

    /// Result used when the modal is cancelled or disposed.
    var cancellationResult: Result { get }

    /// Dismissal result, or `nil` before dismissal.
    var result: Result? { get }

    /// `true` after dismissal or disposal.
    var isDismissed: Bool { get }

    /// Complete the modal with `result`. Idempotent.
    func dismiss(_ result: Result)

    /// Cancel the modal with `cancellationResult`. Idempotent.
    func dispose()

    /// Wait for dismissal and return the resolved result.
    func waitResult() async -> Result
}

/// A `ModalVM` that also emits its dismissal to subscribers (ADR-0319).
///
/// Existing `ModalVM` implementers need no change: the signal is a refining
/// protocol, not a requirement of `ModalVM`.
public protocol DismissalNotifyingModalVM: ModalVM {
    /// Emits the accepted result once, then completes. It emits inside
    /// `dismiss(_:)` or `dispose()`, on the calling thread, after `result` and
    /// `isDismissed` are set and before the call returns. A subscriber that joins
    /// after the dismissal receives the stored result at once, then completion.
    var dismissed: AnyPublisher<Result, Never> { get }
}

/// Small base implementation for result-bearing VM-backed modals.
public final class BasicModalVM<Result: Sendable>: ModalVM, DismissalNotifyingModalVM {
    public let cancellationResult: Result
    private let latch = OneShotLatch<Result>()
    // Replays the stored result to late subscribers. Never completed: the
    // per-subscriber `prefix(1)` completes each subscription instead.
    private let dismissedSubject = CurrentValueSubject<Result?, Never>(nil)
    /// The native node of `isDismissed`, which `result` reads too, because
    /// both change in the one dismissal (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    public var dismissed: AnyPublisher<Result, Never> {
        dismissedSubject.compactMap { $0 }.prefix(1).eraseToAnyPublisher()
    }

    /// Reads the native node of `isDismissed` (R15.1).
    public var result: Result? { _tracked("isDismissed", latch.resolvedValue) }

    /// A native node: a read inside a frame is tracked (R15.1).
    public var isDismissed: Bool { _tracked("isDismissed", latch.resolvedValue != nil) }

    public init(cancellationResult: Result) {
        self.cancellationResult = cancellationResult
    }

    public func dismiss(_ result: Result) {
        ReactiveLibrary.trapping("dismiss(_:)", .publication) {
            // The signal fires after the state is set and before the waiters
            // resume. The node is committed before it (R15.2) and then
            // dropped, because nothing changes after the dismissal.
            _ = latch.resolve(
                result,
                beforeResume: {
                    _commitNative(["isDismissed"])
                    _releaseNativeNodes()
                    dismissedSubject.send(result)
                })
        }
    }

    public func dispose() {
        dismiss(cancellationResult)
    }

    public func waitResult() async -> Result {
        await latch.wait()
    }
}

extension BasicModalVM: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.modal }
}
