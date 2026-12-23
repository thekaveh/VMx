using VMx.Builders;
using VMx.Components;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Aggregates;

/// <summary>
/// Arity-4 aggregate viewmodel. A fixed tuple of four heterogeneous component VMs.
/// Component slots are populated lazily on construct() by invoking factories
/// provided via the nested builder.
///
/// See spec/08-aggregate-vm.md and ADR-0007.
/// </summary>
/// <typeparam name="VM1">Type of the first component.</typeparam>
/// <typeparam name="VM2">Type of the second component.</typeparam>
/// <typeparam name="VM3">Type of the third component.</typeparam>
/// <typeparam name="VM4">Type of the fourth component.</typeparam>
public sealed class AggregateVM4<VM1, VM2, VM3, VM4> : ComponentVMBase, IAggregateVM4<VM1, VM2, VM3, VM4>, IAggregateSlots
    where VM1 : class, IComponentVM
    where VM2 : class, IComponentVM
    where VM3 : class, IComponentVM
    where VM4 : class, IComponentVM
{
    private readonly AggregateParent _aggregateParent;
    // Set by the first Dispose(); a later or re-entrant call returns at once.
    private int _disposeRequested;
    private readonly Func<VM1> _factory1;
    private readonly Func<VM2> _factory2;
    private readonly Func<VM3> _factory3;
    private readonly Func<VM4> _factory4;
    private VM1? _component1;
    private VM2? _component2;
    private VM3? _component3;
    private VM4? _component4;

    IEnumerable<IComponentVM> IAggregateSlots.EnumerateSlots()
    {
        if (_component1 is { } c1) yield return c1;
        if (_component2 is { } c2) yield return c2;
        if (_component3 is { } c3) yield return c3;
        if (_component4 is { } c4) yield return c4;
    }

    // ── IAggregateVM4<VM1, VM2, VM3, VM4> ───────────────────────────────────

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

    // ── IComponentVM.Type ───────────────────────────────────────────────────

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Aggregate;

    /// <summary>The native nodes of this class (R15.1).</summary>
    private protected override string? NativeNodeOf(string name)
        => AggregateParent.IsSlot(name, 4) ? name : base.NativeNodeOf(name);

    // ── Constructor ─────────────────────────────────────────────────────────

    private AggregateVM4(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        Func<VM1> factory1,
        Func<VM2> factory2,
        Func<VM3> factory3,
        Func<VM4> factory4)
        : base(name, hint, hub, dispatcher, onConstruct: null, onDestruct: null)
    {
        _factory1 = factory1;
        _factory2 = factory2;
        _factory3 = factory3;
        _factory4 = factory4;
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
            var built = new List<IComponentVM>(4);
            var next1 = AggregateOwnership.Build(_aggregateParent, built, _factory1);
            var next2 = AggregateOwnership.Build(_aggregateParent, built, _factory2);
            var next3 = AggregateOwnership.Build(_aggregateParent, built, _factory3);
            var next4 = AggregateOwnership.Build(_aggregateParent, built, _factory4);
            IComponentVM?[] previous = [_component1, _component2, _component3, _component4];
            // On Reconstruct, dispose previous slot instances before overwriting
            // so their hub subscriptions and command Subjects don't leak.
            if (!AggregateOwnership.Replace(_aggregateParent, previous, [next1, next2, next3, next4], () =>
            {
                _component1 = next1;
                _component2 = next2;
                _component3 = next3;
                _component4 = next4;
            }, () =>
            {
                NotifyCommitted(nameof(Component1));
                NotifyCommitted(nameof(Component2));
                NotifyCommitted(nameof(Component3));
                NotifyCommitted(nameof(Component4));
            })) return;

            CompleteLifecycleHookAfter(TransitionChildrenAsync(
                [next1, next2, next3, next4],
                construct: true));
        }
    }

    /// <inheritdoc/>
    protected override void OnDestruct()
    {
        CompleteLifecycleHookAfter(TransitionChildrenAsync(
            new IComponentVM?[] { _component1, _component2, _component3, _component4 }
                .OfType<IComponentVM>(),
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
                return [_component1, _component2, _component3, _component4];
        });
    }

    // ── Builder factory ─────────────────────────────────────────────────────

    /// <summary>Returns a new empty builder for <see cref="AggregateVM4{VM1,VM2,VM3,VM4}"/>.</summary>
    public static AggregateVM4Builder Builder() => new();

    // ── Nested builder ──────────────────────────────────────────────────────

    /// <summary>
    /// Immutable fluent builder for <see cref="AggregateVM4{VM1,VM2,VM3,VM4}"/>.
    /// Each setter returns a NEW builder instance (BLD-001).
    /// </summary>
    public sealed class AggregateVM4Builder
    {
        private readonly string? _name;
        private readonly string _hint;
        private readonly IMessageHub? _hub;
        private readonly IDispatcher? _dispatcher;
        private readonly Func<VM1>? _factory1;
        private readonly Func<VM2>? _factory2;
        private readonly Func<VM3>? _factory3;
        private readonly Func<VM4>? _factory4;

        internal AggregateVM4Builder()
        {
            _hint = "";
        }

        private AggregateVM4Builder(
            string? name,
            string hint,
            IMessageHub? hub,
            IDispatcher? dispatcher,
            Func<VM1>? factory1,
            Func<VM2>? factory2,
            Func<VM3>? factory3,
            Func<VM4>? factory4)
        {
            _name = name;
            _hint = hint;
            _hub = hub;
            _dispatcher = dispatcher;
            _factory1 = factory1;
            _factory2 = factory2;
            _factory3 = factory3;
            _factory4 = factory4;
        }

        /// <summary>Sets the required Name field.</summary>
        public AggregateVM4Builder Name(string name)
            => new(name, _hint, _hub, _dispatcher, _factory1, _factory2, _factory3, _factory4);

        /// <summary>Sets the optional Hint field (default: empty string).</summary>
        public AggregateVM4Builder Hint(string hint)
            => new(_name, hint, _hub, _dispatcher, _factory1, _factory2, _factory3, _factory4);

        /// <summary>Sets the required Services (hub + dispatcher).</summary>
        public AggregateVM4Builder Services(IMessageHub hub, IDispatcher dispatcher)
            => new(_name, _hint, hub, dispatcher, _factory1, _factory2, _factory3, _factory4);

        /// <summary>Sets the required factory for Component1.</summary>
        public AggregateVM4Builder Component1(Func<VM1> factory)
            => new(_name, _hint, _hub, _dispatcher, factory, _factory2, _factory3, _factory4);

        /// <summary>Sets the required factory for Component2.</summary>
        public AggregateVM4Builder Component2(Func<VM2> factory)
            => new(_name, _hint, _hub, _dispatcher, _factory1, factory, _factory3, _factory4);

        /// <summary>Sets the required factory for Component3.</summary>
        public AggregateVM4Builder Component3(Func<VM3> factory)
            => new(_name, _hint, _hub, _dispatcher, _factory1, _factory2, factory, _factory4);

        /// <summary>Sets the required factory for Component4.</summary>
        public AggregateVM4Builder Component4(Func<VM4> factory)
            => new(_name, _hint, _hub, _dispatcher, _factory1, _factory2, _factory3, factory);

        /// <summary>
        /// Validates required fields and constructs a <see cref="AggregateVM4{VM1,VM2,VM3,VM4}"/>.
        /// Throws <see cref="BuilderValidationException"/> if a required field is missing.
        /// </summary>
        public AggregateVM4<VM1, VM2, VM3, VM4> Build()
        {
            BuilderValidationException.Require(_name, "Name");
            BuilderValidationException.Require(_hub, "Hub");
            BuilderValidationException.Require(_dispatcher, "Dispatcher");
            BuilderValidationException.Require(_factory1, "Component1");
            BuilderValidationException.Require(_factory2, "Component2");
            BuilderValidationException.Require(_factory3, "Component3");
            BuilderValidationException.Require(_factory4, "Component4");

            return new AggregateVM4<VM1, VM2, VM3, VM4>(
                _name, _hint, _hub, _dispatcher,
                _factory1, _factory2, _factory3, _factory4);
        }
    }
}
