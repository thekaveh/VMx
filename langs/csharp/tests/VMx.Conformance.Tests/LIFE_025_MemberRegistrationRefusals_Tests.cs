using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Lifecycle;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// LIFE-025 — member registration refuses a view-model that has an owner.
/// <c>OwnMember</c> of a view-model that has a composite, group or aggregate
/// parent, or that another view-model registered, throws and registers
/// nothing; registering an owner above the registering view-model throws the
/// self-registration error. A repeat keeps one registration (spec/02 §7.1,
/// ADR-0403).
/// </summary>
public class LIFE_025_MemberRegistrationRefusals_Tests
{
    /// <summary>A consumer leaf VM whose <see cref="Register{T}"/> calls the member-disposal helper.</summary>
    private sealed class LeafVM(string name, IMessageHub hub, IDispatcher dispatcher)
        : ComponentVMBase(name, hub, dispatcher)
    {
        public override ViewModelType Type => ViewModelType.Component;

        public T Register<T>(T member) where T : IComponentVM => OwnMember(member);
    }

    [Fact, Trait("Conformance", "LIFE-025")]
    public void LIFE_025_Member_Registration_Refuses_A_View_Model_That_Has_An_Owner()
    {
        using var hub = new TestHub();
        var dispatcher = NullDispatcher.Instance;
        var child = new LeafVM("child", hub, dispatcher);
        var container = CompositeVM<IComponentVM>.Builder()
            .Name("container").Services(hub, dispatcher).Children(() => [child]).Build();
        container.Construct();
        var leaf = new LeafVM("leaf", hub, dispatcher);
        var other = new LeafVM("other", hub, dispatcher);
        var shared = new LeafVM("shared", hub, dispatcher);
        shared.Construct();
        other.Register(shared).Should().BeSameAs(shared);
        other.Register(shared).Should().BeSameAs(shared);
        container.Contains(child).Should().BeTrue();
        child.Status.Should().Be(ConstructionStatus.Constructed);

        Assert.Throws<InvalidOperationException>(() => leaf.Register(child))
            .Message.Should().Contain("already has an owner");
        Assert.Throws<InvalidOperationException>(() => leaf.Register(shared))
            .Message.Should().Contain("already has an owner");
        Assert.Throws<InvalidOperationException>(() => child.Register(container))
            .Message.Should().Contain("cycle");

        leaf.Dispose();
        child.Status.Should().Be(ConstructionStatus.Constructed);
        container.Contains(child).Should().BeTrue();
        shared.Status.Should().Be(ConstructionStatus.Constructed);

        child.Dispose();
        container.Status.Should().Be(ConstructionStatus.Constructed);

        other.Dispose();
        shared.Status.Should().Be(ConstructionStatus.Disposed);
    }
}
