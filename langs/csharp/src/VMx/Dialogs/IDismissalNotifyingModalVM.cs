namespace VMx.Dialogs;

/// <summary>
/// A result-bearing modal that also reports its dismissal as a stream (spec/19 §3, ADR-0319).
/// </summary>
/// <remarks>
/// <see cref="Dismissed"/> emits the accepted result once, inside <c>Dismiss</c> and after the
/// state is set, then completes. A subscriber that joins after the dismissal receives the stored
/// result at once, then completion. This is an extension interface so that existing
/// <see cref="IModalVM{T}"/> implementers stay source-compatible.
/// </remarks>
/// <typeparam name="T">Modal result type.</typeparam>
public interface IDismissalNotifyingModalVM<T> : IModalVM<T>
{
    /// <summary>Emits the dismissal result once inside <c>Dismiss</c>, then completes.</summary>
    IObservable<T> Dismissed { get; }
}
