using System.Reactive;
using System.Runtime.ExceptionServices;
using System.Windows.Input;
using VMx.Internal;

namespace VMx.Commands;

/// <summary>
/// Composes the three modeled-CRUD commands (Create/Update/Delete-current) against
/// a current-VM provider and per-action callbacks. See spec/06-composite-vm.md
/// §Modeled CRUD commands and ADR-0016.
/// </summary>
public sealed class ModeledCrudCommands<M, VM> : IDisposable
    where VM : class
{
    /// <summary>Command that invokes the create-new action.</summary>
    public ICommand CreateNewCommand { get; }

    /// <summary>Command that invokes update_current with the current VM. CanExecute requires current != null.</summary>
    public ICommand UpdateCurrentCommand { get; }

    /// <summary>Command that invokes delete_current with the current VM. CanExecute requires current != null.</summary>
    public ICommand DeleteCurrentCommand { get; }

    private readonly List<IDisposable> _disposables = [];
    private int _disposed;

    /// <summary>Creates a new CRUD command set.</summary>
    /// <param name="current">Provider returning the current VM (or null).</param>
    /// <param name="createNew">Action invoked by CreateNewCommand.</param>
    /// <param name="updateCurrent">Action invoked by UpdateCurrentCommand with the current VM.</param>
    /// <param name="deleteCurrent">Action invoked by DeleteCurrentCommand with the current VM.</param>
    /// <param name="confirmUpdate">Optional async confirm gate for update.</param>
    /// <param name="confirmDelete">Optional async confirm gate for delete.</param>
    /// <param name="currentChanged">
    /// Optional trigger that fires whenever the value returned by
    /// <paramref name="current"/> changes (typically the owning CompositeVM's
    /// current-child-changed stream). When supplied, it is wired as a trigger on
    /// the Update and Delete commands so a bound button's enabled state refreshes
    /// the moment the selection changes — otherwise the predicate
    /// (<c>current() is not null</c>) has no way to raise
    /// <see cref="ICommand.CanExecuteChanged"/> and the button goes stale
    /// (spec/06-composite-vm.md §7).
    /// </param>
    public ModeledCrudCommands(
        Func<VM?> current,
        Action createNew,
        Action<VM> updateCurrent,
        Action<VM> deleteCurrent,
        Func<Task<bool>>? confirmUpdate = null,
        Func<Task<bool>>? confirmDelete = null,
        IObservable<Unit>? currentChanged = null)
    {
        // The prompt names the item current when it opens. A selection change while the
        // prompt is open completes the command without running the action (spec/06 §7, ADR-0283).
        Func<Task<bool>> Bind(Func<Task<bool>> confirm) => async () =>
        {
            var target = current();
            var approved = await confirm().ConfigureAwait(false);
            return approved && target is not null && ReferenceEquals(current(), target);
        };
        var create = RelayCommand.Builder().UntrackedPredicate().Task(createNew).Build();
        var updateBuilder = RelayCommand.Builder()
            .UntrackedPredicate()
            .Task(() => { var c = current(); if (c is not null) updateCurrent(c); })
            .Predicate(() => current() is not null);
        var deleteBuilder = RelayCommand.Builder()
            .UntrackedPredicate()
            .Task(() => { var c = current(); if (c is not null) deleteCurrent(c); })
            .Predicate(() => current() is not null);
        if (currentChanged is not null)
        {
            updateBuilder = updateBuilder.Triggers(currentChanged);
            deleteBuilder = deleteBuilder.Triggers(currentChanged);
        }

        var update = updateBuilder.Build();
        var delete = deleteBuilder.Build();
        _disposables.Add((IDisposable)create);
        _disposables.Add((IDisposable)update);
        _disposables.Add((IDisposable)delete);

        CreateNewCommand = create;
        if (confirmUpdate is not null)
        {
            var wrapped = new ConfirmationDecoratorCommand(update, Bind(confirmUpdate));
            _disposables.Add(wrapped);
            UpdateCurrentCommand = wrapped;
        }
        else
        {
            UpdateCurrentCommand = update;
        }
        if (confirmDelete is not null)
        {
            var wrapped = new ConfirmationDecoratorCommand(delete, Bind(confirmDelete));
            _disposables.Add(wrapped);
            DeleteCurrentCommand = wrapped;
        }
        else
        {
            DeleteCurrentCommand = delete;
        }
    }

    /// <summary>Disposes the underlying commands. Idempotent.</summary>
    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        ExceptionDispatchInfo? firstError = null;
        foreach (var disposable in _disposables)
            FirstFailure.Capture(ref firstError, disposable.Dispose);
        firstError?.Throw();
    }
}
