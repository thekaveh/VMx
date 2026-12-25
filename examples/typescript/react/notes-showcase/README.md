# notes-showcase (TypeScript / React)

VMx flagship example — Notes Workspace, the TypeScript / React flavor. This
single-page web app is built on React 19 + Vite. It drives a single
`WorkspaceVM` that exercises the shared Notes Workspace scenario. The
[parity matrix](../../../notes-showcase-parity.md) has the full feature table.

The [VM hierarchy diagram](../../../assets/notes-showcase-vm-hierarchy.svg)
and the [VMx component map](../../../assets/notes-showcase-vmx-components.svg)
show how the VMs compose. The TypeScript host-specific diagram is
[`typescript-react-notes-showcase.svg`](../../../../docs/assets/diagrams/typescript-react-notes-showcase.svg)
([HTML](../../../../docs/assets/diagrams/typescript-react-notes-showcase.html),
[PNG](../../../../docs/assets/diagrams/typescript-react-notes-showcase.png)).
The canonical scenario
contract lives at
[`spec/proposals/2026-05-29-notes-showcase-scenario.md`](../../../../spec/proposals/2026-05-29-notes-showcase-scenario.md);
this README documents how the React implementation maps onto it.

The app is strictly partitioned into `src/models/`, `src/viewmodels/`,
`src/views/`. Its reusable React bindings come from the official
`@thekaveh/vmx-react` package; the remaining local adapters are host services
and theme/dialog integration. View components never call `useState` / `useReducer` —
ESLint's `no-restricted-imports` rule enforces that under
`src/views/components/**`.

## 1. Run

Prerequisite: Node.js 20.19+, 22.13+, or 24+ (the `engines` range in
`package.json`).

```bash
cd examples/typescript/react/notes-showcase
npm ci
npm run dev         # builds local VMx and @thekaveh/vmx-react, then serves http://localhost:5173
```

Production build:

```bash
npm run build       # builds local VMx and @thekaveh/vmx-react, then writes dist/
```

Tests (vitest + jsdom + @testing-library/react):

```bash
npm test            # builds local VMx and @thekaveh/vmx-react first
npm run typecheck   # builds local VMx and @thekaveh/vmx-react first
```

## 2. Project layout

```
examples/typescript/react/notes-showcase/
├── package.json, vite.config.ts, tsconfig.json, index.html, eslint.config.js
├── src/
│   ├── main.tsx                     ← composition root; calls createWorkspace()
│   ├── composition.ts               ← createWorkspace(): VM tree wiring
│   ├── messages/themeChanged.ts     ← ThemeChangedMessage (row 16)
│   ├── models/
│   │   ├── notebookModel.ts, noteModel.ts
│   │   ├── noteRepository.ts        ← interface
│   │   ├── inMemoryRepository.ts, seed.ts
│   │   └── themeModel.ts            ← ThemeVM model (row 16)
│   ├── viewmodels/
│   │   ├── workspaceVM.ts           ← AggregateVM6 composition
│   │   ├── notebooksRootVM.ts, notebookVM.ts
│   │   ├── notesViewVM.ts, noteVM.ts
│   │   ├── noteFormVM.ts            ← FormVM wrapper
│   │   ├── statusBarVM.ts, notificationsVM.ts
│   │   ├── capabilityActionsVM.ts, actionVM.ts
│   │   ├── globalSearchVM.ts        ← TokenPagedComposition (row 17)
│   │   ├── themeVM.ts               ← ThemeVM scenario (row 16)
│   │   └── dialogService.ts         ← VM-side port
│   └── views/
│       ├── App.tsx, theme.css
│       ├── adapter/                 ← application-specific React host services
│       │   ├── useDialogOverlay.ts
│       │   ├── ReactDialogService.tsx
│       │   ├── downloadExporter.ts  ← saves Export… as a browser download
│       │   └── themeAdapter.ts      ← ThemeVM → CSS variables
│       ├── components/
│       │   ├── Layout.tsx, NotebooksTree.tsx, NotesList.tsx,
│       │   │   NoteForm.tsx, StatusBar.tsx, Notifications.tsx,
│       │   │   CapabilityActions.tsx, GlobalSearch.tsx, DialogOverlay.tsx,
│       │   │   ThemeControls.tsx    ← theme control strip (ADR-0201 §2.4)
│       │   └── modals/{ModalShell,ConfirmModal,SaveFileModal,NotifyModal}.tsx
│       └── hooks/useHotkeys.ts
└── tests/{models,recipes,viewmodels,views}/, sharedScenario.test.ts, edgeCases.test.ts
```

## 3. Feature traceability

| #   | Feature                                                  | Where                                                                                                                                                                                                                                                           |
| --- | -------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | Notebook tree projection                                 | `viewmodels/notebooksRootVM.ts`, `viewmodels/notebookVM.ts` (`HierarchicalVM` nodes under a hidden root; a `TreeSelection` holds `current`)                                                                         |
| 2   | `CompositeVM.Current` selection (ch. 6) — notes selection | `viewmodels/notesViewVM.ts` (`current` reads and writes the `#inner` `CompositeVM<NoteVM>`; visible notes come from a `FilteredCompositeVM<NoteVM>` `#view`)                                                                                                                                                                                                          |
| 3   | `ComponentVMOf<M>` modeled                               | `viewmodels/noteVM.ts`                                                                                                                                                                                                                                          |
| 4   | `FormVM` snapshot / revert / validation                  | `viewmodels/noteFormVM.ts` (owns a strict `FormVM<NoteModel>`)                                                                                                                                                                                                  |
| 5   | `DerivedProperty`                                        | `viewmodels/statusBarVM.ts`, `capabilityActionsVM.actions`                                                                                                                                                                                                      |
| 6   | `RelayCommand` + `AsyncRelayCommand` reactive            | Persistence-backed workspace, notebook, form, capability, save, and delete actions use `AsyncRelayCommand`; repository failures remain observable and success notifications follow persistence                                                              |
| 7   | `SearchableState` + `IFilterable<TItem>`                 | `viewmodels/notesViewVM.ts` (debounced 150 ms search + `showStarredOnly`); `noteFormVM` tag suggestions                                                                                                                                                         |
| 8   | `IPageable` + `PagedComposition`                         | `viewmodels/notesViewVM.ts` (page size 5, paging commands delegate to inner `PagedComposition`)                                                                                                                                                                 |
| 9   | `INotificationHub` + `NotificationVM`                    | `viewmodels/notificationsVM.ts`, `views/components/Notifications.tsx`                                                                                                                                                                                           |
| 10  | Async `construct()` + dispatcher                         | `viewmodels/workspaceVM.ts` (`constructAsync()`), `composition.ts` (`RxDispatcher.default()`)                                                                                                                                                                   |
| 11  | `TreeStructureChangedMessage`                            | `viewmodels/notebooksRootVM.ts` (`addNotebookAsync` / `populateAsync`)                                                                                                                                                                                          |
| 12  | `ConfirmationDecoratorCommand`                           | `viewmodels/noteVM.ts` (`deleteCommand` wraps inner delete)                                                                                                                                                                                                     |
| 13  | `IDialogService`                                         | `viewmodels/dialogService.ts`; implemented by `views/adapter/ReactDialogService.tsx` + `views/components/modals/`. Export saves a browser download through `views/adapter/downloadExporter.ts`                                                                  |
| 14  | Capability-aware UI                                      | `viewmodels/capabilityActionsVM.ts` + `views/components/CapabilityActions.tsx`                                                                                                                                                                                  |
| 15  | `AggregateVM6` (ch. 8, ADR-0034)                         | `viewmodels/workspaceVM.ts` (wraps an `AggregateVM6<…>` of the six children)                                                                                                                                                                                    |
| 16  | `ThemeVM` scenario contract (THEME-NNN)                  | `models/themeModel.ts`, `viewmodels/themeVM.ts`, `messages/themeChanged.ts`, `views/adapter/themeAdapter.ts`, `views/components/ThemeControls.tsx` (workspace-owned `ThemeVM` sibling bound through the React adapter; outside the `AggregateVM6` child list; see the parity matrix theme footnote) |
| 17  | `TokenPagedComposition`                                  | `viewmodels/globalSearchVM.ts` + repository token-paged `searchNotes`                                                                                                                                                                                           |
| 18  | `DiscriminatorVM`                                        | `viewmodels/noteFormVM.ts` edit/preview editor mode                                                                                                                                                                                                             |
| 19  | Tag autocomplete                                         | `viewmodels/noteFormVM.ts` composes `SearchableState<string>` over workspace tags                                                                                                                                                                               |
| 20  | Notes load (`AsyncResourceVM`)                           | `viewmodels/notesViewVM.ts` (`#notesLoad`, `notesLoadStatus`, `notesStatusText`); `views/components/NotesList.tsx` status line                                                                                                                                  |

The React `IDialogService` adapter serializes concurrent requests in FIFO order
as allowed by DIA-006. Resolving or safely cancelling the active request settles
its promise and exposes the next modal; a later request never overwrites or
orphans an earlier one.

## 4. Keyboard shortcuts

| Binding           | Action                           |
| ----------------- | -------------------------------- |
| `Mod+Alt+N`       | New note in the current notebook |
| `Mod+Alt+Shift+N` | New notebook at the root         |
| `Mod+E`           | Export the workspace snapshot    |
| `Mod+S`           | Save the current note            |

`Mod` is `Cmd` or `Ctrl` on every platform. The new-note and new-notebook keys
use `Alt`, because Chromium reserves `Ctrl+N` and `Ctrl+Shift+N` on Windows and
Linux. They match the physical `N` key, so Option on macOS does not change
them. On Windows, AltGr reports Ctrl and Alt together. A press with AltGr active
types its character and runs no shortcut, so use the left Ctrl and Alt keys for
these bindings. `Layout.tsx` calls `useHotkeys` (`src/views/hooks/useHotkeys.ts`) with the
bindings. Each entry calls a VM command's `execute()` only when its `canExecute`
predicate is truthy, so the bindings keep the Pure-VM contract.

## 5. References

- Scenario contract: [`spec/proposals/2026-05-29-notes-showcase-scenario.md`](../../../../spec/proposals/2026-05-29-notes-showcase-scenario.md)
- Cross-flavor parity: [`examples/notes-showcase-parity.md`](../../../notes-showcase-parity.md)
- `AggregateVM6` rationale: [`spec/ADRs/0034-aggregate-vm6.md`](../../../../spec/ADRs/0034-aggregate-vm6.md)
