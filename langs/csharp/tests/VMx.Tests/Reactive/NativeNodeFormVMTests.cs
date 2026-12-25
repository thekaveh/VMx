using FluentAssertions;
using VMx.Forms;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>
/// The native nodes of <see cref="FormVM{TM}"/> (R15.1, R15.2). <c>Snapshot</c>
/// and <c>IsApproving</c> are nodes beyond the ticket's table, as in the Rust,
/// Swift and TypeScript ports: <c>IsDirty</c> reads the first, and
/// <c>ApproveCommand.CanExecuteChanged</c> announces the second.
/// </summary>
[Collection("Reactive")]
public sealed class NativeNodeFormVMTests : NativeTrackingTests
{
    /// <summary>A form over a title that must not be empty. Each approval waits until the test completes it, inline.</summary>
    private sealed class Draft
    {
        private TaskCompletionSource<bool> _save = new();

        internal Draft(IMessageHub hub, Func<string, string>? resetOnApproved = null, Func<string, string?>? validator = null)
            => Form = new FormVM<string>("a", _ => _save.Task, hub, snapshotter: model => model,
                validators: new Dictionary<string, Func<string, string?>>
                {
                    ["title"] = validator ?? (model => model.Length == 0 ? "required" : null),
                },
                resetOnApproved: resetOnApproved);

        internal FormVM<string> Form { get; }

        internal void Complete(Exception? error = null)
        {
            var save = _save;
            _save = new TaskCompletionSource<bool>();
            var context = SynchronizationContext.Current;
            SynchronizationContext.SetSynchronizationContext(null);
            try
            {
                if (error is null) save.SetResult(true);
                else save.SetException(error);
            }
            finally
            {
                SynchronizationContext.SetSynchronizationContext(context);
            }
        }
    }

    /// <summary>One computed per getter of the form, so that a combined read cannot hide a missing commit.</summary>
    private sealed class Getters
    {
        private readonly Watch<object?>[] _watches;

        internal Getters(IMessageHub hub, FormVM<string> form)
        {
            var reads = new (string Name, Func<object?> Read)[]
            {
                ("Model", () => form.Model),
                ("Snapshot", () => form.Snapshot),
                ("IsDirty", () => form.IsDirty),
                ("Errors", () => string.Join(",", form.Errors.Values)),
                ("IsValid", () => form.IsValid),
                ("FieldError", () => form.FieldError("title")),
                ("IsApproving", () => form.IsApproving),
            };
            _watches = reads.Select(read => new Watch<object?>(hub, read.Read, read.Name)).ToArray();
        }

        /// <summary>What each computed announced since the last call, as <c>Name=value</c>; no computed is announced twice.</summary>
        internal string[] Take()
        {
            var announced = _watches.SelectMany(watch => watch.Announced.Select(value => $"{watch.Name}={value}")).ToArray();
            foreach (var watch in _watches) watch.Announced.Clear();
            return announced;
        }
    }

    [Fact]
    public void Each_Getter_Is_Announced_Once_Per_Update_That_Changes_It()
    {
        // R15.1: SetModel, Deny and Reset.
        var hub = new MessageHub();
        var form = new Draft(hub).Form;
        var getters = new Getters(hub, form);

        form.SetModel("");
        getters.Take().Should().Equal("Model=", "IsDirty=True", "Errors=required", "IsValid=False", "FieldError=required");
        form.SetModel("b");
        getters.Take().Should().Equal("Model=b", "Errors=", "IsValid=True", "FieldError=");
        form.SetModel("b");
        getters.Take().Should().BeEmpty();
        form.DenyCommand.Execute(null);
        getters.Take().Should().Equal("Model=a", "IsDirty=False");
        form.Reset("c");
        getters.Take().Should().Equal("Model=c", "Snapshot=c");
    }

    [Fact]
    public void An_Update_That_Keeps_The_Error_Map_Does_Not_Commit_Errors()
    {
        // R15.1: Errors returns a new map at each read, so a commit would announce it.
        var hub = new MessageHub();
        var form = new Draft(hub).Form;
        var errors = new Watch<IReadOnlyDictionary<string, string>>(hub, () => form.Errors, "errors");

        form.SetModel("b");
        form.DenyCommand.Execute(null);
        form.Reset("c");
        errors.Evaluations.Should().Be(1);
    }

    [Fact]
    public void An_Update_Is_One_Write_And_One_Evaluation_Of_A_Computed_Over_All()
    {
        // R15.2.
        var hub = new MessageHub();
        var form = new Draft(hub).Form;
        AssertFollowed(() => $"{form.Model}/{form.IsDirty}/{form.IsValid}/{form.Errors.Count}",
            callback => hub.Messages.Subscribe(message =>
            {
                if (ReferenceEquals(message.SenderObject, form)) callback();
            }),
            (() => form.SetModel(""), "/True/False/1"),
            (() => form.SetModel("b"), "b/True/True/0"),
            (() => form.DenyCommand.Execute(null), "a/False/True/0"),
            (() => form.Reset("c"), "c/False/True/0"));
    }

    [Fact]
    public void An_Approval_Announces_Its_Admission_And_Its_Settlement_Once_Each()
    {
        // R15.1, R15.2.
        var hub = new MessageHub();
        var draft = new Draft(hub);
        draft.Form.SetModel("b");
        var getters = new Getters(hub, draft.Form);

        var approval = draft.Form.TryApproveAsync();
        getters.Take().Should().Equal("IsApproving=True");
        draft.Complete();
        approval.IsCompletedSuccessfully.Should().BeTrue();
        getters.Take().Should().Equal("Snapshot=b", "IsDirty=False", "IsApproving=False");

        var failing = draft.Form.ApproveAsync();
        getters.Take().Should().Equal("IsApproving=True");
        draft.Complete(new InvalidOperationException("save failed"));
        failing.IsFaulted.Should().BeTrue();
        getters.Take().Should().Equal("IsApproving=False");
    }

    [Fact]
    public void An_Approval_With_A_Reset_Commits_The_Model_The_Snapshot_And_The_Errors_That_It_Installs()
    {
        // R15.1, R15.2.
        var hub = new MessageHub();
        var draft = new Draft(hub, resetOnApproved: _ => "");
        var getters = new Getters(hub, draft.Form);

        _ = draft.Form.ApproveAsync();
        getters.Take();
        draft.Complete();
        getters.Take().Should().Equal(
            "Model=", "Snapshot=", "Errors=required", "IsValid=False", "FieldError=required", "IsApproving=False");
    }

    [Fact]
    public void An_Approval_That_A_Preparation_Callback_Starts_Commits_Its_Admission_And_Its_Release()
    {
        // R15.1: the nested admission, and the release after a failed send (spec/20 §5.4).
        var hub = new ThrowingHub(new MessageHub());
        Action? start = null;
        Draft draft = null!;
        draft = new Draft(hub, validator: _ =>
        {
            var run = start;
            start = null;
            run?.Invoke();
            return null;
        });
        var approving = new Watch<bool>(new MessageHub(), () => draft.Form.IsApproving);

        start = () => _ = draft.Form.TryApproveAsync();
        draft.Form.SetModel("b");
        approving.Announced.Should().Equal(true);
        draft.Complete();
        approving.Announced.Should().Equal(true, false);

        var between = new List<bool>();
        draft.Form.ApproveCommand.CanExecuteChanged += (_, _) => between.Add(approving.Value);
        hub.Fails = true;
        start = () => _ = draft.Form.TryApproveAsync();
        ThrownBy(() => draft.Form.SetModel("c")).Should().BeOfType<InvalidOperationException>();
        between.Should().Equal(true, false);
        approving.Value.Should().BeFalse();
    }

    /// <summary>A hub whose sends can fail.</summary>
    private sealed class ThrowingHub(MessageHub hub) : IMessageHub
    {
        internal bool Fails { get; set; }

        public IObservable<IMessage> Messages => hub.Messages;

        public void Send<TMessage>(TMessage message) where TMessage : IMessage
        {
            if (Fails) throw new InvalidOperationException("send failed");
            hub.Send(message);
        }
    }

    [Fact]
    public void Every_Observer_Of_An_Update_And_Of_An_Approval_Reads_A_Dependent_Fresh()
    {
        // R15.2: state first on every channel of the form, attached before the computed.
        var hub = new MessageHub();
        var draft = new Draft(hub, resetOnApproved: _ => "");
        var form = draft.Form;
        Watch<string>? state = null;
        var seen = new List<string>();
        form.ErrorsChanged.Subscribe(_ => seen.Add($"errors {state!.Value}"));
        form.ApproveCommand.CanExecuteChanged += (_, _) => seen.Add($"canExecute {state!.Value}");
        form.OnApproved.Subscribe(_ => seen.Add($"approved {state!.Value}"));
        hub.Messages.Subscribe(message =>
        {
            if (ReferenceEquals(message.SenderObject, form)) seen.Add($"hub {state!.Value}");
        });
        state = new Watch<string>(hub, () => $"{form.Model}/{form.IsDirty}/{form.IsValid}/{form.IsApproving}");

        form.SetModel("");
        seen.Take().Should().Equal("errors /True/False/False", "canExecute /True/False/False", "hub /True/False/False");
        form.SetModel("b");
        seen.Clear();
        _ = form.ApproveAsync();
        seen.Take().Should().Equal("canExecute b/True/True/True");
        draft.Complete();
        seen.Should().Equal("errors /False/False/False", "canExecute /False/False/False", "approved /False/False/False");
        state.Announced.Should().Equal("/True/False/False", "b/True/True/False", "b/True/True/True", "/False/False/False");
    }

    [Fact]
    public void Every_Publication_Of_The_Form_Holds_The_Drain()
    {
        // R15.2: an update, a deny, a reset, an admission and both settlements.
        var hub = new MessageHub();
        var draft = new Draft(hub);
        var form = draft.Form;
        var other = new SourceVM(hub, "other");
        var log = new List<string>();
        form.ApproveCommand.CanExecuteChanged += (_, _) => other.N++;
        form.ApproveCommand.CanExecuteChanged += (_, _) => log.Add("raise");
        form.OnApproved.Subscribe(_ => log.Add("approved"));
        hub.Messages.Subscribe(message => log.Add(ReferenceEquals(message.SenderObject, form) ? "form" : "other"));

        form.SetModel("");
        log.Take().Should().Equal("raise", "form", "other");
        form.DenyCommand.Execute(null);
        log.Take().Should().Equal("form", "form", "raise", "other");
        form.SetModel("");
        log.Clear();
        form.Reset("c");
        log.Take().Should().Equal("raise", "form", "other");
        _ = form.ApproveAsync();
        log.Take().Should().Equal("raise", "other");
        draft.Complete();
        log.Take().Should().Equal("raise", "approved", "other");
        _ = form.ApproveAsync();
        log.Clear();
        draft.Complete(new InvalidOperationException("save failed"));
        log.Should().Equal("raise", "other");
    }

    [Fact]
    public async Task An_Admission_Settles_Before_The_Persister_Runs_And_A_Failing_Observer_Of_A_Dependent_Fails_No_Approval()
    {
        // R15.2, R16.10, ADR-0276: the approval reports through its task.
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var log = new List<string>();
        var form = new FormVM<string>("a", _ =>
        {
            log.Add("persister");
            return Task.CompletedTask;
        }, hub, snapshotter: model => model);
        var approving = new Watch<bool>(hub, () => form.IsApproving);
        approving.PropertyChanged += (_, _) =>
        {
            log.Add("announced");
            throw new InvalidOperationException("observer failed");
        };

        (await form.TryApproveAsync()).Should().BeTrue();
        log.Should().Equal("announced", "persister", "announced");
        reports.Messages.Should().Equal("observer failed", "observer failed");

        // A failed approval fails with its own error, and still releases the form.
        var draft = new Draft(hub);
        var other = new Watch<bool>(hub, () => draft.Form.IsApproving, "other");
        var failing = draft.Form.ApproveAsync();
        other.PropertyChanged += (_, _) => throw new InvalidOperationException("observer failed too");
        draft.Complete(new InvalidOperationException("save failed"));
        (await FluentActions.Awaiting(() => failing).Should().ThrowAsync<InvalidOperationException>()).WithMessage("save failed");
        draft.Form.IsApproving.Should().BeFalse();
        reports.Messages.Last().Should().Be("observer failed too");
    }

    [Fact]
    public void Disposal_During_An_Approval_Commits_IsApproving_And_Drops_The_Nodes()
    {
        // R15.1, R5.6.
        var hub = new MessageHub();
        var draft = new Draft(hub);
        var approving = new Watch<bool>(hub, () => draft.Form.IsApproving);
        _ = draft.Form.ApproveAsync();
        approving.Announced.Clear();

        draft.Form.Dispose();
        approving.Announced.Should().Equal(false);
        NativeNodes.HasTable(draft.Form).Should().BeFalse();
        draft.Complete();
        approving.Announced.Should().Equal(false);
        new Watch<string>(hub, () => draft.Form.Model).Sources().Should().BeEmpty();
    }
}
