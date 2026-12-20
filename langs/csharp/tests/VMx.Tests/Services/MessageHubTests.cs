using FluentAssertions;
using System.Reactive.Linq;
using VMx.Messages;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Tests.Services;

public class MessageHubTests
{
    private sealed record Stub(string Tag) : IMessage
    {
        public string SenderName => Tag;
        public object SenderObject => Tag;
    }

    [Fact]
    public void Send_Delivers_To_Current_Subscriber()
    {
        using var hub = new MessageHub();
        using var rec = new RecordedMessages<Stub>(hub.Messages);
        hub.Send(new Stub("A"));
        rec.Items.Should().ContainSingle().Which.Tag.Should().Be("A");
    }

    [Fact]
    public void Late_Subscriber_Does_Not_See_Prior_Messages()
    {
        using var hub = new MessageHub();
        hub.Send(new Stub("pre"));
        using var rec = new RecordedMessages<Stub>(hub.Messages);
        hub.Send(new Stub("post"));
        rec.Items.Should().ContainSingle().Which.Tag.Should().Be("post");
    }

    [Fact]
    public void Single_Producer_FIFO()
    {
        using var hub = new MessageHub();
        using var rec = new RecordedMessages<Stub>(hub.Messages);
        hub.Send(new Stub("A"));
        hub.Send(new Stub("B"));
        hub.Send(new Stub("C"));
        rec.Items.Select(m => m.Tag).Should().Equal("A", "B", "C");
    }

    [Fact]
    public void Subscriber_Exception_Does_Not_Break_Hub()
    {
        using var hub = new MessageHub();
        var goodCount = 0;
        var bad = hub.Messages.Subscribe(_ => throw new InvalidOperationException("bad"));
        var good = hub.Messages.Subscribe(_ => goodCount++);
        hub.Send(new Stub("A"));
        hub.Send(new Stub("B"));
        goodCount.Should().Be(2, "the surviving subscriber sees both messages");
        bad.Dispose(); good.Dispose();
    }

    [Fact]
    public void Send_After_Dispose_Is_Silently_Dropped()
    {
        var hub = new MessageHub();
        var received = 0;
        using var sub = hub.Messages.Subscribe(_ => received++);

        hub.Dispose();
        var act = () => hub.Send(new Stub("late"));

        act.Should().NotThrow("shutdown-time sends are dropped, not faulted");
        received.Should().Be(0);
    }

    [Fact]
    public async Task Concurrent_Producer_Waits_For_Batch_Then_Delivers_On_Its_Own_Thread()
    {
        using var hub = new MessageHub();
        using var batchEntered = new ManualResetEventSlim();
        using var releaseBatch = new ManualResetEventSlim();
        using var sendStarted = new ManualResetEventSlim();
        using var sendFinished = new ManualResetEventSlim();
        var producerThread = 0;
        var deliveryThread = 0;
        using var subscription = hub.Messages.Subscribe(_ =>
            deliveryThread = Environment.CurrentManagedThreadId);

        var batchTask = Task.Run(() => hub.Batch(() =>
        {
            batchEntered.Set();
            releaseBatch.Wait();
        }));
        batchEntered.Wait();
        var sendTask = Task.Run(() =>
        {
            producerThread = Environment.CurrentManagedThreadId;
            sendStarted.Set();
            hub.Send(new Stub("concurrent"));
            sendFinished.Set();
        });
        sendStarted.Wait();

        var wasBlocked = false;
        try
        {
            wasBlocked = !sendFinished.Wait(TimeSpan.FromMilliseconds(50));
        }
        finally
        {
            releaseBatch.Set();
            await Task.WhenAll(batchTask, sendTask);
        }

        wasBlocked.Should().BeTrue("the active transaction serializes other producers");
        deliveryThread.Should().Be(producerThread);
    }

    [Fact]
    public async Task Concurrent_Producer_Waits_For_Active_Drain_Then_Delivers_On_Its_Own_Thread()
    {
        using var hub = new MessageHub();
        using var drainEntered = new ManualResetEventSlim();
        using var releaseDrain = new ManualResetEventSlim();
        using var sendStarted = new ManualResetEventSlim();
        using var sendFinished = new ManualResetEventSlim();
        var producerThread = 0;
        var deliveryThread = 0;
        using var subscription = hub.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag == "blocker")
            {
                drainEntered.Set();
                releaseDrain.Wait();
            }
            else if (message.Tag == "concurrent")
            {
                deliveryThread = Environment.CurrentManagedThreadId;
            }
        });

        var drainer = Task.Run(() => hub.Send(new Stub("blocker")));
        drainEntered.Wait();
        var producer = Task.Run(() =>
        {
            producerThread = Environment.CurrentManagedThreadId;
            sendStarted.Set();
            hub.Send(new Stub("concurrent"));
            sendFinished.Set();
        });
        sendStarted.Wait();

        var wasBlocked = false;
        try
        {
            wasBlocked = !sendFinished.Wait(TimeSpan.FromMilliseconds(50));
        }
        finally
        {
            releaseDrain.Set();
            await Task.WhenAll(drainer, producer);
        }

        wasBlocked.Should().BeTrue("the active drain serializes other producers");
        deliveryThread.Should().Be(producerThread);
    }

    [Fact]
    public async Task Concurrent_Dispose_Waits_For_Active_Delivery_Before_Completing_Stream()
    {
        var hub = new MessageHub();
        using var deliveryEntered = new ManualResetEventSlim();
        using var releaseDelivery = new ManualResetEventSlim();
        using var disposeStarted = new ManualResetEventSlim();
        var inDelivery = 0;
        var completionDuringDelivery = 0;
        var completionCount = 0;
        using var subscription = hub.Messages.Subscribe(
            _ =>
            {
                Volatile.Write(ref inDelivery, 1);
                deliveryEntered.Set();
                releaseDelivery.Wait();
                Volatile.Write(ref inDelivery, 0);
            },
            () =>
            {
                if (Volatile.Read(ref inDelivery) != 0)
                    Interlocked.Exchange(ref completionDuringDelivery, 1);
                Interlocked.Increment(ref completionCount);
            });

        var send = Task.Run(() => hub.Send(new Stub("blocking")));
        deliveryEntered.Wait(HangGuard).Should().BeTrue();
        var dispose = Task.Run(() =>
        {
            disposeStarted.Set();
            hub.Dispose();
        });
        disposeStarted.Wait(HangGuard).Should().BeTrue();

        var disposeReturnedBeforeRelease = false;
        try
        {
            await Task.Delay(TimeSpan.FromMilliseconds(50));
            disposeReturnedBeforeRelease = dispose.IsCompleted;
        }
        finally
        {
            releaseDelivery.Set();
        }
        await Task.WhenAll(send, dispose).WaitAsync(HangGuard);

        disposeReturnedBeforeRelease.Should().BeFalse(
            "terminal delivery must serialize behind the active OnNext callback");
        completionDuringDelivery.Should().Be(0);
        completionCount.Should().Be(1);
    }

    [Fact]
    public void Reentrant_Dispose_Completes_After_InFlight_Message_Reaches_Subscribers()
    {
        var hub = new MessageHub();
        var trace = new List<string>();
        using var first = hub.Messages.Subscribe(
            _ =>
            {
                trace.Add("first:start");
                hub.Dispose();
                trace.Add("first:end");
            },
            () => trace.Add("first:completed"));
        using var second = hub.Messages.Subscribe(
            _ => trace.Add("second:message"),
            () => trace.Add("second:completed"));

        hub.Send(new Stub("dispose"));

        trace.Should().Equal(
            "first:start",
            "first:end",
            "second:message",
            "first:completed",
            "second:completed");
    }

    [Fact, Trait("Conformance", "HUB-013")]
    public async Task Opposing_Hub_Callbacks_Do_Not_Deadlock()
    {
        using var left = new MessageHub();
        using var right = new MessageHub();
        using var callbacksEntered = new Barrier(2);
        var innerDeliveries = 0;
        using var leftSubscription = left.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag == "outer")
            {
                callbacksEntered.SignalAndWait();
                right.Send(new Stub("inner"));
            }
            else
            {
                Interlocked.Increment(ref innerDeliveries);
            }
        });
        using var rightSubscription = right.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag == "outer")
            {
                callbacksEntered.SignalAndWait();
                left.Send(new Stub("inner"));
            }
            else
            {
                Interlocked.Increment(ref innerDeliveries);
            }
        });

        // The sends block in each other's callbacks by design, so they run on
        // dedicated threads: progress must not depend on thread-pool injection
        // under the parallel runner. Timeouts are hang guards only.
        var sends = Task.WhenAll(
            Task.Factory.StartNew(
                () => left.Send(new Stub("outer")),
                CancellationToken.None,
                TaskCreationOptions.LongRunning,
                TaskScheduler.Default),
            Task.Factory.StartNew(
                () => right.Send(new Stub("outer")),
                CancellationToken.None,
                TaskCreationOptions.LongRunning,
                TaskScheduler.Default));

        try
        {
            await sends.WaitAsync(HangGuard);
        }
        catch (TimeoutException)
        {
            Assert.Fail("nested cross-hub sends must not form a wait cycle");
        }

        await sends;
        innerDeliveries.Should().Be(2);
    }

    // #1055 review: Q drains h and sends on h2, Y drains h2 and sends on h3,
    // and P drains h3. P borrows h (a cycle), then borrows h2 and sends on h
    // inside that borrowed body. The borrowed body enqueues for Q's drain
    // instead of waiting for Q, who waits for P's borrow to end (spec/03).
    [Fact]
    public async Task Send_In_A_Borrowed_Body_After_A_Nested_Borrow_Does_Not_Deadlock()
    {
        var h = new MessageHub();
        var h2 = new MessageHub();
        var h3 = new MessageHub();
        int q = 0, y = 0;
        using var pDraining = new ManualResetEventSlim(false);
        using var yDraining = new ManualResetEventSlim(false);
        using var s1 = h.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag != "q0") return;
            Volatile.Write(ref q, Environment.CurrentManagedThreadId);
            h2.Send(new Stub("q1"));
        });
        using var s2 = h2.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag != "y0") return;
            Volatile.Write(ref y, Environment.CurrentManagedThreadId);
            yDraining.Set();
            h3.Send(new Stub("y1"));
        });
        using var s3 = h3.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag != "p0") return;
            pDraining.Set();
            SpinWait.SpinUntil(
                () => Volatile.Read(ref q) != 0 && Volatile.Read(ref y) != 0 &&
                    VMx.Internal.WaitForGraph.Shared.IsWaitingForTesting(Volatile.Read(ref q)) &&
                    VMx.Internal.WaitForGraph.Shared.IsWaitingForTesting(Volatile.Read(ref y)),
                HangGuard).Should().BeTrue("Q and Y wait for the next hub");
            h.Batch(() =>
            {
                h2.Batch(() => { });
                h.Send(new Stub("pm"));
            });
        });

        static Task Run(Action body) => Task.Factory.StartNew(
            body, CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
        var p = Run(() => h3.Send(new Stub("p0")));
        pDraining.Wait(HangGuard).Should().BeTrue();
        var yTask = Run(() => h2.Send(new Stub("y0")));
        yDraining.Wait(HangGuard).Should().BeTrue();
        var qTask = Run(() => h.Send(new Stub("q0")));

        var all = Task.WhenAll(p, yTask, qTask);
        (await Task.WhenAny(all, Task.Delay(HangGuard))).Should().BeSameAs(all, "the three drains form one cycle");
        await all;
        // Disposed only after the drains finish, so a regression fails here
        // instead of hanging in Dispose.
        h.Dispose();
        h2.Dispose();
        h3.Dispose();
    }

    // #1055 review: Q drains h and sends on h2, which P drains. P borrows h
    // (the cycle Q -> P), disposes h2 inside the borrowed body, then sends on
    // h. The disposal wakes Q, who then waits for P's borrow of h to end; P's
    // send in that borrowed body enqueues instead of waiting for Q.
    [Fact]
    public async Task Send_After_Disposing_The_Drained_Hub_In_A_Borrowed_Body_Does_Not_Deadlock()
    {
        var h = new MessageHub();
        var h2 = new MessageHub();
        var q = 0;
        using var pDraining = new ManualResetEventSlim(false);
        using var s1 = h.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag != "q0") return;
            Volatile.Write(ref q, Environment.CurrentManagedThreadId);
            h2.Send(new Stub("q1"));
        });
        using var s2 = h2.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag != "p0") return;
            pDraining.Set();
            SpinWait.SpinUntil(
                () => Volatile.Read(ref q) != 0 &&
                    VMx.Internal.WaitForGraph.Shared.IsWaitingForTesting(Volatile.Read(ref q)),
                HangGuard).Should().BeTrue("Q waits for P's drain of h2");
            h.Batch(() =>
            {
                h2.Dispose();
                h.Send(new Stub("pm"));
            });
        });

        static Task Run(Action body) => Task.Factory.StartNew(
            body, CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
        var p = Run(() => h2.Send(new Stub("p0")));
        pDraining.Wait(HangGuard).Should().BeTrue();
        var qTask = Run(() => h.Send(new Stub("q0")));

        var both = Task.WhenAll(p, qTask);
        (await Task.WhenAny(both, Task.Delay(HangGuard))).Should().BeSameAs(both, "the two drains form one cycle");
        await both;
        h.Dispose();
    }

    // Q drains h and sends on h2, which P drains. P borrows h (the cycle
    // Q -> P), disposes h2, then runs the body on h inside the borrowed scope.
    // Returns what h delivered, whether h completed, and P's batch error.
    private static async Task<(List<string> Delivered, bool Completed, Exception? Error)> RunInABorrowedBody(
        Action<MessageHub> body)
    {
        var h = new MessageHub();
        var h2 = new MessageHub();
        var q = 0;
        var delivered = new List<string>();
        var completed = false;
        Exception? bodyError = null;
        using var pDraining = new ManualResetEventSlim(false);
        using var recorder = h.Messages.OfType<Stub>().Subscribe(
            message => { lock (delivered) delivered.Add(message.Tag); },
            () => Volatile.Write(ref completed, true));
        using var s1 = h.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag != "q0") return;
            Volatile.Write(ref q, Environment.CurrentManagedThreadId);
            h2.Send(new Stub("q1"));
        });
        using var s2 = h2.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag != "p0") return;
            pDraining.Set();
            SpinWait.SpinUntil(
                () => Volatile.Read(ref q) != 0 &&
                    VMx.Internal.WaitForGraph.Shared.IsWaitingForTesting(Volatile.Read(ref q)),
                HangGuard);
            try
            {
                h.Batch(() =>
                {
                    h2.Dispose();
                    body(h);
                });
            }
            catch (Exception error)
            {
                bodyError = error;
            }
        });

        static Task Run(Action action) => Task.Factory.StartNew(
            action, CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
        var p = Run(() => h2.Send(new Stub("p0")));
        pDraining.Wait(HangGuard).Should().BeTrue();
        var qTask = Run(() => h.Send(new Stub("q0")));
        var both = Task.WhenAll(p, qTask);
        (await Task.WhenAny(both, Task.Delay(HangGuard))).Should().BeSameAs(both, "the two drains form one cycle");
        await both;
        h.Send(new Stub("after"));
        List<string> result;
        lock (delivered) result = delivered.ToList();
        var hubCompleted = Volatile.Read(ref completed);
        h.Dispose();
        return (result, hubCompleted, bodyError);
    }

    [Fact]
    public async Task Batch_In_A_Borrowed_Body_Nests_Without_Waiting_For_The_Drainer()
    {
        var (delivered, completed, error) = await RunInABorrowedBody(h => h.Batch(() =>
        {
            h.Send(new Stub("pm1"));
            h.Send(new Stub("pm2"));
        }));

        error.Should().BeNull();
        completed.Should().BeFalse();
        delivered.Should().Equal("q0", "pm1", "pm2", "after");
    }

    [Fact]
    public async Task Dispose_In_A_Borrowed_Body_Records_The_Intent_For_The_Drainer()
    {
        var (delivered, completed, error) = await RunInABorrowedBody(h =>
        {
            h.Send(new Stub("pm1"));
            h.Dispose();
            h.Send(new Stub("pm2"));
        });

        error.Should().BeNull();
        completed.Should().BeTrue("the drainer finishes the recorded disposal");
        delivered.Should().Equal("q0");
    }

    [Fact, Trait("Conformance", "HUB-013")]
    public async Task Opposing_Hub_Callbacks_Can_Dispose_Each_Other_Without_Deadlock()
    {
        var left = new MessageHub();
        var right = new MessageHub();
        using var callbacksEntered = new Barrier(2);
        var leftCompletions = 0;
        var rightCompletions = 0;
        using var leftSubscription = left.Messages.Subscribe(
            _ =>
            {
                callbacksEntered.SignalAndWait();
                right.Dispose();
            },
            () => Interlocked.Increment(ref leftCompletions));
        using var rightSubscription = right.Messages.Subscribe(
            _ =>
            {
                callbacksEntered.SignalAndWait();
                left.Dispose();
            },
            () => Interlocked.Increment(ref rightCompletions));

        // The sends block in each other's callbacks by design, so they run on
        // dedicated threads: progress must not depend on thread-pool injection
        // under the parallel runner. Timeouts are hang guards only.
        var sends = Task.WhenAll(
            Task.Factory.StartNew(
                () => left.Send(new Stub("outer")),
                CancellationToken.None,
                TaskCreationOptions.LongRunning,
                TaskScheduler.Default),
            Task.Factory.StartNew(
                () => right.Send(new Stub("outer")),
                CancellationToken.None,
                TaskCreationOptions.LongRunning,
                TaskScheduler.Default));

        var completed = await Task.WhenAny(sends, Task.Delay(HangGuard));
        completed.Should().BeSameAs(sends, "terminal deferral must not form a cross-hub wait cycle");
        await sends;
        leftCompletions.Should().Be(1);
        rightCompletions.Should().Be(1);
    }

    [Fact, Trait("Conformance", "HUB-013")]
    public async Task Opposing_Hub_Callback_Batches_Do_Not_Deadlock_And_Defer_Delivery()
    {
        using var left = new MessageHub();
        using var right = new MessageHub();
        using var callbacksEntered = new Barrier(2);
        var innerDeliveries = 0;
        var deliveryInsideBorrowedScope = 0;
        var leftBorrowedScope = 0;
        var rightBorrowedScope = 0;
        using var leftSubscription = left.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag == "outer")
            {
                callbacksEntered.SignalAndWait();
                right.Batch(() =>
                {
                    Volatile.Write(ref rightBorrowedScope, 1);
                    try { right.Send(new Stub("inner")); }
                    finally { Volatile.Write(ref rightBorrowedScope, 0); }
                });
            }
            else
            {
                if (Volatile.Read(ref leftBorrowedScope) != 0)
                    Interlocked.Exchange(ref deliveryInsideBorrowedScope, 1);
                Interlocked.Increment(ref innerDeliveries);
            }
        });
        using var rightSubscription = right.Messages.OfType<Stub>().Subscribe(message =>
        {
            if (message.Tag == "outer")
            {
                callbacksEntered.SignalAndWait();
                left.Batch(() =>
                {
                    Volatile.Write(ref leftBorrowedScope, 1);
                    try { left.Send(new Stub("inner")); }
                    finally { Volatile.Write(ref leftBorrowedScope, 0); }
                });
            }
            else
            {
                if (Volatile.Read(ref rightBorrowedScope) != 0)
                    Interlocked.Exchange(ref deliveryInsideBorrowedScope, 1);
                Interlocked.Increment(ref innerDeliveries);
            }
        });

        // The sends block in each other's callbacks by design, so they run on
        // dedicated threads: progress must not depend on thread-pool injection
        // under the parallel runner. Timeouts are hang guards only.
        var sends = Task.WhenAll(
            Task.Factory.StartNew(
                () => left.Send(new Stub("outer")),
                CancellationToken.None,
                TaskCreationOptions.LongRunning,
                TaskScheduler.Default),
            Task.Factory.StartNew(
                () => right.Send(new Stub("outer")),
                CancellationToken.None,
                TaskCreationOptions.LongRunning,
                TaskScheduler.Default));

        await sends.WaitAsync(HangGuard);
        innerDeliveries.Should().Be(2);
        deliveryInsideBorrowedScope.Should().Be(0,
            "the target owner cannot drain until the borrowed batch body exits");
    }

    [Theory, Trait("Conformance", "HUB-013")]
    [InlineData("send")]
    [InlineData("batch")]
    [InlineData("dispose")]
    public async Task Unrelated_Hub_Callback_Waits_For_Busy_Target(string operation)
    {
        using var source = new MessageHub();
        using var target = new MessageHub();
        using var batchEntered = new ManualResetEventSlim();
        using var releaseBatch = new ManualResetEventSlim();
        using var callbackFinished = new ManualResetEventSlim();
        var deliveries = 0;
        var completions = 0;
        using var targetSubscription = target.Messages.Subscribe(
            _ => Interlocked.Increment(ref deliveries),
            () => Interlocked.Increment(ref completions));

        var targetBatch = Task.Run(() => target.Batch(() =>
        {
            batchEntered.Set();
            releaseBatch.Wait();
        }));
        batchEntered.Wait(HangGuard).Should().BeTrue();

        using var sourceSubscription = source.Messages.Subscribe(_ =>
        {
            switch (operation)
            {
                case "send":
                    target.Send(new Stub("nested"));
                    break;
                case "batch":
                    target.Batch(() => target.Send(new Stub("nested")));
                    break;
                case "dispose":
                    target.Dispose();
                    break;
            }
            callbackFinished.Set();
        });
        var sourceSend = Task.Run(() => source.Send(new Stub("outer")));

        var wasBlocked = false;
        try
        {
            wasBlocked = !callbackFinished.Wait(TimeSpan.FromMilliseconds(50));
        }
        finally
        {
            releaseBatch.Set();
            await Task.WhenAll(targetBatch, sourceSend).WaitAsync(HangGuard);
        }

        wasBlocked.Should().BeTrue(
            "a callback only defers when waiting would close an actual cross-hub cycle");
        if (operation == "dispose")
        {
            completions.Should().Be(1);
            deliveries.Should().Be(0);
        }
        else
        {
            deliveries.Should().Be(1);
        }
    }

    [Fact]
    public void LateSubscribeAfterDispose_Completes()
    {
        var hub = new MessageHub();
        hub.Dispose();
        Exception? error = null;
        var completed = false;

        var act = () => hub.Messages.Subscribe(_ => { }, e => error = e, () => completed = true);

        act.Should().NotThrow();
        completed.Should().BeTrue();
        error.Should().BeNull();
    }

    [Fact]
    public void Failing_Raw_Completion_Still_Completes_Every_Later_Subscriber()
    {
        var hub = new MessageHub();
        var completed = new List<string>();
        hub.Messages.Subscribe(_ => { }, () => throw new InvalidOperationException("completion handler failed"));
        hub.Messages.Subscribe(_ => { }, () => completed.Add("raw later"));
        hub.MessagesFrom(new object()).Subscribe(_ => { }, () => completed.Add("keyed later"));

        var act = () => hub.Dispose();

        act.Should().NotThrow();
        completed.Should().HaveCount(2).And.Contain("raw later").And.Contain("keyed later");
    }

    [Fact]
    public void Failing_Keyed_Completion_Still_Completes_Every_Later_Subscriber()
    {
        var hub = new MessageHub();
        var completed = new List<string>();
        hub.MessagesFrom(new object()).Subscribe(_ => { }, () => throw new InvalidOperationException("completion handler failed"));
        hub.MessagesFrom(new object()).Subscribe(_ => { }, () => completed.Add("keyed later"));
        hub.Messages.Subscribe(_ => { }, () => completed.Add("raw later"));

        var act = () => hub.Dispose();

        act.Should().NotThrow();
        completed.Should().HaveCount(2).And.Contain("keyed later").And.Contain("raw later");
    }

    [Fact]
    public void Enabled_Development_Diagnostics_Bound_A_Cycle_In_Any_Build()
    {
        using var hub = new MessageHub(developmentDiagnostics: true);
        using var subscription = hub.Messages.OfType<Stub>()
            .Subscribe(message => hub.Send(new Stub(message.Tag)));

        Action act = () => hub.Send(new Stub("cycle"));

        act.Should().Throw<InvalidOperationException>()
            .WithMessage("*possible publish cycle involving: Stub*");
    }

    private sealed record KeyedNote(object Sender) : IMessage
    {
        public string SenderName => "note";

        public object SenderObject => Sender;
    }

    [Fact]
    public void A_Keyed_Subscriber_Gets_Each_Message_Once_While_The_Router_Reattaches()
    {
        // Three threads attach and release the router over and over (#2785). A keyed
        // subscriber of another sender must still receive each message exactly once.
        using var hub = new MessageHub();
        var a = new object();
        var b = new object();
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        var churners = Enumerable.Range(0, 3).Select(_ => new Thread(() =>
        {
            while (!stop.IsCancellationRequested)
                hub.MessagesFrom(a).Subscribe(_ => { }).Dispose();
        })).ToList();
        churners.ForEach(thread => thread.Start());
        var deadline = DateTime.UtcNow + TimeSpan.FromSeconds(4);
        try
        {
            while (DateTime.UtcNow < deadline && !stop.IsCancellationRequested)
            {
                var count = 0;
                using (hub.MessagesFrom(b).Subscribe(_ => Interlocked.Increment(ref count)))
                    hub.Send(new KeyedNote(b));
                Volatile.Read(ref count).Should().Be(1, "one message reaches a keyed subscriber once");
            }
        }
        finally
        {
            stop.Cancel();
            churners.ForEach(thread => thread.Join());
        }
    }
}
