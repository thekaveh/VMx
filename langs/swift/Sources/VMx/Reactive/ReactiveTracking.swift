//
// ReactiveTracking — per-thread tracking frames (R5.1 to R5.5, R18.7): the
// running tracker, the stack of evaluation frames, equality contexts and
// direct calls, the open change scope, and this thread's part in the drain
// (ReactiveGate.swift).
//
import Foundation

/// The tracking state of one thread (R18.7): frames and the open change scope
/// are per-thread values, not task-local ones, so a closed frame or an open
/// scope never flows into the tasks that a frame starts.
final class ReactiveThread {
    /// The thread's key in the wait-for graph and as the drainer (R18.1).
    let id = ThreadWaitGraph.currentThread
    /// How deep this thread's calls hold the drain; 0 when it does not
    /// (R18.1, `ReactiveGate`).
    var gateDepth = 0
    /// The open calls whose wait for the drain was refused, with every call
    /// inside them (R18.2).
    var refusals = 0
    /// Set when a refused call committed: its end requests a settle (R18.2).
    var hasUngatedCommits = false
    /// The derived nodes whose function runs on this thread now, by index: a
    /// read of one closes a cycle (R16.8). Another thread may evaluate the
    /// same node at the same time (R18.4).
    var evaluating: Set<UInt64> = []
    /// The frame that records reads; `nil` when untracked (R5.1, R5.5).
    var tracker: ReactiveTracker?
    /// The running evaluation frames, equality contexts and direct calls,
    /// innermost last.
    var records: [ReactiveFrameRecord] = []
    /// The probe frame that runs, if any (R19.1): a read then changes no
    /// node, binds no wrapper and arms no command (`ReactiveTracking.probe`).
    var probe: ReactiveProbe?
    /// The number of open change scopes (R7.1, R7.2).
    var changeDepth = 0
    /// The number of open library operations (R15.2): their native commits
    /// settle when the outermost one returns (`ReactiveLibrary`).
    var libraryDepth = 0
    /// The announcement that the graph is delivering through the helper now:
    /// the ownership identity of its view-model and its name. The helper skips
    /// the producer flush for it (R9.8).
    var graphEmission: (identity: ObjectIdentifier, name: String)?
    /// The send that a forwarding decorator passes on to the view-model it
    /// wraps now: the ownership identity, the name and the decorator, which is
    /// the source of the emission (R15.3).
    var passedSend: (identity: ObjectIdentifier, name: String, decorator: ComponentVMBase)?
    /// Native nodes that a library change committed inside an evaluation
    /// frame (a lazy children factory that a getter runs). They are marked
    /// when the outermost evaluation returns (`ReactiveLibrary`).
    var deferredNative: [ReactiveVersion] = []
    /// The reactions whose start or run is in progress, innermost last: a
    /// reaction registered during one of them belongs to that run (R12.10).
    var reactionRuns: [ReactiveReaction] = []

    private static let key = "dev.vmx.reactive.thread"

    /// The state of the calling thread.
    static var current: ReactiveThread {
        let dictionary = Thread.current.threadDictionary
        if let existing = dictionary[key] as? ReactiveThread { return existing }
        let created = ReactiveThread()
        dictionary[key] = created
        return created
    }
}

/// A consumer: something that reads nodes and records its reads.
enum ReactiveConsumer {
    case derived(ReactiveDerivedNode)
    case frame(ReactiveFrame)

    var index: UInt64 {
        switch self {
        case .derived(let node): return node.index
        case .frame(let frame): return frame.index
        }
    }

    /// True once the consumer keeps no reads: the graph release removed it
    /// (R17.1), or a reaction stopped during its run (R12.4). Read it under
    /// the graph lock.
    var dropsReads: Bool {
        switch self {
        case .derived(let node): return node.state.isReleased
        case .frame(let frame): return !frame.keepsReads
        }
    }
}

/// One running evaluation frame, equality context or direct call.
final class ReactiveFrameRecord {
    enum Kind {
        /// An evaluation frame: a write inside it fails it (R16.7).
        case evaluation
        /// An equality context (R6.10): a write inside it throws, and it has
        /// no outcome to fail.
        case equality
        /// A direct call of a function (R5.6): no frame of its own, so a write
        /// inside it belongs to the enclosing frame.
        case direct
    }

    let kind: Kind
    /// The derived node that this record evaluates or calls directly.
    let node: ReactiveDerivedNode?
    /// The error that failed the frame, the first one deciding (R16.7,
    /// R16.8).
    private(set) var failure: ReactiveError?

    init(_ kind: Kind, node: ReactiveDerivedNode?) {
        self.kind = kind
        self.node = node
    }

    func fail(_ error: ReactiveError) {
        if failure == nil { failure = error }
    }
}

/// What one probe frame keeps instead of changing the graph and the tree
/// (R19.1).
final class ReactiveProbe {
    /// The values of the nodes that were not up to date, by node index: each
    /// is evaluated once.
    var values: [UInt64: Any] = [:]
    /// A node for each computed whose view-model is not bound. The wrapper is
    /// kept with it, so its identifier is not reused.
    private var unbound: [ObjectIdentifier: (wrapper: AnyObject, node: ReactiveDerivedNode)] = [:]
    /// What detaches the children that a lazy hierarchical node attached for
    /// the probe. The actions are kept until the frame closed, and with them
    /// the children: a `deinit` may write registered state.
    private var undos: [() -> Void] = []

    func onEnd(_ undo: @escaping () -> Void) {
        undos.append(undo)
    }

    func end() {
        for undo in undos { undo() }
    }

    /// The node of the unbound computed `wrapper`, made by `make` once.
    func node(of wrapper: AnyObject, _ make: () -> ReactiveDerivedNode) -> ReactiveDerivedNode {
        let id = ObjectIdentifier(wrapper)
        if let known = unbound[id] { return known.node }
        let node = make()
        unbound[id] = (wrapper, node)
        return node
    }
}

/// The reads of one run of a consumer (R5.1, R5.2).
final class ReactiveTracker {
    let consumer: ReactiveConsumer
    /// The tracker that this run's reads also count for: the enclosing frame
    /// of a command predicate (R10.2), or `nil`.
    private let enclosing: ReactiveTracker?
    private var recorded: [ReactiveNode] = []
    /// The version of each read node when the run first read it (R9.2).
    private var versions: [UInt64] = []
    private var seen: Set<UInt64> = []

    init(_ consumer: ReactiveConsumer, enclosing: ReactiveTracker? = nil) {
        self.consumer = consumer
        self.enclosing = enclosing
        if case .frame(let frame) = consumer {
            ReactiveGraph.shared.withLock { _ in frame.beginRun() }
        }
    }

    /// Records a read of `node` and installs the edge (R5.1), here and in
    /// the enclosing trackers that the read passes through (R10.2). The first
    /// read decides the version. A node never depends on itself (R5.5). Call
    /// it under the graph lock, in the step that reads the value: a commit of
    /// another thread then either comes before the read or finds the edge.
    func record(_ node: ReactiveNode) {
        if consumer.index != node.index, seen.insert(node.index).inserted {
            recorded.append(node)
            versions.append(node.state.version)
            switch consumer {
            case .derived(let observer): node.link(observer)
            case .frame(let observer): node.link(observer)
            }
        }
        enclosing?.record(node)
    }

    /// Replaces the consumer's sources with the reads of the run, and drops
    /// the edges that the run did not renew (R5.2). A derived node's height is
    /// one more than its deepest source, or 1 with none (R6.8). A frame may
    /// keep its earlier sources (`ReactiveFrame.takeReads`).
    func commit() {
        ReactiveGraph.shared.releasing { _, released in
            if consumer.dropsReads || recorded.contains(where: \.state.isReleased) {
                released.append(recorded)
                dropReleased()
            }
            let old: [ReactiveNode]
            switch consumer {
            case .derived(let node):
                old = node.derived.sources
                node.derived.sources = recorded
                node.state.height = (recorded.map(\.state.height).max() ?? 0) + 1
            case .frame(let frame):
                old = frame.takeReads(recorded, versions: versions)
                // A settle on the drainer's thread may have dropped the edges
                // of a run on this one (R10.3).
                if !ReactiveGate.isHeld { for node in recorded { node.link(frame) } }
            }
            for source in old where !seen.contains(source.index) {
                source.unlink(consumer.index)
            }
            released.append(old)
        }
    }

    /// True when a source changed or needs an evaluation since the run read
    /// it: a thread without the drain committed during the run (R18.2). Call
    /// it under the graph lock.
    var isOutdated: Bool {
        zip(recorded, versions).contains { node, version in
            if node.state.version != version { return true }
            guard let source = node as? ReactiveDerivedNode else { return false }
            return source.derived.color != .clean
        }
    }

    /// R17.1, R17.2: a node that the graph release removed while the run read
    /// it is not kept, and a consumer that was released or stopped during its
    /// run keeps nothing (R12.4). Their edges are removed. Call it under the
    /// graph lock.
    private func dropReleased() {
        let all = consumer.dropsReads
        var kept: [ReactiveNode] = []
        var keptVersions: [UInt64] = []
        for (node, version) in zip(recorded, versions) {
            if all || node.state.isReleased {
                node.unlink(consumer.index)
                seen.remove(node.index)
            } else {
                kept.append(node)
                keptVersions.append(version)
            }
        }
        recorded = kept
        versions = keptVersions
    }
}

/// The tracking operations of the calling thread.
enum ReactiveTracking {
    /// Records a read of `node` in the running frame, if any (R5.1).
    static func track(_ node: ReactiveNode) {
        guard let tracker = ReactiveThread.current.tracker else { return }
        ReactiveGraph.shared.withLock { _ in tracker.record(node) }
    }

    /// True while a frame records reads on this thread (R5.1, R5.5).
    static var isTracking: Bool { ReactiveThread.current.tracker != nil }

    /// True inside an evaluation frame or an equality context on this thread
    /// (R16.7, R6.10).
    static var isEvaluating: Bool {
        ReactiveThread.current.records.contains { $0.kind != .direct }
    }

    /// True for a read now that no frame, equality or probe of this thread
    /// makes and no settle causes: a consumer read (R19.1).
    static var isConsumerRead: Bool {
        if isTracking || isEvaluating { return false }
        // Only the thread that holds the drain settles.
        return !(ReactiveGate.isHeld && ReactiveGraph.shared.withLock { $0.settling })
    }

    /// Runs `body` in the frame of `consumer`; its reads become the consumer's
    /// sources (R5.2). An evaluation frame refuses writes (R16.7). With
    /// `passThrough`, the reads also count for the running frame (a command
    /// predicate, R10.2). `ended` receives the tracker after its commit.
    /// Returns the result with the error that failed the frame, if any.
    static func run<T>(
        _ consumer: ReactiveConsumer, evaluation: Bool, passThrough: Bool = false,
        ended: (ReactiveTracker) -> Void = { _ in }, _ body: () -> T
    ) -> (T, ReactiveError?) {
        let thread = ReactiveThread.current
        // A command that a probe reads keeps its dependency set (R19.1).
        if passThrough, let probe = thread.probe { return isolated(.evaluation, in: probe, body) }
        let saved = thread.tracker
        let tracker = ReactiveTracker(consumer, enclosing: passThrough ? saved : nil)
        thread.tracker = tracker
        var record: ReactiveFrameRecord?
        if evaluation {
            var node: ReactiveDerivedNode?
            if case .derived(let derived) = consumer { node = derived }
            let created = ReactiveFrameRecord(.evaluation, node: node)
            thread.records.append(created)
            record = created
        }
        let result = body()
        if evaluation { thread.records.removeLast() }
        thread.tracker = saved
        tracker.commit()
        ended(tracker)
        return (result, record?.failure)
    }

    /// Runs `body`, the function of `node`, in an evaluation frame that
    /// records no edge (R18.4): a read of a node that is not up to date, on a
    /// thread that does not hold the drain. A write inside it fails it
    /// (R16.7).
    static func detached<T>(
        _ node: ReactiveDerivedNode, _ body: () -> T
    ) -> (T, ReactiveError?) {
        isolated(.evaluation, node: node, body)
    }

    /// Calls a node's function directly (R5.6): no frame of its own, so its
    /// reads belong to the caller's frame unless `tracked` is false. Returns
    /// the result with the cycle error that a read of the node during the call
    /// recorded, if any (R16.8).
    static func runDirectly<T>(
        _ node: ReactiveDerivedNode, tracked: Bool, _ body: () -> T
    ) -> (T, ReactiveError?) {
        let thread = ReactiveThread.current
        let record = ReactiveFrameRecord(.direct, node: node)
        let saved = thread.tracker
        if !tracked { thread.tracker = nil }
        thread.records.append(record)
        let result = body()
        thread.records.removeLast()
        thread.tracker = saved
        return (result, record.failure)
    }

    /// Runs `body` without recording its reads in the running frame (R5.5).
    static func untracked<T>(_ body: () throws -> T) rethrows -> T {
        let thread = ReactiveThread.current
        let saved = thread.tracker
        thread.tracker = nil
        defer { thread.tracker = saved }
        return try body()
    }

    /// Runs `body`, which delivers what other threads left to the drainer
    /// (R18.2, R18.5), with the frames and the change scope of this thread
    /// cleared (R18.7): a read inside an evaluation can be the last to leave
    /// the drain, and these deliveries are no part of the evaluation.
    static func asDrainer(_ body: () -> Void) {
        let thread = ReactiveThread.current
        let frames = (thread.tracker, thread.records, thread.evaluating, thread.probe)
        let scopes = (thread.changeDepth, thread.libraryDepth, thread.deferredNative)
        thread.tracker = nil
        thread.records = []
        thread.evaluating = []
        thread.probe = nil
        thread.changeDepth = 0
        thread.libraryDepth = 0
        thread.deferredNative = []
        body()
        (thread.changeDepth, thread.libraryDepth, thread.deferredNative) = scopes
        (thread.tracker, thread.records, thread.evaluating, thread.probe) = frames
    }

    /// Runs the baselines of an activation (R4.1, R4.4): untracked, and
    /// inside an evaluation frame of no node, so a write there outside a
    /// baseline's own frame throws `.write`. Each baseline runs in its own
    /// evaluation frame inside it.
    static func asActivation(_ body: () -> Void) {
        _ = isolated(.evaluation, body)
    }

    /// Runs a custom equality in its own context (R6.10): untracked, and as an
    /// evaluation frame that has no outcome to fail.
    static func inEquality(_ body: () -> Bool) -> Bool {
        isolated(.equality, body).0
    }

    /// Runs `body`, user code that a diagnostic calls, in a probe frame
    /// (R19.1): an evaluation frame of no node, so a write inside it fails it,
    /// and its reads install no edge. They are not recorded either: the check
    /// of the unpublished getters, which reads the record, has no Swift case
    /// (R19.2). A read inside it is no consumer read, and what `body` reads
    /// changes neither the graph nor the tree:
    /// - a node that is not up to date is evaluated for the probe only
    ///   (`ReactiveDerived`);
    /// - a wrapper stays unbound (`Observed`, `Computed`);
    /// - a command keeps its dependency set (`run`);
    /// - a lazy hierarchical node detaches the children that it attached
    ///   (`HierarchicalVM`), and commits nothing (`ReactiveLibrary`).
    ///
    /// Any other effect of `body` happens again, such as a `lazy var` that it
    /// is the first to read, or a subscription, which activates its
    /// view-model. What such an effect keeps of a lazy node's children is not
    /// what a later read attaches. Returns the result with the error that
    /// failed the frame, if any.
    static func probe<T>(_ body: () -> T) -> (T, ReactiveError?) {
        let probe = ReactiveProbe()
        return isolated(.evaluation, in: probe) {
            let result = body()
            probe.end()
            return result
        }
    }

    /// True inside a probe frame of this thread.
    static var isProbing: Bool { ReactiveThread.current.probe != nil }

    /// Runs `body`, an activation, outside the probe that causes it: what it
    /// evaluates belongs to the graph.
    static func outsideProbe(_ body: () -> Void) {
        let thread = ReactiveThread.current
        let saved = thread.probe
        thread.probe = nil
        body()
        thread.probe = saved
    }

    /// Runs `body` untracked in a record of `kind` that belongs to `node`, or
    /// to none; with `probe`, as that probe frame or as a part of it.
    private static func isolated<T>(
        _ kind: ReactiveFrameRecord.Kind, in probe: ReactiveProbe? = nil,
        node: ReactiveDerivedNode? = nil, _ body: () -> T
    ) -> (T, ReactiveError?) {
        let thread = ReactiveThread.current
        let saved = (tracker: thread.tracker, probe: thread.probe)
        let record = ReactiveFrameRecord(kind, node: node)
        thread.tracker = nil
        if let probe { thread.probe = probe }
        thread.records.append(record)
        let result = body()
        thread.records.removeLast()
        thread.probe = saved.probe
        thread.tracker = saved.tracker
        ReactiveLibrary.commitDeferredNatives()
        return (result, record.failure)
    }

    /// Refuses `what` inside a probe frame before it binds a wrapper (R19.1);
    /// outside every probe it does nothing.
    static func refuseInProbe(_ what: String) throws {
        if isProbing { try assertWritable(what) }
    }

    /// Refuses a write inside an evaluation frame before anything changes
    /// (R6.2, R16.7). The running evaluation frame is failed, so a computed
    /// ends in error state even when its function catches the error.
    static func assertWritable(_ what: String) throws {
        if let error = refusal(what) { throw error }
    }

    /// The error of `what` inside an evaluation frame, or `nil` outside every
    /// one (R6.2, R16.7). The running evaluation frame is failed with it.
    static func refusal(_ what: String) -> ReactiveError? {
        let records = ReactiveThread.current.records
        guard let record = records.last(where: { $0.kind != .direct }) else { return nil }
        let error = ReactiveError.write(
            "\(what) inside an evaluation frame (a computed, a memo, a command predicate, "
                + "a reaction select or an equality) is not allowed")
        if record.kind == .evaluation { record.fail(error) }
        return error
    }

    /// Fails the evaluation of `node` on this thread (R16.8).
    static func failEvaluation(of node: ReactiveDerivedNode, with error: ReactiveError) {
        let records = ReactiveThread.current.records
        if let record = records.last(where: { $0.node === node }) { record.fail(error) }
    }

    /// R16.8 (Swift): a plain read cannot throw. Inside an evaluation it fails
    /// the running frame, or, for a read that closed a cycle, every frame of
    /// the cycle: from the running frame down to the evaluation that was read
    /// again. Returns `false` outside every evaluation.
    static func failRunningFrames(_ failure: ReactiveReadFailure) -> Bool {
        let records = ReactiveThread.current.records
        guard let running = records.last(where: { $0.kind != .direct }) else { return false }
        guard let node = failure.cycle else {
            running.fail(failure.error)
            return true
        }
        for record in records.reversed() {
            record.fail(failure.error)
            if record.node === node { break }
        }
        return true
    }
}
