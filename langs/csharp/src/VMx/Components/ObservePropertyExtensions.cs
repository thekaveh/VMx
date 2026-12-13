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
    /// and registers nothing on the view-model; disposing a subscription detaches it.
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

        private sealed class Subscription(
            PropertyValueStream<TSource, TProperty> owner,
            IObserver<TProperty> observer) : IDisposable
        {
            // One lock serializes the baseline read, every notification and the terminal
            // event, so emitted values stay in the order the source changed.
            private readonly object _gate = new();
            private TProperty _last = default!;
            private bool _started;
            private bool _done;

            public void Start()
            {
                lock (_gate)
                {
                    // Attach first, so a disposal that lands after the status check below
                    // is still delivered to this subscription.
                    owner._source.PropertyChanged += OnPropertyChanged;

                    if (owner._source.Status == ConstructionStatus.Disposed)
                    {
                        Complete();
                        return;
                    }

                    try
                    {
                        _last = owner._getter(owner._source);
                    }
                    catch (Exception error)
                    {
                        Fail(error);
                        return;
                    }

                    _started = true;
                    observer.OnNext(_last);
                }
            }

            public void Dispose()
            {
                lock (_gate)
                {
                    Detach();
                }
            }

            private void OnPropertyChanged(object? sender, PropertyChangedEventArgs e)
            {
                lock (_gate)
                {
                    if (_done || !_started) return;

                    if (e.PropertyName == owner._propertyName)
                    {
                        TProperty next;
                        bool changed;
                        try
                        {
                            next = owner._getter(owner._source);
                            changed = !owner._comparer.Equals(_last, next);
                        }
                        catch (Exception error)
                        {
                            Fail(error);
                            return;
                        }

                        if (changed)
                        {
                            _last = next;
                            observer.OnNext(next);
                        }

                        // A subscriber may have disposed this subscription re-entrantly.
                        if (_done) return;
                    }

                    // Disposal sets Status to Disposed before it raises IsConstructed, its last
                    // local notification (spec/05 §2.4 rule 5).
                    if (e.PropertyName == nameof(IComponentVM.IsConstructed)
                        && owner._source.Status == ConstructionStatus.Disposed)
                    {
                        Complete();
                    }
                }
            }

            private void Complete()
            {
                if (_done) return;
                Detach();
                observer.OnCompleted();
            }

            private void Fail(Exception error)
            {
                if (_done) return;
                Detach();
                observer.OnError(error);
            }

            private void Detach()
            {
                if (_done) return;
                _done = true;
                owner._source.PropertyChanged -= OnPropertyChanged;
            }
        }
    }
}
