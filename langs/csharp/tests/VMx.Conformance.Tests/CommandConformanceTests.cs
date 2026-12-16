using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Commands;
using VMx.Conformance.Tests.Fixtures;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// CMD-001 through CMD-020 — see spec/12-conformance.md §Commands.
/// </summary>
public class CommandConformanceTests
{
    // CMD-001 — Execute invokes the configured task.
    [Fact, Trait("Conformance", "CMD-001")]
    public void CMD_001_Execute_Invokes_Task()
    {
        var invocations = 0;
        var cmd = RelayCommand.Builder()
            .Task(() => invocations++)
            .Build();

        cmd.Execute(null);

        invocations.Should().Be(1, "Execute must invoke the configured task exactly once");
    }

    // CMD-002 — CanExecute with no predicate returns true.
    [Fact, Trait("Conformance", "CMD-002")]
    public void CMD_002_CanExecute_Without_Predicate_Returns_True()
    {
        var cmd = RelayCommand.Builder().Build();
        cmd.CanExecute(null).Should().BeTrue("null predicate → CanExecute always true");
    }

    // CMD-003 — CanExecute returns the predicate result.
    [Fact, Trait("Conformance", "CMD-003")]
    public void CMD_003_CanExecute_Returns_Predicate_Result()
    {
        var cmd = RelayCommand.Builder()
            .Predicate(() => false)
            .Build();

        cmd.CanExecute(null).Should().BeFalse("predicate returns false → CanExecute is false");
    }

    // CMD-024 — a raising predicate makes CanExecute return false.
    [Fact, Trait("Conformance", "CMD-024")]
    public void CMD_024_Raising_Predicate_CanExecute_Returns_False()
    {
        var cmd = RelayCommand.Builder()
            .Predicate(() => throw new InvalidOperationException("boom"))
            .Build();

        // Must not propagate — returns false defensively.
        var act = () => cmd.CanExecute(null);
        act.Should().NotThrow();
        cmd.CanExecute(null).Should().BeFalse("throwing predicate is treated as false");
    }

    // CMD-004 — Trigger emission fires CanExecuteChanged.
    [Fact, Trait("Conformance", "CMD-004")]
    public void CMD_004_Trigger_Emission_Fires_CanExecuteChanged()
    {
        var trigger = new Subject<System.Reactive.Unit>();
        var cmd = RelayCommand.Builder().Triggers(trigger).Build();

        var fired = 0;
        cmd.CanExecuteChanged += (_, _) => fired++;

        trigger.OnNext(System.Reactive.Unit.Default);

        fired.Should().Be(1, "one trigger emission → exactly one CanExecuteChanged event");

        ((IDisposable)cmd).Dispose();
        trigger.Dispose();
    }

    // CMD-005 — Parameterized variant passes parameter through.
    [Fact, Trait("Conformance", "CMD-005")]
    public void CMD_005_Parameterized_Variant_Passes_Parameter()
    {
        int? received = null;
        var cmd = RelayCommand<int>.Builder()
            .Task(p => received = p)
            .Build();

        cmd.Execute(42);

        received.Should().Be(42, "RelayCommand<int>.Execute(42) must pass 42 to the task");
    }

    // CMD-006 — Execute with null task is a no-op.
    [Fact, Trait("Conformance", "CMD-006")]
    public void CMD_006_Execute_Without_Task_Is_NoOp()
    {
        var cmd = RelayCommand.Builder().Build();

        // Must not throw, must produce no observable side effect.
        var act = () => cmd.Execute(null);
        act.Should().NotThrow("Execute without a configured task must be a no-op");
    }

    // CMD-007 — Command truth-table matches fixture.
    [Fact, Trait("Conformance", "CMD-007")]
    public void CMD_007_Command_Truth_Table()
    {
        var root = FixtureLoader.Load<CommandTruthTable>("command-truthtable.json");
        foreach (var c in root.Cases)
        {
            var taskInvoked = false;
            var changedCount = 0;
            var trigger = new Subject<System.Reactive.Unit>();

            var b = RelayCommand.Builder().Triggers(trigger);
            if (c.Predicate is not null)
                b = b.Predicate(() => c.Predicate.Value);
            if (c.Task == "noop")
                b = b.Task(() => taskInvoked = true);

            var cmd = b.Build();
            cmd.CanExecuteChanged += (_, _) => changedCount++;

            cmd.CanExecute(null).Should().Be(c.CanExecute, $"case {c.Id}: CanExecute");

            if (c.TriggerEmits)
                trigger.OnNext(System.Reactive.Unit.Default);

            cmd.Execute(null);
            taskInvoked.Should().Be(c.ExecuteInvokesTask, $"case {c.Id}: ExecuteInvokesTask");
            (changedCount > 0).Should().Be(c.CanExecuteChangedFires, $"case {c.Id}: CanExecuteChangedFires");

            ((IDisposable)cmd).Dispose();
            trigger.Dispose();
        }
    }

    [Fact, Trait("Conformance", "CMD-014")]
    public void CMD_014_Imperative_Raise_Emits_Exactly_Once_Without_Evaluating_Delegates()
    {
        var predicateCalls = 0;
        var taskCalls = 0;
        var fired = 0;
        var cmd = RelayCommand.Builder()
            .Predicate(() => { predicateCalls++; return true; })
            .Task(() => taskCalls++)
            .Build();
        cmd.CanExecuteChanged += (_, _) => fired++;

        cmd.RaiseCanExecuteChanged();

        fired.Should().Be(1);
        predicateCalls.Should().Be(0);
        taskCalls.Should().Be(0);
    }

    [Fact, Trait("Conformance", "CMD-015")]
    public void CMD_015_Repeated_Imperative_And_Trigger_Notifications_Are_Additive()
    {
        using var trigger = new Subject<System.Reactive.Unit>();
        using var cmd = RelayCommand.Builder().Triggers(trigger).Build();
        var fired = 0;
        cmd.CanExecuteChanged += (_, _) => fired++;

        cmd.RaiseCanExecuteChanged();
        cmd.RaiseCanExecuteChanged();
        trigger.OnNext(System.Reactive.Unit.Default);

        fired.Should().Be(3);
    }

    [Fact, Trait("Conformance", "CMD-016")]
    public void CMD_016_Imperative_Raise_After_Disposal_Is_A_NoOp()
    {
        var relay = RelayCommand.Builder().Build();
        var parameterized = RelayCommand<int>.Builder().Build();
        var async = AsyncRelayCommand.Builder().Build();
        relay.Dispose();
        parameterized.Dispose();
        async.Dispose();
        var fired = 0;
        relay.CanExecuteChanged += (_, _) => fired++;
        parameterized.CanExecuteChanged += (_, _) => fired++;
        async.CanExecuteChanged += (_, _) => fired++;

        relay.RaiseCanExecuteChanged();
        parameterized.RaiseCanExecuteChanged();
        async.RaiseCanExecuteChanged();

        fired.Should().Be(0);
    }

    [Fact, Trait("Conformance", "CMD-017")]
    public void CMD_017_Parameterized_Imperative_Raise_Emits_Exactly_Once()
    {
        var cmd = RelayCommand<int>.Builder().Build();
        var fired = 0;
        cmd.CanExecuteChanged += (_, _) => fired++;

        cmd.RaiseCanExecuteChanged();

        fired.Should().Be(1);
    }

    [Fact, Trait("Conformance", "CMD-018")]
    public async Task CMD_018_Async_Imperative_Raise_While_Idle_Emits_Once_And_Starts_No_Execution()
    {
        var runs = 0;
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var cmd = AsyncRelayCommand.Builder()
            .Task(async _ =>
            {
                Interlocked.Increment(ref runs);
                started.TrySetResult();
                await Task.CompletedTask;
            })
            .Build();
        var fired = 0;
        cmd.CanExecuteChanged += (_, _) => fired++;

        cmd.RaiseCanExecuteChanged();

        fired.Should().Be(1);
        var outcome = await Task.WhenAny(started.Task, Task.Delay(TimeSpan.FromMilliseconds(200)));
        outcome.Should().NotBeSameAs(started.Task, "no execution starts while the command is idle");
        Volatile.Read(ref runs).Should().Be(0);
    }

    [Fact, Trait("Conformance", "CMD-019")]
    public async Task CMD_019_Async_Imperative_Raise_While_InFlight_Is_Additive()
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var cmd = AsyncRelayCommand.Builder()
            .Task(async _ =>
            {
                started.SetResult();
                await release.Task;
            })
            .Build();
        var fired = 0;
        cmd.CanExecuteChanged += (_, _) => fired++;

        var run = cmd.ExecuteAsync();
        await started.Task;
        fired.Should().Be(1, "execution start emits once");
        cmd.RaiseCanExecuteChanged();
        fired.Should().Be(2, "the in-flight imperative raise adds exactly one emission");
        release.SetResult();
        await run;

        fired.Should().Be(3, "execution completion remains additive on the same channel");
    }

    // CMD-020 — a fire-and-forget fault reaches Errors after the completion
    // notification, so an Errors subscriber reads IsExecuting == false
    // (spec/04 §10.2/§10.4, ADR-0195).
    [Fact, Trait("Conformance", "CMD-020")]
    public async Task CMD_020_FireAndForget_Fault_Reaches_Errors_After_Completion_Notification()
    {
        var error = new InvalidOperationException("boom");
        var log = new List<string>();
        var errorSeen = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var cmd = AsyncRelayCommand.Builder()
            .Task(async _ =>
            {
                await Task.Yield();
                throw error;
            })
            .Build();
        cmd.CanExecuteChanged += (_, _) =>
        {
            lock (log) log.Add("change");
        };
        using var subscription = cmd.Errors.Subscribe(e =>
        {
            lock (log) log.Add($"error:{ReferenceEquals(e, error)}:IsExecuting={cmd.IsExecuting}");
            errorSeen.TrySetResult();
        });

        cmd.Execute(null);
        await errorSeen.Task.WaitAsync(Liveness.HangGuard);

        lock (log)
        {
            log.Should().Equal("change", "change", "error:True:IsExecuting=False");
        }
    }

    // CMD-013 — Disposed RelayCommand instances are inert.
    [Fact, Trait("Conformance", "CMD-013")]
    public void CMD_013_Disposed_RelayCommand_Is_Inert()
    {
        var invoked = false;
        var cmd = RelayCommand.Builder()
            .Task(() => invoked = true)
            .Build();

        ((IDisposable)cmd).Dispose();
        cmd.Execute(null);

        cmd.CanExecute(null).Should().BeFalse("disposed commands are no longer executable");
        invoked.Should().BeFalse("disposed commands must not invoke their task");
    }

    // CMD-013 — Disposed parameterized RelayCommand instances are inert.
    [Fact, Trait("Conformance", "CMD-013")]
    public void CMD_013_Disposed_Parameterized_RelayCommand_Is_Inert()
    {
        var invoked = false;
        var cmd = RelayCommand<int>.Builder()
            .Task(_ => invoked = true)
            .Build();

        ((IDisposable)cmd).Dispose();
        cmd.Execute(42);

        cmd.CanExecute(42).Should().BeFalse("disposed parameterized commands are no longer executable");
        invoked.Should().BeFalse("disposed parameterized commands must not invoke their task");
    }

    [Fact, Trait("Conformance", "CMD-013")]
    public async Task CMD_013_Disposed_AsyncRelayCommand_Is_Inert()
    {
        var invoked = false;
        using var cmd = AsyncRelayCommand.Builder()
            .Task(_ =>
            {
                invoked = true;
                return Task.CompletedTask;
            })
            .Build();

        cmd.Dispose();
        cmd.Execute(null);
        await cmd.ExecuteAsync();

        cmd.CanExecute(null).Should().BeFalse("disposed async commands are no longer executable");
        invoked.Should().BeFalse("disposed async commands must not invoke their task");
    }

    // CMD-012 — cancel() cancels an in-flight async command task; the command returns
    // to a non-executing state; no exception surfaces by default (spec §10, ADR-0056).
    [Fact, Trait("Conformance", "CMD-012")]
    public async Task CMD_012_Cancel_Cancels_InFlight_Async_Task_NonThrowing()
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var observedCancel = false;

        using var cmd = AsyncRelayCommand.Builder()
            .Task(async ct =>
            {
                started.SetResult();
                try
                {
                    await Task.Delay(Timeout.Infinite, ct);
                }
                catch (OperationCanceledException)
                {
                    observedCancel = true;
                    throw; // propagate up to ExecuteAsync, which swallows it by default
                }
            })
            .Build();

        cmd.CanExecute(null).Should().BeTrue("the command is executable before it starts");

        var run = cmd.ExecuteAsync();
        await started.Task; // the task is now in flight

        cmd.IsExecuting.Should().BeTrue("the command is executing while the task runs");
        cmd.CanExecute(null).Should().BeFalse("an in-flight async command must not be re-executable");

        cmd.Cancel();
        await run; // MUST complete without throwing (non-throwing default, DIA-007 alignment)

        observedCancel.Should().BeTrue("the task observed cancellation through its CancellationToken");
        cmd.IsExecuting.Should().BeFalse("the command returns to a non-executing state after cancel");
        cmd.CanExecute(null).Should().BeTrue("CanExecute reflects the cleared in-flight state");
    }

    // CMD-012 (opt-in throwing variant) — ThrowOnCancel() surfaces the cancellation to
    // the awaiter instead of completing normally (spec §10 opt-in clause, ADR-0056).
    [Fact, Trait("Conformance", "CMD-012")]
    public async Task CMD_012_ThrowOnCancel_Surfaces_OperationCanceledException()
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        using var cmd = AsyncRelayCommand.Builder()
            .ThrowOnCancel()
            .Task(async ct =>
            {
                started.SetResult();
                await Task.Delay(Timeout.Infinite, ct);
            })
            .Build();

        var run = cmd.ExecuteAsync();
        await started.Task;
        cmd.Cancel();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(async () => await run);
        cmd.IsExecuting.Should().BeFalse("the command still returns to a non-executing state when throwing");
    }

    // CMD-012 (external-token variant) — a cancellation originating from the caller's
    // supplied token is re-raised (not swallowed), so the caller's cancellation
    // semantics are preserved (spec §10.3; parity with Python/Swift). The default
    // non-throwing mode swallows only cancellation via the command's own Cancel()/Dispose().
    [Fact, Trait("Conformance", "CMD-012")]
    public async Task CMD_012_External_Token_Cancellation_Is_ReRaised()
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var external = new CancellationTokenSource();

        using var cmd = AsyncRelayCommand.Builder()
            .Task(async ct =>
            {
                started.SetResult();
                await Task.Delay(Timeout.Infinite, ct);
            })
            .Build();

        var run = cmd.ExecuteAsync(null, external.Token);
        await started.Task;

        external.Cancel(); // the caller's token — NOT cmd.Cancel()

        await Assert.ThrowsAnyAsync<OperationCanceledException>(async () => await run);
        cmd.IsExecuting.Should().BeFalse("the command still returns to a non-executing state");
    }

    [Fact, Trait("Conformance", "CMD-012")]
    public async Task CMD_012_FireAndForget_Cancel_Does_Not_Emit_Error_When_ThrowOnCancel_Is_Set()
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var errors = new List<Exception>();

        using var cmd = AsyncRelayCommand.Builder()
            .ThrowOnCancel()
            .Task(async ct =>
            {
                started.SetResult();
                await Task.Delay(Timeout.Infinite, ct);
            })
            .Build();
        using var sub = cmd.Errors.Subscribe(errors.Add);

        cmd.Execute(null);
        await started.Task;
        cmd.Cancel();

        // Wait for the fire-and-forget run to actually finish instead of a fixed
        // sleep the CI scheduler can outrun. IsExecuting flips false in
        // ExecuteAsync's finally, after any error emission in the catch, so once
        // it is false the not-a-fault decision has already been made.
        var deadline = DateTime.UtcNow + Liveness.HangGuard;
        while (cmd.IsExecuting && DateTime.UtcNow < deadline)
            await Task.Delay(5);

        errors.Should().BeEmpty("fire-and-forget command cancellation is not a fault");
        cmd.IsExecuting.Should().BeFalse();
    }

    [Fact, Trait("Conformance", "CMD-012")]
    public async Task CMD_012_Concurrent_ExecuteAsync_Does_Not_Double_Run()
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var invocations = 0;

        using var cmd = AsyncRelayCommand.Builder()
            .Task(async _ =>
            {
                Interlocked.Increment(ref invocations);
                started.TrySetResult();
                await release.Task;
            })
            .Build();

        var runs = Enumerable.Range(0, 64)
            .Select(_ => cmd.ExecuteAsync())
            .ToArray();

        await started.Task;
        release.SetResult();
        await Task.WhenAll(runs);

        invocations.Should().Be(1, "an in-flight async command must gate out concurrent executions");
    }

    // -----------------------------------------------------------------------
    // Fixture DTOs
    // -----------------------------------------------------------------------

    // CMD-022 — An externally cancelled async execution stays in flight until its body ends.
    [Fact, Trait("Conformance", "CMD-022")]
    public async Task CMD_022_External_Cancellation_Holds_InFlight_Until_Body_Ends()
    {
        using var external = new CancellationTokenSource();
        var started = new TaskCompletionSource();
        var cancelled = new TaskCompletionSource();
        var release = new TaskCompletionSource();
        var runs = 0;
        var flags = new List<bool>();
        var cmd = AsyncRelayCommand.Builder()
            .Task(async ct =>
            {
                runs++;
                started.TrySetResult();
                try
                {
                    await Task.Delay(Timeout.Infinite, ct);
                }
                catch (OperationCanceledException)
                {
                    cancelled.TrySetResult();
                    await release.Task;
                    throw;
                }
            })
            .Build();
        cmd.CanExecuteChanged += (_, _) => flags.Add(cmd.IsExecuting);
        var run = cmd.ExecuteAsync(null, external.Token);
        await started.Task.WaitAsync(TimeSpan.FromSeconds(5));

        external.Cancel();
        await cancelled.Task.WaitAsync(TimeSpan.FromSeconds(5));

        cmd.IsExecuting.Should().BeTrue();
        cmd.CanExecute(null).Should().BeFalse();
        await cmd.ExecuteAsync();
        runs.Should().Be(1);

        release.SetResult();
        await FluentActions.Awaiting(() => run).Should().ThrowAsync<OperationCanceledException>();
        cmd.IsExecuting.Should().BeFalse();
        cmd.CanExecute(null).Should().BeTrue();
        flags.Should().Equal(true, false);
    }

    private sealed class CommandTruthTable
    {
        public List<Case> Cases { get; init; } = new();
    }

    private sealed class Case
    {
        public string Id { get; init; } = "";
        public bool? Predicate { get; init; }
        public string? Task { get; init; }
        public bool TriggerEmits { get; init; }
        public bool CanExecute { get; init; }
        public bool ExecuteInvokesTask { get; init; }
        public bool CanExecuteChangedFires { get; init; }
    }
}
