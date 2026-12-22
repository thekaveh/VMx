//
// ReactionHandle — the handle that a reaction's registration returns
// (R12.10, §4.5), and the one frame check of registrations and handle calls
// (R16.7).
//
import Combine

/// Removes the reaction that its registration installed (R12.10, §4.5). The
/// reaction stops, so its cleanup or teardown runs once, and it releases its
/// edges and leaves its view-model. Removing is idempotent. The handle holds
/// the reaction weakly: releasing the handle keeps the reaction for its
/// registration scope. The handle of an ignored registration does nothing.
final class ReactionHandle: Cancellable {
    private weak var reaction: ReactiveReaction?
    /// True for the handle of an ignored registration (R12.2, R12.10).
    private let isInert: Bool

    /// The handle of `reaction`, or the inert handle of an ignored
    /// registration.
    init(_ reaction: ReactiveReaction?) {
        self.reaction = reaction
        self.isInert = reaction == nil
    }

    /// Removes the reaction. Inside an evaluation frame it traps (R16.7,
    /// §4.5); `removeChecked()` is the throwing form.
    func remove() {
        do {
            try removeChecked()
        } catch {
            preconditionFailure(String(describing: error))
        }
    }

    /// Removes the reaction, or throws `ReactiveError.write` inside an
    /// evaluation frame and removes nothing (R12.10, R16.7). The removal runs
    /// untracked.
    func removeChecked() throws {
        guard !isInert else { return }
        try ReactiveReactions.refuseInEvaluation("A reaction handle")
        guard let reaction else { return }
        ReactiveTracking.untracked { reaction.remove() }
    }

    /// `remove()`.
    func cancel() {
        remove()
    }
}

enum ReactiveReactions {
    /// The frame check of a reaction's registration and of a handle call
    /// (R12.10, R16.7): inside an evaluation frame it throws
    /// `ReactiveError.write` and fails that frame, so a computed ends in
    /// error state. Outside every evaluation frame it does nothing.
    static func refuseInEvaluation(_ what: String) throws {
        try ReactiveTracking.assertWritable(what)
    }

    /// The check of a call that cannot throw: it traps inside an evaluation
    /// frame (§4.5).
    static func trapInEvaluation(_ what: String) {
        do {
            try refuseInEvaluation(what)
        } catch {
            preconditionFailure(String(describing: error))
        }
    }
}
