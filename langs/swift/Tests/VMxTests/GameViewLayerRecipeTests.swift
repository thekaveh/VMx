//
// GameViewLayerRecipeTests — the game view layer facade, Swift flavor (#2511).
//
// The swift-facade region is shown verbatim, dedented, in
// docs/content/integration/game-view-layer.md; `make docs-check` keeps the two
// equal. The puppet and the projection mirror the Rust and TypeScript recipes.
// No conformance-ID markers (integration recipe).
//
import Combine
import VMx
import XCTest

final class GameViewLayerRecipeTests: XCTestCase {
    /// The simulation's own row. The simulation never imports VMx.
    struct Unit {
        var cell: Cell
        var facing: Int
        var hp: Int
        let maxHp: Int
    }

    struct Cell: Equatable {
        let x: Int
        let y: Int
    }

    enum DamageTier: Equatable {
        case intact
        case damaged
        case critical
    }

    /// Everything a view needs to draw one unit. Equatable, so an equal projection publishes nothing.
    struct UnitView: Equatable {
        let entity: Int
        let cell: Cell
        let facing: Int
        let tier: DamageTier
    }

    /// The one projection that every view uses.
    static func projectUnit(_ entity: Int, _ unit: Unit) -> UnitView {
        let third = unit.hp * 3 / unit.maxHp
        let tier: DamageTier = third == 0 ? .critical : third == 1 ? .damaged : .intact
        return UnitView(entity: entity, cell: unit.cell, facing: unit.facing, tier: tier)
    }

    func testFacadePublishesOnlyChangedProjections() throws {
        var unit = Unit(cell: Cell(x: 3, y: 4), facing: 0, hp: 100, maxHp: 100)
        let entity = 7
        var redraws: [Int] = []

        // docs-snippet:start swift-facade
        // A facade for the selected unit, keyed by its entity id. The inert hub
        // keeps per-entity changes off the shared UI hub.
        let facade = try ComponentVMOf<UnitView>.builder()
            .name("unit-\(entity)")
            .model(GameViewLayerRecipeTests.projectUnit(entity, unit))
            .services(hub: NullMessageHub.shared, dispatcher: ImmediateDispatcher.shared)
            .build()
        try facade.construct()
        let changes = facade.propertyChanged.sink { name in
            if name == "model" {
                redraws.append(facade.model.entity)
            }
        }
        // docs-snippet:end swift-facade

        for tick in 1...2 {
            if tick == 2 {
                unit.hp = 40  // the simulation step damages the unit
            }
            // The presenter runs once per tick, after the simulation step.
            facade.model = GameViewLayerRecipeTests.projectUnit(entity, unit)
        }
        XCTAssertEqual(redraws, [entity])
        XCTAssertEqual(facade.model.tier, .damaged)

        changes.cancel()
        facade.dispose()
    }
}
