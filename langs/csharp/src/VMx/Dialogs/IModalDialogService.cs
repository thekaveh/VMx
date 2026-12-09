namespace VMx.Dialogs;

/// <summary>
/// Optional dialog-service capability for arbitrary VM-backed modals.
/// </summary>
public interface IModalDialogService : IDialogService
{
    /// <summary>Presents a VM-backed modal and resolves with its result.</summary>
    /// <remarks>
    /// When <paramref name="cancellationToken"/> is cancelled before the modal is dismissed,
    /// an implementation dismisses the modal with its <see cref="IModalVM{T}.CancellationResult"/>
    /// and completes with that result instead of throwing (spec/19 §7). The
    /// <see cref="DialogServiceModalExtensions.Present{T}"/> extension does this for a call
    /// through <see cref="IDialogService"/>.
    /// </remarks>
    Task<T> Present<T>(IModalVM<T> modal, CancellationToken cancellationToken = default);
}
