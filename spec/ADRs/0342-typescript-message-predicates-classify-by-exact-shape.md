# ADR 0342 — TypeScript message predicates classify by exact shape

- **Status:** Accepted
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (informative, TypeScript-only; chapter 03 §7.3)
- **Amends:** [ADR-0094](0094-typescript-raw-message-predicates.md) §2 item 2 and
  [ADR-0163](0163-typescript-tree-structure-predicate.md) §2 item 6
- **Related:** #1666, #1392

## 1. Context

`isPropertyChanged`, `isCollectionChanged` and `isConstructionStatusChanged`
classify with `instanceof` (ADR-0094 §2 item 2). A message from a second
installed copy of `@thekaveh/vmx` has its own classes, so these predicates
reject it, and so do the helpers built on them. `isTreeStructureChanged`
(ADR-0163) already accepts such a message by shape, and `useVm` matches by
sender on purpose. A component bound with `useVm` therefore updates while a
`subscribeValue` bridge on the same view-model stays silent, with no error.

## 2. Decision

1. Each of the three predicates classifies a message by class first. Otherwise
   it matches an object whose own enumerable keys are exactly the fields of the
   class, with these field types:
   - `isPropertyChanged`: keys `sender`, `senderName`, `propertyName`; string
     `senderName` and `propertyName`.
   - `isCollectionChanged`: keys `sender`, `senderName`, `action`, `newItems`,
     `oldItems`, `index`, `oldIndex`, `newIndex`; string `senderName`; `action`
     one of `add`, `remove`, `replace`, `move`, `reset`; array `newItems` and
     `oldItems`; integer `index`, `oldIndex`, `newIndex`.
   - `isConstructionStatusChanged`: keys `sender`, `senderName`, `status`;
     string `senderName`; `status` one of the `ConstructionStatus` values.
1. Constraints keep ADR-0094 §2 item 2: `sender` and `source` use strict object
   identity, and the other constraints use exact equality. Constraint presence
   still uses own properties.
1. `isTreeStructureChanged` keeps the ADR-0163 rule.
1. `whenPropertyChanged` (both forms), `propertyValueChangedMessagesFor`, the
   `PropertyChangeRecorder` and `CollectionChangeRecorder` testing helpers, and
   the DevTools message classifier classify through the predicates.
   `subscribeValue` already does, through `isPropertyChanged`.
   `FormRevertedMessage` keeps `instanceof`, because it has no predicate.
1. No type tag or brand is added, and no public type changes. The classes have
   no methods and no private fields, so a shape match is type-safe (ADR-0163
   §2 item 5).

## 3. Consequences

- A message from a second copy of the package matches the three predicates and
  the helpers, as it already does for `isTreeStructureChanged`.
- An application message with one more own field than the class (for example
  `{ sender, senderName, propertyName, error }`) does not match, so existing
  filters keep their results for it.
- A message from another VMx version whose class has different fields, or whose
  status numbering differs, does not match, as today.
- The predicates stay informative TypeScript-only API. No conformance ID is
  added, and C#, Python, Swift and Rust are unchanged.

## 4. Rejected alternatives

- **Keep `instanceof` and document "install one copy":** this keeps the split
  between `useVm` and `subscribeValue` that motivated the issue.
- **The ADR-0163 "has these fields" rule for the three:** it changes the result
  of existing filters for application messages with extra fields.
- **A type tag or a `Symbol.for` brand on the classes:** ADR-0163 §4 rejects a
  tag, and #1392 confirms ADR-0163.
