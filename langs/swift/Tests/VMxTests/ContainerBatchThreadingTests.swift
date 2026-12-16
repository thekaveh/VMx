//
// ContainerBatchThreadingTests.swift — the batch level and dirty flag stay exact
// when batches open, close and receive changes on several threads (#2289;
// spec/06-composite-vm.md §4.1).
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import Foundation
import XCTest

@testable import VMx

final class ContainerBatchThreadingTests: XCTestCase {
    /// Counts deliveries made from several threads.
    private final class Counter: @unchecked Sendable {
        private let lock = NSLock()
        private var value = 0

        func increment() {
            lock.withLock { value += 1 }
        }

        var count: Int {
            lock.withLock { value }
        }
    }

    func testConcurrentOpenAndCloseKeepAnExactDepth() {
        let batch = ContainerBatch()
        let delivered = Counter()
        let threads = 8
        let iterations = 20_000
        let group = DispatchGroup()
        for _ in 0..<threads {
            group.enter()
            DispatchQueue.global().async {
                for _ in 0..<iterations {
                    batch.enter()
                    batch.exit(deliver: { _ in delivered.increment() })
                }
                group.leave()
            }
        }
        group.wait()

        // No change was made inside any of those batches, so nothing is delivered.
        XCTAssertEqual(delivered.count, 0)
        // The depth is back at zero: a change now is delivered at once.
        batch.emit(.reset(), deliver: { _ in delivered.increment() })
        XCTAssertEqual(delivered.count, 1)
    }

    func testChangeRacingTheOutermostCloseIsNeverLost() {
        let batch = ContainerBatch()
        let delivered = Counter()
        let rounds = 20_000
        let other = DispatchGroup()
        other.enter()
        DispatchQueue.global().async {
            for _ in 0..<rounds {
                batch.enter()
                batch.exit(deliver: { _ in delivered.increment() })
            }
            other.leave()
        }
        for _ in 0..<rounds {
            batch.enter()
            batch.emit(.reset(), deliver: { _ in delivered.increment() })
            batch.exit(deliver: { _ in delivered.increment() })
        }
        other.wait()

        // Every change made inside a batch was delivered by some close, so the
        // dirty flag is clear: an empty batch now delivers nothing.
        XCTAssertGreaterThan(delivered.count, 0)
        let beforeEmptyBatch = delivered.count
        batch.enter()
        batch.exit(deliver: { _ in delivered.increment() })
        XCTAssertEqual(delivered.count, beforeEmptyBatch)
    }
}
