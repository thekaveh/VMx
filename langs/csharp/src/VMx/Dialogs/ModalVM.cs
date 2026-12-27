using System.Reactive.Subjects;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Dialogs;

/// <summary>
/// Small base implementation for result-bearing VM-backed modals.
/// </summary>
/// <typeparam name="T">Modal result type.</typeparam>
public sealed class ModalVM<T> : IDismissalNotifyingModalVM<T>, INativeNodeSource
{
    private readonly TaskCompletionSource<T> _completion =
        new(TaskCreationOptions.RunContinuationsAsynchronously);

    // Replays the accepted result to a late subscriber. Emits once, inside Dismiss (ADR-0319).
    private readonly AsyncSubject<T> _dismissed = new();
    private readonly IsolatedObservable<T> _dismissedView;

    // Guards the claim: the first Dismiss to take the lock sets _result and _isDismissed.
    private readonly object _gate = new();
    private bool _isDismissed;
    private T? _result;

    /// <summary>Creates a modal with the result used for cancellation/disposal.</summary>
    public ModalVM(T cancellationResult)
    {
        CancellationResult = cancellationResult;
        _dismissedView = new IsolatedObservable<T>(_dismissed, captureCompletionFailures: true);
    }

    /// <inheritdoc/>
    public T CancellationResult { get; }

    // IsDismissed is a native node of registered reactive state (R15.1), and
    // Result reads it too, because both change in the one dismissal. The
    // dismissal commits the node before Dismissed delivers (R15.2). Nothing
    // changes after it, so it also drops the node.

    private void TrackDismissal()
    {
        if (ReactiveGraph.NativeTracking && !Volatile.Read(ref _isDismissed))
            NativeNodes.Track(this, nameof(IsDismissed));
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not (nameof(IsDismissed) or nameof(Result))) return false;
        TrackDismissal();
        return true;
    }

    /// <inheritdoc/>
    public T? Result
    {
        get
        {
            TrackDismissal();
            lock (_gate) return _result;
        }
    }

    /// <inheritdoc/>
    public bool IsDismissed
    {
        get
        {
            TrackDismissal();
            lock (_gate) return _isDismissed;
        }
    }

    /// <inheritdoc/>
    public Task<T> Completion => _completion.Task;

    /// <inheritdoc/>
    public IObservable<T> Dismissed => _dismissedView;

    /// <inheritdoc/>
    public void Dismiss(T result)
        => ReactiveGraph.LibraryOperation("Dismiss()", LibraryOperationKind.Publication, (Self: this, Result: result),
            static s => s.Self.DismissCore(s.Result));

    private void DismissCore(T result)
    {
        lock (_gate)
        {
            if (_isDismissed) return;
            _result = result;
            _isDismissed = true;
        }
        if (ReactiveGraph.NativeTracking)
        {
            NativeNodes.Commit(this, nameof(IsDismissed));
            NativeNodes.Drop(this);
        }
        // Outside the lock, so a subscriber can read IsDismissed and Result, and a
        // subscriber that throws is isolated (spec/03 §3.6, stream-fed route).
        _dismissed.OnNext(result);
        _dismissed.OnCompleted();
        _ = _dismissedView.TakeCompletionFailure();
        _completion.TrySetResult(result);
    }

    /// <summary>Cancel the modal with <see cref="CancellationResult"/>. Idempotent.</summary>
    public void Dispose()
    {
        Dismiss(CancellationResult);
    }
}
