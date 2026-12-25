using FluentAssertions;
using VMx.Capabilities;
using VMx.Commands;
using VMx.Components;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The five tests of the prototype's <c>interop.test.ts</c>: two on message
/// order (R15.2) and three on <c>Read</c> (R15.3, R15.4), without the
/// <c>explain</c> assertion, which is diagnostics (#2169).
/// </summary>
[Collection("Reactive")]
public sealed class InteropPortTests : NativeTrackingTests
{
    /// <summary>A modeled view-model with computeds over its model and its status.</summary>
    private sealed class DocVM : ComponentVMBaseOfM<string>
    {
        private readonly Computed<string> _upper;
        private readonly Computed<bool> _ready;

        internal DocVM(IMessageHub hub) : base("doc", "draft", hub, new TestDispatcher(), modeledHinter: model => model)
        {
            _upper = Computed(nameof(Upper), () => ModelValue.ToUpperInvariant());
            _ready = Computed(nameof(Ready), () => IsConstructed);
        }

        public override ViewModelType Type => ViewModelType.Component;

        public string Model
        {
            get => ModelValue;
            set => ModelValue = value;
        }

        public string Upper => _upper.Value;

        public bool Ready => _ready.Value;
    }

    [Fact]
    public void A_Model_Assignment_Announces_Model_And_ModeledHint_Then_The_Dependents()
    {
        // R15.2 (interop L27).
        var hub = new MessageHub();
        var doc = new DocVM(hub);
        ReactiveGraph.Activate(doc);
        var log = hub.Log();

        doc.Model = "final";
        log.Should().Equal("doc.Model", "doc.ModeledHint", "doc.Upper");
        doc.Upper.Should().Be("FINAL");
    }

    [Fact]
    public void A_Status_Transition_Publishes_Its_Status_Message_Before_A_Dependent_Computed()
    {
        // R15.2 (interop L38).
        var hub = new MessageHub();
        var doc = new DocVM(hub);
        ReactiveGraph.Activate(doc);
        var log = hub.Log();

        doc.Construct();
        log.Should().Equal("doc:Constructing", "doc:Constructed", "doc.Ready");
    }

    [Fact]
    public void A_Computed_Follows_A_Hand_Notifying_View_Model_Through_Read()
    {
        // R15.3, R15.4 (interop L60).
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        var reactive = new Watch<int>(hub, () => ReactiveGraph.Read(legacy, nameof(legacy.Count), () => legacy.Count) * 2, "reactive");
        var log = hub.Log();

        legacy.Bump();
        log.Should().Equal("legacy.Count", "reactive.Value");
        reactive.Value.Should().Be(2);
    }

    [Fact]
    public void Once_The_Source_Registers_The_Name_The_Same_Call_Tracks_The_Node()
    {
        // R15.4 (interop L80).
        var hub = new MessageHub();
        var migrated = new SourceVM(hub, "migrated", initial: 0);
        var reactive = new Watch<int>(hub, () => ReactiveGraph.Read(migrated, nameof(migrated.N), () => migrated.N) * 2, "reactive");
        reactive.Sources().Should().Equal("State N");
        var log = hub.Log();

        migrated.N = 4;
        log.Should().Equal("migrated.N", "reactive.Value");
    }

    [Fact]
    public async Task Read_Follows_The_Nodes_Of_The_Library_Helpers_And_Rejects_A_Plain_Object()
    {
        // R15.3 (interop L110).
        var hub = new MessageHub();
        var expansion = new ExpandableState();
        var command = AsyncRelayCommand.Builder().Task(_ => Task.CompletedTask).Build();
        _ = new Watch<bool>(hub, () => ReactiveGraph.Read(expansion, nameof(expansion.IsExpanded), () => expansion.IsExpanded), "open");
        _ = new Watch<bool>(hub, () => ReactiveGraph.Read(command, nameof(command.IsExecuting), () => command.IsExecuting), "busy");
        var log = hub.Log();

        expansion.Expand();
        await command.ExecuteAsync();
        log.Should().Equal("open.Value", "busy.Value", "busy.Value");
        FluentActions.Invoking(() => ReactiveGraph.Read(new { Topic = "t1" }, "Topic", () => "t1"))
            .Should().Throw<ArgumentException>().WithParameterName("source");
    }
}
