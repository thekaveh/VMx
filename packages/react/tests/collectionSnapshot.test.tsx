import type { JSX } from "react";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  ComponentVM,
  CompositeVM,
  MessageHub,
  NullDispatcher,
  ObservableList,
} from "@thekaveh/vmx";
import { useObservableList, useVmCollection } from "../src/index.js";

const frames = new Map<number, FrameRequestCallback>();
let nextFrame = 1;

/** Stub requestAnimationFrame so a test decides when a frame runs. */
function stubFrames(): void {
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    const id = nextFrame;
    nextFrame += 1;
    frames.set(id, callback);
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    frames.delete(id);
  });
}

/** Run the stored frame callbacks once and clear them. */
function flush(): void {
  const pending = [...frames.values()];
  frames.clear();
  for (const callback of pending) callback(0);
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  frames.clear();
  nextFrame = 1;
});

describe("useObservableList and useVmCollection snapshots", () => {
  it("copies a list once for a burst of 1000 pushes", () => {
    const list = new ObservableList<number>();
    const toArray = vi.spyOn(list, "toArray");
    let renders = 0;
    function Probe(): JSX.Element {
      renders += 1;
      return <span data-testid="list">{useObservableList(list).length}</span>;
    }
    render(<Probe />);
    toArray.mockClear();
    renders = 0;

    act(() => {
      for (let i = 0; i < 1000; i += 1) list.push(i);
    });

    expect(toArray.mock.calls.length).toBeLessThanOrEqual(2);
    expect(renders).toBe(1);
    expect(screen.getByTestId("list").textContent).toBe("1000");
  });

  it("iterates a composite once for a burst of 200 adds", () => {
    const hub = new MessageHub();
    const collection = CompositeVM.create<ComponentVM>({
      name: "items",
      hub,
      dispatcher: NullDispatcher.INSTANCE,
      children: () => [],
    });
    collection.construct();
    let iterations = 0;
    const iterate = collection[Symbol.iterator].bind(collection);
    Object.defineProperty(collection, Symbol.iterator, {
      value: () => {
        iterations += 1;
        return iterate();
      },
    });
    function Probe(): JSX.Element {
      return <span data-testid="count">{useVmCollection(collection).length}</span>;
    }
    render(<Probe />);
    iterations = 0;

    act(() => {
      for (let i = 0; i < 200; i += 1) {
        collection.add(ComponentVM.create({ name: `item-${i}`, hub, dispatcher: NullDispatcher.INSTANCE }));
      }
    });

    expect(iterations).toBeLessThanOrEqual(2);
    expect(screen.getByTestId("count").textContent).toBe("200");
  });

  it("re-renders at most once per frame with schedule frame", () => {
    stubFrames();
    const list = new ObservableList<number>();
    let renders = 0;
    function Probe(): JSX.Element {
      renders += 1;
      return <span data-testid="list">{useObservableList(list, { schedule: "frame" }).length}</span>;
    }
    render(<Probe />);
    renders = 0;

    for (let i = 0; i < 1000; i += 1) {
      act(() => {
        list.push(i);
      });
    }
    expect(renders).toBe(0);

    act(() => {
      flush();
    });
    expect(renders).toBe(1);
    expect(screen.getByTestId("list").textContent).toBe("1000");
  });

  it("re-renders a composite at most once per frame with schedule frame", () => {
    stubFrames();
    const hub = new MessageHub();
    const collection = CompositeVM.create<ComponentVM>({
      name: "items",
      hub,
      dispatcher: NullDispatcher.INSTANCE,
      children: () => [],
    });
    collection.construct();
    let renders = 0;
    function Probe(): JSX.Element {
      renders += 1;
      return <span data-testid="count">{useVmCollection(collection, { schedule: "frame" }).length}</span>;
    }
    render(<Probe />);
    renders = 0;

    for (let i = 0; i < 200; i += 1) {
      act(() => {
        collection.add(ComponentVM.create({ name: `item-${i}`, hub, dispatcher: NullDispatcher.INSTANCE }));
      });
    }
    expect(renders).toBe(0);

    act(() => {
      flush();
    });
    expect(renders).toBe(1);
    expect(screen.getByTestId("count").textContent).toBe("200");
  });

  it("cancels the pending frame on unmount", () => {
    stubFrames();
    const list = new ObservableList<number>();
    function Probe(): JSX.Element {
      return <span>{useObservableList(list, { schedule: "frame" }).length}</span>;
    }
    const view = render(<Probe />);
    act(() => {
      list.push(1);
    });
    expect(frames.size).toBe(1);

    act(() => {
      view.unmount();
    });

    expect(frames.size).toBe(0);
  });

  it("cancels the pending frame on a source change and shows the new list", () => {
    stubFrames();
    const first = new ObservableList<number>();
    const second = new ObservableList<number>();
    second.push(7);
    second.push(8);
    function Probe({ list }: { readonly list: ObservableList<number> }): JSX.Element {
      return <span data-testid="list">{useObservableList(list, { schedule: "frame" }).join(",")}</span>;
    }
    const view = render(<Probe list={first} />);
    act(() => {
      first.push(1);
    });
    expect(frames.size).toBe(1);

    view.rerender(<Probe list={second} />);

    expect(frames.size).toBe(0);
    expect(screen.getByTestId("list").textContent).toBe("7,8");
  });

  it("renders at once with schedule frame when requestAnimationFrame is absent", () => {
    vi.stubGlobal("requestAnimationFrame", undefined);
    const list = new ObservableList<number>();
    function Probe(): JSX.Element {
      return <span data-testid="list">{useObservableList(list, { schedule: "frame" }).join(",")}</span>;
    }
    render(<Probe />);

    act(() => {
      list.push(1);
    });

    expect(screen.getByTestId("list").textContent).toBe("1");
  });
});
