//
// TokenPagedCleanupItemTests.swift — COL-079..COL-081 stubs.
//
// The cleanupItem behavior lands in #1627 PR 1b. Until then each stub is
// skipped, so the ID is catalogued without claiming a pass.
//
import XCTest

final class TokenPagedCleanupItemTests: XCTestCase {
    /// COL-079 — cleanupItem runs once for each displaced and each held item
    func testCol079CleanupItemRunsOncePerDisplacedAndHeldItem() throws {
        throw XCTSkip("COL-079 lands with the Swift cleanupItem implementation (#1627 PR 1b)")
    }

    /// COL-080 — cleanupItem runs once for each fetched item that is not committed
    func testCol080CleanupItemRunsOncePerUncommittedFetchedItem() throws {
        throw XCTSkip("COL-080 lands with the Swift cleanupItem implementation (#1627 PR 1b)")
    }

    /// COL-081 — a failing cleanupItem skips no later cleanup
    func testCol081FailingCleanupItemSkipsNoLaterCleanup() throws {
        throw XCTSkip("COL-081 lands with the Swift cleanupItem implementation (#1627 PR 1b)")
    }
}
