namespace VMx.Dialogs;

/// <summary>Extension fallback for VM-backed modal presentation.</summary>
public static class DialogServiceModalExtensions
{
    /// <summary>
    /// Presents a VM-backed modal when the service implements
    /// <see cref="IModalDialogService"/>; otherwise dismisses with the modal's
    /// cancellation result. A cancelled <paramref name="cancellationToken"/> dismisses
    /// the modal with its cancellation result, so the returned task completes with that
    /// result and does not throw; a modal that is already dismissed keeps its result
    /// (spec/19 §7).
    /// </summary>
    public static Task<T> Present<T>(
        this IDialogService dialogService,
        IModalVM<T> modal,
        CancellationToken cancellationToken = default)
    {
        if (cancellationToken.IsCancellationRequested
            || dialogService is not IModalDialogService modalDialogService)
        {
            // First result wins: an already-dismissed modal keeps its result.
            modal.Dismiss(modal.CancellationResult);
            return modal.Completion;
        }

        if (cancellationToken.CanBeCanceled)
        {
            var registration = cancellationToken.Register(
                static state =>
                {
                    var pending = (IModalVM<T>)state!;
                    pending.Dismiss(pending.CancellationResult);
                },
                modal);
            _ = modal.Completion.ContinueWith(
                static (_, state) => ((CancellationTokenRegistration)state!).Dispose(),
                registration,
                CancellationToken.None,
                TaskContinuationOptions.ExecuteSynchronously,
                TaskScheduler.Default);
        }

        return modalDialogService.Present(modal, cancellationToken);
    }
}
