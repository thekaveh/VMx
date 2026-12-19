using FluentAssertions;
using VMx.Aggregates;
using VMx.Components;
using VMx.Lifecycle;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// AGG-009 (spec/08 §2, ADR-0407): an aggregate slot refuses a view-model
/// that another view-model registered as its member, with the owned-component
/// error, and no failed population disposes that member.
/// </summary>
public class AGG_009_RegisteredMemberSlot_Tests
{
    private static readonly TestHub Hub = new();
    private static readonly TestDispatcher Dispatcher = new();

    private static ComponentVM<string> Leaf(string name)
        => ComponentVM<string>.Builder().Name(name).Services(Hub, Dispatcher).Model(name).Build();

    /// <summary>A leaf VM that exposes the protected registration helper.</summary>
    private sealed class HolderVM(string name, IMessageHub hub)
        : ComponentVMBase(name, hub, NullDispatcher.Instance)
    {
        public override ViewModelType Type => ViewModelType.Component;

        public T Register<T>(T member) where T : IComponentVM => OwnMember(member);
    }

    [Fact]
    [Trait("Conformance", "AGG-009")]
    public void Aggregate_Refuses_A_Registered_Member_And_No_Cleanup_Disposes_It()
    {
        var holder = new HolderVM("holder", Hub);
        var member = holder.Register(Leaf("member"));
        var fresh = Leaf("fresh");
        var refused = AggregateVM2<ComponentVM<string>, ComponentVM<string>>.Builder()
            .Name("refused").Services(Hub, Dispatcher)
            .Component1(() => member).Component2(() => fresh).Build();

        refused.Invoking(a => a.Construct())
            .Should().Throw<InvalidOperationException>().WithMessage("*already has an owner*");
        member.Status.Should().Be(ConstructionStatus.Destructed);
        fresh.Status.Should().Be(ConstructionStatus.Disposed); // AGG-008 still holds

        var failed = AggregateVM2<ComponentVM<string>, ComponentVM<string>>.Builder()
            .Name("failed").Services(Hub, Dispatcher)
            .Component1(() => member)
            .Component2(() => throw new InvalidOperationException("slot 2 fails")).Build();

        failed.Invoking(a => a.Construct())
            .Should().Throw<InvalidOperationException>().WithMessage("slot 2 fails");
        member.Status.Should().Be(ConstructionStatus.Destructed);

        holder.Dispose();
        member.Status.Should().Be(ConstructionStatus.Disposed);
    }
}
