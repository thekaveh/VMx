using System.Reactive.Linq;
using FluentAssertions;
using VMx.Forms;
using VMx.Messages;
using VMx.Services;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: FORM-047..FORM-050 — <c>FormVM.Reset(initial)</c>, which replaces the model and
/// the snapshot without persisting. See spec/20-form-vm.md §5.6 and ADR-0332. Each wait on a gate is
/// bounded by <see cref="HangGuard"/>. A reset is driven from the test thread, and an approval is held
/// by a gate that the test settles, so every outcome is deterministic.
/// </summary>
public sealed class FORM_047_to_050_Reset_Tests
{
    private sealed record Model(string Value);

    private static readonly IReadOnlyDictionary<string, Func<Model, string?>> ValueRequired =
        new Dictionary<string, Func<Model, string?>>
        {
            ["Value"] = model => model.Value.Length == 0 ? "required" : null,
        };

    // An independent copy, so a commit of the snapshot is visible by reference.
    private static Model Clone(Model model) => new(model.Value);

    // Errors is a fresh copy on every read, so the state compares it by content.
    private static (Model Model, Model Snapshot, bool Dirty, string Errors) StateOf(FormVM<Model> form) =>
        (form.Model, form.Snapshot, form.IsDirty,
            string.Join(";", form.Errors.OrderBy(kvp => kvp.Key, StringComparer.Ordinal).Select(kvp => $"{kvp.Key}={kvp.Value}")));

    // ── FORM-047 ──────────────────────────────────────────────────────────────

    [Fact, Trait("Conformance", "FORM-047")]
    public void FORM_047_Reset_Replaces_The_Model_And_Snapshot_Without_Persisting()
    {
        var persisted = 0;
        using var hub = new MessageHub();
        using var form = new FormVM<Model>(
            new Model("initial"),
            _ =>
            {
                persisted++;
                return Task.CompletedTask;
            },
            hub: hub,
            snapshotter: Clone,
            validators: ValueRequired);
        form.SetModel(new Model(""));
        form.IsDirty.Should().BeTrue();
        form.IsValid.Should().BeFalse();

        var trace = new List<string>();
        using var errorsSubscription = form.ErrorsChanged.Subscribe(_ => trace.Add("errors"));
        form.ApproveCommand.CanExecuteChanged += (_, _) => trace.Add("can_execute");
        using var modelSubscription = hub.Messages
            .OfType<PropertyChangedMessage<FormVM<Model>>>()
            .Where(message => ReferenceEquals(message.Sender, form) && message.PropertyName == "Model")
            .Subscribe(_ => trace.Add("model"));
        using var revertedSubscription = hub.Messages
            .OfType<FormRevertedMessage>()
            .Subscribe(_ => trace.Add("reverted"));

        var reset = new Model("reset");
        form.Reset(reset);

        form.Model.Should().Be(reset);
        form.Snapshot.Should().Be(reset);
        form.IsDirty.Should().BeFalse("the snapshot is the new model");
        form.IsValid.Should().BeTrue();
        form.Errors.Should().BeEmpty();
        persisted.Should().Be(0, "a reset never persists");
        // A reset publishes ErrorsChanged, CanExecuteChanged once and one model message, in that order, and no FormRevertedMessage.
        trace.Should().Equal("errors", "can_execute", "model");

        var before = form.Model;
        trace.Clear();
        form.Reset(new Model("reset"));

        form.Model.Should().NotBeSameAs(before, "a reset to an equal model still commits");
        form.Model.Should().Be(reset);
        form.Snapshot.Should().Be(reset);
        // An equal reset changes no error and no validity, so it publishes one model message.
        trace.Should().Equal("model");
    }

    // ── FORM-048 ──────────────────────────────────────────────────────────────

    [Fact, Trait("Conformance", "FORM-048")]
    public void FORM_048_Reset_Is_Failure_Atomic_And_Inert_After_Dispose()
    {
        var validatorCalls = 0;
        var snapshotCalls = 0;
        var validators = new Dictionary<string, Func<Model, string?>>
        {
            ["Value"] = model =>
            {
                validatorCalls++;
                if (model.Value == "boom") throw new InvalidOperationException("validator failed");
                return model.Value.Length == 0 ? "required" : null;
            },
        };
        using var hub = new MessageHub();
        var form = new FormVM<Model>(
            new Model("initial"),
            _ => Task.CompletedTask,
            hub: hub,
            snapshotter: model =>
            {
                snapshotCalls++;
                return Clone(model);
            },
            validators: validators);
        form.SetModel(new Model(""));
        var before = StateOf(form);

        var trace = new List<string>();
        using var errorsSubscription = form.ErrorsChanged.Subscribe(_ => trace.Add("errors"));
        form.ApproveCommand.CanExecuteChanged += (_, _) => trace.Add("can_execute");
        using var modelSubscription = hub.Messages
            .OfType<PropertyChangedMessage<FormVM<Model>>>()
            .Subscribe(_ => trace.Add("model"));
        using var revertedSubscription = hub.Messages
            .OfType<FormRevertedMessage>()
            .Subscribe(_ => trace.Add("reverted"));

        Action failing = () => form.Reset(new Model("boom"));
        failing.Should().Throw<InvalidOperationException>().WithMessage("validator failed");
        StateOf(form).Should().Be(before, "a failing preparation changes no model, snapshot, errors or dirty state");
        trace.Should().BeEmpty("a failing reset publishes nothing");

        form.Dispose();
        // Disposal disposes ApproveCommand, which notifies on its own (CMD-025). Only the reset is measured.
        trace.Clear();
        var callsAfterDispose = validatorCalls + snapshotCalls;
        form.Reset(new Model("reset"));

        (validatorCalls + snapshotCalls).Should().Be(callsAfterDispose, "a disposed form runs no callback");
        trace.Should().BeEmpty("a disposed form publishes nothing");
    }

    // ── FORM-049 ──────────────────────────────────────────────────────────────

    [Theory, Trait("Conformance", "FORM-049")]
    [InlineData(true)]
    [InlineData(false)]
    public async Task FORM_049_Reset_During_An_InFlight_Approval_Supersedes_The_Post_Persist_Commit(bool withResetOnApproved)
    {
        var resetOnApprovedCalls = 0;
        var persisted = new List<Model>();
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var gate = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Func<Model, Model>? resetOnApproved = null;
        if (withResetOnApproved)
        {
            resetOnApproved = _ =>
            {
                resetOnApprovedCalls++;
                return new Model("reset");
            };
        }
        using var form = new FormVM<Model>(
            new Model("initial"),
            model =>
            {
                persisted.Add(model);
                entered.TrySetResult();
                return gate.Task;
            },
            snapshotter: Clone,
            resetOnApproved: resetOnApproved);
        form.SetModel(new Model("a"));

        var approved = new List<Model>();
        using var approvedSubscription = form.OnApproved.Subscribe(model => approved.Add(model));
        var canExecuteChanges = 0;
        form.ApproveCommand.CanExecuteChanged += (_, _) => canExecuteChanges++;

        var approval = form.ApproveAsync();
        await entered.Task.WaitAsync(HangGuard);
        persisted.Should().Equal(new Model("a"));

        form.Reset(new Model("b"));
        form.Model.Should().Be(new Model("b"));

        gate.SetResult();
        await approval.WaitAsync(HangGuard);

        form.Model.Should().Be(new Model("b"), "the reset that committed in flight is not overwritten");
        form.Snapshot.Should().Be(new Model("b"), "the superseded approval does not advance the snapshot");
        form.IsDirty.Should().BeFalse();
        resetOnApprovedCalls.Should().Be(0, "a superseded approval does not call resetOnApproved");
        // The approval still settles and reports the model it saved.
        approved.Should().Equal(new Model("a"));
        form.ApproveCommand.CanExecute(null).Should().BeTrue("the approval settled, so approving is allowed again");
        canExecuteChanges.Should().Be(2, "admission and settlement each raise CanExecuteChanged once; the reset changes neither validity nor, non-strict, the command");
    }

    // ── FORM-050 ──────────────────────────────────────────────────────────────

    [Fact, Trait("Conformance", "FORM-050")]
    public async Task FORM_050_Reset_From_The_Post_Persist_Commit_Is_Queued_Until_OnApproved_Returns()
    {
        var c = new Model("c");
        var d = new Model("d");
        FormVM<Model>? form = null;
        var observedInOnApproved = new List<Model>();
        Model? afterSubscriberReset = null;

        form = new FormVM<Model>(
            new Model("initial"),
            _ => Task.CompletedTask,
            snapshotter: Clone,
            resetOnApproved: _ =>
            {
                // Called from the post-persist commit, so this reset is queued and
                // replays after OnApproved returns.
                form!.Reset(c);
                return new Model("reset");
            });

        using var subscription = form.OnApproved.Subscribe(_ =>
        {
            observedInOnApproved.Add(form!.Model);
            // From an OnApproved subscriber a reset commits at once.
            form!.Reset(d);
            afterSubscriberReset = form.Model;
        });

        form.SetModel(new Model("a"));
        await form.ApproveAsync().WaitAsync(HangGuard);

        // OnApproved observers see the state that resetOnApproved installed.
        observedInOnApproved.Should().Equal(new Model("reset"));
        afterSubscriberReset.Should().Be(d, "a reset from an OnApproved subscriber commits before the subscriber returns");
        form.Model.Should().Be(c, "the queued reset replays after OnApproved returns");
        form.Snapshot.Should().Be(c);
        form.IsDirty.Should().BeFalse();
    }
}
