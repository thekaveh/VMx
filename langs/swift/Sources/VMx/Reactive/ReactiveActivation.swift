//
// ReactiveActivation — activation of a view-model (R4): the steps of R4.1,
// the triggers of R4.2 (a) to (e), idempotence and the disposal window
// (R4.3), and the cascade over registered members, materialized container
// children and forwarding decorators (R3.8, R4.1 step 2). A member's
// registration with an activated owner is trigger (c) (`member(_:)`).
//
// The cascade uses an explicit stack, so neither the depth of a composite
// nesting nor of a hierarchical subtree is bounded by the call stack
// (ADR-0247 D3). Trigger (f), the hub helpers, is behind the internal switch
// of native tracking (phase 3b).
//
import Combine
import Foundation

/// A container whose cascade reads a list other than its tree-walk children:
/// a hierarchical node lists only its materialized children, because its
/// tree-walk children materialize them (R4.1 step 2, R4.2 d).
protocol ReactiveMaterializedChildren {
    var reactiveMaterializedChildren: [ComponentVMBase] { get }
}

extension Reactive {
    /// Activates `vm` (R4.2 e). Activation is idempotent and refused once the
    /// disposal started (R4.3). A forwarding decorator activates its ownership
    /// identity first, then itself (R3.8). Inside an evaluation frame the call
    /// traps (R5.7, R16.7); the activation that a getter or another trigger
    /// causes is not refused.
    static func activate(_ vm: ComponentVMBase) {
        ReactiveLibrary.trap("Reactive.activate(_:)")
        ReactiveActivation.activate(vm)
    }
}

extension ComponentVMBase {
    /// Trigger (c): activates `children`, which this container attached, when
    /// this container is activated (R4.2 c). The container calls it after the
    /// operation ended its membership transaction, and only when the
    /// operation succeeded, so a rolled-back operation activates nothing.
    func _activateAttached(_ children: [ComponentVMBase]) {
        guard !children.isEmpty, _reactiveActivated else { return }
        for child in children { ReactiveActivation.activate(child) }
    }

    /// `_activateAttached(_:)` after `result`, which it returns.
    func _activateAttached<Failure: Error>(
        _ children: [ComponentVMBase], after result: Result<Void, Failure>
    ) -> Result<Void, Failure> {
        if case .success = result { _activateAttached(children) }
        return result
    }
}

enum ReactiveActivation {
    /// Trigger (f) (R4.2 f, R4.5): `messages`, the sender route of a hub
    /// helper, activating the view-model that `sender` names at each
    /// subscription. A forwarding decorator names its innermost wrapped
    /// view-model, the canonical identity that the helper matches (ADR-0233);
    /// the cascade of R4.1 then activates the decorators that follow it. A
    /// sender that is not a view-model activates nothing. With the switch off
    /// `messages` is returned unchanged.
    static func activatingSender(
        _ messages: AnyPublisher<any Message, Never>, _ sender: AnyObject
    ) -> AnyPublisher<any Message, Never> {
        guard Reactive.nativeTracking,
            let identity = canonicalSenderIdentity(sender) as? ComponentVMBase
        else { return messages }
        return
            messages
            .handleEvents(receiveSubscription: { [weak identity] _ in
                if let identity { activate(identity) }
            })
            .eraseToAnyPublisher()
    }

    /// Activates `vm`, and first its ownership identity when it is a
    /// forwarding decorator (R3.8, R4.1). On an identity that is activated
    /// already, it activates the decorators that joined it since, so every
    /// trigger of a decorator, which reaches its identity, activates it.
    /// Activation is a library operation: its reads of container children
    /// are no dependency of a running frame (R5.7).
    static func activate(_ vm: ComponentVMBase) {
        let identity = vm._ownershipIdentity
        let roots = identity === vm ? [vm] : [identity, vm]
        guard roots.contains(where: needsActivation) else { return }
        ReactiveTracking.outsideProbe {
            ReactiveTracking.untracked {
                for root in roots { activateTree(root) }
            }
        }
    }

    /// What `begin` takes from a view-model that it activates.
    private typealias Begun = (computeds: [ReactiveDerivedNode], alive: [ReactiveReaction])

    /// One view-model being activated: its computeds, which take their
    /// baselines after its cascade, its alive reactions, which start after
    /// the baselines, and the rest of that cascade.
    private struct Level {
        let computeds: [ReactiveDerivedNode]
        let alive: [ReactiveReaction]
        let cascade: [ComponentVMBase]
        var next = 0

        init(_ begun: Begun, of vm: ComponentVMBase) {
            computeds = begun.computeds
            alive = begun.alive
            cascade = ReactiveActivation.cascade(of: vm)
        }
    }

    /// Activates `root` and its cascade depth-first, each view-model after
    /// the view-models of its cascade (R4.1 step 2). A view-model that is
    /// activated already, or whose disposal started, is skipped with its
    /// cascade.
    private static func activateTree(_ root: ComponentVMBase) {
        guard let begun = begin(root) else {
            // R3.8: the decorators that joined the activated identity since.
            for decorator in root._reactiveDecorators(pendingOnly: true) {
                activateTree(decorator)
            }
            return
        }
        var stack = [Level(begun, of: root)]
        while let top = stack.indices.last {
            if stack[top].next < stack[top].cascade.count {
                let target = stack[top].cascade[stack[top].next]
                stack[top].next += 1
                if let nested = begin(target) {
                    stack.append(Level(nested, of: target))
                }
                continue
            }
            // Step 3: the baselines in index order, each in its own evaluation
            // frame. A computed that an earlier baseline brought up to date is
            // not evaluated again; a failing baseline leaves an error node with
            // no report and no announcement (R16.3).
            let level = stack.removeLast()
            // R4.1: activation runs untracked and as one evaluation frame, and
            // announces nothing, raises no command and calls no handler. The
            // other steps read no node and run no user code, so only the
            // baselines enter the frame, and only they need the drain.
            if !level.computeds.isEmpty { takeBaselines(level.computeds) }
            // Step 4: the alive reactions that have not started start, in
            // index order (R12.5). An alive reaction has no immediate run, and
            // its select runs in an evaluation frame of its own. A start is a
            // drain entry that may drain the queue after it (R12.9), so it
            // runs outside the activation's frame.
            for reaction in level.alive { reaction.start() }
            // Step 5, the development probe of the unpublished getters, has no
            // Swift case: Swift has no runtime list of getters (R19.2).
        }
    }

    /// Takes the baselines of `nodes` on the thread that holds the drain
    /// (R18.1), which does it later when the wait for it was refused (R18.2).
    /// A commit in between changes what the nodes were when the activation
    /// returned, so each node is then announced once.
    private static func takeBaselines(_ nodes: [ReactiveDerivedNode]) {
        ReactiveGate.hold { entry in
            if entry == .held {
                return ReactiveTracking.asActivation { for node in nodes { node.baseline() } }
            }
            let commits = ReactiveGraph.shared.withLock { $0.commits }
            ReactiveDrain.request(
                .work {
                    let isSilent = ReactiveGraph.shared.withLock { $0.commits } == commits
                    ReactiveTracking.asActivation {
                        for node in nodes { node.baseline(isSilent: isSilent) }
                    }
                    ReactiveSettle.settleAndDrain()
                })
        }
    }

    /// Marks `vm` activated and returns its computeds and its alive reactions
    /// that have not started, or `nil` when it is activated already or its
    /// disposal started (R4.3). Step 1, the shadowing check, has no Swift
    /// case: the wrappers are bound first.
    private static func begin(_ vm: ComponentVMBase) -> Begun? {
        vm._bindReactiveWrappers()
        // A forwarding decorator follows the disposal of its identity (R3.8).
        let identity = vm._ownershipIdentity
        if identity !== vm && identity._reactiveDisposalStarted { return nil }
        let begun = vm._reactiveLock.withLock { () -> Begun? in
            guard !vm._reactiveFlags.isActivated, !vm._reactiveFlags.disposalStarted
            else { return nil }
            vm._reactiveFlags.isActivated = true
            // The cascade reaches every decorator that follows `vm` now.
            vm._reactiveStorage?.hasUnactivatedDecorators = false
            return (
                vm._reactiveStorage?.computeds.map(\.node) ?? [],
                vm._reactiveStorage?.reactionState?.reactions.filter { $0.isAlive && !$0.isStarted }
                    ?? []
            )
        }
        // From here a read of these computeds is memoized, also from the
        // cascade or from an earlier baseline (R3.9).
        for node in begun?.computeds ?? [] { node.isActivated = true }
        return begun
    }

    /// True when `vm` is not activated, or a decorator joined it since its
    /// activation (R3.8, R4.3).
    private static func needsActivation(_ vm: ComponentVMBase) -> Bool {
        vm._reactiveLock.withLock {
            !vm._reactiveFlags.isActivated || vm._reactiveStorage?.hasUnactivatedDecorators == true
        }
    }

    /// Step 2, the cascade of `vm`, in order (R4.1): its registered members
    /// in registration order, its materialized container children in
    /// container order, then the forwarding decorators that follow it. A
    /// member or a child that is a forwarding decorator comes after its
    /// ownership identity (R3.8). Swift activation has no usage error to
    /// collect (step 1 has no Swift case), so the cascade raises nothing.
    private static func cascade(of vm: ComponentVMBase) -> [ComponentVMBase] {
        var cascade: [ComponentVMBase] = []
        for child in vm._lifecycleMembers() + materializedChildren(of: vm) {
            let identity = child._ownershipIdentity
            if identity !== child { cascade.append(identity) }
            cascade.append(child)
        }
        cascade += vm._reactiveDecorators()
        return cascade
    }

    /// The container children of `vm` that exist now; a lazy hierarchical
    /// node does not materialize (R4.2 d).
    private static func materializedChildren(of vm: ComponentVMBase) -> [ComponentVMBase] {
        if let node = vm as? ReactiveMaterializedChildren {
            return node.reactiveMaterializedChildren
        }
        if let container = vm as? _TreeContainer { return (try? container.childComponents) ?? [] }
        return []
    }
}
