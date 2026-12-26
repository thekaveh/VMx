using VMx.Components;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Integration;

/// <summary>
/// Executable form of the game view layer facade, C# flavor (#2511). The block
/// between the docs-snippet markers is shown verbatim, dedented, in
/// docs/content/integration/game-view-layer.md; <c>make docs-check</c> keeps the
/// two equal. The puppet and the projection mirror the Rust and TypeScript
/// recipes. No conformance ID: this is a recipe over ComponentVM&lt;M&gt;.
/// </summary>
public class GameViewLayerRecipeTests
{
    /// <summary>The simulation's own row. The simulation never imports VMx.</summary>
    private sealed class Unit
    {
        public (int X, int Y) Cell { get; init; }
        public byte Facing { get; init; }
        public int Hp { get; set; }
        public int MaxHp { get; init; }
    }

    private enum DamageTier
    {
        Intact,
        Damaged,
        Critical,
    }

    /// <summary>
    /// Everything a view needs to draw one unit. A record struct, so
    /// <c>EqualityComparer</c> compares it by value and an equal projection publishes nothing.
    /// </summary>
    private readonly record struct UnitView(int Entity, (int X, int Y) Cell, byte Facing, DamageTier Tier);

    /// <summary>The one projection that every view uses.</summary>
    private static UnitView ProjectUnit(int entity, Unit unit)
    {
        var third = unit.Hp * 3 / unit.MaxHp;
        var tier = third == 0 ? DamageTier.Critical : third == 1 ? DamageTier.Damaged : DamageTier.Intact;
        return new UnitView(entity, unit.Cell, unit.Facing, tier);
    }

    [Fact]
    public void Facade_PublishesOnlyChangedProjections()
    {
        var unit = new Unit { Cell = (3, 4), Facing = 0, Hp = 100, MaxHp = 100 };
        const int entity = 7;
        var redraws = new List<int>();

        // docs-snippet:start cs-facade
        // A facade for the selected unit, keyed by its entity id. The inert hub
        // keeps per-entity changes off the shared UI hub.
        var facade = ComponentVM<UnitView>.Builder()
            .Name($"unit-{entity}")
            .Services(NullMessageHub.Instance, NullDispatcher.Instance)
            .Model(ProjectUnit(entity, unit))
            .Build();
        facade.Construct();
        facade.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == "Model")
            {
                redraws.Add(facade.Model.Entity);
            }
        };
        // docs-snippet:end cs-facade

        for (var tick = 1; tick <= 2; tick++)
        {
            if (tick == 2)
            {
                unit.Hp = 40; // the simulation step damages the unit
            }
            // The presenter runs once per tick, after the simulation step.
            facade.Model = ProjectUnit(entity, unit);
        }
        Assert.Equal(new[] { entity }, redraws);
        Assert.Equal(DamageTier.Damaged, facade.Model.Tier);

        facade.Dispose();
    }
}
