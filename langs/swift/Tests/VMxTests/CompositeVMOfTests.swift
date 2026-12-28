//
// CompositeVMOf conformance tests.
//
// Claimed IDs: COMP-007 (modeled composite maps model factory to children),
// COMP-071 (one factory call per committed population).
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest

@testable import VMx

final class CompositeVMOfTests: XCTestCase {

    private struct TestModel: Equatable {
        let id: Int
    }

    /// COMP-007 — Modeled composite maps model factory output to children.
    func testComp007ModeledCompositeChildren() throws {
        let m1 = TestModel(id: 1)
        let m2 = TestModel(id: 2)

        let composite = try CompositeVMOf<TestModel, ComponentVMOf<TestModel>>.builder()
            .name("composite")
            .withNullServices()
            .childrenModels { [m1, m2] }
            .childModelToChildViewModel { model in
                try! ComponentVMOf<TestModel>.builder()
                    .name("vm-\(model.id)")
                    .model(model)
                    .withNullServices()
                    .build()
            }
            .build()

        try composite.construct()

        XCTAssertEqual(composite.count, 2)
        XCTAssertEqual(composite.at(0).model, m1)
        XCTAssertEqual(composite.at(1).model, m2)
    }

    /// COMP-071 — a composite, modeled or not, calls its children factory once
    /// per committed population and keeps its children.
    func testComp071ChildrenFactoryRunsOncePerCommittedPopulation() throws {
        func child(_ model: TestModel) -> ComponentVMOf<TestModel> {
            try! ComponentVMOf<TestModel>.builder()
                .name("vm-\(model.id)")
                .model(model)
                .withNullServices()
                .build()
        }
        var calls = 0
        var modelCalls = 0
        let composite = try CompositeVM<ComponentVMOf<TestModel>>.builder()
            .name("composite")
            .withNullServices()
            .children {
                calls += 1
                return [child(TestModel(id: 1))]
            }
            .build()
        let modeled = try CompositeVMOf<TestModel, ComponentVMOf<TestModel>>.builder()
            .name("modeled")
            .withNullServices()
            .childrenModels {
                modelCalls += 1
                return [TestModel(id: 1)]
            }
            .childModelToChildViewModel { child($0) }
            .build()

        for vm in [composite, modeled] {
            try vm.construct()
            let first = vm.at(0)
            try vm.destruct()
            try vm.construct()
            try vm.reconstruct()
            XCTAssertEqual(vm.count, 1)
            XCTAssertTrue(vm.at(0) === first, "the children stay the same instances")
        }

        XCTAssertEqual(calls, 1)
        XCTAssertEqual(modelCalls, 1)
    }
}
