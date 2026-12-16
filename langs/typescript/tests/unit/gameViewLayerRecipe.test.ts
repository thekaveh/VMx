/** Checked source of docs/content/integration/game-view-layer.md. */
import { describe, expect, it } from "vitest";
import { ComponentVMOf, NullDispatcher, NullMessageHub, RelayCommand } from "../../src/index.js";

/** The simulation's own row. */
interface Unit {
  cell: [number, number];
  facing: number;
  hp: number;
  maxHp: number;
}

// docs-snippet:start ts-puppet
/** Everything a view needs to draw one unit. Never mutated. */
interface UnitView {
  readonly entity: number;
  readonly cell: readonly [number, number];
  readonly facing: number;
  readonly tier: DamageTier;
}

type DamageTier = "intact" | "damaged" | "critical";

/**
 * The one projection that every view uses. `ComponentVMOf` compares models
 * with `===`, so an unchanged unit must return the previous object.
 */
function projectUnit(entity: number, unit: Unit, previous?: UnitView): UnitView {
  const third = Math.floor((unit.hp * 3) / unit.maxHp);
  const tier: DamageTier = third === 0 ? "critical" : third === 1 ? "damaged" : "intact";
  if (
    previous !== undefined &&
    previous.cell[0] === unit.cell[0] &&
    previous.cell[1] === unit.cell[1] &&
    previous.facing === unit.facing &&
    previous.tier === tier
  ) {
    return previous;
  }
  return { entity, cell: [unit.cell[0], unit.cell[1]], facing: unit.facing, tier };
}
// docs-snippet:end ts-puppet

describe("game view layer recipe", () => {
  it("publishes only changed projections and queues orders", () => {
    const unit: Unit = { cell: [3, 4], facing: 0, hp: 100, maxHp: 100 };
    const redraws: number[] = [];
    const orders: { kind: "stop"; entity: number }[] = [];
    const entity = 7;

    // docs-snippet:start ts-facade
    // A facade for the selected unit, keyed by its entity id. It sends
    // nothing to a hub; the panel listens on its local stream.
    const facade = ComponentVMOf.create<UnitView>({
      name: `unit-${entity}`,
      hub: NullMessageHub.INSTANCE,
      dispatcher: NullDispatcher.INSTANCE,
      model: projectUnit(entity, unit),
    });
    facade.construct();
    const changes = facade.propertyChanged.subscribe((name) => {
      if (name === "model") redraws.push(facade.model.entity);
    });
    // docs-snippet:end ts-facade

    for (let tick = 1; tick <= 2; tick += 1) {
      if (tick === 2) unit.hp = 40; // the simulation step damages the unit
      // docs-snippet:start ts-presenter-tick
      // The presenter runs once per tick, after the simulation step.
      // The same object back means no change, so nothing is published.
      facade.model = projectUnit(entity, unit, facade.model);
      // docs-snippet:end ts-presenter-tick
    }
    expect(redraws).toEqual([entity]);
    expect(facade.model.tier).toBe("damaged");

    // docs-snippet:start ts-order-command
    // A command never changes the world. It queues an order that the
    // simulation applies on its next tick.
    const stop = RelayCommand.builder()
      .task(() => orders.push({ kind: "stop", entity }))
      .build();
    stop.execute();
    // docs-snippet:end ts-order-command
    expect(orders).toEqual([{ kind: "stop", entity: 7 }]);
    expect(unit.hp).toBe(40);

    changes.unsubscribe();
    stop.dispose();
    facade.dispose();
  });
});
