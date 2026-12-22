//
// Expansion capability micro-interfaces — `Expandable`, `Collapsible`,
// `ExpansionTogglable` — plus the `ExpandableState` composition helper.
//
// Ports langs/typescript/src/capabilities/expansion.ts and
// langs/typescript/src/capabilities/expandableState.ts. See
// spec/14-capabilities.md §2.2, spec/ADRs/0057-v3-capability-micro-interface-granularity.md,
// and ADR-0015.
//
// As with the selection triple (§2.1), `ExpansionTogglable` is a distinct opt-in
// contract, NOT an implied `Expandable + Collapsible`. When all three are present
// `toggleExpansion()` delegates to `expand()` / `collapse()`, while
// `canToggleExpansion()` is reported independently (ADR-0057 §2.1).
//
// Swift idiom: bare protocol names (no `I`-prefix), camelCase members.
//
import Combine

/// A VM that can be expanded. `isExpanded` is read-only on this contract; a
/// setter (if any) belongs to the concrete VM (spec/14 §2.2).
public protocol Expandable {
    /// Whether this VM is currently expanded.
    var isExpanded: Bool { get }
    /// Whether `expand()` may currently be invoked.
    func canExpand() -> Bool
    /// Expand this VM.
    func expand()
}

/// A VM that can be collapsed.
public protocol Collapsible {
    /// Whether `collapse()` may currently be invoked.
    func canCollapse() -> Bool
    /// Collapse this VM.
    func collapse()
}

/// A VM that exposes a single disclosure "toggle" affordance. Independent of
/// `Expandable` / `Collapsible` (ADR-0057 §2.1).
public protocol ExpansionTogglable {
    /// Whether `toggleExpansion()` may currently be invoked.
    func canToggleExpansion() -> Bool
    /// Flip this VM's expansion state.
    func toggleExpansion()
}

/// Composition-friendly helper implementing the full expansion triple over a
/// single boolean. Mirrors `expandableState.ts`.
///
/// State is held in a `CurrentValueSubject<Bool, Never>` so `isExpanded` is a
/// synchronous read of the latest value. `expand()` / `collapse()` are guarded:
/// a no-op transition publishes nothing. `toggleExpansion()` flips the state, so
/// a double-toggle returns to the initial value (CAP-003/006 idempotence).
///
/// `expandCommand`, `collapseCommand` and `toggleExpansionCommand` wrap the
/// three verbs (ADR-0159). Each is built on its first read, so a helper whose
/// commands are never read holds no trigger subscriptions and disposal creates
/// none.
public final class ExpandableState: Expandable, Collapsible, ExpansionTogglable {
    private let expandedSubject: CurrentValueSubject<Bool, Never>
    private var disposed = false
    private var builtExpandCommand: RelayCommand?
    private var builtCollapseCommand: RelayCommand?
    private var builtToggleExpansionCommand: RelayCommand?
    /// The native node `isExpanded` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    /// - Parameter initiallyExpanded: the starting expansion state (default
    ///   collapsed).
    public init(initiallyExpanded: Bool = false) {
        self.expandedSubject = CurrentValueSubject(initiallyExpanded)
    }

    /// Latest expansion state. A native node: a read inside a frame is
    /// tracked (R15.1).
    public var isExpanded: Bool { _tracked("isExpanded", expandedSubject.value) }

    /// Emits each post-construction expansion transition (never replays the
    /// initial value — `dropFirst()` skips the behavior-subject's replay).
    /// Completes on `dispose()`.
    public var isExpandedChanged: AnyPublisher<Bool, Never> {
        expandedSubject.dropFirst().eraseToAnyPublisher()
    }

    /// Runs `expand()` when `canExpand()` is true. This helper owns the
    /// command: `dispose()` disposes it, and callers must not.
    public var expandCommand: RelayCommand {
        if let command = builtExpandCommand { return command }
        let command = buildCommand(
            predicate: { [weak self] in self?.canExpand() ?? false },
            task: { [weak self] in self?.expand() }
        )
        builtExpandCommand = command
        return command
    }

    /// Runs `collapse()` when `canCollapse()` is true. This helper owns the
    /// command: `dispose()` disposes it, and callers must not.
    public var collapseCommand: RelayCommand {
        if let command = builtCollapseCommand { return command }
        let command = buildCommand(
            predicate: { [weak self] in self?.canCollapse() ?? false },
            task: { [weak self] in self?.collapse() }
        )
        builtCollapseCommand = command
        return command
    }

    /// Runs `toggleExpansion()` when `canToggleExpansion()` is true. This
    /// helper owns the command: `dispose()` disposes it, and callers must not.
    public var toggleExpansionCommand: RelayCommand {
        if let command = builtToggleExpansionCommand { return command }
        let command = buildCommand(
            predicate: { [weak self] in self?.canToggleExpansion() ?? false },
            task: { [weak self] in self?.toggleExpansion() }
        )
        builtToggleExpansionCommand = command
        return command
    }

    public func canExpand() -> Bool { !isExpanded }

    /// An expansion change is one library mutation (R5.7, R15.2): inside an
    /// evaluation frame it traps; otherwise `isExpanded` commits before
    /// `isExpandedChanged` delivers.
    public func expand() {
        ReactiveLibrary.trapping("expand()", .publication) { publishExpansion(true) }
    }

    public func canCollapse() -> Bool { isExpanded }

    /// An expansion change; see `expand()`.
    public func collapse() {
        ReactiveLibrary.trapping("collapse()", .publication) { publishExpansion(false) }
    }

    public func canToggleExpansion() -> Bool { true }

    public func toggleExpansion() {
        ReactiveLibrary.trapping("toggleExpansion()", .publication) {
            publishExpansion(!expandedSubject.value)
        }
    }

    /// Sets the expansion from a Boolean: `true` behaves as `expand()` and
    /// `false` as `collapse()`. A call with the current value changes nothing,
    /// so `isExpandedChanged` and the commands' `canExecuteChanged` stay silent.
    /// After `dispose()` the call does nothing. `isExpanded` stays read-only.
    public func setExpanded(_ expanded: Bool) {
        ReactiveLibrary.trapping("setExpanded(_:)", .publication) { publishExpansion(expanded) }
    }

    /// Dispose the commands that were read, complete `isExpandedChanged`, and
    /// make later mutations inert. `isExpanded` retains its last reading.
    /// Idempotent. Inside an evaluation frame it traps (R5.7); the native
    /// node is dropped (R15.1).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .call) {
            guard !disposed else { return }
            disposed = true
            builtExpandCommand?.dispose()
            builtCollapseCommand?.dispose()
            builtToggleExpansionCommand?.dispose()
            expandedSubject.send(completion: .finished)
            _releaseNativeNodes()
        }
    }

    /// Commits `isExpanded` and sends the new state, unless it holds already
    /// or the helper is disposed.
    private func publishExpansion(_ expanded: Bool) {
        guard !disposed, expandedSubject.value != expanded else { return }
        _commitNative(["isExpanded"])
        expandedSubject.send(expanded)
    }

    // The closures hold the helper weakly, so the cached commands do not keep
    // it alive. A command read after disposal is built without the completed
    // trigger and disposed at once, so it is inert like the others (ADR-0068).
    private func buildCommand(
        predicate: @escaping () -> Bool,
        task: @escaping () -> Void
    ) -> RelayCommand {
        var builder = RelayCommand.builder().predicate(predicate).task(task).untrackedPredicate()
        if !disposed {
            builder = builder.triggers(
                isExpandedChanged.map { _ in () }.eraseToAnyPublisher()
            )
        }
        let command = builder.build()
        // The getter may run inside a computed, where `dispose()` traps (R5.7).
        if disposed { command.disposeNow() }
        return command
    }
}

extension ExpandableState: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.expansion }
}
