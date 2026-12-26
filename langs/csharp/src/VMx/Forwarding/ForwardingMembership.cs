using VMx.Components;
using VMx.Lifecycle;
using VMx.Reactive;

namespace VMx.Forwarding;

/// <summary>
/// Parent/selection membership shared by every forwarding decorator. A decorator
/// and its wrapped VM are one ownership identity: the wrapped VM records the
/// decorator's parent through an adapter, so single-parent ownership, IsCurrent,
/// and transfer all act on the decorator the parent actually holds.
/// </summary>
internal sealed class ForwardingMembership(IComponentVM wrapper, IComponentVM wrapped)
{
    private IParentCompositeVM? _parent;

    private sealed class ParentAdapter(
        IParentCompositeVM parent,
        ForwardingMembership membership) : IParentCompositeVM
    {
        internal IParentCompositeVM Parent => parent;
        internal ForwardingMembership RetainedMembership => membership;
        public IComponentVM? Owner => parent.Owner;
        public IParentCompositeVM? OwnerParent => parent.OwnerParent;
        public bool SupportsChildSelection => parent.SupportsChildSelection;
        public IComponentVM? CurrentChild =>
            ReferenceEquals(parent.CurrentChild, membership._wrapper)
                ? membership._wrapped
                : parent.CurrentChild;
        public void SelectChild(IComponentVM vm) => parent.SelectChild(membership._wrapper);
        public void DeselectChild(IComponentVM vm) => parent.DeselectChild(membership._wrapper);
        public void ChildDisposed(IComponentVM vm) => parent.ChildDisposed(membership._wrapper);
        public bool ContainsChild(IComponentVM vm) => parent.ContainsChild(membership._wrapper);
        public ParentTransferToken DetachForTransfer(IComponentVM vm)
        {
            var staged = parent.DetachForTransfer(membership._wrapper);
            return new ParentTransferToken(
                commit: () =>
                {
                    try { staged.Commit(); }
                    finally { membership.ClearDirectParent(); }
                },
                rollback: staged.Rollback);
        }
    }

    private sealed class WrappedParentAdapter(
        IParentCompositeVM parent,
        ForwardingMembership membership) : IParentCompositeVM
    {
        public IComponentVM? Owner => parent.Owner;
        public IParentCompositeVM? OwnerParent => parent.OwnerParent;
        public bool SupportsChildSelection => parent.SupportsChildSelection;
        public IComponentVM? CurrentChild =>
            ReferenceEquals(parent.CurrentChild, membership._wrapped)
                ? membership._wrapper
                : parent.CurrentChild;
        public void SelectChild(IComponentVM vm) => parent.SelectChild(membership._wrapped);
        public void DeselectChild(IComponentVM vm) => parent.DeselectChild(membership._wrapped);
        public void ChildDisposed(IComponentVM vm) => parent.ChildDisposed(membership._wrapped);
        public bool ContainsChild(IComponentVM vm) => parent.ContainsChild(membership._wrapped);
        public ParentTransferToken DetachForTransfer(IComponentVM vm)
        {
            var retained = new List<ForwardingMembership>();
            for (var cursor = parent as ParentAdapter;
                 cursor is not null;
                 cursor = cursor.Parent as ParentAdapter)
                retained.Add(cursor.RetainedMembership);
            var staged = parent.DetachForTransfer(membership._wrapped);
            return new ParentTransferToken(
                commit: () =>
                {
                    try { staged.Commit(); }
                    finally
                    {
                        foreach (var other in retained)
                            if (!ReferenceEquals(other, membership))
                                other.ClearDirectParent();
                    }
                },
                rollback: staged.Rollback);
        }
    }

    private readonly IComponentVM _wrapper = wrapper;
    private readonly IComponentVM _wrapped = wrapped;
    private DecoratorReactiveHost? _reactiveHost;

    private void ClearDirectParent() => _parent = null;

    internal IParentCompositeVM? Parent
    {
        get
        {
            if (_parent is not null) return _parent;
            var wrappedParent = _wrapped.GetParent();
            return wrappedParent is null
                ? null
                : new WrappedParentAdapter(wrappedParent, this);
        }
    }

    internal IComponentVM Wrapped => _wrapped;

    internal IComponentVM OwnershipIdentity => _wrapped.GetOwnershipIdentity();

    /// <summary>Registers a resource on the canonical ownership identity (ADR-0151).</summary>
    internal T Own<T>(T resource) where T : IDisposable
        => OwnerBase("own resources").OwnForAlias(resource);

    /// <summary>
    /// Publishes a property change through the canonical ownership identity,
    /// whose <c>PropertyChanged</c> event the decorator exposes (#1352).
    /// </summary>
    internal void NotifyPropertyChanged(string propertyName)
        => OwnerBase("report a property change").NotifyPropertyChangedForAlias(_wrapper, propertyName);

    /// <summary>Raises only the local event of the canonical ownership identity (#1352).</summary>
    internal void RaisePropertyChanged(string propertyName)
        => OwnerBase("report a property change").RaisePropertyChangedForAlias(_wrapper, propertyName);

    /// <summary>The decorator's reactive host, or null before its first registration (R3.8).</summary>
    internal IReactiveHost? ReactiveHost => Volatile.Read(ref _reactiveHost);

    /// <summary>
    /// The decorator's reactive host, made at its first registration. It
    /// joins the weak list of the canonical ownership identity, whose
    /// activation reaches it (R3.8).
    /// </summary>
    /// <exception cref="InvalidOperationException">The wrapped VM is not a VMx <c>ComponentVMBase</c>.</exception>
    internal IReactiveHost Reactive
    {
        get
        {
            if (Volatile.Read(ref _reactiveHost) is { } existing) return existing;
            var identity = OwnerBase("register reactive state");
            var created = new DecoratorReactiveHost(_wrapper, identity);
            if (Interlocked.CompareExchange(ref _reactiveHost, created, null) is { } raced) return raced;
            identity.FollowReactive(created);
            return created;
        }
    }

    /// <summary>The canonical ownership identity as the VMx base class that <paramref name="action"/> needs.</summary>
    /// <exception cref="InvalidOperationException">The wrapped VM is not a VMx <c>ComponentVMBase</c>.</exception>
    internal ComponentVMBase OwnerBase(string action)
        => OwnershipIdentity as ComponentVMBase
            ?? throw new InvalidOperationException(
                $"A forwarding decorator must wrap a VMx ComponentVMBase to {action}.");

    internal void SetParent(IParentCompositeVM? parent)
    {
        _parent = parent;
        _wrapped.SetParent(parent is null ? null : new ParentAdapter(parent, this));
    }

    internal bool CommitIsCurrent(bool value) => _wrapped.CommitIsCurrent(value);

    internal void PublishIsCurrent() => _wrapped.PublishIsCurrent();

    internal Task ConstructOrJoinAsync() => _wrapped.ConstructOrJoinAsync();

    internal Task JoinConstructAsync() => _wrapped.JoinConstructAsync();

    // Joins only the wrapped VM's in-flight destruct. Starting one goes
    // through the decorator's own (virtual) DestructAsync (spec/09).
    internal Task? TryJoinDestructAsync()
        => (_wrapped as IComponentVMInternals)?.TryJoinDestructAsync();

    internal bool ConstructInFlightOrConstructed()
        => (_wrapped as IComponentVMInternals)?.ConstructInFlightOrConstructed()
            ?? _wrapped.Status == ConstructionStatus.Constructed;
}

/// <summary>
/// The reactive host of a forwarding decorator (R3.8): the decorator's own
/// registrations, labels and activation. Its disposal, its Disposed state
/// and its development switch follow the canonical ownership identity, and
/// its announcements go through that identity's helper, which names the
/// wrapped VM as the sender (ADR-0221).
/// </summary>
internal sealed class DecoratorReactiveHost(IComponentVM decorator, ComponentVMBase identity) : IReactiveHost
{
    private ReactiveRegistry? _registry;
    private int _activated;

    private IReactiveHost Identity => identity;

    public bool Disposing => Identity.Disposing;

    public string Label => ReactiveRegistration.LabelOf(decorator, decorator.Name);

    public bool DevelopmentDiagnostics => Identity.DevelopmentDiagnostics;

    public object Target => decorator;

    public ReactiveRegistry? Registry => Volatile.Read(ref _registry);

    public bool IsActivated => Volatile.Read(ref _activated) != 0;

    public bool DisposalStarted => Identity.DisposalStarted;

    public ReactiveRegistry EnsureRegistry()
        => Volatile.Read(ref _registry)
            ?? Interlocked.CompareExchange(ref _registry, new ReactiveRegistry(), null)
            ?? _registry!;

    public bool TryMarkActivated()
        => !DisposalStarted && Interlocked.CompareExchange(ref _activated, 1, 0) == 0;

    public void Announce(string name) => identity.AnnounceForAlias(decorator, name);

    public bool Publishes(string name) => Registry?.Find(name) is not null || Identity.Publishes(name);

    /// <summary>The announcement node that follows <paramref name="name"/> of the decorator, or null (R15.3).</summary>
    internal VersionNode? AnnouncementOf(string name) => AnnouncementNodes.Find(identity, decorator, name);

    // A decorator's container children, members and reactions are its identity's.
    public void AddCascade(List<IReactiveHost> cascade)
    {
    }

    public void StartAliveReactions()
    {
    }
}
