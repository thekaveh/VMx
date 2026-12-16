import Darwin
import Foundation
import VMx

/// Bytes the process holds in malloc, over every zone. ARC frees memory as
/// soon as its last reference goes, so no collection is needed first.
private func bytesInUse() -> Int {
    var stats = malloc_statistics_t()
    malloc_zone_statistics(nil, &stats)
    return Int(stats.size_in_use)
}

/// Bounded memory and queue depth over repeated construct/dispose cycles.
func lifecycleMemoryProbe(batches: Int, cyclesPerBatch: Int) throws -> [(String, JSON)] {
    let hub = MessageHub()
    var delivered = 0
    let subscription = hub.messages.sink { _ in delivered += 1 }
    let message = benchMessage
    var retained: [Int] = []
    retained.reserveCapacity(batches + 1)
    retained.append(bytesInUse())
    var maxQueueDepth = 0
    for _ in 0..<batches {
        try autoreleasepool {
            for cycle in 0..<cyclesPerBatch {
                let vm = try component("probe", hub, cycle)
                try vm.construct()
                vm.dispose()
            }
        }
        let before = delivered
        hub.send(message)
        maxQueueDepth = max(maxQueueDepth, 1 - (delivered - before))
        retained.append(bytesInUse())
    }
    subscription.cancel()
    hub.dispose()
    // The first batch is warm-up (runtime caches and allocator pools); growth
    // is measured across the remaining batches, where a per-cycle leak would
    // accumulate.
    let growth = retained[retained.count - 1] - retained[1]
    let limit = 2 * 1024 * 1024
    return [
        ("cycles", .int(batches * cyclesPerBatch)),
        ("warmup_batches", .int(1)),
        ("retained_bytes_samples", .array(retained.map { .int($0) })),
        ("retained_growth_bytes", .int(growth)),
        ("retained_growth_limit_bytes", .int(limit)),
        ("bounded", .bool(growth < limit && maxQueueDepth == 0)),
        ("max_queue_depth", .int(maxQueueDepth)),
    ]
}
