using FluentAssertions;
using VMx.Services;
using VMx.State;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>Case OR1b of the prototype's <c>attack-r2-ordering.test.ts</c>, with <c>WhenPropertyChanged</c>.</summary>
[Collection("Reactive")]
public sealed class Phase3bOrderingPortTests : NativeTrackingTests
{
    [Fact]
    public async Task OR1b_An_Observer_Of_A_Resource_State_Through_WhenPropertyChanged_Reads_The_Owners_Computed_Fresh()
    {
        // R15.2, R4.2 (f) (attack-r2-ordering L72).
        var hub = new MessageHub();
        var query = new AsyncResourceVM<string>("query", _ => Task.FromResult("data"), hub, new TestDispatcher());
        var item = new Watch<string>(hub, () => $"{query.State.Status}", "item");
        var seen = new List<string>();
        hub.WhenPropertyChanged(query, nameof(query.State))
            .Subscribe(_ => seen.Add($"State={query.State.Status} StatusText={item.Value}"));

        item.Construct();
        await query.LoadAsync();
        seen.Should().Equal("State=Loading StatusText=Loading", "State=Ready StatusText=Ready");
    }
}
