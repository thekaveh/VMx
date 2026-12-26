#pragma warning disable CA1051 // Protected field _wrapped is intentional: subclasses use it to override individual members
using System.ComponentModel;
using System.Windows.Input;
using VMx.Commands;
using VMx.Components;
using VMx.Reactive;
using VMx.Services;
using VMx.State;

namespace VMx.Forwarding;

/// <summary>
/// Abstract forwarding decorator for <see cref="IComponentVM{M}"/>.
/// Every public member delegates to <see cref="_wrapped"/> by default.
/// Subclasses override individual members to customize behaviour.
///
/// See spec/09-forwarding.md §1 and the FWD IDs in spec/12-conformance.md.
/// </summary>
/// <typeparam name="M">The model type.</typeparam>
public abstract class ForwardingComponentVM<M> : IComponentVM<M>, IComponentVMInternals, IDisposable
{
    /// <summary>The wrapped instance that all members delegate to by default.</summary>
    protected readonly IComponentVM<M> _wrapped;
    private readonly ForwardingMembership _membership;

    /// <summary>Initialises the decorator with the instance to wrap.</summary>
    protected ForwardingComponentVM(IComponentVM<M> wrapped)
    {
        _wrapped = wrapped ?? throw new ArgumentNullException(nameof(wrapped));
        _membership = new ForwardingMembership(this, wrapped);
    }

    // ── IComponentVM: identity ─────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual string Name => _wrapped.Name;

    /// <inheritdoc/>
    public virtual string Hint => _wrapped.Hint;

    /// <inheritdoc/>
    public virtual ViewModelType Type => _wrapped.Type;

    // ── IComponentVM: state ────────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual bool IsCurrent => _wrapped.IsCurrent;

    /// <inheritdoc/>
    public virtual bool IsConstructed => _wrapped.IsConstructed;

    /// <inheritdoc/>
    public virtual Lifecycle.ConstructionStatus Status => _wrapped.Status;

    /// <inheritdoc/>
    public virtual IMessageHub Hub => _wrapped.Hub;

    // ── IComponentVM<M>: model ─────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual M Model
    {
        get => _wrapped.Model;
        set => _wrapped.Model = value;
    }

    /// <inheritdoc/>
    public virtual string ModeledHint => _wrapped.ModeledHint;

    /// <inheritdoc/>
    public virtual void RepublishModel() => _wrapped.RepublishModel();

    // ── IComponentVM: commands ─────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual ICommand SelectCommand => _wrapped.SelectCommand;

    /// <inheritdoc/>
    public virtual ICommand DeselectCommand => _wrapped.DeselectCommand;

    /// <inheritdoc/>
    public virtual ICommand SelectNextCommand => _wrapped.SelectNextCommand;

    /// <inheritdoc/>
    public virtual ICommand SelectPreviousCommand => _wrapped.SelectPreviousCommand;

    /// <inheritdoc/>
    public virtual ICommand ReconstructCommand => _wrapped.ReconstructCommand;

    // ── IComponentVM: lifecycle ────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual bool CanConstruct() => _wrapped.CanConstruct();

    /// <inheritdoc/>
    public virtual void Construct() => _wrapped.Construct();

    /// <inheritdoc/>
    public virtual Task ConstructAsync() => _wrapped.ConstructAsync();

    /// <inheritdoc/>
    public virtual bool CanDestruct() => _wrapped.CanDestruct();

    /// <inheritdoc/>
    public virtual void Destruct() => _wrapped.Destruct();

    /// <inheritdoc/>
    public virtual Task DestructAsync() => _wrapped.DestructAsync();

    /// <inheritdoc/>
    public virtual bool CanReconstruct() => _wrapped.CanReconstruct();

    /// <inheritdoc/>
    public virtual void Reconstruct() => _wrapped.Reconstruct();

    /// <inheritdoc/>
    public virtual Task ReconstructAsync() => _wrapped.ReconstructAsync();

    // ── IComponentVM: selection ────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual bool CanSelect() => _wrapped.CanSelect();

    /// <inheritdoc/>
    public virtual void Select() => _wrapped.Select();

    /// <inheritdoc/>
    public virtual bool CanDeselect() => _wrapped.CanDeselect();

    /// <inheritdoc/>
    public virtual void Deselect() => _wrapped.Deselect();

    // ── INotifyPropertyChanged ─────────────────────────────────────────────

    /// <inheritdoc/>
    public event PropertyChangedEventHandler? PropertyChanged
    {
        add => _wrapped.PropertyChanged += value;
        remove => _wrapped.PropertyChanged -= value;
    }

    // ── IDisposable ────────────────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual void Dispose()
    {
        _wrapped.Dispose();
    }

    /// <summary>
    /// Registers a disposable on the wrapped VM's terminal cleanup and returns it.
    /// It is disposed when the wrapped VM is disposed, through any decorator or
    /// directly, or at once if the wrapped VM is already disposed (ADR-0151).
    /// </summary>
    /// <exception cref="InvalidOperationException">The wrapped VM, followed through any VMx forwarding decorators, is not a VMx <c>ComponentVMBase</c>.</exception>
    protected T Own<T>(T resource) where T : IDisposable => _membership.Own(resource);

    /// <summary>Registers a cleanup action on the wrapped VM's terminal cleanup (ADR-0151).</summary>
    /// <exception cref="InvalidOperationException">The wrapped VM, followed through any VMx forwarding decorators, is not a VMx <c>ComponentVMBase</c>.</exception>
    protected IDisposable Own(Action cleanup)
        => Own(System.Reactive.Disposables.Disposable.Create(cleanup));

    /// <summary>
    /// Publishes one hub message and one local <c>PropertyChanged</c> event
    /// through the wrapped VM. The message names the wrapped VM as its sender,
    /// and the event reaches this decorator's <c>PropertyChanged</c>
    /// subscribers. After the wrapped VM is disposed, the call does nothing
    /// (#1352).
    /// </summary>
    /// <exception cref="InvalidOperationException">The wrapped VM, followed through any VMx forwarding decorators, is not a VMx <c>ComponentVMBase</c>.</exception>
    protected void NotifyPropertyChanged(string propertyName) => _membership.NotifyPropertyChanged(propertyName);

    /// <summary>
    /// Raises only the local <c>PropertyChanged</c> event, through the wrapped
    /// VM (#1352). After the wrapped VM is disposed, the call is a no-op
    /// (ADR-0223).
    /// </summary>
    /// <exception cref="InvalidOperationException">The wrapped VM, followed through any VMx forwarding decorators, is not a VMx <c>ComponentVMBase</c>.</exception>
    protected void RaisePropertyChanged(string propertyName) => _membership.RaisePropertyChanged(propertyName);

    // ── Registered reactive state (R3.8, §4.3) ─────────────────────────────
    // The decorator's own nodes; their activation, disposal and announcements
    // follow the canonical ownership identity (ADR-0124, ADR-0221).

    /// <summary>Registers public state <paramref name="name"/> (R3.1).</summary>
    internal State<T> ObservableState<T>(string name, T initial, IEqualityComparer<T>? comparer = null)
        => ReactiveRegistration.ObservableState(_membership.Reactive, name, initial, comparer);

    /// <summary>A private signal (R3.11).</summary>
    internal Signal<T> Signal<T>(T initial, IEqualityComparer<T>? comparer = null)
        => ReactiveRegistration.Signal(_membership.Reactive, initial, comparer);

    /// <summary>Registers computed <paramref name="name"/> (R3.2).</summary>
    internal Computed<T> Computed<T>(string name, Func<T> evaluate, IEqualityComparer<T>? comparer = null)
        => ReactiveRegistration.Computed(_membership.Reactive, name, evaluate, comparer);

    /// <summary>A private memo (R3.11).</summary>
    internal Memo<T> Memo<T>(Func<T?, T> evaluate, IEqualityComparer<T>? comparer = null)
        => ReactiveRegistration.Memo(_membership.Reactive, evaluate, comparer);

    /// <summary>One write that evaluates the registered computeds <paramref name="names"/> again (R6.1).</summary>
    internal void Invalidate(params string[] names) => ReactiveRegistration.Invalidate(_membership.Reactive, names);

#pragma warning disable CA1822 // §4.3 declares the scope helpers as instance members, like the other helpers.
    /// <summary>Runs <paramref name="body"/> as one change (R7).</summary>
    internal void Change(Action body) => ReactiveGraph.Change(body);

    /// <summary>Runs <paramref name="body"/> as one change (R7) and returns its result.</summary>
    internal TResult Change<TResult>(Func<TResult> body) => ReactiveGraph.Change(body);
#pragma warning restore CA1822

    /// <summary>Registers <paramref name="vm"/> as a member of the wrapped VM (R11.1); see <see cref="ComponentVMBase.Member{TVM}(TVM)"/>.</summary>
    internal TVM Member<TVM>(TVM vm) where TVM : ComponentVMBase => _membership.OwnerBase("register members").Member(vm);

    /// <summary>Creates a member of the wrapped VM with that VM's hub and dispatcher (R11.2).</summary>
    internal TVM Member<TVM>(Func<IMessageHub, IDispatcher, TVM> create) where TVM : ComponentVMBase
        => _membership.OwnerBase("register members").Member(create);

    /// <summary>An effect that follows the lifecycle of the wrapped VM (R12.3); see <see cref="ComponentVMBase.Effect(Action)"/>.</summary>
    internal IDisposable Effect(Action run) => _membership.OwnerBase("register reactions").Effect(run);

    /// <summary>An effect whose run returns a cleanup (R12.3).</summary>
    internal IDisposable Effect(Func<Action?> run) => _membership.OwnerBase("register reactions").Effect(run);

    /// <summary>A reaction that follows the lifecycle of the wrapped VM (R12.4).</summary>
    internal IDisposable Reaction<T>(Func<T> select, Action<T, T> handler, ReactionOptions<T>? options = null)
        => _membership.OwnerBase("register reactions").Reaction(select, handler, options);

    /// <summary>A setup that follows the lifecycle of the wrapped VM (R12.6).</summary>
    internal IDisposable WhileConstructed(Func<IDisposable?> setup)
        => _membership.OwnerBase("register reactions").WhileConstructed(setup);

    /// <summary>A keyed resource that is a member of the wrapped VM (R14.1).</summary>
    internal AsyncResourceVM<T> KeyedResource<TKey, T>(KeyedResourceOptions<TKey, T> options)
        => _membership.OwnerBase("register members").KeyedResource(options);

    /// <summary>A keyed driver for <paramref name="resource"/> that follows the lifecycle of the wrapped VM (R14.2).</summary>
    internal IDisposable FollowKey<TKey, T>(AsyncResourceVM<T> resource, FollowKeyOptions<TKey> options)
        => _membership.OwnerBase("register reactions").FollowKey(resource, options);

    /// <summary>Creates a <see cref="RelayCommand"/> that the wrapped VM owns (R10.1, ADR-0151).</summary>
    internal RelayCommand Command(Action task, Func<bool>? canExecute = null, CommandOptions? options = null)
        => ReactiveCommands.Relay(_membership.OwnerBase("create commands"), task, canExecute, options);

    /// <summary>Creates a <see cref="RelayCommand{T}"/> that the wrapped VM owns (R10.1).</summary>
    internal RelayCommand<T> CommandOf<T>(Action<T> task, Func<T, bool>? canExecute = null, CommandOptions? options = null)
        => ReactiveCommands.RelayOf(_membership.OwnerBase("create commands"), task, canExecute, options);

    /// <summary>Creates an <see cref="AsyncRelayCommand"/> that the wrapped VM owns (R10.1).</summary>
    internal AsyncRelayCommand AsyncCommand(
        Func<CancellationToken, Task> task, Func<bool>? canExecute = null, AsyncCommandOptions? options = null)
        => ReactiveCommands.Async(_membership.OwnerBase("create commands"), task, canExecute, options);

    IParentCompositeVM? IComponentVMInternals.Parent => _membership.Parent;

    IComponentVM IComponentVMInternals.OwnershipIdentity => _membership.OwnershipIdentity;

    IComponentVM? IComponentVMInternals.MemberOwner
    {
        get => _membership.OwnershipIdentity.GetMemberOwner();
        set => _membership.OwnershipIdentity.SetMemberOwner(value);
    }

    void IComponentVMInternals.SetParent(IParentCompositeVM? parent) => _membership.SetParent(parent);

    bool IComponentVMInternals.CommitIsCurrent(bool value) => _membership.CommitIsCurrent(value);

    void IComponentVMInternals.PublishIsCurrent() => _membership.PublishIsCurrent();

    Task IComponentVMInternals.ConstructOrJoinAsync() => _membership.ConstructOrJoinAsync();

    Task IComponentVMInternals.JoinConstructAsync() => _membership.JoinConstructAsync();

    Task? IComponentVMInternals.TryJoinDestructAsync() => _membership.TryJoinDestructAsync();

    bool IComponentVMInternals.ConstructInFlightOrConstructed() => _membership.ConstructInFlightOrConstructed();

    IReactiveHost? IComponentVMInternals.DecoratorHost => _membership.ReactiveHost;

    IComponentVM? IComponentVMInternals.Wrapped => _membership.Wrapped;
}
#pragma warning restore CA1051
