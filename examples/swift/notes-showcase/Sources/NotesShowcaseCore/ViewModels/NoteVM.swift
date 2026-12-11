//
// NoteVM — leaf view-model for a single note.
//
// Capabilities (scenario §6.2):
//   `Selectable`, `Deselectable`, `Closable`, `Deletable`, `Savable`,
//   `Reconstructable`.
//
// `closeCommand` invokes a host-supplied close callback. This avoids
// back-references from the leaf to its container.
//
// Cross-module subclassing enabled by ADR-0066: `hub`, `dispatcher`, and
// `_notifyPropertyChanged` are `public` on the base class.
//
import Foundation
import Combine
import VMx

/// Leaf view-model for a single note.
///
/// Mirrors the C# Avalonia `NoteVM`. Holds a `NoteModel` (equality-guarded
/// setter), proxies `noteId/title/body/starred/tags`, and exposes three
/// commands: `closeCommand`, `saveCommand`, `deleteCommand`. When a
/// `confirmDelete` delegate is wired, `deleteCommand` is wrapped in a
/// `ConfirmationDecoratorCommand`.
public final class NoteVM: ComponentVMBase,
                            Selectable, Deselectable,
                            Closable, Deletable, Savable {
    // `Deletable` and `Savable` have `associatedtype Item`; Swift resolves
    // `Item = NoteVM` from the method signatures below.
    //
    // `Reconstructable` is satisfied automatically via
    // `extension ComponentVMBase: Constructable, Destructable, Reconstructable {}`.

    // ── Private state ──────────────────────────────────────────────────────

    private var _model: NoteModel
    private let _onClose: (() -> Void)?
    private let _onDelete: ((NoteVM) async throws -> Void)?
    private let _onSave: ((NoteVM) async throws -> Void)?
    private let _confirmDelete: (() async throws -> Bool)?
    private let _notificationHub: NotificationHubProtocol?

    // ── Commands (initialization placeholders, rewired after super.init) ──

    /// Inner delete relay — always an `AsyncRelayCommand`, gated on
    /// `canDelete(self)`. Wrapped by `deleteCommand` when a confirm delegate
    /// is wired.
    private var _innerDeleteCommand: AsyncRelayCommand

    /// Convenience command wrapper for `close()`.
    public private(set) var closeCommand: RelayCommand

    /// Convenience command wrapper for `save(self)`.
    public private(set) var saveCommand: AsyncRelayCommand

    /// Convenience command wrapper for `delete(self)`.
    /// Type is `any Command` because it is a plain `RelayCommand` when no
    /// confirm delegate is wired, or a `ConfirmationDecoratorCommand` when one is.
    public private(set) var deleteCommand: any Command

    // ── Public properties ──────────────────────────────────────────────────

    /// Current note model. Equality-guarded; emits `PropertyChangedMessage`s
    /// for changed derived properties (`"title"`, `"starred"`) alongside `"model"`.
    public var model: NoteModel {
        get { _model }
        set {
            guard _model != newValue else { return }
            let oldTitle = _model.title
            let oldStarred = _model.starred
            _model = newValue
            _notifyPropertyChanged("model")
            if oldTitle != newValue.title {
                _notifyPropertyChanged("title")
            }
            if oldStarred != newValue.starred {
                _notifyPropertyChanged("starred")
            }
        }
    }

    /// Note identifier (proxy on `model`).
    public var noteId: String { _model.id }
    /// Note title (proxy on `model`).
    public var title: String { _model.title }
    /// Note body (proxy on `model`).
    public var body: String { _model.body }
    /// Whether the note is starred (proxy on `model`).
    public var starred: Bool { _model.starred }
    /// Tag list (proxy on `model`).
    public var tags: [String] { _model.tags }

    // ── Selectable / Deselectable (delegated to ComponentVMBase) ──────────
    // ComponentVMBase already provides canSelect/select/canDeselect/deselect;
    // the protocol conformance declarations above satisfy the contracts.

    // ── Closable ───────────────────────────────────────────────────────────

    public func canClose() -> Bool { isConstructed }

    public func close() {
        _onClose?()
    }

    // ── Deletable (Item = NoteVM) ──────────────────────────────────────────

    public func canDelete(_ item: NoteVM) -> Bool {
        item === self && isConstructed
    }

    public func delete(_ item: NoteVM) {
        guard canDelete(item) else { return }
        _innerDeleteCommand.execute()
    }

    // ── Savable (Item = NoteVM) ────────────────────────────────────────────

    public func canSave(_ item: NoteVM) -> Bool {
        item === self && isConstructed
    }

    public func save(_ item: NoteVM) {
        guard canSave(item) else { return }
        saveCommand.execute()
    }

    // ── Internal delete implementation ─────────────────────────────────────

    private func _performDelete(_ item: NoteVM) async throws {
        // Defensive re-guard (mirrors the C# reference) so this stays correct if
        // ever invoked from a new call site beyond the already-gated commands.
        let deletedTitle = await runOnForeground { [weak self, weak item] () -> String? in
            guard let self, let item, self.canDelete(item) else { return nil }
            return item.title
        }
        guard let deletedTitle else { return }
        try await _onDelete?(item)
        if let notificationHub = _notificationHub {
            notificationHub.postWithoutWaiting(VMx.Notification(
                type: .notification,
                message: "Note deleted: \u{201C}\(deletedTitle)\u{201D}"
            ))
        }
    }

    private func _performSave(_ item: NoteVM) async throws {
        let admitted = await runOnForeground { [weak self, weak item] in
            guard let self, let item else { return false }
            return self.canSave(item)
        }
        guard admitted else { return }
        try await _onSave?(item)
    }

    // ── Init ───────────────────────────────────────────────────────────────

    /// Creates a note view-model. `name`, `model`, `hub` and `dispatcher` are
    /// required (ADR-0326).
    public init(
        name: String,
        hint: String = "",
        model: NoteModel,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        onClose: (() -> Void)? = nil,
        onDelete: ((NoteVM) async throws -> Void)? = nil,
        onSave: ((NoteVM) async throws -> Void)? = nil,
        confirmDelete: (() async throws -> Bool)? = nil,
        notificationHub: NotificationHubProtocol? = nil
    ) {
        _model = model
        _onClose = onClose
        _onDelete = onDelete
        _onSave = onSave
        _confirmDelete = confirmDelete
        _notificationHub = notificationHub

        // Placeholder no-op commands are required before super.init.
        let relayPlaceholder = RelayCommand(task: nil, predicate: nil, triggers: [])
        let asyncPlaceholder = AsyncRelayCommand(
            body: nil,
            predicate: nil,
            triggers: [],
            throwOnCancel: false
        )
        _innerDeleteCommand = asyncPlaceholder
        closeCommand = relayPlaceholder
        saveCommand = asyncPlaceholder
        deleteCommand = asyncPlaceholder

        super.init(name: name, hint: hint, hub: hub, dispatcher: dispatcher)

        // Rewire with self-capturing closures after `self` becomes valid.

        let innerDelete = AsyncRelayCommand.builder()
            .predicate({ [weak self] in
                guard let self = self else { return false }
                return self.canDelete(self)
            })
            .task({ [weak self] in
                guard let self = self else { return }
                try await self._performDelete(self)
            })
            .build()
        _innerDeleteCommand = innerDelete

        closeCommand = RelayCommand.builder()
            .predicate({ [weak self] in self?.canClose() ?? false })
            .task({ [weak self] in self?.close() })
            .build()

        saveCommand = AsyncRelayCommand.builder()
            .predicate({ [weak self] in
                guard let self = self else { return false }
                return self.canSave(self)
            })
            .task({ [weak self] in
                guard let self = self else { return }
                try await self._performSave(self)
            })
            .build()

        // The inner command is registered once. ConfirmationDecoratorCommand.dispose()
        // does not cascade to its inner command, so the decorator is registered on
        // its own only when a confirm delegate wraps it.
        own { [innerDelete] in innerDelete.dispose() }
        own { [closeCommand] in closeCommand.dispose() }
        own { [saveCommand] in saveCommand.dispose() }

        if let confirmDelegate = confirmDelete {
            let decorator = ConfirmationDecoratorCommand(innerDelete, confirm: confirmDelegate)
            deleteCommand = decorator
            own { [decorator] in decorator.dispose() }
        } else {
            deleteCommand = innerDelete
        }
    }

    // ── Dispose ────────────────────────────────────────────────────────────
}
