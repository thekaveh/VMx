//
// KeyedDriver — the keyed driver of an `AsyncResourceVM` (phase 7,
// internal): a constructed-kind reaction of the resource's owner that starts,
// supersedes and cancels the resource's loads by the key and the enable that
// it evaluates (ADR-0238). `keyedResource` and `followKey` install it
// (ReactiveKeyed.swift).
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3: R12.1
// (a constructed-kind reaction), R12.9 (its start is a drain entry), R14.3 to
// R14.7 and R17.1. Swift keys are `Equatable` and compare with `==` (§4.5),
// and `key()` and `enabled()` cannot throw, so the throwing cases of R14.1,
// R14.3 and R14.4 rule 6 have no Swift case. A selection whose frame a write
// or a cycle failed (R16.7, R16.8) changes nothing, as a reaction's select
// that fails delivers nothing (R16.5): the driver keeps its key and its
// enable, and applies no rule.
//
// Threads: the driver runs on the thread that holds the drain. Its stop, and
// an intent of the resource, can run on another thread, so the driver's marks
// are under the graph lock. `key()`, `enabled()` and the key comparison run
// outside it.
//
import Foundation

/// The options of a keyed driver (R14.4, R14.6, §4.5).
struct KeyedDriverOptions {
    /// Rule 1: a resource that never started a load loads at the enable.
    var autoLoad = false
    /// Rule 3: a disable cancels a load in flight.
    var cancelWhenDisabled = true
    /// R14.6: rule 1 retries an Error.
    var retryOnEnable = true
    /// R14.6: a first load that rule 3 cancels is marked outdated.
    var resumeCancelledFirstLoad = true
}

/// The body of a keyed driver's reaction (R14.3, R14.4). It evaluates
/// `enabled()` and `key()` in the reaction's evaluation frame and applies the
/// rules after the frame closes, untracked.
final class KeyedDriver<Value, Key: Equatable>: ReactiveReactionBody {
    private let resource: AsyncResourceVM<Value>
    private let key: () -> Key
    private let enabled: (() -> Bool)?
    private let options: KeyedDriverOptions
    /// The Loading-entry handler on the resource, from the installation to
    /// the driver's end.
    private var loadingHandler: AsyncResourceLoadingHandler?

    /// The marks of R14.3, under the graph lock.
    private var marks: Marks

    private struct Marks {
        /// The resource entered Loading at least once, or it was not Idle at
        /// the installation (R14.3); R14.6 can clear it.
        var startedBefore: Bool
        /// The key of the last load that entered Loading; `nil` while unset,
        /// which differs from every key (R14.3).
        var startedKey: Key?
        /// Set when rule 3 cancels a load in flight; every Loading entry
        /// clears it (R14.3).
        var outdated = false
        /// The last Loading entry came while `startedBefore` was false: the
        /// load in flight is a first load (R14.6).
        var firstLoadInFlight = false
        /// The effective enable E (R14.3): the driver is active and
        /// `enabled()` returned true. `key()` returns a key at every
        /// evaluation.
        var isEffective = false
    }

    init(
        resource: AsyncResourceVM<Value>, key: @escaping () -> Key,
        enabled: (() -> Bool)?, options: KeyedDriverOptions
    ) {
        self.resource = resource
        self.key = key
        self.enabled = enabled
        self.options = options
        let status = ReactiveTracking.untracked { resource.state.status }
        marks = Marks(startedBefore: status != .idle)
    }

    /// R17.1: the reaction holds the driver as its body, and drops it at the
    /// graph release or the handle's removal, after the stop; an owner that
    /// ends without a disposal drops it too. Nothing else holds the driver
    /// strongly, so it ends then, with `key` and `enabled`, and its
    /// Loading-entry handler leaves the resource.
    deinit {
        if let loadingHandler { resource.removeLoadingHandler(loadingHandler) }
    }

    /// Registers the driver as a constructed-kind reaction of `owner`, in the
    /// registration scope of R12.10, and returns its handle. The
    /// Loading-entry handler is added first, so a load that the driver's
    /// start makes is seen. With the switch off or after the owner's disposal
    /// started, nothing is installed and the handle is inert (R12.2); the
    /// caller then drops the driver.
    func install(on owner: ComponentVMBase, _ what: String) -> ReactionHandle {
        guard Reactive.nativeTracking else { return ReactionHandle(nil) }
        loadingHandler = resource.addLoadingHandler { [weak self] in self?.loadingEntered() }
        return owner._registerReaction(what, kind: "keyedDriver", alive: false) { self }
    }

    /// R14.3: an entry into Loading, whoever started the load, sets
    /// `startedBefore`, clears `outdated` and takes `key()`, read untracked,
    /// as `startedKey`.
    private func loadingEntered() {
        change { marks in
            marks.firstLoadInFlight = !marks.startedBefore
            marks.startedBefore = true
            marks.outdated = false
        }
        let entered = ReactiveTracking.untracked(key)
        change { $0.startedKey = entered }
    }

    /// R14.1, R14.3: the loader of a keyed resource reports the exact key of
    /// the load that starts, after that load's Loading entry.
    func noteLoadKey(_ startKey: Key) {
        change { marks in
            marks.startedBefore = true
            marks.outdated = false
            marks.startedKey = startKey
        }
    }

    /// Changes the marks and returns those before. A replaced key is released
    /// after the lock.
    @discardableResult
    private func change(_ body: (inout Marks) -> Void) -> Marks {
        ReactiveGraph.shared.withLock { _ in
            defer { body(&marks) }
            return marks
        }
    }

    private var current: Marks { ReactiveGraph.shared.withLock { _ in marks } }

    // ── The reaction (R12.1, R14.4) ─────────────────────────────────────

    /// The start (rule 1 when E is true) or a run (rules 1 to 4).
    func run(_ reaction: ReactiveReaction, first: Bool) {
        guard let selection = select(reaction) else { return }
        // A driver that another thread stopped meanwhile applies no rule.
        let before = ReactiveGraph.shared.withLock { _ -> Marks? in
            guard reaction.life.isStarted else { return nil }
            defer { marks.isEffective = selection.enabled }
            return marks
        }
        guard let before else { return }
        let wasEffective = before.isEffective
        ReactiveTracking.untracked {
            if selection.enabled && !wasEffective {
                enable(selection.key)
            } else if selection.enabled {
                // Rule 2: the latest start wins (spec 23 §6).
                if before.startedBefore && selection.key != before.startedKey { startLoad() }
            } else if wasEffective {
                disable()
            }
            // Rule 4: a key change while E is false is not remembered.
        }
    }

    /// Rule 3 at the driver's stop (R13.2 step 3, R13.3 step 2, R12.10).
    func takeCleanup(_ released: inout [Any]) -> (() -> Void)? {
        guard marks.isEffective else { return nil }
        marks.isEffective = false
        return disable
    }

    /// `enabled()` and `key()` in the driver's evaluation frame (R14.3), or
    /// `nil` when a write or a cycle failed the frame.
    private func select(_ reaction: ReactiveReaction) -> (enabled: Bool, key: Key)? {
        let (selection, failure) = ReactiveTracking.run(.frame(reaction), evaluation: true) {
            (enabled: enabled?() ?? true, key: key())
        }
        ReactiveLibrary.commitDeferredNatives()
        return failure == nil ? selection : nil
    }

    /// Rule 1: a resource that never started a load loads only with
    /// `autoLoad`; otherwise the driver loads when `outdated` is set, when
    /// the key differs from `startedKey`, or in Error unless `retryOnEnable`
    /// is false (R14.6).
    private func enable(_ key: Key) {
        let marks = current
        guard marks.startedBefore else {
            if options.autoLoad { startLoad() }
            return
        }
        let retry = options.retryOnEnable && resource.state.status == .error
        if marks.outdated || key != marks.startedKey || retry { startLoad() }
    }

    /// Rule 3: a load in flight is cancelled, and `outdated` is set. With
    /// `resumeCancelledFirstLoad` false, a cancelled first load sets no mark
    /// and the resource counts as one that never started a load (R14.6). The
    /// marks are set before the cancel, so a load that enters Loading while
    /// the cancel publishes clears them (R14.3).
    private func disable() {
        guard options.cancelWhenDisabled, resource.state.status == .loading else { return }
        change { marks in
            if marks.firstLoadInFlight && !options.resumeCancelledFirstLoad {
                marks.startedBefore = false
            } else {
                marks.outdated = true
            }
        }
        resource.cancel()
    }

    /// Rule 5: `load()` from Idle and `reload()` otherwise, admitted now.
    private func startLoad() {
        change { $0.outdated = false }
        // R14.7 has no failing case in Swift: an intent cannot fail, a loader
        // failure is the Error state (chapter 23 §7), and a subscriber on a
        // library channel cannot fail (chapter 03 §3.6 rule 4). So nothing
        // reaches the commands' `errors` channels from here.
        resource.startForDriver()
    }
}
