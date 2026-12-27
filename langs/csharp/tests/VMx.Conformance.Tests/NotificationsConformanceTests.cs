using System.Reactive.Concurrency;
using FluentAssertions;
using VMx.Notifications;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests for the notifications sub-package, NOTIF-001..017, NOTIF-020 and NOTIF-027.
/// See spec/16-notifications.md, ADR-0013, ADR-0031.
/// </summary>
public class NotificationsConformanceTests
{
    // ── NOTIF-001 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-001: Post returns awaitable that completes on Resolve.</summary>
    [Fact, Trait("Conformance", "NOTIF-001")]
    public async Task NOTIF_001_Post_Returns_Awaitable_That_Completes_On_Resolve()
    {
        using var hub = new NotificationHub();
        var n = new Notification(NotificationType.Notification, "info");
        var task = hub.Post(n);
        hub.Resolve(n, NotificationReaction.Approve);
        var reaction = await task;
        reaction.Should().Be(NotificationReaction.Approve);
    }

    // ── NOTIF-002 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-002: Post adds the notification to Pending.</summary>
    [Fact, Trait("Conformance", "NOTIF-002")]
    public void NOTIF_002_Post_Adds_To_Pending()
    {
        using var hub = new NotificationHub();
        IReadOnlyList<Notification>? last = null;
        using var sub = hub.Pending.Subscribe(s => last = s);
        var n = new Notification(NotificationType.Notification, "info");
        _ = hub.Post(n);
        last.Should().NotBeNull();
        last!.Should().Contain(n);
    }

    // ── NOTIF-003 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-003: Resolve removes from Pending.</summary>
    [Fact, Trait("Conformance", "NOTIF-003")]
    public void NOTIF_003_Resolve_Removes_From_Pending()
    {
        using var hub = new NotificationHub();
        IReadOnlyList<Notification>? last = null;
        using var sub = hub.Pending.Subscribe(s => last = s);
        var n = new Notification(NotificationType.Notification, "info");
        _ = hub.Post(n);
        hub.Resolve(n, NotificationReaction.Approve);
        last!.Should().NotContain(n);
    }

    // ── NOTIF-004 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-004: NotificationType has Error / Notification / Confirmation.</summary>
    [Fact, Trait("Conformance", "NOTIF-004")]
    public void NOTIF_004_NotificationType_Enum_Members()
    {
        Enum.GetValues<NotificationType>().Should().BeEquivalentTo(new[]
        {
            NotificationType.Error,
            NotificationType.Notification,
            NotificationType.Confirmation,
        });
    }

    // ── NOTIF-005 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-005: NotificationReaction has Pending / Approve / Reject.</summary>
    [Fact, Trait("Conformance", "NOTIF-005")]
    public void NOTIF_005_NotificationReaction_Enum_Members()
    {
        Enum.GetValues<NotificationReaction>().Should().BeEquivalentTo(new[]
        {
            NotificationReaction.Pending,
            NotificationReaction.Approve,
            NotificationReaction.Reject,
        });
    }

    // ── NOTIF-006 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-006: The resolved task carries the reaction value.</summary>
    [Fact, Trait("Conformance", "NOTIF-006")]
    public async Task NOTIF_006_Resolved_Task_Carries_Reaction()
    {
        using var hub = new NotificationHub();
        var n = new Notification(NotificationType.Notification, "info");
        var task = hub.Post(n);
        hub.Resolve(n, NotificationReaction.Reject);
        (await task).Should().Be(NotificationReaction.Reject);
    }

    // ── NOTIF-007 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-007: Confirmation notifications can be resolved Approve or Reject.</summary>
    [Fact, Trait("Conformance", "NOTIF-007")]
    public async Task NOTIF_007_Confirmation_Approve_Or_Reject()
    {
        using var hub = new NotificationHub();
        var nA = new Notification(NotificationType.Confirmation, "x");
        var nR = new Notification(NotificationType.Confirmation, "y");
        var tA = hub.Post(nA);
        var tR = hub.Post(nR);
        hub.Resolve(nA, NotificationReaction.Approve);
        hub.Resolve(nR, NotificationReaction.Reject);
        (await tA).Should().Be(NotificationReaction.Approve);
        (await tR).Should().Be(NotificationReaction.Reject);
    }

    // ── NOTIF-008 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-008: Resolving a notification not in Pending is a no-op.</summary>
    [Fact, Trait("Conformance", "NOTIF-008")]
    public void NOTIF_008_Resolve_Unknown_NoOp()
    {
        using var hub = new NotificationHub();
        var posted = new Notification(NotificationType.Confirmation, "real");
        _ = hub.Post(posted);
        var snapshots = new List<IReadOnlyList<Notification>>();
        using var sub = hub.Pending.Subscribe(snapshots.Add);

        var orphan = new Notification(NotificationType.Notification, "stray");
        var act = () => hub.Resolve(orphan, NotificationReaction.Approve);
        act.Should().NotThrow();

        // Catalog And-clause: Pending is unchanged — no emission beyond the
        // subscription snapshot, which still contains exactly the posted one.
        snapshots.Should().HaveCount(1);
        snapshots[0].Should().Equal(posted);
    }

    // ── NOTIF-009 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-009: NullNotificationHub.Post resolves Approve immediately.</summary>
    [Fact, Trait("Conformance", "NOTIF-009")]
#pragma warning disable CA1859 // The test deliberately works via the INotificationHub contract.
    public async Task NOTIF_009_NullHub_Post_Resolves_Approve_Immediately()
    {
        INotificationHub hub = NullNotificationHub.Instance;
        var n = new Notification(NotificationType.Confirmation, "x");
        var task = hub.Post(n);
        task.IsCompleted.Should().BeTrue();
        (await task).Should().Be(NotificationReaction.Approve);
    }
#pragma warning restore CA1859

    // ── NOTIF-010 ───────────────────────────────────────────────────────────

    /// <summary>NOTIF-010: make_confirm helper returns true iff Approve.</summary>
    [Fact, Trait("Conformance", "NOTIF-010")]
    public async Task NOTIF_010_MakeConfirm_Helper()
    {
        using var hub = new NotificationHub();
        var confirm = ConfirmHelper.MakeConfirm(hub, "ok?");

        var pending = hub.Pending.Subscribe(snapshot =>
        {
            foreach (var n in snapshot)
                hub.Resolve(n, NotificationReaction.Approve);
        });
        var resultApprove = await confirm();
        pending.Dispose();
        resultApprove.Should().BeTrue();

        var pendingReject = hub.Pending.Subscribe(snapshot =>
        {
            foreach (var n in snapshot)
                hub.Resolve(n, NotificationReaction.Reject);
        });
        var resultReject = await confirm();
        pendingReject.Dispose();
        resultReject.Should().BeFalse();
    }

    // NOTIF-011..016 live in NOTIF_011_to_016_RenderingVMs_Tests.cs

    /// <summary>
    /// Regression: Post-after-Dispose returns a completed task with Pending
    /// instead of throwing ObjectDisposedException from the underlying subject.
    /// Symmetric with Resolve()'s _waiters guard.
    /// </summary>
    [Fact, Trait("Stability", "Race")]
    public async Task Post_After_Dispose_Returns_Pending()
    {
        var hub = new NotificationHub();
        hub.Dispose();
        var task = hub.Post(new Notification(NotificationType.Confirmation, "x"));
        task.IsCompleted.Should().BeTrue();
        (await task).Should().Be(NotificationReaction.Pending);
    }

    /// <summary>
    /// NOTIF-017: dispose resolves in-flight waiters with Pending, completes
    /// the Pending observable, refuses new enqueues, and is idempotent.
    /// See spec/16-notifications.md §2.4 and ADR-0037 §2.4.
    /// </summary>
    [Fact]
    [Trait("Conformance", "NOTIF-017")]
    public async Task NOTIF_017_Dispose_Resolves_InFlight_Waiters_With_Pending()
    {
        var hub = new NotificationHub();
        var completions = 0;
        var disposeStarted = false;
        var valuesAfterDispose = 0;
        using var sub = hub.Pending.Subscribe(
            _ => { if (disposeStarted) valuesAfterDispose++; },
            () => completions++);
        var task = hub.Post(new Notification(NotificationType.Confirmation, "in-flight"));

        disposeStarted = true;
        hub.Dispose();

        (await task).Should().Be(NotificationReaction.Pending);
        completions.Should().Be(1, "the Pending observable completes once on dispose");
        valuesAfterDispose.Should().Be(0, "dispose sends no final snapshot (ADR-0197)");

        // Subsequent post resolves immediately with Pending and does not enqueue.
        var late = hub.Post(new Notification(NotificationType.Notification, "late"));
        late.IsCompleted.Should().BeTrue();
        (await late).Should().Be(NotificationReaction.Pending);

        // Subsequent resolve is a no-op; second dispose is a no-op.
        hub.Resolve(new Notification(NotificationType.Notification, "ghost"), NotificationReaction.Approve);
        hub.Dispose();
    }

    // ── NOTIF-020 ───────────────────────────────────────────────────────────

    /// <summary>
    /// NOTIF-020: a Pending subscription made after dispose receives completion
    /// only: no value, no error, no throw. See spec/16-notifications.md §2.3 and
    /// ADR-0197.
    /// </summary>
    [Fact]
    [Trait("Conformance", "NOTIF-020")]
    public void NOTIF_020_Pending_Subscription_After_Dispose_Completes_Only()
    {
        var hub = new NotificationHub();
        _ = hub.Post(new Notification(NotificationType.Notification, "posted"));
        hub.Dispose();

        var values = 0;
        var errors = 0;
        var completions = 0;
        var subscribe = () => hub.Pending.Subscribe(
            _ => values++,
            _ => errors++,
            () => completions++);
        subscribe.Should().NotThrow();
        values.Should().Be(0, "neither the posted notification nor an empty list arrives");
        errors.Should().Be(0);
        completions.Should().Be(1);

        // An onNext-only subscription does not throw either.
        var onNextOnly = () => hub.Pending.Subscribe(_ => values++).Dispose();
        onNextOnly.Should().NotThrow();
        values.Should().Be(0);
    }

    // ── NOTIF-027 ───────────────────────────────────────────────────────────

    /// <summary>
    /// NOTIF-027: a post from synchronous code needs no event loop or async
    /// runtime. See spec/16-notifications.md §2.1 and ADR-0406.
    /// </summary>
    [Fact, Trait("Conformance", "NOTIF-027")]
    public void NOTIF_027_Post_From_Synchronous_Code_Needs_No_Event_Loop()
    {
        using var hub = new NotificationHub();
        IReadOnlyList<Notification>? last = null;
        using var sub = hub.Pending.Subscribe(s => last = s);
        var n = new Notification(NotificationType.Notification, "info");

        _ = hub.Post(n);

        last.Should().NotBeNull();
        last!.Should().Contain(n, "the notification is pending when Post returns");
        var nullResult = NullNotificationHub.Instance.Post(n);
        nullResult.IsCompletedSuccessfully.Should().BeTrue();
    }

    [Fact]
    public void NotificationVM_Over_Disposed_Hub_Constructs_And_Dismisses()
    {
        var hub = new NotificationHub();
        hub.Dispose();
        var notification = new Notification(NotificationType.Notification, "late");

        NotificationVM? vm = null;
        var construct = () => vm = new NotificationVM(
            notification, hub, new Microsoft.Reactive.Testing.TestScheduler());
        construct.Should().NotThrow();
        using (vm!)
        {
            vm!.IsResolved.Should().BeFalse();
            vm.DismissCommand.Execute(null);
            vm.IsResolved.Should().BeTrue();
        }
        IReadOnlyList<Notification>? last = null;
        _ = hub.Pending.Subscribe(snapshot => last = snapshot);
        last.Should().BeNull("a disposed hub sends no snapshot and stays empty");
        _ = hub.Post(notification);
        last.Should().BeNull();
    }

    /// <summary>
    /// A clock that reads before the start instant counts as the start instant, so
    /// Opacity stays at 1.0 and RemainingTime stays at Lifespan (spec/16-notifications.md §6).
    /// </summary>
    [Fact]
    public void Clock_Before_Start_Keeps_Opacity_At_One_And_RemainingTime_At_Lifespan()
    {
        var inner = new Microsoft.Reactive.Testing.TestScheduler();
        inner.AdvanceBy(TimeSpan.FromMinutes(1).Ticks);
        var scheduler = new OffsetClockScheduler(inner);
        using var hub = new NotificationHub();
        var notification = new Notification(NotificationType.Notification, "early");
        _ = hub.Post(notification);
        var lifespan = TimeSpan.FromSeconds(10);
        using var sut = new NotificationVM(notification, hub, scheduler, lifespan: lifespan);

        scheduler.Offset = TimeSpan.FromSeconds(-5);

        sut.Opacity.Should().Be(1.0);
        sut.RemainingTime.Should().Be(lifespan);
    }

    /// <summary>An <see cref="IScheduler"/> whose clock reads the inner clock plus an adjustable offset.</summary>
    private sealed class OffsetClockScheduler : IScheduler
    {
        private readonly IScheduler _inner;

        public OffsetClockScheduler(IScheduler inner) => _inner = inner;

        public TimeSpan Offset { get; set; }

        public DateTimeOffset Now => _inner.Now + Offset;

        public IDisposable Schedule<TState>(TState state, Func<IScheduler, TState, IDisposable> action)
            => _inner.Schedule(state, (_, s) => action(this, s));

        public IDisposable Schedule<TState>(TState state, TimeSpan dueTime, Func<IScheduler, TState, IDisposable> action)
            => _inner.Schedule(state, dueTime, (_, s) => action(this, s));

        public IDisposable Schedule<TState>(TState state, DateTimeOffset dueTime, Func<IScheduler, TState, IDisposable> action)
            => _inner.Schedule(state, dueTime, (_, s) => action(this, s));
    }

    [Fact]
    public void Subscriber_ObjectDisposedException_On_A_Live_Hub_Reaches_The_Caller()
    {
        using var hub = new NotificationHub();
        var completions = 0;

        var subscribe = () => hub.Pending.Subscribe(
            _ => throw new ObjectDisposedException("subscriber"),
            () => completions++);

        subscribe.Should().Throw<ObjectDisposedException>()
            .Which.ObjectName.Should().Be("subscriber");
        completions.Should().Be(0, "a live hub does not complete the subscriber");
    }

    [Fact]
    public void Reentrant_Dispose_Then_Subscribe_Gets_Completion_Only()
    {
        var hub = new NotificationHub();
        var lateValues = 0;
        var lateErrors = 0;
        var lateCompletions = 0;
        Exception? thrown = null;
        var reentered = false;
        using var outer = hub.Pending.Subscribe(snapshot =>
        {
            if (snapshot.Count == 0 || reentered) return;
            reentered = true;
            hub.Dispose();
            try
            {
                hub.Pending.Subscribe(
                    _ => lateValues++,
                    _ => lateErrors++,
                    () => lateCompletions++);
            }
            catch (Exception error)
            {
                thrown = error;
            }
        });

        _ = hub.Post(new Notification(NotificationType.Notification, "trigger"));

        reentered.Should().BeTrue();
        thrown.Should().BeNull();
        lateValues.Should().Be(0);
        lateErrors.Should().Be(0);
        lateCompletions.Should().Be(1);
    }

    [Fact]
    public async Task Opposing_Hub_Callbacks_Do_Not_Deadlock()
    {
        var first = new NotificationHub();
        var second = new NotificationHub();
        var firstNotification = new Notification(NotificationType.Notification, "first");
        var secondNotification = new Notification(NotificationType.Notification, "second");
        // Each post blocks its thread in the barrier by design, so the posts run
        // on dedicated threads: progress must not depend on thread-pool injection
        // under the parallel runner. Timeouts are hang guards only; a deadlock
        // never completes and still fails the test.
        using var callbacksReady = new Barrier(2);
        using var firstSubscription = first.Pending.Subscribe(snapshot =>
        {
            if (!snapshot.Contains(firstNotification)) return;
            callbacksReady.SignalAndWait(HangGuard).Should().BeTrue();
            second.Resolve(secondNotification, NotificationReaction.Approve);
        });
        using var secondSubscription = second.Pending.Subscribe(snapshot =>
        {
            if (!snapshot.Contains(secondNotification)) return;
            callbacksReady.SignalAndWait(HangGuard).Should().BeTrue();
            first.Resolve(firstNotification, NotificationReaction.Approve);
        });

        var posts = new[]
        {
            Task.Factory.StartNew(
                () => first.Post(firstNotification),
                CancellationToken.None,
                TaskCreationOptions.LongRunning,
                TaskScheduler.Default).Unwrap(),
            Task.Factory.StartNew(
                () => second.Post(secondNotification),
                CancellationToken.None,
                TaskCreationOptions.LongRunning,
                TaskScheduler.Default).Unwrap(),
        };
        var allPosts = Task.WhenAll(posts);

        var completed = await Task.WhenAny(allPosts, Task.Delay(HangGuard));

        completed.Should().BeSameAs(allPosts, "opposing callbacks must make progress");
        await allPosts;
    }

    /// <summary>NOTIF-028: a duplicate post joins the first waiter.</summary>
    [Fact, Trait("Conformance", "NOTIF-028")]
    public async Task Duplicate_Same_Instance_Post_Returns_Existing_Waiter()
    {
        var hub = new NotificationHub();
        var notification = new Notification(NotificationType.Notification, "same");
        var pendingCounts = new List<int>();
        using var subscription = hub.Pending.Subscribe(pending => pendingCounts.Add(pending.Count));

        var first = hub.Post(notification);
        var second = hub.Post(notification);

        second.Should().BeSameAs(first, "duplicate same-instance posts share the in-flight waiter");
        pendingCounts.Should().Equal([0, 1], "the second post emits no Pending value");

        hub.Resolve(notification, NotificationReaction.Reject);

        (await first).Should().Be(NotificationReaction.Reject);
        (await second).Should().Be(NotificationReaction.Reject);
        pendingCounts.Should().Equal(0, 1, 0);
    }
}
