"""Executable form of the game view layer facade, Python flavor (#2511).

The block between the docs-snippet markers is shown verbatim, dedented, in
docs/content/integration/game-view-layer.md; `make docs-check` keeps the two
equal. The puppet and the projection mirror the Rust and TypeScript recipes.
No conformance ID: this is a recipe over ComponentVMOf, not a primitive.
"""

from __future__ import annotations

from dataclasses import dataclass

from vmx import NULL_DISPATCHER, ComponentVMOf, NullMessageHub


@dataclass
class Unit:
    """The simulation's own row. The simulation never imports VMx."""

    cell: tuple[int, int]
    facing: int
    hp: int
    max_hp: int


@dataclass(frozen=True)
class UnitView:
    """Everything a view needs to draw one unit. Frozen, so it compares by value."""

    entity: int
    cell: tuple[int, int]
    facing: int
    tier: str


def project_unit(entity: int, unit: Unit) -> UnitView:
    """The one projection that every view uses."""
    third = unit.hp * 3 // unit.max_hp
    tier = "critical" if third == 0 else "damaged" if third == 1 else "intact"
    return UnitView(entity, unit.cell, unit.facing, tier)


def test_facade_publishes_only_changed_projections() -> None:
    unit = Unit(cell=(3, 4), facing=0, hp=100, max_hp=100)
    entity = 7
    redraws: list[int] = []

    # docs-snippet:start py-facade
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
    # docs-snippet:end py-facade

    for tick in range(1, 3):
        if tick == 2:
            unit.hp = 40  # the simulation step damages the unit
        # The presenter runs once per tick, after the simulation step.
        # An equal projection publishes nothing.
        facade.model = project_unit(entity, unit)
    assert redraws == [entity]
    assert facade.model.tier == "damaged"

    changes.dispose()
    facade.dispose()
