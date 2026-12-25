# @thekaveh/vmx-vue

Vue 3 bindings for [VMx](https://github.com/thekaveh/VMx). The package keeps Vue
out of the VMx core. It never constructs or disposes a view-model: the code that
created the view-model owns it.

## 1. Install

The package is not on npm yet. After its first release, install it with its
peers:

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

`useVmProperty(vm, name)` returns a read-only `ShallowRef` that follows one
property of a view-model. Call it inside `setup()` or an effect scope. It
subscribes just before the first render, releases the subscription when the
component unmounts or the scope stops, and subscribes nothing during a server
render. Give the component a `:key` to bind it to another view-model.

The integration guide is at
<https://thekaveh.github.io/VMx/integration/vue/>.
