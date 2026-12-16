//
// AggregateVM1Builder<C1> — immutable fluent builder for `AggregateVM1`.
//
// See spec/10-builders.md.
//
import Foundation

public struct AggregateVM1Builder<C1: ComponentVMBase> {
    private var core = VMBuilderCore()
    private var _factory1: (() -> C1)?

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
    public func withNullServices() -> Self {
        services(hub: NullMessageHub.shared, dispatcher: NullDispatcher.shared)
    }

    public func build() throws -> AggregateVM1<C1> {
        let name = try core.requireName()
        let (hub, dispatcher) = try core.requireServices()
        guard let f1 = _factory1 else { throw BuilderValidationError(missingField: "component1") }
        return AggregateVM1<C1>(
            name: name, hint: core.hint,
            hub: hub, dispatcher: dispatcher,
            factory1: f1
        )
    }
}
