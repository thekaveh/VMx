# ADR 0428 — Adopt the optional Vue adapter package `@thekaveh/vmx-vue`

- **Status:** Accepted
- **Date:** 2026-12-21
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0101](0101-hold-rx-and-gate-tc39-signals-interop.md),
  [ADR-0213](0213-typescript-forwarding-composite-joins-containers.md), #394, #672, #323.

## 1. Context

VMx is one MVVM specification with five flavors. A view-model announces changes as
messages on its hub, and a host adapter turns them into a UI framework's reactivity.
`@thekaveh/vmx-react` (`packages/react`) is the only adapter package. Roadmap #323
(finding E27) asked to evaluate a Vue package or to record a rejection.

The integration page `docs/content/integration/vue.md` §9.9.3 holds a checked Vue 3
recipe: a composable `useVm(vm, hub, property)` and a component. CI runs it against
`vue` 3.5.45 in `examples/typescript/integration-recipes`. Section 9.9.4 states that
there is no Vue Notes-Showcase and sends readers to the React package. `packages/` holds
only `react` and `react-18-deps`, and no `@thekaveh/vmx-vue` exists on npm. The React
package has the build, payload, smoke and release jobs that a Vue package would mirror
(`release.yml`, `tools/check-react-package.py`, `tools/smoke-react-consumer.py`).

A real consumer exists. The upstream-candidates plan
(`spec/proposals/2026-10-20-upstream-candidates-plan.md` §1.8.11) describes a Vue 3 and
TypeScript application with about 60 files and 15,000 lines of view-model code on
`@thekaveh/vmx` 3.30.0. It keeps 19 binding files, and the plan's decision D8 is
"Adopt as `@thekaveh/vmx-vue`". The plan left the owner questions open: the pilots,
keeping `useVmProperty`, and context helpers. Without a package, each Vue application
maintains its own binding against a moving core.

## 2. Decision

1. **Package.** VMx publishes `@thekaveh/vmx-vue` from `packages/vue`, starting at
   0.1.0, with independent SemVer, `vue-v<X.Y.Z>` tags and a protected `npm-vue`
   environment. Peers: `@thekaveh/vmx` ^3.30.0, `vue` ^3.5.0, `rxjs` ^7.8.0. The core
   peer stays ^3.30.0, because `useObservableList` reads the four granular
   `ObservableList` streams that 3.30.0 on npm has. A later minor version can move to
   `collectionChanged` (ADR-0304) after 3.31.0 is on npm. It has no runtime dependency
   and changes nothing in the core.
1. **Surface of 0.1.0.** `useVmProperty(vm, name)`; `useVm(vm)` and
   `useVm(vm, selector, equality?)`; `useCommand(command)` and
   `useCommand(command, parameter)` for an `ICommandOf<T>`; `useObservableList(list)`;
   the types `HubBackedValue`, `Equality` and `UseCommandResult`.
1. **Binding rules for every composable.** (a) It runs inside `setup()` or an effect
   scope, and throws a `TypeError` elsewhere. (b) In a component that is not yet mounted
   it subscribes in `onBeforeMount` and re-reads the current value; otherwise it
   subscribes at once, so a server render subscribes nothing. (c) It releases the
   subscription when the scope ends. (d) It unwraps inputs with `toRaw` and matches hub
   messages by sender identity and property name, never by `instanceof`. (e) It updates
   once per message: it assigns a changed value, or calls `triggerRef` when the
   reference is unchanged. (f) Inputs are fixed and non-null: a component rebinds with
   `:key`, and a conditional VM renders in a child component under `v-if`. (g) It never
   constructs or disposes a VM, command or list. (h) `useVm` follows the `wrappedBase`
   chain, as ADR-0213 rules for the React `useVm`.
1. **Deferred.** Store helpers (`createVmxStore`, `useVmx`), `useVmCollection`,
   `useVmChildren`, `useDerivedProperty`, `useAsyncResource`, context helpers
   (`provideVm`, `injectVm`) and reactive inputs. Each is added in a later minor
   version when a consumer shows the need.
1. **Pilots.** The minimal application is in the repository: the jsdom component tests
   and the packed server-render consumer `tools/smoke-vue-consumer.py`. The independent
   consumer is the private production Vue client of the upstream-candidates plan; the
   owner pilots the packed adapter there and records the result under
   `docs/maintenance/` before the first `vue-v` tag.
1. **Recipe.** The checked recipe in `docs/content/integration/vue.md` §9.9.3 stays as
   the copy-in alternative.

These rules answer the plan's open owner question
(`spec/proposals/2026-10-20-upstream-candidates-plan.md:756`): the pilots are the
consumer plus a minimal application; the name-based `useVmProperty` stays; neither
package gets context helpers now (#672 owns the React side).

Five pull requests build the package in this order, as #394 lists them: the package
with `useVmProperty`; `useVm`, `useCommand` and `useObservableList`; the docs; the
release gates; and the release channel. The owner's release steps (the environment, the
consumer pilot and the `vue-v0.1.0` tag) follow the release channel.

## 3. Consequences

- VMx gains one more npm package with its own CI job, API baseline, Dependabot and audit
  entry, four release jobs and one protected npm environment. The cost mirrors the React
  package.
- The core library does not change, and no spec chapter or conformance ID changes.
- The checked Vue recipe stays as the copy-in alternative, so a reader who does not want
  a dependency keeps a tested option. Migration from the recipe to the package is a
  rename plus dropping the `hub` argument.
- A deferred composable needs a consumer that shows the need before a later minor
  version adds it.

## 4. Rejected alternatives

- No package, recipe only: every Vue user keeps copying the binding, and this decision
  has the named consumer that #395, #396 and #397 lack.
- Full React parity in 0.1.0: no pilot shows the need for each hook, and React's store
  exists for `useSyncExternalStore`, which Vue does not use.
- Reactive inputs: `:key` already rebinds, and a second listener lifecycle needs its own
  tests.
- The recipe's separate `hub` argument: every VMx VM exposes `hub`
  (`langs/typescript/src/components/componentVMBase.ts`), and a second hub could
  disagree with it.
- Selectors only, without `useVmProperty`: it breaks the one-line migration from the
  recipe.
- The plan's peer floor `@thekaveh/vmx` ^3.24.1: untested; ^3.30.0 is the version the
  consumer runs.
- The React adapter's peer ^3.31.0 with `collectionChanged`
  (`packages/react/package.json`, ADR-0304): 3.31.0 is not on npm (#1482), so the first
  `vue-v` tag would wait for it.
