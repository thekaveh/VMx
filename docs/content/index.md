<p align="center">
  <img src="../../assets/vmx-poster.png" alt="VMx framework across C#, Python, TypeScript, Swift, and Rust" width="100%">
</p>

<h1 align="center">1. VMx</h1>

<!-- vmx-opener:start -->

<p align="center"><strong>One specification. Five idiomatic flavors. Predictable MVVM behavior across UI stacks.</strong></p>

<p align="center">VMx is a UI-neutral MVVM framework for building viewmodel trees with an explicit lifecycle, a message hub, commands, and observable collections. One language-neutral specification defines its behavior, and the C#, Python, TypeScript, Swift, and Rust flavors implement it in their own language idioms.</p>

<!-- vmx-opener:end -->

<div class="vmx-card-grid">
  <div class="vmx-card">
    <p class="vmx-card-title"><a href="installation.md">Install</a></p>
    <p>Install a public package or reference a VMx checkout, flavor by flavor.</p>
  </div>
  <div class="vmx-card">
    <p class="vmx-card-title"><a href="getting-started/index.md">Getting Started</a></p>
    <p>Build the shared component-plus-composite contract in each idiomatic flavor.</p>
  </div>
  <div class="vmx-card">
    <p class="vmx-card-title"><a href="architecture/index.md">Architecture Map</a></p>
    <p>Walk the system, class, and lifecycle diagrams, then browse the primitive diagram gallery.</p>
  </div>
  <div class="vmx-card">
    <p class="vmx-card-title"><a href="core-concepts.md">Core Concepts</a></p>
    <p>Learn the lifecycle, ownership, messaging, and a summary of the framework surface.</p>
  </div>
</div>

## 1.1. Availability

Python, TypeScript, and the React adapter install from PyPI and npm. Swift
resolves through SwiftPM from the repository's Git tags. C#, Rust, and the Vue
adapter are complete in source but not yet published, so a project uses them from
a VMx checkout until their first registry release.

| Flavor        | Public package                     | Source line |
| ------------- | ---------------------------------- | ----------- |
| Python        | `vmx` 3.23.0 on PyPI               | 3.30.0      |
| Swift         | `VMx` 3.24.0 through SwiftPM       | 4.0.0       |
| TypeScript    | `@thekaveh/vmx` 3.30.0 on npm      | 3.31.0      |
| React adapter | `@thekaveh/vmx-react` 0.1.1 on npm | 0.2.0       |
| Vue adapter   | Not yet published to npm           | 0.1.0       |
| C#            | Not yet published to NuGet         | 3.30.0      |
| Rust          | Not yet published to crates.io     | 0.37.0      |

A source line can be ahead of its public package.
[Installation](installation.md) shows how to install each flavor from a package
or from a VMx checkout.

## 1.2. Why VMx

- Lifecycle is part of the contract: construction, destruction, and disposal
  follow one state machine in every flavor.
- `spec/` is the source of truth for behavior, and a shared conformance catalog
  checks every flavor against it.
- Each flavor keeps its language's naming and concurrency idioms instead of a
  lowest-common-denominator API.
- The core makes no UI assumption; the
  [integration recipes](integration/index.md) bind it to desktop, terminal, and
  web hosts.

To choose the shipped view-model, helper or collection for a screen or workflow,
read [Choosing A Type](primitives/viewmodel-families/choosing-a-type.md).
