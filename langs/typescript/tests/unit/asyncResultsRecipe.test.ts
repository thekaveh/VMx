/**
 * Executable form of the "passing results between async steps" recipe in
 * docs/content/primitives/command-families.md. The docs-snippet regions are shown
 * there verbatim, dedented, and `make docs-check` keeps them equal. No conformance
 * ID (recipe; ADR-0353, #369).
 */
import { describe, expect, it } from "vitest";
import {
  AsyncRelayCommand,
  AsyncResourceStatus,
  AsyncResourceVM,
  MessageHub,
  RxDispatcher,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

interface Draft {
  title: string;
  body: string;
}
interface Note extends Draft {
  id: string;
}
interface NotesApi {
  save(draft: Draft, signal: AbortSignal): Promise<{ id: string }>;
  read(id: string, signal: AbortSignal): Promise<Note>;
}
const toSummary = (note: Note): string => `${note.title}: ${note.body.length} chars`;

// docs-snippet:start results-in-a-command
function saveAndSummarize(api: NotesApi, draft: () => Draft, show: (summary: string) => void) {
  return AsyncRelayCommand.builder()
    .task(async (signal) => {
      const saved = await api.save(draft(), signal);
      const note = await api.read(saved.id, signal);
      show(toSummary(note));
    })
    .build();
}
// docs-snippet:end results-in-a-command

// docs-snippet:start results-in-a-loader
function summaryResource(api: NotesApi, id: string, hub: IMessageHub, dispatcher: IDispatcher) {
  return new AsyncResourceVM<string>({
    name: "summary",
    hub,
    dispatcher,
    loader: async (signal) => toSummary(await api.read(id, signal)),
  });
}
// docs-snippet:end results-in-a-loader

function fakeApi() {
  const notes = new Map<string, Note>();
  const log: string[] = [];
  let rejectReads = false;
  const api: NotesApi = {
    save(draft) {
      log.push("save");
      const id = `n${notes.size + 1}`;
      notes.set(id, { id, ...draft });
      return Promise.resolve({ id });
    },
    read(id) {
      log.push("read");
      if (rejectReads) return Promise.reject(new Error("gone"));
      const note = notes.get(id);
      if (note === undefined) return Promise.reject(new Error(`no note ${id}`));
      return Promise.resolve(note);
    },
  };
  return { api, log, failReads: () => void (rejectReads = true) };
}

describe("passing results between async steps (recipe)", () => {
  it("a command passes each result to the next step", async () => {
    const { api, log } = fakeApi();
    const shown: string[] = [];
    await saveAndSummarize(api, () => ({ title: "A", body: "abc" }), (s) => shown.push(s)).executeAsync();
    expect(log).toEqual(["save", "read"]);
    expect(shown).toEqual(["A: 3 chars"]);
  });

  it("a failing step rejects once and skips the rest", async () => {
    const { api, failReads } = fakeApi();
    failReads();
    const shown: string[] = [];
    const cmd = saveAndSummarize(api, () => ({ title: "A", body: "abc" }), (s) => shown.push(s));
    await expect(cmd.executeAsync()).rejects.toThrow("gone");
    expect(shown).toEqual([]);
  });

  it("a loader maps its result", async () => {
    const { api } = fakeApi();
    const saved = await api.save({ title: "A", body: "abc" }, new AbortController().signal);
    const resource = summaryResource(api, saved.id, new MessageHub(), RxDispatcher.immediate());
    await resource.load();
    expect(resource.state).toEqual({ status: AsyncResourceStatus.Ready, value: "A: 3 chars" });
    resource.dispose();
  });

  it("a failing loader becomes Error state and load still resolves", async () => {
    const { api, failReads } = fakeApi();
    const saved = await api.save({ title: "A", body: "abc" }, new AbortController().signal);
    failReads();
    const resource = summaryResource(api, saved.id, new MessageHub(), RxDispatcher.immediate());
    await resource.load();
    expect(resource.state.status).toBe(AsyncResourceStatus.Error);
    resource.dispose();
  });
});
