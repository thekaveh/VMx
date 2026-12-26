using FluentAssertions;
using VMx.Reactive;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The drain, its development bound and the producer flush (R9, R16.10,
/// R19.11, R19.13): the graph-level cases of the prototype's <c>settle</c> and
/// <c>errors</c> files and the TypeScript phase-1 cases. Each test that sets
/// <see cref="ReactiveGraph.DevelopmentDiagnostics"/> resets it.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveDrainTests : IDisposable
{
    private const string OverflowPrefix = "Reactive drain processed one entry more than 10000 times; cycle involving: ";

    public void Dispose() => ReactiveGraph.DevelopmentDiagnostics = null;

    [Fact]
    public void A_Run_Is_Skipped_When_No_Node_It_Read_Has_A_Newer_Version()
    {
        // R9.2: an effect that writes and then reads runs once per cause; one
        // that read a value before its own write changed it runs again.
        var vm = new ReactiveTestVM("skip");
        var x = vm.State("x", 0);
        var y = vm.State("y", 0);
        var seen = new List<int>();
        var runs = 0;
        var dirtyWhileRunning = new List<bool>();
        StubEffect? writesThenReads = null;
        writesThenReads = new StubEffect(vm, () =>
        {
            runs++;
            dirtyWhileRunning.Add(writesThenReads!.Dirty);
            var value = x.Read();
            if (value > 0) y.Write(value * 2);
            seen.Add(y.Read());
        });
        writesThenReads.Start();
        x.Write(1);
        runs.Should().Be(2);
        seen.Should().Equal(0, 2);
        dirtyWhileRunning.Should().Equal([false, false], "a run clears the dirty flag before it starts");
        writesThenReads.Dirty.Should().BeFalse();

        var z = vm.State("z", 0);
        var w = vm.State("w", 0);
        var reads = new List<int>();
        var reRuns = 0;
        var readsThenWrites = new StubEffect(vm, () =>
        {
            reRuns++;
            var before = w.Read();
            reads.Add(before);
            var trigger = z.Read();
            if (trigger > 0 && before != trigger * 2) w.Write(trigger * 2);
        });
        readsThenWrites.Start();
        z.Write(1);
        reRuns.Should().Be(3);
        reads.Should().Equal(0, 0, 2);
    }

    [Fact]
    public void A_Write_During_The_Drain_Appends_Its_Entries_And_Delivery_Never_Recurses()
    {
        // R9.3, R8.2, R9.4 (prototype: settle): the outermost write returns with an empty queue.
        var vm = new ReactiveTestVM("chain");
        var n = vm.State("n", 0);
        var next = vm.ComputedNode("next", () => n.Read() + 1);
        vm.Activate();
        var order = new List<string>();
        var depth = 0;
        var deepest = 0;
        var queuedAtTheEnd = new List<int>();
        vm.OnLocal(name =>
        {
            depth++;
            deepest = Math.Max(deepest, depth);
            order.Add($"{name}={(name == "n" ? n.Peek() : next.Peek())}");
            if (name == "n" && n.Peek() < 5) n.Write(n.Peek() + 1);
            depth--;
        });

        n.Write(1);
        order.Should().Equal("n=1", "next=3", "n=2", "next=4", "n=3", "next=5", "n=4", "next=6", "n=5", "next=6");
        deepest.Should().Be(1);
        ReactiveGraph.QueuedEntries.Should().Be(0);
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Delivery_Records_Nothing_Into_The_Frame_Whose_Write_Started_The_Drain()
    {
        // R5.8: the drain runs its entries untracked. The frame is a run that
        // the test starts outside the drain.
        var vm = new ReactiveTestVM("untracked");
        var a = vm.State("a", 0);
        var seen = vm.State("seen", 0);
        var observed = new List<int>();
        vm.OnLocal(_ => observed.Add(seen.Read()));
        var effect = new StubEffect(vm, () => a.Write(1)) { Dirty = true };

        effect.Process();
        observed.Should().Equal(0);
        effect.Sources.Should().BeEmpty();
        seen.Observers.Should().BeEmpty();
    }

    /// <summary>
    /// A view-model whose local observer writes <c>count</c> again on each of
    /// its announcements, until <paramref name="limit"/>, and eleven other
    /// nodes on every second one. The other nodes are created first and are
    /// delivered first, so neither creation order nor first delivery matches
    /// the repeat counts.
    /// </summary>
    private static (SourceNode<int> Count, SourceNode<int>[] Others) Runaway(ReactiveTestVM vm, int limit)
    {
        var others = Enumerable.Range(0, 11).Select(i => vm.State($"s{i}", 0)).ToArray();
        var count = vm.State("count", 0);
        vm.OnLocal(name =>
        {
            var next = count.Peek() + 1;
            if (name != "count" || next > limit) return;
            ReactiveGraph.Change(() =>
            {
                count.Write(next);
                if (next % 2 == 0)
                {
                    foreach (var other in others) other.Write(next);
                }
            });
        });
        return (count, others);
    }

    [Fact]
    public void Over_The_Bound_The_Drain_Throws_The_Overflow_Naming_The_Most_Repeated_Entries_And_Abandons_The_Queue()
    {
        // R9.6, R16.9, R19.13
        ReactiveGraph.DevelopmentDiagnostics = true;
        var vm = new ReactiveTestVM("runaway");
        var (count, others) = Runaway(vm, int.MaxValue);

        var error = Record.Exception(() => ReactiveGraph.Change(() =>
        {
            foreach (var other in others) other.Write(1);
            count.Write(1);
        }));
        error.Should().BeOfType<ReactiveOverflowException>();
        var repeats = error!.Message.Substring(OverflowPrefix.Length).Split(", ");
        error.Message.Should().StartWith(OverflowPrefix);
        repeats.Should().HaveCount(10, "at most ten entries");
        // The most repeated entry comes first, although it was created and
        // first delivered last; ties keep their first-delivery order.
        repeats[0].Should().Be("ReactiveTestVM(runaway).count x10001");
        repeats[1].Should().Be("ReactiveTestVM(runaway).s0 x5001");
        repeats[9].Should().Be("ReactiveTestVM(runaway).s8 x5001");
        // The rest of the queue was abandoned, and the per-owner count is back to zero.
        ReactiveGraph.QueuedAnnouncements(vm).Should().Be(0);
        ReactiveGraph.IsIdle.Should().BeTrue();

        // The graph still works.
        var names = vm.MessageHub.HubNames();
        others[0].Write(0);
        names.Should().Equal("runaway.s0");
    }

    [Fact]
    public void An_Effect_That_Writes_What_It_Reads_Overflows_And_The_Message_Names_The_Effect()
    {
        // R9.6, R16.9 (prototype: errors, with a graph-level effect)
        ReactiveGraph.DevelopmentDiagnostics = true;
        var vm = new ReactiveTestVM("runaway");
        var go = vm.State("go", false);
        var count = vm.State("count", 0);
        var effect = new StubEffect(vm, () =>
        {
            if (go.Read()) count.Write(count.Read() + 1);
        });
        effect.Start();

        var error = Record.Exception(() => go.Write(true));
        error.Should().BeOfType<ReactiveOverflowException>()
            .Which.Message.Should().Be(
                $"{OverflowPrefix}ReactiveTestVM(runaway):effect#{effect.Index} x10001, ReactiveTestVM(runaway).count x10000");
        // The rest of the queue was abandoned; the graph still works.
        var before = count.Peek();
        go.Write(false);
        count.Peek().Should().Be(before);
    }

    [Fact]
    public void With_The_Override_Off_An_Entry_That_Repeats_Past_The_Bound_Completes()
    {
        // R9.6, R19.13: the override decides for an owner whose switch is on.
        ReactiveGraph.DevelopmentDiagnostics = false;
        var vm = new ReactiveTestVM("bounded", developmentDiagnostics: true);
        var (count, _) = Runaway(vm, 10_100);

        count.Write(1);
        count.Peek().Should().Be(10_100);
    }

    [Fact]
    public void With_The_Override_On_A_Write_That_Queues_10500_Distinct_Announcements_Delivers_All_Of_Them()
    {
        // R9.6: the bound counts repetitions of one entry, not deliveries.
        ReactiveGraph.DevelopmentDiagnostics = true;
        var vm = new ReactiveTestVM("wide");
        var nodes = Enumerable.Range(0, 10_500).Select(i => vm.State($"s{i}", 0)).ToArray();
        var delivered = 0;
        vm.OnLocal(_ => delivered++);

        ReactiveGraph.Change(() =>
        {
            foreach (var node in nodes) node.Write(1);
        });
        delivered.Should().Be(10_500);
    }

    [Fact]
    public void A_Fan_Out_To_Many_Owners_With_One_Label_And_One_Name_Is_Delivered_In_Full()
    {
        // R9.6 (#3022): the bound counts by entry identity, not by its name.
        ReactiveGraph.DevelopmentDiagnostics = true;
        var delivered = 0;
        var nodes = Enumerable.Range(0, 10_001)
            .Select(_ => new SourceNode<int>(ReactiveNodeKind.State, new TestOwner("Row(row)"), "s", 0)
            {
                Publish = () => delivered++,
            })
            .ToArray();

        ReactiveGraph.Change(() =>
        {
            foreach (var node in nodes) node.Write(1);
        });
        delivered.Should().Be(10_001);
    }

    [Fact]
    public void The_Bound_Follows_The_Bound_Owner_And_A_Re_Entrant_Write_Of_Another_Owner_Keeps_It()
    {
        // R19.11, R9.6: the override is null, so each owner's switch decides.
        var quiet = new ReactiveTestVM("quiet", developmentDiagnostics: false);
        var loud = new ReactiveTestVM("loud", developmentDiagnostics: true);
        var start = quiet.State("start", false);
        var count = loud.State("count", 0);
        loud.OnLocal(name =>
        {
            if (name == "count" && count.Peek() < 12_000) count.Write(count.Peek() + 1);
        });
        quiet.OnLocal(name =>
        {
            if (name == "start") count.Write(1);
        });

        // The quiet owner's write starts the drain; the loud owner's writes in
        // it keep the quiet owner as the bound owner.
        start.Write(true);
        count.Peek().Should().Be(12_000);

        // A drain that the loud owner starts overflows.
        var error = Record.Exception(() => count.Write(0));
        error.Should().BeOfType<ReactiveOverflowException>()
            .Which.Message.Should().Be($"{OverflowPrefix}ReactiveTestVM(loud).count x10001");
    }

    [Fact]
    public void The_First_Node_That_A_Change_Scope_Commits_Names_The_Bound_Owner()
    {
        // R19.11: also when another owner's node commits after it.
        var quiet = new ReactiveTestVM("quiet", developmentDiagnostics: false);
        var loud = new ReactiveTestVM("loud", developmentDiagnostics: true);
        var start = quiet.State("start", false);
        var count = loud.State("count", 0);
        loud.OnLocal(name =>
        {
            if (name == "count" && count.Peek() < 12_000) count.Write(count.Peek() + 1);
        });

        ReactiveGraph.Change(() =>
        {
            start.Write(true);
            count.Write(1);
        });
        count.Peek().Should().Be(12_000);

        var error = Record.Exception(() => ReactiveGraph.Change(() =>
        {
            count.Write(0);
            start.Write(false);
        }));
        error.Should().BeOfType<ReactiveOverflowException>();
    }

    [Fact]
    public void A_Drain_Started_By_A_Node_With_No_Owner_Follows_The_Debug_Default()
    {
        // R19.11, R19.13: the effect's owner has the switch off, so a bound that
        // followed the owner of a delivered entry instead would not apply.
        var vm = new ReactiveTestVM("ownerless", developmentDiagnostics: false);
        var go = new SourceNode<bool>(ReactiveNodeKind.State, null, "go", false);
        var n = new SourceNode<int>(ReactiveNodeKind.State, null, "n", 0);
        var effect = new StubEffect(vm, () =>
        {
            if (go.Read() && n.Read() < 12_000) n.Write(n.Read() + 1);
        });
        effect.Start();

        var error = Record.Exception(() => go.Write(true));
#if DEBUG
        error.Should().BeOfType<ReactiveOverflowException>();
#else
        error.Should().BeNull();
        n.Peek().Should().Be(12_000);
#endif
    }

    [Fact]
    public void The_Bound_Of_A_Start_Follows_The_Owner_Of_The_Started_Frame()
    {
        // R19.11 at graph level (scaffolding for #2148): the override is null,
        // and the nodes have no owner, so only the started frame's owner can
        // switch the bound. Each case fails when the bound took the DEBUG
        // default instead, in one of the two configurations.
        var loud = new ReactiveTestVM("loud", developmentDiagnostics: true);
        var n = new SourceNode<int>(ReactiveNodeKind.State, null, "n", 0);
        var loop = new StubEffect(loud, () =>
        {
            if (n.Read() < 12_000) n.Write(n.Read() + 1);
        });
        Record.Exception(loop.Start).Should().BeOfType<ReactiveOverflowException>()
            .Which.Message.Should().Be($"{OverflowPrefix}ReactiveTestVM(loud):effect#{loop.Index} x10001");

        var quiet = new ReactiveTestVM("quiet", developmentDiagnostics: false);
        var m = new SourceNode<int>(ReactiveNodeKind.State, null, "m", 0);
        var quietLoop = new StubEffect(quiet, () =>
        {
            if (m.Read() < 12_000) m.Write(m.Read() + 1);
        });
        Record.Exception(quietLoop.Start).Should().BeNull();
        m.Peek().Should().Be(12_000);
    }

    [Fact]
    public void The_Override_Decides_The_Switch_For_Every_Owner_And_Null_Returns_It_To_Each_Owner()
    {
        // R19.13
        var off = new TestOwner("Switch(off)", developmentDiagnostics: false);
        var on = new TestOwner("Switch(on)", developmentDiagnostics: true);

        ReactiveGraph.DevelopmentDiagnostics = true;
        ReactiveGraph.DevelopmentDiagnosticsFor(off).Should().BeTrue();
        ReactiveGraph.DevelopmentDiagnosticsFor(null).Should().BeTrue();
        ReactiveGraph.DevelopmentDiagnostics = false;
        ReactiveGraph.DevelopmentDiagnosticsFor(on).Should().BeFalse();
        ReactiveGraph.DevelopmentDiagnosticsFor(null).Should().BeFalse();
        ReactiveGraph.DevelopmentDiagnostics = null;
        ReactiveGraph.DevelopmentDiagnosticsFor(off).Should().BeFalse();
        ReactiveGraph.DevelopmentDiagnosticsFor(on).Should().BeTrue();
#if DEBUG
        ReactiveGraph.DevelopmentDiagnosticsFor(null).Should().BeTrue();
#else
        ReactiveGraph.DevelopmentDiagnosticsFor(null).Should().BeFalse();
#endif
    }

    /// <summary>
    /// Each delivery of <c>p1</c> writes <c>p1</c> again; the <c>q1</c>
    /// observer flushes <c>p</c>, so the loop runs inside one producer flush.
    /// </summary>
    private static (Exception? Error, int P1) FlushLoop(bool diagnostics)
    {
        ReactiveGraph.DevelopmentDiagnostics = diagnostics;
        var q = new ReactiveTestVM("q");
        var p = new ReactiveTestVM("p");
        var q1 = q.State("q1", 0);
        var p1 = p.State("p1", 0);
        q.OnLocal(name =>
        {
            if (name == "q1") ReactiveGraph.FlushProducer(p);
        });
        p.OnLocal(name =>
        {
            if (name == "p1" && p1.Peek() < 12_000) p1.Write(p1.Peek() + 1);
        });
        var error = Record.Exception(() => ReactiveGraph.Change(() =>
        {
            q1.Write(1);
            p1.Write(1);
        }));
        return (error, p1.Peek());
    }

    [Fact]
    public void A_Producer_Flush_Counts_Its_Deliveries_Toward_The_Development_Bound()
    {
        // R9.6, R9.8 (#3022)
        var on = FlushLoop(diagnostics: true);
        on.Error.Should().BeOfType<ReactiveOverflowException>()
            .Which.Message.Should().Be($"{OverflowPrefix}ReactiveTestVM(p).p1 x10001");
        ReactiveGraph.IsIdle.Should().BeTrue();

        var off = FlushLoop(diagnostics: false);
        off.Error.Should().BeNull();
        off.P1.Should().Be(12_000);
    }

    [Fact]
    public void A_Producer_Flush_Delivers_Up_To_The_Owners_Last_Announcement_And_Leaves_Raises_And_Runs()
    {
        // R9.8: the announcements of other owners queued before p's last one
        // are delivered (r1, and s1 once p3 extends the end); one queued after
        // p's last one (s2) waits for the drain, as the raise and the run do.
        // The end is found again after each delivery, so p3, which a delivery
        // queues, precedes the send.
        var events = new List<string>();
        var q = new ReactiveTestVM("q");
        var r = new ReactiveTestVM("r");
        var p = new ReactiveTestVM("p");
        var s = new ReactiveTestVM("s");
        var q1 = q.State("q1", 1);
        var r1 = r.State("r1", 0);
        var p1 = p.State("p1", 1);
        var p3 = p.State("p3", 0);
        var s1 = s.State("s1", 0);
        var s2 = s.State("s2", 0);
        p.ComputedNode("p2", () => p1.Read() + 1);
        p.Activate();
        var command = new StubCommand(q, () => q1.Read() > 0, () => events.Add("raise"));
        command.CanExecute();
        var effect = new StubEffect(p, () =>
        {
            p1.Read();
            events.Add("effect");
        });
        effect.Start();
        events.Clear();
        q.OnLocal(name =>
        {
            events.Add($"Q:{name}");
            ReactiveGraph.FlushProducer(p);
            events.Add("sent");
        });
        p.OnLocal(name =>
        {
            events.Add($"P:{name}");
            if (name == "p1") p3.Write(1);
            if (name == "p2") s2.Write(1);
        });
        r.OnLocal(name => events.Add($"R:{name}"));
        s.OnLocal(name => events.Add($"S:{name}"));

        // The queue: q1, r1, p1, s1, p2, the raise, the run.
        ReactiveGraph.Change(() =>
        {
            q1.Write(2);
            r1.Write(1);
            p1.Write(2);
            s1.Write(1);
        });
        events.Should().Equal(
            "Q:q1", "R:r1", "P:p1", "S:s1", "P:p2", "P:p3", "sent", "raise", "effect", "S:s2");
    }

    [Fact]
    public void A_Producer_Flush_Drops_The_Entries_Of_An_Owner_That_Published_Disposed()
    {
        // R9.5, R9.8: an entry inside the flushed range whose owner published
        // Disposed is dropped by the flush, not delivered.
        var events = new List<string>();
        var q = new ReactiveTestVM("q");
        var gone = new TestOwner("Gone(g)");
        var p = new ReactiveTestVM("p");
        var q1 = q.State("q1", 0);
        var g1 = new SourceNode<int>(ReactiveNodeKind.State, gone, "g1", 0) { Publish = () => events.Add("G:g1") };
        var p1 = p.State("p1", 0);
        q.OnLocal(name =>
        {
            gone.Disposing = true;
            ReactiveGraph.FlushProducer(p);
            events.Add("sent");
        });
        p.OnLocal(name => events.Add($"P:{name}"));

        // The queue: q1, g1, p1.
        ReactiveGraph.Change(() =>
        {
            q1.Write(1);
            g1.Write(1);
            p1.Write(1);
        });
        events.Should().Equal("P:p1", "sent");
        ReactiveGraph.QueuedAnnouncements(gone).Should().Be(0);
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Producer_Flush_Delivers_Untracked()
    {
        // R5.8, R9.8: a flush inside a reaction's run records nothing into it.
        var q = new ReactiveTestVM("q");
        var p = new ReactiveTestVM("p");
        var trigger = q.State("trigger", 0);
        var p1 = p.State("p1", 0);
        var seen = p.State("seen", 0);
        p.OnLocal(_ => seen.Read());
        var effect = new StubEffect(q, () =>
        {
            if (trigger.Read() == 0) return;
            p1.Write(trigger.Read());
            ReactiveGraph.FlushProducer(p);
        });
        effect.Start();

        trigger.Write(1);
        p1.Peek().Should().Be(1);
        effect.Sources.Should().Equal(trigger);
        seen.Observers.Should().BeEmpty();
    }

    [Fact]
    public void Producer_Flushes_Nest_At_Most_32_Deep()
    {
        // R9.8
        var q = new ReactiveTestVM("q");
        var p = new ReactiveTestVM("p");
        var q1 = q.State("q1", 0);
        var nodes = Enumerable.Range(0, 40).Select(i => p.State($"s{i}", 0)).ToArray();
        var active = 0;
        var deepest = 0;
        var delivered = new List<string>();
        void Flush()
        {
            active++;
            ReactiveGraph.FlushProducer(p);
            active--;
        }
        q.OnLocal(_ => Flush());
        p.OnLocal(name =>
        {
            deepest = Math.Max(deepest, active);
            delivered.Add(name);
            Flush();
        });

        ReactiveGraph.Change(() =>
        {
            q1.Write(1);
            foreach (var node in nodes) node.Write(1);
        });
        deepest.Should().Be(32);
        delivered.Should().Equal(Enumerable.Range(0, 40).Select(i => $"s{i}"));
    }

    [Fact]
    public void A_Producer_Flush_For_An_Owner_With_Nothing_Queued_Delivers_Nothing_And_Leaves_The_Queue()
    {
        // R9.8: one lookup, and the internal count is 0.
        var events = new List<string>();
        var q = new ReactiveTestVM("q");
        var p = new ReactiveTestVM("p");
        var r = new ReactiveTestVM("r");
        var q1 = q.State("q1", 0);
        var r1 = r.State("r1", 0);
        var command = new StubCommand(p, () => q1.Read() >= 0, () => events.Add("raise"));
        command.CanExecute();
        var counts = new List<int>();
        q.OnLocal(_ =>
        {
            counts.Add(ReactiveGraph.QueuedAnnouncements(p));
            counts.Add(ReactiveGraph.QueuedEntries);
            ReactiveGraph.FlushProducer(p);
            counts.Add(ReactiveGraph.QueuedAnnouncements(p));
            counts.Add(ReactiveGraph.QueuedEntries);
            events.Add("sent");
        });
        r.OnLocal(name => events.Add($"R:{name}"));

        ReactiveGraph.FlushProducer(p);
        ReactiveGraph.IsIdle.Should().BeTrue();
        // The raise of p's command and the announcement of r keep their places.
        ReactiveGraph.Change(() =>
        {
            q1.Write(1);
            r1.Write(1);
        });
        counts.Should().Equal(0, 2, 0, 2);
        events.Should().Equal("sent", "R:r1", "raise");
    }

    [Fact]
    public void A_Delivery_Failure_Inside_A_Producer_Flush_Reaches_Neither_The_Sender_Nor_The_Writer()
    {
        // R9.8, R16.10: the flush runs inside its owner's send, which is no
        // caller of the delivery, so the failure takes the stream-fed route.
        using var reports = new StreamFedReports();
        var q = new ReactiveTestVM("q");
        var p = new ReactiveTestVM("p");
        var q1 = q.State("q1", 0);
        var p1 = p.State("p1", 0);
        var p2 = p.State("p2", 0);
        var delivered = new List<string>();
        Exception? sendError = null;
        q.OnLocal(_ => sendError = Record.Exception(() => ReactiveGraph.FlushProducer(p)));
        p.OnLocal(name =>
        {
            delivered.Add(name);
            if (name == "p1") throw new InvalidOperationException("observer failed");
        });

        var writeError = Record.Exception(() => ReactiveGraph.Change(() =>
        {
            q1.Write(1);
            p1.Write(1);
            p2.Write(1);
        }));
        sendError.Should().BeNull();
        writeError.Should().BeNull();
        delivered.Should().Equal("p1", "p2");
        reports.Messages.Should().Equal("observer failed");
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Queued_Run_Of_A_Frame_That_Is_No_Longer_Active_Or_Is_Paused_Is_Dropped(bool paused)
    {
        // R9.2, R13.2 step 2: a paused frame stays dirty, and an inactive one is not marked again.
        var vm = new ReactiveTestVM("host");
        var a = vm.State("a", 0);
        var runs = 0;
        var effect = new StubEffect(vm, () =>
        {
            _ = a.Read();
            runs++;
        });
        effect.Start();
        vm.OnLocal(_ =>
        {
            effect.Active = paused;
            effect.Paused = paused;
        });
        a.Write(1);
        runs.Should().Be(1);
        effect.Dirty.Should().BeTrue();

        effect.Dirty = false;
        a.Write(2);
        effect.Dirty.Should().Be(paused);
        runs.Should().Be(1);
    }

    [Fact]
    public void One_Queue_Delivers_Announce_Run_And_Raise_Entries_In_FIFO_Order()
    {
        // R9.1, R9.2
        var owner = new TestOwner("Gate(queue)");
        var order = new List<string>();
        var node = new SourceNode<int>(ReactiveNodeKind.State, owner, "announce", 0);
        var command = new StubCommand(owner, () => true, () => order.Add("raise"));
        var effect = new StubEffect(owner, () => order.Add("run"));

        ReactiveGraph.Enqueue(new QueueEntry(owner, node.Label, node, isAnnouncement: true, () => order.Add("announce")));
        ReactiveGraph.Enqueue(effect.Affected()!);
        ReactiveGraph.Enqueue(command.Affected());
        ReactiveGraph.QueuedAnnouncements(owner).Should().Be(1);
        ReactiveGraph.Drain();
        order.Should().Equal("announce", "run", "raise");
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void The_Queued_Entries_Of_An_Owner_That_Published_Disposed_Are_Dropped()
    {
        // R9.2, R9.5, R6.2
        var vm = new ReactiveTestVM("gone");
        var a = vm.State("a", 0);
        var b = vm.State("b", 0);
        var names = new List<string>();
        vm.OnLocal(name =>
        {
            if (name is not ("a" or "b")) return;
            names.Add(name);
            if (name == "a") vm.Dispose();
        });

        ReactiveGraph.Change(() =>
        {
            a.Write(1);
            b.Write(1);
        });
        names.Should().Equal("a");
        ReactiveGraph.QueuedAnnouncements(vm).Should().Be(0);
        b.Write(2).Should().BeFalse("a later write is ignored without an error");
        b.Peek().Should().Be(1);

        // An entry that was queued before the disposal is dropped too.
        var owner = new TestOwner("Gate(gone)");
        var delivered = new List<string>();
        ReactiveGraph.Enqueue(new QueueEntry(owner, "Gate(gone).queued", owner, isAnnouncement: true, () => delivered.Add("queued")));
        owner.Disposing = true;
        ReactiveGraph.Drain();
        delivered.Should().BeEmpty();
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Failing_Local_Observer_Does_Not_Stop_The_Drain_And_The_Writer_Receives_The_First_Failure()
    {
        // R16.10 (C#): the drain delivers the rest of the queue, then throws the first failure.
        var vm = new ReactiveTestVM("failing");
        var a = vm.State("a", 0);
        var b = vm.State("b", 0);
        var c = vm.ComputedNode("c", () => a.Read() + b.Read());
        vm.Activate();
        var hubNames = vm.MessageHub.HubNames();
        var local = vm.LocalNames();
        var runs = 0;
        var effect = new StubEffect(vm, () =>
        {
            c.Read();
            runs++;
        });
        effect.Start();
        runs = 0;
        var first = new InvalidOperationException("first");
        vm.OnLocal(name =>
        {
            if (name == "a") throw first;
            if (name == "c") throw new InvalidOperationException("second");
        });

        var error = Record.Exception(() => ReactiveGraph.Change(() =>
        {
            a.Write(1);
            b.Write(1);
        }));
        error.Should().BeSameAs(first);
        hubNames.Should().Equal("failing.a", "failing.b", "failing.c");
        local.Should().Equal("a", "b", "c");
        runs.Should().Be(1);
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void An_Overflow_Takes_Precedence_Over_A_Failing_Observer()
    {
        // R16.10, R9.6: the first delivery fails after it queued the next, and the next ones loop.
        ReactiveGraph.DevelopmentDiagnostics = true;
        var vm = new ReactiveTestVM("overflow");
        var a = vm.State("a", 0);
        vm.OnLocal(name =>
        {
            if (name != "a") return;
            a.Write(a.Peek() + 1);
            if (a.Peek() == 2) throw new InvalidOperationException("observer failed");
        });

        Record.Exception(() => a.Write(1)).Should().BeOfType<ReactiveOverflowException>();
        ReactiveGraph.IsIdle.Should().BeTrue();
    }
}
