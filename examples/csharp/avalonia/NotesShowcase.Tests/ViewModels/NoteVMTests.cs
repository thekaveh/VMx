using System.Reactive.Concurrency;
using System.Reactive.Linq;
using NotesShowcase.Models;
using NotesShowcase.ViewModels;
using VMx.Builders;
using VMx.Capabilities;
using VMx.Components;
using VMx.Commands;
using VMx.Messages;
using VMx.Notifications;
using VMx.Services;
using Xunit;

namespace NotesShowcase.Tests.ViewModels;

public sealed class NoteVMTests
{
    private static (NoteVM vm, MessageHub hub) Build(string title = "Hello", bool starred = false)
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        var model = new NoteModel(
            Id: "note-01",
            NotebookId: "nb-reviews",
            Title: title,
            Tags: Array.Empty<string>(),
            Body: "",
            Starred: starred,
            CreatedAt: DateTimeOffset.UtcNow,
            UpdatedAt: DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher);
        return (vm, hub);
    }

    [Fact]
    public void Capability_set_is_exactly_the_five_declared_interfaces()
    {
        var (vm, _) = Build();
        Assert.IsAssignableFrom<ISelectable>(vm);
        Assert.IsAssignableFrom<IClosable>(vm);
        Assert.IsAssignableFrom<IDeletable<NoteVM>>(vm);
        Assert.IsAssignableFrom<ISavable<NoteVM>>(vm);
        Assert.IsAssignableFrom<IReconstructable>(vm);
        // Capabilities NOT applicable to a note:
        Assert.IsNotAssignableFrom<IExpandable>(vm);
        Assert.IsNotAssignableFrom<INewCreatable>(vm);
    }

    [Fact]
    public void Modeled_Title_change_publishes_Title_PropertyChangedMessage()
    {
        var (vm, hub) = Build(title: "Old");
        vm.Construct();
        var observed = new List<string>();
        using var sub = hub.Messages
            .OfType<PropertyChangedMessage<IComponentVM>>()
            .Subscribe(m => observed.Add(m.PropertyName));

        vm.Model = vm.Model with { Title = "New" };

        Assert.Contains(nameof(NoteVM.Title), observed);
        Assert.Contains(nameof(NoteVM.Model), observed);
        Assert.Equal("New", vm.Title);
    }

    [Fact]
    public void Modeled_Starred_change_publishes_Starred_PropertyChangedMessage()
    {
        var (vm, hub) = Build(starred: false);
        vm.Construct();
        var observed = new List<string>();
        using var sub = hub.Messages
            .OfType<PropertyChangedMessage<IComponentVM>>()
            .Subscribe(m => observed.Add(m.PropertyName));

        vm.Model = vm.Model with { Starred = true };

        Assert.Contains(nameof(NoteVM.Starred), observed);
    }

    [Fact]
    public void CloseCommand_invokes_OnClose_callback_with_self()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        NoteVM? closed = null;
        var model = new NoteModel("n", "nb", "T", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onClose: n => closed = n);
        vm.Construct();

        vm.CloseCommand.Execute(null);

        Assert.Same(vm, closed);
    }

    [Fact]
    public void SaveCommand_invokes_OnSave_callback()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        NoteVM? saved = null;
        var model = new NoteModel("n", "nb", "T", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onSave: n => { saved = n; return Task.CompletedTask; });
        vm.Construct();

        vm.SaveCommand.Execute(null);

        Assert.Same(vm, saved);
    }

    [Fact]
    public async Task SaveCommand_awaits_async_OnSave_and_propagates_failure()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var model = new NoteModel("n", "nb", "T", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onSave: async _ =>
            {
                await release.Task;
                throw new IOException("disk full");
            });
        vm.Construct();

        var command = Assert.IsType<AsyncRelayCommand>(vm.SaveCommand);
        var execution = command.ExecuteAsync();

        Assert.True(command.IsExecuting);
        release.SetResult();
        var error = await Assert.ThrowsAsync<IOException>(() => execution);
        Assert.Equal("disk full", error.Message);
        Assert.False(command.IsExecuting);
    }

    [Fact]
    public void DeleteCommand_invokes_OnDelete_callback()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        NoteVM? deleted = null;
        var model = new NoteModel("n", "nb", "T", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onDelete: n => { deleted = n; return Task.CompletedTask; });
        vm.Construct();

        vm.DeleteCommand.Execute(null);

        Assert.Same(vm, deleted);
    }

    [Fact]
    public void Predicates_reject_when_not_constructed()
    {
        var (vm, _) = Build();
        // Pre-construct: Constructed status is false → cannot close/save/delete.
        Assert.False(vm.CanClose());
        Assert.False(vm.CanSave(vm));
        Assert.False(vm.CanDelete(vm));
    }

    // ── delete-confirmation coverage: DeleteCommand wraps in ConfirmationDecoratorCommand ──

    [Fact]
    public async Task DeleteCommand_with_confirm_returning_false_does_NOT_invoke_OnDelete()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        NoteVM? deleted = null;
        var model = new NoteModel("n", "nb", "T", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onDelete: n => { deleted = n; return Task.CompletedTask; },
            confirmDelete: _ => Task.FromResult(false));   // user clicks "No"
        vm.Construct();

        Assert.IsType<ConfirmationDecoratorCommand>(vm.DeleteCommand);
        await ((ConfirmationDecoratorCommand)vm.DeleteCommand).ExecuteAsync(null);

        Assert.Null(deleted);   // delete was rejected by the confirm gate
    }

    [Fact]
    public async Task DeleteCommand_with_confirm_returning_true_invokes_OnDelete()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        NoteVM? deleted = null;
        var model = new NoteModel("n", "nb", "T", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onDelete: n => { deleted = n; return Task.CompletedTask; },
            confirmDelete: _ => Task.FromResult(true));    // user clicks "Yes"
        vm.Construct();

        Assert.IsType<ConfirmationDecoratorCommand>(vm.DeleteCommand);
        await ((ConfirmationDecoratorCommand)vm.DeleteCommand).ExecuteAsync(null);

        Assert.Same(vm, deleted);
    }

    [Fact]
    public async Task Disposing_the_VM_while_a_delete_confirmation_is_pending_deletes_nothing()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        NoteVM? deleted = null;
        var decision = new TaskCompletionSource<bool>();
        var model = new NoteModel("n", "nb", "T", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onDelete: n => { deleted = n; return Task.CompletedTask; },
            confirmDelete: _ => decision.Task);            // dialog still open
        vm.Construct();
        var pending = ((ConfirmationDecoratorCommand)vm.DeleteCommand).ExecuteAsync(null);

        vm.Dispose();
        decision.SetResult(true);                         // user clicks "Yes" too late
        await pending;

        Assert.Null(deleted);
        Assert.False(vm.DeleteCommand.CanExecute(null));
    }

    // ── notification coverage: NoteVM publishes "Note deleted" notification ──

    [Fact]
    public async Task DeleteCommand_publishes_Note_deleted_notification_on_success()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        using var notificationHub = new NotificationHub();
        var observed = new List<Notification>();
        using var sub = notificationHub.Pending.Subscribe(snapshot =>
        {
            foreach (var n in snapshot) if (!observed.Contains(n)) observed.Add(n);
        });
        var model = new NoteModel("n", "nb", "Important", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onDelete: _ => Task.CompletedTask,
            confirmDelete: _ => Task.FromResult(true),
            notificationHub: notificationHub);
        vm.Construct();

        await ((ConfirmationDecoratorCommand)vm.DeleteCommand).ExecuteAsync(null);

        Assert.Contains(observed, n => n.Message.Contains("Note deleted") && n.Message.Contains("Important"));
    }

    [Fact]
    public async Task DeleteCommand_publishes_success_only_after_async_OnDelete_completes()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        using var notificationHub = new NotificationHub();
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var notified = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var sub = notificationHub.Pending.Subscribe(snapshot =>
        {
            if (snapshot.Any(n => n.Message.Contains("Note deleted"))) notified.TrySetResult();
        });
        var model = new NoteModel("n", "nb", "Important", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onDelete: async _ => await release.Task,
            confirmDelete: _ => Task.FromResult(true),
            notificationHub: notificationHub);
        vm.Construct();

        // The awaited confirmed delete waits for the async inner delete (spec
        // §8.3.2, ADR-0145), so release the gate before awaiting it.
        var execution = ((ConfirmationDecoratorCommand)vm.DeleteCommand).ExecuteAsync(null);

        Assert.False(execution.IsCompleted, "the awaited delete must wait for repository persistence");
        Assert.False(notified.Task.IsCompleted, "success must wait for repository persistence");
        release.SetResult();
        await execution.WaitAsync(TimeSpan.FromSeconds(2));
        await notified.Task.WaitAsync(TimeSpan.FromSeconds(2));
    }

    [Fact]
    public async Task DeleteCommand_does_not_publish_success_when_async_OnDelete_fails()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        using var notificationHub = new NotificationHub();
        var observed = new List<Notification>();
        using var sub = notificationHub.Pending.Subscribe(snapshot => observed.AddRange(snapshot));
        var model = new NoteModel("n", "nb", "Important", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onDelete: _ => Task.FromException(new IOException("disk full")),
            notificationHub: notificationHub);
        vm.Construct();

        var command = Assert.IsType<AsyncRelayCommand>(vm.DeleteCommand);
        var error = await Assert.ThrowsAsync<IOException>(() => command.ExecuteAsync());

        Assert.Equal("disk full", error.Message);
        Assert.DoesNotContain(observed, n => n.Message.Contains("Note deleted"));
    }

    [Fact]
    public async Task DeleteCommand_does_NOT_publish_notification_when_confirm_returns_false()
    {
        var hub = new MessageHub();
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);
        using var notificationHub = new NotificationHub();
        var observed = new List<Notification>();
        using var sub = notificationHub.Pending.Subscribe(snapshot =>
        {
            foreach (var n in snapshot) if (!observed.Contains(n)) observed.Add(n);
        });
        var model = new NoteModel("n", "nb", "T", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var vm = new NoteVM(name: "note", model: model, hub: hub, dispatcher: dispatcher,
            onDelete: _ => Task.CompletedTask,
            confirmDelete: _ => Task.FromResult(false),
            notificationHub: notificationHub);
        vm.Construct();

        await ((ConfirmationDecoratorCommand)vm.DeleteCommand).ExecuteAsync(null);

        Assert.DoesNotContain(observed, n => n.Message.Contains("Note deleted"));
    }

    [Fact]
    public void Constructor_with_a_null_hub_throws_BuilderValidationException()
    {
        var model = new NoteModel("n", "nb", "T", Array.Empty<string>(), "", false,
            DateTimeOffset.UtcNow, DateTimeOffset.UtcNow);
        var dispatcher = new RxDispatcher(ImmediateScheduler.Instance, ImmediateScheduler.Instance);

        var error = Assert.Throws<BuilderValidationException>(
            () => new NoteVM(name: "note", model: model, hub: null!, dispatcher: dispatcher));

        Assert.Equal("Hub", error.MissingField);
    }

    [Fact]
    public void Constructor_defaults_hint_to_empty()
    {
        var (vm, _) = Build();
        Assert.Equal("", vm.Hint);
    }
}
