# NotesShowcase (C# / Avalonia)

VMx flagship example — Notes Workspace, the C# / Avalonia flavor. This
cross-platform XAML app is built on Avalonia 12 + .NET 8. It drives a single
`WorkspaceVM` that exercises the shared Notes Workspace scenario. The
[parity matrix](../../../notes-showcase-parity.md) has the full feature table.

The [VM hierarchy diagram](../../../assets/notes-showcase-vm-hierarchy.svg)
and the [VMx component map](../../../assets/notes-showcase-vmx-components.svg)
show how the VMs compose. The C# host-specific diagram is
[`csharp-avalonia-notes-showcase.svg`](../../../../docs/assets/diagrams/csharp-avalonia-notes-showcase.svg)
([HTML](../../../../docs/assets/diagrams/csharp-avalonia-notes-showcase.html),
[PNG](../../../../docs/assets/diagrams/csharp-avalonia-notes-showcase.png)).
The canonical scenario
contract lives at
[`spec/proposals/2026-05-29-notes-showcase-scenario.md`](../../../../spec/proposals/2026-05-29-notes-showcase-scenario.md);
this README documents how the C# implementation maps onto it.

The app is strictly partitioned into Model / ViewModel / View directories.
`Views/` is declarative-only — every `*.axaml.cs` code-behind is just the
XAML loader call (`AvaloniaXamlLoader.Load(this)`), enforced by
`tools/check-axaml-codebehind.py`.

## 1. Run

```bash
# From the repo root
dotnet run --project examples/csharp/avalonia/NotesShowcase
```

The app needs the .NET 8 runtime. With only a newer runtime, set
`DOTNET_ROLL_FORWARD=Major`. The app boots, awaits the simulated ~300 ms
repository load, populates five seed notebooks (four root + one nested), and
selects the first one.

The model, VM, shared-scenario, and headless view tests live under
[`examples/csharp/avalonia/NotesShowcase.Tests/`](../NotesShowcase.Tests/).
The test project targets `net10.0`, so it needs the .NET 10 SDK, which carries
the .NET 10 runtime. Run the tests from the repository root:

```bash
dotnet test examples/csharp/avalonia/NotesShowcase.Tests
```

## 2. Project layout

```
examples/csharp/avalonia/NotesShowcase/
├── NotesShowcase.csproj
├── Program.cs                     ← process entry (composition root lives in App.BuildMainWindow)
├── App.axaml(.cs)                 ← Avalonia entrypoint
├── Messages/ThemeChangedMessage.cs ← ThemeChangedMessage (row 16)
├── Models/
│   ├── NotebookModel.cs, NoteModel.cs
│   ├── INoteRepository.cs, InMemoryNoteRepository.cs
│   ├── NoteSearch.cs              ← shared note search rule (row 7)
│   ├── SeedData.cs
│   └── ThemeModel.cs              ← ThemeVM model (row 16)
├── ViewModels/
│   ├── WorkspaceVM.cs             ← AggregateVM6 composition
│   ├── NotebooksRootVM.cs, NotebookVM.cs
│   ├── NotesViewVM.cs, NoteVM.cs
│   ├── NoteFormVM.cs              ← FormVM wrapper
│   ├── StatusBarVM.cs, NotificationsVM.cs
│   ├── CapabilityActionsVM.cs, ActionVM.cs
│   ├── GlobalSearchVM.cs           ← TokenPagedComposition (row 17)
│   └── ThemeVM.cs                  ← ThemeVM scenario (row 16)
│   (`IDialogService` itself ships in the VMx library at
│    `langs/csharp/src/VMx/Dialogs/IDialogService.cs`.)
└── Views/
    ├── Adapter/                   ← VMx → Avalonia bridge
    │   ├── AvaloniaDispatcher.cs, AvaloniaDialogService.cs
    │   ├── FontScaleStepConverter.cs ← A-/A+ font-scale step (row 16)
    │   └── ThemeAdapter.cs        ← ThemeVM → Avalonia resources (row 16)
    ├── Theme/DarkTheme.axaml
    ├── MainWindow.axaml(.cs)
    ├── NotebooksTreeView, NotesListView, NoteFormView, GlobalSearchView,
    │   StatusBarView, NotificationsView, CapabilityActionsView,
    │   ThemeControlsView (axaml + .axaml.cs)
    └── Modals/ConfirmDialog.axaml(.cs)
```

## 3. Feature traceability

| #   | Feature                                                  | Where                                                                                                                                                                                                                                                                     |
| --- | -------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | Notebook tree projection                                 | `ViewModels/NotebooksRootVM.cs`, `ViewModels/NotebookVM.cs` (flat `ComponentVM`-based adapters representing the `HierarchicalVM` capability and emitting `TreeStructureChangedMessage`)                                                                                   |
| 2   | `CompositeVM.Current` selection (ch. 6) — notes selection | `ViewModels/NotesViewVM.cs` (`Current` reads and writes the `_inner` `CompositeVM<NoteVM>`; visible notes come from a `FilteredCompositeVM<NoteVM>` `_view`)                                                                                                                                                                |
| 3   | `ComponentVM<M>` modeled                                 | `ViewModels/NoteVM.cs`, `ViewModels/NotebookVM.cs`                                                                                                                                                                                                                        |
| 4   | `FormVM` snapshot / revert / validation                  | `ViewModels/NoteFormVM.cs` (owns a strict `FormVM<NoteModel>`)                                                                                                                                                                                                            |
| 5   | `DerivedProperty`                                        | `ViewModels/StatusBarVM.cs`, `NotesViewVM.IsEmptyDerived` / `PageLabelDerived`, `CapabilityActionsVM.Actions` (`NoteFormVM.IsDirty` is a plain proxy over `FormVM.IsDirty`, not a `DerivedProperty`)                                                                      |
| 6   | `RelayCommand` + `AsyncRelayCommand` reactive            | Persistence-backed workspace, notebook, form, capability, save, and delete actions use `AsyncRelayCommand`; repository failures remain observable and success notifications follow persistence                                                                            |
| 7   | `SearchableState` + `IFilterable<TItem>`                 | `ViewModels/NotesViewVM.cs` (debounced 150 ms search + `ShowStarredOnly`); `NoteFormVM` tag suggestions                                                                                                                                                                   |
| 8   | `IPageable` + `PagedComposition`                         | `ViewModels/NotesViewVM.cs` (page size 5, paging commands delegate to inner `PagedComposition`)                                                                                                                                                                           |
| 9   | `INotificationHub` + `NotificationVM`                    | `ViewModels/NotificationsVM.cs`, `Views/NotificationsView.axaml`                                                                                                                                                                                                          |
| 10  | Async `construct()` + dispatcher                         | `ViewModels/WorkspaceVM.cs` (`ConstructAndLoadAsync`), `Views/Adapter/AvaloniaDispatcher.cs`                                                                                                                                                                              |
| 11  | `TreeStructureChangedMessage`                            | `ViewModels/NotebooksRootVM.cs` (`AddNotebookAsync` / `PopulateAsync`)                                                                                                                                                                                                    |
| 12  | `ConfirmationDecoratorCommand`                           | `ViewModels/NoteVM.cs` (`DeleteCommand` wraps inner delete)                                                                                                                                                                                                               |
| 13  | `IDialogService`                                         | Interface from VMx library (`langs/csharp/src/VMx/Dialogs/IDialogService.cs`); implemented here by `Views/Adapter/AvaloniaDialogService.cs` + `Views/Modals/ConfirmDialog.axaml`                                                                                          |
| 14  | Capability-aware UI                                      | `ViewModels/CapabilityActionsVM.cs` + `Views/CapabilityActionsView.axaml`                                                                                                                                                                                                 |
| 15  | `AggregateVM6` (ch. 8, ADR-0034)                         | `ViewModels/WorkspaceVM.cs` (owns an `AggregateVM6<…>` of the six children as a member)                                                                                                                                                                                   |
| 16  | `ThemeVM` scenario contract (THEME-NNN)                  | `Models/ThemeModel.cs`, `ViewModels/ThemeVM.cs`, `Messages/ThemeChangedMessage.cs`, `Views/Adapter/ThemeAdapter.cs`, `Views/ThemeControlsView.axaml` (theme control strip, ADR-0201 §2.4; workspace-owned `ThemeVM` sibling bound through the Avalonia adapter; outside the `AggregateVM6` child list; see the parity matrix theme footnote) |
| 17  | `TokenPagedComposition`                                  | `ViewModels/GlobalSearchVM.cs` + repository token-paged `SearchNotesAsync`                                                                                                                                                                                                |
| 18  | `DiscriminatorVM`                                        | `ViewModels/NoteFormVM.cs` edit/preview editor mode                                                                                                                                                                                                                       |
| 19  | Tag autocomplete                                         | `ViewModels/NoteFormVM.cs` composes `SearchableState<string>` over workspace tags                                                                                                                                                                                         |
| 20  | Notes load (`AsyncResourceVM`)                           | `ViewModels/NotesViewVM.cs` (`_notesLoad`, `NotesLoadStatus`, `NotesStatusText`); `Views/NotesListView.axaml` status line                                                                                                                                                 |

## 4. Keyboard shortcuts

| Gesture        | Action                           |
| -------------- | -------------------------------- |
| `Ctrl+N`       | New note in the current notebook |
| `Ctrl+Shift+N` | New notebook at the root         |
| `Ctrl+S`       | Approve (save) the form          |
| `Ctrl+E`       | Export the workspace snapshot    |

Bindings are declared in `Views/MainWindow.axaml` under
`<Window.KeyBindings>`; each gesture routes to a VM command, so `CanExecute`
gating happens entirely on the VM side.

## 5. References

- Scenario contract: [`spec/proposals/2026-05-29-notes-showcase-scenario.md`](../../../../spec/proposals/2026-05-29-notes-showcase-scenario.md)
- Cross-flavor parity: [`examples/notes-showcase-parity.md`](../../../notes-showcase-parity.md)
- `AggregateVM6` rationale: [`spec/ADRs/0034-aggregate-vm6.md`](../../../../spec/ADRs/0034-aggregate-vm6.md)
