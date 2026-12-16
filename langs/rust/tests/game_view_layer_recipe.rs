//! Checked source of `docs/content/integration/game-view-layer.md`.

use std::sync::{Arc, Mutex};
use vmx::{ComponentVm, NullDispatcher, NullMessageHub, RelayCommand};

/// The simulation's own row. The simulation crate never depends on VMx.
#[derive(Clone, Copy)]
struct Unit {
    cell: (i16, i16),
    facing: u8,
    hp: u16,
    max_hp: u16,
}

#[derive(Debug, PartialEq)]
enum Order {
    Stop { entity: u32 },
}

// docs-snippet:start rust-puppet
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
// docs-snippet:end rust-puppet

#[test]
fn puppets_publish_only_changes_and_commands_queue_orders() {
    let unit = Unit {
        cell: (3, 4),
        facing: 0,
        hp: 100,
        max_hp: 100,
    };
    let mut units = [unit; 8];
    let redraws: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
    let orders: Arc<Mutex<Vec<Order>>> = Arc::new(Mutex::new(Vec::new()));
    let entity = 7;

    // docs-snippet:start rust-facade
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
    // docs-snippet:end rust-facade

    for tick in 1..=2 {
        if tick == 2 {
            units[entity as usize].hp = 40; // the simulation step damages the unit
        }
        // docs-snippet:start rust-presenter-tick
        // The presenter runs once per tick, after the simulation step.
        // An equal projection publishes nothing.
        facade.set_model(project_unit(entity, &units[entity as usize]));
        // docs-snippet:end rust-presenter-tick
    }
    assert_eq!(*redraws.lock().unwrap(), vec!(entity));
    assert_eq!(facade.model().tier, DamageTier::Damaged);

    // docs-snippet:start rust-order-command
    // A command never changes the world. It queues an order that the
    // simulation applies on its next tick.
    let queue = Arc::clone(&orders);
    let stop = RelayCommand::new(move || queue.lock().unwrap().push(Order::Stop { entity }));
    stop.execute();
    // docs-snippet:end rust-order-command
    assert_eq!(*orders.lock().unwrap(), vec!(Order::Stop { entity: 7 }));
    assert_eq!(units[entity as usize].hp, 40);

    stop.dispose();
    facade.dispose().expect("dispose");
}
