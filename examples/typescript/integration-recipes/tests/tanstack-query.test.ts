import { QueryClient } from "@tanstack/query-core";
import { AsyncResourceStatus, MessageHub, NullDispatcher } from "@thekaveh/vmx";
import { afterEach, describe, expect, it } from "vitest";
import { NoteVM, type Note, type NotesApi } from "../src/tanstack-query/noteVM";

function api() {
  const calls: string[] = [];
  let fail = false;
  let version = 0;
  const notesApi: NotesApi = {
    fetchNote: (id) => {
      calls.push(id);
      version += 1;
      return fail
        ? Promise.reject(new Error("offline"))
        : Promise.resolve<Note>({ id, title: `v${version}` });
    },
  };
  return { notesApi, calls, failNext: () => (fail = true) };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("TanStack Query behind an AsyncResourceVM loader", () => {
  const clients: QueryClient[] = [];
  const client = () => {
    const c = new QueryClient();
    clients.push(c);
    return c;
  };
  afterEach(() => clients.splice(0).forEach((c) => c.clear()));
  const make = (c: QueryClient, a: NotesApi, id = "n1") =>
    new NoteVM(c, a, id, new MessageHub(), NullDispatcher.INSTANCE);

  it("a miss fetches; a fresh hit for a second resource does not", async () => {
    const c = client();
    const { notesApi, calls } = api();
    const first = make(c, notesApi);
    const second = make(c, notesApi);
    await first.resource.load();
    await second.resource.load();
    expect(calls).toEqual(["n1"]);
    expect(second.resource.state).toEqual({
      status: AsyncResourceStatus.Ready,
      value: { id: "n1", title: "v1" },
    });
    first.dispose();
    second.dispose();
  });

  it("an invalidation reloads every started resource of the key once", async () => {
    const c = client();
    const { notesApi, calls } = api();
    const first = make(c, notesApi);
    const second = make(c, notesApi);
    const idle = make(c, notesApi);
    await first.resource.load();
    await second.resource.load();
    await c.invalidateQueries({ queryKey: ["note", "n1"] });
    await settle();
    expect(calls).toEqual(["n1", "n1"]);
    expect(first.resource.state).toMatchObject({ value: { title: "v2" } });
    expect(second.resource.state).toMatchObject({ value: { title: "v2" } });
    expect(idle.resource.state.status).toBe(AsyncResourceStatus.Idle);
    [first, second, idle].forEach((vm) => vm.dispose());
  });

  it("a failed fetch is Error state", async () => {
    const c = client();
    const { notesApi, failNext } = api();
    failNext();
    const vm = make(c, notesApi);
    await vm.resource.load();
    expect(vm.resource.state.status).toBe(AsyncResourceStatus.Error);
    vm.dispose();
  });

  it("disposing one resource leaves the other and the client working", async () => {
    const c = client();
    const { notesApi, calls } = api();
    const first = make(c, notesApi);
    const second = make(c, notesApi);
    await first.resource.load();
    await second.resource.load();
    first.dispose();
    await c.invalidateQueries({ queryKey: ["note", "n1"] });
    await settle();
    expect(calls).toHaveLength(2);
    expect(second.resource.state).toMatchObject({ value: { title: "v2" } });
    expect(c.getQueryData(["note", "n1"])).toEqual({ id: "n1", title: "v2" });
    second.dispose();
  });

  it("a cancelled load does not cancel the shared request", async () => {
    const c = client();
    let resolveFetch!: (note: Note) => void;
    const slowApi: NotesApi = {
      fetchNote: () => new Promise<Note>((resolve) => (resolveFetch = resolve)),
    };
    const first = make(c, slowApi);
    const second = make(c, slowApi);
    const firstLoad = first.resource.load();
    const secondLoad = second.resource.load();
    first.resource.cancel();
    await firstLoad;
    expect(first.resource.state.status).toBe(AsyncResourceStatus.Idle);
    resolveFetch({ id: "n1", title: "shared" });
    await secondLoad;
    expect(second.resource.state).toMatchObject({ value: { title: "shared" } });
    first.dispose();
    second.dispose();
  });
});
