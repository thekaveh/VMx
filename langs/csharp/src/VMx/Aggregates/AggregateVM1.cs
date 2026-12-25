using VMx.Builders;
using VMx.Components;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Aggregates;

/// <summary>
/// Arity-1 aggregate viewmodel. A fixed tuple of one heterogeneous component VM.
/// The component slot is populated lazily on construct() by invoking the factory
/// provided via the nested builder.
///
/// See spec/08-aggregate-vm.md and ADR-0007.
/// </summary>
/// <typeparam name="VM1">Type of the first component.</typeparam>
public sealed class AggregateVM1<VM1> : ComponentVMBase, IAggregateVM1<VM1>, IAggregateSlots
    where VM1 : class, IComponentVM
{
    private readonly AggregateParent _aggregateParent;
    // Set by the first Dispose(); a later or re-entrant call returns at once.
    private int _disposeRequested;
    private readonly Func<VM1> _factory1;
    private VM1? _component1;

    IEnumerable<IComponentVM> IAggregateSlots.EnumerateSlots()
    {
        if (_component1 is { } c1) yield return c1;
    }

    // ── IAggregateVM1<VM1> ──────────────────────────────────────────────────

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

    // ── IComponentVM.Type ───────────────────────────────────────────────────

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Aggregate;

    /// <summary>The native nodes of this class (R15.1).</summary>
    private protected override string? NativeNodeOf(string name)
        => AggregateParent.IsSlot(name, 1) ? name : base.NativeNodeOf(name);

    // ── Constructor ─────────────────────────────────────────────────────────

    private AggregateVM1(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        Func<VM1> factory1)
        : base(name, hint, hub, dispatcher, onConstruct: null, onDestruct: null)
    {
        _factory1 = factory1;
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
            var next1 = _factory1();
            IComponentVM?[] previous = [_component1];
            // On Reconstruct, the previous slot instance is in Destructed state but
            // still holds hub subscriptions and command Subjects. Dispose it before
            // overwriting so subscribers don't leak across the Reconstruct boundary.
            if (!AggregateOwnership.Replace(_aggregateParent, previous, [next1], () =>
            {
                _component1 = next1;
            }, () => NotifyCommitted(nameof(Component1)))) return;

            CompleteLifecycleHookAfter(TransitionChildrenAsync(
                [next1], construct: true));
        }
    }

    /// <inheritdoc/>
    protected override void OnDestruct()
    {
        CompleteLifecycleHookAfter(TransitionChildrenAsync(
            new IComponentVM?[] { _component1 }.OfType<IComponentVM>(),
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
                return [_component1];
        });
    }

    // ── Builder factory ─────────────────────────────────────────────────────

    /// <summary>Returns a new empty builder for <see cref="AggregateVM1{VM1}"/>.</summary>
    public static AggregateVM1Builder Builder() => new();

    // ── Nested builder ──────────────────────────────────────────────────────

    /// <summary>
    /// Immutable fluent builder for <see cref="AggregateVM1{VM1}"/>.
    /// Each setter returns a NEW builder instance (BLD-001).
    /// </summary>
    public sealed class AggregateVM1Builder
    {
        private readonly string? _name;
        private readonly string _hint;
        private readonly IMessageHub? _hub;
        private readonly IDispatcher? _dispatcher;
        private readonly Func<VM1>? _factory1;

        internal AggregateVM1Builder()
        {
            _hint = "";
        }

        private AggregateVM1Builder(
            string? name,
            string hint,
            IMessageHub? hub,
            IDispatcher? dispatcher,
            Func<VM1>? factory1)
        {
            _name = name;
            _hint = hint;
            _hub = hub;
            _dispatcher = dispatcher;
            _factory1 = factory1;
        }

        /// <summary>Sets the required Name field.</summary>
        public AggregateVM1Builder Name(string name)
            => new(name, _hint, _hub, _dispatcher, _factory1);

        /// <summary>Sets the optional Hint field (default: empty string).</summary>
        public AggregateVM1Builder Hint(string hint)
            => new(_name, hint, _hub, _dispatcher, _factory1);

        /// <summary>Sets the required Services (hub + dispatcher).</summary>
        public AggregateVM1Builder Services(IMessageHub hub, IDispatcher dispatcher)
            => new(_name, _hint, hub, dispatcher, _factory1);

        /// <summary>Sets the required factory for Component1.</summary>
        public AggregateVM1Builder Component1(Func<VM1> factory)
            => new(_name, _hint, _hub, _dispatcher, factory);

        /// <summary>
        /// Validates required fields and constructs a <see cref="AggregateVM1{VM1}"/>.
        /// Throws <see cref="BuilderValidationException"/> if a required field is missing.
        /// </summary>
        public AggregateVM1<VM1> Build()
        {
            BuilderValidationException.Require(_name, "Name");
            BuilderValidationException.Require(_hub, "Hub");
            BuilderValidationException.Require(_dispatcher, "Dispatcher");
            BuilderValidationException.Require(_factory1, "Component1");

            return new AggregateVM1<VM1>(_name, _hint, _hub, _dispatcher, _factory1);
        }
    }
}
