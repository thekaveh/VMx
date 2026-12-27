import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  AsyncResourceStatus,
  ConfirmationDecoratorCommand,
  ConstructionStatus,
  hasCapability,
  MessageHub,
  RxDispatcher,
} from "@thekaveh/vmx";

import { InMemoryNoteRepository } from "../../src/models/inMemoryRepository.js";
import { type NoteModel, noteMatches } from "../../src/models/noteModel.js";
import { buildSeed } from "../../src/models/seed.js";
import type { NoteVM } from "../../src/viewmodels/noteVM.js";
import { NotesViewVM } from "../../src/viewmodels/notesViewVM.js";

function makeVM(opts: {
  pageSize?: number;
  searchDebounceMs?: number;
} = {}): { vm: NotesViewVM; hub: MessageHub; repo: InMemoryNoteRepository } {
  const hub = new MessageHub();
  const repo = new InMemoryNoteRepository(buildSeed(), {
    loadNotesDelayMs: 0,
  });
  const vm = NotesViewVM.builder()
    .name("notes")
    .services(hub, RxDispatcher.immediate())
    .repository(repo)
    .pageSize(opts.pageSize ?? 5)
    .searchDebounceMs(opts.searchDebounceMs ?? 150)
    .build();
  vm.construct();
  return { vm, hub, repo };
}

/**
 * Holds each `loadNotes` call until the test releases it. `releases[i]` lets the
 * i-th call (in call order) finish with the seeded notes.
 */
function holdNoteLoads(repo: InMemoryNoteRepository): Array<() => void> {
  const releases: Array<() => void> = [];
  const load = repo.loadNotes.bind(repo);
  repo.loadNotes = (notebookId) =>
    new Promise<NoteModel[]>((resolve, reject) => {
      releases.push(() => {
        void load(notebookId).then(resolve, reject);
      });
    });
  return releases;
}

describe("NotesViewVM", () => {
  it("declares the documented capability set", () => {
    const { vm } = makeVM();
    for (const cap of [
      "IPageable",
      "IFilterable",
      "ISearchable",
      "IReconstructable",
    ] as const) {
      expect(hasCapability(vm, cap)).toBe(true);
    }
  });

  it("re-clamps the page when the filtered list shrinks", async () => {
    const { vm } = makeVM({ pageSize: 5 });
    await vm.bindToAsync("nb-reviews");
    vm.moveToLastPageCommand.execute();
    expect(vm.currentPageIndex).toBe(1);

    vm.showStarredOnly = true;

    expect(vm.currentPageIndex).toBe(0);
    expect(vm.pageLabel).toBe("Page 1 of 1");
  });

  it("bindToAsync populates inner items and resets current + page", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews");
    expect(vm.inner.length).toBe(7);
    expect(vm.boundNotebookId).toBe("nb-reviews");
    expect(vm.current).toBeNull();
    expect(vm.currentPageIndex).toBe(0);
  });

  it("a notebook load still in flight at dispose leaves no children", async () => {
    const { vm } = makeVM();
    const load = vm.bindToAsync("nb-reviews");

    vm.dispose();
    await load;

    expect(vm.inner.length).toBe(0);
    expect(vm.boundNotebookId).toBeNull();
  });

  it("direct dispose releases all live note children", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-personal");
    const children = [...vm.inner];

    vm.dispose();

    expect(children).not.toHaveLength(0);
    expect(children.every((child) => child.status === ConstructionStatus.Disposed)).toBe(true);
    expect(vm.inner).toHaveLength(0);
    expect(vm.boundNotebookId).toBeNull();
  });

  it("pagination boundaries (next/prev/first/last) clamp correctly", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews"); // 7 items, pageSize 5 → 2 pages
    expect(vm.pageCount).toBe(2);
    vm.moveToFirstPage();
    expect(vm.currentPageIndex).toBe(0);
    vm.moveToNextPage();
    expect(vm.currentPageIndex).toBe(1);
    vm.moveToNextPage(); // clamped
    expect(vm.currentPageIndex).toBe(1);
    vm.moveToPreviousPage();
    expect(vm.currentPageIndex).toBe(0);
    vm.moveToLastPage();
    expect(vm.currentPageIndex).toBe(1);
    vm.visibleItems.forEach((n) => expect(n).toBeDefined());
  });

  it("showStarredOnly filters to starred notes only", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews"); // includes 2 starred reviews
    vm.showStarredOnly = true;
    expect(vm.filteredItems.every((n) => n.model.starred)).toBe(true);
    vm.showStarredOnly = false;
    expect(vm.filteredItems.length).toBe(7);
  });

  it("filter callback narrows the visible set", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews");
    vm.filter = (n) => n.model.title.startsWith("Q1");
    expect(vm.filteredItems.length).toBe(1);
    vm.filter = null;
    expect(vm.filteredItems.length).toBe(7);
  });

  describe("search debounce", () => {
    beforeEach(() => {
      vi.useFakeTimers();
    });
    afterEach(() => {
      vi.useRealTimers();
    });

    it("emits filtered set only after debounce window expires", async () => {
      const hub = new MessageHub();
      const repo = new InMemoryNoteRepository(buildSeed(), {
        loadNotesDelayMs: 0,
      });
      const vm = NotesViewVM.builder()
        .name("notes")
        .services(hub, RxDispatcher.immediate())
        .repository(repo)
        .pageSize(5)
        .searchDebounceMs(150)
        .build();
      vm.construct();

      // bindToAsync uses repo with zero delay — drain microtasks instead of
      // real time.
      const bindPromise = vm.bindToAsync("nb-reviews");
      await vi.runAllTimersAsync();
      await bindPromise;
      expect(vm.inner.length).toBe(7);

      vm.searchTerm = "auth";
      // Immediately after — search hasn't fired yet
      expect(vm.filteredItems.length).toBe(7);

      // Advance past debounce window
      await vi.advanceTimersByTimeAsync(160);
      expect(vm.filteredItems.length).toBe(1);
      expect(vm.filteredItems[0]?.title).toContain("Auth");
    });
  });

  it("bindToAsync supersedes a prior in-flight fetch", async () => {
    const hub = new MessageHub();
    let calls = 0;
    const slowRepo = new InMemoryNoteRepository(buildSeed(), {
      loadNotesDelayMs: 0,
    });
    // Wrap loadNotes to add a controllable delay only to first call
    const originalLoadNotes = slowRepo.loadNotes.bind(slowRepo);
    slowRepo.loadNotes = async (id) => {
      calls += 1;
      if (calls === 1) {
        await new Promise((r) => setTimeout(r, 30));
      }
      return originalLoadNotes(id);
    };
    const vm = NotesViewVM.builder()
      .name("notes")
      .services(hub, RxDispatcher.immediate())
      .repository(slowRepo)
      .pageSize(5)
      .searchDebounceMs(0)
      .build();
    vm.construct();
    const a = vm.bindToAsync("nb-reviews");
    const b = vm.bindToAsync("nb-personal");
    await Promise.all([a, b]);
    expect(vm.boundNotebookId).toBe("nb-personal");
    expect(vm.inner.every((n) => n.model.notebookId === "nb-personal")).toBe(true);
  });

  it("shows Loading and the loading text while the notes are pending", async () => {
    const { vm, repo } = makeVM();
    const releases = holdNoteLoads(repo);

    const bind = vm.bindToAsync("nb-reviews");
    expect(vm.notesLoadStatus).toBe(AsyncResourceStatus.Loading);
    expect(vm.notesStatusText).toBe("Loading notes…");

    releases[0]!();
    await bind;
    expect(vm.notesLoadStatus).toBe(AsyncResourceStatus.Ready);
    expect(vm.notesStatusText).toBe("");
    expect(vm.boundNotebookId).toBe("nb-reviews");
  });

  it("shows Error and the error text when the load fails, and the notebook stays selectable", async () => {
    const { vm, repo } = makeVM();
    repo.failNext(new Error("transient load failure"));

    await vm.bindToAsync("nb-reviews");
    expect(vm.notesLoadStatus).toBe(AsyncResourceStatus.Error);
    expect(vm.notesStatusText).toBe("Could not load notes.");
    expect(vm.boundNotebookId).toBeNull();
    expect(vm.inner.length).toBe(0);

    await vm.bindToAsync("nb-reviews");
    expect(vm.notesLoadStatus).toBe(AsyncResourceStatus.Ready);
    expect(vm.boundNotebookId).toBe("nb-reviews");
    expect(vm.inner.length).toBe(7);
  });

  it("clears the list and the bound notebook when a later load fails", async () => {
    const { vm, repo } = makeVM();
    await vm.bindToAsync("nb-reviews");
    expect(vm.inner.length).toBe(7);

    repo.failNext(new Error("transient load failure"));
    await vm.bindToAsync("nb-personal");
    expect(vm.notesLoadStatus).toBe(AsyncResourceStatus.Error);
    expect(vm.boundNotebookId).toBeNull();
    expect(vm.inner.length).toBe(0);

    await vm.bindToAsync("nb-reviews");
    expect(vm.boundNotebookId).toBe("nb-reviews");
    expect(vm.inner.length).toBe(7);
  });

  it("commits only the latest selection when an earlier load finishes last", async () => {
    const { vm, repo } = makeVM();
    const releases = holdNoteLoads(repo);

    const first = vm.bindToAsync("nb-reviews");
    const second = vm.bindToAsync("nb-personal");
    const third = vm.bindToAsync("nb-reviews");
    releases[2]!();
    await third;
    expect(vm.boundNotebookId).toBe("nb-reviews");
    expect(vm.inner.length).toBe(7);

    releases[0]!();
    releases[1]!();
    await Promise.all([first, second]);
    expect(vm.boundNotebookId).toBe("nb-reviews");
    expect(vm.inner.length).toBe(7);
    expect(vm.inner.every((n) => n.model.notebookId === "nb-reviews")).toBe(true);
    expect(vm.notesLoadStatus).toBe(AsyncResourceStatus.Ready);
  });

  it("isEmpty true when no notes pass filters", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-archive");
    expect(vm.isEmpty).toBe(true);
    expect(vm.filteredItems.length).toBe(0);
  });

  it("pageLabel reflects current page and count", async () => {
    const { vm } = makeVM({ pageSize: 5 });
    await vm.bindToAsync("nb-reviews"); // 7 items → 2 pages
    expect(vm.pageLabel).toBe("Page 1 of 2");
    vm.moveToNextPage();
    expect(vm.pageLabel).toBe("Page 2 of 2");
  });

  it("pageLabelDerived and paging command canExecute track every page move", async () => {
    const { vm } = makeVM({ pageSize: 5 });
    await vm.bindToAsync("nb-reviews"); // 7 items → 2 pages
    const labels: string[] = [];
    const sub = vm.pageLabelDerived.valueChanged.subscribe((v) => labels.push(v));
    const nextChanges: number[] = [];
    const sub2 = vm.moveToNextPageCommand.canExecuteChanged.subscribe(() => nextChanges.push(1));

    vm.moveToNextPageCommand.execute();
    expect(vm.pageLabelDerived.value).toBe("Page 2 of 2");
    expect(vm.moveToNextPageCommand.canExecute()).toBe(false);
    expect(vm.moveToPreviousPageCommand.canExecute()).toBe(true);
    expect(nextChanges.length).toBeGreaterThan(0);
    vm.moveToFirstPageCommand.execute();
    expect(vm.pageLabelDerived.value).toBe("Page 1 of 2");
    vm.moveToLastPageCommand.execute();
    expect(vm.pageLabelDerived.value).toBe("Page 2 of 2");
    vm.moveToPreviousPageCommand.execute();
    expect(vm.pageLabelDerived.value).toBe("Page 1 of 2");
    expect(labels).toEqual(["Page 2 of 2", "Page 1 of 2", "Page 2 of 2", "Page 1 of 2"]);
    sub.unsubscribe();
    sub2.unsubscribe();
  });

  it("ADR-0201 §2.1: a search, the starred filter or a page change never changes current", async () => {
    const { vm } = makeVM({ searchDebounceMs: 0 });
    await vm.bindToAsync("nb-reviews");
    const plain = vm.visibleItems.find((n) => !n.starred)!;
    vm.current = plain;

    vm.searchTerm = "auth";
    vm.search();
    expect(vm.visibleItems).not.toContain(plain);
    expect(vm.current).toBe(plain);

    vm.searchTerm = "";
    vm.search();
    vm.showStarredOnly = true;
    expect(vm.visibleItems).not.toContain(plain);
    expect(vm.current).toBe(plain);
    vm.showStarredOnly = false;

    vm.moveToNextPage();
    expect(vm.visibleItems).not.toContain(plain);
    expect(vm.current).toBe(plain);
    vm.moveToFirstPage();
    expect(vm.visibleItems).toContain(plain);
    expect(vm.current).toBe(plain);
    vm.dispose();
  });

  it("setting current emits PropertyChangedMessage and equality-guards", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-personal");
    const first = vm.inner[0] ?? null;
    vm.current = first;
    expect(vm.current).toBe(first);
    vm.current = first;
    expect(vm.current).toBe(first);
  });

  it("dispose cleans up without throwing", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-personal");
    expect(() => vm.dispose()).not.toThrow();
  });

  it("builder validates required fields", () => {
    expect(() => NotesViewVM.builder().build()).toThrow();
  });

  it("exposes isPagingEnabled, count, hub, isEmpty / pageLabel derived properties", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews");
    expect(vm.isPagingEnabled).toBe(true);
    expect(vm.count).toBe(7);
    expect(vm.hub).toBeDefined();
    expect(vm.isEmptyDerived.value).toBe(false);
    expect(vm.pageLabelDerived.value).toBe("Page 1 of 2");
  });

  it("currentPageIndex setter and pageSize setter clamp and notify", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews");
    vm.currentPageIndex = 99; // clamped
    expect(vm.currentPageIndex).toBe(1);
    vm.pageSize = 2; // 7 items / 2 → 4 pages
    expect(vm.pageCount).toBe(4);
  });

  it("destruct disposes inner items and clears the buffer", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews");
    expect(vm.inner.length).toBe(7);
    vm.destruct();
    expect(vm.inner.length).toBe(0);
  });

  it("search() helper triggers an immediate filter recompute", async () => {
    const { vm } = makeVM({ searchDebounceMs: 0 });
    await vm.bindToAsync("nb-reviews");
    vm.searchTerm = "Auth";
    vm.search();
    expect(vm.filteredItems.length).toBeGreaterThan(0);
    expect(vm.canSearch()).toBe(true);
  });

  it("canFilter true once constructed, false once destructed", async () => {
    const { vm } = makeVM();
    expect(vm.canFilter()).toBe(true);
    vm.destruct();
    expect(vm.canFilter()).toBe(false);
  });

  it("page-navigation commands wire through to the inner PagedComposition", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews");
    vm.moveToLastPageCommand.execute();
    expect(vm.currentPageIndex).toBe(1);
    vm.moveToPreviousPageCommand.execute();
    expect(vm.currentPageIndex).toBe(0);
    vm.moveToNextPageCommand.execute();
    expect(vm.currentPageIndex).toBe(1);
    vm.moveToFirstPageCommand.execute();
    expect(vm.currentPageIndex).toBe(0);
  });

  it("builder hint() and searchScheduler() set their respective fields", async () => {
    const { TestScheduler } = await import("rxjs/testing");
    const scheduler = new TestScheduler(() => {
      /* ignore equality */
    });
    const hub = new MessageHub();
    const repo = new InMemoryNoteRepository(buildSeed(), { loadNotesDelayMs: 0 });
    const vm = NotesViewVM.builder()
      .name("n")
      .hint("a note view")
      .services(hub, RxDispatcher.immediate())
      .repository(repo)
      .pageSize(3)
      .searchDebounceMs(0)
      .searchScheduler(scheduler)
      .build();
    vm.construct();
    expect(vm.hint).toBe("a note view");
    vm.dispose();
  });

  it("filter setter is a no-op when the same reference is supplied", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews");
    const fn = (n: { model: { starred: boolean } }) => n.model.starred;
    vm.filter = fn;
    const before = vm.filteredItems.length;
    vm.filter = fn; // no-op
    expect(vm.filteredItems.length).toBe(before);
  });

  it("showStarredOnly setter equality-guards", async () => {
    const { vm } = makeVM();
    await vm.bindToAsync("nb-reviews");
    vm.showStarredOnly = true;
    const first = vm.filteredItems.length;
    vm.showStarredOnly = true;
    expect(vm.filteredItems.length).toBe(first);
  });

  // ── end-to-end delete-path coverage: full delete pathway (repo delete →
  // remove from inner → clear current → dispose). Mirrors the C# and Py
  // tests of the same shape.
  it("deleteNote removes from inner, clears current, and persists", async () => {
    const { NotificationHub } = await import("@thekaveh/vmx/notifications");
    const repo = new InMemoryNoteRepository(buildSeed(), {
      loadNotesDelayMs: 0,
      deleteNoteDelayMs: 0,
    });
    const hub = new MessageHub();
    const notifs = new NotificationHub();
    const vm = NotesViewVM.builder()
      .name("notes")
      .services(hub, RxDispatcher.immediate())
      .repository(repo)
      .pageSize(5)
      .searchDebounceMs(0)
      .dialogService({
        pickFileToOpen: () => Promise.resolve(null),
        pickFileToSave: () => Promise.resolve(null),
        confirm: () => Promise.resolve(true),
        notify: () => Promise.resolve(),
      })
      .notificationHub(notifs)
      .build();
    vm.construct();
    await vm.bindToAsync("nb-personal");
    const before = vm.inner.length;
    const target = vm.inner[0]!;
    vm.current = target;

    // Drive delete through NoteVM.deleteCommand (the wrapped path).
    target.deleteCommand.execute();
    // Wait for the async confirm + repo delete + state mutation chain.
    await new Promise((r) => setTimeout(r, 20));

    expect(vm.inner.length).toBe(before - 1);
    expect(vm.current).toBeNull();
    const reload = await repo.loadNotes("nb-personal");
    expect(reload.some((n) => n.id === target.noteId)).toBe(false);
  });

  // ADR-0145: an awaited confirmation over the async inner delete completes
  // when the inner operation completes, so the repository delete is gated here
  // and the awaiter must not settle until the gate opens.
  it("awaiting a confirmed delete completes only after the gated repository delete", async () => {
    const repo = new InMemoryNoteRepository(buildSeed(), {
      loadNotesDelayMs: 0,
      deleteNoteDelayMs: 0,
    });
    let enterDelete!: () => void;
    const deleteEntered = new Promise<void>((resolve) => { enterDelete = resolve; });
    let releaseDelete!: () => void;
    const deleteGate = new Promise<void>((resolve) => { releaseDelete = resolve; });
    const persisted: string[] = [];
    const persistDelete = repo.deleteNote.bind(repo);
    repo.deleteNote = async (id) => {
      enterDelete();
      await deleteGate;
      await persistDelete(id);
      persisted.push(id);
    };
    const vm = NotesViewVM.builder()
      .name("notes")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(repo)
      .pageSize(5)
      .searchDebounceMs(0)
      .dialogService({
        pickFileToOpen: () => Promise.resolve(null),
        pickFileToSave: () => Promise.resolve(null),
        confirm: () => Promise.resolve(true),
        notify: () => Promise.resolve(),
      })
      .build();
    vm.construct();
    await vm.bindToAsync("nb-personal");
    const target = vm.inner[0]!;
    vm.current = target;
    expect(target.deleteCommand).toBeInstanceOf(ConfirmationDecoratorCommand);

    let settled = false;
    const deletion = (target.deleteCommand as ConfirmationDecoratorCommand)
      .executeAsync()
      .then(() => { settled = true; });
    await deleteEntered;
    for (let i = 0; i < 25; i += 1) await Promise.resolve();

    // The repository delete is blocked: the awaiter waits and the note stays.
    expect(settled).toBe(false);
    expect(persisted).toEqual([]);
    expect(vm.inner).toContain(target);
    expect(vm.current).toBe(target);

    releaseDelete();
    await deletion;

    expect(persisted).toEqual([target.noteId]);
    expect(vm.inner).not.toContain(target);
    expect(vm.current).toBeNull();
    const reload = await repo.loadNotes("nb-personal");
    expect(reload.some((n) => n.id === target.noteId)).toBe(false);
  });

  it("a deleted note and the notes of a replaced notebook reach Disposed", async () => {
    const repo = new InMemoryNoteRepository(buildSeed(), {
      loadNotesDelayMs: 0,
      deleteNoteDelayMs: 0,
    });
    const vm = NotesViewVM.builder()
      .name("notes")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(repo)
      .pageSize(5)
      .searchDebounceMs(0)
      .dialogService({
        pickFileToOpen: () => Promise.resolve(null),
        pickFileToSave: () => Promise.resolve(null),
        confirm: () => Promise.resolve(true),
        notify: () => Promise.resolve(),
      })
      .build();
    vm.construct();
    await vm.bindToAsync("nb-personal");
    const deleted = vm.inner[0]!;
    deleted.deleteCommand.execute();
    await new Promise((r) => setTimeout(r, 20));
    expect(vm.inner).not.toContain(deleted);
    expect(deleted.status).toBe(ConstructionStatus.Disposed);

    const replaced = [...vm.inner];
    expect(replaced.length).toBeGreaterThan(0);
    await vm.bindToAsync("nb-reviews");
    expect(replaced.every((n) => n.status === ConstructionStatus.Disposed)).toBe(true);
    expect(vm.inner.length).toBe(7);
    vm.dispose();
  });
});

/** Records each search call and holds the calls made while `hold()` is on. */
class HeldSearchRepository extends InMemoryNoteRepository {
  readonly searches: (readonly [string, string | null])[] = [];
  #holding = false;
  #held: (() => void)[] = [];

  constructor() {
    super(buildSeed(), { loadNotesDelayMs: 0 });
  }

  hold(): void {
    this.#holding = true;
  }

  release(): void {
    this.#holding = false;
    for (const resume of this.#held.splice(0)) resume();
  }

  override async searchNotes(term: string, token: string | null, pageSize: number) {
    this.searches.push([term, token]);
    if (this.#holding) await new Promise<void>((resume) => this.#held.push(resume));
    return super.searchNotes(term, token, pageSize);
  }
}

function matchesTerm(note: { model: NoteModel }, term: string): boolean {
  return noteMatches(note.model, term);
}

describe("Global search token paging", () => {
  it("repository returns deterministic token pages over all notes", async () => {
    const repo = new InMemoryNoteRepository(buildSeed(), {
      loadNotesDelayMs: 0,
    });

    const first = await repo.searchNotes("review", null, 2);
    expect(first.items).toHaveLength(2);
    expect(first.nextToken).toBe("2");
    expect(first.items.every((n) =>
      `${n.title} ${n.body} ${n.tags.join(" ")}`.toLowerCase().includes("review"),
    )).toBe(true);

    const second = await repo.searchNotes("review", first.nextToken, 2);
    expect(second.items.length).toBeGreaterThan(0);
    expect(second.items[0]?.id).not.toBe(first.items[0]?.id);
  });

  it("repository rejects malformed and unsafe search offsets", async () => {
    const repo = new InMemoryNoteRepository(buildSeed(), {
      loadNotesDelayMs: 0,
    });
    const first = await repo.searchNotes("review", null, 2);

    const malformed = await repo.searchNotes("review", "2junk", 2);
    const unsafe = await repo.searchNotes("review", String(Number.MAX_SAFE_INTEGER + 1), 2);

    expect(malformed.items).toEqual(first.items);
    expect(unsafe.items).toEqual(first.items);
  });

  it("GlobalSearchVM keeps loaded results and their cursor across an unchanged-term refresh", async () => {
    const { GlobalSearchVM } = await import("../../src/viewmodels/globalSearchVM.js");
    const repo = new InMemoryNoteRepository(buildSeed(), { loadNotesDelayMs: 0 });
    const vm = GlobalSearchVM.builder()
      .name("global-search")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(repo)
      .pageSize(1)
      .build();

    vm.searchTerm = "review";
    await vm.refreshCommand.executeAsync();
    await vm.loadMoreCommand.executeAsync();
    const loaded = vm.results.map((note) => note.model.id);
    expect(loaded).toHaveLength(2);

    await vm.refreshCommand.executeAsync();
    expect(vm.results.map((note) => note.model.id)).toEqual(loaded);

    await vm.loadMoreCommand.executeAsync();
    const ids = vm.results.map((note) => note.model.id);
    expect(ids.slice(0, 2)).toEqual(loaded);
    expect(ids).toHaveLength(3);
    expect(new Set(ids).size).toBe(ids.length);
    vm.dispose();
  });

  it("GlobalSearchVM refreshes, resets for a new term, and appends load-more results", async () => {
    const { GlobalSearchVM } = await import("../../src/viewmodels/globalSearchVM.js");
    const hub = new MessageHub();
    const repo = new InMemoryNoteRepository(buildSeed(), {
      loadNotesDelayMs: 0,
    });
    const vm = GlobalSearchVM.builder()
      .name("global-search")
      .services(hub, RxDispatcher.immediate())
      .repository(repo)
      .pageSize(2)
      .build();

    vm.searchTerm = "review";
    await vm.refreshCommand.executeAsync();
    expect(vm.results).toHaveLength(2);
    expect(vm.hasMore).toBe(true);

    await vm.loadMoreCommand.executeAsync();
    expect(vm.results.length).toBeGreaterThan(2);
    const replacedResults = [...vm.results];

    vm.searchTerm = "travel";
    await vm.refreshCommand.executeAsync();
    expect(vm.results.every((n) => n.model.notebookId === "nb-personal")).toBe(true);
    const finalResults = [...vm.results];
    vm.dispose();
    expect(
      [...replacedResults, ...finalResults].every(
        (result) => result.status === ConstructionStatus.Disposed,
      ),
    ).toBe(true);
  });

  it("GlobalSearchVM loads more for the term of the loaded pages after an unsearched term edit", async () => {
    const { GlobalSearchVM } = await import("../../src/viewmodels/globalSearchVM.js");
    const repo = new HeldSearchRepository();
    const vm = GlobalSearchVM.builder()
      .name("global-search")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(repo)
      .pageSize(1)
      .build();

    vm.searchTerm = "review";
    await vm.refreshCommand.executeAsync();
    // Edit the term without a refresh, as the C# view does before "Search".
    vm.searchTerm = "plan";
    await vm.loadMoreCommand.executeAsync();

    expect(repo.searches).toEqual([["review", null], ["review", "1"]]);
    expect(vm.results).toHaveLength(2);
    expect(vm.results.every((note) => matchesTerm(note, "review"))).toBe(true);
    vm.dispose();
  });

  it("GlobalSearchVM drops the loaded pages of the old term when a new term's first page matches them", async () => {
    const { GlobalSearchVM } = await import("../../src/viewmodels/globalSearchVM.js");
    const repo = new HeldSearchRepository();
    const vm = GlobalSearchVM.builder()
      .name("global-search")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(repo)
      .pageSize(1)
      .build();

    await vm.refreshCommand.executeAsync();
    await vm.loadMoreCommand.executeAsync();
    expect(vm.results.map((note) => note.model.id)).toEqual(["note-01", "note-02"]);
    // The first "review" page is note-01 again, the head of the loaded pages.
    vm.searchTerm = "review";
    await vm.refreshCommand.executeAsync();
    await vm.loadMoreCommand.executeAsync();

    expect(repo.searches.slice(-2)).toEqual([["review", null], ["review", "1"]]);
    expect(vm.results).toHaveLength(2);
    expect(vm.results.every((note) => matchesTerm(note, "review"))).toBe(true);
    vm.dispose();
  });

  it("GlobalSearchVM ends on the current term when Load more runs during a refresh", async () => {
    const { GlobalSearchVM } = await import("../../src/viewmodels/globalSearchVM.js");
    const repo = new HeldSearchRepository();
    const vm = GlobalSearchVM.builder()
      .name("global-search")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(repo)
      .pageSize(1)
      .build();

    vm.searchTerm = "review";
    await vm.refreshCommand.executeAsync();
    repo.hold();
    vm.searchTerm = "plan";
    vm.search();
    expect(vm.refreshCommand.isExecuting).toBe(true);
    vm.loadMoreCommand.execute();
    repo.release();
    await vi.waitFor(() => {
      expect(vm.refreshCommand.isExecuting).toBe(false);
      expect(vm.loadMoreCommand.isExecuting).toBe(false);
    });

    const results = vm.results;
    const ids = results.map((note) => note.model.id).join(", ");
    expect(results.length).toBeGreaterThan(0);
    const sharedTerms = ["review", "plan"].filter((term) =>
      results.every((note) => matchesTerm(note, term)),
    );
    expect(sharedTerms, `results ${ids} mix two terms`).not.toEqual([]);
    expect(sharedTerms, `results ${ids}`).toEqual(["plan"]);
    vm.dispose();
  });

  it("GlobalSearchVM disposes every result that its final list does not hold", async () => {
    const { GlobalSearchVM } = await import("../../src/viewmodels/globalSearchVM.js");
    const repo = new InMemoryNoteRepository(buildSeed(), { loadNotesDelayMs: 0 });
    const vm = GlobalSearchVM.builder()
      .name("global-search")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(repo)
      .pageSize(2)
      .build();

    // Fifty searches with different terms. Each result a search shows is
    // recorded, so the test can tell which results the pager let go.
    const shown = new Set<NoteVM>();
    for (let i = 0; i < 50; i++) {
      vm.searchTerm = String.fromCharCode(97 + (i % 26));
      await vm.refreshCommand.executeAsync();
      for (const note of vm.results) shown.add(note);
      for (let page = 0; page < 10 && vm.hasMore; page++) {
        await vm.loadMoreCommand.executeAsync();
        for (const note of vm.results) shown.add(note);
      }
    }

    const held = new Set(vm.results);
    expect(shown.size).toBeGreaterThan(held.size);
    for (const note of shown) {
      expect(note.status, note.model.id).toBe(
        held.has(note) ? ConstructionStatus.Constructed : ConstructionStatus.Disposed,
      );
    }

    vm.dispose();
    for (const note of held) {
      expect(note.status, note.model.id).toBe(ConstructionStatus.Disposed);
    }
  });

  it("GlobalSearchVM keeps its term in a field: a repeated term notifies once, and search fetches it", async () => {
    const { GlobalSearchVM } = await import("../../src/viewmodels/globalSearchVM.js");
    const repo = new HeldSearchRepository();
    const vm = GlobalSearchVM.builder()
      .name("global-search")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(repo)
      .pageSize(1)
      .build();
    const changed: string[] = [];
    const subscription = vm.propertyChanged.subscribe((name) => {
      changed.push(name);
    });

    vm.searchTerm = "review";
    vm.searchTerm = "review";
    expect(changed).toEqual(["searchTerm"]);
    expect(vm.canSearch()).toBe(true);

    vm.search();
    await vi.waitFor(() => {
      expect(vm.refreshCommand.isExecuting).toBe(false);
    });
    expect(repo.searches).toEqual([["review", null]]);
    expect(vm.results).toHaveLength(1);
    expect(vm.results.every((note) => matchesTerm(note, "review"))).toBe(true);
    subscription.unsubscribe();
    vm.dispose();
  });
});

// One search rule across flavors (#1330). Note A is "Auth migration plan"
// (tags security, q2) and note B is "Standup notes" (no tags), with their seed
// bodies. The term is trimmed, an empty term matches every note, and a note
// matches when its title, its body or one tag contains the term, ignoring case.
const SEARCH_RULE_CASES: readonly (readonly [string, readonly string[]])[] = [
  ["plan ", ["Auth migration plan"]],
  ["  ", ["Auth migration plan", "Standup notes"]],
  ["notes (seed", []],
];

function searchRuleRepository(): InMemoryNoteRepository {
  const { notebooks, notes } = buildSeed();
  const picked = notes
    .filter((note) => note.id === "note-02" || note.id === "note-08")
    .map((note) => ({ ...note, notebookId: "nb-reviews" }));
  return new InMemoryNoteRepository(
    { notebooks, notes: picked },
    { loadAllDelayMs: 0, loadNotesDelayMs: 0 },
  );
}

describe("One search rule", () => {
  it.each(SEARCH_RULE_CASES)("the notes list matches %j", async (query, expected) => {
    const vm = NotesViewVM.builder()
      .name("notes")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(searchRuleRepository())
      .searchDebounceMs(0)
      .build();
    vm.construct();
    await vm.bindToAsync("nb-reviews");

    vm.searchTerm = query;
    vm.search();

    expect(vm.filteredItems.map((note) => note.title)).toEqual(expected);
    vm.dispose();
  });

  it.each(SEARCH_RULE_CASES)("the global search matches %j", async (query, expected) => {
    const { GlobalSearchVM } = await import("../../src/viewmodels/globalSearchVM.js");
    const vm = GlobalSearchVM.builder()
      .name("global-search")
      .services(new MessageHub(), RxDispatcher.immediate())
      .repository(searchRuleRepository())
      .pageSize(5)
      .build();

    vm.searchTerm = query;
    await vm.refreshCommand.executeAsync();

    expect(vm.results.map((note) => note.model.title)).toEqual(expected);
    vm.dispose();
  });
});
