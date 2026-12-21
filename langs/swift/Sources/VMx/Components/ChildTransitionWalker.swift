//
// The child walk that constructs or destructs a container's children (spec/02 §6.1, ADR-0186, ADR-0218).

import Foundation

/// One-shot completion of a lifecycle hook deferred by `_transitionChildren`.
///
/// A deferral exists only for a walk that waited, so its callback is the
/// commit step of that walk. A callback registered before the settle runs on
/// the settling thread, which is the walking VM's foreground. A callback
/// registered after the settle runs through `resume`, on that same
/// foreground, and never on the registering caller (ADR-0218 rule 3).
///
/// A failed settle can carry the error of a hook that ran after the wait: a
/// destruct's `_onDestruct()` that runs once its member walk settled
/// (R13.2). `onOutcome(_:)` receives it.
final class LifecycleDeferral {
    private let lock = NSLock()
    private var result: (succeeded: Bool, failure: Error?)?
    private var callback: ((Bool, Error?) -> Void)?
    private let resume: (@escaping () -> Void) -> Void

    init(resume: @escaping (@escaping () -> Void) -> Void) {
        self.resume = resume
    }

    func settle(_ succeeded: Bool, failure: Error? = nil) {
        lock.lock()
        guard result == nil else {
            lock.unlock()
            return
        }
        result = (succeeded, failure)
        let callback = self.callback
        self.callback = nil
        lock.unlock()
        callback?(succeeded, failure)
    }

    func onSettle(_ callback: @escaping (Bool) -> Void) {
        onOutcome { succeeded, _ in callback(succeeded) }
    }

    /// `onSettle(_:)` that also receives the error that failed the deferral,
    /// when the settle carried one.
    func onOutcome(_ callback: @escaping (_ succeeded: Bool, _ failure: Error?) -> Void) {
        lock.lock()
        if let result {
            lock.unlock()
            // The resumed walk already ended on the foreground: the commit
            // step runs there too (#1557).
            resume { callback(result.succeeded, result.failure) }
            return
        }
        self.callback = callback
        lock.unlock()
    }
}

/// A child walk failed or was misused (spec/02 §6.1).
///
/// ``ComponentVMBase/_transitionChildren(_:construct:after:)`` throws it when
/// a child does not reach the status the parent's transition requires, when
/// the helper is called outside the parent's own construct or destruct hook,
/// and when a hook defers its completion twice. `childName` names the child
/// that failed, or the parent for a usage error.
public struct ChildTransitionError: Error, CustomStringConvertible {
    /// The name of the child that failed, or of the parent for a usage error.
    public let childName: String
    /// Why the walk failed.
    public let reason: String
    public var description: String { "Child '\(childName)' \(reason)" }
}

extension ChildTransitionError: LocalizedError {
    public var errorDescription: String? { description }
}

/// Supplies a child walk with children added while it runs (see
/// `_transitionContainerChildren`). A struct, not a bare closure, so trailing-closure
/// matching of `after` stays unambiguous.
struct LateChildSource {
    /// The start records of the adds that attached late children
    /// (spec/06 §5.1).
    let starts: LateChildStarts
    /// This walk's records; the walk ends only this scope.
    let scope: LateChildStarts.Scope
    /// The next late child and the start record of the add that starts it,
    /// or `nil` when none is left. A late child that no add starts is
    /// skipped here, never returned. The walk's scope stays open.
    let next: () -> (child: ComponentVMBase, record: LateChildStarts.Record)?
    /// The commit-time pull (spec/06 §5.1): under the container's membership
    /// gate, the next late child with a start record. Once none is left, the
    /// same gate section is the commit step: it writes `.constructed`
    /// (unpublished) and ends the scope, so a later add reads `.constructed`
    /// and follows the add-after-Constructed rule. A walk that was abandoned
    /// or stopped commits nothing (ADR-0186).
    let seal: () -> LateChildSeal
    /// Test-only: runs as the commit-time seal starts each pull, after its
    /// cancellation check and before it takes the membership gate.
    var willSeal: (() -> Void)? = nil
}

/// Tells a construct walk whether a child is still a member of its container
/// (spec/06 §5.1, ADR-0186). A struct, not a bare closure, so trailing-closure
/// matching of `after` stays unambiguous.
struct ChildMembership {
    /// Whether `child` is a member of the container now.
    let contains: (ComponentVMBase) -> Bool
}

/// One commit-time pull of a `LateChildSource`.
enum LateChildSeal {
    /// A late child to join before the commit step.
    case late(ComponentVMBase, LateChildStarts.Record)
    /// The commit step wrote `.constructed`.
    case sealed
    /// The walk was abandoned or stopped: the commit step wrote nothing.
    case abandoned
}

/// The outcome of a construct walk's commit-time seal.
enum ChildWalkSeal {
    /// No late child is left; the container's state is flipped to `.constructed`.
    case sealed
    /// A late child is joined first; the walk settles `deferral` afterwards.
    case pending(LifecycleDeferral)
    /// A late child did not reach `.constructed`, or the walk failed.
    case failed
    /// An abandon or a disposal cancelled the walk. The seal commits
    /// nothing and publishes no rollback; the abandoner settles the
    /// transition (ADR-0186). A cancelled join never settles.
    case abandoned
}

/// Walks a parent's children through one transition, waiting on each child
/// left in its transient status (spec/02 §6). A walk that waited continues
/// through `resume`, on the parent's foreground dispatcher (ADR-0218 rule 3).
/// Cancellation never settles the deferral, so a disposed parent publishes
/// nothing further.
final class ChildTransitionWalker {
    private let lock = NSLock()
    private var children: [ComponentVMBase]
    private var after: (() throws -> Void)?
    private var index = 0
    private var cancelled = false
    private var waiting: (child: ComponentVMBase, id: UInt64)?
    /// A late child whose add has not finished its start attempt yet.
    private var waitingStart: ComponentVMBase?
    /// Children that already started this transition (factory population or
    /// a late auto-constructed child): joined, never restarted. Only the
    /// sequential walk itself reads or extends it.
    private var joined: Set<ObjectIdentifier>
    /// The start records of the late children among `joined`. Only the
    /// sequential walk reads or extends it.
    private var lateRecords: [ObjectIdentifier: LateChildStarts.Record] = [:]
    /// Supplies children added while the walk runs; each is joined, never
    /// started by the walk.
    private let lateChild: LateChildSource?
    /// True once the walk's owner is disposed: the walk starts no further child.
    private let superseded: () -> Bool
    /// Whether a child is still a member of the walk's container (spec/06
    /// §5.1, ADR-0186). The walk skips a child that is not, and ignores how
    /// such a child settles. `nil` counts every child.
    private let membership: ChildMembership?
    private let target: ConstructionStatus
    private let transient: ConstructionStatus
    /// Test-only: runs after the walk read a child's status and before it
    /// starts the child.
    private let beforeStart: (ComponentVMBase) -> Void
    /// Runs a resumed walk on the walking VM's foreground dispatcher
    /// (spec/02 §6, ADR-0218 rule 3).
    private let resume: (@escaping () -> Void) -> Void
    /// Claims the walking VM as waiting on a child before the walk starts or
    /// joins it. Throws when that would wait on the walk itself (ADR-0255).
    private let claim: (ComponentVMBase) throws -> Void
    /// Clears the walking VM's claim once its walk waits on no child (ADR-0255).
    private let release: () -> Void
    private var currentDeferral: LifecycleDeferral
    /// Settled when the walk finishes; a seal that joins another late child
    /// replaces it with a fresh one (`seal()`).
    var deferral: LifecycleDeferral { lock.withLock { currentDeferral } }

    init(
        children: [ComponentVMBase],
        construct: Bool,
        after: (() throws -> Void)?,
        joined: [ComponentVMBase] = [],
        lateChild: LateChildSource? = nil,
        superseded: @escaping () -> Bool = { false },
        membership: ChildMembership? = nil,
        beforeStart: @escaping (ComponentVMBase) -> Void = { _ in },
        resume: @escaping (@escaping () -> Void) -> Void = { $0() },
        claim: @escaping (ComponentVMBase) throws -> Void = { _ in },
        release: @escaping () -> Void = {}
    ) {
        self.beforeStart = beforeStart
        self.resume = resume
        self.claim = claim
        self.release = release
        self.currentDeferral = LifecycleDeferral(resume: resume)
        self.children = children
        self.after = after
        self.joined = Set(joined.map(ObjectIdentifier.init))
        self.lateChild = lateChild
        self.superseded = superseded
        self.membership = membership
        self.target = construct ? .constructed : .destructed
        self.transient = construct ? .constructing : .destructing
    }

    /// Returns `true` while a child is pending; the walk then resumes when
    /// that child settles and finally settles `deferral`.
    func start() throws -> Bool {
        do {
            return try advance()
        } catch {
            release()
            endLate()
            throw error
        }
    }

    func cancel() {
        lock.lock()
        cancelled = true
        let waiting = self.waiting
        self.waiting = nil
        waitingStart = nil
        children = []
        after = nil
        lock.unlock()
        release()
        endLate()
        if let waiting { waiting.child._cancelSettleWait(waiting.id) }
    }

    /// The walk pulls no further late children: drop its own start records.
    private func endLate() {
        guard let lateChild else { return }
        lateChild.starts.endWalk(lateChild.scope)
    }

    /// Settles a deferred walk; a failed one pulls no further late children.
    private func settle(_ succeeded: Bool) {
        if !succeeded { endLate() }
        deferral.settle(succeeded)
    }

    /// The commit-time step of a construct walk with a late source: pulls
    /// each late child an add attached since the last pull and joins it (the
    /// selector, `after`, never runs again), until the container seals.
    /// Called by the owner with no lock held.
    func seal() -> ChildWalkSeal {
        guard let lateChild else { return .sealed }
        while true {
            // A disposed owner joins no further late child (LIFE-015).
            // Defensive check (#1410): only `_disposeAtHookBoundary` requests
            // disposal, and it cancels this walk at once: before the request
            // when it runs the cascade inline, and right after the request
            // otherwise. So `stopped` decides only inside that short window
            // on another thread, and no test can hold it open. Without the check
            // the outcome is the same: `_flipConstructedForSeal()` does not
            // flip a container whose disposal is requested, `advance()` stops
            // on `superseded()`, and `_commitStatus` drops the commit of the
            // superseded generation.
            let stopped = superseded()
            lock.lock()
            if cancelled || stopped {
                lock.unlock()
                return .abandoned
            }
            lock.unlock()
            lateChild.willSeal?()
            let late: ComponentVMBase
            let record: LateChildStarts.Record
            switch lateChild.seal() {
            case .sealed: return .sealed
            case .abandoned: return .abandoned
            case .late(let child, let start):
                late = child
                record = start
            }
            let fresh = LifecycleDeferral(resume: resume)
            lock.lock()
            if cancelled {
                lock.unlock()
                return .abandoned
            }
            joined.insert(ObjectIdentifier(late))
            lateRecords[ObjectIdentifier(late)] = record
            // The finished walk dropped its children; join this one next.
            children = [late]
            index = 0
            currentDeferral = fresh
            lock.unlock()
            do {
                // A walk stopped by disposal never settles `fresh`.
                // Defensive check (#1410): `superseded()` is true here only
                // when a disposal landed during this pull, and that disposal
                // also cancels this walk, so `fresh` never settles. Then
                // `.pending(fresh)` publishes nothing, and `.abandoned`
                // reaches `_commitStatus`, which drops the commit of the
                // superseded generation. The outcome is the same either way,
                // so no test can observe this check.
                if try advance() { return superseded() ? .abandoned : .pending(fresh) }
            } catch {
                release()
                endLate()
                return .failed
            }
        }
    }

    private func advance() throws -> Bool {
        while true {
            // A disposed owner starts no further child and no `after` (LIFE-015).
            let stopped = superseded()
            lock.lock()
            guard !cancelled, !stopped else {
                lock.unlock()
                return true
            }
            if index >= children.count, let lateChild {
                // Pull a late child outside `lock`: the source takes the
                // container's membership gate.
                lock.unlock()
                guard let (late, record) = lateChild.next() else {
                    lock.lock()
                    if cancelled {
                        lock.unlock()
                        return true
                    }
                    let after = self.after
                    self.after = nil
                    children = []
                    lock.unlock()
                    try after?()
                    return false
                }
                lock.lock()
                if !cancelled {
                    joined.insert(ObjectIdentifier(late))
                    lateRecords[ObjectIdentifier(late)] = record
                    children.append(late)
                }
                lock.unlock()
                continue
            }
            guard index < children.count else {
                let after = self.after
                self.after = nil
                children = []
                lock.unlock()
                try after?()
                return false
            }
            let child = children[index]
            lock.unlock()

            // A child that left the container is skipped: it neither starts
            // nor joins, and it does not change the container (ADR-0186).
            if !counts(child) {
                lock.lock()
                index += 1
                lock.unlock()
                continue
            }

            // A late child is never started here: wait until its add's start
            // attempt is done, then join the child (spec/06 §5.1).
            if let record = lateRecords[ObjectIdentifier(child)], !record.isDone {
                lateChild?.starts.probe(child, .walkWaitingOnAdd)
                lock.lock()
                if cancelled {
                    lock.unlock()
                    return true
                }
                // Register under `lock` so an add finishing on another thread
                // observes `waitingStart` before it resumes the walk.
                if record.whenDone({ [self] in self.startAttempted(child) }) {
                    waitingStart = child
                    lock.unlock()
                    return true
                }
                lock.unlock()
            }

            let status = child.status
            // A Disposed child does not count: skip it, and call no lifecycle
            // operation on it (spec/02 §6, ADR-0189).
            if Self.isDisposed(child) {
                lock.lock()
                index += 1
                lock.unlock()
                continue
            }
            // Claim the child before the walk starts or joins it, so a walk
            // that would wait on itself throws instead (ADR-0255). A walk that
            // was cancelled meanwhile does not keep a claim.
            try claim(child)
            lock.lock()
            let abandoned = cancelled
            lock.unlock()
            if abandoned {
                release()
                return true
            }
            if status != target && status != transient
                && !joined.contains(ObjectIdentifier(child))
            {
                beforeStart(child)
                do {
                    if target == .constructed {
                        try child.construct()
                    } else {
                        try child.destruct()
                    }
                } catch let error as StatusTransitionError {
                    // Another thread started the same transition after the
                    // status read: join it instead (ADR-0218 rule 6).
                    guard child._isInTransition(transient) || child.status == target else {
                        throw error
                    }
                }
            }
            // A child container whose state is already flipped but whose
            // commit is still in flight is waited for like a transient one.
            if child._isInTransition(transient) {
                lock.lock()
                if cancelled {
                    lock.unlock()
                    return true
                }
                // Register under `lock` so a settle racing in from another
                // thread observes `waiting` before it resumes the walk.
                if let id = child._awaitSettle(
                    from: transient,
                    { [self] in
                        self.childSettled(child)
                    })
                {
                    waiting = (child, id)
                    lock.unlock()
                    return true
                }
                lock.unlock()
            }
            // The child settled: the walk no longer waits on it (ADR-0255).
            release()
            guard child.status == target || Self.isDisposed(child) || !counts(child) else {
                throw ChildTransitionError(
                    childName: child.name,
                    reason: "did not reach \(target)"
                )
            }
            lock.lock()
            index += 1
            lock.unlock()
        }
    }

    /// Whether `child` still counts for this walk: it is a member of the
    /// container, or the walk has no membership predicate.
    private func counts(_ child: ComponentVMBase) -> Bool {
        membership?.contains(child) ?? true
    }

    /// Whether the walk treats `child` as Disposed: its status is Disposed, or
    /// its disposal is committed (a forwarding decorator answers for the VM
    /// it wraps). Swift commits a disposal under `lifecycleLock` but can apply
    /// the queued `.disposed` status later, while another thread drains the
    /// child's lifecycle publications. During the inline dispose cascade
    /// neither holds, so the walk does not skip the child, and a walk call on
    /// it fails under LIFE-021, as in the other flavors.
    private static func isDisposed(_ child: ComponentVMBase) -> Bool {
        child.status == .disposed || child._ownershipIdentity._isDisposalRequested()
    }

    /// A late child's add finished its start attempt: resume the walk on the
    /// owner's foreground, where it joins that child (ADR-0218 rule 3).
    private func startAttempted(_ child: ComponentVMBase) {
        lock.lock()
        guard !cancelled, let waitingStart, waitingStart === child else {
            lock.unlock()
            return
        }
        self.waitingStart = nil
        lock.unlock()
        resume { [self] in
            guard !self.isCancelled else { return }
            self.continueWalk()
        }
    }

    private func childSettled(_ child: ComponentVMBase) {
        lock.lock()
        guard !cancelled, let waiting, waiting.child === child else {
            lock.unlock()
            return
        }
        self.waiting = nil
        lock.unlock()
        // The walk no longer waits on this child (ADR-0255).
        release()
        // The child rolled back: roll the parent back, unless it left the
        // container meanwhile (ADR-0186). A child that reached Disposed during
        // the wait ends the wait as a success (ADR-0189).
        let reached = child.status == target || Self.isDisposed(child) || !counts(child)
        // The rest of the walk, its rollback included, runs on the owner's
        // foreground (ADR-0218 rule 3).
        resume { [self] in
            guard !self.isCancelled else { return }
            guard reached else {
                self.settle(false)
                return
            }
            self.lock.lock()
            self.index += 1
            self.lock.unlock()
            self.continueWalk()
        }
    }

    private var isCancelled: Bool { lock.withLock { cancelled } }

    /// Continues a walk that waited, and settles it when it ends.
    private func continueWalk() {
        do {
            if try advance() { return }
            settle(true)
        } catch {
            // A deferred failure has no caller to rethrow to: roll back.
            release()
            settle(false)
        }
    }
}
