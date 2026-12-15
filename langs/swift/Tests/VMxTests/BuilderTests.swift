//
// Builder conformance tests.
//
// Claimed IDs: BLD-001..004 and BLD-006 here (BLD-005, additive triggers, lives in
// RelayCommandTests).
//
import XCTest

@testable import VMx

final class BuilderTests: XCTestCase {

    /// BLD-001 — every setter returns a new builder instance; the
    /// original is untouched.
    func testBld001BuilderImmutability() {
        let b1 = ComponentVMBuilder().name("a")
        let b2 = b1.name("b")
        // The originals are value types (struct); copies don't share
        // storage. The contract is satisfied by Swift's `struct` copy
        // semantics. We assert by re-building from each: if mutation
        // had leaked, `b1` would build with name "b".
        XCTAssertNoThrow(try b1.withNullServices().build())
        XCTAssertNoThrow(try b2.withNullServices().build())
        let vm1 = try! b1.withNullServices().build()
        let vm2 = try! b2.withNullServices().build()
        XCTAssertEqual(vm1.name, "a")
        XCTAssertEqual(vm2.name, "b")
    }

    /// BLD-002 — missing required field (name) raises
    /// `BuilderValidationError`.
    func testBld002MissingNameThrows() {
        XCTAssertThrowsError(
            try ComponentVMBuilder()
                .withNullServices()
                .build()
        ) { err in
            guard let e = err as? BuilderValidationError else {
                XCTFail("expected BuilderValidationError, got \(err)")
                return
            }
            XCTAssertEqual(e.missingField, "name")
        }
    }

    /// BLD-002 — missing required field (services) raises.
    func testBld002MissingServicesThrows() {
        XCTAssertThrowsError(
            try ComponentVMBuilder().name("x").build()
        ) { err in
            guard let e = err as? BuilderValidationError else {
                XCTFail("expected BuilderValidationError, got \(err)")
                return
            }
            XCTAssertEqual(e.missingField, "services")
        }
    }

    /// BLD-002 — CompositeVMBuilder validates `children` at `build()`
    /// (required-field validation, per spec v2.3.0).
    func testBld002CompositeMissingChildrenThrows() {
        XCTAssertThrowsError(
            try CompositeVM<ComponentVM>.builder()
                .name("c")
                .withNullServices()
                .build()
        ) { err in
            guard let e = err as? BuilderValidationError else {
                XCTFail("expected BuilderValidationError, got \(err)")
                return
            }
            XCTAssertEqual(e.missingField, "children")
        }
    }

    /// BLD-003 — repeated identical Build calls produce equivalent
    /// (but distinct) VMs.
    func testBld003RepeatedBuildEquivalent() throws {
        let b = ComponentVMBuilder().name("x").hint("h").withNullServices()
        let vm1 = try b.build()
        let vm2 = try b.build()
        XCTAssertFalse(vm1 === vm2)
        XCTAssertEqual(vm1.name, vm2.name)
        XCTAssertEqual(vm1.hint, vm2.hint)
        // Catalog BLD-003: vmA.Type == vmB.Type.
        XCTAssertEqual(vm1.type, vm2.type)

        // Catalog BLD-003, modeled variants: vmA.Model == vmB.Model.
        let modeled = ComponentVMOf<String>.builder().name("m").model("init").withNullServices()
        let modeled1 = try modeled.build()
        let modeled2 = try modeled.build()
        XCTAssertFalse(modeled1 === modeled2)
        XCTAssertEqual(modeled1.model, modeled2.model)
        XCTAssertEqual(modeled1.model, "init")
    }

    /// BLD-004 — field defaults applied when not set: `hint` defaults to
    /// empty, lifecycle starts at `.destructed`, and `withNullServices`
    /// wires both null services in one go.
    func testBld004FieldDefaults() throws {
        let vm = try ComponentVMBuilder()
            .name("x")
            .withNullServices()
            .build()
        XCTAssertEqual(vm.hint, "")
        // Catalog BLD-004: Type is the type derived from the VM class.
        XCTAssertEqual(vm.type, .component)
        // Catalog BLD-004: Parent == null, read through the ownership back-reference.
        XCTAssertNil(vm._ownershipParent)
        XCTAssertEqual(vm.status, .destructed)
        // Constructing succeeds via the null hub & dispatcher.
        try vm.construct()
        XCTAssertEqual(vm.status, .constructed)
    }

    /// BLD-006 — common VM options factories delegate to builder validation
    /// and defaults.
    func testBld006OptionsFactoriesMatchBuilderSemantics() throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared

        let component = try ComponentVM.create(
            ComponentVMOptions(
                name: "component",
                hint: "h",
                hub: hub,
                dispatcher: dispatcher
            ))
        XCTAssertEqual(component.name, "component")
        XCTAssertEqual(component.hint, "h")
        XCTAssertEqual(component.type, .component)

        let modeled = try ComponentVMOf<String>.create(
            ComponentVMOfOptions(
                name: "modeled",
                model: "m",
                hub: hub,
                dispatcher: dispatcher
            ))
        XCTAssertEqual(modeled.model, "m")

        let child = try ComponentVM.create(
            ComponentVMOptions(
                name: "child",
                hub: hub,
                dispatcher: dispatcher
            ))
        let composite = try CompositeVM<ComponentVM>.create(
            CompositeVMOptions(
                name: "composite",
                hub: hub,
                dispatcher: dispatcher,
                children: { [child] }
            ))
        try composite.construct()
        XCTAssertEqual(composite.status, .constructed)
        XCTAssertEqual(composite.count, 1)

        let group = try GroupVM<ComponentVM>.create(
            GroupVMOptions(
                name: "group",
                hub: hub,
                dispatcher: dispatcher,
                children: { [] }
            ))
        XCTAssertEqual(group.type, .group)

        XCTAssertThrowsError(
            try ComponentVM.create(ComponentVMOptions(hub: hub, dispatcher: dispatcher))
        ) { err in
            guard let e = err as? BuilderValidationError else {
                XCTFail("expected BuilderValidationError, got \(err)")
                return
            }
            XCTAssertEqual(e.missingField, "name")
        }

        let partialFactories: [() throws -> Any] = [
            { try ComponentVM.create(ComponentVMOptions(name: "partial", hub: hub)) },
            {
                try ComponentVMOf<String>.create(
                    ComponentVMOfOptions(name: "partial", model: "m", hub: hub))
            },
            {
                try CompositeVM<ComponentVM>.create(
                    CompositeVMOptions(name: "partial", hub: hub, children: { [] }))
            },
            {
                try GroupVM<ComponentVM>.create(
                    GroupVMOptions(name: "partial", hub: hub, children: { [] }))
            },
            { try ComponentVM.create(ComponentVMOptions(name: "partial", dispatcher: dispatcher)) },
            {
                try ComponentVMOf<String>.create(
                    ComponentVMOfOptions(name: "partial", model: "m", dispatcher: dispatcher))
            },
            {
                try CompositeVM<ComponentVM>.create(
                    CompositeVMOptions(name: "partial", dispatcher: dispatcher, children: { [] }))
            },
            {
                try GroupVM<ComponentVM>.create(
                    GroupVMOptions(name: "partial", dispatcher: dispatcher, children: { [] }))
            },
        ]
        for factory in partialFactories {
            XCTAssertThrowsError(try factory()) { error in
                guard let validation = error as? BuilderValidationError else {
                    XCTFail("expected BuilderValidationError, got \(error)")
                    return
                }
                XCTAssertEqual(validation.missingField, "services")
            }
        }

        XCTAssertThrowsError(try ComponentVM.create(ComponentVMOptions(hub: hub))) { error in
            XCTAssertEqual((error as? BuilderValidationError)?.missingField, "name")
        }
    }

    /// BLD-001 / BLD-004 / BLD-006 — `destructOrder(_:)` on the group,
    /// composite and modeled composite builders returns a new builder, the
    /// original keeps the `.insertion` default, and the options field
    /// (default `.insertion`) reaches the built VM (ADR-0161).
    func testBld001DestructOrderSetterAndOptionsField() throws {
        let group = GroupVM<ComponentVM>.builder()
            .name("g").withNullServices().children { [] }
        let reversedGroup = group.destructOrder(.reverse)
        XCTAssertEqual(try group.build().destructOrder, .insertion)
        XCTAssertEqual(try reversedGroup.build().destructOrder, .reverse)
        XCTAssertEqual(
            try reversedGroup.destructOrder(.insertion).build().destructOrder, .insertion)

        let composite = CompositeVM<ComponentVM>.builder()
            .name("p").withNullServices().children { [] }
        let reversedComposite = composite.destructOrder(.reverse)
        XCTAssertEqual(try composite.build().destructOrder, .insertion)
        XCTAssertEqual(try reversedComposite.build().destructOrder, .reverse)

        let modeled = CompositeVMOf<String, ComponentVM>.builder()
            .name("m").withNullServices()
            .childrenModels { [] }
            .childModelToChildViewModel { name in
                try! ComponentVM.builder().name(name).withNullServices().build()
            }
        let reversedModeled = modeled.destructOrder(.reverse)
        XCTAssertEqual(try modeled.build().destructOrder, .insertion)
        XCTAssertEqual(try reversedModeled.build().destructOrder, .reverse)

        let hub = NullMessageHub.shared
        let dispatcher = NullDispatcher.shared
        XCTAssertEqual(GroupVMOptions<ComponentVM>().destructOrder, .insertion)
        XCTAssertEqual(CompositeVMOptions<ComponentVM>().destructOrder, .insertion)
        XCTAssertEqual(
            try GroupVM<ComponentVM>.create(
                GroupVMOptions(
                    name: "g", hub: hub, dispatcher: dispatcher, children: { [] }
                )
            ).destructOrder, .insertion)
        XCTAssertEqual(
            try GroupVM<ComponentVM>.create(
                GroupVMOptions(
                    name: "g", hub: hub, dispatcher: dispatcher, children: { [] },
                    destructOrder: .reverse
                )
            ).destructOrder, .reverse)
        XCTAssertEqual(
            try CompositeVM<ComponentVM>.create(
                CompositeVMOptions(
                    name: "p", hub: hub, dispatcher: dispatcher, children: { [] }
                )
            ).destructOrder, .insertion)
        XCTAssertEqual(
            try CompositeVM<ComponentVM>.create(
                CompositeVMOptions(
                    name: "p", hub: hub, dispatcher: dispatcher, children: { [] },
                    destructOrder: .reverse
                )
            ).destructOrder, .reverse)
    }
}
