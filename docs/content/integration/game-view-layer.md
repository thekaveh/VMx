# 9.14. A Game View Layer On VMx

## 9.14.1. Who This Is For

This recipe is for a fixed-tick, deterministic game with several views of one
simulation: a map, a sidebar, a production queue and a HUD, over thousands of
entities. The simulation runs in fixed steps; the views read what it produced.
Three things are out of scope here: engine hosts (#1697), a 3D scene tree (see
[3D Scenes And Renderers](index.md#9131-3d-scenes-and-renderers)), and
render-thread snapshots (#2509).

## 9.14.2. The Puppet Contract

Four roles keep a view a puppet of the simulation:

- The **simulation** owns the game state, applies orders on its own tick, and
  never imports VMx.
- The **presenter** projects the world into puppet values once per tick.
- A **puppet** is a small `Copy` value with equality: everything one view draws
  for one entity.
- A **view** reads puppet values and view-models. It never writes the model.

Orders travel the other way: a command queues an order, and the simulation
applies it on its next tick. Each tick runs in this order:

```text
input → commands → order queue → simulation tick → presenter → store and VMs → views
```

The Rust puppet is a `Copy` struct with equality, so a tick that changes nothing
publishes nothing:

<!-- checked-snippet: langs/rust/tests/game_view_layer_recipe.rs#rust-puppet -->

```rust
/// Everything a view needs to draw one unit. `Copy + Eq`, so a tick that
/// changes nothing publishes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitView {
    pub entity: u32,
    pub cell: (i16, i16),
    pub facing: u8,
    pub tier: DamageTier,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageTier {
    Intact,
    Damaged,
    Critical,
}

/// The one projection that every view uses.
fn project_unit(entity: u32, unit: &Unit) -> UnitView {
    let tier = match u32::from(unit.hp) * 3 / u32::from(unit.max_hp) {
        0 => DamageTier::Critical,
        1 => DamageTier::Damaged,
        _ => DamageTier::Intact,
    };
    UnitView {
        entity,
        cell: unit.cell,
        facing: unit.facing,
        tier,
    }
}
```

The TypeScript puppet is an immutable interface. The presenter returns the
previous object when nothing changed:

<!-- checked-snippet: langs/typescript/tests/unit/gameViewLayerRecipe.test.ts#ts-puppet -->

```typescript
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
```

## 9.14.3. Five Rules That Keep Views Puppets

1. Art never changes the game. A duration the simulation needs is rules data,
   baked at load.
1. One projection, many views. The presenter computes the damage tier, stage
   and frame once per tick.
1. The view never writes the model.
1. Cosmetic randomness is a hash of the entity id and the tick, never the
   simulation's random generator.
1. Identity is the entity id, never the view-model id.

## 9.14.4. Three Designs And Their Cost

One study tick moves every unit, damages one in ten, and progresses 10 of 60
structures. The table gives the milliseconds at 2,000 and 10,000 units on a
4-vCPU Xeon at 2.3 GHz, at vmx `015ef1a2`, before #1608 removed each Rust
view-model's own hub subscription. After #1608, Rust design (a) on a shared hub
grows linearly, as TypeScript does. The `rts.*` cases are defined in
[Performance Methodology](../performance-methodology.md#123-cases).

| Design                                               | Rust                    | TypeScript  | Python       |
| ---------------------------------------------------- | ----------------------- | ----------- | ------------ |
| (a) one VM per entity, one shared hub                | 53 / 2,136              | 6.8 / 28    | 12.7 / 65    |
| (a) one VM per entity, inert hub and local streams   | 0.77 / 3.21             | 1.8 / 13.1  | not measured |
| (b) VMs only for 200 visible units and 20 structures | 0.065-0.65 / 0.073-0.66 | 0.56 / 0.54 | 1.3 / 2.4    |
| (c) plain store plus one change set per tick         | 0.015 / 0.070           | 0.30 / 1.28 | 0.32 / 3.4   |

Tick budgets for the three games that the study compares: OpenD2K 50 ms, OpenRA
40 ms, Warzone 2100 100 ms. Each of them entangles art and logic, and the five
rules name each cut.

## 9.14.5. The Recommended Design: A Store Plus Facades

Design (c) keeps the game data in a plain store: puppet rows indexed by entity
id, plus the ids that changed this tick, handed to every view once per tick.
VMx backs the UI itself (sidebar, production, HUD, selection) and a few entity
facades. A facade is a view-model for one entity that a panel binds; it is keyed
by the entity id and fed once per tick.

<!-- checked-snippet: langs/rust/tests/game_view_layer_recipe.rs#rust-facade -->

```rust
// A facade for the selected unit, keyed by its entity id. The inert hub
// keeps per-entity changes off the shared UI hub.
let facade = ComponentVm::with_model(
    format!("unit-{entity}"),
    project_unit(entity, &units[entity as usize]),
    NullMessageHub::hub(),
    NullDispatcher::new(),
);
facade.construct().expect("construct");
let panel = facade.clone();
let redraw = Arc::clone(&redraws);
let _changes = facade.property_changed().subscribe(move |name| {
    if name == "model" {
        redraw.lock().unwrap().push(panel.model().entity);
    }
});
```

The presenter feeds every facade once per tick, after the simulation step:

<!-- checked-snippet: langs/rust/tests/game_view_layer_recipe.rs#rust-presenter-tick -->

```rust
// The presenter runs once per tick, after the simulation step.
// An equal projection publishes nothing.
facade.set_model(project_unit(entity, &units[entity as usize]));
```

The TypeScript facade has the same shape. It returns the previous model when
nothing changed, so the presenter publishes nothing for that unit.

<!-- checked-snippet: langs/typescript/tests/unit/gameViewLayerRecipe.test.ts#ts-facade -->

```typescript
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
```

<!-- checked-snippet: langs/typescript/tests/unit/gameViewLayerRecipe.test.ts#ts-presenter-tick -->

```typescript
// The presenter runs once per tick, after the simulation step.
// The same object back means no change, so nothing is published.
facade.model = projectUnit(entity, unit, facade.model);
```

The Python facade is a `ComponentVMOf` with an inert hub. Its `property_changed`
stream names each property that changed. A frozen dataclass compares by value,
so an equal projection publishes nothing:

<!-- checked-snippet: langs/python/tests/unit/components/test_game_view_layer_recipe.py#py-facade -->

```python
# A facade for the selected unit, keyed by its entity id. The inert hub
# keeps per-entity changes off the shared UI hub.
facade: ComponentVMOf[UnitView] = (
    ComponentVMOf[UnitView]
    .builder()
    .name(f"unit-{entity}")
    .model(project_unit(entity, unit))
    .services(NullMessageHub(), NULL_DISPATCHER)
    .build()
)
facade.construct()

def redraw(name: str) -> None:
    if name == "model":
        redraws.append(facade.model.entity)

changes = facade.property_changed.subscribe(redraw)
```

The C# facade is a `ComponentVM<M>` over a `record struct`. It compares models
with `EqualityComparer<M>.Default`, so an equal projection raises no
`PropertyChanged`:

<!-- checked-snippet: langs/csharp/tests/VMx.Tests/Integration/GameViewLayerRecipeTests.cs#cs-facade -->

```csharp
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
```

The Swift facade is a `ComponentVMOf` over an `Equatable` struct. Its default
model comparison is `==`, so an equal projection publishes nothing:

<!-- checked-snippet: langs/swift/Tests/VMxTests/GameViewLayerRecipeTests.swift#swift-facade -->

```swift
// A facade for the selected unit, keyed by its entity id. The inert hub
// keeps per-entity changes off the shared UI hub.
let facade = try ComponentVMOf<UnitView>.builder()
    .name("unit-\(entity)")
    .model(GameViewLayerRecipeTests.projectUnit(entity, unit))
    .services(hub: NullMessageHub.shared, dispatcher: NullDispatcher.shared)
    .build()
try facade.construct()
let changes = facade.propertyChanged.sink { name in
    if name == "model" {
        redraws.append(facade.model.entity)
    }
}
```

## 9.14.6. Commands Push Orders

A command never changes the world. It queues an order, and the simulation
applies it on its next tick.

<!-- checked-snippet: langs/rust/tests/game_view_layer_recipe.rs#rust-order-command -->

```rust
// A command never changes the world. It queues an order that the
// simulation applies on its next tick.
let queue = Arc::clone(&orders);
let stop = RelayCommand::new(move || queue.lock().unwrap().push(Order::Stop { entity }));
stop.execute();
```

The same command in TypeScript queues its order the same way.

<!-- checked-snippet: langs/typescript/tests/unit/gameViewLayerRecipe.test.ts#ts-order-command -->

```typescript
// A command never changes the world. It queues an order that the
// simulation applies on its next tick.
const stop = RelayCommand.builder()
  .task(() => orders.push({ kind: "stop", entity }))
  .build();
stop.execute();
```

## 9.14.7. Keep Entity Changes Off The Shared Hub

Every message on a hub reaches every subscriber of that hub. Give each
per-entity facade an inert hub, or its own hub, and let panels listen on the
local property stream. Hub listeners such as `subscribe_value`, recorders and
DevTools miss a facade on an inert hub, so use one hub per entity for those.

## 9.14.8. Identity Is An Entity Id

Saves, replays and orders store entity ids. View-model ids are per process, so
they never leave the process.

## 9.14.9. Related Recipes

- [Large Entity Sets](index.md#9113-large-entity-sets): a checked store, and a buffer
  that a renderer packs from its changes (#1660)
- [Change Set](../primitives/builders-collections-tree-utilities.md) (#1658)
- [Selection Set](../primitives/builders-collections-tree-utilities.md) (#1643)
- [Windowed Activation For Large Lists](../primitives/vm-collection-contract.md#699-windowed-activation-for-large-lists) (#391)
- [3D Scenes And Renderers](index.md#9131-3d-scenes-and-renderers) (#1687)
- [Ticks And Interpolation](../primitives/state-reactive-helpers.md#65312-ticks-and-interpolation):
  when each tick runs, and how a frame draws between two ticks
