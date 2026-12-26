#pragma warning disable CA1051 // Protected field _wrappedComposite is intentional: subclasses use it to override individual members
using System.Collections;
using System.Collections.Specialized;
using System.ComponentModel;
using VMx.Commands;
using VMx.Components;
using VMx.Composites;
using VMx.Reactive;
using VMx.Services;
using VMx.State;

namespace VMx.Forwarding;

/// <summary>
/// Abstract forwarding decorator for <see cref="ICompositeVM{VM}"/>.
/// Every public member — including <see cref="IList{VM}"/> and
/// <see cref="INotifyCollectionChanged"/> — delegates to <see cref="_wrappedComposite"/>
/// by default. Subclasses override individual members to customise behaviour.
///
/// See spec/09-forwarding.md §ForwardingCompositeVM and FWD-003 in spec/12-conformance.md.
/// </summary>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public abstract class ForwardingCompositeVM<VM> : ICompositeVM<VM>, IComponentVMInternals, IDisposable
    where VM : class, IComponentVM
{
    /// <summary>The wrapped composite instance that all members delegate to by default.</summary>
    protected readonly ICompositeVM<VM> _wrappedComposite;

    /// <summary>Initialises the decorator with the composite to wrap.</summary>
    protected ForwardingCompositeVM(ICompositeVM<VM> wrapped)
    {
        _wrappedComposite = wrapped ?? throw new ArgumentNullException(nameof(wrapped));
        _membership = new ForwardingMembership(this, wrapped);
    }

    private readonly ForwardingMembership _membership;

    // ── IComponentVM: identity ─────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual string Name => _wrappedComposite.Name;

    /// <inheritdoc/>
    public virtual string Hint => _wrappedComposite.Hint;

    /// <inheritdoc/>
    public virtual ViewModelType Type => _wrappedComposite.Type;

    // ── IComponentVM: state ────────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual bool IsCurrent => _wrappedComposite.IsCurrent;

    /// <inheritdoc/>
    public virtual bool IsConstructed => _wrappedComposite.IsConstructed;

    /// <inheritdoc/>
    public virtual Lifecycle.ConstructionStatus Status => _wrappedComposite.Status;

    /// <inheritdoc/>
    public virtual IMessageHub Hub => _wrappedComposite.Hub;

    // ── IComponentVM: commands ─────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual System.Windows.Input.ICommand SelectCommand => _wrappedComposite.SelectCommand;

    /// <inheritdoc/>
    public virtual System.Windows.Input.ICommand DeselectCommand => _wrappedComposite.DeselectCommand;

    /// <inheritdoc/>
    public virtual System.Windows.Input.ICommand SelectNextCommand => _wrappedComposite.SelectNextCommand;

    /// <inheritdoc/>
    public virtual System.Windows.Input.ICommand SelectPreviousCommand => _wrappedComposite.SelectPreviousCommand;

    /// <inheritdoc/>
    public virtual System.Windows.Input.ICommand ReconstructCommand => _wrappedComposite.ReconstructCommand;

    // ── IComponentVM: lifecycle ────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual bool CanConstruct() => _wrappedComposite.CanConstruct();

    /// <inheritdoc/>
    public virtual void Construct() => _wrappedComposite.Construct();

    /// <inheritdoc/>
    public virtual Task ConstructAsync() => _wrappedComposite.ConstructAsync();

    /// <inheritdoc/>
    public virtual bool CanDestruct() => _wrappedComposite.CanDestruct();

    /// <inheritdoc/>
    public virtual void Destruct() => _wrappedComposite.Destruct();

    /// <inheritdoc/>
    public virtual Task DestructAsync() => _wrappedComposite.DestructAsync();

    /// <inheritdoc/>
    public virtual bool CanReconstruct() => _wrappedComposite.CanReconstruct();

    /// <inheritdoc/>
    public virtual void Reconstruct() => _wrappedComposite.Reconstruct();

    /// <inheritdoc/>
    public virtual Task ReconstructAsync() => _wrappedComposite.ReconstructAsync();

    // ── IComponentVM: selection ────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual bool CanSelect() => _wrappedComposite.CanSelect();

    /// <inheritdoc/>
    public virtual void Select() => _wrappedComposite.Select();

    /// <inheritdoc/>
    public virtual bool CanDeselect() => _wrappedComposite.CanDeselect();

    /// <inheritdoc/>
    public virtual void Deselect() => _wrappedComposite.Deselect();

    // ── ICompositeVM<VM>: Current and selection ────────────────────────────

    /// <inheritdoc/>
    public virtual VM? Current
    {
        get => _wrappedComposite.Current;
        set => _wrappedComposite.Current = value;
    }

    /// <inheritdoc/>
    public virtual void SelectComponent(VM vm) => _wrappedComposite.SelectComponent(vm);

    /// <inheritdoc/>
    public virtual void DeselectComponent(VM vm) => _wrappedComposite.DeselectComponent(vm);

    /// <inheritdoc/>
    public virtual bool CanSelectComponent(VM vm) => _wrappedComposite.CanSelectComponent(vm);

    // ── IList<VM>: query ───────────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual int Count => _wrappedComposite.Count;

    /// <inheritdoc/>
    public virtual bool IsReadOnly => _wrappedComposite.IsReadOnly;

    /// <inheritdoc/>
    public virtual VM this[int index]
    {
        get => _wrappedComposite[index];
        set => _wrappedComposite[index] = value;
    }

    /// <inheritdoc/>
    public virtual int IndexOf(VM item) => _wrappedComposite.IndexOf(item);

    /// <inheritdoc/>
    public virtual bool Contains(VM item) => _wrappedComposite.Contains(item);

    /// <inheritdoc/>
    public virtual void CopyTo(VM[] array, int arrayIndex) => _wrappedComposite.CopyTo(array, arrayIndex);

    // ── IList<VM>: mutation ────────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual void Add(VM item) => _wrappedComposite.Add(item);

    /// <inheritdoc/>
    public virtual bool Remove(VM item) => _wrappedComposite.Remove(item);

    /// <inheritdoc/>
    public virtual void Insert(int index, VM item) => _wrappedComposite.Insert(index, item);

    /// <inheritdoc/>
    public virtual void RemoveAt(int index) => _wrappedComposite.RemoveAt(index);

    /// <inheritdoc/>
    public virtual void Clear() => _wrappedComposite.Clear();

    /// <inheritdoc/>
    public virtual void Move(int fromIndex, int toIndex)
        => _wrappedComposite.Move(fromIndex, toIndex);

    /// <inheritdoc/>
    public virtual IDisposable BatchUpdate() => _wrappedComposite.BatchUpdate();

    // ── IEnumerable<VM> ────────────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual IEnumerator<VM> GetEnumerator() => _wrappedComposite.GetEnumerator();

    /// <inheritdoc/>
    IEnumerator IEnumerable.GetEnumerator() => ((IEnumerable)_wrappedComposite).GetEnumerator();

    // ── INotifyCollectionChanged ───────────────────────────────────────────

    /// <inheritdoc/>
    public event NotifyCollectionChangedEventHandler? CollectionChanged
    {
        add => _wrappedComposite.CollectionChanged += value;
        remove => _wrappedComposite.CollectionChanged -= value;
    }

    // ── INotifyPropertyChanged ─────────────────────────────────────────────

    /// <inheritdoc/>
    public event PropertyChangedEventHandler? PropertyChanged
    {
        add => _wrappedComposite.PropertyChanged += value;
        remove => _wrappedComposite.PropertyChanged -= value;
    }

    // ── IDisposable ────────────────────────────────────────────────────────

    /// <inheritdoc/>
    public virtual void Dispose()
    {
        _wrappedComposite.Dispose();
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

    // ── Parent membership (FWD-002/FWD-004): one identity with the wrapped composite ──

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
