//
// ReactiveError — the errors of the registered reactive state layer (R16,
// proposal §4.5). Internal until the integration tickets make the surface
// public (proposal §7.1).
//
import Foundation

/// An error of the reactive layer, thrown by the calls that can throw (§4.5).
/// A call that cannot throw traps instead (R16.7, R16.8).
///
/// Two errors are equal when they are the same case with the same text: the
/// Swift reading of R16.2 (the same type and the same `String(describing:)`).
enum ReactiveError: Error, Equatable, CustomStringConvertible {
    /// A misuse that no other case names.
    case usage(String)
    /// A write, `change` or an invalidation inside an evaluation frame (R6.2,
    /// R7.4, R16.7).
    case write(String)
    /// A node read during its own evaluation (R16.8).
    case cycle(String)
    /// The development drain bound was exceeded (R9.6). Swift reports it and
    /// never throws it (§4.5).
    case overflow(String)

    /// The text of the error. For `.overflow` it is the R9.6 message.
    var description: String {
        switch self {
        case .usage(let text), .write(let text), .cycle(let text), .overflow(let text):
            return text
        }
    }

    /// The `.overflow` error of a drain's overflow report (R9.6, §4.5):
    /// `Reactive drain processed one entry more than 10000 times; cycle
    /// involving: <entry> x<count>, …`.
    init(overflow report: MessageHubOverflowError) {
        self = .overflow(
            "Reactive drain processed one entry more than \(report.limit) times; cycle involving: "
                + report.messageTypes.joined(separator: ", "))
    }
}
