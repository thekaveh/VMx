using System.Collections.Concurrent;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Runtime.CompilerServices;
using FluentAssertions;
using VMx.Properties;
using Xunit;

namespace VMx.Tests;

/// <summary>The edges of <see cref="DerivedProperty{TValue}.Values"/> beside DPROP-018..020 (spec/15 §4.3, ADR-0450).</summary>
public class DerivedPropertyValuesTests
{
    private const int Done = -1;

    private static List<int> Record(IObservable<int> stream)
    {
        var seen = new List<int>();
        stream.Subscribe(seen.Add, () => seen.Add(Done));
        return seen;
    }

    [Fact]
    public void Every_Value_That_A_Subscriber_Stores_During_Its_Replay_Arrives()
    {
        using var source = new Subject<int>();
        using var property = DerivedProperty.From(source, x => x);
        source.OnNext(1);
        var seen = new List<int>();
        property.Values.Subscribe(value =>
        {
            if (value == 1)
                foreach (var later in Enumerable.Range(2, 3)) source.OnNext(later);
            seen.Add(value);
        });

        seen.Should().Equal(1, 2, 3, 4);
    }

    [Fact]
    public void Values_Seeds_A_Derived_Property_Over_Another_One()
    {
        using var source = new Subject<int>();
        using var first = DerivedProperty.From(source, x => x * 10);
        using var early = DerivedProperty.From(first.Values, x => x + 1);
        source.OnNext(1);
        using var late = DerivedProperty.From(first.Values, x => x + 2);

        (early.Value, late.Value).Should().Be((11, 12));
        source.OnNext(2);
        (early.Value, late.Value).Should().Be((21, 22));
    }

    [Fact]
    public void Values_Replays_Null_And_Nothing_Before_The_First_Value()
    {
        using var source = new Subject<string?>();
        using var property = DerivedProperty.From(source, x => x);
        var seen = new List<string?>();
        property.Values.Subscribe(seen.Add);
        seen.Should().BeEmpty();

        source.OnNext(null);
        property.Values.Subscribe(seen.Add);
        seen.Should().Equal(null, null);
    }

    [Fact]
    public void A_Subscriber_That_Left_Receives_Nothing_More()
    {
        using var source = new BehaviorSubject<int>(1);
        using var property = DerivedProperty.From(source, x => x);
        var once = Record(property.Values.Take(1));
        IDisposable? later = null;
        property.Values.Subscribe(value =>
        {
            if (value == 2) later!.Dispose();
        });
        var seen = new List<int>();
        later = property.Values.Subscribe(seen.Add);

        source.OnNext(2);
        source.OnNext(3);
        once.Should().Equal(1, Done);
        seen.Should().Equal(1);
    }

    [Fact]
    public void A_Subscriber_That_Disposes_The_Property_During_Its_Replay_Completes()
    {
        using var source = new BehaviorSubject<int>(1);
        var property = DerivedProperty.From(source, x => x);
        var seen = new List<int>();
        property.Values.Subscribe(value =>
        {
            property.Dispose();
            seen.Add(value);
        }, () => seen.Add(Done));

        seen.Should().Equal(1, Done);
    }

    [Fact]
    public void A_ValueChanged_Subscriber_That_Disposes_Leaves_The_Stored_Value_To_Values()
    {
        using var source = new BehaviorSubject<int>(1);
        var property = DerivedProperty.From(source, x => x);
        property.ValueChanged.Subscribe(_ => property.Dispose());
        var seen = Record(property.Values);

        source.OnNext(2);
        seen.Should().Equal(1, 2, Done);
    }

    [Fact]
    public void Disposal_Before_The_First_Value_Completes_And_Value_Throws()
    {
        var property = DerivedProperty.From(new Subject<int>(), x => x);
        var seen = Record(property.Values);

        property.Dispose();
        seen.Should().Equal(Done);
        property.Invoking(p => _ = p.Value).Should().Throw<InvalidOperationException>();
    }

    [Fact]
    public void A_Failing_Source_Leaves_Values_Open()
    {
        using var source = new BehaviorSubject<int>(1);
        using var property = DerivedProperty.From(source, x => x);
        var seen = Record(property.Values);

        source.OnError(new InvalidOperationException("source failed"));
        seen.Should().Equal(1);
        Record(property.Values).Should().Equal(1);
    }

    [Fact]
    public void Dispose_Rethrows_The_First_Completion_Failure_After_Every_Subscriber()
    {
        using var source = new BehaviorSubject<int>(1);
        var property = DerivedProperty.From(source, x => x);
        property.Values.Subscribe(_ => { }, () => throw new InvalidOperationException("completion failed"));
        var seen = Record(property.Values);

        property.Invoking(p => p.Dispose()).Should().Throw<InvalidOperationException>().WithMessage("completion failed");
        seen.Should().Equal(1, Done);
    }

    [Fact]
    public void A_Completion_Failure_After_A_Disposal_In_A_Callback_Does_Not_Reach_The_Source()
    {
        using var source = new BehaviorSubject<int>(1);
        var property = DerivedProperty.From(source, x => x);
        property.Values.Subscribe(value =>
        {
            if (value == 2) property.Dispose();
        }, () => throw new InvalidOperationException("completion failed"));
        var seen = Record(property.Values);

        source.Invoking(s => s.OnNext(2)).Should().NotThrow();
        seen.Should().Equal(1, 2, Done);
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static (IObservable<object> Values, WeakReference Value) Open(bool dispose)
    {
        var source = new Subject<object>();
        var property = DerivedProperty.From(source, x => x);
        var value = new object();
        source.OnNext(value);
        if (dispose) property.Dispose();
        return (property.Values, new WeakReference(value));
    }

    private static void Collect()
    {
        for (var i = 0; i < 3; i++)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
        }
    }

    [Fact]
    public void A_Kept_Stream_Holds_No_Value_Of_A_Disposed_Property()
    {
        var live = Open(dispose: false);
        var disposed = Open(dispose: true);

        Collect();
        live.Value.IsAlive.Should().BeTrue();
        disposed.Value.IsAlive.Should().BeFalse();
        GC.KeepAlive(live.Values);
        GC.KeepAlive(disposed.Values);
    }

    private sealed class Sink : IObserver<int>
    {
        public void OnNext(int value) { }

        public void OnError(Exception error) { }

        public void OnCompleted() { }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static WeakReference SubscribeAndLeave(DerivedProperty<int> property)
    {
        var sink = new Sink();
        property.Values.Subscribe(sink).Dispose();
        return new WeakReference(sink);
    }

    [Fact]
    public void A_Subscriber_That_Left_Is_Not_Kept()
    {
        using var property = DerivedProperty.From(new Subject<int>(), x => x);
        var left = SubscribeAndLeave(property);

        Collect();
        left.IsAlive.Should().BeFalse();
    }

    [Fact]
    public async Task A_Subscription_That_Races_A_Source_On_Another_Thread_Misses_Nothing()
    {
        const int last = 20_000;
        using var source = new BehaviorSubject<int>(0);
        using var property = DerivedProperty.From(source, x => x);
        var records = new List<ConcurrentQueue<int>>();
        var emitter = Task.Run(() =>
        {
            for (var value = 1; value <= last; value++) source.OnNext(value);
        });
        while (!emitter.IsCompleted && records.Count < 500)
        {
            var seen = new ConcurrentQueue<int>();
            property.Values.Subscribe(seen.Enqueue);
            records.Add(seen);
        }
        await emitter;

        // A subscription call may still deliver the last values to its own subscriber when
        // the emitter ends, but it has returned here.
        foreach (var seen in records)
        {
            var values = seen.ToArray();
            values.Should().Equal(Enumerable.Range(values[0], last - values[0] + 1));
        }
    }
}
