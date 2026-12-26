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
import Foundation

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
/// `isExpanded` changes at once, and `isExpandedChanged` then delivers the new
/// value. A change that a subscriber makes while it receives a value is
/// delivered after that value has reached every subscriber (ADR-0474).
/// `expand()` / `collapse()` are guarded: a no-op transition publishes nothing.
/// `toggleExpansion()` flips the state, so a double-toggle returns to the
/// initial value (CAP-003/006 idempotence).
///
/// `expandCommand`, `collapseCommand` and `toggleExpansionCommand` wrap the
/// three verbs (ADR-0159). Each is built on its first read, so a helper whose
/// commands are never read holds no trigger subscriptions and disposal creates
/// none.
public final class ExpandableState: Expandable, Collapsible, ExpansionTogglable {
    /// Sends each change; its value is the last change sent.
    private let expandedSubject: CurrentValueSubject<Bool, Never>
    /// Guards the four fields below. It is never held while a value is
    /// delivered.
    private let lock = NSLock()
    private var expanded: Bool
    private var disposed = false
    /// The changes that wait for delivery, in order.
    private var pendingChanges: [Bool] = []
    private var delivering = false
    private var builtExpandCommand: RelayCommand?
    private var builtCollapseCommand: RelayCommand?
    private var builtToggleExpansionCommand: RelayCommand?
    /// The native node `isExpanded` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    /// - Parameter initiallyExpanded: the starting expansion state (default
    ///   collapsed).
    public init(initiallyExpanded: Bool = false) {
        self.expandedSubject = CurrentValueSubject(initiallyExpanded)
        self.expanded = initiallyExpanded
    }

    /// Latest expansion state. A native node: a read inside a frame is
    /// tracked (R15.1).
    public var isExpanded: Bool { _tracked("isExpanded", currentExpansion) }

    private var currentExpansion: Bool { lock.withLock { expanded } }

    private var isDisposed: Bool { lock.withLock { disposed } }

    /// A change of another thread during a delivery does not wait for the
    /// drain of the graph: its call returns, and the thread that delivers
    /// sends its value (spec/05 §8.1, ADR-0474).
    private var isDelivering: Bool { lock.withLock { delivering } }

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
        ReactiveLibrary.trapping("expand()", .publication, waits: !isDelivering) {
            publishExpansion(true)
        }
    }

    public func canCollapse() -> Bool { isExpanded }

    /// An expansion change; see `expand()`.
    public func collapse() {
        ReactiveLibrary.trapping("collapse()", .publication, waits: !isDelivering) {
            publishExpansion(false)
        }
    }

    public func canToggleExpansion() -> Bool { true }

    public func toggleExpansion() {
        ReactiveLibrary.trapping("toggleExpansion()", .publication, waits: !isDelivering) {
            publishExpansion(!currentExpansion)
        }
    }

    /// Sets the expansion from a Boolean: `true` behaves as `expand()` and
    /// `false` as `collapse()`. A call with the current value changes nothing,
    /// so `isExpandedChanged` and the commands' `canExecuteChanged` stay silent.
    /// After `dispose()` the call does nothing. `isExpanded` stays read-only.
    public func setExpanded(_ expanded: Bool) {
        ReactiveLibrary.trapping("setExpanded(_:)", .publication, waits: !isDelivering) {
            publishExpansion(expanded)
        }
    }

    /// Dispose the commands that were read, complete `isExpandedChanged`, and
    /// make later mutations inert. `isExpanded` retains its last reading.
    /// Idempotent. Inside an evaluation frame it traps (R5.7); the native
    /// node is dropped (R15.1).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .call) {
            let claimed = lock.withLock {
                guard !disposed else { return false }
                disposed = true
                pendingChanges.removeAll()
                return true
            }
            guard claimed else { return }
            builtExpandCommand?.dispose()
            builtCollapseCommand?.dispose()
            builtToggleExpansionCommand?.dispose()
            expandedSubject.send(completion: .finished)
            _releaseNativeNodes()
        }
    }

    /// Changes the state, commits `isExpanded` and delivers the change, unless
    /// the state holds already or the helper is disposed.
    private func publishExpansion(_ newValue: Bool) {
        let changed = lock.withLock {
            guard !disposed, expanded != newValue else { return false }
            expanded = newValue
            pendingChanges.append(newValue)
            return true
        }
        guard changed else { return }
        _commitNative(["isExpanded"])
        while let next = takePendingChange() {
            expandedSubject.send(next)
            lock.withLock { delivering = false }
        }
    }

    /// Takes the next waiting change and claims its delivery. Returns `nil`
    /// when none waits or another call delivers.
    private func takePendingChange() -> Bool? {
        lock.withLock {
            guard !delivering, !pendingChanges.isEmpty else { return nil }
            delivering = true
            return pendingChanges.removeFirst()
        }
    }

    // The closures hold the helper weakly, so the cached commands do not keep
    // it alive. A command read after disposal is built without the completed
    // trigger and disposed at once, so it is inert like the others (ADR-0068).
    private func buildCommand(
        predicate: @escaping () -> Bool,
        task: @escaping () -> Void
    ) -> RelayCommand {
        var builder = RelayCommand.builder().predicate(predicate).task(task).untrackedPredicate()
        if !isDisposed {
            builder = builder.triggers(
                isExpandedChanged.map { _ in () }.eraseToAnyPublisher()
            )
        }
        let command = builder.build()
        if isDisposed { command.dispose() }
        return command
    }
}

extension ExpandableState: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.expansion }
}
