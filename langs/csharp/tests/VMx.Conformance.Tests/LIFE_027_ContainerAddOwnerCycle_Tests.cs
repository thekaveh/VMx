using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// LIFE-027 — a container add refuses an owner that sits under its member. The
/// owner registers the container <c>member</c>, the container <c>inner</c> is
/// added to <c>member</c>, and adding the owner to <c>inner</c> would close an
/// owner cycle. The add throws before any change (spec/02 §7.1 rule 1, ADR-0510).
/// </summary>
public class LIFE_027_ContainerAddOwnerCycle_Tests
{
    /// <summary>A consumer leaf VM whose <see cref="Register{T}"/> calls the member-disposal helper.</summary>
    private sealed class OwnerVM(string name, IMessageHub hub, IDispatcher dispatcher)
        : ComponentVMBase(name, hub, dispatcher)
    {
        public override ViewModelType Type => ViewModelType.Component;

        public T Register<T>(T member) where T : IComponentVM => OwnMember(member);
    }

    [Fact, Trait("Conformance", "LIFE-027")]
    public void LIFE_027_Container_Add_Refuses_An_Owner_Under_Its_Member()
    {
        using var hub = new TestHub();
        var dispatcher = NullDispatcher.Instance;
        var owner = new OwnerVM("owner", hub, dispatcher);
        var member = CompositeVM<IComponentVM>.Builder()
            .Name("member").Services(hub, dispatcher).Children(() => []).Build();
        owner.Register(member).Should().BeSameAs(member);
        var inner = CompositeVM<IComponentVM>.Builder()
            .Name("inner").Services(hub, dispatcher).Children(() => []).Build();
        member.Add(inner);

        Assert.Throws<InvalidOperationException>(() => inner.Add(owner))
            .Message.Should().Contain("parent cycle");

        inner.Contains(owner).Should().BeFalse();
        member.Contains(inner).Should().BeTrue();
    }
}
