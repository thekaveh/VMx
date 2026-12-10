import Combine
import Foundation
import VMx

/// One timed workload. `prepare` builds a round's sources outside the timed
/// region and returns the round: only `Round.run` is timed, and
/// `Round.teardown` then releases what the round built.
final class Case {
    let id: String
    // Stored as a JSON object rather than as [(String, JSON)]: Swift 6.4.2
    // reports a false "circular reference" for a class in one file that
    // stores an array of tuples holding an enum that another file declares
    // recursively.
    let params: JSON
    let ops: Int
    let prepare: (Int) throws -> Round
    var samples: [Double] = []

    init(id: String, params: [(String, JSON)], ops: Int, prepare: @escaping (Int) throws -> Round) {
        self.id = id
        self.params = .object(params)
        self.ops = ops
        self.prepare = prepare
    }
}

struct Round {
    let run: () throws -> Void
    let teardown: () -> Void
}

private final class BenchSender {}

/// The property-change message every send case publishes. Stored as an
/// existential once, so a send copies a reference instead of boxing the struct.
let benchMessage: any Message = PropertyChangedMessage(
    sender: BenchSender(), senderName: "bench", propertyName: "value")

private func subscribe(_ hub: MessageHub, _ count: Int) -> [AnyCancellable] {
    (0..<count).map { _ in hub.messages.sink { _ in } }
}

private func release(_ subscriptions: [AnyCancellable], _ hub: MessageHub) {
    for subscription in subscriptions { subscription.cancel() }
    hub.dispose()
}

func component(_ name: String, _ hub: MessageHub, _ model: Int) throws -> ComponentVMOf<Int> {
    try ComponentVMOf<Int>.builder()
        .name(name)
        .services(hub: hub, dispatcher: NullDispatcher.INSTANCE)
        .model(model)
        .build()
}

/// JavaScript's 32-bit linear congruential generator, as the other harnesses use.
private func lcg(_ seed: Int) -> () -> UInt32 {
    var state = UInt32(truncatingIfNeeded: seed)
    return {
        state = state &* 1_664_525 &+ 1_013_904_223
        return state
    }
}

// ── Hub ──────────────────────────────────────────────────────────────────

func sendCase(subscribers: Int, messages: Int) -> Case {
    Case(
        id: "hub.send/subscribers=\(subscribers)",
        params: [("subscribers", .int(subscribers)), ("messages", .int(messages))],
        ops: messages
    ) { iterations in
        let hub = MessageHub()
        let subscriptions = subscribe(hub, subscribers)
        let message = benchMessage
        return Round(
            run: {
                for _ in 0..<messages {
                    hub.send(message)
                    spin(iterations)
                }
            },
            teardown: { release(subscriptions, hub) }
        )
    }
}

/// The same send with nothing observing the hub.
func observerCase(mode: String, messages: Int) -> Case {
    Case(
        id: "hub.observer/\(mode)",
        params: [("mode", .string(mode)), ("messages", .int(messages))],
        ops: messages
    ) { iterations in
        let hub = MessageHub()
        let message = benchMessage
        return Round(
            run: {
                for _ in 0..<messages {
                    hub.send(message)
                    spin(iterations)
                }
            },
            teardown: { hub.dispose() }
        )
    }
}

func batchCase(batchSize: Int, messages: Int) -> Case {
    let batches = max(1, Int((Double(messages) / Double(batchSize)).rounded(.toNearestOrAwayFromZero)))
    return Case(
        id: "hub.batch/size=\(batchSize)",
        params: [("batch_size", .int(batchSize)), ("batches", .int(batches)), ("subscribers", .int(1))],
        ops: batches * batchSize
    ) { iterations in
        let hub = MessageHub()
        let subscriptions = subscribe(hub, 1)
        let message = benchMessage
        return Round(
            run: {
                for _ in 0..<batches {
                    try hub.batch {
                        for _ in 0..<batchSize {
                            hub.send(message)
                            spin(iterations)
                        }
                    }
                }
            },
            teardown: { release(subscriptions, hub) }
        )
    }
}

// ── View-models ──────────────────────────────────────────────────────────

/// Assignments come from a seeded generator, so every run assigns the same
/// sequence and every assignment changes the model.
func propertyCase(assignments: Int, seed: Int) -> Case {
    Case(
        id: "property.set",
        params: [("assignments", .int(assignments)), ("subscribers", .int(1))],
        ops: assignments
    ) { iterations in
        let hub = MessageHub()
        let vm = try component("bench", hub, 0)
        let next = lcg(seed)
        let values = (0..<assignments).map { index in index * 2 + Int(next() % 2) + 1 }
        let subscriptions = subscribe(hub, 1)
        return Round(
            run: {
                for value in values {
                    vm.model = value
                    spin(iterations)
                }
            },
            teardown: {
                for subscription in subscriptions { subscription.cancel() }
                vm.dispose()
                hub.dispose()
            }
        )
    }
}

/// Creating and filling the list is the workload, so the list is created
/// inside the timed region.
func collectionCase(operation: String, length: Int, totalOps: Int) -> Case {
    let repetitions = max(1, Int((Double(totalOps) / Double(length)).rounded(.toNearestOrAwayFromZero)))
    let push = operation == "push"
    return Case(
        id: "collection.\(operation)/size=\(length)",
        params: [("operation", .string(operation)), ("size", .int(length)), ("repetitions", .int(repetitions))],
        ops: repetitions * length
    ) { iterations in
        Round(
            run: {
                for _ in 0..<repetitions {
                    let list = ObservableList<Int>()
                    for index in 0..<length {
                        if push {
                            list.append(index)
                        } else {
                            list.insert(index, at: 0)
                        }
                        spin(iterations)
                    }
                }
            },
            teardown: {}
        )
    }
}

func lifecycleCase(cycles: Int) -> Case {
    Case(
        id: "lifecycle.construct_dispose",
        params: [("cycles", .int(cycles))],
        ops: cycles
    ) { iterations in
        let hub = MessageHub()
        let subscriptions = subscribe(hub, 1)
        return Round(
            run: {
                for cycle in 0..<cycles {
                    let vm = try component("cycle", hub, cycle)
                    try vm.construct()
                    vm.dispose()
                    spin(iterations)
                }
            },
            teardown: { release(subscriptions, hub) }
        )
    }
}

/// A burst of model assignments. Each batch assigns a new model to every one
/// of 1,000 view-models inside one hub.batch, so the hub publishes when the
/// transaction ends. Values come from a running counter, so each assignment
/// changes the model. Setup builds the view-models outside the timer.
func viewModelBatchCase(subscribers: Int, batches: Int) -> Case {
    let viewModels = 1_000
    return Case(
        id: "vm.batch_set/subscribers=\(subscribers)",
        params: [("view_models", .int(viewModels)), ("batches", .int(batches)), ("subscribers", .int(subscribers))],
        ops: viewModels * batches
    ) { iterations in
        let hub = MessageHub()
        let vms = try (0..<viewModels).map { index in try component("vm\(index)", hub, 0) }
        let subscriptions = subscribe(hub, subscribers)
        return Round(
            run: {
                for batch in 0..<batches {
                    let offset = batch * viewModels
                    try hub.batch {
                        for index in 0..<viewModels {
                            vms[index].model = offset + index + 1
                            spin(iterations)
                        }
                    }
                }
            },
            teardown: {
                for subscription in subscriptions { subscription.cancel() }
                for vm in vms { vm.dispose() }
                hub.dispose()
            }
        )
    }
}

// ── Hierarchy ────────────────────────────────────────────────────────────

/// A lazy hierarchy node whose children factory builds no child.
final class BenchNode: HierarchicalVM<Int, BenchNode> {}

private func benchNode(_ model: Int, _ name: String, _ hub: MessageHub) -> BenchNode {
    BenchNode(
        model: model,
        childrenFactory: { _ in [] },
        hub: hub,
        dispatcher: NullDispatcher.INSTANCE,
        name: name
    )
}

/// The hierarchy cases use `chains` chains of `depth` nodes each, so node key
/// k has key k - 1 as its parent, except the first key of each chain, whose
/// parent is nil: a direct child of the root (the root's model is -1).
private func chainParentKey(_ key: Int, _ depth: Int) -> Int? {
    key % depth == 0 ? nil : key - 1
}

/// Holds a round's nodes until teardown, so freeing them stays outside the clock.
private final class KeptNodes {
    var nodes: [BenchNode] = []
}

/// Builds `nodes` lazy nodes beneath a root, linking each to its parent with
/// addChild. Then it constructs every node in build order and disposes every
/// node in reverse. Construct on a lazy node builds no child and dispose does
/// not cascade (spec/18 section 3), so each node costs its own work. The root
/// is built, constructed and disposed too; ops counts the nodes beneath it.
func hierarchicalBuildCase(nodes: Int, chains: Int) -> Case {
    let depth = nodes / chains
    return Case(
        id: "hierarchical.build/nodes=\(nodes)",
        params: [("nodes", .int(nodes)), ("chains", .int(chains)), ("depth", .int(depth))],
        ops: nodes
    ) { iterations in
        let hub = MessageHub()
        let kept = KeptNodes()
        return Round(
            run: {
                let root = benchNode(-1, "root", hub)
                var built = [root]
                built.reserveCapacity(nodes + 1)
                for key in 0..<nodes {
                    let parent = chainParentKey(key, depth).map { built[$0 + 1] } ?? root
                    let child = benchNode(key, "n\(key)", hub)
                    if case .failure(let error) = parent.addChild(child) {
                        throw HarnessError(description: "addChild failed for node \(key): \(error)")
                    }
                    built.append(child)
                    spin(iterations)
                }
                for node in built { try node.construct() }
                for index in stride(from: built.count - 1, through: 0, by: -1) { built[index].dispose() }
                kept.nodes = built
            },
            teardown: {
                kept.nodes = []
                hub.dispose()
            }
        )
    }
}

/// One batch attach (spec/18 section 6) of `nodes` detached nodes beneath a
/// root. "parents_first" lists each parent before its children;
/// "children_first" reverses that list. Setup builds the nodes, and the timed
/// run is one attachMany.
func hierarchicalAttachManyCase(order: String, nodes: Int, chains: Int) -> Case {
    let depth = nodes / chains
    return Case(
        id: "hierarchical.attach_many/order=\(order)",
        params: [
            ("nodes", .int(nodes)), ("chains", .int(chains)), ("depth", .int(depth)), ("order", .string(order)),
        ],
        ops: nodes
    ) { iterations in
        let hub = MessageHub()
        let root = benchNode(-1, "root", hub)
        let detached = (0..<nodes).map { key in benchNode(key, "n\(key)", hub) }
        let items = order == "parents_first" ? detached : Array(detached.reversed())
        return Round(
            run: {
                let result = root.attachMany(
                    items,
                    keyOf: { $0.model },
                    parentKeyOf: { chainParentKey($0.model, depth) }
                )
                if result.added.count != nodes || !result.rejections.isEmpty {
                    throw HarnessError(description: "the batch attach did not attach \(nodes) nodes cleanly")
                }
                for _ in 0..<nodes { spin(iterations) }
            },
            teardown: {
                for node in detached { node.dispose() }
                root.dispose()
                hub.dispose()
            }
        )
    }
}
