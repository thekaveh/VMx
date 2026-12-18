using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Composites;

/// <summary>
/// A throwing <c>CollectionChanged</c> handler of a <see cref="FilteredCompositeVM{T}"/> does not
/// skip a later handler or <c>Changed</c>; the first failure still reaches the caller after both
/// steps (spec/06 §9, spec/03 §3.6, #2784).
/// </summary>
public class FilteredCompositeVMSubscriberFailureTests
{
    private static ComponentVM Child(string name) =>
        ComponentVM.Builder().Name(name).WithNullServices().Build();

    private static CompositeVM<ComponentVM> Source() =>
        CompositeVM<ComponentVM>.Builder()
            .Name("source")
            .Services(NullMessageHub.Instance, NullDispatcher.Instance)
            .Children(() => [])
            .Build();

    [Fact]
    public void Refresh_Reaches_Every_Reset_Handler_And_Changed()
    {
        var sut = new FilteredCompositeVM<ComponentVM>(Source());
        var resets = 0;
        var changes = 0;
        sut.CollectionChanged += (_, _) => throw new InvalidOperationException("reset handler failed");
        sut.CollectionChanged += (_, _) => resets++;
        sut.Changed += (_, _) => changes++;

        var refresh = () => sut.Refresh();

        refresh.Should().Throw<InvalidOperationException>().WithMessage("reset handler failed");
        resets.Should().Be(1, "a later CollectionChanged handler still receives the Reset");
        changes.Should().Be(1, "Changed still fires once");
    }

    [Fact]
    public void A_Source_Add_Still_Fires_Changed()
    {
        var src = Source();
        var sut = new FilteredCompositeVM<ComponentVM>(src);
        var changes = 0;
        sut.CollectionChanged += (_, _) => throw new InvalidOperationException("reset handler failed");
        sut.Changed += (_, _) => changes++;

        var add = () => src.Add(Child("b"));

        add.Should().Throw<InvalidOperationException>().WithMessage("reset handler failed");
        changes.Should().Be(1);
    }
}
