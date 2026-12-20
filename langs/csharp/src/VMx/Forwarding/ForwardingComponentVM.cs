#pragma warning disable CA1051 // Protected field _wrapped is intentional: subclasses use it to override individual members
using System.ComponentModel;
using System.Windows.Input;
using VMx.Components;
using VMx.Services;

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
}
#pragma warning restore CA1051
