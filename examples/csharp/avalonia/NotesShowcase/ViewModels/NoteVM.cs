using System.Windows.Input;
using VMx.Builders;
using VMx.Capabilities;
using VMx.Commands;
using VMx.Components;
using VMx.Messages;
using VMx.Notifications;
using VMx.Services;
using NotesShowcase.Models;

namespace NotesShowcase.ViewModels;

/// <summary>
/// Leaf VM for a single note.
///
/// Capabilities (plan §3.a.6, scenario §6.2):
///   <see cref="ISelectable"/>, <see cref="IClosable"/>,
///   <see cref="IDeletable{NoteVM}"/>, <see cref="ISavable{NoteVM}"/>,
///   <see cref="IReconstructable"/>.
///
/// <see cref="CloseCommand"/> invokes a host-supplied close callback (the host
/// wires it to <c>NotesViewVM.Current = null</c> so the form clears). This
/// avoids back-references from the leaf to its container.
/// </summary>
public sealed class NoteVM
    : ComponentVMBase,
      ISelectable,
      IClosable,
      IDeletable<NoteVM>,
      ISavable<NoteVM>,
      IReconstructable
{
    private readonly Action<NoteVM>? _onClose;
    private readonly Func<NoteVM, Task>? _onDelete;
    private readonly Func<NoteVM, Task>? _onSave;
    private readonly Func<NoteVM, Task<bool>>? _confirmDelete;
    private readonly INotificationHub? _notificationHub;
    private readonly AsyncRelayCommand _innerDeleteCommand;
    private NoteModel _model;

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Component;

    /// <summary>Public hub accessor — see <see cref="NotebookVM.Hub"/> for rationale.</summary>
    public new IMessageHub Hub => base.Hub;

    /// <summary>Current note model. Equality-guarded setter — emits hub messages on change.</summary>
    public NoteModel Model
    {
        get => _model;
        set
        {
            if (EqualityComparer<NoteModel>.Default.Equals(_model, value)) return;
            var oldTitle = _model.Title;
            var oldStarred = _model.Starred;
            _model = value;
            NotifyPropertyChanged(nameof(Model));
            if (!string.Equals(oldTitle, value.Title, StringComparison.Ordinal))
            {
                NotifyPropertyChanged(nameof(Title));
            }
            if (oldStarred != value.Starred)
            {
                NotifyPropertyChanged(nameof(Starred));
            }
        }
    }

    /// <summary>Note id (proxy on <see cref="Model"/>).</summary>
    public string NoteId => _model.Id;

    /// <summary>Note title (proxy on <see cref="Model"/>).</summary>
    public string Title => _model.Title;

    /// <summary>Note body (proxy on <see cref="Model"/>).</summary>
    public string Body => _model.Body;

    /// <summary>Whether the note is starred (proxy on <see cref="Model"/>).</summary>
    public bool Starred => _model.Starred;

    /// <summary>Tag list (proxy on <see cref="Model"/>).</summary>
    public IReadOnlyList<string> Tags => _model.Tags;

    // ── IClosable / IDeletable / ISavable ──────────────────────────────────

    /// <inheritdoc cref="IClosable.CanClose"/>
    public bool CanClose() => Status == VMx.Lifecycle.ConstructionStatus.Constructed;

    /// <inheritdoc cref="IClosable.Close"/>
    public void Close() => _onClose?.Invoke(this);

    /// <inheritdoc cref="IDeletable{T}.CanDelete"/>
    public bool CanDelete(NoteVM item) => ReferenceEquals(item, this) && Status == VMx.Lifecycle.ConstructionStatus.Constructed;

    /// <inheritdoc cref="IDeletable{T}.Delete"/>
    public void Delete(NoteVM item)
    {
        if (!CanDelete(item)) return;
        _innerDeleteCommand.Execute(null);
    }

    /// <inheritdoc cref="ISavable{T}.CanSave"/>
    public bool CanSave(NoteVM item) => ReferenceEquals(item, this) && Status == VMx.Lifecycle.ConstructionStatus.Constructed;

    /// <inheritdoc cref="ISavable{T}.Save"/>
    public void Save(NoteVM item)
    {
        if (!CanSave(item)) return;
        SaveCommand.Execute(null);
    }

    /// <summary>
    /// Convenience command wrapper for <see cref="Close"/> — the view binds
    /// <see cref="CloseCommand"/> directly without going through capability
    /// dispatch.
    /// </summary>
    public ICommand CloseCommand { get; }

    /// <summary>Convenience command wrapper for <see cref="Save"/>.</summary>
    public ICommand SaveCommand { get; }

    /// <summary>Convenience command wrapper for <see cref="Delete"/>.</summary>
    public ICommand DeleteCommand { get; }

    /// <summary>
    /// Creates a note view-model. Name, model, hub and dispatcher are required;
    /// a null one throws <see cref="BuilderValidationException"/> (ADR-0326).
    /// </summary>
    public NoteVM(
        string name,
        NoteModel model,
        IMessageHub hub,
        IDispatcher dispatcher,
        string hint = "",
        Action<NoteVM>? onClose = null,
        Func<NoteVM, Task>? onDelete = null,
        Func<NoteVM, Task>? onSave = null,
        Func<NoteVM, Task<bool>>? confirmDelete = null,
        INotificationHub? notificationHub = null)
        : base(name, hint, hub, dispatcher, onConstruct: null, onDestruct: null)
    {
        BuilderValidationException.Require(name, "Name");
        BuilderValidationException.Require(model, "Model");
        BuilderValidationException.Require(hub, "Hub");
        BuilderValidationException.Require(dispatcher, "Dispatcher");
        _model = model;
        _onClose = onClose;
        _onDelete = onDelete;
        _onSave = onSave;
        _confirmDelete = confirmDelete;
        _notificationHub = notificationHub;

        var closeCommand = Own(RelayCommand.Builder()
            .Predicate(CanClose)
            .Task(Close)
            .Build());
        CloseCommand = closeCommand;
        var saveCommand = Own(AsyncRelayCommand.Builder()
            .Predicate(() => CanSave(this))
            .Task(_ => PerformSaveAsync(this))
            .Build());
        SaveCommand = saveCommand;
        // Spec §5.2.8 / §6.2: Delete must be a ConfirmationDecoratorCommand.
        // When a confirm delegate is wired, wrap the inner delete command; if
        // accepted, post a "Note deleted" notification (if a hub is wired) and
        // invoke the host delete callback. Without a confirm delegate the
        // command stays plain — preserves tests that exercise the raw delete
        // path (e.g. NoteVMTests.DeleteCommand_invokes_OnDelete_callback).
        // The inner command is owned once. The decorator is owned only when a
        // confirm delegate wraps it: without one, DeleteCommand is the inner command.
        _innerDeleteCommand = Own(AsyncRelayCommand.Builder()
            .Predicate(() => CanDelete(this))
            .Task(_ => PerformDeleteAsync(this))
            .Build());
        DeleteCommand = _confirmDelete is null
            ? _innerDeleteCommand
            : Own(new ConfirmationDecoratorCommand(_innerDeleteCommand, () => _confirmDelete(this)));
    }

    private async Task PerformDeleteAsync(NoteVM item)
    {
        if (!CanDelete(item)) return;
        if (_onDelete is not null)
            await _onDelete(item).ConfigureAwait(false);
        if (_notificationHub is not null)
        {
            _ = _notificationHub.Post(new Notification(
                NotificationType.Notification,
                $"Note deleted: “{item.Title}”"));
        }
    }

    private async Task PerformSaveAsync(NoteVM item)
    {
        if (!CanSave(item)) return;
        if (_onSave is not null)
            await _onSave(item).ConfigureAwait(false);
    }
}
