"""One option vocabulary for constructors, create() and builders (ADR-0325, #1593)."""

from __future__ import annotations

import warnings
from collections.abc import Callable, Iterable, Iterator
from typing import Any

import pytest

from vmx import aggregates
from vmx.aggregates import AggregateVM2Builder
from vmx.components import ComponentVM, ComponentVMOf
from vmx.composites import CompositeVM, CompositeVMOf
from vmx.groups import GroupVM, GroupVMBuilder
from vmx.services import MessageHub, RxDispatcher

Services = dict[str, Any]


def _services() -> Services:
    return {"hub": MessageHub(), "dispatcher": RxDispatcher.immediate()}


def _leaf(name: str, s: Services) -> Callable[[], ComponentVM]:
    return lambda: ComponentVM(name=name, **s)


def _aggregate(arity: int) -> Any:
    return getattr(aggregates, f"AggregateVM{arity}")


@pytest.fixture
def no_deprecation() -> Iterator[None]:
    with warnings.catch_warnings():
        warnings.simplefilter("error", DeprecationWarning)
        yield


def test_component_vm_of_paths_use_model(no_deprecation: None) -> None:
    s = _services()
    built = [
        ComponentVMOf(name="c", model=7, **s),
        ComponentVMOf.create(name="c", model=7, **s),
        ComponentVMOf[int].builder().name("c").model(7).services(s["hub"], s["dispatcher"]).build(),
    ]
    assert [vm.model for vm in built] == [7, 7, 7]


def test_composite_vm_paths_use_children_and_current(no_deprecation: None) -> None:
    s = _services()

    def children() -> list[ComponentVM]:
        return [ComponentVM(name="a", **s), ComponentVM(name="b", **s)]

    def pick(xs: Iterable[ComponentVM]) -> ComponentVM | None:
        return list(xs)[-1]

    built: list[CompositeVM[ComponentVM]] = [
        CompositeVM(name="c", children=children, current=pick, **s),
        CompositeVM.create(name="c", children=children, current=pick, **s),
        CompositeVM[ComponentVM]
        .builder()
        .name("c")
        .children(children)
        .current(pick)
        .services(s["hub"], s["dispatcher"])
        .build(),
    ]
    for vm in built:
        vm.construct()
        assert [child.name for child in vm] == ["a", "b"]
        assert vm.current is not None
        assert vm.current.name == "b"


def test_composite_vm_of_constructor_uses_builder_names(no_deprecation: None) -> None:
    s = _services()

    def to_vm(model: str) -> ComponentVM:
        return ComponentVM(name=model, **s)

    def pick(xs: Iterable[ComponentVM]) -> ComponentVM | None:
        return next(iter(xs), None)

    vm: CompositeVMOf[str, ComponentVM] = CompositeVMOf(
        name="c",
        children_models=lambda: ["x", "y"],
        child_model_to_child_view_model=to_vm,
        current=pick,
        **s,
    )
    vm.construct()
    assert [child.name for child in vm] == ["x", "y"]
    assert vm.current is not None
    assert vm.current.name == "x"


def test_group_vm_paths_use_children(no_deprecation: None) -> None:
    s = _services()
    children = _leaf("a", s)
    built: list[GroupVM[ComponentVM]] = [
        GroupVM(name="g", children=lambda: [children()], **s),
        GroupVM.create(name="g", children=lambda: [children()], **s),
        GroupVMBuilder[ComponentVM]()
        .name("g")
        .children(lambda: [children()])
        .services(s["hub"], s["dispatcher"])
        .build(),
    ]
    for vm in built:
        vm.construct()
        assert [child.name for child in vm] == ["a"]


@pytest.mark.parametrize("arity", range(1, 7))
def test_aggregate_constructor_uses_component_slots(arity: int, no_deprecation: None) -> None:
    s = _services()
    slots = {f"component_{i}": _leaf(f"m{i}", s) for i in range(1, arity + 1)}
    vm = _aggregate(arity)(name="agg", **slots, **s)
    vm.construct()
    names = [getattr(vm, f"component_{i}").name for i in range(1, arity + 1)]
    assert names == [f"m{i}" for i in range(1, arity + 1)]


def test_aggregate_builder_matches_constructor(no_deprecation: None) -> None:
    s = _services()
    vm = (
        AggregateVM2Builder[ComponentVM, ComponentVM]()
        .name("agg")
        .component_1(_leaf("m1", s))
        .component_2(_leaf("m2", s))
        .services(s["hub"], s["dispatcher"])
        .build()
    )
    vm.construct()
    assert vm.component_1 is not None
    assert vm.component_2 is not None
    assert [vm.component_1.name, vm.component_2.name] == ["m1", "m2"]


@pytest.mark.parametrize("container", [CompositeVM, GroupVM])
def test_constructor_without_children_builds_an_empty_container(
    container: Any, no_deprecation: None
) -> None:
    vm = container(name="empty", **_services())
    vm.construct()
    assert len(vm) == 0


def _to_vm(model: str) -> ComponentVM:
    return ComponentVM(name=model, **_services())


def _old_aggregate_call(arity: int) -> Callable[[Services], object]:
    def call(s: Services) -> object:
        slots = {f"factory{i}": _leaf("m", s) for i in range(1, arity + 1)}
        return _aggregate(arity)(name="agg", **slots, **s)

    return call


OLD_KEYWORD_CALLS: list[tuple[str, Callable[[Services], object]]] = [
    ("initial_model", lambda s: ComponentVMOf(name="c", initial_model=1, **s)),
    ("children_factory", lambda s: CompositeVM(name="c", children_factory=list, **s)),
    ("current_selector", lambda s: CompositeVM(name="c", current_selector=lambda xs: None, **s)),
    (
        "child_model_to_child_vm",
        lambda s: CompositeVMOf(
            name="c", children_models=list, child_model_to_child_vm=_to_vm, **s
        ),
    ),
    ("children_factory", lambda s: GroupVM(name="g", children_factory=list, **s)),
    *(("factory1", _old_aggregate_call(arity)) for arity in range(1, 7)),
]


@pytest.mark.parametrize(("old", "call"), OLD_KEYWORD_CALLS)
def test_old_keyword_still_works_and_warns(old: str, call: Callable[[Services], object]) -> None:
    with pytest.warns(DeprecationWarning, match=f"'{old}' is deprecated"):
        assert call(_services()) is not None


def test_a_name_and_its_alias_together_raise_type_error() -> None:
    with pytest.raises(TypeError, match="deprecated alias 'initial_model'"):
        ComponentVMOf(name="c", model=1, initial_model=2, **_services())  # type: ignore[call-overload]
