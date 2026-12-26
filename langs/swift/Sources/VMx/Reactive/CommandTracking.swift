//
// CommandTracking — tracked command predicates (phase 4, internal): the
// switch, the tracking slot of each command with its frame and raise node,
// and the helpers that create and own a command.
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3: R10.1
// to R10.10, R6.6 b, R9.2, R15.1 (the "every command" row), R15.2, R16.4,
// R16.7, R16.8 and R17.1; ADR-0235 §2.
//
// The switch (proposal §7.1) is off by default and separate from
// `Reactive.nativeTracking`. With it off a command evaluates and sends as
// before: an evaluation or a raise pays one read of the switch, a disposal
// also takes the slot lock, and nothing makes a frame or a node or keeps a
// set. The helpers still build and own. #1580 turns it on.
//
// Each command keeps one slot of one word (`ReactiveCommandSlot`): the kind
// of its predicate, and with the switch on its tracking, made at its first
// evaluation or by a helper. `RelayCore` keeps the slot of the two relay
// commands and `WrapperChangeStream` the slot of the three wrappers.
//
// Lock order: every slot is read and written under one process-wide leaf
// lock. A frame or a node is made outside it, and no user code runs under
// it. Frames are per thread (R18.7). A command that two threads evaluate
// at once keeps the reads of both (ReactiveFrame.swift).
//
import Combine
import Foundation
import os

/// The storage of `Reactive.trackedPredicates`. Every `canExecute()` reads
/// it, also with the switch off, so a read takes only an unfair lock, as the
/// switch of native tracking does (ReactiveLibrary.swift).
final class ReactiveTrackedPredicatesSwitch: Sendable {
    private let flag = OSAllocatedUnfairLock(initialState: false)

    var value: Bool {
        get { flag.withLock { $0 } }
        set { flag.withLock { $0 = newValue } }
    }
}

extension Reactive {
    private static let trackedPredicatesSwitch = ReactiveTrackedPredicatesSwitch()

    /// The internal switch of tracked command predicates (proposal §7.1):
    /// when it is on, every command tracks its predicate (R10.2), except the
    /// library commands (R10.10), and records and commits its raise node
    /// (R10.7). A test that sets it restores it afterwards.
    static var trackedPredicates: Bool {
        get { trackedPredicatesSwitch.value }
        set { trackedPredicatesSwitch.value = newValue }
    }
}

/// What one command keeps for R10, in one word.
enum ReactiveCommandSlot {
    /// A tracked predicate (R10.2); nothing made yet.
    case tracked
    /// The tracked predicate of a parameterized command, whose dependency set
    /// is the union of the reads since its last raise (R10.2); nothing made
    /// yet.
    case union
    /// No frame: a library command, whose predicate runs untracked (R10.10),
    /// or a wrapper with no predicate of its own (R10.8); nothing made yet.
    case untracked
    /// The tracking, made with the switch on.
    case live(ReactiveCommandTracking)
    /// The command is disposed: it keeps and records nothing (R10.9).
    case released
}

/// The tracking of one command (R10).
final class ReactiveCommandTracking {
    /// The frame of a tracked predicate, which keeps the dependency set
    /// (R10.2); `nil` for a command with no frame.
    let frame: ReactiveCommandFrame?
    /// The raise node: made at the first `canExecute()` or `blockedReason()`
    /// inside a frame (R10.7), and committed at every send on
    /// `canExecuteChanged` (R15.1). Read and written under the slot lock.
    var raiseNode: ReactiveVersion?

    init(frame: ReactiveCommandFrame?) {
        self.frame = frame
    }

    /// One send on `canExecuteChanged` as a library publication (R15.2): the
    /// raise node, when there is one, commits before the send, and the send
    /// runs untracked and holds the drain, so the entries that its listeners
    /// queue are delivered after it (R5.8, R9.3). Inside an evaluation frame
    /// a raise commits nothing (R16.7); the final notification of a disposal,
    /// `isFinal`, commits when the outermost evaluation returns (R10.9).
    static func publish(_ node: ReactiveVersion?, isFinal: Bool = false, _ send: () -> Void) {
        ReactiveLibrary.run(.publication, tracking: true) {
            if let node { ReactiveLibrary.commitNative([node], publication: !isFinal) }
            send()
        }
    }
}

/// The leaf lock of every command's slot.
final class ReactiveCommandSlots: @unchecked Sendable {
    static let shared = ReactiveCommandSlots()

    private let lock = NSLock()

    /// Runs `body` under the lock. `body` must not make a frame or a node,
    /// run user code or release a node.
    func withLock<R>(_ body: () -> R) -> R {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }
}

/// An object that keeps a command's slot: `RelayCore` for `RelayCommand` and
/// `RelayCommandOf`, `AsyncRelayCommand`, and `WrapperChangeStream` for
/// `DecoratorCommand`, `CompositeCommand` and `ConfirmationDecoratorCommand`.
protocol ReactiveTrackedCommand: AnyObject {
    /// Read and written only under `ReactiveCommandSlots.shared`.
    var _commandSlot: ReactiveCommandSlot { get set }
    /// The command class, which names the raises of a command that no
    /// view-model owns (R9.6).
    var _commandLabel: String { get }
    /// The raise that a settle queued because it changed a node of the
    /// dependency set (R10.3): `raiseCanExecuteChanged()`, or a decorator's
    /// own raise (R9.2, R10.8).
    func _raiseTracked()
}

extension ReactiveTrackedCommand {
    /// The predicate check of `canExecute()` or of an admission (R10.2): with
    /// the switch on (`tracked`) in the command's frame, else as before.
    @inline(__always)
    func _predicate(tracked: Bool, _ check: () -> Bool) -> Bool {
        tracked ? _trackedPredicate(check) : check()
    }

    /// The check in the command's frame: an evaluation frame whose reads
    /// also count for the running frame (R10.2). A frame that a write or a
    /// cycle failed reads false and keeps its reads (R16.4, R16.7, R16.8). A
    /// library command's check runs untracked and keeps no set (R10.10), and
    /// so does the check of a command disposed meanwhile. In development a
    /// failed frame is reported (R19.6).
    private func _trackedPredicate(_ check: () -> Bool) -> Bool {
        guard let frame = _commandTracking()?.frame else {
            return ReactiveTracking.untracked(check)
        }
        switch frame.evaluate(check) {
        case .success(let allowed):
            return allowed
        case .failure(let error):
            ReactiveDiagnostics.notePredicateFailure(error, of: self, frame)
            return false
        }
    }

    /// R10.7: a `canExecute()` or `blockedReason()` call inside a frame
    /// records the raise node, so the frame follows every raise of the
    /// command, also those for inputs outside the graph. A disposed command
    /// records nothing. Call it with the switch on.
    func _recordRaise() {
        guard ReactiveTracking.isTracking, let node = _raiseNode() else { return }
        node.read()
    }

    /// One send on `canExecuteChanged`: a trigger's, an imperative, tracked
    /// or execution-state raise, or a forwarded one (R10.7, R15.1). With the
    /// switch on the raise node commits before the listeners run, in a
    /// library publication (`ReactiveCommandTracking.publish`); with it off
    /// `send` runs as before.
    func _publishRaise(_ send: () -> Void) {
        guard Reactive.trackedPredicates else { return send() }
        let node = ReactiveCommandSlots.shared.withLock { () -> ReactiveVersion? in
            guard case .live(let tracking) = _commandSlot else { return nil }
            return tracking.raiseNode
        }
        ReactiveCommandTracking.publish(node, send)
    }

    /// R10.9: the disposal releases the dependency set and drops the raise
    /// node, and the command records and raises nothing more. `send` is the
    /// final notification; with the switch on it commits the node first, so
    /// a frame over the command reads it again. The node keeps its edges to
    /// the frames that read it: inside a change scope, another publication or
    /// an evaluation frame the commit settles later, and that settle must
    /// still find them. Each of them drops the node when it runs again. A
    /// tracking made before the switch was turned off is released too.
    func _releaseTracking(sendingFinal send: () -> Void) {
        let taken = ReactiveCommandSlots.shared.withLock { () -> ReactiveCommandTracking? in
            defer { _commandSlot = .released }
            guard case .live(let tracking) = _commandSlot else { return nil }
            return tracking
        }
        taken?.frame?.release()
        if Reactive.trackedPredicates {
            ReactiveCommandTracking.publish(taken?.raiseNode, isFinal: true, send)
        } else {
            send()
        }
    }

    /// The tracking of this command, made now when there is none; `nil` once
    /// the command is disposed. A helper passes `owner`, the view-model whose
    /// disposal drops the command's queued raises (R9.2); a command made
    /// otherwise has no owner.
    func _commandTracking(owner: (any ReactiveOwner)? = nil) -> ReactiveCommandTracking? {
        let slot = ReactiveCommandSlots.shared.withLock { _commandSlot }
        let made: ReactiveCommandTracking
        switch slot {
        case .live(let tracking):
            return tracking
        case .released:
            return nil
        case .untracked:
            made = ReactiveCommandTracking(frame: nil)
        case .tracked, .union:
            // A probe makes no frame (R19.1): the check then runs in the probe.
            if ReactiveTracking.isProbing { return nil }
            let isUnion = if case .union = slot { true } else { false }
            let frame = ReactiveCommandFrame(owner: owner, label: _commandLabel, union: isUnion) {
                [weak self] in self?._raiseTracked()
            }
            made = ReactiveCommandTracking(frame: frame)
        }
        // Made outside the lock. When another thread stored one first, this
        // one is dropped after the lock.
        return ReactiveCommandSlots.shared.withLock {
            switch _commandSlot {
            case .live(let tracking):
                return tracking
            case .released:
                return nil
            case .tracked, .union, .untracked:
                _commandSlot = .live(made)
                return made
            }
        }
    }

    /// The raise node, made now when there is none; `nil` once the command
    /// is disposed (R10.7).
    private func _raiseNode() -> ReactiveVersion? {
        guard let tracking = _commandTracking() else { return nil }
        if let node = ReactiveCommandSlots.shared.withLock({ tracking.raiseNode }) { return node }
        // Made outside the lock: a node takes its index from the graph.
        let made = ReactiveVersion(.announcement, owner: nil, name: "canExecute")
        return ReactiveCommandSlots.shared.withLock {
            guard case .live = _commandSlot else { return nil }
            if let node = tracking.raiseNode { return node }
            tracking.raiseNode = made
            return made
        }
    }

    /// The number of nodes in the dependency set (R10.2), for tests: 0 with
    /// the switch off, before the first evaluation, for a command with no
    /// frame and once the command is disposed.
    var _dependencyCount: Int {
        ReactiveCommandSlots.shared.withLock {
            guard case .live(let tracking) = _commandSlot else { return 0 }
            return tracking.frame?.sources.count ?? 0
        }
    }

    /// False for a library command, whose predicate runs untracked (R10.10),
    /// and once the command is disposed; for tests.
    var _tracksPredicate: Bool {
        ReactiveCommandSlots.shared.withLock {
            switch _commandSlot {
            case .tracked, .union: return true
            case .untracked, .released: return false
            case .live(let tracking): return tracking.frame != nil
            }
        }
    }
}

extension ComponentVMBase {
    // ── Commands (R10.1, §4.5) ──────────────────────────────────────────

    /// A `RelayCommand` that this view-model creates and owns in one call
    /// (R10.1): built through its builder with `task`, `canExecute` as its
    /// predicate when given and one `.triggers(_:)` per trigger, and
    /// registered with `own` (R10.9). Its predicate is tracked (R10.2), and
    /// its task is no change scope: the task's writes settle as they happen
    /// (R10.6). A helper is a library operation: it runs untracked, and
    /// inside an evaluation frame it traps (R5.7, §4.5). Create helper
    /// commands after `super.init`, or in a `lazy var` that `init` reads
    /// first; closures that the command keeps capture `[unowned self]`.
    func relayCommand(
        _ task: @escaping () -> Void, canExecute: (() -> Bool)? = nil,
        triggers: [AnyPublisher<Void, Never>] = []
    ) -> RelayCommand {
        ReactiveLibrary.trapping("relayCommand()", .call) {
            var builder = RelayCommand.builder().task(task)
            if let canExecute { builder = builder.predicate(canExecute) }
            for trigger in triggers { builder = builder.triggers(trigger) }
            let command = builder.build()
            _ownHelperCommand(command.core) { command.dispose() }
            return command
        }
    }

    /// A `RelayCommandOf<T>` that this view-model creates and owns, as
    /// `relayCommand` does. Its dependency set is the union of the reads of
    /// every evaluation since its last raise (R10.2).
    func relayCommandOf<T>(
        _ task: @escaping (T) -> Void, canExecute: ((T) -> Bool)? = nil,
        triggers: [AnyPublisher<Void, Never>] = []
    ) -> RelayCommandOf<T> {
        ReactiveLibrary.trapping("relayCommandOf()", .call) {
            var builder = RelayCommandOf<T>.builder().task(task)
            if let canExecute { builder = builder.predicate(canExecute) }
            for trigger in triggers { builder = builder.triggers(trigger) }
            let command = builder.build()
            _ownHelperCommand(command.core) { command.dispose() }
            return command
        }
    }

    /// An `AsyncRelayCommand` that this view-model creates and owns, as
    /// `relayCommand` does, with `throwOnCancel` passed to its builder.
    func asyncRelayCommand(
        _ task: @escaping () async throws -> Void, canExecute: (() -> Bool)? = nil,
        triggers: [AnyPublisher<Void, Never>] = [], throwOnCancel: Bool = false
    ) -> AsyncRelayCommand {
        ReactiveLibrary.trapping("asyncRelayCommand()", .call) {
            var builder = AsyncRelayCommand.builder().task(task).throwOnCancel(throwOnCancel)
            if let canExecute { builder = builder.predicate(canExecute) }
            for trigger in triggers { builder = builder.triggers(trigger) }
            let command = builder.build()
            _ownHelperCommand(command) { command.dispose() }
            return command
        }
    }

    /// Registers a helper command in the call that made it (R10.1): `own`
    /// disposes it with this view-model's other owned resources (R10.9), and
    /// a forwarding decorator forwards `own` to the view-model it wraps. With
    /// the switch on, the command's frame takes the ownership identity as its
    /// owner, so its queued raises are dropped once that view-model published
    /// Disposed (R9.2), and the identity's graph release forgets the frame
    /// (R17.1).
    private func _ownHelperCommand(
        _ command: any ReactiveTrackedCommand, dispose: @escaping () -> Void
    ) {
        own(dispose)
        guard Reactive.trackedPredicates else { return }
        let identity = _ownershipIdentity
        guard let frame = command._commandTracking(owner: identity)?.frame else { return }
        identity._keepCommandFrame(frame)
    }

    /// Keeps a helper command's frame, weakly, for this view-model's graph
    /// release (R10.9, R17.1). With native tracking off there is no graph
    /// release, and once the disposal started the command's own disposal
    /// releases its frame, so nothing is kept then. The released entries are
    /// dropped here.
    private func _keepCommandFrame(_ frame: ReactiveFrame) {
        guard Reactive.nativeTracking else { return }
        // The live frames are returned, so their strong references are
        // released after the lock.
        _ = _reactiveLock.withLock { () -> [ReactiveFrame] in
            guard !_reactiveFlags.disposalStarted else { return [] }
            let state = _reactionStateLocked()
            let live = state.commandFrames.compactMap(\.object)
            state.commandFrames = (live + [frame]).map { ReactiveWeak(object: $0) }
            return live
        }
    }
}
