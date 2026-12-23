# ADR 0430 — VMx ships no agent or script tool surface

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0102](0102-consumer-conformance-adapter-schema.md),
  [ADR-0330](0330-command-blocked-reason.md),
  [ADR-0331](0331-command-wrapper-blocked-reason.md),
  [ADR-0423](0423-no-key-binding-table-package.md), #593, #616, #1644, #1646, #1650.

## 1. Context

A tool surface is an API outside the view that lists the commands of a running
application, reads its state and invokes a command. A script or an AI agent would call
it. #1650 asked whether an optional VMx package should provide one, and waited for a
consumer with a use case. None has been named: neither inspected consumer had agent code
when the issue was written.

The parts that a consumer would build on exist in all five flavors and stay public:

- the tree walk ([chapter 13](../13-tree-utilities.md));
- the command contract, with its `CanExecute` predicate
  ([chapter 04 §1](../04-commands.md)) and `ConfirmationDecoratorCommand` (§8.3);
- the blocked reason of a command (ADR-0330), which the wrapper commands forward
  (ADR-0331).

One part is missing. A VMx command has no id and no label, so a caller outside the view
cannot name the command that it wants to run. #593 declined a command registry in core,
and ADR-0423 declined a key-binding table for the same reason. #1644 discusses a labelled
command record.

The TypeScript devtools bridge sends hub messages to a developer tool. It ignores every
message that the tool sends back.

## 2. Decision

VMx ships no agent or script tool surface: no package, no protocol adapter (such as MCP,
the Model Context Protocol) and no core API that lists, reads or invokes commands from
outside the view. The TypeScript devtools bridge stays read-only.

A consumer that needs script control drives its own view-models through their public
commands. It calls `CanExecute()` first, as its view does.

## 3. Consequences

- The gates and confirmations of a command stay in one place, the command itself. No second
  path to it can skip them.
- A consumer that wants tools for an agent writes them for its own commands, with the names
  and descriptions that its users know.
- No spec chapter, library, version or conformance ID changes.

## 4. Rejected alternatives

- **An optional tool-surface package in every flavor.** It would be a new published package
  per flavor, with no consumer and no command identity to build on.
- **A TypeScript pilot over the devtools bridge.** It would turn a read-only observer into a
  control channel. The bridge ignores incoming messages on purpose.
- **Keep the issue open with no record.** A reader could not tell whether a control surface
  is planned.

## 5. Reopen conditions

Reopen this decision when a named consumer states a use case for agent or script control in
an issue. Before a surface can ship, commands also need a stable identity that the
consumer's view uses.

The ADR that reopens this decision also decides how the surface reports a command that is
not allowed to run, and which flavor gets the pilot.
