using System.ComponentModel;
using System.Linq.Expressions;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Messages;

namespace VMx.Components;

/// <summary>
/// Typed value streams of one property of one component view-model (spec/05 §2.4).
/// </summary>
public static class ObservePropertyExtensions
{
    /// <summary>
    /// Returns the value stream of one property of <paramref name="source"/>. Each subscription
    /// emits the property's current value during the subscribe call, then each later value that
    /// differs from the previous emitted value, and completes when <paramref name="source"/> is
    /// disposed. The stream reads the VM-local <c>PropertyChanged</c> surface, not the message hub,
    /// and registers nothing on the view-model; disposing a subscription detaches it. The property
    /// can change on more than one thread: a subscription delivers one value at a time and no older
    /// value after a newer one, and it can skip a value that a newer one replaced (ADR-0478).
    /// </summary>
    /// <typeparam name="TSource">The component view-model type.</typeparam>
    /// <typeparam name="TProperty">The property value type.</typeparam>
    /// <param name="source">The view-model to observe.</param>
    /// <param name="property">A simple member-access expression naming the property, e.g. <c>vm => vm.Count</c>.</param>
    /// <param name="equalityComparer">
    /// Optional comparer that decides whether a value equals the previous one; defaults to
    /// <see cref="EqualityComparer{T}.Default"/>.
    /// </param>
    /// <returns>
    /// A cold observable. A getter or comparer failure ends the subscription with <c>OnError</c>;
    /// a subscriber's failure in <c>OnNext</c> is discarded and the subscription stays attached,
    /// as for the hub helpers (spec/03 §3.6).
    /// </returns>
    public static IObservable<TProperty> ObserveProperty<TSource, TProperty>(
        this TSource source,
        Expression<Func<TSource, TProperty>> property,
        IEqualityComparer<TProperty>? equalityComparer = null)
        where TSource : class, IComponentVM
    {
        ThrowHelper.ThrowIfNull(source, nameof(source));
        ThrowHelper.ThrowIfNull(property, nameof(property));

        var propertyName = PropertyValueChangedExtensions.ExtractPropertyName(property);
        var stream = new PropertyValueStream<TSource, TProperty>(
            source,
            propertyName,
            property.Compile(),
            equalityComparer ?? EqualityComparer<TProperty>.Default);
        return new IsolatedObservable<TProperty>(stream);
    }

    private sealed class PropertyValueStream<TSource, TProperty> : IObservable<TProperty>
        where TSource : class, IComponentVM
    {
        private readonly TSource _source;
        private readonly string _propertyName;
        private readonly Func<TSource, TProperty> _getter;
        private readonly IEqualityComparer<TProperty> _comparer;

        public PropertyValueStream(
            TSource source,
            string propertyName,
            Func<TSource, TProperty> getter,
            IEqualityComparer<TProperty> comparer)
        {
            _source = source;
            _propertyName = propertyName;
            _getter = getter;
            _comparer = comparer;
        }

        public IDisposable Subscribe(IObserver<TProperty> observer)
        {
            var subscription = new Subscription(this, observer);
            subscription.Start();
            return subscription;
        }

        // One subscription (spec/05 §2.4 rule 8). A read is accepted only if no other read was
        // accepted since it began; else the property is read again. Each accepted read therefore
        // began after the one before it ended, so the values are queued in the order in which the
        // property had them. One thread at a time delivers the queue. _gate guards the state, and
        // it is not held while the getter, the comparer or the observer runs.
        private sealed class Subscription(
            PropertyValueStream<TSource, TProperty> owner,
            IObserver<TProperty> observer) : IDisposable
        {
            private readonly object _gate = new();
            private readonly Queue<TProperty> _queue = new();

            // The value of the last accepted read that changed it, once _established.
            private TProperty _baseline = default!;
            private bool _established;

            // Counts the accepted reads.
            private long _accepted;

            // Notifications whose read is not finished.
            private int _reading;

            // The property was announced before the baseline was read.
            private bool _announcedEarly;
            private bool _delivering;

            // The source completed during a read, so the stream completes after its value.
            private bool _completing;

            // The stream takes no more values. _terminal runs after the queued ones.
            private bool _ended;
            private Action? _terminal;

            public void Start()
            {
                // Attach first, so a change or a disposal that lands during the first read is
                // still delivered to this subscription.
                owner._source.PropertyChanged += OnPropertyChanged;
                if (owner._source.Status == ConstructionStatus.Disposed)
                {
                    End(observer.OnCompleted);
                    return;
                }

                TProperty value;
                try
                {
                    value = owner._getter(owner._source);
                }
                catch (Exception error)
                {
                    End(() => observer.OnError(error));
                    return;
                }

                lock (_gate)
                {
                    if (_ended) return;
                    _baseline = value;
                    _established = true;
                    _queue.Enqueue(value);
                    _delivering = true;
                    if (_announcedEarly) _reading++;
                }
                Deliver();
                if (_announcedEarly) ReadChange();
            }

            public void Dispose()
            {
                lock (_gate)
                {
                    _ended = true;
                    _terminal = null;
                    _queue.Clear();
                }
                Detach();
            }

            private void OnPropertyChanged(object? sender, PropertyChangedEventArgs e)
            {
                if (e.PropertyName == owner._propertyName) OnAnnounced();

                // Disposal sets Status to Disposed before it raises IsConstructed, its last
                // local notification (spec/05 §2.4 rule 5).
                if (e.PropertyName == nameof(IComponentVM.IsConstructed)
                    && owner._source.Status == ConstructionStatus.Disposed)
                {
                    Complete();
                }
            }

            private void OnAnnounced()
            {
                lock (_gate)
                {
                    if (!_established)
                    {
                        _announcedEarly = true;
                        return;
                    }
                    _reading++;
                }
                ReadChange();
            }

            // Reads the property for one notification, which _reading counts already.
            private void ReadChange()
            {
                while (true)
                {
                    long accepted;
                    TProperty baseline;
                    lock (_gate)
                    {
                        if (_ended) return;
                        accepted = _accepted;
                        baseline = _baseline;
                    }

                    TProperty value;
                    bool differs;
                    try
                    {
                        value = owner._getter(owner._source);
                        differs = !owner._comparer.Equals(baseline, value);
                    }
                    catch (Exception error)
                    {
                        End(() => observer.OnError(error));
                        return;
                    }

                    var completed = false;
                    bool claimed;
                    lock (_gate)
                    {
                        if (_ended) return;
                        if (accepted != _accepted) continue;
                        _accepted++;
                        if (differs)
                        {
                            _baseline = value;
                            _queue.Enqueue(value);
                        }
                        _reading--;
                        if (_completing && _reading == 0)
                        {
                            completed = _ended = true;
                            _terminal = observer.OnCompleted;
                        }
                        claimed = !_delivering;
                        _delivering = true;
                    }
                    if (completed) Detach();
                    if (claimed) Deliver();
                    return;
                }
            }

            private void Complete()
            {
                lock (_gate)
                {
                    if (_reading > 0)
                    {
                        _completing = true;
                        return;
                    }
                }
                End(observer.OnCompleted);
            }

            // Detaches, and runs terminal after the queued values.
            private void End(Action terminal)
            {
                bool claimed;
                lock (_gate)
                {
                    if (_ended) return;
                    _ended = true;
                    _terminal = terminal;
                    claimed = !_delivering;
                    _delivering = true;
                }
                Detach();
                if (claimed) Deliver();
            }

            // Delivers the queued values, then the terminal. The caller claimed _delivering.
            private void Deliver()
            {
                while (true)
                {
                    TProperty value = default!;
                    Action? terminal = null;
                    lock (_gate)
                    {
                        if (_queue.Count > 0)
                        {
                            value = _queue.Dequeue();
                        }
                        else if (_terminal is not null)
                        {
                            terminal = _terminal;
                            _terminal = null;
                        }
                        else
                        {
                            _delivering = false;
                            return;
                        }
                    }

                    try
                    {
                        if (terminal is null) observer.OnNext(value);
                        else terminal();
                    }
                    catch
                    {
                        lock (_gate) _delivering = false;
                        throw;
                    }
                }
            }

            private void Detach() => owner._source.PropertyChanged -= OnPropertyChanged;
        }
    }
}
