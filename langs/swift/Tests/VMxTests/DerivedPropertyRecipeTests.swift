// Recipe test for many typed sources (ADR-0357). No conformance ID.
import Combine
import XCTest

@testable import VMx

final class DerivedPropertyRecipeTests: XCTestCase {
    func testSixTypedSourcesRecomputeOnEverySource() throws {
        // docs-snippet:start derived-six-sources
        let name = CurrentValueSubject<String, Never>("ada")
        let count = CurrentValueSubject<Int, Never>(1)
        let tags = CurrentValueSubject<[String], Never>(["x"])
        let pinned = CurrentValueSubject<Bool, Never>(false)
        let year = CurrentValueSubject<Int, Never>(2026)
        let id = CurrentValueSubject<Int, Never>(7)
        let summary = DerivedProperty<String>.from(
            name.combineLatest(count, tags, pinned).eraseToAnyPublisher(),
            year.combineLatest(id).eraseToAnyPublisher(),
            { head, tail in
                "\(head.0.uppercased()):\(head.1 + 1):\(head.2.joined(separator: ",")):\(head.3):\(tail.0):\(tail.1)"
            }
        )
        // docs-snippet:end derived-six-sources

        XCTAssertEqual(try summary.value, "ADA:2:x:false:2026:7")
        count.send(2)
        XCTAssertEqual(try summary.value, "ADA:3:x:false:2026:7")
        id.send(8)
        XCTAssertEqual(try summary.value, "ADA:3:x:false:2026:8")
        summary.dispose()
    }
}
