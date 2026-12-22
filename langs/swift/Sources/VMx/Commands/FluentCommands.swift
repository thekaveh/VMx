//
// FluentCommands — free-function composition helpers for Command.
//
// See spec/04-commands.md §9, §9.5 and ADR-0027, ADR-0329.
//
// These functions are thin aliases over the explicit decorator, composite and
// relay constructors and add no new behaviour (CMD-008..CMD-011, CMD-026).
//
import Foundation

// MARK: - CMD-008

/// Returns a `ConfirmationDecoratorCommand` that gates execution of `command`
/// on the supplied async `confirmDelegate`.
///
/// Equivalent to `ConfirmationDecoratorCommand(command, confirm: confirmDelegate)`.
///
/// CMD-008 — `confirm(_:_:)` is equivalent to explicit `ConfirmationDecoratorCommand`
public func confirm(
    _ command: Command,
    _ confirmDelegate: @escaping () async throws -> Bool
) -> ConfirmationDecoratorCommand {
    return ConfirmationDecoratorCommand(command, confirm: confirmDelegate)
}

// MARK: - CMD-009

/// Returns a `CompositeCommand` where `other` executes *before* `command`.
///
/// Equivalent to `CompositeCommand(other, command)`.
///
/// CMD-009 — `precedeWith(_:_:)` is equivalent to `CompositeCommand(other, command)`
public func precedeWith(_ command: Command, _ other: Command) -> CompositeCommand {
    return CompositeCommand(other, command)
}

// MARK: - CMD-010

/// Returns a `CompositeCommand` where `other` executes *after* `command`.
///
/// Equivalent to `CompositeCommand(command, other)`.
///
/// CMD-010 — `succeedWith(_:_:)` is equivalent to `CompositeCommand(command, other)`
public func succeedWith(_ command: Command, _ other: Command) -> CompositeCommand {
    return CompositeCommand(command, other)
}

// MARK: - DIA-008 (confirmWithDialogService)

/// Returns a `ConfirmationDecoratorCommand` that gates execution of `command`
/// on a confirmation dialog presented by `dialog` with the given `prompt`.
///
/// Equivalent to `ConfirmationDecoratorCommand(command, confirm: { await dialog.confirm(prompt, title: nil) })`.
///
/// DIA-008 — `confirmWithDialogService(_:_:_:)` is equivalent to wiring `dialog.confirm` directly.
public func confirmWithDialogService(
    _ command: Command,
    _ dialog: any DialogService,
    _ prompt: String
) -> Command {
    return ConfirmationDecoratorCommand(
        command, confirm: { await dialog.confirm(prompt, title: nil) })
}

// MARK: - CMD-011

/// Returns a `DecoratorCommand` wrapping `command` with optional extra
/// `predicate`, `pre`, and `post` hooks.
///
/// Equivalent to `DecoratorCommand(command, preExecute: pre, postExecute: post, extraPredicate: predicate)`.
///
/// Passing all `nil` / omitting all arguments yields a semantically transparent decorator.
///
/// CMD-011 — `wrapWith(_:predicate:pre:post:)` is equivalent to explicit `DecoratorCommand`
public func wrapWith(
    _ command: Command,
    predicate: (() -> Bool)? = nil,
    pre: (() -> Void)? = nil,
    post: (() -> Void)? = nil
) -> DecoratorCommand {
    return DecoratorCommand(
        command,
        preExecute: pre,
        postExecute: post,
        extraPredicate: predicate
    )
}

// MARK: - CMD-026

/// Returns a `RelayCommand` that runs `command` with the value `parameter`
/// returns at call time.
///
/// The result's predicate is `command.canExecute(parameter())`, its task is
/// `command.execute(parameter())`, and `command.canExecuteChanged` triggers its
/// re-evaluation. The source is read on each `canExecute()` and `execute()`; a
/// change of its value is not observed, so raise on `command` instead. Disposing
/// the result does not dispose `command` (spec/04 §9.5, ADR-0329). With tracked
/// predicates on, the result's predicate runs untracked, as a library command's
/// does (R10.10): a tracked one would raise it when the parameter's source changes.
///
/// CMD-026 — `withParameter(_:_:)` composes a parameterized command with the wrappers
public func withParameter<T>(
    _ command: RelayCommandOf<T>,
    _ parameter: @escaping () -> T
) -> RelayCommand {
    RelayCommand(
        task: { command.execute(parameter()) },
        predicate: { command.canExecute(parameter()) },
        triggers: [command.canExecuteChanged],
        concurrentDelivery: false,
        untrackedPredicate: true
    )
}
