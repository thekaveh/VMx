/**
 * Executable form of the overlapping-pages recipe in
 * docs/content/primitives/builders-collections-tree-utilities.md (#390).
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVMOf,
  MessageHub,
  NullDispatcher,
  TokenPagedComposition,
  type TokenPage,
} from "../../src/index.js";

interface Note {
  readonly id: string;
  readonly title: string;
}

// docs-snippet:start keyed-pages
interface ModelPage<M, Token> {
  readonly models: readonly M[];
  readonly nextToken: Token | null;
}

/**
 * Builds a view-model only for a model whose key is new. A load skips keys
 * that the loaded items already hold. A refresh (token null) is a new first
 * page, so it skips only keys repeated inside that page.
 */
function skipLoadedKeys<M, VM, Token, K>(options: {
  readonly fetch: (token: Token | null) => Promise<ModelPage<M, Token>>;
  readonly keyOf: (model: M) => K;
  readonly loadedKeys: () => Iterable<K>;
  readonly create: (model: M) => VM;
}): (token: Token | null) => Promise<TokenPage<VM, Token>> {
  return async (token) => {
    const page = await options.fetch(token);
    const seen = new Set<K>(token === null ? [] : options.loadedKeys());
    const items: VM[] = [];
    for (const model of page.models) {
      const key = options.keyOf(model);
      if (seen.has(key)) continue;
      seen.add(key);
      items.push(options.create(model));
    }
    return { items, nextToken: page.nextToken };
  };
}
// docs-snippet:end keyed-pages

describe("overlapping token pages recipe", () => {
  function backend(pages: Record<string, ModelPage<Note, string>>) {
    const calls: (string | null)[] = [];
    return {
      calls,
      search: (token: string | null) => {
        calls.push(token);
        return Promise.resolve(pages[token ?? "first"]!);
      },
    };
  }

  it("skips a record that a later page repeats, and duplicates inside one page", async () => {
    const api = backend({
      first: { models: [{ id: "1", title: "a" }, { id: "2", title: "b" }, { id: "2", title: "b again" }], nextToken: "p2" },
      p2: { models: [{ id: "2", title: "b, edited" }, { id: "3", title: "c" }], nextToken: null },
    });
    const hub = new MessageHub();
    const dispatcher = NullDispatcher.INSTANCE;
    // docs-snippet:start keyed-pages-use
    const pager: TokenPagedComposition<ComponentVMOf<Note>, string> = new TokenPagedComposition(
      skipLoadedKeys({
        fetch: (token: string | null) => api.search(token),
        keyOf: (note: Note) => note.id,
        loadedKeys: () => pager.items.map((vm) => vm.model.id),
        create: (note: Note) => new ComponentVMOf({ name: `note-${note.id}`, model: note, hub, dispatcher }),
      }),
    );
    // docs-snippet:end keyed-pages-use
    await pager.loadMoreCommand.executeAsync();
    await pager.loadMoreCommand.executeAsync();
    expect(pager.items.map((vm) => vm.model.title)).toEqual(["a", "b", "c"]);
    expect(pager.hasMore).toBe(false);

    // A refresh starts a new first page: its keys are not checked against the
    // old accumulator.
    await pager.refreshCommand.executeAsync();
    expect(api.calls).toEqual([null, "p2", null]);
    expect(pager.items.map((vm) => vm.model.id)).toEqual(["1", "2"]);
  });
});
