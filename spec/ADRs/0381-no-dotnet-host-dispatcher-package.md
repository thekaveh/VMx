# ADR 0381 — No .NET host dispatcher package; CreateForCurrentContext is the XAML host dispatcher

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** #398, #1671, #1902, #56, #323.

## 1. Context

The C# flavor gives a view-model an `IDispatcher` with a foreground scheduler on the UI thread and a
background scheduler. The core already has `RxDispatcher.CreateForCurrentContext()`, which builds the
foreground from the current `SynchronizationContext` and throws `InvalidOperationException` on a thread
without one. The WPF, Avalonia and .NET MAUI recipe pages share one XAML mapping and one adapter. The
WPF TodoApp calls the factory, and the Avalonia Notes-Showcase builds its own `AvaloniaDispatcher`, which
runs timed foreground work on a `DispatcherTimer`. No package for a .NET host exists, and NuGet publication
has no channel yet (#56). The shared mapping page does not name the factory for the view-models. The
issue asked whether VMx should publish per-host dispatcher packages.

## 2. Decision

1. VMx publishes no host dispatcher package (no `VMx.Wpf`, `VMx.Avalonia` or `VMx.Maui`) and adds no
   UI-framework reference to any shipped assembly.
1. `RxDispatcher.CreateForCurrentContext()`, called on the UI thread after the framework installs its
   `SynchronizationContext`, is the supported view-model dispatcher for WPF, Avalonia and MAUI. It throws
   `InvalidOperationException` on a thread without a context.
1. The recipe adapter `BindableVm<M>` stays a documented, checked copy source in the test project, with no
   SemVer promise.
1. The Avalonia Notes-Showcase keeps its own `AvaloniaDispatcher` unchanged, as an example of a custom
   `IDispatcher` whose timed foreground work runs on a `DispatcherTimer`.
1. The question reopens when a consumer outside this repository reports a .NET host where rule 2 does not
   work (for example no `SynchronizationContext` on the UI thread, or one dispatcher per window), with the
   code it had to write.

## 3. Consequences

- No code, API baseline, package or CI change.
- The WPF page's mapping section (§9.3.2) gains one paragraph that names the factory.
- #1902 picks a home other than a host package for a validation bridge, and #1671 keeps its own scope.

## 4. Rejected alternatives

- **Publish per-host packages.** There is no consumer and no NuGet channel, and the core call already
  does the job.
- **Ship `BindableVm<M>` in a package.** It is 63 lines, copied per app, and #1902 can still choose its
  own home for a validation bridge.
- **Replace and delete `AvaloniaDispatcher` here.** It is a timing change with no benefit to this
  decision, and #1671 owns the showcase's other adapter clean-up.
