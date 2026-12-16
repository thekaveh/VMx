using System.Reactive.Disposables;
using System.Reactive.Linq;
using System.Reactive.Subjects;

namespace VMx.Internal;

/// <summary>
/// Gives a subscription made after the owner disposed the subject completion
/// only (spec/01 §4, ADR-0310), as <c>NotificationHub.Pending</c> does (ADR-0197).
/// </summary>
internal static class LateSubscription
{
    /// <summary>
    /// Returns a stream over <paramref name="subject"/>. A subscriber made after
    /// the subject is disposed receives <c>OnCompleted</c> only, and the subscribe
    /// call does not raise. A subscriber made while the subject is live is attached
    /// to it, and an exception from that subscribe is rethrown.
    /// </summary>
    public static IObservable<T> CompletesAfterDispose<T>(this SubjectBase<T> subject) =>
        Observable.Create<T>(observer =>
        {
            if (!subject.IsDisposed)
            {
                try { return subject.Subscribe(observer); }
                catch (ObjectDisposedException) when (subject.IsDisposed) { }
            }

            observer.OnCompleted();
            return Disposable.Empty;
        });
}
