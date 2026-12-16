//
// AggregateVM6Builder<C1..C6> — immutable fluent builder.
//
import Foundation

public struct AggregateVM6Builder<
    C1: ComponentVMBase, C2: ComponentVMBase,
    C3: ComponentVMBase, C4: ComponentVMBase,
    C5: ComponentVMBase, C6: ComponentVMBase
> {
    private var core = VMBuilderCore()
    private var _factory1: (() -> C1)?
    private var _factory2: (() -> C2)?
    private var _factory3: (() -> C3)?
    private var _factory4: (() -> C4)?
    private var _factory5: (() -> C5)?
    private var _factory6: (() -> C6)?

    public init() {}

    public func name(_ v: String) -> Self {
        var c = self
        c.core.name = v
        return c
    }
    public func hint(_ v: String) -> Self {
        var c = self
        c.core.hint = v
        return c
    }
    public func services(hub: MessageHubProtocol, dispatcher: Dispatcher) -> Self {
        var c = self
        c.core.hub = hub
        c.core.dispatcher = dispatcher
        return c
    }
    public func component1(_ f: @escaping () -> C1) -> Self {
        var c = self
        c._factory1 = f
        return c
    }
    public func component2(_ f: @escaping () -> C2) -> Self {
        var c = self
        c._factory2 = f
        return c
    }
    public func component3(_ f: @escaping () -> C3) -> Self {
        var c = self
        c._factory3 = f
        return c
    }
    public func component4(_ f: @escaping () -> C4) -> Self {
        var c = self
        c._factory4 = f
        return c
    }
    public func component5(_ f: @escaping () -> C5) -> Self {
        var c = self
        c._factory5 = f
        return c
    }
    public func component6(_ f: @escaping () -> C6) -> Self {
        var c = self
        c._factory6 = f
        return c
    }
    public func withNullServices() -> Self {
        services(hub: NullMessageHub.shared, dispatcher: NullDispatcher.shared)
    }

    public func build() throws -> AggregateVM6<C1, C2, C3, C4, C5, C6> {
        let name = try core.requireName()
        let (hub, dispatcher) = try core.requireServices()
        guard let f1 = _factory1 else { throw BuilderValidationError(missingField: "component1") }
        guard let f2 = _factory2 else { throw BuilderValidationError(missingField: "component2") }
        guard let f3 = _factory3 else { throw BuilderValidationError(missingField: "component3") }
        guard let f4 = _factory4 else { throw BuilderValidationError(missingField: "component4") }
        guard let f5 = _factory5 else { throw BuilderValidationError(missingField: "component5") }
        guard let f6 = _factory6 else { throw BuilderValidationError(missingField: "component6") }
        return AggregateVM6<C1, C2, C3, C4, C5, C6>(
            name: name, hint: core.hint,
            hub: hub, dispatcher: dispatcher,
            factory1: f1, factory2: f2, factory3: f3,
            factory4: f4, factory5: f5, factory6: f6
        )
    }
}
