# @thekaveh/vmx-vue

Vue 3 bindings for [VMx](https://github.com/thekaveh/VMx). The package keeps Vue
out of the VMx core. It never constructs or disposes a view-model: the code that
created the view-model owns it.

## 1. Install

The package is not on npm yet. Before its first release, install packed tarballs
as the [installation guide](https://thekaveh.github.io/VMx/installation/#23-typescript)
shows. After it, install the package with its peers:

```bash
npm install @thekaveh/vmx @thekaveh/vmx-vue vue rxjs
```

| Dependency | Supported range |
| --- | --- |
| `@thekaveh/vmx` | `^3.30.0` |
| Vue | `^3.5.0` |
| RxJS | `^7.8.0` |
| Node.js | `>=20.5.0` |

## 2. Use

- `useVmProperty(vm, name)` returns a read-only `ShallowRef` that follows one
  property of a view-model.
- `useVm(vm)` returns a `ShallowRef` that triggers on every message the
  view-model sends. `useVm(vm, selector, equality?)` follows a value selected
  from it and updates when `equality` (default `Object.is`) reports a change.
- `useCommand(command)` returns `{ canExecute, execute }`. Pass a parameter,
  `useCommand(command, parameter)`, to bind an `ICommandOf<T>`.
- `useObservableList(list)` follows an `ObservableList` as frozen array
  snapshots.

Call each composable inside `setup()` or an effect scope. It subscribes just
before the first render, releases the subscription when the component unmounts or
the scope stops, and subscribes nothing during a server render. Its inputs are
fixed: give the component a `:key` to bind it to another view-model, command or
list.

The integration guide is at
<https://thekaveh.github.io/VMx/integration/vue/>.
