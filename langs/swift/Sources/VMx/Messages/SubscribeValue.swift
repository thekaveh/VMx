import Combine

/// Observe selected state from one fixed component using caller-supplied equality.
public func subscribeValue<Source: ComponentVMBase, Value>(
    _ source: Source,
    selector: @escaping (Source) throws -> Value,
    callback: @escaping (Value, Value) throws -> Void,
    isEqual: @escaping (Value, Value) throws -> Bool,
    fireImmediately: Bool = false
) throws -> AnyCancellable {
    // Registered reactive state, trigger (f) (R4.2 f): with native tracking
    // on, the view-model that `source` names is activated before the first
    // selector call. A trigger, unlike `Reactive.activate`, is not refused
    // inside an evaluation frame.
    if Reactive.nativeTracking { ReactiveActivation.activate(source._ownershipIdentity) }
    var current = try selector(source)

    if fireImmediately {
        try callback(current, current)
    }

    // The route delivers only the messages of `source` (spec/03 §7.4). The
    // handler is isolated as `subscribe(_:)` isolates one (HUB-007): an error
    // stays with this subscription, and the selector is not read for other types.
    return source.hub.messages(from: source).sink { message in
        do {
            guard message is PropertyChangedMessage else {
                return
            }

            let next = try selector(source)
            if try isEqual(current, next) {
                return
            }

            let previous = current
            current = next
            try callback(next, previous)
        } catch {
            // HUB-007: the failure stays local to this subscription.
        }
    }
}

/// Observe selected `Equatable` state from one fixed component.
public func subscribeValue<Source: ComponentVMBase, Value: Equatable>(
    _ source: Source,
    selector: @escaping (Source) throws -> Value,
    callback: @escaping (Value, Value) throws -> Void,
    fireImmediately: Bool = false
) throws -> AnyCancellable {
    try subscribeValue(
        source,
        selector: selector,
        callback: callback,
        isEqual: { current, next in current == next },
        fireImmediately: fireImmediately
    )
}
