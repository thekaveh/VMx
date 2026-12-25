"""Tree widget built from a VMx hierarchy via ``children_of(vm)``."""

from __future__ import annotations

from textual.widgets import Tree
from textual.widgets.tree import TreeNode
from vmx.components.protocols import ComponentVMProto
from vmx.tree import children_of


def populate_tree(tree: Tree[ComponentVMProto], root: ComponentVMProto) -> None:
    """Fill *tree* with one node per VM in depth-first order.

    Each node label is ``name (Type, Status)``; its data is the VM instance.
    The tree's built-in root node is hidden; a synthetic root is added instead.
    """
    tree.clear()
    _add_subtree(tree.root, root)
    tree.root.expand_all()


def _node_label(vm: ComponentVMProto) -> str:
    return f"{vm.name} ({vm.type.value}, {vm.status.name})"


def _add_subtree(
    parent_node: TreeNode[ComponentVMProto],
    vm: ComponentVMProto,
) -> TreeNode[ComponentVMProto]:
    node = parent_node.add(_node_label(vm), data=vm)
    for child in children_of(vm):
        _add_subtree(node, child)
    return node


def refresh_subtree(node: TreeNode[ComponentVMProto]) -> bool:
    """Update *node* and every node below it to the current state of their VMs.

    A node whose VM has other children now is rebuilt: an aggregate gets new
    slot VMs on a reconstruct. Returns True when a node was rebuilt.
    """
    if node.data is not None:
        node.set_label(_node_label(node.data))
        children = list(children_of(node.data))
        if [id(child.data) for child in node.children] != [id(vm) for vm in children]:
            node.remove_children()
            for child_vm in children:
                _add_subtree(node, child_vm)
            node.expand_all()
            return True
    # A list, not a generator: every child is refreshed after the first rebuild too.
    return any([refresh_subtree(child) for child in node.children])
