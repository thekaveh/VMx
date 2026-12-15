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
        .services(hub: hub, dispatcher: NullDispatcher.shared)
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

/// Sends from one of `senders` senders, each with one `whenPropertyChanged`
/// subscription on `value`. Each send reaches only its sender's keyed entry.
func filteredSendCase(senders: Int, messages: Int) -> Case {
    Case(
        id: "hub.filtered/senders=\(senders)",
        params: [("senders", .int(senders)), ("messages", .int(messages))],
        ops: messages
    ) { iterations in
        let hub = MessageHub()
        let owners = (0..<senders).map { _ in BenchSender() }
        let subscriptions = owners.map { owner in
            hub.whenPropertyChanged(owner, "value").sink { _ in }
        }
        let message: any Message = PropertyChangedMessage(
            sender: owners[0], senderName: "bench", propertyName: "value")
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
    let batches = max(
        1, Int((Double(messages) / Double(batchSize)).rounded(.toNearestOrAwayFromZero)))
    return Case(
        id: "hub.batch/size=\(batchSize)",
        params: [
            ("batch_size", .int(batchSize)), ("batches", .int(batches)), ("subscribers", .int(1)),
        ],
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
/// sequence and every assignment changes the model. With `idleComponents`,
/// setup also creates that many view-models on the same hub, never
/// constructed, so the case shows what idle view-models cost a send.
func propertyCase(assignments: Int, seed: Int, idleComponents: Int = 0) -> Case {
    var params: [(String, JSON)] = [("assignments", .int(assignments)), ("subscribers", .int(1))]
    if idleComponents != 0 { params.append(("idle_components", .int(idleComponents))) }
    return Case(
        id: idleComponents == 0 ? "property.set" : "property.set/idle_components=\(idleComponents)",
        params: params,
        ops: assignments
    ) { iterations in
        let hub = MessageHub()
        let vm = try component("bench", hub, 0)
        let idle = try (0..<idleComponents).map { index in try component("idle\(index)", hub, 0) }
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
                for entry in idle { entry.dispose() }
                hub.dispose()
            }
        )
    }
}

/// Creating and filling the list is the workload, so the list is created
/// inside the timed region.
func collectionCase(operation: String, length: Int, totalOps: Int) -> Case {
    let repetitions = max(
        1, Int((Double(totalOps) / Double(length)).rounded(.toNearestOrAwayFromZero)))
    let push = operation == "push"
    return Case(
        id: "collection.\(operation)/size=\(length)",
        params: [
            ("operation", .string(operation)), ("size", .int(length)),
            ("repetitions", .int(repetitions)),
        ],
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
        params: [
            ("view_models", .int(viewModels)), ("batches", .int(batches)),
            ("subscribers", .int(subscribers)),
        ],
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
        dispatcher: NullDispatcher.shared,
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
                for index in stride(from: built.count - 1, through: 0, by: -1) {
                    built[index].dispose()
                }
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
            ("nodes", .int(nodes)), ("chains", .int(chains)), ("depth", .int(depth)),
            ("order", .string(order)),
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
                    throw HarnessError(
                        description: "the batch attach did not attach \(nodes) nodes cleanly")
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

// ── Composites ───────────────────────────────────────────────────────────

/// A constructed composite "army" on a hub with one subscriber, and
/// `children` constructed view-models with model i, each on its own hub. The
/// composite cases time adding them in order, or making a seeded pick current.
private final class Army {
    let hub: MessageHub
    let subscriptions: [AnyCancellable]
    let army: CompositeVM<ComponentVMOf<Int>>
    let hubs: [MessageHub]
    let members: [ComponentVMOf<Int>]

    init(children: Int, addAll: Bool) throws {
        let hub = MessageHub()
        self.hub = hub
        subscriptions = subscribe(hub, 1)
        army = try CompositeVM<ComponentVMOf<Int>>.create(
            CompositeVMOptions(
                name: "army", hub: hub, dispatcher: NullDispatcher.shared, children: { [] }))
        try army.construct()
        hubs = (0..<children).map { _ in MessageHub() }
        members = try hubs.enumerated().map { index, childHub in
            let child = try component("child\(index)", childHub, index)
            try child.construct()
            return child
        }
        if addAll {
            for child in members { try add(child) }
        }
    }

    func add(_ child: ComponentVMOf<Int>) throws {
        if case .failure(let error) = army.addResult(child) {
            throw HarnessError(description: "the composite did not add \(child.name): \(error)")
        }
    }

    /// Disposes the composite, then the children (a second dispose is a
    /// no-op), their hubs, the subscription and the hub.
    func release() {
        army.dispose()
        for child in members { child.dispose() }
        for childHub in hubs { childHub.dispose() }
        for subscription in subscriptions { subscription.cancel() }
        hub.dispose()
    }
}

/// Adds `children` constructed view-models, in order, to a constructed
/// composite. The size is not scaled by --quick.
func compositeAddCase(children: Int) -> Case {
    Case(
        id: "composite.add/children=\(children)",
        params: [("children", .int(children)), ("subscribers", .int(1))],
        ops: children
    ) { iterations in
        let state = try Army(children: children, addAll: false)
        return Round(
            run: {
                for child in state.members {
                    try state.add(child)
                    spin(iterations)
                }
            },
            teardown: { state.release() }
        )
    }
}

/// Makes a seeded pick of `children` members current, `selections` times.
func compositeSetCurrentCase(children: Int, selections: Int, seed: Int) -> Case {
    Case(
        id: "composite.set_current/children=\(children)",
        params: [
            ("children", .int(children)), ("selections", .int(selections)),
            ("subscribers", .int(1)),
        ],
        ops: selections
    ) { iterations in
        let state = try Army(children: children, addAll: true)
        let next = lcg(seed)
        let picks = (0..<selections).map { _ in state.members[Int(next()) % children] }
        let army = state.army
        return Round(
            run: {
                for pick in picks {
                    army.current = pick
                    spin(iterations)
                }
            },
            teardown: { state.release() }
        )
    }
}

// ── Derived properties ───────────────────────────────────────────────────

/// A diamond: B and C derive from A, and D from B and C. Each write to A
/// reaches D through both B and C. D derives from B's and C's change streams,
/// each starting with its current value.
private final class Diamond {
    let a: CurrentValueSubject<Int, Never>
    let b: DerivedProperty<Int>
    let c: DerivedProperty<Int>
    let d: DerivedProperty<Int>

    init(_ combine: @escaping (Int, Int) -> Int = { $0 + $1 }) throws {
        let a = CurrentValueSubject<Int, Never>(0)
        let b = DerivedProperty<Int>.from(a.eraseToAnyPublisher()) { $0 * 2 }
        let c = DerivedProperty<Int>.from(a.eraseToAnyPublisher()) { $0 + 1 }
        d = DerivedProperty<Int>.from(
            b.valueChanged.prepend(try b.value).eraseToAnyPublisher(),
            c.valueChanged.prepend(try c.value).eraseToAnyPublisher(),
            combine
        )
        self.a = a
        self.b = b
        self.c = c
    }

    func dispose() {
        d.dispose()
        b.dispose()
        c.dispose()
    }
}

/// Writes 1 ... updates to the source of a diamond of derived properties.
func derivedDiamondCase(updates: Int) -> Case {
    Case(
        id: "derived.diamond",
        params: [("updates", .int(updates))],
        ops: updates
    ) { iterations in
        let diamond = try Diamond()
        let source = diamond.a
        return Round(
            run: {
                for value in 1...updates {
                    source.send(value)
                    spin(iterations)
                }
            },
            teardown: { diamond.dispose() }
        )
    }
}

/// How often D is evaluated per write to A: 1 when the diamond is
/// glitch-free. The harness prints it and never gates on it.
func diamondEvaluationsPerUpdate(_ updates: Int) throws -> Double {
    var evaluations = 0
    let diamond = try Diamond { b, c in
        evaluations += 1
        return b + c
    }
    evaluations = 0
    for value in 1...updates { diamond.a.send(value) }
    let perUpdate = Double(evaluations) / Double(updates)
    diamond.dispose()
    return perUpdate
}

// ── RTS world ────────────────────────────────────────────────────────────

/// Structures in the RTS world, and how many of them each tick advances.
let rtsStructures = 60
private let rtsProducing = 10

private struct RtsUnit: Equatable {
    var x: Int32
    var y: Int32
    var facing: UInt8
    var hp: UInt16
}

private struct RtsStructure: Equatable {
    var x: Int32
    var y: Int32
    var hp: UInt16
    var progress: UInt16
}

private struct RtsPlayer: Equatable {
    var credits: Int32
    var power: Int32
}

/// The simulation state of the rts.* cases.
private struct RtsWorld {
    var units: [RtsUnit]
    var structures: [RtsStructure]
    var player: RtsPlayer

    /// `units` units on a 128-wide grid, 60 structures and the player.
    init(units: Int) {
        self.units = (0..<units).map { index in
            RtsUnit(x: Int32(index % 128) * 32, y: Int32(index / 128) * 32, facing: 0, hp: 500)
        }
        structures = (0..<rtsStructures).map { index in
            RtsStructure(x: Int32(index) * 64, y: 0, hp: 1000, progress: 0)
        }
        player = RtsPlayer(credits: 5000, power: 100)
    }
}

/// Moves unit `index` one step at tick `tick`, turns it, and damages one unit
/// in ten.
private func rtsStepUnit(_ unit: inout RtsUnit, _ index: Int, _ tick: Int) {
    let phase = index + tick
    let delta: Int32 = phase % 2 == 0 ? 1 : -1
    unit.x += delta
    unit.y -= delta
    unit.facing = (unit.facing + 1) & 31
    if phase % 10 == 0 { unit.hp -= 1 }
}

/// One simulation tick: every unit moves and turns, one in ten loses a hit
/// point, structures 0 to 9 advance, and the player earns 7 credits.
private func rtsStep(_ world: inout RtsWorld, _ tick: Int) {
    for index in world.units.indices { rtsStepUnit(&world.units[index], index, tick) }
    for index in 0..<rtsProducing { world.structures[index].progress += 1 }
    world.player.credits += 7
}

/// The renderer's sprite list: unit rows, structure rows and the credits.
private final class RtsView {
    var units: [RtsUnit]
    var structures: [RtsStructure]
    var credits: Int32

    init(_ world: RtsWorld) {
        units = world.units
        structures = world.structures
        credits = world.player.credits
    }
}

private func copyRows<Row>(_ source: [Row], into target: inout [Row], count: Int) {
    for index in 0..<count { target[index] = source[index] }
}

private func rtsParams(units: Int, ticks: Int) -> [(String, JSON)] {
    [("units", .int(units)), ("structures", .int(rtsStructures)), ("ticks", .int(ticks))]
}

/// Control without VMx: step, then copy the changed rows into the view buffer.
func rtsPlainCopyCase(units: Int, ticks: Int) -> Case {
    Case(
        id: "rts.plain_copy/units=\(units)",
        params: rtsParams(units: units, ticks: ticks),
        ops: ticks
    ) { iterations in
        var world = RtsWorld(units: units)
        let view = RtsView(world)
        return Round(
            run: {
                for tick in 1...ticks {
                    rtsStep(&world, tick)
                    copyRows(world.units, into: &view.units, count: units)
                    copyRows(world.structures, into: &view.structures, count: rtsProducing)
                    view.credits = world.player.credits
                    spin(iterations)
                }
            },
            teardown: {}
        )
    }
}

/// Which view buffer row a view-model's model goes to.
private enum RtsRow {
    case unit(Int)
    case structure(Int)
    case player
}

private func rowComponent<Row: Equatable>(_ name: String, _ hub: MessageHub, _ row: Row) throws
    -> ComponentVMOf<Row>
{
    try ComponentVMOf<Row>.builder()
        .name(name)
        .services(hub: hub, dispatcher: NullDispatcher.shared)
        .model(row)
        .build()
}

/// One ComponentVMOf per visible row on one hub. A hub subscriber copies each
/// changed model into the view buffer; equal rows publish nothing. Each tick
/// steps the whole world. With every row visible this is design (a), with
/// units 0 to 199 and structures 0 to 19 only design (b).
func rtsViewModelCase(
    family: String, units: Int, ticks: Int, visibleUnits: Int, visibleStructures: Int
) -> Case {
    let unitViewModels = min(units, visibleUnits)
    var params = rtsParams(units: units, ticks: ticks)
    params.append(("view_models", .int(unitViewModels + visibleStructures + 1)))
    return Case(
        id: "rts.\(family)/units=\(units)",
        params: params,
        ops: ticks
    ) { iterations in
        var world = RtsWorld(units: units)
        let view = RtsView(world)
        let hub = MessageHub()
        let unitVms = try (0..<unitViewModels).map { index in
            try rowComponent("unit\(index)", hub, world.units[index])
        }
        let structureVms = try (0..<visibleStructures).map { index in
            try rowComponent("structure\(index)", hub, world.structures[index])
        }
        let playerVm = try rowComponent("player", hub, world.player)
        var rows: [ObjectIdentifier: RtsRow] = [:]
        for (index, vm) in unitVms.enumerated() { rows[ObjectIdentifier(vm)] = .unit(index) }
        for (index, vm) in structureVms.enumerated() {
            rows[ObjectIdentifier(vm)] = .structure(index)
        }
        rows[ObjectIdentifier(playerVm)] = .player
        let vms: [ComponentVMBase] = unitVms + structureVms + [playerVm]
        for vm in vms { try vm.construct() }
        let rowOf = rows
        let subscription = hub.messages.sink { message in
            guard let changed = message as? PropertyChangedMessage, changed.propertyName == "model",
                let row = rowOf[ObjectIdentifier(changed.senderObject)]
            else { return }
            switch row {
            case let .unit(index): view.units[index] = unitVms[index].model
            case let .structure(index): view.structures[index] = structureVms[index].model
            case .player: view.credits = playerVm.model.credits
            }
        }
        return Round(
            run: {
                for tick in 1...ticks {
                    rtsStep(&world, tick)
                    for index in unitVms.indices { unitVms[index].model = world.units[index] }
                    for index in structureVms.indices {
                        structureVms[index].model = world.structures[index]
                    }
                    playerVm.model = world.player
                    spin(iterations)
                }
            },
            teardown: {
                subscription.cancel()
                for vm in vms { vm.dispose() }
                hub.dispose()
            }
        )
    }
}

/// A tick's change set: the index and new row of each changed unit and structure.
private final class RtsChangeSet {
    var units: [(Int, RtsUnit)] = []
    var structures: [(Int, RtsStructure)] = []
}

private final class RtsSender {}

/// One tick in one pass: steps each unit and producing structure, appends its
/// new row to the change set, and adds the credits.
private func rtsStepRecording(
    _ world: inout RtsWorld, _ tick: Int,
    _ units: inout [(Int, RtsUnit)], _ structures: inout [(Int, RtsStructure)]
) {
    units.removeAll(keepingCapacity: true)
    structures.removeAll(keepingCapacity: true)
    for index in world.units.indices {
        rtsStepUnit(&world.units[index], index, tick)
        units.append((index, world.units[index]))
    }
    for index in 0..<rtsProducing {
        world.structures[index].progress += 1
        structures.append((index, world.structures[index]))
    }
    world.player.credits += 7
}

private func applyChanges<Row>(_ changes: [(Int, Row)], to rows: inout [Row]) {
    for (index, row) in changes { rows[index] = row }
}

/// Design (c): one pass steps the world and records the changed rows in a
/// plain change set, one hub message tells the subscriber to apply it, and
/// only the credits have a view-model, on its own hub.
func rtsStoreChangeSetCase(units: Int, ticks: Int) -> Case {
    let tickMessage: any Message = PropertyChangedMessage(
        sender: RtsSender(), senderName: "world", propertyName: "tick")
    return Case(
        id: "rts.store_change_set/units=\(units)",
        params: rtsParams(units: units, ticks: ticks),
        ops: ticks
    ) { iterations in
        var world = RtsWorld(units: units)
        let view = RtsView(world)
        let changes = RtsChangeSet()
        changes.units.reserveCapacity(units)
        changes.structures.reserveCapacity(rtsProducing)
        let hub = MessageHub()
        let subscription = hub.messages.sink { message in
            guard let changed = message as? PropertyChangedMessage, changed.propertyName == "tick"
            else { return }
            applyChanges(changes.units, to: &view.units)
            applyChanges(changes.structures, to: &view.structures)
        }
        let creditsHub = MessageHub()
        let credits = try rowComponent("credits", creditsHub, world.player)
        try credits.construct()
        return Round(
            run: {
                for tick in 1...ticks {
                    rtsStepRecording(&world, tick, &changes.units, &changes.structures)
                    hub.send(tickMessage)
                    credits.model = world.player
                    spin(iterations)
                }
            },
            teardown: {
                subscription.cancel()
                credits.dispose()
                creditsHub.dispose()
                hub.dispose()
            }
        )
    }
}
