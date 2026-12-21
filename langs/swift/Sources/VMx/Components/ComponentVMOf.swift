//
// ComponentVMOf<Model> — modeled leaf viewmodel with a settable model.
//
// Mirrors C#'s `ComponentVM<M>` and TS / Python `ComponentVMOf<M>`.
//
// See spec/05-component-vm.md §Modeled variant.
//
import Foundation

/// Default `modelEquals` predicate for **non-`Equatable`** models.
///
/// HUB-005 requires that setting `model` to a value equal to the current one
/// publishes nothing. `Equatable` models get structural `==` (via the
/// constrained `init` / `build()` overloads). A non-`Equatable` model can't be
/// compared structurally, but if it is a **reference type (class)** we can
/// still suppress the redundant publish when the new model is the *same
/// instance* — matching the reference-identity suppression the C# / Python / TS
/// flavors apply. Non-`Equatable` **value** models (a `struct`/`enum` without
/// an `Equatable` conformance) fall through to "changed" so every set still
/// publishes — pass an explicit `.modelEquals(_:)` for structural suppression.
///
/// `@usableFromInline` so the public `ComponentVMOf.init` can name it as a
/// default-argument value (default args are emitted into the caller's module).
@usableFromInline
func _defaultModelEquals<Model>(_ lhs: Model, _ rhs: Model) -> Bool {
    // Only apply reference identity for actual class instances. A value type
    // would bridge to a freshly-boxed `AnyObject` here (or, for `Int` & friends,
    // to a tagged `NSNumber`), so gating on `is AnyClass` keeps value-model
    // behaviour unchanged — they report "not equal" and publish as before.
    guard type(of: lhs) is AnyClass else { return false }
    return (lhs as AnyObject) === (rhs as AnyObject)
}

public struct ComponentVMOfOptions<Model> {
    public var name: String?
    public var hint: String
    public var model: Model
    public var hub: MessageHubProtocol?
    public var dispatcher: Dispatcher?
    public var modeledHinter: ((Model) -> String)?
    public var modelEquals: ((Model, Model) -> Bool)?
    public var onModelChanged: ((Model) -> Void)?
    public var onConstruct: (() throws -> Void)?
    public var onDestruct: (() throws -> Void)?
    public var background: Bool

    public init(
        name: String? = nil,
        hint: String = "",
        model: Model,
        hub: MessageHubProtocol? = nil,
        dispatcher: Dispatcher? = nil,
        modeledHinter: ((Model) -> String)? = nil,
        modelEquals: ((Model, Model) -> Bool)? = nil,
        onModelChanged: ((Model) -> Void)? = nil,
        onConstruct: (() throws -> Void)? = nil,
        onDestruct: (() throws -> Void)? = nil,
        background: Bool = false
    ) {
        self.name = name
        self.hint = hint
        self.model = model
        self.hub = hub
        self.dispatcher = dispatcher
        self.modeledHinter = modeledHinter
        self.modelEquals = modelEquals
        self.onModelChanged = onModelChanged
        self.onConstruct = onConstruct
        self.onDestruct = onDestruct
        self.background = background
    }
}

open class ComponentVMOf<Model>: ComponentVMBase {
    private var _model: Model
    private let modeledHinter: (Model) -> String
    private let onModelChangedCb: ((Model) -> Void)?
    private var _modeledHint: String
    /// The hint last published as `modeledHint`; a nested assignment publishes it once (ADR-0396).
    private var publishedHint: String
    private let modelEquals: (Model, Model) -> Bool
    /// Counts model replacements, so an outer assignment can detect a nested one (CVM-013).
    private var modelGeneration: UInt64 = 0

    public init(
        name: String,
        hint: String = "",
        initialModel: Model,
        modeledHinter: @escaping (Model) -> String = { _ in "" },
        modelEquals: @escaping (Model, Model) -> Bool = { _defaultModelEquals($0, $1) },
        onModelChanged: ((Model) -> Void)? = nil,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        onConstruct: (() throws -> Void)? = nil,
        onDestruct: (() throws -> Void)? = nil,
        background: Bool = false
    ) {
        self._model = initialModel
        self.modeledHinter = modeledHinter
        self.modelEquals = modelEquals
        self.onModelChangedCb = onModelChanged
        self._modeledHint = modeledHinter(initialModel)
        self.publishedHint = self._modeledHint
        super.init(
            name: name,
            hint: hint,
            hub: hub,
            dispatcher: dispatcher,
            onConstruct: onConstruct,
            onDestruct: onDestruct,
            background: background
        )
    }

    /// Equatable designated initializer — defaults `modelEquals` to `==`,
    /// so a subclass that calls it passes no `modelEquals` argument. (The
    /// builder path gets the same default via the constraint-overloaded
    /// `ComponentVMOfBuilder.build()`; a static `builder()` overload here
    /// made annotation-free call sites ambiguous, which CI caught.)
    public init(
        name: String,
        hint: String = "",
        initialModel: Model,
        modeledHinter: @escaping (Model) -> String = { _ in "" },
        onModelChanged: ((Model) -> Void)? = nil,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        onConstruct: (() throws -> Void)? = nil,
        onDestruct: (() throws -> Void)? = nil,
        background: Bool = false
    ) where Model: Equatable {
        self._model = initialModel
        self.modeledHinter = modeledHinter
        self.modelEquals = (==)
        self.onModelChangedCb = onModelChanged
        self._modeledHint = modeledHinter(initialModel)
        self.publishedHint = self._modeledHint
        super.init(
            name: name,
            hint: hint,
            hub: hub,
            dispatcher: dispatcher,
            onConstruct: onConstruct,
            onDestruct: onDestruct,
            background: background
        )
    }

    open override var type: ViewModelType { .component }

    /// A native node: a read inside a frame is tracked (R15.1). Inside an
    /// evaluation frame an assignment traps (R5.7, R16.7).
    public var model: Model {
        get { _tracked("model", _model) }
        set { _setModel(newValue) }
    }

    /// A native node: a read inside a frame is tracked (R15.1).
    public var modeledHint: String { _tracked("modeledHint", _modeledHint) }

    /// Republish the retained model without running assignment work. The
    /// explicit republish commits the native `model` node first (R15.1,
    /// R15.2); inside an evaluation frame it still delivers and commits
    /// nothing (R16.7).
    open func republishModel() {
        ReactiveLibrary.run(.mutation) {
            _commitNative(["model"], publication: true)
            _notifyPropertyChanged("model")
        }
    }

    /// Internal setter so subclasses (e.g. `ReadonlyComponentVMOf`) can
    /// gate writes while still using the same machinery. An assignment is
    /// one library mutation (R5.7, R15.2).
    func _setModel(_ value: Model) {
        ReactiveLibrary.trap("model assignment")
        ReactiveLibrary.run(.mutation) { _assignModel(value) }
    }

    private func _assignModel(_ value: Model) {
        guard status != .disposed else { return }
        if modelEquals(_model, value) { return }

        // Prepare the hint first. The hinter cannot throw, so nothing is committed
        // before the hint is known; then commit Model and ModeledHint together
        // (spec/05 §3, CVM-013).
        let newHint = modeledHinter(value)
        modelGeneration &+= 1
        let generation = modelGeneration
        let hintChanged = newHint != _modeledHint
        _model = value
        _modeledHint = newHint
        // R15.2: both native nodes commit where they are assigned together,
        // before the `model` send; the helper calls below commit nothing.
        _commitNative(hintChanged ? ["model", "modeledHint"] : ["model"])

        _notifyPropertyChanged("model")

        // A nested assignment from a "model" observer already published the newer
        // hint and callback, so this outer call stops here (CVM-013).
        guard generation == modelGeneration else { return }
        if newHint != publishedHint {
            publishedHint = newHint
            _notifyPropertyChanged("modeledHint")
        }

        onModelChangedCb?(value)
    }

    public static func builder() -> ComponentVMOfBuilder<Model> {
        ComponentVMOfBuilder<Model>()
    }

    /// The builder that `create(_:)` configures from `options`. Each
    /// `create(_:)` overload calls its own `build()` on the result.
    static func _configuredBuilder(
        _ options: ComponentVMOfOptions<Model>
    ) -> ComponentVMOfBuilder<Model> {
        var b = ComponentVMOf<Model>.builder()
            .hint(options.hint)
            .model(options.model)
            .background(options.background)
        if let name = options.name { b = b.name(name) }
        if let hub = options.hub { b = b._optionHub(hub) }
        if let dispatcher = options.dispatcher { b = b._optionDispatcher(dispatcher) }
        if let modeledHinter = options.modeledHinter { b = b.modeledHinter(modeledHinter) }
        if let modelEquals = options.modelEquals { b = b.modelEquals(modelEquals) }
        if let onModelChanged = options.onModelChanged { b = b.onModelChanged(onModelChanged) }
        if let onConstruct = options.onConstruct { b = b.onConstruct(onConstruct) }
        if let onDestruct = options.onDestruct { b = b.onDestruct(onDestruct) }
        return b
    }

    public static func create(_ options: ComponentVMOfOptions<Model>) throws -> ComponentVMOf<Model>
    {
        try ComponentVMOf<Model>._configuredBuilder(options).build()
    }
}

// ─── Equatable `create(_:)` overload ─────────────────────────────────────
//
// When the model conforms to `Equatable`, `ComponentVMOf<M>.create(_:)`
// callers don't need to pass an explicit `.modelEquals(...)` predicate —
// the builder it uses defaults to `==`. The initializer's `==` default is
// in the class body. See `ComponentVMOfBuilder` for details.

extension ComponentVMOf where Model: Equatable {
    public static func create(_ options: ComponentVMOfOptions<Model>) throws -> ComponentVMOf<Model>
    {
        try ComponentVMOf<Model>._configuredBuilder(options).build()
    }
}
