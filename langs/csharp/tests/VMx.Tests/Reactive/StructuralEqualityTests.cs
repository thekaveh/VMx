using FluentAssertions;
using VMx.Reactive;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>The structural equality of the development diagnostics (R19.1, R19.8).</summary>
public class StructuralEqualityTests
{
    private static bool Same(object? a, object? b, bool atLimit = true)
    {
        var forward = StructuralEquality.Equal(a, b, atLimit);
        StructuralEquality.Equal(b, a, atLimit).Should().Be(forward);
        return forward;
    }

    private sealed class Box(object? content)
    {
        public object? Field = content;

        public object? Content { get; } = content;

        public object? this[int index] => index;

        public object WriteOnly
        {
            set => Field = value;
        }
    }

    private sealed class Node(string name)
    {
        public string Name => name;

        public Node? Parent { get; private set; }

        public List<Node> Children { get; } = [];

        public Node With(Node child)
        {
            child.Parent = this;
            Children.Add(child);
            return this;
        }
    }

    [Fact]
    public void Values_And_Null_Compare_By_Their_Equality_And_Their_Type()
    {
        Same(null, null).Should().BeTrue();
        Same("a", "a").Should().BeTrue();
        Same("a", "b").Should().BeFalse();
        Same(1, 2).Should().BeFalse();
        Same(1, 1L).Should().BeFalse("the types differ");
        Same(1, null).Should().BeFalse();
        Same(DayOfWeek.Monday, DayOfWeek.Friday).Should().BeFalse();
        Same(new DateTime(2026, 1, 1), new DateTime(2026, 1, 2)).Should().BeFalse();
        Same(TimeSpan.FromSeconds(1), TimeSpan.FromSeconds(2)).Should().BeFalse();
        Same(Guid.NewGuid(), Guid.NewGuid()).Should().BeFalse();
        Same(typeof(int), typeof(string)).Should().BeFalse();
        Same(new object(), new object()).Should().BeTrue("two objects of one type without a member are equal");
    }

    [Fact]
    public void Other_Objects_Compare_By_Their_Public_Fields_And_Properties()
    {
        Same(new Box("a"), new Box("a")).Should().BeTrue();
        Same(new Box("a"), new Box("b")).Should().BeFalse();
        Same(new Box("a") { Field = "x" }, new Box("a")).Should().BeFalse();
        Same(new Box(new Box(1)), new Box(new Box(2))).Should().BeFalse();
        Same(new Box("a"), new object()).Should().BeFalse();
    }

    [Fact]
    public void Lists_And_Dictionaries_Compare_By_Their_Items()
    {
        Same(new List<int> { 1, 2 }, new List<int> { 1, 2 }).Should().BeTrue();
        Same(new List<int> { 1, 2 }, new List<int> { 1 }).Should().BeFalse();
        Same(new List<int> { 1, 2 }, new List<int> { 2, 1 }).Should().BeFalse();
        Same(new List<int> { 1 }, new Queue<int>([1])).Should().BeFalse("the types differ");
        Same(new Dictionary<string, Box> { ["a"] = new(1), ["b"] = new(2) },
            new Dictionary<string, Box> { ["b"] = new(2), ["a"] = new(1) }).Should().BeTrue();
        Same(new Dictionary<string, Box> { ["a"] = new(1) }, new Dictionary<string, Box> { ["a"] = new(2) }).Should().BeFalse();
        Same(new Dictionary<string, Box> { ["a"] = new(1) }, new Dictionary<string, Box> { ["b"] = new(1) }).Should().BeFalse();
        Same(new Dictionary<string, int> { ["a"] = 1 }, new Dictionary<string, int> { ["a"] = 1, ["b"] = 1 }).Should().BeFalse();
    }

    [Fact]
    public void Delegates_Compare_By_Their_Method_And_Their_Captured_Values()
    {
        static Func<int> Capturing(int value) => () => value;
        static Func<int> Other(int value) => () => value + 1;
        Same(Capturing(1), Capturing(1)).Should().BeTrue();
        Same(Capturing(1), Capturing(2)).Should().BeFalse();
        Same(Capturing(1), Other(1)).Should().BeFalse();
    }

    [Fact]
    public void A_Graph_With_Back_References_Ends()
    {
        static Node Tree(string leaf) => new Node("root").With(new Node("a").With(new Node(leaf)));
        Same(Tree("x"), Tree("x")).Should().BeTrue();
        Same(Tree("x"), Tree("y")).Should().BeFalse();
    }

    [Theory]
    [InlineData(31, false)]
    [InlineData(32, true)]
    public void A_Pair_At_Depth_32_Takes_The_Given_Result(int depth, bool undecided)
    {
        static object Chain(int length, object end)
        {
            var chain = end;
            for (var i = 0; i < length; i++) chain = new[] { chain };
            return chain;
        }
        object a = Chain(depth, new Box("a")), b = Chain(depth, new Box("b"));
        Same(a, b, atLimit: true).Should().Be(undecided);
        Same(a, b, atLimit: false).Should().BeFalse();
        Same(Chain(40, "a"), Chain(40, "b"), atLimit: true).Should().BeTrue();
        Same(Chain(40, "a"), Chain(40, "a"), atLimit: false).Should().BeFalse();
    }
}
