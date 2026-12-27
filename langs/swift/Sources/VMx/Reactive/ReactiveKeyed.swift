//
// ReactiveKeyed — the keyed resources of a view-model (phase 7, internal):
// `keyedResource` builds an `AsyncResourceVM` member and installs a keyed
// driver for it (R14.1), and `followKey` installs a driver for a resource
// that exists already (R14.2). The driver is in KeyedDriver.swift.
//
// The reaction layer runs with the internal switch of native tracking on
// (proposal §7.1): with it off, `keyedResource` builds and registers the
// resource but installs no driver, and `followKey` returns an inert handle.
// `AsyncResourceVM` is final, so `followKey(self)` has no Swift case (R14.2).
//
extension ComponentVMBase {
    /// A keyed resource (R14.1, §4.5): an `AsyncResourceVM` member of this
    /// view-model, named `name` or `<name of this view-model>:resource`, with
    /// this view-model's hub and dispatcher, `retention` and `cleanupValue`.
    /// Each load runs `load` with the value of `key()`, read untracked when
    /// the load starts. A keyed driver follows `key()` and `enabled()`: with
    /// `autoLoad` the construct starts the first load, a key change reloads,
    /// a disable cancels a load in flight, and the next enable loads it
    /// again (R14.4, R14.6). The resource never loads at its own construct or
    /// cancels at its own destruct (R14.5).
    ///
    /// After the disposal started the resource is disposed at once and no
    /// driver is installed (R11.4, R12.2). Inside an evaluation frame the
    /// call traps (R12.10, §4.5); `_keyedResource` is the throwing form. The
    /// driver keeps `key` and `enabled`, and the resource keeps `load`, so a
    /// closure over this view-model captures `[unowned self]` (§4.5).
    ///
    /// Use a value type for the key. A class key whose `==` compares identity
    /// makes each new key object start a load, and no diagnostic reports it.
    func keyedResource<Key: Equatable, Value>(
        name: String? = nil, key: @escaping () -> Key, load: @escaping (Key) async throws -> Value,
        enabled: (() -> Bool)? = nil, autoLoad: Bool = false, cancelWhenDisabled: Bool = true,
        retryOnEnable: Bool = true, resumeCancelledFirstLoad: Bool = true,
        retention: AsyncResourceRetention = .discardPrevious,
        cleanupValue: ((Value) -> Void)? = nil
    ) -> AsyncResourceVM<Value> {
        let options = KeyedDriverOptions(
            autoLoad: autoLoad, cancelWhenDisabled: cancelWhenDisabled,
            retryOnEnable: retryOnEnable, resumeCancelledFirstLoad: resumeCancelledFirstLoad)
        do {
            return try _keyedResource(
                name: name, key: key, load: load, enabled: enabled, options: options,
                retention: retention, cleanupValue: cleanupValue)
        } catch {
            preconditionFailure(String(describing: error))
        }
    }

    /// A keyed driver for `resource`, which exists already (R14.2, §4.5):
    /// its loader reads its own inputs, and the driver reads `key()` when the
    /// resource enters Loading. Returns the handle that removes the driver
    /// (R12.10); after the disposal started the handle is inert (R12.2).
    /// Otherwise as `keyedResource`. Inside an evaluation frame the call
    /// traps; `_followKey` is the throwing form.
    @discardableResult
    func followKey<Key: Equatable, Value>(
        _ resource: AsyncResourceVM<Value>, key: @escaping () -> Key, enabled: (() -> Bool)? = nil,
        autoLoad: Bool = false, cancelWhenDisabled: Bool = true, retryOnEnable: Bool = true,
        resumeCancelledFirstLoad: Bool = true
    ) -> ReactionHandle {
        let options = KeyedDriverOptions(
            autoLoad: autoLoad, cancelWhenDisabled: cancelWhenDisabled,
            retryOnEnable: retryOnEnable, resumeCancelledFirstLoad: resumeCancelledFirstLoad)
        do {
            return try _followKey(resource, key: key, enabled: enabled, options: options)
        } catch {
            preconditionFailure(String(describing: error))
        }
    }

    /// `keyedResource`, which throws `ReactiveError.write` inside an
    /// evaluation frame and then builds nothing (R12.10, R16.7). The call
    /// runs untracked.
    func _keyedResource<Key: Equatable, Value>(
        name: String?, key: @escaping () -> Key, load: @escaping (Key) async throws -> Value,
        enabled: (() -> Bool)?, options: KeyedDriverOptions,
        retention: AsyncResourceRetention, cleanupValue: ((Value) -> Void)?
    ) throws -> AsyncResourceVM<Value> {
        try ReactiveReactions.refuseInEvaluation("keyedResource()")
        return ReactiveTracking.untracked {
            // The loader tells the driver the key of each load (R14.3); a
            // load without a driver still captures its key.
            weak var driver: KeyedDriver<Value, Key>?
            let resource = AsyncResourceVM<Value>(
                name: name ?? "\(self.name):resource",
                makeLoader: {
                    let startKey = ReactiveTracking.untracked(key)
                    driver?.noteLoadKey(startKey)
                    return { try await load(startKey) }
                },
                hub: hub, dispatcher: dispatcher, hint: "", retention: retention,
                cleanupValue: cleanupValue)
            do {
                try member(resource)
            } catch {
                // A new resource meets no refusal of R11.3, and its final
                // class runs no consumer hook: a throw is a library defect.
                preconditionFailure(String(describing: error))
            }
            let created = KeyedDriver(
                resource: resource, key: key, enabled: enabled, options: options)
            driver = created
            _ = created.install(on: self, "keyedResource()")
            return resource
        }
    }

    /// `followKey`, which throws `ReactiveError.write` inside an evaluation
    /// frame and then installs nothing (R12.10, R16.7). The call runs
    /// untracked.
    func _followKey<Key: Equatable, Value>(
        _ resource: AsyncResourceVM<Value>, key: @escaping () -> Key, enabled: (() -> Bool)?,
        options: KeyedDriverOptions
    ) throws -> ReactionHandle {
        try ReactiveReactions.refuseInEvaluation("followKey()")
        return ReactiveTracking.untracked {
            KeyedDriver(resource: resource, key: key, enabled: enabled, options: options)
                .install(on: self, "followKey()")
        }
    }
}
