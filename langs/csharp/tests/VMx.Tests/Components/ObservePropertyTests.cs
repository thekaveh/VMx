using FluentAssertions;
using VMx.Components;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Components;

/// <summary>
/// Unit tests for <see cref="ObservePropertyExtensions.ObserveProperty{TSource, TProperty}"/>
/// (spec/05 §2.4 rules 1 to 7).
/// </summary>
public sealed class ObservePropertyTests
{
    private sealed class PropertyVM : ComponentVMBase
    {
        private int _count;
        private int _reads;
        private bool _guardFails;

        public PropertyVM()
            : base("property", "", new TestHub(), new TestDispatcher(), null, null)
        {
        }

        public override ViewModelType Type => ViewModelType.Component;

        public int Count => _count;

        public int Reads => _reads;

        /// <summary>Counts each read, so a test can see whether the helper read the property.</summary>
        public int Counted
        {
            get
            {
                _reads++;
                return _count;
            }
        }

        /// <summary>Throws once <see cref="FailGuard"/> has run.</summary>
        public int Guarded
        {
            get
            {
                if (_guardFails) throw new InvalidOperationException("getter");
                return _count;
            }
        }

        public void SetCount(int value)
        {
            if (_count == value) return;
            _count = value;
            NotifyPropertyChanged(nameof(Count));
        }

        public void FailGuard()
        {
            _guardFails = true;
            NotifyPropertyChanged(nameof(Guarded));
        }

        public void Raise(string propertyName) => NotifyPropertyChanged(propertyName);
    }

    private sealed class Recorder<T> : IObserver<T>
    {
        public List<T> Values { get; } = [];

        public List<Exception> Errors { get; } = [];

        public bool Completed { get; private set; }

        public Action<T>? OnValue { get; init; }

        public void OnNext(T value)
        {
            Values.Add(value);
            OnValue?.Invoke(value);
        }

        public void OnError(Exception error) => Errors.Add(error);

        public void OnCompleted() => Completed = true;
    }

    private sealed class ThrowingComparer : IEqualityComparer<int>
    {
        public bool Equals(int x, int y) => throw new InvalidOperationException("comparer");

        public int GetHashCode(int obj) => obj;
    }

    // Rule 3: a name of another property does not read the property.
    [Fact]
    public void Rule3_A_Change_Of_Another_Name_Does_Not_Read_The_Property()
    {
        var vm = new PropertyVM();
        var recorder = new Recorder<int>();
        using var subscription = vm.ObserveProperty(v => v.Counted).Subscribe(recorder);
        var readsAfterSubscribe = vm.Reads;

        vm.SetCount(4);

        vm.Reads.Should().Be(readsAfterSubscribe);
        recorder.Values.Should().Equal(0);
    }

    // Rule 4: each subscription keeps its own baseline, so a second subscriber does not disturb the first.
    [Fact]
    public void Rule4_Each_Subscription_Has_Its_Own_Baseline()
    {
        var vm = new PropertyVM();
        var first = new Recorder<int>();
        var second = new Recorder<int>();
        using var firstSubscription = vm.ObserveProperty(v => v.Count).Subscribe(first);
        vm.SetCount(3);

        using var secondSubscription = vm.ObserveProperty(v => v.Count).Subscribe(second);
        vm.SetCount(4);

        var firstExpected = new[] { 0, 3, 4 };
        var secondExpected = new[] { 3, 4 };
        first.Values.Should().Equal(firstExpected, because: "the first subscription keeps its own baseline across the second subscribe");
        second.Values.Should().Equal(secondExpected, because: "the second subscription starts from the value current when it subscribed");
    }

    // Rule 6: disposing a subscription detaches it; the property is no longer read.
    [Fact]
    public void Rule6_A_Disposed_Subscription_Detaches_From_The_Source()
    {
        var vm = new PropertyVM();
        var recorder = new Recorder<int>();
        var subscription = vm.ObserveProperty(v => v.Counted).Subscribe(recorder);
        subscription.Dispose();
        var readsAfterDispose = vm.Reads;

        vm.Raise(nameof(PropertyVM.Counted));
        vm.Dispose();

        vm.Reads.Should().Be(readsAfterDispose);
        recorder.Values.Should().Equal(0);
        recorder.Completed.Should().BeFalse("a disposed subscription receives no completion");
    }

    // Rule 1 and rule 5: a subscription after disposal reads no property, emits nothing and completes.
    [Fact]
    public void Rule5_A_Subscription_After_Disposal_Does_Not_Read_The_Property()
    {
        var vm = new PropertyVM();
        vm.Dispose();
        var readsAfterDispose = vm.Reads;
        var recorder = new Recorder<int>();

        using var subscription = vm.ObserveProperty(v => v.Counted).Subscribe(recorder);

        vm.Reads.Should().Be(readsAfterDispose);
        recorder.Values.Should().BeEmpty();
        recorder.Completed.Should().BeTrue();
    }

    // Rule 7: a getter failure at the baseline ends the subscription with that error.
    [Fact]
    public void Rule7_A_Getter_Failure_At_The_Baseline_Ends_The_Subscription_With_An_Error()
    {
        var vm = new PropertyVM();
        vm.FailGuard();
        var recorder = new Recorder<int>();

        using var subscription = vm.ObserveProperty(v => v.Guarded).Subscribe(recorder);

        recorder.Values.Should().BeEmpty();
        recorder.Errors.Should().ContainSingle()
            .Which.Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Be("getter");
    }

    // Rule 7: a getter failure during a change ends the subscription; later notifications are ignored.
    [Fact]
    public void Rule7_A_Getter_Failure_During_A_Change_Ends_The_Subscription()
    {
        var vm = new PropertyVM();
        var recorder = new Recorder<int>();
        using var subscription = vm.ObserveProperty(v => v.Guarded).Subscribe(recorder);

        vm.FailGuard();
        vm.Raise(nameof(PropertyVM.Guarded));

        recorder.Values.Should().Equal(0);
        recorder.Errors.Should().ContainSingle();
    }

    // Rule 7: a comparer failure ends the subscription with that error.
    [Fact]
    public void Rule7_A_Comparer_Failure_Ends_The_Subscription_With_An_Error()
    {
        var vm = new PropertyVM();
        var recorder = new Recorder<int>();
        using var subscription = vm.ObserveProperty(v => v.Count, new ThrowingComparer()).Subscribe(recorder);

        vm.SetCount(1);

        recorder.Values.Should().Equal(0);
        recorder.Errors.Should().ContainSingle()
            .Which.Message.Should().Be("comparer");
    }

    // A subscriber's failure in OnNext is discarded, and the subscription stays attached (as for the hub helpers).
    [Fact]
    public void A_Subscriber_Failure_Is_Discarded_And_The_Subscription_Stays_Attached()
    {
        var vm = new PropertyVM();
        var recorder = new Recorder<int>
        {
            OnValue = v =>
            {
                if (v == 1) throw new InvalidOperationException("subscriber");
            },
        };
        using var subscription = vm.ObserveProperty(v => v.Count).Subscribe(recorder);

        vm.SetCount(1);
        vm.SetCount(2);

        var expected = new[] { 0, 1, 2 };
        recorder.Values.Should().Equal(expected);
        recorder.Errors.Should().BeEmpty();
    }

    [Fact]
    public void A_Non_Member_Expression_Is_Rejected()
    {
        var vm = new PropertyVM();

        var observe = () => vm.ObserveProperty(v => v.Count + 1);

        observe.Should().Throw<ArgumentException>();
    }
}
