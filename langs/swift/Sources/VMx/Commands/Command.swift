//
// Command — protocol for the VMx command contract.
//
// See spec/04-commands.md.
//
import Foundation
import Combine

/// Non-parameterized command. Mirrors `ICommand` in the C# / Python / TS
/// flavors.
public protocol Command: AnyObject {
    /// Whether `execute()` is currently allowed.
    func canExecute() -> Bool
    /// Run the command body. No-op when `canExecute()` is false.
    func execute()
    /// Publisher that fires (a `Void` value) whenever `canExecute()`
    /// *may* have changed.
    var canExecuteChanged: AnyPublisher<Void, Never> { get }
}

/// A command that can say why it is blocked (spec/04-commands.md §5.1, ADR-0330, #616).
///
/// A capability beside `Command`, so existing conformers keep compiling. While the
/// application's reason function returns text, `canExecute()` is false and `blockedReason()`
/// returns that text. `blockedReason()` is nil while the command is disposed or in flight.
/// Consumers re-read it on `canExecuteChanged`, which the application raises when the
/// reason inputs change.
public protocol ReasonedCommand: Command {
    /// Application text (or a key) that explains why `canExecute()` is false, or nil.
    func blockedReason() -> String?
}
