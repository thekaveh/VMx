using FluentAssertions;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Groups;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Composites;

/// <summary>
/// The membership index of <see cref="CompositeVM{VM}"/> and <see cref="GroupVM{VM}"/>
/// (#2503) agrees with the ordered child list after every mutation path. Each
/// step asserts through the public API: a member is refused as a duplicate, a
/// removed or transferred child is accepted again, and <c>Current</c> accepts a
/// member and refuses a non-member.
/// </summary>
public class ContainerMembershipIndexTests
{
    private static ComponentVM Child(string name) => ComponentVM.Builder()
        .Name(name)
        .Services(NullMessageHub.Instance, NullDispatcher.Instance)
        .Build();

    private static IVmCollection<ComponentVM> Container(
        string kind, Func<IEnumerable<ComponentVM>>? children = null)
    {
        var factory = children ?? (() => Array.Empty<ComponentVM>());
        return kind == "group"
            ? GroupVM<ComponentVM>.Builder()
                .Name("group")
                .Services(NullMessageHub.Instance, NullDispatcher.Instance)
                .Children(factory)
                .Build()
            : CompositeVM<ComponentVM>.Builder()
                .Name("composite")
                .Services(NullMessageHub.Instance, NullDispatcher.Instance)
                .Children(factory)
                .Build();
    }

    // Each member is a duplicate that Current accepts; each outsider is absent
    // and Current refuses it.
    private static void AssertMembership(IVmCollection<ComponentVM> list, params ComponentVM[] outsiders)
    {
        var composite = list as ICompositeVM<ComponentVM>;
        foreach (var member in list.ToArray())
        {
            var reAdd = () => list.Add(member);
            reAdd.Should().Throw<InvalidOperationException>("a member is a duplicate");
            list.Contains(member).Should().BeTrue();
            if (composite is null) continue;
            composite.Current = member;
            composite.Current.Should().BeSameAs(member);
        }
        foreach (var outsider in outsiders)
        {
            list.Contains(outsider).Should().BeFalse();
            if (composite is null) continue;
            var select = () => composite.Current = outsider;
            select.Should().Throw<InvalidOperationException>("a non-member is refused");
        }
    }

    [Theory]
    [InlineData("composite")]
    [InlineData("group")]
    public void Membership_Agrees_With_The_List_After_Every_Mutation(string kind)
    {
        var list = Container(kind);
        var a = Child("a");
        var b = Child("b");
        var c = Child("c");
        var d = Child("d");

        // Add.
        list.Add(a);
        list.Add(b);
        AssertMembership(list, c);

        // Insert at the front.
        list.Insert(0, c);
        list.Should().Equal(c, a, b);
        AssertMembership(list, d);

        // Replace: a leaves, so it is free to be added again.
        list[1] = d;
        list.Should().Equal(c, d, b);
        AssertMembership(list, a);
        list.Add(a);
        list.Should().Equal(c, d, b, a);
        AssertMembership(list);

        // Remove, and a second remove of the same child finds nothing.
        list.Remove(b).Should().BeTrue();
        list.Should().Equal(c, d, a);
        AssertMembership(list, b);
        list.Remove(b).Should().BeFalse();

        // Remove at, then add the removed child back.
        list.RemoveAt(0);
        list.Should().Equal(d, a);
        AssertMembership(list, c);
        list.Add(c);
        list.Should().Equal(d, a, c);
        AssertMembership(list);

        // Move keeps every member.
        list.Move(0, 2);
        list.Should().Equal(a, c, d);
        AssertMembership(list);

        // Transfer out: adding c to another container removes it from this one.
        var other = Container(kind);
        other.Add(c);
        list.Should().Equal(a, d);
        other.Should().Equal(c);
        AssertMembership(list, c);

        // A failed insert into the other container rolls the transfer back, so a
        // stays a member here and is still refused by the other container.
        var failedInsert = () => other.Insert(99, a);
        failedInsert.Should().Throw<ArgumentOutOfRangeException>();
        list.Should().Equal(a, d);
        other.Should().Equal(c);
        AssertMembership(list, c);
        AssertMembership(other, a);

        // Transfer back: c leaves the other container and is a member here again.
        list.Add(c);
        list.Should().Equal(a, d, c);
        other.Should().BeEmpty();
        AssertMembership(list);

        // Factory population indexes its children once the container constructs.
        var p = Child("p");
        var q = Child("q");
        var populated = Container(kind, () => new[] { p, q });
        populated.Construct();
        populated.Should().Equal(p, q);
        AssertMembership(populated, a);

        // Clear removes every member and the current selection.
        list.Clear();
        list.Should().BeEmpty();
        foreach (var former in new[] { a, c, d })
            list.Contains(former).Should().BeFalse();
        if (list is ICompositeVM<ComponentVM> cleared) cleared.Current.Should().BeNull();
        list.Add(d);
        list.Add(a);
        list.Should().Equal(d, a);
        AssertMembership(list, c);
    }
}
