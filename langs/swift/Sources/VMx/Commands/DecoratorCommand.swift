//
// DecoratorCommand — wraps a single inner command with pre/post + extra-predicate.
//
// See spec/04-commands.md §8.2 and ADR-0012.
//
// Behaviour:
// - canExecute() = inner.canExecute() && (extraPredicate?() ?? true)
// - execute() when canExecute() is true: runs preExecute → inner.execute()
//   → postExecute. postExecute runs in a `defer`, so the pre/post pair stays
//   balanced when preExecute disposes the decorator (spec/04-commands.md §8.4).
// - execute() is a complete no-op (pre/inner/post all skipped) when
//   canExecute() is false.
// - blockedReason() is the inner command's blockedReason() (ReasonedCommand,
//   ADR-0331, CMDD-021); nil once disposed.
// - canExecuteChanged forwards the inner command's emissions through the
//   decorator's own stream.
// - dispose() makes the decorator inert and is idempotent (spec §8.4,
//   ADR-0134): it releases the inner subscription, notifies once, and
//   completes canExecuteChanged. The inner command stays owned by its creator.
//
import Foundation
import Combine

public final class DecoratorCommand: Command, ReasonedCommand {
    private let inner: Command
    private let preExecute: (() -> Void)?
    private let postExecute: (() -> Void)?
    private let extraPredicate: (() -> Bool)?
    private let disposal = DisposalFlag()
    private let changes: WrapperChangeStream

    public init(
        _ inner: Command,
        preExecute: (() -> Void)? = nil,
        postExecute: (() -> Void)? = nil,
        extraPredicate: (() -> Bool)? = nil
    ) {
        self.inner = inner
        self.changes = WrapperChangeStream(forwarding: [inner.canExecuteChanged])
        self.preExecute = preExecute
        self.postExecute = postExecute
        self.extraPredicate = extraPredicate
    }

    // The disposal re-reads below follow a call-out that may dispose this wrapper.
    public func canExecute() -> Bool {
        guard !disposal.isDisposed, inner.canExecute() else { return false }
        // The extra predicate may dispose the decorator.
        let allowed = extraPredicate?() ?? true
        return allowed && !disposal.isDisposed
    }

    public func execute() {
        guard canExecute() else { return }
        preExecute?()
        defer { postExecute?() }
        // The pre-action may dispose the decorator: skip the inner command but
        // keep the admitted pre/post pair balanced (spec §8.4, ADR-0134).
        guard !disposal.isDisposed else { return }
        inner.execute()
    }

    /// The inner command's blocked reason (spec §8.2, ADR-0331, CMDD-021): a decorator is blocked
    /// whenever its inner command is. Nil once disposed, before the inner command is read.
    public func blockedReason() -> String? {
        guard !disposal.isDisposed else { return nil }
        let reason = (inner as? ReasonedCommand)?.blockedReason()
        // The inner reason function may dispose the decorator, which then reports nothing.
        return disposal.isDisposed ? nil : reason
    }

    /// Forwards the inner command's emissions until disposal, which notifies
    /// once and completes this stream (spec §8.4). The inner stream stays open.
    public var canExecuteChanged: AnyPublisher<Void, Never> {
        changes.publisher
    }

    /// Makes the decorator inert (spec §8.4, ADR-0134). Idempotent. Releases
    /// the inner subscription, notifies once, and completes
    /// `canExecuteChanged`; the inner command stays owned by its creator.
    public func dispose() {
        _ = disposal.markDisposed()
        changes.close()
    }
}
