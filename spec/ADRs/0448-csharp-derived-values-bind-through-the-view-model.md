# ADR 0448 — C# derived values bind through the view-model

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0011](0011-derived-properties.md),
  [ADR-0040](0040-iproperty-not-adopted.md),
  [ADR-0223](0223-local-only-raise-is-inert-after-disposal.md),
  [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md), #1672.

## 1. Context

A XAML binding follows `INotifyPropertyChanged`. The C# `DerivedProperty<TValue>` (chapter
15\) does not implement it, so a binding to `Value` never sees a recompute.

The Avalonia Notes Showcase worked around this with a wrapper in its view layer,
`BindableDerived<T>`. Three view-models imported the view layer for it, and
`tools/check-layer-imports.py` needed an exception for C#.

## 2. Decision

1. `DerivedProperty<TValue>` does not implement `INotifyPropertyChanged`, and the library
   ships no bindable wrapper.

1. A C# view-model that wants XAML to bind a derived value exposes a read-only property that
   returns the value. It raises `PropertyChanged` for that property on each `ValueChanged`:

   ```csharp
   public string StarredTextValue => StarredText.Value;

   // In the constructor:
   Own(StarredText.ValueChanged.Subscribe(_ => RaisePropertyChanged(nameof(StarredTextValue))));
   ```

Chapter 05 §2.1 already names `INotifyPropertyChanged` on the view-model as the binding
target, and §2.3 keeps the local-only raise for computed properties. The registered computed
properties of ADR-0234 will announce their changes through the view-model too.

## 3. Consequences

- The showcase deletes `BindableDerived<T>`. Its view-models no longer import the view layer,
  and the layer check has no exception for C#.
- The event is raised on the thread that recomputes. A view-model whose sources can emit on
  another thread moves them to the foreground, as `StatusBarVM` does.
- The property sends no hub message, as `DerivedProperty` sends none.
- No library code, public API or conformance ID changes.

## 4. Rejected alternatives

- **`DerivedProperty<TValue>` implements `INotifyPropertyChanged`.** It is a member for C#
  only, with its own rules for the thread and for `Value` before the first value.
- **A `BindableDerived<T>` in the library.** It is a wrapper type on the public surface of a
  view-model, which ADR-0040 and ADR-0234 §2.8 reject.
- **Keep the wrapper in the showcase.** View-models keep importing the view layer, and the
  layer check keeps an exception for one flavor.
