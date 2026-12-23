using FluentAssertions;
using VMx.Capabilities;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>Two tests of the prototype's <c>fix-r2.test.ts</c>: a publication commits before it delivers (R15.2).</summary>
[Collection("Reactive")]
public sealed class Phase3bFixR2PortTests : NativeTrackingTests
{
    [Fact]
    public void Observers_Of_A_Hand_Notifying_View_Model_Read_A_Computed_Over_It_Fresh()
    {
        // R15.2, R15.3 (fix-r2 L300), on the hub and on the local surface.
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        Watch<int>? reactive = null;
        var seen = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (ReferenceEquals(message.SenderObject, legacy)) seen.Add($"hub {reactive!.Value}");
        });
        legacy.PropertyChanged += (_, _) => seen.Add($"local {reactive!.Value}");
        reactive = new Watch<int>(hub, () => ReactiveGraph.Read(legacy, nameof(legacy.Count), () => legacy.Count) * 2);

        legacy.Bump();
        legacy.BumpLocally();
        seen.Should().Equal("hub 2", "local 2", "local 4");
    }

    [Fact]
    public void An_Expansion_Change_Commits_Before_Its_Stream_Delivers()
    {
        // R15.2 (fix-r2 L369).
        var expansion = new ExpandableState();
        Watch<bool>? item = null;
        var seen = new List<bool>();
        expansion.IsExpandedChanged.Subscribe(_ => seen.Add(item!.Value));
        item = new Watch<bool>(new MessageHub(),
            () => ReactiveGraph.Read(expansion, nameof(expansion.IsExpanded), () => expansion.IsExpanded));

        expansion.Expand();
        expansion.Collapse();
        seen.Should().Equal(true, false);
    }
}
