import Combine
//
// ModeledCrudCommands — Create / UpdateCurrent / DeleteCurrent helper.
//
// See spec/06-composite-vm.md §7 and ADR-0016.
//
// Note: Swift drops the phantom `M` type parameter present in C# / Python / TS
// (see ADR-0006 §3.2 — phantom types are not idiomatic in Swift). The helper
// is parameterised only on VM (the view-model type).
//
import Foundation

/// Packages the three canonical CRUD commands — `createNewCommand`,
/// `updateCurrentCommand`, `deleteCurrentCommand` — over a "currently
/// selected" view-model of type `VM`.
///
/// - `createNewCommand`: always executable; runs `createNew`.
/// - `updateCurrentCommand`: enabled only when `current()` returns non-nil;
///   runs `updateCurrent(vm)`. Optionally gated by a `confirmUpdate` delegate.
/// - `deleteCurrentCommand`: enabled only when `current()` returns non-nil;
///   runs `deleteCurrent(vm)`. Optionally gated by a `confirmDelete` delegate.
///
/// Pass `currentChanged` to wire a trigger so `canExecuteChanged` fires
/// whenever the selection changes and consumers can refresh button state.
public final class ModeledCrudCommands<VM: AnyObject> {
    public let createNewCommand: Command
    public let updateCurrentCommand: Command
    public let deleteCurrentCommand: Command

    // Inner RelayCommands hold trigger subscriptions; tracked so dispose() can
    // tear them down (parity with C# ModeledCrudCommands.Dispose).
    private let innerRelays: [RelayCommand]
    private let disposal = DisposalFlag()

    public init(
        current: @escaping () -> VM?,
        createNew: @escaping () -> Void,
        updateCurrent: @escaping (VM) -> Void,
        deleteCurrent: @escaping (VM) -> Void,
        confirmUpdate: (() async throws -> Bool)? = nil,
        confirmDelete: (() async throws -> Bool)? = nil,
        currentChanged: AnyPublisher<Void, Never>? = nil
    ) {
        // create: no predicate — always executable. The three commands are library
        // commands: their predicates run untracked (R10.10).
        let create = RelayCommand.builder()
            .task(createNew)
            .untrackedPredicate()
            .build()

        // update: gated on current() != nil; optional currentChanged trigger.
        var updateBuilder = RelayCommand.builder()
            .task({ if let c = current() { updateCurrent(c) } })
            .predicate({ current() != nil })
            .untrackedPredicate()
        if let changed = currentChanged {
            updateBuilder = updateBuilder.triggers(changed)
        }
        let update = updateBuilder.build()

        // delete: gated on current() != nil; optional currentChanged trigger.
        var deleteBuilder = RelayCommand.builder()
            .task({ if let c = current() { deleteCurrent(c) } })
            .predicate({ current() != nil })
            .untrackedPredicate()
        if let changed = currentChanged {
            deleteBuilder = deleteBuilder.triggers(changed)
        }
        let remove = deleteBuilder.build()

        innerRelays = [create, update, remove]

        // The prompt names the item current when it opens; a later selection change skips the action (spec/06 §7, ADR-0283).
        func bind(_ confirm: @escaping () async throws -> Bool) -> () async throws -> Bool {
            return {
                let target = current()
                let approved = try await confirm()
                guard approved, let target else { return false }
                return current() === target
            }
        }

        createNewCommand = create
        updateCurrentCommand =
            confirmUpdate.map { gate in
                ConfirmationDecoratorCommand(update, confirm: bind(gate))
            } ?? update
        deleteCurrentCommand =
            confirmDelete.map { gate in
                ConfirmationDecoratorCommand(remove, confirm: bind(gate))
            } ?? remove
    }

    /// Dispose the inner RelayCommands and any confirmation wrappers. Idempotent.
    ///
    /// The public update/delete commands may be `ConfirmationDecoratorCommand`
    /// wrappers (when confirm delegates are supplied). Each wrapper owns an
    /// `errors` subject whose contract is to complete on dispose, so the wrappers
    /// are disposed here alongside the inner relays (parity with C#/Python/TS).
    /// When no confirm hook is supplied the public command is the inner relay
    /// itself, already disposed.
    public func dispose() {
        guard disposal.markDisposed() else { return }
        for cmd in innerRelays { cmd.dispose() }
        for cmd in [updateCurrentCommand, deleteCurrentCommand] {
            (cmd as? ConfirmationDecoratorCommand)?.dispose()
        }
    }
}
