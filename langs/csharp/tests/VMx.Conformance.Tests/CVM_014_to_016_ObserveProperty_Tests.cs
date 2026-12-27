using FluentAssertions;
using VMx.Components;
using VMx.Lifecycle;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// CVM-014 to CVM-016: <c>ObserveProperty</c> returns a value stream of one view-model property.
/// It emits the current value during the subscribe call and each later changed value, skips
/// unchanged values, and completes when the source is disposed (spec/05 §2.4, ADR-0335).
/// </summary>
public sealed class CVM_014_to_016_ObserveProperty_Tests
{
    private sealed class PropertyVM : ComponentVMBase
    {
        private int _count;
        private string _label = string.Empty;

        public PropertyVM(IMessageHub hub)
            : base("property", "", hub, new TestDispatcher(), null, null)
        {
        }

        public override ViewModelType Type => ViewModelType.Component;

        /// <summary>How many times <see cref="Count"/> was read.</summary>
        public int CountReads { get; private set; }

        public int Count
        {
            get
            {
                CountReads++;
                return _count;
            }
            set
            {
                if (_count == value) return;
                _count = value;
                NotifyPropertyChanged(nameof(Count));
            }
        }

        public string Label
        {
            get => _label;
            set
            {
                if (_label == value) return;
                _label = value;
                NotifyPropertyChanged(nameof(Label));
            }
        }

        public void RaiseCountWithoutChange() => NotifyPropertyChanged(nameof(Count));
    }

    private sealed class Recorder<T> : IObserver<T>
    {
        public List<T> Values { get; } = [];

        public List<Exception> Errors { get; } = [];

        public bool Completed { get; private set; }

        public void OnNext(T value) => Values.Add(value);

        public void OnError(Exception error) => Errors.Add(error);

        public void OnCompleted() => Completed = true;
    }

    /// <summary>Equal when the two values share their last decimal digit.</summary>
    private sealed class LastDigitComparer : IEqualityComparer<int>
    {
        public bool Equals(int x, int y) => x % 10 == y % 10;

        public int GetHashCode(int obj) => obj % 10;
    }

    // ── CVM-014 — the first value is emitted during subscribe; changes and other names ──

    [Fact, Trait("Conformance", "CVM-014")]
    public void CVM_014_First_Value_Is_Emitted_During_The_Subscribe_Call()
    {
        var vm = new PropertyVM(new TestHub());
        vm.Count = 5;
        var recorder = new Recorder<int>();

        using var subscription = vm.ObserveProperty(v => v.Count).Subscribe(recorder);

        recorder.Values.Should().ContainSingle()
            .Which.Should().Be(5, because: "the current value is emitted before Subscribe returns");
    }

    [Fact, Trait("Conformance", "CVM-014")]
    public void CVM_014_A_Change_Of_The_Property_Emits_The_New_Value()
    {
        var vm = new PropertyVM(new TestHub());
        var recorder = new Recorder<int>();
        using var subscription = vm.ObserveProperty(v => v.Count).Subscribe(recorder);

        vm.Count = 7;

        var expected = new[] { 0, 7 };
        recorder.Values.Should().Equal(expected);
    }

    [Fact, Trait("Conformance", "CVM-014")]
    public void CVM_014_A_Change_Of_Another_Name_Emits_Nothing()
    {
        var vm = new PropertyVM(new TestHub());
        var recorder = new Recorder<int>();
        using var subscription = vm.ObserveProperty(v => v.Count).Subscribe(recorder);

        var readsAfterSubscribe = vm.CountReads;

        vm.Label = "other";

        recorder.Values.Should().Equal(0);
        vm.CountReads.Should().Be(readsAfterSubscribe, because: "a change of another name does not read Count");
    }

    // ── CVM-015 — unchanged values are skipped; custom equality; own baseline per subscriber ──

    [Fact, Trait("Conformance", "CVM-015")]
    public void CVM_015_An_Unchanged_Value_Emits_Nothing()
    {
        var vm = new PropertyVM(new TestHub());
        vm.Count = 3;
        var recorder = new Recorder<int>();
        using var subscription = vm.ObserveProperty(v => v.Count).Subscribe(recorder);

        vm.RaiseCountWithoutChange();

        recorder.Values.Should().Equal(3);
    }

    [Fact, Trait("Conformance", "CVM-015")]
    public void CVM_015_A_Custom_Equality_Suppresses_A_Custom_Equal_Value()
    {
        var vm = new PropertyVM(new TestHub());
        vm.Count = 1;
        var recorder = new Recorder<int>();
        using var subscription = vm.ObserveProperty(v => v.Count, new LastDigitComparer()).Subscribe(recorder);

        vm.Count = 11;
        vm.Count = 12;

        var expected = new[] { 1, 12 };
        recorder.Values.Should().Equal(expected, because: "11 shares its last digit with the baseline 1");
    }

    [Fact, Trait("Conformance", "CVM-015")]
    public void CVM_015_A_Second_Subscriber_Starts_From_Its_Own_Current_Value()
    {
        var vm = new PropertyVM(new TestHub());
        var first = new Recorder<int>();
        var second = new Recorder<int>();
        using var firstSubscription = vm.ObserveProperty(v => v.Count).Subscribe(first);

        vm.Count = 5;
        using var secondSubscription = vm.ObserveProperty(v => v.Count).Subscribe(second);
        vm.Count = 6;

        var firstExpected = new[] { 0, 5, 6 };
        var secondExpected = new[] { 5, 6 };
        first.Values.Should().Equal(firstExpected);
        second.Values.Should().Equal(secondExpected, because: "the second subscription starts from the value current when it subscribed");
    }

    // ── CVM-016 — disposal completes the stream; a disposed subscription receives nothing ──

    [Fact, Trait("Conformance", "CVM-016")]
    public void CVM_016_Disposing_The_Source_Completes_The_Stream()
    {
        var vm = new PropertyVM(new TestHub());
        var recorder = new Recorder<int>();
        using var subscription = vm.ObserveProperty(v => v.Count).Subscribe(recorder);

        vm.Dispose();

        recorder.Completed.Should().BeTrue();
        recorder.Errors.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "CVM-016")]
    public void CVM_016_IsConstructed_Receives_False_Before_Completion()
    {
        var vm = new PropertyVM(new TestHub());
        vm.Construct();
        var isConstructed = new Recorder<bool>();
        var status = new Recorder<ConstructionStatus>();
        using var isConstructedSubscription = vm.ObserveProperty(v => v.IsConstructed).Subscribe(isConstructed);
        using var statusSubscription = vm.ObserveProperty(v => v.Status).Subscribe(status);

        vm.Dispose();

        var isConstructedExpected = new[] { true, false };
        isConstructed.Values.Should().Equal(isConstructedExpected);
        isConstructed.Completed.Should().BeTrue();
        var statusExpected = new[] { ConstructionStatus.Constructed, ConstructionStatus.Disposed };
        status.Values.Should().Equal(statusExpected);
        status.Completed.Should().BeTrue();
    }

    [Fact, Trait("Conformance", "CVM-016")]
    public void CVM_016_A_Subscription_After_Disposal_Emits_Nothing_And_Completes()
    {
        var vm = new PropertyVM(new TestHub());
        vm.Dispose();
        var recorder = new Recorder<int>();

        using var subscription = vm.ObserveProperty(v => v.Count).Subscribe(recorder);

        recorder.Values.Should().BeEmpty();
        recorder.Completed.Should().BeTrue();
    }

    [Fact, Trait("Conformance", "CVM-016")]
    public void CVM_016_A_Disposed_Subscription_Receives_Nothing_More()
    {
        var vm = new PropertyVM(new TestHub());
        var recorder = new Recorder<int>();
        var subscription = vm.ObserveProperty(v => v.Count).Subscribe(recorder);

        subscription.Dispose();
        vm.Count = 9;
        vm.Dispose();

        recorder.Values.Should().Equal(0);
        recorder.Completed.Should().BeFalse("a disposed subscription is detached before the source completes");
    }
}
