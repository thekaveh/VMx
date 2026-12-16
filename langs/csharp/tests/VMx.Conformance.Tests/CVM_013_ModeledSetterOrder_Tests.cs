using FluentAssertions;
using VMx.Components;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// CVM-013: a modeled leaf prepares the hint, commits Model and ModeledHint together,
/// then notifies. A nested assignment makes the outer call's remaining steps stale, and
/// a local-handler failure is raised after those steps (spec/05 §3, ADR-0282).
/// </summary>
public sealed class CVM_013_ModeledSetterOrder_Tests
{
    private sealed class CountVM : ComponentVMBaseOfM<int>
    {
        public CountVM(int model, Func<int, string> hinter, Action<int>? onModelChanged = null)
            : base("count", "count", model, hinter, onModelChanged, new TestHub(), new TestDispatcher(), null, null)
        {
        }

        public override ViewModelType Type => ViewModelType.Component;

        public void Assign(int value) => ModelValue = value;

        public int Current => ModelValue;
    }

    private static string Hint(int model) => $"hint:{model}";

    [Fact, Trait("Conformance", "CVM-013")]
    public void CVM_013_Model_Observer_Reads_The_New_Hint()
    {
        var vm = new CountVM(1, Hint);
        var observed = new List<(int Model, string Hint)>();
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == "Model") observed.Add((vm.Current, vm.ModeledHint));
        };

        vm.Assign(2);

        observed.Should().Equal((2, "hint:2"));
    }

    [Fact, Trait("Conformance", "CVM-013")]
    public void CVM_013_Hinter_Failure_Changes_Nothing()
    {
        var vm = new CountVM(2, m => m == 3 ? throw new InvalidOperationException("hinter") : Hint(m));

        var assign = () => vm.Assign(3);

        assign.Should().Throw<InvalidOperationException>().WithMessage("hinter");
        vm.Current.Should().Be(2);
        vm.ModeledHint.Should().Be("hint:2");
    }

    [Fact, Trait("Conformance", "CVM-013")]
    public void CVM_013_Nested_Assignment_Makes_The_Outer_Callback_Stale()
    {
        var callbacks = new List<int>();
        var vm = new CountVM(1, Hint, callbacks.Add);
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == "Model" && vm.Current == 2) vm.Assign(3);
        };

        vm.Assign(2);

        vm.Current.Should().Be(3);
        vm.ModeledHint.Should().Be("hint:3");
        callbacks.Should().ContainSingle().Which.Should().Be(3, because: "the nested assignment ran the callback for the newer model only");
    }

    [Fact, Trait("Conformance", "CVM-013")]
    public void CVM_013_Local_Handler_Failure_Is_Raised_After_The_Remaining_Steps()
    {
        var callbacks = new List<int>();
        var hints = new List<string>();
        var vm = new CountVM(1, Hint, callbacks.Add);
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == "Model") throw new InvalidOperationException("local handler");
            if (e.PropertyName == "ModeledHint") hints.Add(vm.ModeledHint);
        };

        var assign = () => vm.Assign(2);

        assign.Should().Throw<InvalidOperationException>().WithMessage("local handler");
        vm.Current.Should().Be(2);
        vm.ModeledHint.Should().Be("hint:2");
        callbacks.Should().ContainSingle().Which.Should().Be(2, because: "the remaining steps ran before the failure was raised");
        hints.Should().Equal("hint:2");
    }
}
