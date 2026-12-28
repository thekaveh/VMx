//
// Container ownership: parent links, ownership transactions and transfers (spec/06 §4, spec/07).

import Foundation

/// Minimal parent interface used by a child for selection delegation.
/// Mirrors `IParentVM` in the other flavors.
public protocol ParentVM: AnyObject {
    var supportsChildSelection: Bool { get }
    var currentChild: ComponentVMBase? { get }
    func selectChild(_ vm: ComponentVMBase)
    func deselectChild(_ vm: ComponentVMBase)
}

/// A parent that reacts when a child publishes Disposed from its own
/// `dispose()`. `CompositeVM` clears `current` for it (spec/06 §4.3 rule 9,
/// ADR-0189).
protocol ChildDisposalObserver: AnyObject {
    func childDisposed(_ vm: ComponentVMBase)
}

/// Typed failure for exclusive container ownership operations.
public enum ContainerOwnershipError: Error {
    case duplicate
    case cycle
    case inconsistentParent
    case attachmentFailed(Error)
}

extension ContainerOwnershipError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .duplicate:
            return "The child identity is already in the container, or it appears twice "
                + "in the candidates."
        case .cycle:
            return "The operation would create a parent cycle."
        case .inconsistentParent:
            return "The child's parent link is inconsistent: it already has another parent, "
                + "or its recorded parent does not hold it."
        case .attachmentFailed(let inner):
            let message = (inner as? LocalizedError)?.errorDescription ?? String(describing: inner)
            return "Child attachment failed: \(message)"
        }
    }
}

/// Thrown when a lifecycle operation fails and its compensation also fails, so
/// the exact rollback cannot finish (spec/06 §4.2, ADR-0218). A failed add,
/// insert, index replacement or population carries it as the inner error of
/// `ContainerOwnershipError.attachmentFailed`. A token-paged load or refresh
/// with auto-construct throws it directly (ADR-0261). It keeps both failures.
public struct ContainerRollbackError: Error, CustomStringConvertible {
    /// The failure that started the rollback.
    public let originalError: Error
    /// The first failure of the lifecycle compensation.
    public let compensationError: Error

    public var description: String {
        "lifecycle operation failed: \(originalError); "
            + "lifecycle compensation also failed: \(compensationError)"
    }
}

extension ContainerRollbackError: LocalizedError {
    public var errorDescription: String? { description }
}

/// Internal ownership surface kept separate from public selection delegation.
protocol OwnershipParentVM: AnyObject {
    var ownershipOwner: ComponentVMBase { get }
    var ownershipOwnerParent: OwnershipParentVM? { get }
    func containsIdentity(_ vm: ComponentVMBase) -> Bool
    func detachForTransfer(_ vm: ComponentVMBase) throws -> ParentTransfer
}

/// Transaction-aware ownership surface used by containers that can stage
/// several children from the same old parent as one atomic population.
protocol TransactionalOwnershipParentVM: OwnershipParentVM {
    func detachForTransfer(
        _ vm: ComponentVMBase,
        transaction: ContainerOwnershipTransaction
    ) throws -> ParentTransfer
}

final class ContainerOwnershipTransaction {}

/// One-shot staged removal from an old parent.
final class ParentTransfer {
    private let commitAction: () -> Void
    private let rollbackAction: () -> Void
    private var finished = false

    init(commit: @escaping () -> Void, rollback: @escaping () -> Void) {
        commitAction = commit
        rollbackAction = rollback
    }

    func commit() {
        precondition(!finished, "parent transfer is already finished")
        finished = true
        commitAction()
    }

    func rollback() {
        precondition(!finished, "parent transfer is already finished")
        finished = true
        rollbackAction()
    }
}

private let ownershipTransactionCoordinator = NSRecursiveLock()

/// Takes `identity`'s ownership gate without blocking. The first hold of the
/// calling thread records it as the gate's holder in `ThreadWaitGraph`, so a
/// thread that waits for the gate can see the cycle (spec/03 §4.1, #1154).
private func tryHoldOwnershipGate(_ identity: ComponentVMBase) -> Bool {
    guard identity.ownershipGate.try() else { return false }
    identity.ownershipGateHolds += 1
    if identity.ownershipGateHolds == 1 {
        ThreadWaitGraph.shared.acquire(
            resource: ObjectIdentifier(identity.ownershipGate),
            thread: ThreadWaitGraph.currentThread
        )
    }
    return true
}

/// Releases one hold of `identity`'s ownership gate. The last hold removes the
/// holder from `ThreadWaitGraph` before the gate unlocks (release before wake).
private func releaseOwnershipGate(_ identity: ComponentVMBase) {
    identity.ownershipGateHolds -= 1
    if identity.ownershipGateHolds == 0 {
        ThreadWaitGraph.shared.releaseHolder(resource: ObjectIdentifier(identity.ownershipGate))
    }
    identity.ownershipGate.unlock()
}

private func acquireOwnershipIdentities(_ children: [ComponentVMBase]) throws -> [ComponentVMBase] {
    var seen = Set<ObjectIdentifier>()
    let identities = children.compactMap { child -> ComponentVMBase? in
        let identity = child._ownershipIdentity
        return seen.insert(ObjectIdentifier(identity)).inserted ? identity : nil
    }
    while true {
        var acquired: [ComponentVMBase] = []
        var blocked: ComponentVMBase?
        ownershipTransactionCoordinator.lock()
        for identity in identities {
            if tryHoldOwnershipGate(identity) {
                acquired.append(identity)
            } else {
                blocked = identity
                break
            }
        }
        guard let blocked else {
            ownershipTransactionCoordinator.unlock()
            return identities
        }
        for identity in acquired.reversed() { releaseOwnershipGate(identity) }
        ownershipTransactionCoordinator.unlock()

        // Never retain the coordinator or another child while waiting. A wait
        // that would close a wait-for cycle fails before any mutation: the
        // gate's holder already waits, directly or through other threads, for
        // this one (spec/03 §4.1). Once this blocker moves, retry the complete
        // identity set atomically.
        let caller = ThreadWaitGraph.currentThread
        guard
            ThreadWaitGraph.shared.beginResourceWait(
                caller: caller,
                resource: ObjectIdentifier(blocked.ownershipGate)
            )
        else {
            throw ContainerOwnershipTransactionError()
        }
        blocked.ownershipGate.lock()
        // End the edge while this thread holds the gate, so no later holder
        // inherits it.
        ThreadWaitGraph.shared.endWait(caller: caller)
        blocked.ownershipGate.unlock()
    }
}

func withOwnershipReservationBatch<T>(
    _ children: [ComponentVMBase],
    _ body: () throws -> T
) throws -> T {
    let identities = try acquireOwnershipIdentities(children)
    defer {
        for identity in identities.reversed() { releaseOwnershipGate(identity) }
    }
    return try body()
}

func withExclusiveOwnershipReservationBatch<T>(
    _ children: [ComponentVMBase],
    _ body: () throws -> T
) throws -> T {
    let identities = try acquireOwnershipIdentities(children)
    guard !identities.contains(where: { $0.ownershipInProgress }) else {
        for identity in identities.reversed() { releaseOwnershipGate(identity) }
        throw ContainerOwnershipTransactionError()
    }
    for identity in identities { identity.ownershipInProgress = true }
    defer {
        for identity in identities { identity.ownershipInProgress = false }
        for identity in identities.reversed() { releaseOwnershipGate(identity) }
    }
    return try body()
}

/// True while an ownership transaction holds `child`'s identity. Never
/// waits: a gate that another thread holds counts as in progress.
func isOwnershipTransactionInProgress(_ child: ComponentVMBase) -> Bool {
    let identity = child._ownershipIdentity
    guard tryHoldOwnershipGate(identity) else { return true }
    defer { releaseOwnershipGate(identity) }
    return identity.ownershipInProgress
}

/// Whether `vm` has a parent or a member owner, or an ownership transaction
/// holds it.
func hasOwner(_ vm: ComponentVMBase) -> Bool {
    vm._transferOwnershipParent != nil || vm._ownershipIdentity._memberOwner != nil
        || isOwnershipTransactionInProgress(vm)
}

/// Ends the life of a child that a library operation removed from its
/// container: destructs it when it is Constructed, and then disposes it. A
/// child that has an owner again is skipped (spec/06 §4.5 rule 9 and §10
/// rule 4). `failure` keeps the first failure.
func retire(_ child: ComponentVMBase, _ failure: inout Error?) {
    if hasOwner(child) { return }
    if child.status == .constructed {
        do { try child.destruct() } catch { failure = failure ?? error }
    }
    child.dispose()
}

func beginParentTransfer(
    _ child: ComponentVMBase,
    to destination: OwnershipParentVM,
    transaction: ContainerOwnershipTransaction
) throws -> ParentTransfer {
    let identity = child._ownershipIdentity
    _ = try acquireOwnershipIdentities([identity])
    guard !identity.ownershipInProgress else {
        releaseOwnershipGate(identity)
        throw ContainerOwnershipTransactionError()
    }
    identity.ownershipInProgress = true

    let staged: ParentTransfer?
    do {
        guard !destination.containsIdentity(child) else {
            throw ContainerOwnershipError.duplicate
        }
        // R11.3: a container refuses a view-model that has an owner, before
        // it changes anything. `member(_:)` writes the link under this gate.
        guard identity._memberOwner == nil else {
            throw ContainerOwnershipError.inconsistentParent
        }

        // The owner walk of registration (R11.3, spec/02 §7.1 rule 1) also refuses a
        // cycle through a member owner or a hierarchical parent (LIFE-027, ADR-0510).
        guard !destination.ownershipOwner._ownershipIdentity._wouldCloseOwnerCycle(identity) else {
            throw ContainerOwnershipError.cycle
        }

        if let parent = child._transferOwnershipParent as? TransactionalOwnershipParentVM {
            staged = try parent.detachForTransfer(child, transaction: transaction)
        } else {
            staged = try child._transferOwnershipParent?.detachForTransfer(child)
        }
    } catch {
        identity.ownershipInProgress = false
        releaseOwnershipGate(identity)
        throw error
    }

    func finish(commit: Bool) {
        defer {
            identity.ownershipInProgress = false
            releaseOwnershipGate(identity)
        }
        if commit { staged?.commit() } else { staged?.rollback() }
    }
    return ParentTransfer(commit: { finish(commit: true) }, rollback: { finish(commit: false) })
}

private struct ContainerOwnershipTransactionError: Error {}

/// Records, under `container`'s gate, that a disposal waits for `owner`'s open
/// membership transaction (ADR-0122, ADR-0153). Returns `false`, and records
/// nothing, when `owner` already waits for the caller, directly or through
/// others, including through a hub drain (#551, #703). A membership change
/// never waits: it fails at once (ADR-0187).
func beginMembershipWait(owner: UInt64, container: AnyObject) -> Bool {
    ThreadWaitGraph.shared.beginWait(
        caller: ThreadWaitGraph.currentThread,
        owner: owner,
        resource: ObjectIdentifier(container)
    )
}

/// Waits for a transaction recorded by `beginMembershipWait` to end.
func awaitMembershipTransaction(_ completion: DispatchGroup) {
    completion.wait()
    #if DEBUG
        ThreadWaitGraph.shared.onMembershipWaitWokeForTesting?()
    #endif
    ThreadWaitGraph.shared.endWait(caller: ThreadWaitGraph.currentThread)
}

/// Ends every membership wait on `container`. The transaction owner calls it
/// under the container's gate, before it wakes the waiters.
func releaseMembershipWaiters(of container: AnyObject) {
    ThreadWaitGraph.shared.release(resource: ObjectIdentifier(container))
}
