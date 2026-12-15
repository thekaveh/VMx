//
// Forwarding-decorator conformance tests.
//
// Claimed IDs: FWD-001 (transparent delegation of every member to the wrapped
// VM), FWD-002 (selective override replaces a single behavior), FWD-003
// (ForwardingCompositeVM forwards iteration in wrapped order), FWD-004
// (one underlying identity transfers between containers), and FWD-005
// (owned resources register on the wrapped component). Mirrors
// langs/typescript/tests/conformance/forwarding.test.ts.
//
// Swift port note (recorded in ADR-0059 §2.1): the TS FWD-002
// scenario overrides `hint`, but Swift `hint` is a non-overridable `public let`
// on `ComponentVMBase`. `modeledHint` is the closest overridable computed
// analog, so the Swift FWD-002 overrides `modeledHint`. `name`/`hint` never
// diverge because they are immutable and copied from the wrapped at init.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest
@testable import VMx

// ── Decorator subclasses under test (file scope, matching the codebase test
//    convention of `private final class` helpers) ─────────────────────────

/// Pass-through decorator: overrides nothing, so every member delegates.
private final class NoopForwardingComponent: ForwardingComponentVM<String> {}

/// Selective override: replaces exactly one behavior (`modeledHint`); every
/// other member keeps delegating.
private final class OverrideModeledHintForwarding: ForwardingComponentVM<String> {
    override var modeledHint: String { "OVERRIDE" }
}

/// Pass-through composite decorator: overrides nothing.
private final class NoopForwardingComposite: ForwardingCompositeVM<ComponentVM> {}

final class ForwardingTests: XCTestCase {

    private func makeInner(
        name: String = "inner",
        hint: String = "inner-hint",
        model: String = "inner-model"
    ) -> ComponentVMOf<String> {
        try! ComponentVMOf<String>.builder()
            .name(name)
            .hint(hint)
            .model(model)
            .withNullServices()
            .build()
    }

    private func leaf(_ name: String) -> ComponentVM {
        try! ComponentVM.builder().name(name).withNullServices().build()
    }

    // ── FWD-001 ─────────────────────────────────────────────────────────

    /// FWD-001 — ForwardingComponentVM delegates every overridable member to
    /// the wrapped instance (transparent decorator). Mirrors forwarding.test.ts
    /// FWD-001.
    func testFwd001DelegatesEveryMemberToWrapped() throws {
        let inner = makeInner()
        let fwd = NoopForwardingComponent(inner)

        // Identity / state / model read-through.
        XCTAssertEqual(fwd.name, inner.name)
        XCTAssertEqual(fwd.hint, inner.hint)
        XCTAssertEqual(fwd.type, inner.type)
        XCTAssertEqual(fwd.status, inner.status)
        XCTAssertEqual(fwd.isConstructed, inner.isConstructed)
        XCTAssertEqual(fwd.isCurrent, inner.isCurrent)
        XCTAssertEqual(fwd.model, inner.model)
        XCTAssertEqual(fwd.modeledHint, inner.modeledHint)

        // Command forwarders delegate to the SAME inner command instances.
        XCTAssertTrue(fwd.selectCommand === inner.selectCommand)
        XCTAssertTrue(fwd.deselectCommand === inner.deselectCommand)
        XCTAssertTrue(fwd.selectNextCommand === inner.selectNextCommand)
        XCTAssertTrue(fwd.selectPreviousCommand === inner.selectPreviousCommand)
        XCTAssertTrue(fwd.reconstructCommand === inner.reconstructCommand)

        // Lifecycle + selection predicates delegate to the wrapped VM.
        XCTAssertEqual(fwd.canConstruct(), inner.canConstruct())
        XCTAssertEqual(fwd.canDestruct(), inner.canDestruct())
        XCTAssertEqual(fwd.canReconstruct(), inner.canReconstruct())
        XCTAssertEqual(fwd.canSelect(), inner.canSelect())
        XCTAssertEqual(fwd.canDeselect(), inner.canDeselect())

        // Lifecycle mutators call through to the wrapped VM, observed via inner
        // state (legal order: construct → reconstruct → destruct → dispose).
        try fwd.construct()
        XCTAssertTrue(inner.isConstructed)
        XCTAssertTrue(fwd.isConstructed)

        try fwd.reconstruct()
        XCTAssertEqual(inner.status, .constructed)

        try fwd.destruct()
        XCTAssertEqual(inner.status, .destructed)

        fwd.dispose()
        XCTAssertEqual(inner.status, .disposed)
    }

    /// FWD-001 — model write-through: setting the decorator's `model` mutates
    /// the wrapped instance (the setter delegates too).
    func testFwd001ModelWriteThrough() throws {
        let inner = makeInner(model: "before")
        let fwd = NoopForwardingComponent(inner)

        fwd.model = "after"
        XCTAssertEqual(inner.model, "after")
        XCTAssertEqual(fwd.model, "after")
    }

    /// FWD-001 — ownership registration is delegated, so disposing the wrapped
    /// instance runs cleanup registered through the decorator exactly once.
    func testFwd001ForwardsOwnedCleanup() {
        let inner = makeInner()
        let fwd = NoopForwardingComponent(inner)
        var cleanupCount = 0

        fwd.own { cleanupCount += 1 }
        inner.dispose()
        fwd.dispose()

        XCTAssertEqual(cleanupCount, 1)
    }

    /// FWD-005 — decorators register owned resources on the wrapped component:
    /// nested decorators share its LIFO order, registration after disposal
    /// releases at once, and repeated disposal releases nothing more.
    func testFwd005DecoratorsRegisterOwnedResourcesOnTheWrappedComponent() throws {
        let inner = makeInner()
        let first = NoopForwardingComponent(inner)
        let second = NoopForwardingComponent(first)
        var released: [String] = []
        first.own { released.append("r1") }
        second.own { released.append("r2") }
        try inner.construct()

        second.dispose()

        XCTAssertEqual(inner.status, .disposed)
        XCTAssertEqual(released, ["r2", "r1"])

        first.own { released.append("r3") }
        XCTAssertEqual(released, ["r2", "r1", "r3"])

        first.dispose()
        second.dispose()
        inner.dispose()
        XCTAssertEqual(released, ["r2", "r1", "r3"])
    }

    /// FWD-005 — disposing the wrapped component directly releases resources
    /// registered through its decorators.
    func testFwd005DisposingTheWrappedComponentReleasesDecoratorResources() {
        let inner = makeInner()
        let first = NoopForwardingComponent(inner)
        let second = NoopForwardingComponent(first)
        var released: [String] = []
        first.own { released.append("r1") }
        second.own { released.append("r2") }

        inner.dispose()

        XCTAssertEqual(released, ["r2", "r1"])
        second.dispose()
        XCTAssertEqual(released, ["r2", "r1"])
    }

    func testForwardingComponentIsTransparentContainerChild() throws {
        let inner = makeInner()
        let forwarding = NoopForwardingComponent(inner)
        let composite = try CompositeVM<NoopForwardingComponent>.builder()
            .name("root")
            .children { [] }
            .withNullServices()
            .build()

        composite.add(forwarding)
        try composite.construct()
        forwarding.selectCommand.execute()

        XCTAssertTrue(composite.current === forwarding)
        XCTAssertTrue(forwarding.isCurrent)
        XCTAssertTrue(inner.isCurrent)
    }

    /// FWD-004 — attaching a decorator around an already-owned component moves
    /// that one underlying identity, including through a group and a later
    /// decorator reparenting operation.
    func testFwd004ForwardingComponentTransfersOneUnderlyingOwner() throws {
        let inner = makeInner()
        let oldParent = try CompositeVM<ComponentVMOf<String>>.builder()
            .name("old").withNullServices().children { [] }.build()
        let group = try GroupVM<NoopForwardingComponent>.builder()
            .name("group").withNullServices().children { [] }.build()
        let destination = try CompositeVM<NoopForwardingComponent>.builder()
            .name("destination").withNullServices().children { [] }.build()
        try oldParent.addResult(inner).get()
        let forwarding = NoopForwardingComponent(inner)

        try group.addResult(forwarding).get()

        XCTAssertEqual(oldParent.count, 0)
        XCTAssertEqual(group.count, 1)
        XCTAssertTrue(group.at(0) === forwarding)

        let alternateForwarding = NoopForwardingComponent(inner)
        try destination.addResult(alternateForwarding).get()
        try destination.construct()
        alternateForwarding.selectCommand.execute()

        XCTAssertEqual(group.count, 0)
        XCTAssertEqual(destination.count, 1)
        XCTAssertTrue(destination.at(0) === alternateForwarding)
        XCTAssertTrue(destination.current === alternateForwarding)
        XCTAssertTrue(inner.isCurrent)

        try group.addResult(forwarding).get()

        XCTAssertEqual(destination.count, 0)
        XCTAssertNil(destination.current)
        XCTAssertEqual(group.count, 1)
        XCTAssertTrue(group.at(0) === forwarding)

        let nested = NoopForwardingComponent(forwarding)
        try destination.addResult(nested).get()
        let finalAlias = NoopForwardingComponent(inner)
        try group.addResult(finalAlias).get()

        XCTAssertEqual(destination.count, 0)
        XCTAssertEqual(group.count, 1)
        XCTAssertTrue(group.at(0) === finalAlias)

        try destination.addResult(nested).get()
        XCTAssertEqual(group.count, 0)
        XCTAssertEqual(destination.count, 1)
        XCTAssertTrue(destination.at(0) === nested)

        let duplicateComposite = try CompositeVM<NoopForwardingComponent>.builder()
            .name("duplicate-composite").withNullServices()
            .children { [NoopForwardingComponent(inner), NoopForwardingComponent(inner)] }
            .build()
        let duplicateGroup = try GroupVM<NoopForwardingComponent>.builder()
            .name("duplicate-group").withNullServices()
            .children { [NoopForwardingComponent(inner), NoopForwardingComponent(inner)] }
            .build()

        XCTAssertThrowsError(try duplicateComposite.construct())
        XCTAssertThrowsError(try duplicateGroup.construct())
    }

    // ── FWD-002 ─────────────────────────────────────────────────────────

    /// FWD-002 — a selective override replaces a single behavior while every
    /// other member keeps delegating to the wrapped VM. The Swift override
    /// targets `modeledHint` (the overridable computed analog of the TS `hint`
    /// override — `hint` is a non-overridable `let` in Swift). Mirrors the
    /// intent of forwarding.test.ts FWD-002.
    func testFwd002SelectiveOverrideReplacesSingleBehavior() throws {
        let inner = try ComponentVMOf<String>.builder()
            .name("inner")
            .hint("inner-hint")
            .model("m")
            .modeledHinter { $0.uppercased() }   // inner.modeledHint == "M"
            .withNullServices()
            .build()

        let fwd = OverrideModeledHintForwarding(inner)

        // Overridden member returns the override value; the wrapped is unchanged.
        XCTAssertEqual(fwd.modeledHint, "OVERRIDE")
        XCTAssertEqual(inner.modeledHint, "M")

        // All other members still delegate to the wrapped VM unchanged.
        XCTAssertEqual(fwd.name, inner.name)
        XCTAssertEqual(fwd.hint, inner.hint)
        XCTAssertEqual(fwd.type, inner.type)
        XCTAssertEqual(fwd.isConstructed, inner.isConstructed)
        XCTAssertEqual(fwd.status, inner.status)
        XCTAssertEqual(fwd.isCurrent, inner.isCurrent)
        XCTAssertEqual(fwd.model, inner.model)

        // Commands still delegate (same instances as the wrapped VM's).
        XCTAssertTrue(fwd.selectCommand === inner.selectCommand)
        XCTAssertTrue(fwd.deselectCommand === inner.deselectCommand)
        XCTAssertTrue(fwd.selectNextCommand === inner.selectNextCommand)
        XCTAssertTrue(fwd.selectPreviousCommand === inner.selectPreviousCommand)
        XCTAssertTrue(fwd.reconstructCommand === inner.reconstructCommand)
    }

    // ── FWD-003 ─────────────────────────────────────────────────────────

    /// FWD-003 — ForwardingCompositeVM forwards iteration: iterating the
    /// decorator yields the wrapped composite's children in order, and
    /// `count`/`at(_:)` forward too. Mirrors forwarding.test.ts FWD-003.
    func testFwd003ForwardsIteration() throws {
        let vm1 = leaf("vm1")
        let vm2 = leaf("vm2")
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("composite")
            .withNullServices()
            .children { [vm1, vm2] }
            .build()
        try composite.construct()

        let fwd = NoopForwardingComposite(composite)

        // Iteration forwards to the wrapped's children in order.
        let items = Array(fwd)
        XCTAssertEqual(items.count, 2)
        XCTAssertTrue(items[0] === vm1)
        XCTAssertTrue(items[1] === vm2)

        // count / at(_:) forward to the wrapped.
        XCTAssertEqual(fwd.count, composite.count)
        XCTAssertTrue(fwd.at(0) === vm1)
        XCTAssertTrue(fwd.at(1) === vm2)
    }

    /// ForwardingCompositeVM forwards the typed component-selection surface to
    /// the wrapped composite. Regression: the decorator's own (empty) base
    /// children previously made canSelectComponent → false and selectComponent /
    /// deselectComponent throw CompositeMembershipError for every legitimate
    /// wrapped child (parity with Python/C#/TS, which forward these).
    func testForwardingCompositeForwardsComponentSelection() throws {
        let vm1 = leaf("vm1")
        let vm2 = leaf("vm2")
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("composite")
            .withNullServices()
            .children { [vm1, vm2] }
            .build()
        try composite.construct()

        let fwd = NoopForwardingComposite(composite)

        XCTAssertTrue(fwd.canSelectComponent(vm1),
                      "a constructed wrapped child is selectable through the decorator")
        try fwd.selectComponent(vm1)
        XCTAssertTrue(composite.current === vm1, "selectComponent forwards to the wrapped")
        XCTAssertTrue(fwd.current === vm1)

        try fwd.deselectComponent(vm1)
        XCTAssertNil(composite.current, "deselectComponent forwards to the wrapped")
    }

    /// FWD-003 — membership subscriptions and batch coalescing observe the
    /// wrapped collection rather than the decorator's empty inherited storage.
    func testFwd003ForwardingCompositeForwardsMembershipAndBatching() throws {
        let vm1 = leaf("vm1")
        let vm2 = leaf("vm2")
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("composite")
            .children { [] }
            .withNullServices()
            .build()
        let fwd = NoopForwardingComposite(composite)
        var membershipChanges = 0
        let subscription = fwd.subscribeMembership { membershipChanges += 1 }

        let batch = fwd.batchUpdate()
        fwd.add(vm1)
        fwd.add(vm2)
        XCTAssertEqual(membershipChanges, 0)
        batch.dispose()

        XCTAssertEqual(membershipChanges, 1)
        XCTAssertEqual(fwd.snapshot().count, 2)
        XCTAssertTrue(fwd.at(0) === vm1)
        XCTAssertTrue(fwd.at(1) === vm2)
        subscription.cancel()
    }

    /// FWD-001 — a disposed wrapper does not change its parent's selection.
    /// Disposing the current wrapper clears the parent's `current` once
    /// (spec/06 §4.3 rule 9, ADR-0189); later selection calls stay inert.
    func testFwd001DisposedWrapperSelectionIsInert() throws {
        func inner(_ name: String) throws -> ComponentVMOf<String> {
            try ComponentVMOf<String>.builder().name(name).model("").withNullServices().build()
        }
        let wrapper = ForwardingComponentVM(try inner("w"))
        let other = ForwardingComponentVM(try inner("o"))
        let parent = try CompositeVM<ForwardingComponentVM<String>>.builder()
            .name("c").withNullServices().children { [] }.build()
        parent.add(wrapper)
        parent.add(other)
        try parent.construct()
        parent.current = wrapper
        wrapper.dispose()
        other.dispose()

        XCTAssertFalse(wrapper.canDeselect())
        wrapper.deselect()
        other.select()

        XCTAssertNil(parent.current)
        XCTAssertFalse(wrapper.isCurrent)
        XCTAssertFalse(other.isCurrent)
    }

    /// FWD-001 — a selected, destructed forwarding child can still be
    /// deselected: `canDeselect()` follows spec/05 §6 (not disposed, parented,
    /// current) and agrees with `deselect()` and `deselectCommand`.
    func testFwd001DestructedSelectedWrapperCanDeselect() throws {
        let inner = try ComponentVMOf<String>.builder().name("w").model("").withNullServices().build()
        let wrapper = ForwardingComponentVM(inner)
        let parent = try CompositeVM<ForwardingComponentVM<String>>.builder()
            .name("c").withNullServices().children { [] }.build()
        parent.add(wrapper)
        try parent.construct()
        parent.current = wrapper
        try wrapper.destruct()

        XCTAssertEqual(wrapper.status, .destructed)
        XCTAssertTrue(wrapper.canDeselect())
        XCTAssertTrue(wrapper.deselectCommand.canExecute())
        wrapper.deselectCommand.execute()
        XCTAssertNil(parent.current)
        XCTAssertFalse(wrapper.canDeselect())
    }

    // ── Forwarding composite membership (spec/09 §1-2, FWD-002/FWD-004) ──

    private func emptyComposite(_ name: String) -> CompositeVM<ComponentVM> {
        try! CompositeVM<ComponentVM>.builder()
            .name(name).withNullServices().children { [] }.build()
    }

    private func emptyParent(_ name: String) -> CompositeVM<ComponentVMBase> {
        try! CompositeVM<ComponentVMBase>.builder()
            .name(name).withNullServices().children { [] }.build()
    }

    /// FWD-004 — a parent selecting a forwarding composite marks the decorator
    /// current, and deselecting clears it.
    func testFwd004ForwardingCompositeSelectedByParentIsCurrent() throws {
        let parent = emptyParent("parent")
        let decorator = NoopForwardingComposite(emptyComposite("inner"))
        try parent.construct()
        parent.add(decorator)
        try decorator.construct()

        parent.current = decorator

        XCTAssertTrue(parent.current === decorator)
        XCTAssertTrue(decorator.isCurrent)
        XCTAssertTrue(decorator.canDeselect())

        parent.current = nil
        XCTAssertFalse(decorator.isCurrent)
        XCTAssertTrue(decorator.canSelect())

        decorator.selectCommand.execute()
        XCTAssertTrue(parent.current === decorator)
        XCTAssertTrue(decorator.isCurrent)
    }

    /// FWD-004 — adding a forwarding composite to a second parent moves it.
    func testFwd004ForwardingCompositeAddedToSecondParentMoves() throws {
        let first = emptyParent("first")
        let second = emptyParent("second")
        let decorator = NoopForwardingComposite(emptyComposite("inner"))

        first.add(decorator)
        second.add(decorator)

        XCTAssertEqual(first.count, 0)
        XCTAssertEqual(second.count, 1)
    }

    /// FWD-004 — the decorator and its wrapped composite are one ownership
    /// identity: adding the wrapped composite elsewhere moves the decorator out.
    func testFwd004ForwardingCompositeAndWrappedAreOneOwnershipIdentity() throws {
        let first = emptyParent("first")
        let second = emptyParent("second")
        let inner = emptyComposite("inner")
        let decorator = NoopForwardingComposite(inner)

        first.add(decorator)
        second.add(inner)

        XCTAssertEqual(first.count, 0)
        XCTAssertEqual(second.count, 1)
        XCTAssertTrue(second.at(0) === inner)
    }

    /// FWD-001 — destructing and disposing a parent cascade once through the
    /// forwarding composite to the wrapped composite.
    func testFwd001ForwardingCompositeParentCascadesOnce() throws {
        let parent = emptyParent("parent")
        let inner = emptyComposite("inner")
        let decorator = NoopForwardingComposite(inner)
        var cleanups = 0
        inner.own { cleanups += 1 }
        parent.add(decorator)
        try parent.construct()
        XCTAssertEqual(inner.status, .constructed)

        try parent.destruct()
        XCTAssertEqual(inner.status, .destructed)

        parent.dispose()
        XCTAssertEqual(inner.status, .disposed)
        XCTAssertEqual(cleanups, 1)
    }

    // ── Wrapped VM selection through a parented decorator (spec/09 §1) ──

    /// FWD-001 — the wrapped VM's own selection API and commands route through
    /// the decorator's parent and select the decorator; the decorator's
    /// commands are the wrapped VM's commands.
    private func assertWrappedSelectionRoutes(
        child: ComponentVMBase,
        inner: ComponentVMBase,
        file: StaticString = #filePath,
        line: UInt = #line
    ) throws {
        let parent = emptyParent("parent")
        parent.add(child)
        try parent.construct()

        XCTAssertTrue(child.selectCommand === inner.selectCommand, file: file, line: line)
        XCTAssertTrue(child.deselectCommand === inner.deselectCommand, file: file, line: line)
        XCTAssertTrue(inner.canSelect(), file: file, line: line)
        XCTAssertTrue(inner.selectCommand.canExecute(), file: file, line: line)

        inner.select()
        XCTAssertTrue(parent.current === child, file: file, line: line)
        XCTAssertTrue(inner.isCurrent, file: file, line: line)
        XCTAssertFalse(inner.canSelect(), file: file, line: line)
        XCTAssertTrue(inner.canDeselect(), file: file, line: line)

        inner.deselect()
        XCTAssertNil(parent.current, file: file, line: line)
        XCTAssertFalse(inner.isCurrent, file: file, line: line)

        inner.selectCommand.execute()
        XCTAssertTrue(parent.current === child, file: file, line: line)
        inner.deselectCommand.execute()
        XCTAssertNil(parent.current, file: file, line: line)
    }

    func testFwd001WrappedComponentSelectsThroughParentedDecorator() throws {
        let inner = makeInner()
        try assertWrappedSelectionRoutes(child: NoopForwardingComponent(inner), inner: inner)
    }

    func testFwd001WrappedCompositeSelectsThroughParentedDecorator() throws {
        let inner = emptyComposite("inner")
        try assertWrappedSelectionRoutes(child: NoopForwardingComposite(inner), inner: inner)
    }

    func testFwd001DecoratorOfDecoratorRoutesWrappedSelection() throws {
        let inner = makeInner()
        let middle = NoopForwardingComponent(inner)
        let outer = ForwardingComponentVM<String>(middle)
        try assertWrappedSelectionRoutes(child: outer, inner: inner)

        let composite = emptyComposite("inner-composite")
        let middleComposite = NoopForwardingComposite(composite)
        let outerComposite = ForwardingCompositeVM<ComponentVM>(middleComposite)
        try assertWrappedSelectionRoutes(child: outerComposite, inner: composite)
    }

    /// FWD-001 — under a group parent (no selection slot) the wrapped VM stays
    /// unselectable, and an unparented decorator leaves the wrapped VM's own
    /// (parentless) selection behavior unchanged.
    func testFwd001WrappedSelectionUnderGroupAndUnparented() throws {
        let inner = makeInner()
        let decorator = NoopForwardingComponent(inner)
        let group = try GroupVM<ComponentVMBase>.builder()
            .name("group").withNullServices().children { [] }.build()
        group.add(decorator)
        try group.construct()
        XCTAssertFalse(inner.canSelect())
        inner.select()
        XCTAssertFalse(inner.isCurrent)
        XCTAssertFalse(inner.canDeselect())

        _ = group.remove(decorator)
        XCTAssertFalse(inner.canSelect())
        XCTAssertFalse(decorator.canSelect())
        XCTAssertTrue(decorator.selectCommand === inner.selectCommand)
    }

    // ── Decorator notification helpers (#1352) ─────────────────────────

    private func assertHelpersPublishThroughWrapped(
        inner: ComponentVMBase,
        decorator: ComponentVMBase,
        hub: MessageHub
    ) {
        var messages: [PropertyChangedMessage] = []
        let hubCancel = hub.messages
            .compactMap { $0 as? PropertyChangedMessage }
            .sink { messages.append($0) }
        var names: [String] = []
        let localCancel = decorator.propertyChanged.sink { names.append($0) }

        decorator._notifyPropertyChanged("custom")

        XCTAssertEqual(names, ["custom"])
        XCTAssertEqual(messages.count, 1)
        XCTAssertTrue(messages.first?.sender === inner)
        XCTAssertEqual(messages.first?.propertyName, "custom")

        decorator._raisePropertyChanged("local")

        XCTAssertEqual(names, ["custom", "local"])
        XCTAssertEqual(messages.count, 1)

        inner.dispose()
        names.removeAll()
        messages.removeAll()
        decorator._notifyPropertyChanged("after")
        decorator._raisePropertyChanged("after")

        XCTAssertEqual(names, [])
        XCTAssertTrue(messages.isEmpty)
        hubCancel.cancel()
        localCancel.cancel()
    }

    /// FWD-006 — A component decorator's notification helpers act on the
    /// wrapped VM (#1352, ADR-0221): one hub message with the wrapped VM as
    /// sender, one `propertyChanged` emission, nothing after the wrapped VM is
    /// disposed.
    func testFwd006ComponentDecoratorHelpersPublishThroughWrapped() throws {
        let hub = MessageHub()
        let inner = try ComponentVMOf<String>.builder()
            .name("inner")
            .model("m")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let decorator = NoopForwardingComponent(inner)
        assertHelpersPublishThroughWrapped(inner: inner, decorator: decorator, hub: hub)
    }

    /// FWD-006 — The composite decorator follows the same rule (#1352,
    /// ADR-0221).
    func testFwd006CompositeDecoratorHelpersPublishThroughWrapped() throws {
        let hub = MessageHub()
        let inner = try CompositeVM<ComponentVM>.builder()
            .name("inner")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .children { [] }
            .build()
        let decorator = NoopForwardingComposite(inner)
        assertHelpersPublishThroughWrapped(inner: inner, decorator: decorator, hub: hub)
    }

    /// FWD-007 — `whenPropertyChanged` given a two-layer decorator emits the
    /// wrapped VM's write, with the wrapped VM as sender (ADR-0233, ADR-0221).
    func testFwd007WhenPropertyChangedMatchesTwoLayerDecorator() throws {
        let hub = MessageHub()
        let inner = try ComponentVMOf<String>.builder()
            .name("inner")
            .model("m")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let outer = NoopForwardingComponent(NoopForwardingComponent(inner))
        var messages: [PropertyChangedMessage] = []
        let whenCancel = hub.whenPropertyChanged(outer, "model")
            .sink { messages.append($0) }

        outer.model = "updated"

        XCTAssertEqual(messages.count, 1)
        XCTAssertTrue(messages.first?.sender === inner)
        whenCancel.cancel()
    }

    /// FWD-007 — `propertyValueChangedMessagesFor` given a two-layer decorator
    /// emits the wrapped VM's new value (ADR-0233, ADR-0221).
    func testFwd007PropertyValueChangedMatchesTwoLayerDecorator() throws {
        let hub = MessageHub()
        let inner = try ComponentVMOf<String>.builder()
            .name("inner")
            .model("m")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let outer = NoopForwardingComponent(NoopForwardingComponent(inner))
        var values: [String] = []
        let valueCancel = hub.propertyValueChangedMessagesFor(
            outer, "model", getter: { outer.model }
        ).sink { values.append($0) }

        outer.model = "updated"

        XCTAssertEqual(values, ["updated"])
        valueCancel.cancel()
    }

    /// FWD-007 — `subscribeValue` given a two-layer decorator calls back once for
    /// the wrapped VM's write, with the selected value (ADR-0233, ADR-0221).
    func testFwd007SubscribeValueMatchesTwoLayerDecorator() throws {
        let hub = MessageHub()
        let inner = try ComponentVMOf<String>.builder()
            .name("inner")
            .model("m")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let outer = NoopForwardingComponent(NoopForwardingComponent(inner))
        var selected: [(String, String)] = []
        let selectCancel = try subscribeValue(
            outer,
            selector: { $0.model },
            callback: { selected.append(($0, $1)) }
        )

        outer.model = "updated"

        XCTAssertEqual(selected.count, 1)
        XCTAssertEqual(selected.first?.0, "updated")
        XCTAssertEqual(selected.first?.1, "m")
        selectCancel.cancel()
    }

    /// FWD-007 — The same helpers given a two-layer decorator ignore a write by
    /// another VM on the same hub (ADR-0233).
    func testFwd007SenderFilterHelpersIgnoreOtherVMsForTwoLayerDecorator() throws {
        let hub = MessageHub()
        let inner = try ComponentVMOf<String>.builder()
            .name("inner")
            .model("m")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let other = try ComponentVMOf<String>.builder()
            .name("other")
            .model("m")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let outer = NoopForwardingComponent(NoopForwardingComponent(inner))
        var messages: [PropertyChangedMessage] = []
        var values: [String] = []
        var selected: [(String, String)] = []
        let whenCancel = hub.whenPropertyChanged(outer, "model")
            .sink { messages.append($0) }
        let valueCancel = hub.propertyValueChangedMessagesFor(
            outer, "model", getter: { outer.model }
        ).sink { values.append($0) }
        let selectCancel = try subscribeValue(
            outer,
            selector: { $0.model },
            callback: { selected.append(($0, $1)) }
        )

        other.model = "other-updated"

        XCTAssertTrue(messages.isEmpty)
        XCTAssertTrue(values.isEmpty)
        XCTAssertTrue(selected.isEmpty)
        whenCancel.cancel()
        valueCancel.cancel()
        selectCancel.cancel()
    }
}
