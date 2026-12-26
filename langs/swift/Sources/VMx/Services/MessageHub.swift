//
// MessageHub — Combine-backed pub/sub stream for hub envelopes.
//
// See spec/03-messages.md for the hub contract (HUB-001..HUB-013).
//
// HUB-007: a subscriber whose handler fails must not break other
// subscribers or stop the hub. There are two failure shapes in Swift:
//
//   1. A handler that throws a *catchable* Swift `Error`. A plain Combine
//      `.sink(receiveValue:)` closure is non-throwing, so the raw `messages`
//      publisher cannot express this — but `subscribe(_:)` below accepts a
//      throwing handler and isolates it: the thrown error is caught inside
//      that subscriber's own sink, so delivery to every *other* subscriber
//      proceeds unaffected. This is the structural match to the C# / Python /
//      TS per-subscriber try/catch isolation contract.
//   2. A handler that *traps* (force-unwrap nil, `precondition`, array OOB).
//      Traps are uncatchable in Swift (as segfaults are in the other
//      flavors), so they remain a process kill — by convention Swift
//      subscribers guard their own preconditions. Documented divergence.
//
import Combine
import Foundation

/// Pub/sub hub protocol. Mirrors `IMessageHub` in the C# / Python / TS
/// flavors. Publishes a stream of `Message`-conforming envelopes.
public protocol MessageHubProtocol: AnyObject {
    /// Hot publisher of hub envelopes. Subscribers see only messages
    /// posted *after* they subscribe (per HUB-002).
    var messages: AnyPublisher<any Message, Never> { get }

    /// Broadcast `message` to current subscribers.
    func send(_ message: any Message)
}

/// Additive capability for hubs that support lossless message transactions.
/// Keeping this separate preserves source compatibility for custom
/// `MessageHubProtocol` implementations.
public protocol TransactionalMessageHubProtocol: MessageHubProtocol {
    /// Execute a synchronous transaction and defer messages until its
    /// outermost scope exits.
    func batch(_ transaction: () throws -> Void) throws
}

/// A hub that routes one sender's messages through a sender-keyed route
/// (spec/03 §3.7) instead of filtering the whole stream. Only `MessageHub`
/// conforms, so `MessageHubProtocol` gains no requirement and custom hubs keep
/// the filtering fallback of `messages(from:)`.
internal protocol SenderRoutedMessageHub: AnyObject {
    /// The messages whose sender is `identity`, already canonical (ADR-0233).
    func routedMessages(from identity: AnyObject) -> AnyPublisher<any Message, Never>
}

/// Development-only overflow diagnostic for a suspected publish cycle.
public struct MessageHubOverflowError: Error, CustomStringConvertible {
    public let limit: Int
    public let messageTypes: [String]

    public var description: String {
        "MessageHub drain exceeded \(limit) messages; possible publish cycle involving: "
            + messageTypes.joined(separator: ", ")
    }
}

extension MessageHubOverflowError: LocalizedError {
    public var errorDescription: String? { description }
}

/// One sender's entry in the sender-keyed route. `identity` keeps the sender
/// alive while the entry exists, so its `ObjectIdentifier` key cannot be reused.
private final class SenderRoute {
    let identity: AnyObject
    /// Each message with the number of the delivery that carries it, so a
    /// keyed subscription skips the delivery it joined during (§3.7 rule 4).
    let subject = PassthroughSubject<(UInt64, any Message), Never>()
    var subscriptions = 0

    init(identity: AnyObject) {
        self.identity = identity
    }
}

/// One keyed subscription's claim on its sender's entry. The first of
/// completion and cancellation releases the claim; the other does nothing.
private final class SenderRouteLease {
    var isHeld = true
}

extension MessageHubProtocol {
    /// Subscribe with a throwing-capable handler. A handler that throws a
    /// (catchable) Swift `Error` is *isolated* — its error is swallowed here
    /// so it cannot break delivery to the other subscribers (HUB-007). This is
    /// the Swift expression of the per-subscriber try/catch isolation the
    /// C# / Python / TS hubs apply around every delivery.
    ///
    /// Prefer this over hand-rolling `messages.sink` when the handler can
    /// throw. (A handler that *traps* rather than throws still terminates the
    /// process — traps are uncatchable in Swift, see the file header.)
    ///
    /// Returns an `AnyCancellable`; retain it for as long as the subscription
    /// should live, or cancel it to unsubscribe.
    public func subscribe(
        _ handler: @escaping (any Message) throws -> Void
    ) -> AnyCancellable {
        messages.sink { message in
            do {
                try handler(message)
            } catch {
                // HUB-007: isolate the throwing subscriber. Swallowing here
                // keeps the failure local — the upstream subject and every
                // other subscriber are unaffected.
            }
        }
    }

    /// The messages that `sender` publishes on this hub, in hub order. Each
    /// subscriber receives each of them once (spec/03 §7, §3.7). The sender is
    /// resolved to its canonical ownership identity (ADR-0233) once, when this
    /// is called.
    ///
    /// A `MessageHub` routes the messages through its sender-keyed route, so a
    /// send does not run one filter per subscribed sender. Any other hub filters
    /// `messages`. Subscribing does not replay earlier messages.
    public func messages(from sender: AnyObject) -> AnyPublisher<any Message, Never> {
        let identity = canonicalSenderIdentity(sender)
        if let routed = self as? SenderRoutedMessageHub {
            return routed.routedMessages(from: identity)
        }
        return
            messages
            .filter { $0.senderObject === identity }
            .eraseToAnyPublisher()
    }
}

/// Default Combine-backed `MessageHubProtocol`. Uses a
/// `PassthroughSubject` for hot, multicast delivery.
public final class MessageHub: TransactionalMessageHubProtocol, SenderRoutedMessageHub {
    private static let developmentDrainLimit = 10_000
    /// The default for `developmentDiagnostics`: on in a DEBUG build only.
    #if DEBUG
        private static let defaultDevelopmentDiagnostics = true
    #else
        private static let defaultDevelopmentDiagnostics = false
    #endif
    private let subject = PassthroughSubject<any Message, Never>()
    // Sender-keyed route (spec/03 §3.7). `routeLock` guards `routes`,
    // `routeCancellable`, `routesEnded`, `routedDelivery` and `routerToken`.
    // No subscriber callback runs under it, and no removed entry is released
    // under it: a deinit may send on this hub. `subject` is subscribed under it
    // only while `routesEnded` is false, so `subject` is not completing then.
    private let routeLock = NSLock()
    private var routes: [ObjectIdentifier: SenderRoute] = [:]
    private var routeCancellable: AnyCancellable?
    private var routesEnded = false
    /// The number of the delivery in progress; a keyed subscription skips the
    /// delivery it joined during (spec/03 §3.1, §3.7 rule 4).
    private var routedDelivery: UInt64 = 0
    /// The attached router's identity. A router whose token is no longer the
    /// current one delivers nothing, so one message never reaches two routers.
    private var routerToken: AnyObject?
    private let gate = NSCondition()
    private let diagnosticHandler: ((MessageHubOverflowError) -> Void)?
    /// The handler as the reactive layer reads it: a drain that a view-model on
    /// this hub started reports its overflow here (R9.6 of the registered
    /// reactive state proposal, §4.5).
    var reactiveDiagnosticHandler: ((MessageHubOverflowError) -> Void)? { diagnosticHandler }
    /// Whether a drain applies the development drain bound (spec/03 §3.3).
    /// The reactive layer reads it as the switch of a view-model on this hub
    /// (R19.11, `ComponentVMBase.developmentDiagnostics`).
    let developmentDiagnostics: Bool
    private var pending: [any Message] = []
    private var pendingHead = 0
    private var disposed = false
    private var drainerThread: UInt64?
    private var batchOwnerThread: UInt64?
    private var batchDepth = 0
    private var borrowedBatchDepth = 0
    private var borrowedBatchOwners: [UInt64: Int] = [:]
    private var completionRequested = false
    private var completionStarted = false
    // Wait edges registered on this hub since the last release; guarded by `gate`.
    private var registeredWaits = 0
    #if DEBUG
        // Test-only synchronization seam: tests install a non-blocking callback to
        // observe the exact point at which a foreign-owner wait edge is registered.
        internal var onWaitRegisteredForTesting: (() -> Void)?
        // Test-only seam: runs on a woken `send` waiter once no foreign owner
        // remains, before the waiter ends its own edge. Called under `gate`.
        internal var onWaitEndedForTesting: (() -> Void)?

        /// Test-only seam: the number of open borrowed batch scopes on this hub.
        internal var borrowedScopeDepthForTesting: Int {
            return gate.withLock {
                return borrowedBatchDepth
            }
        }
    #endif

    public init() {
        self.diagnosticHandler = nil
        self.developmentDiagnostics = Self.defaultDevelopmentDiagnostics
    }

    public init(diagnosticHandler: @escaping (MessageHubOverflowError) -> Void) {
        self.diagnosticHandler = diagnosticHandler
        self.developmentDiagnostics = Self.defaultDevelopmentDiagnostics
    }

    /// Creates a hub that applies the development drain bound when
    /// `developmentDiagnostics` is true, in any build (spec/03 §3.3). With no
    /// `diagnosticHandler`, an overflow calls `preconditionFailure`, which traps
    /// in every build, so an explicit opt-in is never silent.
    public init(
        developmentDiagnostics: Bool,
        diagnosticHandler: ((MessageHubOverflowError) -> Void)? = nil
    ) {
        self.diagnosticHandler = diagnosticHandler
        self.developmentDiagnostics = developmentDiagnostics
    }

    public var messages: AnyPublisher<any Message, Never> {
        subject.eraseToAnyPublisher()
    }

    public func send(_ message: any Message) {
        let caller = ThreadWaitGraph.currentThread
        var shouldDrain = false
        gate.lock()
        // A borrower's own send enqueues for the drain at its borrowed scope's
        // exit and does not wait (spec/03 §4.2 rule 3).
        while !disposed, borrowedBatchOwners[caller] == nil, let owner = foreignOwner(for: caller) {
            if !registerWaitLocked(caller: caller, owner: owner) {
                // The target owner already waits (possibly transitively) on this
                // caller. Enqueue and return so that owner can finish its drain.
                break
            }
            #if DEBUG
                onWaitRegisteredForTesting?()
            #endif
            gate.wait()
            #if DEBUG
                if let hook = onWaitEndedForTesting, foreignOwner(for: caller) == nil { hook() }
            #endif
            ThreadWaitGraph.shared.endWait(caller: caller)
        }
        guard !disposed else {
            gate.unlock()
            return
        }
        pending.append(message)
        if batchOwnerThread == nil && borrowedBatchDepth == 0 && drainerThread == nil {
            drainerThread = caller
            shouldDrain = true
        }
        gate.unlock()

        if shouldDrain {
            drain()
        }
    }

    public func batch(_ transaction: () throws -> Void) throws {
        let caller = ThreadWaitGraph.currentThread
        var entered = false
        var borrowed = false
        gate.lock()
        // On a disposed hub a borrower's body runs with no new scope, as in
        // C#, Python and Rust (#1230).
        if !disposed, borrowedBatchOwners[caller] != nil {
            borrowedBatchDepth += 1
            borrowedBatchOwners[caller, default: 0] += 1
            borrowed = true
        } else {
            while !disposed, let owner = foreignOwner(for: caller) {
                if !registerWaitLocked(caller: caller, owner: owner) {
                    borrowedBatchDepth += 1
                    borrowedBatchOwners[caller, default: 0] += 1
                    borrowed = true
                    break
                }
                gate.wait()
                ThreadWaitGraph.shared.endWait(caller: caller)
            }
        }
        if !disposed && !borrowed {
            batchOwnerThread = caller
            batchDepth += 1
            entered = true
        }
        gate.unlock()

        var transactionError: Error?
        do {
            try transaction()
        } catch {
            transactionError = error
        }

        var shouldDrain = false
        var shouldComplete = false
        if borrowed {
            gate.lock()
            borrowedBatchDepth -= 1
            var leftBorrow = false
            if let ownerDepth = borrowedBatchOwners[caller], ownerDepth > 1 {
                borrowedBatchOwners[caller] = ownerDepth - 1
            } else {
                borrowedBatchOwners.removeValue(forKey: caller)
                leftBorrow = true
            }
            if borrowedBatchDepth > 0 && leftBorrow {
                // Other borrowers remain. Edges to this borrower go before the
                // waiters wake, and each waiter records its wait again
                // (spec/03 §4.2 rule 1).
                wakeWaitersLocked()
            } else if borrowedBatchDepth == 0 {
                if !disposed && pendingHead < pending.count
                    && batchOwnerThread == nil && drainerThread == nil
                {
                    drainerThread = caller
                    shouldDrain = true
                } else if disposed && completionRequested && !completionStarted
                    && batchOwnerThread == nil && drainerThread == nil
                {
                    completionStarted = true
                    shouldComplete = true
                }
                wakeWaitersLocked()
            }
            gate.unlock()
        } else if entered {
            gate.lock()
            batchDepth -= 1
            if batchDepth == 0 {
                batchOwnerThread = nil
                // With a borrowed scope open, the exit of the last one drains.
                if !disposed && pendingHead < pending.count && drainerThread == nil
                    && borrowedBatchDepth == 0
                {
                    drainerThread = caller
                    shouldDrain = true
                } else if disposed && completionRequested && !completionStarted
                    && borrowedBatchDepth == 0 && drainerThread == nil
                {
                    completionStarted = true
                    shouldComplete = true
                }
                wakeWaitersLocked()
            }
            gate.unlock()
        }
        if shouldDrain {
            drain()
        }
        if shouldComplete {
            completeSubject()
        }
        if let transactionError {
            throw transactionError
        }
    }

    /// Delivers the queued messages. A delivery runs untracked: an observer
    /// never records a read into the frame of the code that sent (R5.8).
    private func drain() {
        ReactiveLibrary.run(.call) { deliverQueued() }
    }

    private func deliverQueued() {
        var delivered = 0
        var messageTypes = Set<String>()

        while true {
            var shouldComplete = false
            gate.lock()
            // An empty queue never waits for a borrowed scope: the drain is
            // released below, and the last borrowed-scope exit drains what the
            // bodies enqueue (spec/03 §4.2 rule 2). With queued messages the
            // drainer waits for a borrower with an edge, and releases the drain
            // to the last borrowed-scope exit when that wait would close a
            // cycle (rule 5).
            while !disposed && borrowedBatchDepth > 0 && pendingHead < pending.count {
                let caller = ThreadWaitGraph.currentThread
                guard let owner = foreignOwner(for: caller),
                    registerWaitLocked(caller: caller, owner: owner)
                else {
                    drainerThread = nil
                    wakeWaitersLocked()
                    gate.unlock()
                    return
                }
                gate.wait()
                ThreadWaitGraph.shared.endWait(caller: caller)
            }
            if disposed || pendingHead >= pending.count {
                // Queued messages are released after `gate` unlocks: a
                // message's deinit may send on this hub (non-recursive gate).
                let released = pending
                pending.removeAll(keepingCapacity: true)
                pendingHead = 0
                drainerThread = nil
                // With a borrowed scope open, the exit of the last one
                // completes the disposal.
                if disposed && completionRequested && !completionStarted
                    && borrowedBatchDepth == 0
                {
                    completionStarted = true
                    shouldComplete = true
                }
                wakeWaitersLocked()
                gate.unlock()
                withExtendedLifetime(released) {}
                if shouldComplete {
                    completeSubject()
                }
                return
            }
            // `pending` keeps the delivered message alive until the drain ends;
            // the end-of-drain copy releases it after `gate` unlocks.
            let message = pending[pendingHead]
            pendingHead += 1
            gate.unlock()
            if developmentDiagnostics {
                messageTypes.insert(String(describing: type(of: message)))
            }
            routeLock.lock()
            routedDelivery &+= 1
            routeLock.unlock()
            subject.send(message)
            guard developmentDiagnostics else { continue }
            delivered += 1
            gate.lock()
            if delivered >= Self.developmentDrainLimit && pendingHead < pending.count && !disposed {
                for queuedMessage in pending[pendingHead...] {
                    messageTypes.insert(String(describing: type(of: queuedMessage)))
                }
                let released = pending
                pending.removeAll(keepingCapacity: true)
                pendingHead = 0
                drainerThread = nil
                wakeWaitersLocked()
                gate.unlock()
                withExtendedLifetime(released) {}
                let diagnostic = MessageHubOverflowError(
                    limit: Self.developmentDrainLimit,
                    messageTypes: messageTypes.sorted()
                )
                if let diagnosticHandler {
                    diagnosticHandler(diagnostic)
                } else {
                    preconditionFailure(diagnostic.description)
                }
                return
            }
            gate.unlock()
        }
    }

    /// Records `caller -> owner` on this hub in the shared wait graph.
    private func registerWaitLocked(caller: UInt64, owner: UInt64) -> Bool {
        guard
            ThreadWaitGraph.shared.beginWait(
                caller: caller, owner: owner, resource: ObjectIdentifier(self)
            )
        else { return false }
        registeredWaits += 1
        return true
    }

    /// Ends every wait edge on this hub, then wakes the waiters under `gate`.
    /// A waiter that still finds a foreign owner registers a new edge. With no
    /// registered wait, the shared graph is not touched.
    private func wakeWaitersLocked() {
        if registeredWaits > 0 {
            registeredWaits = 0
            ThreadWaitGraph.shared.release(resource: ObjectIdentifier(self))
        }
        gate.broadcast()
    }

    private func foreignOwner(for caller: UInt64) -> UInt64? {
        if let owner = batchOwnerThread, owner != caller { return owner }
        if let owner = drainerThread, owner != caller { return owner }
        if let owner = borrowedBatchOwners.keys.first(where: { $0 != caller }) { return owner }
        return nil
    }

    private func completeSubject() {
        let keyed = endSenderRoutes()
        subject.send(completion: .finished)
        for route in keyed {
            route.subject.send(completion: .finished)
        }
    }

    #if DEBUG
        /// Test-only seam: the number of senders with at least one keyed subscription.
        internal var keyedSenderCountForTesting: Int {
            return routeLock.withLock {
                return routes.count
            }
        }

        /// Test-only seam: whether the route is attached to `subject`.
        internal var isRouteAttachedForTesting: Bool {
            return routeLock.withLock {
                return routeCancellable != nil
            }
        }
    #endif

    func routedMessages(from identity: AnyObject) -> AnyPublisher<any Message, Never> {
        // Deferred: each subscription joins the route when it subscribes and
        // leaves it when it completes or is cancelled (spec/03 §3.7, rule 5).
        Deferred { [weak self] () -> AnyPublisher<any Message, Never> in
            guard let self else {
                return Empty<any Message, Never>(completeImmediately: true).eraseToAnyPublisher()
            }
            return self.joinSenderRoute(identity)
        }
        .eraseToAnyPublisher()
    }

    /// Adds one keyed subscription for `identity` and returns its stream. The
    /// router attaches to `subject` when the route is detached.
    private func joinSenderRoute(_ identity: AnyObject) -> AnyPublisher<any Message, Never> {
        let key = ObjectIdentifier(identity)
        let lease = SenderRouteLease()
        routeLock.lock()
        guard !routesEnded else {
            routeLock.unlock()
            return Empty<any Message, Never>(completeImmediately: true).eraseToAnyPublisher()
        }
        let route = routes[key] ?? SenderRoute(identity: identity)
        routes[key] = route
        route.subscriptions += 1
        // A subscription made during a delivery skips that delivery.
        let joinedAt = routedDelivery
        if routeCancellable == nil {
            // `routesEnded` is false, so `completeSubject` has not begun to
            // complete `subject`: the router receives no completion here.
            let token = NSObject()
            routerToken = token
            routeCancellable = subject.sink { [weak self] message in
                self?.deliverToSenderRoute(message, router: token)
            }
        }
        routeLock.unlock()
        return route.subject
            .filter { $0.0 > joinedAt }
            .map { $0.1 }
            .handleEvents(
                receiveCompletion: { [weak self] _ in self?.leaveSenderRoute(key, lease) },
                receiveCancel: { [weak self] in self?.leaveSenderRoute(key, lease) }
            ).eraseToAnyPublisher()
    }

    /// Releases one keyed subscription. Its sender's entry goes with the
    /// sender's last subscription, and the router detaches with the route's last
    /// entry. The removed entry and the router are released after `routeLock`
    /// unlocks, because releasing the sender may run its `deinit`.
    private func leaveSenderRoute(_ key: ObjectIdentifier, _ lease: SenderRouteLease) {
        var removed: SenderRoute?
        var detached: AnyCancellable?
        routeLock.lock()
        if lease.isHeld, let route = routes[key] {
            lease.isHeld = false
            route.subscriptions -= 1
            if route.subscriptions == 0 {
                removed = routes.removeValue(forKey: key)
            }
            if routes.isEmpty {
                detached = routeCancellable
                routeCancellable = nil
                routerToken = nil
            }
        }
        routeLock.unlock()
        detached?.cancel()
        withExtendedLifetime(removed) {}
    }

    /// Hands `message` to the keyed subscribers of its sender. It runs inside
    /// the delivery of `message` on `subject`; `routeLock` covers only the lookup.
    /// A router that is no longer the attached one delivers nothing, so a router
    /// still being cancelled cannot deliver a message a second time.
    private func deliverToSenderRoute(_ message: any Message, router: AnyObject) {
        let key = ObjectIdentifier(message.senderObject)
        routeLock.lock()
        guard routerToken === router else {
            routeLock.unlock()
            return
        }
        let route = routes[key]
        let delivery = routedDelivery
        routeLock.unlock()
        route?.subject.send((delivery, message))
    }

    /// Ends the route before `subject` completes. Returns the entries whose
    /// keyed subscribers still have to complete.
    private func endSenderRoutes() -> [SenderRoute] {
        routeLock.lock()
        routesEnded = true
        let ended = Array(routes.values)
        routes.removeAll()
        let detached = routeCancellable
        routeCancellable = nil
        routerToken = nil
        routeLock.unlock()
        detached?.cancel()
        return ended
    }

    /// Complete the underlying subject and stop accepting new sends.
    /// Idempotent.
    public func dispose() {
        let caller = ThreadWaitGraph.currentThread
        var shouldComplete = false
        gate.lock()
        while !disposed, let owner = foreignOwner(for: caller) {
            // A borrower records terminal intent without waiting; the exit of
            // the last borrowed scope finishes the disposal (spec/03 §4.2
            // rule 3). A wait that would close a cycle does the same for the
            // owner it would have waited for.
            if borrowedBatchOwners[caller] != nil
                || !registerWaitLocked(caller: caller, owner: owner)
            {
                // The owner already waits (possibly transitively) on this
                // caller. Mark the hub disposed and let that owner claim
                // completion when it releases its batch/drain boundary.
                disposed = true
                let released = pending
                pending.removeAll(keepingCapacity: false)
                pendingHead = 0
                completionRequested = true
                wakeWaitersLocked()
                gate.unlock()
                withExtendedLifetime(released) {}
                return
            }
            #if DEBUG
                onWaitRegisteredForTesting?()
            #endif
            gate.wait()
            ThreadWaitGraph.shared.endWait(caller: caller)
        }
        guard !disposed else {
            gate.unlock()
            return
        }
        disposed = true
        // Dropped messages are released after `gate` unlocks (see drain()).
        let released = pending
        pending.removeAll(keepingCapacity: false)
        pendingHead = 0
        if drainerThread == nil && batchOwnerThread == nil && borrowedBatchDepth == 0 {
            completionStarted = true
            shouldComplete = true
        } else {
            completionRequested = true
        }
        wakeWaitersLocked()
        gate.unlock()
        withExtendedLifetime(released) {}

        if shouldComplete {
            completeSubject()
        }
    }
}
