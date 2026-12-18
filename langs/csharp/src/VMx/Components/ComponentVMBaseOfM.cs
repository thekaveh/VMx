using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Services;

namespace VMx.Components;

/// <summary>
/// Abstract base that extends <see cref="ComponentVMBase"/> with a typed
/// model field, equality-guarded setter, and derived ModeledHint recomputation.
///
/// See spec/05-component-vm.md §Modeled variant additions.
/// </summary>
/// <typeparam name="M">The model type.</typeparam>
public abstract class ComponentVMBaseOfM<M> : ComponentVMBase
{
    private M _model;
    private string _modeledHint;
    // The hint last published as ModeledHint: a nested assignment that keeps the committed
    // hint publishes it once (ADR-0396).
    private string _publishedHint;
    private readonly Func<M, string> _modeledHinter;
    private readonly Func<M, M, bool> _modelEquals;
    private readonly Action<M>? _onModelChanged;
    // Counts accepted assignments; a nested assignment makes an outer one stale (CVM-012).
    private int _modelGeneration;

    /// <summary>Derived hint string computed from the current model.</summary>
    public string ModeledHint => _modeledHint;

    /// <summary>Republishes the retained model without running assignment work.</summary>
    public void RepublishModel() => NotifyPropertyChanged(nameof(ComponentVM<M>.Model));

    /// <summary>
    /// Protected model getter/setter used by concrete subclasses.
    /// </summary>
    protected M ModelValue
    {
        get => _model;
        set => SetModel(value);
    }

    /// <summary>
    /// Initializes the modeled base. <paramref name="initialModel"/> is stored without
    /// raising any events (this is construction time, not a change). The model equality
    /// is <c>EqualityComparer&lt;M&gt;.Default</c>.
    /// </summary>
    protected ComponentVMBaseOfM(
        string name,
        string hint,
        M initialModel,
        Func<M, string> modeledHinter,
        Action<M>? onModelChanged,
        IMessageHub hub,
        IDispatcher dispatcher,
        System.Action? onConstruct,
        System.Action? onDestruct,
        bool background = false)
        : this(name, hint, initialModel, modeledHinter, null, onModelChanged, hub, dispatcher,
            onConstruct, onDestruct, background)
    {
    }

    /// <summary>
    /// Initializes the modeled base with an optional model equality, called as
    /// <c>equals(current, candidate)</c> before each admitted assignment (spec/05 §3.4).
    /// Null selects <c>EqualityComparer&lt;M&gt;.Default</c>. Construction does not call it.
    /// </summary>
    protected ComponentVMBaseOfM(
        string name,
        string hint,
        M initialModel,
        Func<M, string> modeledHinter,
        Func<M, M, bool>? modelEquals,
        Action<M>? onModelChanged,
        IMessageHub hub,
        IDispatcher dispatcher,
        System.Action? onConstruct,
        System.Action? onDestruct,
        bool background)
        : base(name, hint, hub, dispatcher, onConstruct, onDestruct, background)
    {
        _model = initialModel;
        _modeledHinter = modeledHinter;
        _modelEquals = modelEquals ?? EqualityComparer<M>.Default.Equals;
        _onModelChanged = onModelChanged;
        _modeledHint = modeledHinter(initialModel);
        _publishedHint = _modeledHint;
    }

    /// <summary>
    /// Initializes the modeled base with an empty <c>Hint</c> and, unless
    /// <paramref name="modeledHinter"/> is supplied, an empty
    /// <see cref="ModeledHint"/>: the defaults the builders use (spec/10 §4).
    /// </summary>
    protected ComponentVMBaseOfM(
        string name,
        M initialModel,
        IMessageHub hub,
        IDispatcher dispatcher,
        Func<M, string>? modeledHinter = null,
        Action<M>? onModelChanged = null,
        System.Action? onConstruct = null,
        System.Action? onDestruct = null,
        bool background = false)
        : this(
            name,
            string.Empty,
            initialModel,
            modeledHinter ?? (_ => string.Empty),
            onModelChanged,
            hub,
            dispatcher,
            onConstruct,
            onDestruct,
            background)
    {
    }

    /// <summary>
    /// Applies equality-guarded model update:
    /// <list type="number">
    ///   <item><description>No-op before candidate work when already disposed.</description></item>
    ///   <item><description>No-op if the model equality reports the new value equal to the current value.</description></item>
    ///   <item><description>Sets field, emits PropertyChangedMessage("Model").</description></item>
    ///   <item><description>Raises INotifyPropertyChanged.PropertyChanged.</description></item>
    ///   <item><description>Recomputes ModeledHint; if it differs from the last published hint, emits its message.</description></item>
    ///   <item><description>Invokes OnModelChanged callback if configured.</description></item>
    /// </list>
    /// </summary>
    private void SetModel(M value)
    {
        if (IsDisposed()) return;
        if (_modelEquals(_model, value)) return;

        // Prepare the hint first: a hinter failure propagates and changes nothing.
        // Then commit Model and ModeledHint together, so every observer sees a
        // consistent pair (spec/05 §3, CVM-012).
        var newHint = _modeledHinter(value);
        var generation = ++_modelGeneration;
        _model = value;
        _modeledHint = newHint;

        // A local-handler failure is held until the remaining steps have run, then the
        // first failure is rethrown (the call-fed route, spec/03 §3.6).
        ExceptionDispatchInfo? firstError = null;
        FirstFailure.Capture(ref firstError, () => NotifyPropertyChanged("Model"));
        // A nested assignment already published the newer hint and callback, so this
        // outer call stops here (CVM-012).
        if (generation == _modelGeneration)
        {
            if (!string.Equals(_modeledHint, _publishedHint, StringComparison.Ordinal))
            {
                _publishedHint = _modeledHint;
                FirstFailure.Capture(ref firstError, () => NotifyPropertyChanged(nameof(ModeledHint)));
            }
            FirstFailure.Capture(ref firstError, () => _onModelChanged?.Invoke(value));
        }
        firstError?.Throw();
    }
}
