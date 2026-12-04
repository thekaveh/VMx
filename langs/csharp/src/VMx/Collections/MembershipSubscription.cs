using System.Collections.Specialized;
using System.Reactive.Disposables;
using VMx.Internal;

namespace VMx.Collections;

/// <summary>
/// Backs <see cref="IObservableMembershipSource{T}.SubscribeMembership"/> for the
/// membership sources of this library. The callback takes no arguments, and disposing
/// the returned subscription removes its handler. The handler is attached through
/// <see cref="INotifyCollectionChanged.CollectionChanged"/>, so a
/// <see cref="ServicedObservableCollection{T}"/> override of that event receives it.
/// </summary>
internal static class MembershipSubscription
{
    internal static IDisposable Subscribe(INotifyCollectionChanged source, Action callback)
    {
        ThrowHelper.ThrowIfNull(callback, nameof(callback));
        NotifyCollectionChangedEventHandler handler = (_, _) => callback();
        source.CollectionChanged += handler;
        return Disposable.Create(() => source.CollectionChanged -= handler);
    }
}
