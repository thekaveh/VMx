using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Lifecycle;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// COMP-058 (spec/06 §6, ADR-0224, ADR-0286): a refused CompositeVMOf projection disposes its
/// unowned candidates. A failure after a child's construct starts rolls back and disposes nothing,
/// so the population stays retryable (COMP-040).
/// </summary>
public class COMP_058_RefusedProjectionCleanup_Tests
{
    private static readonly TestHub Hub = new();
    private static readonly TestDispatcher Dispatcher = new();

    private static ComponentVM<string> Leaf(string name, Action? onConstruct = null)
    {
        var builder = ComponentVM<string>.Builder().Name(name).Services(Hub, Dispatcher).Model(name);
        return (onConstruct is null ? builder : builder.OnConstruct(onConstruct)).Build();
    }

    [Fact]
    [Trait("Conformance", "COMP-058")]
    public void Refused_Projection_Disposes_The_Unowned_Candidates()
    {
        var fresh = Leaf("fresh");
        var borrowed = Leaf("borrowed");
        var owner = CompositeVM<ComponentVM<string>>.Builder()
            .Name("owner").Services(Hub, Dispatcher).Children(() => [borrowed]).Build();
        owner.Construct();
        var children = new Dictionary<string, ComponentVM<string>>
        {
            ["fresh"] = fresh,
            ["borrowed"] = borrowed,
        };
        var projection = CompositeVMOfM<string, ComponentVM<string>>.Builder()
            .Name("projection").Services(Hub, Dispatcher)
            .ChildrenModels(() => ["fresh", "borrowed", "fresh"])
            .ChildModelToChildViewModel(model => children[model])
            .Build();

        projection.Invoking(p => p.Construct())
            .Should().Throw<InvalidOperationException>().WithMessage("*duplicate child identity*");

        fresh.Status.Should().Be(ConstructionStatus.Disposed);
        borrowed.Status.Should().Be(ConstructionStatus.Constructed);
        borrowed.GetParent().Should().BeSameAs(owner);
        owner.Should().ContainSingle().Which.Should().BeSameAs(borrowed);
        projection.Should().BeEmpty();
    }

    [Fact]
    [Trait("Conformance", "COMP-058")]
    public void Parent_Cycle_Refusal_Disposes_The_Fresh_Candidate()
    {
        // The cycle is found inside the membership transaction, before any child hook.
        var fresh = Leaf("fresh");
        var children = new Dictionary<string, IComponentVM> { ["fresh"] = fresh };
        var projection = CompositeVMOfM<string, IComponentVM>.Builder()
            .Name("projection").Services(Hub, Dispatcher)
            .ChildrenModels(() => ["fresh", "self"])
            .ChildModelToChildViewModel(model => children[model])
            .Build();
        children["self"] = projection;

        projection.Invoking(p => p.Construct())
            .Should().Throw<InvalidOperationException>().WithMessage("*parent cycle*");

        fresh.Status.Should().Be(ConstructionStatus.Disposed);
        projection.Should().BeEmpty();
    }

    [Fact]
    [Trait("Conformance", "COMP-058")]
    public void Failed_Projected_Child_Construct_Disposes_Nothing_And_Stays_Retryable()
    {
        var fail = true;
        var first = Leaf("first");
        var second = Leaf("second", () =>
        {
            if (fail) throw new InvalidOperationException("boom");
        });
        var children = new Dictionary<string, ComponentVM<string>>
        {
            ["first"] = first,
            ["second"] = second,
        };
        var projection = CompositeVMOfM<string, ComponentVM<string>>.Builder()
            .Name("projection").Services(Hub, Dispatcher)
            .ChildrenModels(() => ["first", "second"])
            .ChildModelToChildViewModel(model => children[model])
            .Build();

        projection.Invoking(p => p.Construct())
            .Should().Throw<InvalidOperationException>().WithMessage("boom");

        first.Status.Should().Be(ConstructionStatus.Destructed);
        second.Status.Should().Be(ConstructionStatus.Destructed);
        projection.Should().BeEmpty();

        fail = false;
        projection.Construct();

        first.Status.Should().Be(ConstructionStatus.Constructed);
        second.Status.Should().Be(ConstructionStatus.Constructed);
        projection.Should().HaveCount(2);
    }
}
