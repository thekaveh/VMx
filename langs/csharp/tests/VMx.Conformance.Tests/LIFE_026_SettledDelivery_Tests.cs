using FluentAssertions;
using VMx.Components;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Lifecycle.ConstructionStatus;

namespace VMx.Conformance.Tests;

/// <summary>
/// LIFE-026 — a lifecycle call while a settled status is delivered. An observer
/// cannot start the next transition from inside the delivery, and a repeat of
/// the operation is a no-op. A call from another thread waits until the
/// transition has ended (spec/02 §2.4). <c>LifecycleSettlementWaitTests</c>
/// covers background and container transitions, rollbacks and wait-for cycles.
/// </summary>
public class LIFE_026_SettledDelivery_Tests
{
    /// <summary>Constructs a VM and runs an action while its Constructed is delivered.</summary>
    private static (ComponentVM Vm, List<ConstructionStatus> Statuses) ConstructWith(Action<ComponentVM> during)
    {
        var hub = new MessageHub();
        var vm = ComponentVM.Builder().Name("vm").Services(hub, NullDispatcher.Instance).Build();
        var statuses = new List<ConstructionStatus>();
        hub.Messages.Subscribe(message =>
        {
            if (message is not IConstructionStatusChangedMessage change) return;
            statuses.Add(change.Status);
            if (change.Status == Constructed && statuses.Count == 2) during(vm);
        });
        vm.Construct();
        return (vm, statuses);
    }

    [Theory, Trait("Conformance", "LIFE-026")]
    [InlineData(false)]
    [InlineData(true)]
    public void LIFE_026_An_Observer_Cannot_Start_The_Next_Transition(bool reconstruct)
    {
        Exception? refusal = null;

        var (vm, statuses) = ConstructWith(
            vm => refusal = Record.Exception(reconstruct ? vm.Reconstruct : vm.Destruct));

        refusal.Should().BeOfType<StatusTransitionException>();
        statuses.Should().Equal(Constructing, Constructed);
        vm.Destruct();
        statuses.Should().Equal(Constructing, Constructed, Destructing, Destructed);
    }

    [Fact, Trait("Conformance", "LIFE-026")]
    public void LIFE_026_A_Repeated_Construct_Is_A_No_Op()
    {
        Exception? refusal = null;

        var (vm, statuses) = ConstructWith(vm => refusal = Record.Exception(vm.Construct));

        refusal.Should().BeNull();
        statuses.Should().Equal(Constructing, Constructed);
        vm.Status.Should().Be(Constructed);
    }

    [Fact, Trait("Conformance", "LIFE-026")]
    public void LIFE_026_Another_Threads_Call_Waits_For_The_End_Of_The_Transition()
    {
        ForeignCall? call = null;
        var waited = false;
        var statusWhileWaiting = Disposed;

        var (vm, statuses) = ConstructWith(vm =>
        {
            call = new ForeignCall(vm.Destruct);
            waited = call.Waits();
            statusWhileWaiting = vm.Status;
        });
        call!.Join();

        waited.Should().BeTrue();
        statusWhileWaiting.Should().Be(Constructed);
        call.Error.Should().BeNull();
        statuses.Should().Equal(Constructing, Constructed, Destructing, Destructed);
        vm.Status.Should().Be(Destructed);
    }
}
