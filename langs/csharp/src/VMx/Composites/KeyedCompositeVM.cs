using System.Diagnostics.CodeAnalysis;
using System.Runtime.ExceptionServices;
using VMx.Components;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Composites;

/// <summary>
/// A composite that opens one child per key: a tab, a mode or a selected kind.
/// <para>
/// <see cref="Open"/> selects the child of a key, or creates, adds, constructs and selects a new
/// one. The <see cref="KeyedRetention"/> policy says what happens to the child that was active
/// before. The composite always constructs an added child while it is Constructed, and it selects
/// synchronously.
/// </para>
/// <para>
/// The inherited operations stay available. A child that they add has no key, and a keyed child
/// that they take out loses its key and is not disposed. Selecting through
/// <see cref="CompositeVMBase{VM}.Current"/> disposes nothing.
/// </para>
/// See spec/06-composite-vm.md §10 and ADR-0452.
/// </summary>
/// <typeparam name="TKey">The type of the keys. A key must keep a stable equality and hash code.</typeparam>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public sealed class KeyedCompositeVM<TKey, VM> : CompositeVMBase<VM>
    where TKey : notnull
    where VM : class, IComponentVM
{
    private readonly KeyedRetention _retention;

    // The keyed children and the key of each one. Both change under the
    // membership gate, in the member hooks.
    private readonly Dictionary<TKey, VM> _childOfKey = new();
    private readonly Dictionary<IComponentVM, TKey> _keyOfChild = new(ChildReferenceComparer.Instance);

    // The running Open or Close; written and read under the membership gate.
    private Operation? _operation;

    // The keyed child that a reconstruct selects again (rule 8).
    private VM? _lastActive;

    /// <summary>Creates an empty keyed composite.</summary>
    /// <param name="name">The name.</param>
    /// <param name="hub">The message hub.</param>
    /// <param name="dispatcher">The dispatcher.</param>
    /// <param name="retention">What <see cref="Open"/> does with the previous child.</param>
    /// <exception cref="ArgumentOutOfRangeException"><paramref name="retention"/> is no known policy.</exception>
    public KeyedCompositeVM(
        string name,
        IMessageHub hub,
        IDispatcher dispatcher,
        KeyedRetention retention = KeyedRetention.DisposeInactive)
        : base(name, hub, dispatcher, asyncSelection: false, autoConstructOnAdd: true,
            currentSelector: static self => ((KeyedCompositeVM<TKey, VM>)self).LastActive())
    {
        if (retention is not (KeyedRetention.DisposeInactive or KeyedRetention.RetainAll))
            throw new ArgumentOutOfRangeException(nameof(retention), retention, "Unknown keyed retention.");
        _retention = retention;
    }

    private VM? LastActive()
    {
        lock (MembershipGate) return _lastActive;
    }

    // The keys change only with the members, and the active key changes only
    // with Current, so the reads below track those native nodes (R15.1).

    /// <summary>
    /// The key of <see cref="CompositeVMBase{VM}.Current"/>, or the default value when nothing or a
    /// child without a key is current. When <typeparamref name="TKey"/> is a value type, that
    /// default is also a possible key: use <see cref="TryGetActiveKey"/>.
    /// </summary>
    public TKey? ActiveKey => TryGetActiveKey(out var key) ? key : default;

    /// <summary>
    /// Gets the key of <see cref="CompositeVMBase{VM}.Current"/>. Returns <see langword="false"/>
    /// when nothing or a child without a key is current.
    /// </summary>
    public bool TryGetActiveKey([MaybeNullWhen(false)] out TKey key)
    {
        var current = Current;
        var disposed = Status == ConstructionStatus.Disposed;
        key = default;
        if (current is null || disposed) return false;
        lock (MembershipGate) return _keyOfChild.TryGetValue(current, out key);
    }

    /// <summary>The child of <paramref name="key"/>, or null.</summary>
    public VM? TryGet(TKey key)
    {
        if (ReactiveGraph.NativeTracking) TrackNative(nameof(Count));
        if (Status == ConstructionStatus.Disposed) return null;
        lock (MembershipGate) return _childOfKey.TryGetValue(key, out var child) ? child : null;
    }

    /// <summary>
    /// Makes the child of <paramref name="key"/> current and returns it.
    /// <para>
    /// A key without a child gets the one that <paramref name="create"/> returns: it is added,
    /// constructed while this composite is Constructed, and then selected. With
    /// <see cref="KeyedRetention.DisposeInactive"/>, the child that was active before then leaves.
    /// </para>
    /// <para>
    /// The new child is constructed before the previous one leaves. When <paramref name="create"/>,
    /// the add or the construct fails, the previous child stays current, a new child that nobody
    /// owns is disposed, and the failure is thrown. A failure after the selection, such as a
    /// throwing destruct of the previous child, is thrown when the switch is complete.
    /// </para>
    /// </summary>
    /// <exception cref="InvalidOperationException">
    /// Another <see cref="Open"/> or <see cref="Close"/> of this composite is running. Nothing changed.
    /// </exception>
    public VM Open(TKey key, Func<TKey, VM> create)
    {
        ThrowHelper.ThrowIfNull(create, nameof(create));
        // R5.7: refused inside an evaluation frame, else untracked. Each change
        // inside is a library mutation (R15.2).
        return ReactiveGraph.LibraryOperation("Open()", LibraryOperationKind.Call, (Self: this, Key: key, Create: create),
            static s => s.Self.OpenNow(s.Key, s.Create));
    }

    private VM OpenNow(TKey key, Func<TKey, VM> create)
    {
        var operation = Begin(key);
        try
        {
            var child = TryGet(key);
            var refused = false;
            if (child is null || !SelectExisting(child, operation, out refused))
            {
                child = create(key);
                Expect(operation, child, adding: child);
                operation.Attempt(() => Add(child));
                if (!operation.Admitted)
                {
                    UnownedCandidates.Dispose(this, [child]);
                    operation.Rethrow();
                }
                refused = !operation.Attempt(() => Current = child);
            }
            if (LeavingAfterSelection(child, operation, refused) is { } leaving) Leave(leaving, operation);
            operation.Rethrow();
            return child;
        }
        finally { End(); }
    }

    /// <summary>
    /// Selects the child that the key already has. Returns false, and changes nothing, when the child
    /// lost the key after the lookup: the key then has no child (rule 2).
    /// </summary>
    private bool SelectExisting(VM child, Operation operation, out bool refused)
    {
        Expect(operation, child, adding: null);
        refused = !AttemptKeyed(child, operation, () => Current = child);
        return refused || operation.Kept;
    }

    /// <summary>The child that <see cref="Open"/> selects, which it adds first when it is new.</summary>
    private void Expect(Operation operation, VM child, VM? adding)
    {
        lock (MembershipGate)
        {
            operation.Child = child;
            operation.Adding = adding;
            operation.Selected = false;
        }
    }

    /// <summary>
    /// Test-only: runs after a call found a child by its key, and before the call selects or removes it.
    /// Production code never sets it.
    /// </summary>
    internal Action? BeforeKeyedChangeForTesting { get; set; }

    /// <summary>
    /// Attempts this call's own selection or removal of <paramref name="child"/>, which does nothing when
    /// the child has lost its key by then (<see cref="LostKeyLocked"/>).
    /// </summary>
    private bool AttemptKeyed(VM child, Operation operation, Action change)
    {
        BeforeKeyedChangeForTesting?.Invoke();
        operation.Kept = false;
        operation.Acting = child;
        var done = operation.Attempt(change);
        operation.Acting = null;
        return done;
    }

    /// <summary>
    /// The child that leaves once <paramref name="child"/> was selected or refused, if one does: the
    /// child that was active before a switch (rule 4), or a new child that the setter refused (rule 3).
    /// </summary>
    private VM? LeavingAfterSelection(VM child, Operation operation, bool refused)
    {
        lock (MembershipGate)
        {
            VM? leaving = null;
            if (operation.Selected || ReferenceEquals(_lastActive, child))
            {
                // A callback can have made the previous child active again.
                if (_retention == KeyedRetention.DisposeInactive &&
                    !ReferenceEquals(operation.Previous, child) &&
                    !ReferenceEquals(operation.Previous, _lastActive))
                    leaving = operation.Previous;
            }
            else if (refused && operation.Admitted) leaving = child;
            return leaving is not null && _keyOfChild.ContainsKey(leaving) ? leaving : null;
        }
    }

    /// <summary>
    /// Ends the child of <paramref name="key"/>, under either retention policy: it leaves this
    /// composite, is destructed when it is Constructed, and is disposed. Returns
    /// <see langword="false"/> when the key has no child.
    /// </summary>
    /// <exception cref="InvalidOperationException">
    /// Another <see cref="Open"/> or <see cref="Close"/> of this composite is running. Nothing changed.
    /// </exception>
    public bool Close(TKey key) => ReactiveGraph.LibraryOperation("Close()", LibraryOperationKind.Call,
        (Self: this, Key: key), static s => s.Self.CloseNow(s.Key));

    private bool CloseNow(TKey key)
    {
        var operation = Begin(key);
        try
        {
            if (TryGet(key) is not { } child) return false;
            var left = Leave(child, operation);
            operation.Rethrow();
            return left;
        }
        finally { End(); }
    }

    /// <summary>Rule 1: one Open or Close at a time, on any thread.</summary>
    private Operation Begin(TKey key)
    {
        lock (MembershipGate)
        {
            if (_operation is not null)
                throw new InvalidOperationException($"'{Name}' is already opening or closing a key.");
            return _operation = new Operation(key, _lastActive);
        }
    }

    private void End()
    {
        lock (MembershipGate) _operation = null;
    }

    /// <summary>
    /// Removes <paramref name="child"/> and ends its life. Returns false when this call did not remove it.
    /// </summary>
    private bool Leave(VM child, Operation operation)
    {
        // Remove also throws when a subscriber fails after the child has left, so only the check under the
        // gate tells: a child that kept its key until there left in the same section.
        AttemptKeyed(child, operation, () => Remove(child));
        if (operation.Kept) UnownedCandidates.Retire(child, ref operation.Failure);
        return operation.Kept;
    }

    // ── Member hooks (under the membership gate) ──────────────────────────────

    private protected override void OnMemberAdmittedLocked(VM child)
    {
        // Only the add of the running Open gives a key, and only once (rule 7).
        if (_operation is not { } operation || !operation.IsOwn(operation.Adding, child)) return;
        operation.Adding = null;
        operation.Admitted = true;
        _childOfKey[operation.Key] = child;
        _keyOfChild[child] = operation.Key;
        CommitKeysLocked();
    }

    private protected override void OnMemberLeftLocked(VM child)
    {
        if (_keyOfChild.TryGetValue(child, out var key))
        {
            _keyOfChild.Remove(child);
            _childOfKey.Remove(key);
            CommitKeysLocked();
        }
        if (ReferenceEquals(_lastActive, child)) _lastActive = null;
    }

    private protected override bool LostKeyLocked(VM child)
    {
        if (_operation is not { } operation || !operation.IsOwn(operation.Acting, child)) return false;
        operation.Acting = null;
        operation.Kept = _keyOfChild.ContainsKey(child);
        return !operation.Kept;
    }

    private protected override void OnCurrentCommittedLocked(VM? value)
    {
        if (value is not null && _operation is { } operation && ReferenceEquals(operation.Child, value))
            operation.Selected = true;
        // The clear of a destruct keeps the child, so that the next construct selects it again.
        if (value is null && Status == ConstructionStatus.Destructing) return;
        _lastActive = value is not null && _keyOfChild.ContainsKey(value) ? value : null;
    }

    /// <summary>
    /// R15.2: a key can change later than the children list, and TryGet reads the membership node, so
    /// that node commits again here.
    /// </summary>
    private void CommitKeysLocked()
    {
        if (ReactiveGraph.NativeTracking) CommitNative(nameof(Count));
    }

    /// <summary>
    /// A running Open or Close, and what the member hooks told it. The hooks run on the thread that
    /// changes the members, which can be another one.
    /// </summary>
    private sealed class Operation(TKey key, VM? previous)
    {
        private readonly int _threadId = Environment.CurrentManagedThreadId;

        internal readonly TKey Key = key;

        /// <summary>The child that was active when the call started.</summary>
        internal readonly VM? Previous = previous;

        /// <summary>The child that Open selects.</summary>
        internal volatile VM? Child;

        /// <summary>The new child that Open adds now, until the add admits it.</summary>
        internal volatile VM? Adding;

        /// <summary>The child with a key that the call selects or removes now, until the change commits.</summary>
        internal volatile VM? Acting;
        internal volatile bool Admitted;
        internal volatile bool Selected;

        /// <summary>Whether <see cref="Acting"/> still had its key where that change commits.</summary>
        internal bool Kept;

        /// <summary>The first failure of a step.</summary>
        internal ExceptionDispatchInfo? Failure;

        /// <summary>Runs <paramref name="step"/> and keeps its failure. Returns false when it failed.</summary>
        internal bool Attempt(Action step)
        {
            ExceptionDispatchInfo? failure = null;
            FirstFailure.Capture(ref failure, step);
            Failure ??= failure;
            return failure is null;
        }

        internal void Rethrow() => Failure?.Throw();

        /// <summary>Whether a change of <paramref name="child"/> on this thread is the call's own change.</summary>
        internal bool IsOwn(VM? expected, VM child)
            => ReferenceEquals(expected, child) && _threadId == Environment.CurrentManagedThreadId;
    }
}
