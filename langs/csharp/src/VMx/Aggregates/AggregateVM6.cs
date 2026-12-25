using VMx.Builders;
using VMx.Components;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Aggregates;

/// <summary>
/// Arity-6 aggregate viewmodel. A fixed tuple of six heterogeneous component VMs.
/// Component slots are populated lazily on construct() by invoking factories
/// provided via the nested builder.
///
/// See spec/08-aggregate-vm.md and ADR-0034.
/// </summary>
/// <typeparam name="VM1">Type of the first component.</typeparam>
/// <typeparam name="VM2">Type of the second component.</typeparam>
/// <typeparam name="VM3">Type of the third component.</typeparam>
/// <typeparam name="VM4">Type of the fourth component.</typeparam>
/// <typeparam name="VM5">Type of the fifth component.</typeparam>
/// <typeparam name="VM6">Type of the sixth component.</typeparam>
public sealed class AggregateVM6<VM1, VM2, VM3, VM4, VM5, VM6> : ComponentVMBase, IAggregateVM6<VM1, VM2, VM3, VM4, VM5, VM6>, IAggregateSlots
    where VM1 : class, IComponentVM
    where VM2 : class, IComponentVM
    where VM3 : class, IComponentVM
    where VM4 : class, IComponentVM
    where VM5 : class, IComponentVM
    where VM6 : class, IComponentVM
{
    private readonly AggregateParent _aggregateParent;
    // Set by the first Dispose(); a later or re-entrant call returns at once.
    private int _disposeRequested;
    private readonly Func<VM1> _factory1;
    private readonly Func<VM2> _factory2;
    private readonly Func<VM3> _factory3;
    private readonly Func<VM4> _factory4;
    private readonly Func<VM5> _factory5;
    private readonly Func<VM6> _factory6;
    private VM1? _component1;
    private VM2? _component2;
    private VM3? _component3;
    private VM4? _component4;
    private VM5? _component5;
    private VM6? _component6;

    IEnumerable<IComponentVM> IAggregateSlots.EnumerateSlots()
    {
        if (_component1 is { } c1) yield return c1;
        if (_component2 is { } c2) yield return c2;
        if (_component3 is { } c3) yield return c3;
        if (_component4 is { } c4) yield return c4;
        if (_component5 is { } c5) yield return c5;
        if (_component6 is { } c6) yield return c6;
    }

    // ── IAggregateVM6<VM1..VM6> ─────────────────────────────────────────────

    // Each slot is a native node of registered reactive state (R15.1).

    /// <inheritdoc/>
    public VM1? Component1
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Component1));
            return _component1;
        }
    }

    /// <inheritdoc/>
    public VM2? Component2
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Component2));
            return _component2;
        }
    }

    /// <inheritdoc/>
    public VM3? Component3
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Component3));
            return _component3;
        }
    }

    /// <inheritdoc/>
    public VM4? Component4
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Component4));
            return _component4;
        }
    }

    /// <inheritdoc/>
    public VM5? Component5
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Component5));
            return _component5;
        }
    }

    /// <inheritdoc/>
    public VM6? Component6
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Component6));
            return _component6;
        }
    }

    // ── IComponentVM.Type ───────────────────────────────────────────────────

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Aggregate;

    /// <summary>The native nodes of this class (R15.1).</summary>
    private protected override string? NativeNodeOf(string name)
        => AggregateParent.IsSlot(name, 6) ? name : base.NativeNodeOf(name);

    // ── Constructor ─────────────────────────────────────────────────────────

    private AggregateVM6(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        Func<VM1> factory1,
        Func<VM2> factory2,
        Func<VM3> factory3,
        Func<VM4> factory4,
        Func<VM5> factory5,
        Func<VM6> factory6)
        : base(name, hint, hub, dispatcher, onConstruct: null, onDestruct: null)
    {
        _factory1 = factory1;
        _factory2 = factory2;
        _factory3 = factory3;
        _factory4 = factory4;
        _factory5 = factory5;
        _factory6 = factory6;
        _aggregateParent = new AggregateParent(this, this);
    }

    // ── Lifecycle overrides ─────────────────────────────────────────────────

    /// <inheritdoc/>
    protected override void OnConstruct()
    {
        // The slot replacement is a selection-input scope (ADR-0242): the scope
        // closes after the slot lock below is released.
        using var selectionScope = SelectionInputScope.Open();
        lock (_aggregateParent)
        {
            // A failed factory disposes the candidates built before it (#1324).
            var built = new List<IComponentVM>(6);
            var next1 = AggregateOwnership.Build(_aggregateParent, built, _factory1);
            var next2 = AggregateOwnership.Build(_aggregateParent, built, _factory2);
            var next3 = AggregateOwnership.Build(_aggregateParent, built, _factory3);
            var next4 = AggregateOwnership.Build(_aggregateParent, built, _factory4);
            var next5 = AggregateOwnership.Build(_aggregateParent, built, _factory5);
            var next6 = AggregateOwnership.Build(_aggregateParent, built, _factory6);
            IComponentVM?[] previous = [_component1, _component2, _component3, _component4, _component5, _component6];
            // On Reconstruct, dispose previous slot instances before overwriting
            // so their hub subscriptions and command Subjects don't leak.
            // Emit Hub message before the local PropertyChanged, matching arities
            // 1–5 and the Python/TS flavors (spec/08 §; relative order is uniform
            // across all aggregate arities).
            if (!AggregateOwnership.Replace(
                _aggregateParent,
                previous,
                [next1, next2, next3, next4, next5, next6],
                () =>
                {
                    _component1 = next1;
                    _component2 = next2;
                    _component3 = next3;
                    _component4 = next4;
                    _component5 = next5;
                    _component6 = next6;
                }, () =>
                {
                    NotifyCommitted(nameof(Component1));
                    NotifyCommitted(nameof(Component2));
                    NotifyCommitted(nameof(Component3));
                    NotifyCommitted(nameof(Component4));
                    NotifyCommitted(nameof(Component5));
                    NotifyCommitted(nameof(Component6));
                })) return;

            CompleteLifecycleHookAfter(TransitionChildrenAsync(
                [next1, next2, next3, next4, next5, next6],
                construct: true));
        }
    }

    /// <inheritdoc/>
    protected override void OnDestruct()
    {
        CompleteLifecycleHookAfter(TransitionChildrenAsync(
            new IComponentVM?[]
            {
                _component1, _component2, _component3,
                _component4, _component5, _component6,
            }.OfType<IComponentVM>(),
            construct: false));
    }

    /// <summary>
    /// Dispose cascade (LIFE-013): dispose each component slot depth-first, then self.
    /// The slots are disposed at the base's admitted-hook boundary (LIFE-015): a
    /// foreign disposal publishes Disposed and disposes no slot while this
    /// aggregate's hook runs. The slot snapshot is taken when the cascade starts,
    /// under the slot lock, so it holds the slots that the last finished slot
    /// replacement committed (spec/08 §4, #1166). A further call is a no-op.
    /// </summary>
#pragma warning disable CA2215 // DisposeWithChildrenFrom runs the base disposal at its hook-lease boundary (LIFE-015).
    public override void Dispose()
#pragma warning restore CA2215
    {
        ReactiveGraph.RefuseInFrame("Dispose()");
        if (Interlocked.Exchange(ref _disposeRequested, 1) != 0) return;
        DisposeWithChildrenFrom(() =>
        {
            lock (_aggregateParent)
                return [_component1, _component2, _component3, _component4, _component5, _component6];
        });
    }

    // ── Builder factory ─────────────────────────────────────────────────────

    /// <summary>Returns a new empty builder for <see cref="AggregateVM6{VM1,VM2,VM3,VM4,VM5,VM6}"/>.</summary>
    public static AggregateVM6Builder Builder() => new();

    // ── Nested builder ──────────────────────────────────────────────────────

    /// <summary>
    /// Immutable fluent builder for <see cref="AggregateVM6{VM1,VM2,VM3,VM4,VM5,VM6}"/>.
    /// Each setter returns a NEW builder instance (BLD-001).
    /// </summary>
    public sealed class AggregateVM6Builder
    {
        private readonly string? _name;
        private readonly string _hint;
        private readonly IMessageHub? _hub;
        private readonly IDispatcher? _dispatcher;
        private readonly Func<VM1>? _factory1;
        private readonly Func<VM2>? _factory2;
        private readonly Func<VM3>? _factory3;
        private readonly Func<VM4>? _factory4;
        private readonly Func<VM5>? _factory5;
        private readonly Func<VM6>? _factory6;

        internal AggregateVM6Builder()
        {
            _hint = "";
        }

        private AggregateVM6Builder(
            string? name,
            string hint,
            IMessageHub? hub,
            IDispatcher? dispatcher,
            Func<VM1>? factory1,
            Func<VM2>? factory2,
            Func<VM3>? factory3,
            Func<VM4>? factory4,
            Func<VM5>? factory5,
            Func<VM6>? factory6)
        {
            _name = name;
            _hint = hint;
            _hub = hub;
            _dispatcher = dispatcher;
            _factory1 = factory1;
            _factory2 = factory2;
            _factory3 = factory3;
            _factory4 = factory4;
            _factory5 = factory5;
            _factory6 = factory6;
        }

        /// <summary>Sets the required Name field.</summary>
        public AggregateVM6Builder Name(string name)
            => new(name, _hint, _hub, _dispatcher, _factory1, _factory2, _factory3, _factory4, _factory5, _factory6);

        /// <summary>Sets the optional Hint field (default: empty string).</summary>
        public AggregateVM6Builder Hint(string hint)
            => new(_name, hint, _hub, _dispatcher, _factory1, _factory2, _factory3, _factory4, _factory5, _factory6);

        /// <summary>Sets the required Services (hub + dispatcher).</summary>
        public AggregateVM6Builder Services(IMessageHub hub, IDispatcher dispatcher)
            => new(_name, _hint, hub, dispatcher, _factory1, _factory2, _factory3, _factory4, _factory5, _factory6);

        /// <summary>Sets the required factory for Component1.</summary>
        public AggregateVM6Builder Component1(Func<VM1> factory)
            => new(_name, _hint, _hub, _dispatcher, factory, _factory2, _factory3, _factory4, _factory5, _factory6);

        /// <summary>Sets the required factory for Component2.</summary>
        public AggregateVM6Builder Component2(Func<VM2> factory)
            => new(_name, _hint, _hub, _dispatcher, _factory1, factory, _factory3, _factory4, _factory5, _factory6);

        /// <summary>Sets the required factory for Component3.</summary>
        public AggregateVM6Builder Component3(Func<VM3> factory)
            => new(_name, _hint, _hub, _dispatcher, _factory1, _factory2, factory, _factory4, _factory5, _factory6);

        /// <summary>Sets the required factory for Component4.</summary>
        public AggregateVM6Builder Component4(Func<VM4> factory)
            => new(_name, _hint, _hub, _dispatcher, _factory1, _factory2, _factory3, factory, _factory5, _factory6);

        /// <summary>Sets the required factory for Component5.</summary>
        public AggregateVM6Builder Component5(Func<VM5> factory)
            => new(_name, _hint, _hub, _dispatcher, _factory1, _factory2, _factory3, _factory4, factory, _factory6);

        /// <summary>Sets the required factory for Component6.</summary>
        public AggregateVM6Builder Component6(Func<VM6> factory)
            => new(_name, _hint, _hub, _dispatcher, _factory1, _factory2, _factory3, _factory4, _factory5, factory);

        /// <summary>
        /// Validates required fields and constructs a <see cref="AggregateVM6{VM1,VM2,VM3,VM4,VM5,VM6}"/>.
        /// Throws <see cref="BuilderValidationException"/> if a required field is missing.
        /// </summary>
        public AggregateVM6<VM1, VM2, VM3, VM4, VM5, VM6> Build()
        {
            BuilderValidationException.Require(_name, "Name");
            BuilderValidationException.Require(_hub, "Hub");
            BuilderValidationException.Require(_dispatcher, "Dispatcher");
            BuilderValidationException.Require(_factory1, "Component1");
            BuilderValidationException.Require(_factory2, "Component2");
            BuilderValidationException.Require(_factory3, "Component3");
            BuilderValidationException.Require(_factory4, "Component4");
            BuilderValidationException.Require(_factory5, "Component5");
            BuilderValidationException.Require(_factory6, "Component6");

            return new AggregateVM6<VM1, VM2, VM3, VM4, VM5, VM6>(
                _name, _hint, _hub, _dispatcher,
                _factory1, _factory2, _factory3, _factory4, _factory5, _factory6);
        }
    }
}
