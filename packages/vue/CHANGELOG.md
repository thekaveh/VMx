# Changelog

All notable changes to `@thekaveh/vmx-vue` are documented here. The adapter
uses independent [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0] - unreleased source version

First release.

### Added

- `useVmProperty(vm, name)` binds one view-model property to a read-only
  `ShallowRef` for the lifetime of a component or effect scope (#394).
- `useVm(vm)` follows a whole view-model, and `useVm(vm, selector, equality?)` a
  value selected from it, for the lifetime of a component or effect scope (#394).
- `useCommand(command)` and `useCommand(command, parameter)` bind a command's
  `canExecute` and `execute`, with the parameter of an `ICommandOf<T>` (#394).
- `useObservableList(list)` follows an `ObservableList` as frozen array
  snapshots (#394).
