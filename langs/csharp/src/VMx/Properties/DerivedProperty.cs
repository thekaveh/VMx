using System.Diagnostics.CodeAnalysis;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Properties;

/// <summary>
/// A read-only-or-read-write value computed from one or more source observables
/// via a pure transform. See spec/15-derived-properties.md and ADR-0011.
/// </summary>
public sealed class DerivedProperty<TValue> : IDisposable, INativeNodeSource
{
    private readonly Subject<TValue> _changes = new();
    private readonly IsolatedObservable<TValue> _valueChanged;
    private readonly CurrentValueStream<TValue> _values = new();
    private readonly IsolatedObservable<TValue> _valuesView;
    private readonly IDisposable _subscription;
    private readonly Func<TValue, bool>? _canSet;
    private readonly Action<TValue>? _setAction;

    // No initial value until a source emits. [MaybeNull] is the honest annotation
    // for an unconstrained generic field that is legitimately default/null before
    // first emission — reads are gated by _hasValue (see the Value getter), so the
    // single `!` there is a guarded assertion, not a blanket `default!` suppression.
    [MaybeNull]
    private TValue _value;
    private bool _hasValue;
    private bool _disposed;

    // The changes that wait for delivery, in order. A change that a subscriber causes
    // while it receives a value waits here, so every subscriber receives the values
    // in order (ADR-0474, spec/15 §4.3). _gate orders a change from another thread.
    // It is never held while a value is delivered.
    private readonly object _gate = new();
    private readonly Queue<TValue> _pending = new();
    private bool _delivering;

    internal DerivedProperty(
        IObservable<Func<TValue>> computations,
        Func<TValue, bool>? canSet,
        Action<TValue>? setAction)
    {
        _canSet = canSet;
        _setAction = setAction;
        _valueChanged = new IsolatedObservable<TValue>(_changes.CompletesAfterDispose(), captureCompletionFailures: true);
        _valuesView = new IsolatedObservable<TValue>(_values, captureCompletionFailures: true);
        _subscription = computations.Subscribe(Recompute, OnSourceError);
    }

    // Value is a native node of registered reactive state (R15.1). A recompute
    // is one library operation, which commits the node before it delivers
    // (R15.2). A source causes it, so a failure of an observer of a dependent
    // never reaches that source or detaches this subscription.
    private void Recompute(Func<TValue> compute)
        => ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Publication, (Self: this, Compute: compute),
            static s => s.Self.OnCompute(s.Compute), streamFed: true);

    // A failing transform stops that one recompute: the last value stays, nothing
    // is published, and the subscription stays (spec/15 §4.2). The failure takes
    // the discard route of spec/03 §3.6, as SearchableState does.
    private void OnCompute(Func<TValue> compute)
    {
        TValue v;
        try
        {
            v = compute();
        }
        catch (Exception)
        {
            return;
        }
        OnNext(v);
    }

    // A failing source ends that source; the property keeps its last value and
    // stays subscribed (spec/15 §4.2, spec/03 §3.6).
    private static void OnSourceError(Exception error)
    {
    }

    private void OnNext(TValue v)
    {
        var first = !_hasValue;
        // _value is non-null when _hasValue is true: OnNext has stored a prior emission.
        if (!first && EqualityComparer<TValue>.Default.Equals(v, _value!)) return;
        // Commit first, then deliver. The subscribers are isolated, so a
        // failing one never reaches the source or detaches this subscription
        // (spec/03 §3.6, ADR-0191).
        _value = v;
        _hasValue = true;
        _values.Set(v);
        CommitValue();
        // The first value is not a ValueChanged emission (DPROP-009).
        if (!first) SendChange(v);
        _values.Deliver();
    }

    // Dispose() on another thread can dispose _changes while a value is on its way
    // here, and a send then throws. The value is dropped, so the error does not
    // reach the source. The subscribers are isolated, so only _changes throws here.
    private void SendChange(TValue v)
    {
        lock (_gate) _pending.Enqueue(v);
        DeliverPending();
    }

    // Delivers the waiting changes in order, unless another call already does.
    private void DeliverPending()
    {
        while (true)
        {
            TValue next;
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
            catch (ObjectDisposedException)
            {
            }
            finally
            {
                lock (_gate) _delivering = false;
            }
        }
    }

    private void CommitValue()
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, nameof(Value));
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not nameof(Value)) return false;
        TrackValue();
        return true;
    }

    private void TrackValue()
    {
        if (ReactiveGraph.NativeTracking && !_disposed) NativeNodes.Track(this, nameof(Value));
    }

    /// <summary>Current value. Requires at least one source emission to have occurred.</summary>
    public TValue Value
    {
        get
        {
            // Also while there is no value: the first one then evaluates the reader again.
            TrackValue();
            if (!_hasValue)
                throw new InvalidOperationException("Derived property has no value yet — no source has emitted.");
            return _value!;
        }
    }

    /// <summary>Emits on every distinct recompute. Does not replay the initial value.
    /// A subscriber that throws stays attached, and its failure is discarded
    /// (spec/03 §3.6, ADR-0191).</summary>
    public IObservable<TValue> ValueChanged => _valueChanged;

    /// <summary>Replays the current value to each new subscriber, then emits each later value, the
    /// first one included. Each value arrives after its <see cref="ValueChanged"/> emission. The
    /// stream completes on <see cref="Dispose"/>, and a later subscriber receives completion only
    /// (spec/15 §4.3, ADR-0450). A subscriber that throws stays attached, and its failure is
    /// discarded.</summary>
    public IObservable<TValue> Values => _valuesView;

    /// <summary>Returns true when <see cref="SetValue"/> may be called with <paramref name="value"/>.
    /// Always false after disposal, so a disposed property rejects writes (spec/15 §4).</summary>
    public bool CanSet(TValue value) => !_disposed && _canSet is not null && _canSet(value);

    /// <summary>Invokes the write-back action with <paramref name="value"/>.
    /// Raises if <see cref="CanSet"/> returns false.</summary>
    public void SetValue(TValue value)
        // The write-back action is user code, so its writes deliver as they happen (R15.2).
        => ReactiveGraph.LibraryOperation("SetValue()", LibraryOperationKind.Mutation, (Self: this, Value: value),
            static s =>
            {
                if (!s.Self.CanSet(s.Value))
                    throw new InvalidOperationException("CanSet returned false for the given value.");
                s.Self._setAction?.Invoke(s.Value);
            });

    /// <summary>Tears down source subscriptions and completes <see cref="ValueChanged"/>
    /// and <see cref="Values"/>.</summary>
    public void Dispose()
        => ReactiveGraph.LibraryOperation("Dispose()", LibraryOperationKind.Publication, this,
            static self => self.DisposeCore());

    private void DisposeCore()
    {
        if (_disposed) return;
        _disposed = true;
        // The changes that wait are dropped, so the stream completes once and no
        // value reaches a subscriber after disposal (ADR-0474 §2).
        lock (_gate) _pending.Clear();
        if (ReactiveGraph.NativeTracking) NativeNodes.Drop(this);
        // Best-effort teardown: a throwing completion observer must not skip
        // the later completion observers or disposing the subject. Run every
        // step, then rethrow the first failure.
        ExceptionDispatchInfo? firstError = null;
        FirstFailure.Capture(ref firstError, _subscription.Dispose);
        FirstFailure.Capture(ref firstError, _changes.OnCompleted);
        firstError ??= _valueChanged.TakeCompletionFailure();
        _values.Complete();
        firstError ??= _valuesView.TakeCompletionFailure();
        FirstFailure.Capture(ref firstError, _changes.Dispose);
        firstError?.Throw();
    }
}

/// <summary>Factories for <see cref="DerivedProperty{TValue}"/>. See ADR-0011.</summary>
public static class DerivedProperty
{
    /// <summary>Build from a single source.</summary>
    public static DerivedProperty<TValue> From<T1, TValue>(
        IObservable<T1> s1,
        Func<T1, TValue> transform,
        Func<TValue, bool>? canSet = null,
        Action<TValue>? setAction = null)
    {
        return new DerivedProperty<TValue>(s1.Select(v1 => (Func<TValue>)(() => transform(v1))), canSet, setAction);
    }

    /// <summary>Build from two sources.</summary>
    public static DerivedProperty<TValue> From<T1, T2, TValue>(
        IObservable<T1> s1, IObservable<T2> s2,
        Func<T1, T2, TValue> transform,
        Func<TValue, bool>? canSet = null,
        Action<TValue>? setAction = null)
    {
        return new DerivedProperty<TValue>(
            s1.CombineLatest(s2, (v1, v2) => (Func<TValue>)(() => transform(v1, v2))), canSet, setAction);
    }

    /// <summary>Build from three sources.</summary>
    public static DerivedProperty<TValue> From<T1, T2, T3, TValue>(
        IObservable<T1> s1, IObservable<T2> s2, IObservable<T3> s3,
        Func<T1, T2, T3, TValue> transform,
        Func<TValue, bool>? canSet = null,
        Action<TValue>? setAction = null)
    {
        return new DerivedProperty<TValue>(
            s1.CombineLatest(s2, s3, (v1, v2, v3) => (Func<TValue>)(() => transform(v1, v2, v3))), canSet, setAction);
    }

    /// <summary>Build from four sources.</summary>
    public static DerivedProperty<TValue> From<T1, T2, T3, T4, TValue>(
        IObservable<T1> s1, IObservable<T2> s2, IObservable<T3> s3, IObservable<T4> s4,
        Func<T1, T2, T3, T4, TValue> transform,
        Func<TValue, bool>? canSet = null,
        Action<TValue>? setAction = null)
    {
        return new DerivedProperty<TValue>(
            s1.CombineLatest(s2, s3, s4, (v1, v2, v3, v4) => (Func<TValue>)(() => transform(v1, v2, v3, v4))),
            canSet, setAction);
    }

    /// <summary>Build from five sources.</summary>
    public static DerivedProperty<TValue> From<T1, T2, T3, T4, T5, TValue>(
        IObservable<T1> s1, IObservable<T2> s2, IObservable<T3> s3, IObservable<T4> s4, IObservable<T5> s5,
        Func<T1, T2, T3, T4, T5, TValue> transform,
        Func<TValue, bool>? canSet = null,
        Action<TValue>? setAction = null)
    {
        return new DerivedProperty<TValue>(
            s1.CombineLatest(s2, s3, s4, s5, (v1, v2, v3, v4, v5) => (Func<TValue>)(() => transform(v1, v2, v3, v4, v5))),
            canSet, setAction);
    }

    /// <summary>Build from N sources (N may exceed 5; the per-source type is erased).</summary>
    public static DerivedProperty<TValue> FromSources<TValue>(
        IReadOnlyList<IObservable<object?>> sources,
        Func<IReadOnlyList<object?>, TValue> transform,
        Func<TValue, bool>? canSet = null,
        Action<TValue>? setAction = null)
    {
        if (sources.Count == 0)
            throw new ArgumentException("At least one source is required.", nameof(sources));
        var stream = Observable.CombineLatest<object?>(sources)
            .Select(values => (Func<TValue>)(() => transform((IReadOnlyList<object?>)values)));
        return new DerivedProperty<TValue>(stream, canSet, setAction);
    }

    /// <summary>Deprecated alias of <see cref="FromSources{TValue}"/>.</summary>
    [Obsolete("Use DerivedProperty.FromSources. FromMany is removed in the next major version (#1586).")]
    public static DerivedProperty<TValue> FromMany<TValue>(
        IReadOnlyList<IObservable<object?>> sources,
        Func<IReadOnlyList<object?>, TValue> transform,
        Func<TValue, bool>? canSet = null,
        Action<TValue>? setAction = null)
        => FromSources(sources, transform, canSet, setAction);
}
