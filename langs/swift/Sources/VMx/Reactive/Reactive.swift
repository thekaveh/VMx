//
// Reactive — the reactive graph core of registered reactive state (phase 1,
// internal): nodes and versions, per-thread tracking frames, writes and
// settles, change scopes, the drain and the producer-flush primitive.
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3: R5.1 to
// R5.6 (tracking), R6 (writes and settles), R7 (change scopes), R8 (ordering),
// R9 (the drain; for R9.5 and R9.8 only the producer flush), R16 (errors),
// R18.7 (frames are per thread), R19.11 and R19.13 (the development switch
// and its override).
//
// The graph knows no view-model type. A node's owner supplies its label, its
// disposal, its development switch and its announcement through
// `ReactiveOwner`; a command or a reaction supplies its callback through
// `ReactiveFrame`.
//
// Algorithm (informative): push-pull coloring with an equality cut-off. A
// write commits, marks its direct dependents dirty and their transitive
// dependents "check", and then settles: every marked node that is eager is
// brought up to date at most once, lowest height first. The changed set is
// computed against a snapshot that each node takes the first time it changes
// in the epoch, so a value that changed and changed back inside one change
// scope is not a change. Every node carries a version, and a frame records the
// version of each node it reads (R9.2).
//
// Threads: frames and the open change scope are per thread (R18.7). The
// process-wide state lives in `ReactiveGraph`, behind one leaf lock that is
// never held while user code runs (R18.3). Phase 1 supports one writing
// thread at a time; #2164 adds the threading rules of R18.
//
import Foundation

/// The owner of nodes, frames and drain entries: a view-model (R3).
/// `ComponentVMBase` conforms (ReactiveViewModel.swift). Nodes and frames hold
/// their owner weakly.
protocol ReactiveOwner: AnyObject {
    /// True once the owner published Disposed: its writes are ignored, its
    /// nodes evaluate nothing and its queued entries are dropped (R5.6, R6.2,
    /// R9.2).
    var hasPublishedDisposed: Bool { get }
    /// `Class(name)`, for diagnostics (R9.6).
    var reactiveLabel: String { get }
    /// The development switch of the owner's hub (R19.11): the
    /// `developmentDiagnostics` of `MessageHub(developmentDiagnostics:)`.
    var developmentDiagnostics: Bool { get }
    /// Announces `name` through the helper `_notifyPropertyChanged`: one hub
    /// message, then one VM-local name (R8.3).
    func announce(_ name: String)
}

/// The namespace of the reactive layer (§4.5).
enum Reactive {
    /// The process-wide override of the development switch (R19.13). Set, it
    /// decides for every owner and every drain, in every build; `nil` returns
    /// the decision to each owner (R19.11). A test that sets it resets it to
    /// `nil` afterwards.
    static var developmentDiagnostics: Bool? {
        get { ReactiveGraph.shared.withLock { $0.developmentOverride } }
        set { ReactiveGraph.shared.withLock { $0.developmentOverride = newValue } }
    }

    /// Receives the development overflow report of a drain (R9.6, §4.5).
    /// Tests replace it. Its default passes the description of
    /// `ReactiveError.overflow` to `debugPrint`; #2160 routes the report to the
    /// hub's diagnostic handler and to `Reactive.reportSink`.
    static var overflowHandler: @Sendable (MessageHubOverflowError) -> Void {
        get { ReactiveGraph.shared.withLock { $0.overflowHandler } }
        set {
            // The replaced handler is released after the lock.
            _ = ReactiveGraph.shared.withLock { state in
                let replaced = state.overflowHandler
                state.overflowHandler = newValue
                return replaced
            }
        }
    }

    /// The default overflow handler.
    static let debugPrintOverflow: @Sendable (MessageHubOverflowError) -> Void = { report in
        debugPrint(ReactiveError(overflow: report).description)
    }

    /// The switch of a node with no owner: on in a `DEBUG` build (R19.11).
    #if DEBUG
        static let defaultDevelopmentDiagnostics = true
    #else
        static let defaultDevelopmentDiagnostics = false
    #endif

    /// The development switch of a drain whose bound owner is `owner`
    /// (R19.11, R19.13): the override when it is set, else the owner's switch,
    /// else the `DEBUG` default. It is read at run time, never compiled out.
    static func developmentDiagnostics(for owner: (any ReactiveOwner)?) -> Bool {
        if let override = developmentDiagnostics { return override }
        return owner?.developmentDiagnostics ?? defaultDevelopmentDiagnostics
    }

    /// Runs `body` without recording its reads in the running frame (R5.5).
    /// An evaluation frame stays one.
    static func untracked<T>(_ body: () throws -> T) rethrows -> T {
        try ReactiveTracking.untracked(body)
    }

    /// Runs `body` as one change (R7.1 to R7.4): its writes commit without
    /// settling, and the outermost scope settles and drains once when it exits,
    /// normally or by a throw. A throwing body keeps its writes, and its error
    /// is rethrown after the drain (R7.3). Nested scopes flatten. A change scope
    /// never opens or closes `hub.batch` (R7.5). Inside an evaluation frame it
    /// throws `ReactiveError.write` and runs nothing (R7.4, R16.7).
    @discardableResult
    static func change<T>(_ body: () throws -> T) throws -> T {
        try ReactiveTracking.assertWritable("change()")
        let thread = ReactiveThread.current
        thread.changeDepth += 1
        ReactiveGraph.shared.withLock { $0.openEpoch() }
        let result = Result { try body() }
        thread.changeDepth -= 1
        if thread.changeDepth == 0 {
            ReactiveSettle.settle()
            ReactiveDrain.drain()
        }
        return try result.get()
    }

    /// One write of several source nodes (R6.1, R6.2). An assignment whose
    /// value equals the node's current value is skipped. Returns whether the
    /// write was accepted; a write that changes nothing settles nothing. Inside
    /// an evaluation frame it throws `ReactiveError.write` and applies nothing
    /// (R6.2, R16.7).
    @discardableResult
    static func write(_ assignments: [ReactiveAssignment]) throws -> Bool {
        try ReactiveSettle.write(assignments)
    }

    /// One write that bumps version nodes; it is always accepted (R6.1, R6.2).
    static func bump(_ nodes: [ReactiveVersion]) throws {
        try ReactiveSettle.bump(nodes)
    }
}
