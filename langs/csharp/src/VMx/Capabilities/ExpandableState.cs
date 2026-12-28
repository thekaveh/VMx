using System.Reactive;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using System.Windows.Input;
using VMx.Commands;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Capabilities;

/// <summary>
/// Composition-friendly helper that bundles <see cref="IExpandable"/>,
/// <see cref="ICollapsible"/>, and <see cref="IExpansionTogglable"/> with a
/// change observable and the matching commands. See
/// spec/05-component-vm.md §8, ADR-0015, and ADR-0159.
/// </summary>
public sealed class ExpandableState : IExpandable, ICollapsible, IExpansionTogglable, IDisposable, INativeNodeSource
{
    private readonly Subject<bool> _changes = new();
    private readonly IsolatedObservable<bool> _isExpandedChanged;
    private bool _isExpanded;
    private bool _disposed;

    // The changes that wait for delivery, in order. A change that a subscriber makes
    // while it receives a value waits here, so every subscriber receives the changes in
    // order (spec/05 §8). _gate also orders a change from another thread. It is never
    // held while a value is delivered.
    private readonly object _gate = new();
    private readonly Queue<bool> _pending = new();
    private bool _delivering;

    // Built on first read (ADR-0159), so a helper whose commands are never read
    // holds no trigger subscriptions and disposal creates none.
    private RelayCommand? _expandCommand;
    private RelayCommand? _collapseCommand;
    private RelayCommand? _toggleExpansionCommand;

    /// <summary>Creates a new <see cref="ExpandableState"/> (initial: collapsed).</summary>
    public ExpandableState(bool initiallyExpanded = false)
    {
        _isExpanded = initiallyExpanded;
        _isExpandedChanged = new IsolatedObservable<bool>(_changes.CompletesAfterDispose(), captureCompletionFailures: true);
    }

    /// <inheritdoc/>
    public bool IsExpanded
    {
        get
        {
            TrackNative(nameof(IsExpanded));
            return _isExpanded;
        }
    }

    // IsExpanded is a native node of registered reactive state (R15.1). Each
    // change is one library operation: it is refused inside an evaluation
    // frame (R5.7), and commits the node before it delivers (R15.2).

    private void TrackNative(string name)
    {
        if (ReactiveGraph.NativeTracking && !_disposed) NativeNodes.Track(this, name);
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not nameof(IsExpanded)) return false;
        TrackNative(name);
        return true;
    }

    /// <summary>
    /// Emits the new value every time <see cref="IsExpanded"/> changes. A
    /// change that a subscriber makes while it receives a value is delivered
    /// after that value has reached every subscriber (ADR-0474). A
    /// subscriber that throws stays attached, and its failure is discarded
    /// (spec/03 §3.6, ADR-0191).
    /// </summary>
    public IObservable<bool> IsExpandedChanged => _isExpandedChanged;

    /// <summary>
    /// Runs <see cref="Expand"/> when <see cref="CanExpand"/> is true. This
    /// helper owns the command: <see cref="Dispose"/> disposes it, and callers
    /// must not.
    /// </summary>
    public ICommand ExpandCommand => _expandCommand ??= BuildCommand(CanExpand, Expand);

    /// <summary>
    /// Runs <see cref="Collapse"/> when <see cref="CanCollapse"/> is true. This
    /// helper owns the command: <see cref="Dispose"/> disposes it, and callers
    /// must not.
    /// </summary>
    public ICommand CollapseCommand => _collapseCommand ??= BuildCommand(CanCollapse, Collapse);

    /// <summary>
    /// Runs <see cref="ToggleExpansion"/> when <see cref="CanToggleExpansion"/>
    /// is true. This helper owns the command: <see cref="Dispose"/> disposes
    /// it, and callers must not.
    /// </summary>
    public ICommand ToggleExpansionCommand =>
        _toggleExpansionCommand ??= BuildCommand(CanToggleExpansion, ToggleExpansion);

    /// <inheritdoc/>
    public bool CanExpand() => !IsExpanded;

    /// <inheritdoc/>
    public void Expand() => SetExpansion("Expand()", true);

    /// <inheritdoc/>
    public bool CanCollapse() => IsExpanded;

    /// <inheritdoc/>
    public void Collapse() => SetExpansion("Collapse()", false);

    private void SetExpansion(string operation, bool expanded)
        => ReactiveGraph.LibraryOperation(operation, LibraryOperationKind.Publication, (Self: this, Expanded: expanded),
            static s => s.Self.SetExpansionCore(s.Expanded));

    private void SetExpansionCore(bool expanded)
    {
        lock (_gate)
        {
            if (_disposed || _isExpanded == expanded) return;
            _isExpanded = expanded;
            _pending.Enqueue(expanded);
        }
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, nameof(IsExpanded));
        DeliverPending();
    }

    // Delivers the waiting changes in order, unless another call already does.
    private void DeliverPending()
    {
        while (true)
        {
            bool next;
            lock (_gate)
            {
                if (_delivering || _pending.Count == 0) return;
                _delivering = true;
                next = _pending.Dequeue();
            }
            try
            {
                _changes.OnNext(next);
            }
            finally
            {
                lock (_gate) _delivering = false;
            }
        }
    }

    /// <inheritdoc/>
    public bool CanToggleExpansion() => true;

    /// <inheritdoc/>
    public void ToggleExpansion()
    {
        if (_isExpanded) Collapse(); else Expand();
    }

    /// <summary>
    /// Sets <see cref="IsExpanded"/> to <paramref name="expanded"/>: true has the
    /// effect of <see cref="Expand"/>, false of <see cref="Collapse"/>. A call with
    /// the current value changes nothing: no <see cref="IsExpandedChanged"/>
    /// emission and no command re-evaluation. After <see cref="Dispose"/> the call
    /// does nothing. This is not a setter: <see cref="IsExpanded"/> stays read-only
    /// (spec/05-component-vm.md §8, ADR-0339).
    /// </summary>
    public void SetExpanded(bool expanded)
    {
        if (expanded) Expand(); else Collapse();
    }

    /// <summary>
    /// Disposes the commands that were read, then completes the
    /// <see cref="IsExpandedChanged"/> observable.
    /// </summary>
    public void Dispose() => ReactiveGraph.LibraryOperation("Dispose()", LibraryOperationKind.Publication, this,
        static self => self.DisposeCore());

    private void DisposeCore()
    {
        lock (_gate)
        {
            if (_disposed) return;
            _disposed = true;
            _pending.Clear();
        }
        if (ReactiveGraph.NativeTracking) NativeNodes.Drop(this);
        // A throwing observer must not skip a later step. Run every step, then
        // rethrow the first failure (#768).
        ExceptionDispatchInfo? firstError = null;
        if (_expandCommand is not null) FirstFailure.Capture(ref firstError, _expandCommand.Dispose);
        if (_collapseCommand is not null) FirstFailure.Capture(ref firstError, _collapseCommand.Dispose);
        if (_toggleExpansionCommand is not null)
            FirstFailure.Capture(ref firstError, _toggleExpansionCommand.Dispose);
        FirstFailure.Capture(ref firstError, _changes.OnCompleted);
        firstError ??= _isExpandedChanged.TakeCompletionFailure();
        FirstFailure.Capture(ref firstError, _changes.Dispose);
        firstError?.Throw();
    }

    // A command read after disposal is built without the disposed trigger
    // subject and disposed at once, so it is inert like the others (ADR-0068).
    private RelayCommand BuildCommand(Func<bool> predicate, Action task)
    {
        var builder = RelayCommand.Builder().UntrackedPredicate().Predicate(predicate).Task(task);
        if (!_disposed)
            builder = builder.Triggers(_changes.Select(static _ => Unit.Default));
        var command = builder.Build();
        if (_disposed) command.Dispose();
        return command;
    }
}
