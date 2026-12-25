using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Commands;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests for command decorators, CMDD-001..013, CMDD-018, CMDD-020 and CMDD-023.
/// See spec/04-commands.md §Decorators, ADR-0012 and ADR-0195.
/// </summary>
public class CommandDecoratorsConformanceTests
{
    private static RelayCommand BuildRecording(List<string> log, string label, bool predicate)
    {
        return RelayCommand.Builder()
            .Task(() => log.Add(label))
            .Predicate(() => predicate)
            .Build();
    }

    // ── CMDD-001 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-001: CompositeCommand.CanExecute is OR over inner commands.</summary>
    [Fact, Trait("Conformance", "CMDD-001")]
    public void CMDD_001_Composite_CanExecute_Is_OR()
    {
        var log = new List<string>();
        var c1 = BuildRecording(log, "c1", false);
        var c2 = BuildRecording(log, "c2", true);
        using var composite = new CompositeCommand(c1, c2);
        composite.CanExecute(null).Should().BeTrue();

        var c3 = BuildRecording(log, "c3", false);
        var c4 = BuildRecording(log, "c4", false);
        using var compositeFalse = new CompositeCommand(c3, c4);
        compositeFalse.CanExecute(null).Should().BeFalse();
    }

    // ── CMDD-002 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-002: CompositeCommand.Execute invokes only enabled inner commands.</summary>
    [Fact, Trait("Conformance", "CMDD-002")]
    public void CMDD_002_Composite_Execute_Invokes_Only_Enabled()
    {
        var log = new List<string>();
        var c1 = BuildRecording(log, "c1", true);
        var c2 = BuildRecording(log, "c2", false);
        var c3 = BuildRecording(log, "c3", true);
        using var composite = new CompositeCommand(c1, c2, c3);
        composite.Execute(null);
        log.Should().Equal("c1", "c3");
    }

    // ── CMDD-020 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-020: a composite stops at a child whose Execute throws.</summary>
    [Fact, Trait("Conformance", "CMDD-020")]
    public void CMDD_020_Composite_Stops_At_A_Throwing_Child()
    {
        var log = new List<string>();
        var c1 = BuildRecording(log, "c1", true);
        var boom = new InvalidOperationException("c2");
        var c2 = RelayCommand.Builder().Task(() => throw boom).Build();
        var c3 = BuildRecording(log, "c3", true);
        using var composite = new CompositeCommand(c1, c2, c3);

        var execute = () => composite.Execute(null);

        execute.Should().Throw<InvalidOperationException>().Which.Should().BeSameAs(boom);
        log.Should().Equal("c1");
    }

    // ── CMDD-003 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-003: CompositeCommand propagates inner CanExecuteChanged.</summary>
    [Fact, Trait("Conformance", "CMDD-003")]
    public void CMDD_003_Composite_Propagates_CanExecuteChanged()
    {
        using var trigger = new Subject<System.Reactive.Unit>();
        var c1 = RelayCommand.Builder().Task(() => { }).Triggers(trigger).Build();
        using var composite = new CompositeCommand(c1);
        var fired = 0;
        composite.CanExecuteChanged += (_, _) => fired++;
        trigger.OnNext(System.Reactive.Unit.Default);
        fired.Should().Be(1);
    }

    // ── CMDD-004 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-004: DecoratorCommand.CanExecute is inner AND extra-predicate.</summary>
    [Fact, Trait("Conformance", "CMDD-004")]
    public void CMDD_004_Decorator_CanExecute_Combines()
    {
        var log = new List<string>();
        var inner = BuildRecording(log, "inner", true);
        using var extraFalse = new DecoratorCommand(inner, extraPredicate: () => false);
        using var extraTrue = new DecoratorCommand(inner, extraPredicate: () => true);
        var innerFalse = BuildRecording(log, "innerF", false);
        using var extraTrueInnerFalse = new DecoratorCommand(innerFalse, extraPredicate: () => true);
        extraFalse.CanExecute(null).Should().BeFalse();
        extraTrue.CanExecute(null).Should().BeTrue();
        extraTrueInnerFalse.CanExecute(null).Should().BeFalse();
    }

    // ── CMDD-005 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-005: DecoratorCommand.Execute invokes pre, inner, post in order.</summary>
    [Fact, Trait("Conformance", "CMDD-005")]
    public void CMDD_005_Decorator_Execute_Order()
    {
        var log = new List<string>();
        var inner = BuildRecording(log, "inner", true);
        using var dec = new DecoratorCommand(
            inner,
            preExecute: () => log.Add("pre"),
            postExecute: () => log.Add("post"));
        dec.Execute(null);
        log.Should().Equal("pre", "inner", "post");
    }

    // ── CMDD-006 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-006: DecoratorCommand.Execute is no-op when CanExecute is false.</summary>
    [Fact, Trait("Conformance", "CMDD-006")]
    public void CMDD_006_Decorator_Execute_NoOp_When_False()
    {
        var log = new List<string>();
        var inner = BuildRecording(log, "inner", true);
        using var dec = new DecoratorCommand(
            inner,
            preExecute: () => log.Add("pre"),
            postExecute: () => log.Add("post"),
            extraPredicate: () => false);
        dec.Execute(null);
        log.Should().BeEmpty();
    }

    // ── CMDD-007 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-007: ConfirmationDecoratorCommand invokes inner only when confirmed.</summary>
    [Fact, Trait("Conformance", "CMDD-007")]
    public async Task CMDD_007_Confirmation_Invokes_Inner_Only_When_Confirmed()
    {
        var log = new List<string>();
        var inner = BuildRecording(log, "inner", true);
        using var confirmed = new ConfirmationDecoratorCommand(inner, () => Task.FromResult(true));
        await confirmed.ExecuteAsync(null);
        log.Should().Equal("inner");

        log.Clear();
        using var declined = new ConfirmationDecoratorCommand(inner, () => Task.FromResult(false));
        await declined.ExecuteAsync(null);
        log.Should().BeEmpty();
    }

    // ── CMDD-008 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-008: ConfirmationDecoratorCommand.CanExecute delegates to inner.</summary>
    [Fact, Trait("Conformance", "CMDD-008")]
    public void CMDD_008_Confirmation_CanExecute_Delegates()
    {
        var log = new List<string>();
        var innerT = BuildRecording(log, "x", true);
        var innerF = BuildRecording(log, "x", false);
        using var confT = new ConfirmationDecoratorCommand(innerT, () => Task.FromResult(true));
        using var confF = new ConfirmationDecoratorCommand(innerF, () => Task.FromResult(true));
        confT.CanExecute(null).Should().BeTrue();
        confF.CanExecute(null).Should().BeFalse();
    }

    // ── CMDD-009 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-009: decorators compose (decorator of confirmation of relay).</summary>
    [Fact, Trait("Conformance", "CMDD-009")]
    public async Task CMDD_009_Decorators_Compose()
    {
        var log = new List<string>();
        var invoked = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var relay = RelayCommand.Builder()
            .Task(() => { lock (log) log.Add("relay"); invoked.TrySetResult(); })
            .Build();
        using var conf = new ConfirmationDecoratorCommand(relay, () => Task.FromResult(true));
        using var dec = new DecoratorCommand(conf);

        dec.CanExecute(null).Should().BeTrue();
        // Execute through the OUTER decorator; the confirmation path is
        // fire-and-forget, so await the relay's recorded invocation.
        dec.Execute(null);
        await invoked.Task.WaitAsync(VMx.Tests.Helpers.Liveness.HangGuard);
        await Task.Delay(50);
        lock (log) log.Should().Equal("relay");
    }

    // ── CMDD-010 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-010: ConfirmationDecoratorCommand surfaces a rejecting confirm
    /// delegate (and a throwing inner command) on the Errors channel from the
    /// fire-and-forget Execute path instead of swallowing it.</summary>
    [Fact, Trait("Conformance", "CMDD-010")]
    public async Task CMDD_010_Confirmation_Surfaces_Errors_On_Errors_Channel()
    {
        // (a) the confirm delegate rejects
        var confirmBoom = new InvalidOperationException("confirm rejected");
        var inner = RelayCommand.Builder().Task(() => { }).Build();
        using var rejecting = new ConfirmationDecoratorCommand(
            inner, () => Task.FromException<bool>(confirmBoom));
        var observedReject = new TaskCompletionSource<Exception>(TaskCreationOptions.RunContinuationsAsynchronously);
        using var sub1 = rejecting.Errors.Subscribe(e => observedReject.TrySetResult(e));

        rejecting.Execute(null); // fire-and-forget across the async confirm gate

        var done1 = await Task.WhenAny(observedReject.Task, Task.Delay(HangGuard));
        done1.Should().BeSameAs(observedReject.Task, "a rejecting confirm must surface on Errors, not be swallowed");
        (await observedReject.Task).Should().BeSameAs(confirmBoom);

        // (b) the inner command throws once confirmed
        var innerBoom = new InvalidOperationException("inner boom");
        var throwing = RelayCommand.Builder().Task(() => throw innerBoom).Build();
        using var confirming = new ConfirmationDecoratorCommand(
            throwing, () => Task.FromResult(true));
        var observedInner = new TaskCompletionSource<Exception>(TaskCreationOptions.RunContinuationsAsynchronously);
        using var sub2 = confirming.Errors.Subscribe(e => observedInner.TrySetResult(e));

        confirming.Execute(null);

        var done2 = await Task.WhenAny(observedInner.Task, Task.Delay(HangGuard));
        done2.Should().BeSameAs(observedInner.Task, "a throwing inner command must surface on Errors");
        (await observedInner.Task).Should().BeSameAs(innerBoom);
    }

    // ── CMDD-011 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-011: disposed composite and decorator commands are inert and
    /// leave their inner commands usable.</summary>
    [Fact, Trait("Conformance", "CMDD-011")]
    public void CMDD_011_Disposed_Composite_And_Decorator_Are_Inert()
    {
        var log = new List<string>();
        var a = BuildRecording(log, "a", true);
        var b = BuildRecording(log, "b", true);
        var composite = new CompositeCommand(a, b);
        composite.Dispose();
        composite.Dispose();

        composite.CanExecute(null).Should().BeFalse();
        composite.Execute(null);
        log.Should().BeEmpty();

        var inner = BuildRecording(log, "inner", true);
        var decorator = new DecoratorCommand(
            inner,
            preExecute: () => log.Add("pre"),
            postExecute: () => log.Add("post"),
            extraPredicate: () =>
            {
                log.Add("predicate");
                return true;
            });
        decorator.Dispose();
        decorator.Dispose();

        decorator.CanExecute(null).Should().BeFalse();
        decorator.Execute(null);
        log.Should().BeEmpty();

        // The inner commands were not disposed and still execute directly.
        a.CanExecute(null).Should().BeTrue();
        b.CanExecute(null).Should().BeTrue();
        inner.CanExecute(null).Should().BeTrue();
        a.Execute(null);
        b.Execute(null);
        inner.Execute(null);
        log.Should().Equal("a", "b", "inner");
    }

    // ── CMDD-012 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-012: the confirmation wrapper re-checks disposal after the
    /// inner predicate, which may dispose it.</summary>
    [Fact, Trait("Conformance", "CMDD-012")]
    public void CMDD_012_Confirmation_CanExecute_Rechecks_Disposal_After_Inner_Predicate()
    {
        ConfirmationDecoratorCommand? wrapper = null;
        var inner = RelayCommand.Builder()
            .Predicate(() =>
            {
                wrapper?.Dispose();
                return true;
            })
            .Task(() => { })
            .Build();
        wrapper = new ConfirmationDecoratorCommand(inner, () => Task.FromResult(true));

        wrapper.CanExecute(null).Should().BeFalse();
    }

    /// <summary>CMDD-012: a disposed confirmation decorator never consults its
    /// confirm delegate.</summary>
    [Fact, Trait("Conformance", "CMDD-012")]
    public async Task CMDD_012_Disposed_Confirmation_Never_Consults_Confirm()
    {
        var log = new List<string>();
        var confirms = 0;
        var decorator = new ConfirmationDecoratorCommand(
            BuildRecording(log, "inner", true),
            () =>
            {
                confirms++;
                return Task.FromResult(true);
            });
        decorator.Dispose();
        decorator.Dispose();

        decorator.CanExecute(null).Should().BeFalse();
        decorator.Execute(null);
        await decorator.ExecuteAsync(null);

        confirms.Should().Be(0);
        log.Should().BeEmpty();
    }

    /// <summary>CMDD-012: a confirmation that resolves true, false, or faulted after
    /// disposal, on another thread, runs no inner command and emits nothing.</summary>
    [Theory, Trait("Conformance", "CMDD-012")]
    [InlineData("true")]
    [InlineData("false")]
    [InlineData("faulted")]
    public async Task CMDD_012_Confirmation_Resolving_After_Disposal_Runs_Nothing(string outcome)
    {
        var log = new List<string>();
        var inner = BuildRecording(log, "inner", true);
        // Continuations run inline in SetResult/SetException, so both execution
        // paths have finished once the resolving task completes.
        var decision = new TaskCompletionSource<bool>();
        var decorator = new ConfirmationDecoratorCommand(inner, () => decision.Task);
        var errors = new List<Exception>();
        var completed = false;
        using var subscription = decorator.Errors.Subscribe(errors.Add, () => completed = true);

        decorator.Execute(null);
        var awaited = decorator.ExecuteAsync(null);
        decorator.Dispose();
        await Task.Run(() =>
        {
            if (outcome == "faulted")
                decision.SetException(new InvalidOperationException("confirm failed"));
            else
                decision.SetResult(outcome == "true");
        });

        if (outcome == "faulted")
            await FluentActions.Awaiting(() => awaited).Should().ThrowAsync<InvalidOperationException>();
        else
            await awaited;
        log.Should().BeEmpty();
        errors.Should().BeEmpty();
        completed.Should().BeTrue();
        inner.Execute(null);
        log.Should().Equal("inner");
    }

    /// <summary>CMDD-012: a confirmation that resolves on another thread while the
    /// decorator is being disposed runs the inner command at most once, emits at most
    /// one error before <c>Errors</c> completes, and completes <c>Errors</c> exactly
    /// once. Each iteration races the resolution against <c>Dispose()</c>.
    /// Stress coverage only: it passes without the post-confirmation disposal
    /// re-check. <see cref="CMDD_012_Confirmation_Resolving_After_Disposal_Runs_Nothing"/>
    /// guards that re-check.</summary>
    [Theory, Trait("Conformance", "CMDD-012")]
    [InlineData("true")]
    [InlineData("faulted")]
    public async Task CMDD_012_Confirmation_Racing_Dispose_On_Another_Thread_Stays_Consistent(string outcome)
    {
        for (var iteration = 0; iteration < 200; iteration++)
        {
            var runs = 0;
            var inner = RelayCommand.Builder().Task(() => Interlocked.Increment(ref runs)).Build();
            var decision = new TaskCompletionSource<bool>();
            var decorator = new ConfirmationDecoratorCommand(inner, () => decision.Task);
            var events = new List<string>();
            using var subscription = decorator.Errors.Subscribe(
                _ => { lock (events) events.Add("error"); },
                () => { lock (events) events.Add("completed"); });
            decorator.Execute(null);

            using var start = new Barrier(2);
            var resolver = Task.Factory.StartNew(
                () =>
                {
                    start.SignalAndWait();
                    if (outcome == "faulted")
                        decision.SetException(new InvalidOperationException("confirm failed"));
                    else
                        decision.SetResult(true);
                },
                CancellationToken.None,
                TaskCreationOptions.LongRunning,
                TaskScheduler.Default);
            start.SignalAndWait();
            decorator.Dispose();
            await resolver.WaitAsync(HangGuard);

            Volatile.Read(ref runs).Should().BeLessThanOrEqualTo(outcome == "true" ? 1 : 0);
            lock (events)
            {
                events.Count(e => e == "completed").Should().Be(1);
                events.Last().Should().Be("completed");
                events.Count(e => e == "error").Should().BeLessThanOrEqualTo(outcome == "faulted" ? 1 : 0);
            }
        }
    }

    /// <summary>CMDD-011: disposing a wrapper releases the subscriptions it holds on
    /// its inner command's <c>CanExecuteChanged</c> and leaves that event to the inner
    /// command's own subscribers.</summary>
    [Fact, Trait("Conformance", "CMDD-011")]
    public void CMDD_011_Disposal_Releases_Wrapper_Subscriptions_And_Leaves_Inner_Events()
    {
        var inner = RelayCommand.Builder().Task(() => { }).Build();
        var direct = 0;
        inner.CanExecuteChanged += (_, _) => direct++;
        var composite = new CompositeCommand(inner);
        var decorator = new DecoratorCommand(inner);
        var confirmation = new ConfirmationDecoratorCommand(inner, () => Task.FromResult(true));
        var relayed = 0;
        composite.CanExecuteChanged += (_, _) => relayed++;
        decorator.CanExecuteChanged += (_, _) => relayed++;
        confirmation.CanExecuteChanged += (_, _) => relayed++;

        inner.RaiseCanExecuteChanged();
        relayed.Should().Be(3);
        composite.Dispose();
        decorator.Dispose();
        confirmation.Dispose();
        relayed.Should().Be(6, "each wrapper notifies its own handlers once at disposal (spec §8.4)");
        inner.RaiseCanExecuteChanged();

        relayed.Should().Be(6, "disposed wrappers no longer relay the inner event");
        direct.Should().Be(2, "the inner command's own subscribers are unaffected");
    }

    // ── CMDD-013 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-013: a composite runs no later child after an earlier child
    /// disposes it.</summary>
    [Fact, Trait("Conformance", "CMDD-013")]
    public void CMDD_013_Composite_Runs_No_Child_After_Disposal_By_An_Earlier_Child()
    {
        var log = new List<string>();
        CompositeCommand? composite = null;
        var first = RelayCommand.Builder()
            .Task(() =>
            {
                log.Add("first");
                composite!.Dispose();
            })
            .Build();
        composite = new CompositeCommand(first, BuildRecording(log, "second", true));

        composite.Execute(null);

        log.Should().Equal("first");
    }

    /// <summary>CMDD-013: a decorator disposed by its extra predicate runs neither
    /// hook nor inner command.</summary>
    [Fact, Trait("Conformance", "CMDD-013")]
    public void CMDD_013_Decorator_Disposed_By_Its_Predicate_Runs_Nothing()
    {
        var log = new List<string>();
        DecoratorCommand? decorator = null;
        decorator = new DecoratorCommand(
            BuildRecording(log, "inner", true),
            preExecute: () => log.Add("pre"),
            postExecute: () => log.Add("post"),
            extraPredicate: () =>
            {
                decorator!.Dispose();
                return true;
            });

        decorator.Execute(null);

        log.Should().BeEmpty();
    }

    /// <summary>CMDD-013: a decorator disposed by its pre-action skips the inner
    /// command but still runs its post-action once.</summary>
    [Fact, Trait("Conformance", "CMDD-013")]
    public void CMDD_013_Decorator_Disposed_By_Its_Pre_Action_Still_Runs_Post_Once()
    {
        var log = new List<string>();
        DecoratorCommand? decorator = null;
        decorator = new DecoratorCommand(
            BuildRecording(log, "inner", true),
            preExecute: () =>
            {
                log.Add("pre");
                decorator!.Dispose();
            },
            postExecute: () => log.Add("post"));

        decorator.Execute(null);
        decorator.Execute(null);

        log.Should().Equal("pre", "post");
    }

    /// <summary>CMDD-013: an admitted pair whose inner command throws still runs its
    /// post-action once and rethrows.</summary>
    [Fact, Trait("Conformance", "CMDD-013")]
    public void CMDD_013_Admitted_Pair_With_Throwing_Inner_Runs_Post_And_Rethrows()
    {
        var log = new List<string>();
        var boom = new InvalidOperationException("inner boom");
        var throwing = RelayCommand.Builder().Task(() => throw boom).Build();
        using var decorator = new DecoratorCommand(
            throwing,
            preExecute: () => log.Add("pre"),
            postExecute: () => log.Add("post"));

        var execute = () => decorator.Execute(null);

        execute.Should().Throw<InvalidOperationException>().Which.Should().BeSameAs(boom);
        log.Should().Equal("pre", "post");
    }

    // ── CMDD-023 ────────────────────────────────────────────────────────────

    /// <summary>CMDD-023: the inner failure wins when the post-action also
    /// fails, and the post-action runs once.</summary>
    [Fact, Trait("Conformance", "CMDD-023")]
    public void CMDD_023_Inner_Failure_Wins_When_Post_Also_Fails()
    {
        var errorA = new InvalidOperationException("A");
        var log = new List<string>();
        var decorator = new DecoratorCommand(
            RelayCommand.Builder().Task(() => throw errorA).Build(),
            preExecute: () => log.Add("pre"),
            postExecute: () =>
            {
                log.Add("post");
                throw new InvalidOperationException("B");
            });

        Assert.Same(errorA, Assert.Throws<InvalidOperationException>(() => decorator.Execute(null)));
        log.Should().Equal("pre", "post");
    }

    /// <summary>CMDD-023: the post-action's failure propagates when the inner
    /// command succeeds.</summary>
    [Fact, Trait("Conformance", "CMDD-023")]
    public void CMDD_023_Post_Failure_Propagates_When_Inner_Succeeds()
    {
        var errorB = new InvalidOperationException("B");
        var decorator = new DecoratorCommand(
            RelayCommand.Builder().Task(() => { }).Build(),
            postExecute: () => throw errorB);

        Assert.Same(errorB, Assert.Throws<InvalidOperationException>(() => decorator.Execute(null)));
    }

    // ── CMDD-018 ────────────────────────────────────────────────────────────

    // Marks the thread that is inside ConfirmationDecoratorCommand.Execute().
    [ThreadStatic]
    private static bool s_insideExecute;

    /// <summary>CMDD-018: <c>Execute()</c> never runs the inner command inside its
    /// own call, also when <c>confirm()</c> is already complete (spec/04 §8.3.1,
    /// ADR-0195).</summary>
    [Fact, Trait("Conformance", "CMDD-018")]
    public async Task CMDD_018_Execute_Never_Runs_Inner_Inside_Its_Own_Call()
    {
        var runs = 0;
        var sawMark = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        using var inner = RelayCommand.Builder()
            .Task(() =>
            {
                Interlocked.Increment(ref runs);
                sawMark.TrySetResult(s_insideExecute);
            })
            .Build();
        using var decorator = new ConfirmationDecoratorCommand(inner, () => Task.FromResult(true));

        s_insideExecute = true;
        try
        {
            decorator.Execute(null);
        }
        finally
        {
            s_insideExecute = false;
        }

        var insideExecute = await sawMark.Task.WaitAsync(HangGuard);
        insideExecute.Should().BeFalse("the inner command must not run inside the Execute() call");
        Volatile.Read(ref runs).Should().Be(1);
    }
}
