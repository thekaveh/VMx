using System.Collections;
using FluentAssertions;
using VMx.Capabilities;
using VMx.Components;
using VMx.Lifecycle;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests for expand / collapse, EXP-001..011.
/// See spec/05-component-vm.md, spec/13-tree-utilities.md, ADR-0015, ADR-0159.
/// </summary>
public class ExpandCollapseConformanceTests
{
    // ── EXP-001 ─────────────────────────────────────────────────────────────

    /// <summary>EXP-001: ExpandableState defaults to collapsed.</summary>
    [Fact, Trait("Conformance", "EXP-001")]
    public void EXP_001_Defaults_To_Collapsed()
    {
        using var e = new ExpandableState();
        e.IsExpanded.Should().BeFalse();
        e.CanExpand().Should().BeTrue();
        e.CanCollapse().Should().BeFalse();
    }

    // ── EXP-002 ─────────────────────────────────────────────────────────────

    /// <summary>EXP-002: Expand flips state, emits change once.</summary>
    [Fact, Trait("Conformance", "EXP-002")]
    public void EXP_002_Expand_Flips_And_Emits()
    {
        using var e = new ExpandableState();
        var observed = new List<bool>();
        using var sub = e.IsExpandedChanged.Subscribe(observed.Add);
        e.Expand();
        e.IsExpanded.Should().BeTrue();
        observed.Should().Equal(true);
        e.Expand(); // no-op
        observed.Should().Equal(true);
    }

    // ── EXP-003 ─────────────────────────────────────────────────────────────

    /// <summary>EXP-003: Collapse flips state back.</summary>
    [Fact, Trait("Conformance", "EXP-003")]
    public void EXP_003_Collapse_Flips_Back()
    {
        using var e = new ExpandableState(initiallyExpanded: true);
        var observed = new List<bool>();
        using var sub = e.IsExpandedChanged.Subscribe(observed.Add);
        e.Collapse();
        e.IsExpanded.Should().BeFalse();
        observed.Should().Equal(false);
    }

    // ── EXP-004 ─────────────────────────────────────────────────────────────

    /// <summary>EXP-004: ToggleExpansion alternates state.</summary>
    [Fact, Trait("Conformance", "EXP-004")]
    public void EXP_004_Toggle_Alternates()
    {
        using var e = new ExpandableState();
        e.ToggleExpansion();
        e.ToggleExpansion();
        e.IsExpanded.Should().BeFalse();
        e.ToggleExpansion();
        e.IsExpanded.Should().BeTrue();
    }

    // ── EXP-005 ─────────────────────────────────────────────────────────────

    /// <summary>EXP-005: walk_expanded skips descendants of collapsed nodes.</summary>
    [Fact, Trait("Conformance", "EXP-005")]
    public void EXP_005_WalkExpanded_Skips_Collapsed()
    {
        var a = new FakeLeaf("a");
        var b1 = new FakeLeaf("b1");
        var b2 = new FakeLeaf("b2");
        var bCollapsed = new ExpandableComposite("b", new[] { b1, b2 }, expanded: false);
        var root = new ExpandableComposite("root", new IComponentVM[] { a, bCollapsed }, expanded: true);

        var visited = VMx.Tree.Tree.WalkExpanded(root).ToList();
        visited.Should().Equal((IComponentVM)root, a, bCollapsed);
    }

    // ── EXP-006 ─────────────────────────────────────────────────────────────

    /// <summary>EXP-006: command predicates track the can* checks and re-fire on each change.</summary>
    [Fact, Trait("Conformance", "EXP-006")]
    public void EXP_006_CommandPredicates_Track_CanChecks_And_Refire()
    {
        var state = new ExpandableState();
        var expand = state.ExpandCommand;
        var collapse = state.CollapseCommand;
        var toggle = state.ToggleExpansionCommand;
        var counts = new int[3];
        expand.CanExecuteChanged += (_, _) => counts[0]++;
        collapse.CanExecuteChanged += (_, _) => counts[1]++;
        toggle.CanExecuteChanged += (_, _) => counts[2]++;

        expand.CanExecute(null).Should().BeTrue();
        collapse.CanExecute(null).Should().BeFalse();
        toggle.CanExecute(null).Should().BeTrue();

        state.Expand();
        counts.Should().Equal(1, 1, 1);
        expand.CanExecute(null).Should().BeFalse();
        collapse.CanExecute(null).Should().BeTrue();
        toggle.CanExecute(null).Should().BeTrue();

        // A no-op verb is not an expansion change.
        state.Expand();
        counts.Should().Equal(1, 1, 1);

        state.Collapse();
        counts.Should().Equal(2, 2, 2);
        expand.CanExecute(null).Should().BeTrue();
        collapse.CanExecute(null).Should().BeFalse();

        state.ExpandCommand.Should().BeSameAs(expand);
        state.CollapseCommand.Should().BeSameAs(collapse);
        state.ToggleExpansionCommand.Should().BeSameAs(toggle);
    }

    // ── EXP-007 ─────────────────────────────────────────────────────────────

    /// <summary>EXP-007: executing each command performs its verb.</summary>
    [Fact, Trait("Conformance", "EXP-007")]
    public void EXP_007_Executing_Each_Command_Performs_Its_Verb()
    {
        var state = new ExpandableState();
        var observed = new List<bool>();
        using var sub = state.IsExpandedChanged.Subscribe(observed.Add);

        state.ExpandCommand.Execute(null);
        state.IsExpanded.Should().BeTrue();
        // The predicate is false while expanded, so a second execute is a no-op.
        state.ExpandCommand.Execute(null);
        observed.Should().Equal(true);

        state.CollapseCommand.Execute(null);
        state.IsExpanded.Should().BeFalse();
        state.CollapseCommand.Execute(null);
        observed.Should().Equal(true, false);

        state.ToggleExpansionCommand.Execute(null);
        state.IsExpanded.Should().BeTrue();
        state.ToggleExpansionCommand.Execute(null);
        state.IsExpanded.Should().BeFalse();
        observed.Should().Equal(true, false, true, false);
    }

    // ── EXP-008 ─────────────────────────────────────────────────────────────

    /// <summary>EXP-008: helper dispose makes its commands inert.</summary>
    [Fact, Trait("Conformance", "EXP-008")]
    public void EXP_008_Helper_Dispose_Makes_Commands_Inert()
    {
        var state = new ExpandableState();
        var commands = new[] { state.ExpandCommand, state.CollapseCommand, state.ToggleExpansionCommand };
        var observed = new List<bool>();
        using var sub = state.IsExpandedChanged.Subscribe(observed.Add);

        state.Dispose();

        foreach (var command in commands)
        {
            command.CanExecute(null).Should().BeFalse();
            command.Execute(null);
        }
        state.IsExpanded.Should().BeFalse();
        observed.Should().BeEmpty();

        // A command first read after disposal is inert as well.
        var late = new ExpandableState();
        late.Dispose();
        foreach (var command in new[] { late.ExpandCommand, late.CollapseCommand, late.ToggleExpansionCommand })
        {
            command.CanExecute(null).Should().BeFalse();
            command.Execute(null);
        }
        late.IsExpanded.Should().BeFalse();
        late.ExpandCommand.Should().BeSameAs(late.ExpandCommand);
    }

    // ── fixtures ────────────────────────────────────────────────────────────

    /// <summary>EXP-009: a failing change subscriber does not stop the expansion command triggers.</summary>
    [Fact, Trait("Conformance", "EXP-009")]
    public void EXP_009_Failing_Change_Subscriber_Does_Not_Stop_The_Triggers()
    {
        using var state = new ExpandableState();
        using var bad = state.IsExpandedChanged.Subscribe(_ => throw new InvalidOperationException("consumer fails"));
        var late = new List<bool>();
        using var lateSub = state.IsExpandedChanged.Subscribe(late.Add);
        var signals = 0;
        state.ExpandCommand.CanExecuteChanged += (_, _) => signals++;
        state.Expand();
        state.IsExpanded.Should().BeTrue();
        signals.Should().Be(1);
        state.Collapse();
        state.IsExpanded.Should().BeFalse();
        signals.Should().Be(2);
        late.Should().Equal(true, false);
    }

    // ── EXP-010 ─────────────────────────────────────────────────────────────

    /// <summary>
    /// EXP-010: SetExpanded sets the expansion to a given value. A call with the
    /// current value emits nothing and re-evaluates no command; a call after dispose does nothing.
    /// </summary>
    [Fact, Trait("Conformance", "EXP-010")]
    public void EXP_010_SetExpanded_Sets_The_Value_And_Ignores_No_Op_And_Disposed_Calls()
    {
        var state = new ExpandableState();
        var observed = new List<bool>();
        using var sub = state.IsExpandedChanged.Subscribe(observed.Add);
        var signals = 0;
        state.ExpandCommand.CanExecuteChanged += (_, _) => signals++;

        state.SetExpanded(true);
        state.IsExpanded.Should().BeTrue();
        observed.Should().Equal(true);
        signals.Should().Be(1);

        state.SetExpanded(true); // no-op: the current value
        observed.Should().Equal(true);
        signals.Should().Be(1);

        state.SetExpanded(false);
        state.IsExpanded.Should().BeFalse();
        observed.Should().Equal(true, false);
        signals.Should().Be(2);

        state.SetExpanded(false); // no-op: the current value
        observed.Should().Equal(true, false);
        signals.Should().Be(2);

        state.Dispose();
        state.SetExpanded(true);
        state.IsExpanded.Should().BeFalse();
        observed.Should().Equal(true, false);
    }

    // ── EXP-011 ─────────────────────────────────────────────────────────────

    /// <summary>EXP-011: a change that a subscriber makes waits until every subscriber has the first value.</summary>
    [Fact, Trait("Conformance", "EXP-011")]
    public void EXP_011_A_Nested_Change_Is_Delivered_After_The_First_One()
    {
        using var state = new ExpandableState();
        var first = new List<bool>();
        var second = new List<bool>();
        var stateInside = new List<bool>();
        var falseSeenInside = 0;
        using var following = state.IsExpandedChanged.Subscribe(expanded =>
        {
            first.Add(expanded);
            if (!expanded) return;
            state.Collapse();
            // The state changes at once; only the delivery waits.
            stateInside.Add(state.IsExpanded);
            falseSeenInside = first.Concat(second).Count(value => !value);
        });
        using var recording = state.IsExpandedChanged.Subscribe(second.Add);

        state.Expand();

        first.Should().Equal(true, false);
        second.Should().Equal(true, false);
        stateInside.Should().Equal(false);
        falseSeenInside.Should().Be(0);
        state.IsExpanded.Should().BeFalse();
    }

    private sealed class FakeLeaf(string name) : FakeVm
    {
        public override string Name => name;
    }

    private sealed class ExpandableComposite(string name, IEnumerable<IComponentVM> children, bool expanded)
        : FakeVm, IEnumerable<IComponentVM>, IExpandable
    {
        public override string Name => name;
        private readonly IComponentVM[] _children = children.ToArray();
        public bool IsExpanded { get; private set; } = expanded;
        public bool CanExpand() => !IsExpanded;
        public void Expand() => IsExpanded = true;
        public IEnumerator<IComponentVM> GetEnumerator() => ((IEnumerable<IComponentVM>)_children).GetEnumerator();
        IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();
    }

    // Minimal IComponentVM stub for tree-walk tests (avoids the full ComponentVMBase wiring).
    private abstract class FakeVm : IComponentVM
    {
        public abstract string Name { get; }
        public string Hint => "";
        public ViewModelType Type => ViewModelType.Component;
        public bool IsCurrent => false;
        public bool IsConstructed => true;
        public ConstructionStatus Status => ConstructionStatus.Constructed;
        public VMx.Services.IMessageHub Hub => VMx.Services.NullMessageHub.Instance;
        public System.Windows.Input.ICommand SelectCommand => null!;
        public System.Windows.Input.ICommand DeselectCommand => null!;
        public System.Windows.Input.ICommand SelectNextCommand => null!;
        public System.Windows.Input.ICommand SelectPreviousCommand => null!;
        public System.Windows.Input.ICommand ReconstructCommand => null!;
        public bool CanConstruct() => false;
        public void Construct() { }
        public Task ConstructAsync() => Task.CompletedTask;
        public bool CanDestruct() => false;
        public void Destruct() { }
        public Task DestructAsync() => Task.CompletedTask;
        public bool CanReconstruct() => false;
        public void Reconstruct() { }
        public Task ReconstructAsync() => Task.CompletedTask;
        public bool CanSelect() => false;
        public void Select() { }
        public bool CanDeselect() => false;
        public void Deselect() { }
        public void Dispose() { }
        public event System.ComponentModel.PropertyChangedEventHandler? PropertyChanged
        {
            add { }
            remove { }
        }
    }

    // ----- Dispose path — not a conformance ID, but a regression guard for
    // the _disposed idempotence guard and the Subject completion in
    // ExpandableState.Dispose(). Mirrors the Python tests in
    // tests/conformance/test_expand_collapse.py.
    [Fact]
    public void ExpandableState_Dispose_IsIdempotent()
    {
        var state = new ExpandableState(initiallyExpanded: true);
        state.Dispose();
        Action act = () => state.Dispose();
        act.Should().NotThrow();
    }

    [Fact]
    public void ExpandableState_Dispose_CompletesChangeObservable()
    {
        var state = new ExpandableState(initiallyExpanded: false);
        var completed = false;
        using var sub = state.IsExpandedChanged.Subscribe(_ => { }, () => completed = true);
        state.Dispose();
        completed.Should().BeTrue();
    }

    [Fact]
    public void ExpandableState_Dispose_MakesLaterMutationsInert()
    {
        var state = new ExpandableState(initiallyExpanded: false);
        state.Dispose();

        state.Expand();
        state.Collapse();
        state.ToggleExpansion();

        state.IsExpanded.Should().BeFalse();
    }
}
