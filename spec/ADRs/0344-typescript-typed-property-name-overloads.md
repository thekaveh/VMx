# ADR 0344 — TypeScript `whenPropertyChanged` and `isPropertyChanged` take typed property names

- **Status:** Accepted
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (chapter 03 §7.2, informative)
- **Extends:** [ADR-0160](0160-when-property-changed-several-names.md) (the TypeScript form) and [ADR-0094](0094-typescript-raw-message-predicates.md) §2. Related: ADR-0032, ADR-0233, #1723.

## 1. Context

TypeScript `whenPropertyChanged` (ADR-0160) and `isPropertyChanged` (ADR-0094)
type the property name as `string`. An editor therefore offers no names inside
the string, and a misspelled name compiles and matches nothing. The sender's type
already lists its property names, so the helpers can offer them.

Valid names are not always keys of the sender type. The collections `"Count"`
channel is a spec-literal exception (`src/collections/observableList.ts`), and
`ComponentVMBase._raisePropertyChanged(propertyName: string)` lets a subclass
raise any name. A strict signature under the same name would reject those calls.

## 2. Decision

1. `whenPropertyChanged` gains a first overload,
   `<TSender extends object, TName extends keyof TSender & string>(hub, sender: TSender, propertyName: TName | readonly TName[]): Observable<PropertyChangedMessage<unknown>>`.
   The `string` signature stays.
1. `isPropertyChanged` gains an overload,
   `<TSender extends object>(message, constraints: { readonly sender: TSender; readonly propertyName: keyof TSender & string }): message is PropertyChangedMessage<TSender>`,
   placed before the `{ sender, propertyName?: string }` overload.
1. The overloads are for completion only. A name outside `keyof TSender` falls
   through to the `string` overload and compiles.
1. The new `whenPropertyChanged` overload still returns
   `PropertyChangedMessage<unknown>`. The helper matches the canonical sender, so
   for a forwarding decorator the message's sender is the wrapped VM, not
   `TSender` (ADR-0233).
1. `PropertyChangeFilter<TSender>.propertyName?: string` (the testing entry) and
   `propertyValueChangedMessagesFor` are unchanged. The latter keeps
   `Observable<unknown>`, and `langs/typescript/README.md` now says so.

## 3. Consequences

- Editors offer the sender's property names in both helpers when the sender has
  a static type.
- Existing calls with any `string` still compile and behave as before. A
  misspelled name still compiles and matches nothing: the overloads only add
  completion, they do not reject names.
- `langs/typescript/tests/unit/messages/propertyNameCompletion.test.ts` asks the
  TypeScript language service for the completions and fails without the
  overloads.
- The API baseline changes by two added declarations. CONTRIBUTING.md §2.8 makes
  an added declaration a minor change, and the unreleased 3.31.0 source version
  is already one minor past 3.30.0. A strict replacement, a `string & {}`
  widening or a `TSource[K]` return would change a declaration and need 4.0.0.
- Spec 03 §7.2 records the overloads in the TypeScript row. C#, Python, Swift and
  Rust are unchanged: C# callers pass `nameof`, Python and Swift keep string
  names, and Rust ships no such helper.

## 4. Rejected alternatives

- **A strict signature under the same names.** It rejects the `"Count"` channel
  and `_raisePropertyChanged` names, and a call with an untyped `object` sender,
  so it breaks released 3.30.0 code.
- **A new strict function.** It adds a TypeScript-only name to the §7.2 table of
  every flavor, for a check that `propertyValueChangedMessagesFor` already
  offers through `keyof TSource & string`.
- **`(keyof T & string) | (string & {})` on the existing signature.** It changes
  a declaration.
- **A typed `Observable<TSource[K]>` return for `propertyValueChangedMessagesFor`.**
  It changes a declaration.
