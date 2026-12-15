//
// AggregateVM2Builder<C1, C2> — immutable fluent builder.
//
import Foundation

public struct AggregateVM2Builder<C1: ComponentVMBase, C2: ComponentVMBase> {
    private var core = VMBuilderCore()
    private var _factory1: (() -> C1)?
    private var _factory2: (() -> C2)?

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
    public func withNullServices() -> Self {
        services(hub: NullMessageHub.shared, dispatcher: NullDispatcher.shared)
    }

    public func build() throws -> AggregateVM2<C1, C2> {
        let name = try core.requireName()
        let (hub, dispatcher) = try core.requireServices()
        guard let f1 = _factory1 else { throw BuilderValidationError(missingField: "component1") }
        guard let f2 = _factory2 else { throw BuilderValidationError(missingField: "component2") }
        return AggregateVM2<C1, C2>(
            name: name, hint: core.hint,
            hub: hub, dispatcher: dispatcher,
            factory1: f1, factory2: f2
        )
    }
}
