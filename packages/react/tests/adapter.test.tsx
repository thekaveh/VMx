import {
  Component,
  StrictMode,
  useInsertionEffect,
  useState,
  type JSX,
  type ReactNode,
} from "react";
import { flushSync } from "react-dom";
import { act, cleanup, render, screen } from "@testing-library/react";
import { hydrateRoot } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { BehaviorSubject, Observable, Subject } from "rxjs";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AsyncRelayCommand,
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVM,
  ComponentVMOf,
  CompositeCommand,
  CompositeVM,
  ConfirmationDecoratorCommand,
  DecoratorCommand,
  DerivedProperty,
  DiscriminatorVM,
  ExpandableState,
  FormVM,
  ForwardingComponentVM,
  ForwardingCompositeVM,
  HierarchicalVM,
  HierarchicalVMBuilder,
  MessageHub,
  NullDispatcher,
  ObservableDictionary,
  ObservableList,
  PropertyChangedMessage,
  RelayCommand,
  RelayCommandOf,
  RxDispatcher,
  ViewModelType,
  type HierarchicalVMConstructionContext,
  type IMessage,
  type ICommand,
  type ICommandOf,
  type IMessageHub,
} from "@thekaveh/vmx";

import {
  createVmxStore,
  shallowEqual,
  useAsyncResource,
  useCommand,
  useDerivedProperty,
  useObservableList,
  useObservableState,
  useParameterizedCommand,
  useVm,
  useVmChildren,
  useVmCollection,
  useVmx,
} from "../src/index.js";

afterEach(cleanup);

function modeled(hub: IMessageHub, model = 0): ComponentVMOf<number> {
  return ComponentVMOf.create({
    name: "value",
    hub,
    dispatcher: NullDispatcher.INSTANCE,
    model,
  });
}

/** Counts the live subscribers of a stream. */
function counting<T>(source: Observable<T>): { readonly stream: Observable<T>; count: number } {
  const counted = {
    count: 0,
    stream: new Observable<T>((subscriber) => {
      counted.count += 1;
      const inner = source.subscribe(subscriber);
      return () => {
        counted.count -= 1;
        inner.unsubscribe();
      };
    }),
  };
  return counted;
}

describe("createVmxStore and useVmx", () => {
  it("updates snapshots synchronously, coalesces notification, and disposes idempotently", async () => {
    const hub = new MessageHub();
    const store = createVmxStore(hub);
    const subscribe = store.subscribe;
    const initial = store.getSnapshot();
    expect(store.getSnapshot()).toBe(initial);
    expect(store.getServerSnapshot()).toBe(initial);
    const notify = vi.fn();
    const unsubscribe = subscribe(notify);
    expect(store.getSnapshot()).toBe(initial + 1);

    hub.send(PropertyChangedMessage.create({}, "test", "value"));
    expect(store.getSnapshot()).toBe(initial + 2);
    // A later message in the same drain still advances the snapshot, so a
    // synchronous render between the two messages cannot miss the second one.
    hub.send(PropertyChangedMessage.create({}, "test", "value"));
    expect(store.getSnapshot()).toBe(initial + 3);
    expect(notify).not.toHaveBeenCalled();
    await Promise.resolve();
    expect(store.getSnapshot()).toBe(initial + 3);
    expect(notify).toHaveBeenCalledTimes(1);
    expect(store.subscribe).toBe(subscribe);

    unsubscribe();
    store.dispose();
    store.dispose();
    hub.send(PropertyChangedMessage.create({}, "test", "value"));
    expect(store.getSnapshot()).toBe(initial + 3);
  });

  it("draws a change that arrives after a synchronous render in the same drain (#638)", async () => {
    const hub = new MessageHub();
    const store = createVmxStore(hub);
    const state = { count: 0 };
    let bump!: () => void;
    function Probe(): JSX.Element {
      const count = useVmx(store, () => state.count);
      const [, setTick] = useState(0);
      bump = () => setTick((tick) => tick + 1);
      return <span data-testid="same-drain">{count}</span>;
    }
    render(<Probe />);

    await act(async () => {
      state.count = 1;
      hub.send(PropertyChangedMessage.create({}, "test", "count"));
      // React renders and memoizes the selection before the drain's flush.
      flushSync(() => bump());
      state.count = 2;
      hub.send(PropertyChangedMessage.create({}, "test", "count"));
    });

    expect(screen.getByTestId("same-drain").textContent).toBe("2");
    store.dispose();
  });

  it("disconnects, reconnects, and treats repeated cleanup or post-dispose subscribe as safe", async () => {
    const hub = new MessageHub();
    const store = createVmxStore(hub);
    const first = store.subscribe(() => {});
    first();
    first();
    hub.send(PropertyChangedMessage.create({}, "test", "missed"));
    await Promise.resolve();
    expect(store.getSnapshot()).toBe(1);

    const notify = vi.fn();
    const second = store.subscribe(notify);
    expect(store.getSnapshot()).toBe(2);
    hub.send(PropertyChangedMessage.create({}, "test", "observed"));
    await Promise.resolve();
    expect(notify).toHaveBeenCalledTimes(1);
    second();
    store.dispose();
    store.subscribe(() => {})();
  });

  it("stops the rest of a pending flush once a listener disposes the store", async () => {
    const hub = new MessageHub();
    const store = createVmxStore(hub);
    const disposer = vi.fn(() => store.dispose());
    const later = vi.fn();
    store.subscribe(disposer);
    store.subscribe(later);
    hub.send(PropertyChangedMessage.create({}, "test", "value"));
    await Promise.resolve();
    // The disposer must run, so a flush that never happens cannot pass.
    expect(disposer).toHaveBeenCalledTimes(1);
    expect(later).not.toHaveBeenCalled();
  });

  it("catches a VM mutation between render and subscription installation", () => {
    const hub = new MessageHub();
    const vm = modeled(hub);
    const store = createVmxStore(hub);
    function Probe(): JSX.Element {
      return <span data-testid="commit-gap">{useVmx(store, () => vm.model)}</span>;
    }
    function InterleavedMutation(): null {
      useInsertionEffect(() => { vm.model = 1; }, []);
      return null;
    }
    render(<><Probe /><InterleavedMutation /></>);
    expect(screen.getByTestId("commit-gap").textContent).toBe("1");
  });

  it("shares one hub subscription and tears it down across StrictMode mounts", () => {
    const messages = new Subject<IMessage>();
    let subscriptions = 0;
    const hub: IMessageHub = {
      messages: new Observable((subscriber) => {
        subscriptions += 1;
        const inner = messages.subscribe(subscriber);
        return () => {
          subscriptions -= 1;
          inner.unsubscribe();
        };
      }),
      send: (message) => messages.next(message),
    };
    const store = createVmxStore(hub);
    function Probe(): JSX.Element {
      useVmx(store, () => "stable");
      return <span>ready</span>;
    }

    const mounted = render(<StrictMode><Probe /><Probe /></StrictMode>);
    expect(subscriptions).toBe(1);
    mounted.unmount();
    expect(subscriptions).toBe(0);
  });

  it("suppresses unrelated renders and coalesces a hub batch to final selector state", async () => {
    const hub = new MessageHub();
    const vm = modeled(hub);
    const store = createVmxStore(hub);
    const renders = vi.fn();
    function Probe(): JSX.Element {
      const value = useVmx(store, () => vm.model);
      renders(value);
      return <span data-testid="selected">{value}</span>;
    }
    render(<Probe />);
    await act(async () => {
      hub.send(PropertyChangedMessage.create({}, "other", "value"));
      await Promise.resolve();
    });
    expect(renders).toHaveBeenCalledTimes(1);

    await act(async () => {
      hub.batch(() => {
        vm.model = 1;
        vm.model = 2;
      });
      await Promise.resolve();
    });
    expect(screen.getByTestId("selected").textContent).toBe("2");
    expect(renders).toHaveBeenCalledTimes(2);
  });

  it("uses stable server snapshots without subscribing during SSR", () => {
    const messages = new Subject<IMessage>();
    let subscriptions = 0;
    const hub: IMessageHub = {
      messages: new Observable((subscriber) => {
        subscriptions += 1;
        const inner = messages.subscribe(subscriber);
        return () => {
          subscriptions -= 1;
          inner.unsubscribe();
        };
      }),
      send: (message) => messages.next(message),
    };
    const store = createVmxStore(hub);
    function Probe(): JSX.Element {
      return <span>{useVmx(store, () => "server")}</span>;
    }
    expect(renderToString(<Probe />)).toContain("server");
    expect(subscriptions).toBe(0);
  });

  it("selects FormVM state through the shared hub store", async () => {
    const hub = new MessageHub();
    const form = new FormVM({ initial: { title: "draft" }, persister: async () => {}, hub });
    const store = createVmxStore(hub);
    function Probe(): JSX.Element {
      return <span>{useVmx(store, () => form.model.title)}</span>;
    }
    const mounted = render(<Probe />);
    await act(async () => {
      form.setModel({ title: "ready" });
      await Promise.resolve();
    });
    expect(mounted.container.textContent).toBe("ready");
  });

  it("hydrates the same server snapshot without a mismatch", async () => {
    const store = createVmxStore(new MessageHub());
    function Probe(): JSX.Element {
      return <span>{useVmx(store, () => "hydrated")}</span>;
    }
    const container = document.createElement("div");
    container.innerHTML = renderToString(<Probe />);
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    let root: ReturnType<typeof hydrateRoot> | undefined;
    await act(async () => {
      root = hydrateRoot(container, <Probe />);
      await Promise.resolve();
    });
    expect(container.textContent).toBe("hydrated");
    expect(error).not.toHaveBeenCalled();
    await act(async () => root?.unmount());
    error.mockRestore();
  });

  it("hydrates whole-VM useVm without a mismatch and then follows the VM", async () => {
    const hub = new MessageHub();
    const vm = modeled(hub, 4);
    function Probe(): JSX.Element {
      return <span>{useVm(vm).model}</span>;
    }
    const container = document.createElement("div");
    container.innerHTML = renderToString(<Probe />);
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    let root: ReturnType<typeof hydrateRoot> | undefined;
    await act(async () => {
      root = hydrateRoot(container, <Probe />);
      await Promise.resolve();
    });
    expect(container.textContent).toBe("4");
    expect(error).not.toHaveBeenCalled();
    await act(async () => { vm.model = 5; await Promise.resolve(); });
    expect(container.textContent).toBe("5");
    await act(async () => root?.unmount());
    error.mockRestore();
  });

  it("re-renders a composite snapshot after a membership change on the hub (ADR-0142)", async () => {
    const hub = new MessageHub();
    const collection = CompositeVM.create<ComponentVM>({
      name: "items",
      hub,
      dispatcher: NullDispatcher.INSTANCE,
      children: () => [],
    });
    collection.construct();
    const store = createVmxStore(hub);
    function Probe(): JSX.Element {
      return <span data-testid="hub-count">{useVmx(store, () => collection.count)}</span>;
    }
    render(<Probe />);
    expect(screen.getByTestId("hub-count").textContent).toBe("0");

    await act(async () => {
      collection.add(ComponentVM.create({ name: "added", hub, dispatcher: NullDispatcher.INSTANCE }));
      await Promise.resolve();
    });

    expect(screen.getByTestId("hub-count").textContent).toBe("1");
    store.dispose();
  });
});

describe("VM and value hooks", () => {
  it("re-renders useVm only for its sender and supports selector equality", async () => {
    const hub = new MessageHub();
    const vm = modeled(hub);
    const other = modeled(hub, 10);
    const wholeRenders = vi.fn();
    const selectorRenders = vi.fn();
    function WholeProbe(): JSX.Element {
      const live = useVm(vm);
      wholeRenders(live.model);
      return <span>{live.model}</span>;
    }
    function SelectorProbe(): JSX.Element {
      const parity = useVm(vm, (source) => source.model % 2);
      selectorRenders(parity);
      return <span>{parity}</span>;
    }
    render(<><WholeProbe /><SelectorProbe /></>);
    const wholeBaseline = wholeRenders.mock.calls.length;
    const selectorBaseline = selectorRenders.mock.calls.length;
    await act(async () => { other.model = 11; await Promise.resolve(); });
    expect(wholeRenders).toHaveBeenCalledTimes(wholeBaseline);
    await act(async () => { vm.model = 2; await Promise.resolve(); });
    expect(wholeRenders).toHaveBeenCalledTimes(wholeBaseline + 1);
    expect(selectorRenders).toHaveBeenCalledTimes(selectorBaseline);
    await act(async () => { vm.model = 3; await Promise.resolve(); });
    expect(selectorRenders).toHaveBeenCalledTimes(selectorBaseline + 1);
  });

  it("re-renders whole-VM useVm bound to a forwarding decorator", async () => {
    const inner = modeled(new MessageHub());
    const decorator = new ForwardingComponentVM(inner);
    function Probe(): JSX.Element {
      return <span data-testid="decorated-whole">{useVm(decorator).model}</span>;
    }
    render(<Probe />);
    expect(screen.getByTestId("decorated-whole").textContent).toBe("0");

    await act(async () => { decorator.model = 5; await Promise.resolve(); });

    expect(decorator.model).toBe(5);
    expect(screen.getByTestId("decorated-whole").textContent).toBe("5");
  });

  it("re-renders a useVm selector bound to a forwarding decorator", async () => {
    const inner = modeled(new MessageHub());
    const decorator = new ForwardingComponentVM(inner);
    function Probe(): JSX.Element {
      return <span data-testid="decorated-selector">{useVm(decorator, (d) => d.model)}</span>;
    }
    render(<Probe />);

    await act(async () => { decorator.model = 3; await Promise.resolve(); });
    expect(screen.getByTestId("decorated-selector").textContent).toBe("3");

    await act(async () => { inner.model = 4; await Promise.resolve(); });
    expect(screen.getByTestId("decorated-selector").textContent).toBe("4");
  });

  it("re-renders whole-VM useVm bound to a forwarding composite decorator", async () => {
    const hub = new MessageHub();
    const dispatcher = RxDispatcher.immediate();
    const first = ComponentVM.builder().name("first").services(hub, dispatcher).build();
    const second = ComponentVM.builder().name("second").services(hub, dispatcher).build();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite").services(hub, dispatcher).children(() => [first, second]).build();
    composite.construct();
    const decorator = new ForwardingCompositeVM(composite);
    function Probe(): JSX.Element {
      return <span data-testid="decorated-composite">{useVm(decorator).current?.name ?? "none"}</span>;
    }
    render(<Probe />);
    expect(screen.getByTestId("decorated-composite").textContent).toBe("none");

    await act(async () => { composite.current = second; await Promise.resolve(); });

    expect(screen.getByTestId("decorated-composite").textContent).toBe("second");
  });

  it("re-renders whole-VM useVm bound to a decorator around another decorator", async () => {
    const inner = modeled(new MessageHub());
    const outer = new ForwardingComponentVM(new ForwardingComponentVM(inner));
    function Probe(): JSX.Element {
      return <span data-testid="decorated-nested">{useVm(outer).model}</span>;
    }
    render(<Probe />);

    await act(async () => { inner.model = 7; await Promise.resolve(); });

    expect(screen.getByTestId("decorated-nested").textContent).toBe("7");
  });

  it("ends the wrappedBase chain at a throwing getter or a cycle", async () => {
    const hub = new MessageHub();
    const other = modeled(hub);
    const throwing = {
      hub,
      label: "throwing",
      get wrappedBase(): never { throw new TypeError("not a ComponentVMBase"); },
    };
    const cyclic: { hub: IMessageHub; label: string; wrappedBase?: object } = { hub, label: "cyclic" };
    cyclic.wrappedBase = cyclic;
    const renders = vi.fn();
    function Probe({ value }: { value: { hub: IMessageHub; label: string } }): JSX.Element {
      const live = useVm(value);
      renders(live.label);
      return <span>{live.label}</span>;
    }
    render(<><Probe value={throwing} /><Probe value={cyclic} /></>);
    const baseline = renders.mock.calls.length;

    await act(async () => { other.model = 1; await Promise.resolve(); });
    expect(renders).toHaveBeenCalledTimes(baseline);

    await act(async () => {
      hub.send(PropertyChangedMessage.create(throwing, "label", "label"));
      hub.send(PropertyChangedMessage.create(cyclic, "label", "label"));
      await Promise.resolve();
    });
    expect(renders).toHaveBeenCalledTimes(baseline + 2);
  });

  it("re-renders a useVm composite count selector after add (#1357)", async () => {
    const hub = new MessageHub();
    const composite = CompositeVM.create<ComponentVM>({
      name: "items",
      hub,
      dispatcher: NullDispatcher.INSTANCE,
      children: () => [],
    });
    composite.construct();
    function Probe(): JSX.Element {
      return <span data-testid="use-vm-count">{useVm(composite, (c) => c.count)}</span>;
    }
    render(<Probe />);
    expect(screen.getByTestId("use-vm-count").textContent).toBe("0");

    await act(async () => {
      composite.add(ComponentVM.create({ name: "child", hub, dispatcher: NullDispatcher.INSTANCE }));
      await Promise.resolve();
    });

    expect(screen.getByTestId("use-vm-count").textContent).toBe("1");
    composite.dispose();
  });

  it("re-renders whole-VM useVm on a lifecycle status change", async () => {
    const vm = modeled(new MessageHub());
    const renders = vi.fn();
    function Probe(): JSX.Element {
      const live = useVm(vm);
      renders(live.status);
      return <span>{String(live.status)}</span>;
    }
    render(<Probe />);
    const baseline = renders.mock.calls.length;
    await act(async () => { vm.construct(); await Promise.resolve(); });
    expect(renders.mock.calls.length).toBeGreaterThan(baseline);
    expect(renders.mock.calls.at(-1)?.[0]).toBe(vm.status);
  });

  it("catches a focused VM mutation between render and subscription installation", () => {
    const vm = modeled(new MessageHub());
    function Probe(): JSX.Element {
      return <span data-testid="vm-gap">{useVm(vm).model}</span>;
    }
    function InterleavedMutation(): null {
      useInsertionEffect(() => { vm.model = 1; }, []);
      return null;
    }
    render(<><Probe /><InterleavedMutation /></>);
    expect(screen.getByTestId("vm-gap").textContent).toBe("1");
  });

  it("catches a VM mutation between render and subscription on a completed hub", () => {
    const messages = new Subject<IMessage>();
    const hub: IMessageHub = {
      messages: messages.asObservable(),
      send: (message) => messages.next(message),
    };
    messages.complete();
    const vm = modeled(hub);
    function Probe(): JSX.Element {
      return <span data-testid="done-gap">{useVm(vm).model}</span>;
    }
    function InterleavedMutation(): null {
      useInsertionEffect(() => { vm.model = 1; }, []);
      return null;
    }
    render(<><Probe /><InterleavedMutation /></>);
    expect(screen.getByTestId("done-gap").textContent).toBe("1");
  });

  it("renders whole-VM useVm once on a quiet mount and once per quiet switch", () => {
    const hub = new MessageHub();
    const first = modeled(hub);
    const second = modeled(hub, 5);
    let renders = 0;
    function Probe({ vm }: { vm: ComponentVMOf<number> }): JSX.Element {
      renders += 1;
      return <span>{useVm(vm).model}</span>;
    }
    const mounted = render(<Probe vm={first} />);
    expect(renders).toBe(1);
    renders = 0;
    mounted.rerender(<Probe vm={second} />);
    expect(renders).toBe(1);
  });

  it("adds no whole-VM render for another VM's message between render and subscription", () => {
    const hub = new MessageHub();
    const vm = modeled(hub);
    const other = modeled(hub, 10);
    let renders = 0;
    function Probe(): JSX.Element {
      renders += 1;
      return <span>{useVm(vm).model}</span>;
    }
    function OtherMutation(): null {
      useInsertionEffect(() => { other.model = 11; }, []);
      return null;
    }
    render(<><Probe /><OtherMutation /></>);
    expect(renders).toBe(1);
  });

  it("ignores a hub message whose sender is not an object", () => {
    const messages = new Subject<IMessage>();
    const hub: IMessageHub = {
      messages: messages.asObservable(),
      send: (message) => messages.next(message),
    };
    const vm = modeled(hub);
    let renders = 0;
    function Probe(): JSX.Element {
      renders += 1;
      return <span>{useVm(vm).model}</span>;
    }
    render(<Probe />);
    const baseline = renders;
    act(() => { messages.next({ senderName: "stray", sender: 5 }); });
    expect(renders).toBe(baseline);
  });

  it("leaves no hub subscription from a whole-VM useVm server render", () => {
    const messages = new Subject<IMessage>();
    let subscriptions = 0;
    const hub: IMessageHub = {
      messages: new Observable((subscriber) => {
        subscriptions += 1;
        const inner = messages.subscribe(subscriber);
        return () => {
          subscriptions -= 1;
          inner.unsubscribe();
        };
      }),
      send: (message) => messages.next(message),
    };
    const vm = modeled(hub, 7);
    function Probe(): JSX.Element {
      return <span>{useVm(vm).model}</span>;
    }
    expect(renderToString(<Probe />)).toContain("7");
    expect(subscriptions).toBe(0);
  });

  it("bounds the hub subscription that an uncommitted whole-VM render leaves", async () => {
    const messages = new Subject<IMessage>();
    let subscriptions = 0;
    const hub: IMessageHub = {
      messages: new Observable((subscriber) => {
        subscriptions += 1;
        const inner = messages.subscribe(subscriber);
        return () => {
          subscriptions -= 1;
          inner.unsubscribe();
        };
      }),
      send: (message) => messages.next(message),
    };
    const vm = modeled(hub, 7);
    class Boundary extends Component<{ children: ReactNode }, { failed: boolean }> {
      override state = { failed: false };
      static getDerivedStateFromError(): { failed: boolean } {
        return { failed: true };
      }
      override render(): ReactNode {
        return this.state.failed ? <span>failed</span> : this.props.children;
      }
    }
    function Throws(): JSX.Element {
      useVm(vm);
      throw new Error("render failed");
    }
    function Probe(): JSX.Element {
      return <span>{useVm(vm).model}</span>;
    }
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
    try {
      render(<Boundary><Throws /></Boundary>);
    } finally {
      consoleError.mockRestore();
    }
    expect(screen.getByText("failed")).toBeTruthy();
    await Promise.resolve();
    // The render-time tracker of the uncommitted render stays: one per hub.
    expect(subscriptions).toBe(1);

    const mounted = render(<Probe />);
    expect(subscriptions).toBe(2);
    mounted.unmount();
    await Promise.resolve();
    // The next whole-VM unmount on that hub releases the tracker.
    expect(subscriptions).toBe(0);
  });

  it("supports the rules-of-hooks-safe conditional child pattern", () => {
    const hub = new MessageHub();
    const vm = modeled(hub);
    function Bound({ value }: { value: ComponentVMOf<number> }): JSX.Element {
      return <span data-testid="conditional">{useVm(value).model}</span>;
    }
    function Parent({ value }: { value: ComponentVMOf<number> | null }): JSX.Element {
      return value === null ? <span>empty</span> : <Bound value={value} />;
    }
    const mounted = render(<Parent value={null} />);
    mounted.rerender(<Parent value={vm} />);
    expect(screen.getByTestId("conditional").textContent).toBe("0");
    mounted.rerender(<Parent value={null} />);
    expect(screen.queryByTestId("conditional")).toBeNull();
  });

  it("observes DerivedProperty and AsyncResourceVM without polling", async () => {
    const source = new BehaviorSubject(1);
    const derived = new DerivedProperty(source);
    const resource = new AsyncResourceVM({
      name: "resource",
      loader: async () => "loaded",
      hub: new MessageHub(),
      dispatcher: NullDispatcher.INSTANCE,
    });
    function Probe(): JSX.Element {
      const value = useDerivedProperty(derived);
      const state = useAsyncResource(resource);
      return <span data-testid="resource">{value}:{state.status}</span>;
    }
    render(<Probe />);
    await act(async () => { source.next(2); await Promise.resolve(); });
    expect(screen.getByTestId("resource").textContent).toBe("2:Idle");
    await act(async () => { await resource.load(); await Promise.resolve(); });
    expect(screen.getByTestId("resource").textContent).toBe(`2:${AsyncResourceStatus.Ready}`);
  });

  it("returns undefined for an unseeded DerivedProperty", () => {
    const property = new DerivedProperty<number>(new Observable(() => {}));
    function Probe(): JSX.Element {
      return <span>{String(useDerivedProperty(property))}</span>;
    }
    expect(render(<Probe />).container.textContent).toBe("undefined");
  });
});

describe("command and collection hooks", () => {
  it("tracks command state and returns a stable execute callback", () => {
    let allowed = false;
    const task = vi.fn();
    const command = RelayCommand.builder().predicate(() => allowed).task(task).build();
    const renders = vi.fn();
    let firstExecute: (() => void) | undefined;
    let latestExecute: (() => void) | undefined;
    function Probe(): JSX.Element {
      const binding = useCommand(command);
      firstExecute ??= binding.execute;
      latestExecute = binding.execute;
      renders(binding.canExecute);
      return <button disabled={!binding.canExecute} onClick={binding.execute}>run</button>;
    }
    render(<Probe />);
    allowed = true;
    act(() => command.raiseCanExecuteChanged());
    const button = screen.getByRole("button");
    expect((button as HTMLButtonElement).disabled).toBe(false);
    expect(firstExecute).toBe(latestExecute);
    act(() => button.click());
    expect(task).toHaveBeenCalledTimes(1);
    expect(renders).toHaveBeenCalledTimes(2);
  });

  it("re-renders the blocked reason when only the reason changes", () => {
    let reason: string | null = "a";
    const command = RelayCommand.builder().blockedReason(() => reason).task(() => {}).build();
    function Probe(): JSX.Element {
      const binding = useCommand(command);
      return <p>{binding.blockedReason ?? "ready"}</p>;
    }
    render(<Probe />);
    expect(screen.getByText("a")).toBeTruthy();
    reason = "b";
    act(() => command.raiseCanExecuteChanged());
    expect(screen.getByText("b")).toBeTruthy();
  });

  it("does not re-render when a notification leaves the reason and canExecute unchanged", () => {
    const command = RelayCommand.builder().blockedReason(() => "busy").task(() => {}).build();
    const renders = vi.fn();
    function Probe(): JSX.Element {
      const binding = useCommand(command);
      renders(binding.blockedReason);
      return <p>{binding.blockedReason}</p>;
    }
    render(<Probe />);
    const before = renders.mock.calls.length;
    act(() => command.raiseCanExecuteChanged());
    expect(renders.mock.calls.length).toBe(before);
  });

  it("holds one canExecuteChanged subscription while mounted", () => {
    const changed = counting(new Subject<void>());
    const command: ICommand = {
      canExecute: () => false,
      blockedReason: () => "busy",
      execute: () => {},
      canExecuteChanged: changed.stream,
    };
    function Probe(): JSX.Element {
      const binding = useCommand(command);
      return <p>{`${binding.canExecute} ${binding.blockedReason}`}</p>;
    }
    const mounted = render(<Probe />);
    expect(screen.getByText("false busy")).toBeTruthy();
    expect(changed.count).toBe(1);
    mounted.unmount();
    expect(changed.count).toBe(0);
  });

  it("keeps an empty blocked reason apart from no reason", () => {
    const command = RelayCommand.builder().blockedReason(() => "").task(() => {}).build();
    function Probe(): JSX.Element {
      return <p>{JSON.stringify(useCommand(command).blockedReason)}</p>;
    }
    render(<Probe />);
    expect(screen.getByText('""')).toBeTruthy();
  });

  it("gives a null blocked reason to a command without blockedReason", () => {
    const changes = new Subject<void>();
    const command: ICommand = {
      canExecute: () => true,
      execute: () => {},
      canExecuteChanged: changes.asObservable(),
    };
    function Probe(): JSX.Element {
      const binding = useCommand(command);
      return <p>{binding.blockedReason === null ? "none" : "some"}</p>;
    }
    render(<Probe />);
    expect(screen.getByText("none")).toBeTruthy();
  });

  it("reports each failure on the command's errors channel to onError", async () => {
    const command = AsyncRelayCommand.builder()
      .task(async () => { throw new Error("disk full"); })
      .build();
    const failures: unknown[] = [];
    function Probe(): JSX.Element {
      const binding = useCommand(command, { onError: (error) => failures.push(error) });
      return <button onClick={binding.execute}>run</button>;
    }
    render(<Probe />);
    const button = screen.getByRole("button");

    await act(async () => { button.click(); await new Promise((resolve) => setTimeout(resolve, 0)); });
    await act(async () => { button.click(); await new Promise((resolve) => setTimeout(resolve, 0)); });

    expect(failures).toHaveLength(2);
    expect((failures[0] as Error).message).toBe("disk full");
  });

  it("calls the latest onError and stops observing errors after unmount", async () => {
    const command = AsyncRelayCommand.builder()
      .task(async () => { throw new Error("disk full"); })
      .build();
    const first = vi.fn();
    const second = vi.fn();
    function Probe({ onError }: { onError: (error: unknown) => void }): JSX.Element {
      useCommand(command, { onError });
      return <span>bound</span>;
    }
    const view = render(<Probe onError={first} />);
    view.rerender(<Probe onError={second} />);

    await act(async () => { command.execute(); await new Promise((resolve) => setTimeout(resolve, 0)); });
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledTimes(1);

    view.unmount();
    command.execute();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(second).toHaveBeenCalledTimes(1);
  });

  it("binds a command without an errors channel when onError is given", () => {
    const task = vi.fn();
    const command = RelayCommand.builder().task(task).build();
    const onError = vi.fn();
    function Probe(): JSX.Element {
      const binding = useCommand(command, { onError });
      return <button disabled={!binding.canExecute} onClick={binding.execute}>run</button>;
    }
    render(<Probe />);
    act(() => screen.getByRole("button").click());

    expect(task).toHaveBeenCalledTimes(1);
    expect(onError).not.toHaveBeenCalled();
  });

  it("renders a disposed async command as disabled", () => {
    const command = AsyncRelayCommand.builder().task(async () => {}).build();
    function Probe(): JSX.Element {
      const binding = useCommand(command);
      return <button disabled={!binding.canExecute}>run</button>;
    }
    render(<Probe />);
    const button = screen.getByRole("button") as HTMLButtonElement;
    expect(button.disabled).toBe(false);

    act(() => command.dispose());

    expect(command.canExecute()).toBe(false);
    expect(button.disabled).toBe(true);
  });

  it.each([
    ["DecoratorCommand", (inner: RelayCommand) => new DecoratorCommand(inner)],
    ["CompositeCommand", (inner: RelayCommand) => new CompositeCommand(inner)],
    [
      "ConfirmationDecoratorCommand",
      (inner: RelayCommand) => new ConfirmationDecoratorCommand(inner, () => Promise.resolve(true)),
    ],
  ])("renders a disposed %s as disabled while its inner command stays live", (_name, wrap) => {
    const inner = RelayCommand.builder().task(() => {}).build();
    const command = wrap(inner);
    function Probe(): JSX.Element {
      const binding = useCommand(command);
      return <button disabled={!binding.canExecute}>run</button>;
    }
    render(<Probe />);
    const button = screen.getByRole("button") as HTMLButtonElement;
    expect(button.disabled).toBe(false);

    act(() => command.dispose());

    expect(inner.canExecute()).toBe(true);
    expect(button.disabled).toBe(true);
  });

  it.each([
    ["DecoratorCommand", (inner: AsyncRelayCommand) => new DecoratorCommand(inner)],
    ["CompositeCommand", (inner: AsyncRelayCommand) => new CompositeCommand(inner)],
    [
      "ConfirmationDecoratorCommand",
      (inner: AsyncRelayCommand) => new ConfirmationDecoratorCommand(inner, () => Promise.resolve(true)),
    ],
  ])("renders a %s as disabled when only its async inner command is disposed", (_name, wrap) => {
    const inner = AsyncRelayCommand.builder().task(async () => {}).build();
    const command = wrap(inner);
    function Probe(): JSX.Element {
      const binding = useCommand(command);
      return <button disabled={!binding.canExecute}>run</button>;
    }
    render(<Probe />);
    const button = screen.getByRole("button") as HTMLButtonElement;
    expect(button.disabled).toBe(false);

    act(() => inner.dispose());

    expect(button.disabled).toBe(true);
  });

  it("re-renders a whole-VM binding for tree-structure changes", () => {
    class Node extends HierarchicalVM<string, Node> {
      constructor(context: HierarchicalVMConstructionContext<string, Node>) {
        super(context);
      }

      override get type(): ViewModelType {
        return ViewModelType.Component;
      }
    }
    const hub = new MessageHub();
    const node = (model: string): Node =>
      new HierarchicalVMBuilder<string, Node>()
        .model(model)
        .childrenFactory(() => [])
        .services(hub, RxDispatcher.immediate())
        .vmFactory((context) => new Node(context))
        .build();
    const root = node("root");
    function Probe(): JSX.Element {
      const count = useVm(root, (current) => current.children.length);
      return <span data-testid="count">{count}</span>;
    }
    render(<Probe />);
    expect(screen.getByTestId("count").textContent).toBe("0");

    act(() => root.addChild(node("child")));

    expect(screen.getByTestId("count").textContent).toBe("1");
  });

  it("keeps ObservableList snapshots stable and emits one render for a batch", () => {
    const list = new ObservableList<number>();
    const snapshots: number[][] = [];
    function Probe(): JSX.Element {
      const items = useObservableList(list);
      snapshots.push([...items]);
      return <span data-testid="list">{items.join(",")}</span>;
    }
    render(<Probe />);
    act(() => list.withBatch(() => { list.push(1); list.push(2); }));
    expect(screen.getByTestId("list").textContent).toBe("1,2");
    expect(snapshots).toHaveLength(2);
  });

  it("publishes same-length replacements while preserving unaffected identity", () => {
    const first = { id: "first" };
    const second = { id: "second" };
    const replacement = { id: "replacement" };
    const list = new ObservableList<{ readonly id: string }>();
    list.withBatch(() => { list.push(first); list.push(second); });
    const renders = vi.fn();
    let latest: readonly { readonly id: string }[] = [];
    function Probe(): JSX.Element {
      latest = useObservableList(list);
      renders(latest);
      return <span>{latest.map((item) => item.id).join(",")}</span>;
    }
    render(<Probe />);
    const initial = latest;
    act(() => list.replace(1, replacement));
    expect(latest).not.toBe(initial);
    expect(latest[0]).toBe(first);
    expect(latest[1]).toBe(replacement);
    expect(renders).toHaveBeenCalledTimes(2);
  });

  it("catches a list mutation between render and subscription installation", () => {
    const list = new ObservableList<number>();
    function Probe(): JSX.Element {
      return <span data-testid="list-gap">{useObservableList(list).join(",")}</span>;
    }
    function InterleavedMutation(): null {
      useInsertionEffect(() => { list.push(1); }, []);
      return null;
    }
    render(<><Probe /><InterleavedMutation /></>);
    expect(screen.getByTestId("list-gap").textContent).toBe("1");
  });

  it("subscribes useObservableList once, to collectionChanged, and to no granular stream", () => {
    const list = new ObservableList<number>();
    const streamReads: string[] = [];
    for (const name of ["itemAdded", "itemRemoved", "itemReplaced", "reset", "collectionChanged"] as const) {
      const stream = list[name];
      Object.defineProperty(list, name, {
        get: () => {
          streamReads.push(name);
          return stream;
        },
      });
    }
    function Probe(): JSX.Element {
      return <span data-testid="list-streams">{useObservableList(list).join(",")}</span>;
    }
    render(<Probe />);
    expect(streamReads).toEqual(["collectionChanged"]);
    act(() => list.push(1));
    expect(screen.getByTestId("list-streams").textContent).toBe("1");
  });

  it("binds the read-only key view of ObservableDictionary without a cast", () => {
    const dictionary = new ObservableDictionary<string, number, string>();
    function Keys(): JSX.Element {
      return <span data-testid="keys">{useObservableList(dictionary.keys1).join(",")}</span>;
    }
    render(<Keys />);
    act(() => dictionary.add("a", 1, "x"));
    expect(screen.getByTestId("keys").textContent).toBe("a");
  });

  it("returns one shared frozen empty array for a null list", () => {
    const seen: (readonly number[])[] = [];
    function Probe(): JSX.Element {
      seen.push(useObservableList<number>(null));
      return <span data-testid="null-list">{seen.length}</span>;
    }
    const mounted = render(<Probe />);
    mounted.rerender(<Probe />);
    expect(seen).toHaveLength(2);
    expect(seen[0]).toBe(seen[1]);
    expect(Object.isFrozen(seen[0])).toBe(true);
    expect(seen[0]).toEqual([]);
  });

  it("returns the same frozen empty array for a null VM collection", () => {
    const seen: (readonly ComponentVM[])[] = [];
    function Probe(): JSX.Element {
      seen.push(useVmCollection<ComponentVM>(null));
      return <span data-testid="null-collection">{seen.length}</span>;
    }
    const mounted = render(<Probe />);
    mounted.rerender(<Probe />);
    expect(seen).toHaveLength(2);
    expect(seen[0]).toBe(seen[1]);
    expect(Object.isFrozen(seen[0])).toBe(true);
    expect(seen[0]).toEqual([]);
  });

  it("re-renders useObservableState once per effective change of a hub-less state", () => {
    const state = new ExpandableState();
    const renders = vi.fn();
    function Probe(): JSX.Element {
      const open = useObservableState(state, (s) => s.isExpandedChanged, (s) => s.isExpanded);
      renders(open);
      return <span data-testid="open">{String(open)}</span>;
    }
    render(<Probe />);
    expect(screen.getByTestId("open").textContent).toBe("false");
    act(() => state.expand());
    expect(screen.getByTestId("open").textContent).toBe("true");
    const rendersAfterExpand = renders.mock.calls.length;
    act(() => state.expand());
    expect(renders).toHaveBeenCalledTimes(rendersAfterExpand);
  });

  it("catches a hub-less state change made between render and subscription", () => {
    const mode = new DiscriminatorVM<string>("list");
    function Probe(): JSX.Element {
      const key = useObservableState(mode, (m) => m.activeChanged, (m) => m.activeKey);
      return <span data-testid="mode">{key}</span>;
    }
    function InterleavedChange(): null {
      useInsertionEffect(() => { mode.setActiveKey("grid"); }, []);
      return null;
    }
    render(<><Probe /><InterleavedChange /></>);
    expect(screen.getByTestId("mode").textContent).toBe("grid");
    act(() => mode.setActiveKey("table"));
    expect(screen.getByTestId("mode").textContent).toBe("table");
  });

  it("returns null from useObservableState for a null source", () => {
    function Probe(): JSX.Element {
      const key = useObservableState<DiscriminatorVM<string>, string>(
        null,
        (m) => m.activeChanged,
        (m) => m.activeKey,
      );
      return <span data-testid="null-state">{String(key)}</span>;
    }
    render(<Probe />);
    expect(screen.getByTestId("null-state").textContent).toBe("null");
  });

  it("preserves VM identity and order across collection moves", () => {
    const hub = new MessageHub();
    const first = ComponentVM.create({ name: "first", hub, dispatcher: NullDispatcher.INSTANCE });
    const second = ComponentVM.create({ name: "second", hub, dispatcher: NullDispatcher.INSTANCE });
    const collection = CompositeVM.create<ComponentVM>({
      name: "items",
      hub,
      dispatcher: NullDispatcher.INSTANCE,
      children: () => [first, second],
    });
    collection.construct();
    let latest: readonly ComponentVM[] = [];
    function Probe(): JSX.Element {
      latest = useVmCollection(collection);
      return <span data-testid="vms">{latest.map((item) => item.name).join(",")}</span>;
    }
    render(<Probe />);
    act(() => collection.move(0, 1));
    expect(screen.getByTestId("vms").textContent).toBe("second,first");
    expect(latest[0]).toBe(second);
    expect(latest[1]).toBe(first);
  });

  it("catches a VM collection mutation between render and subscription installation", () => {
    const hub = new MessageHub();
    const first = ComponentVM.create({ name: "first", hub, dispatcher: NullDispatcher.INSTANCE });
    const collection = CompositeVM.create<ComponentVM>({
      name: "items",
      hub,
      dispatcher: NullDispatcher.INSTANCE,
      children: () => [],
    });
    collection.construct();
    function Probe(): JSX.Element {
      return <span data-testid="collection-gap">{useVmCollection(collection).length}</span>;
    }
    function InterleavedMutation(): null {
      useInsertionEffect(() => { collection.add(first); }, []);
      return null;
    }
    render(<><Probe /><InterleavedMutation /></>);
    expect(screen.getByTestId("collection-gap").textContent).toBe("1");
  });
});

describe("parameterized command and tree children hooks", () => {
  it("passes the parameter to the blocked reason function", () => {
    const seen: string[] = [];
    const command = RelayCommandOf.builder<string>()
      .blockedReason((tag) => {
        seen.push(tag);
        return tag === "locked" ? "locked" : null;
      })
      .task(() => {})
      .build();
    function Probe({ tag }: { readonly tag: string }): JSX.Element {
      const binding = useParameterizedCommand(command, tag);
      return <p>{binding.blockedReason ?? "open"}</p>;
    }
    const { rerender } = render(<Probe tag="locked" />);
    expect(screen.getByText("locked")).toBeTruthy();
    rerender(<Probe tag="beta" />);
    expect(screen.getByText("open")).toBeTruthy();
    expect(seen).toContain("locked");
    expect(seen).toContain("beta");
  });

  it("holds one canExecuteChanged subscription for a parameterized command while mounted", () => {
    const changed = counting(new Subject<void>());
    const command: ICommandOf<string> = {
      canExecute: () => false,
      blockedReason: (tag) => `${tag} is busy`,
      execute: () => {},
      canExecuteChanged: changed.stream,
    };
    function Probe(): JSX.Element {
      const binding = useParameterizedCommand(command, "a");
      return <p>{`${binding.canExecute} ${binding.blockedReason}`}</p>;
    }
    const mounted = render(<Probe />);
    expect(screen.getByText("false a is busy")).toBeTruthy();
    expect(changed.count).toBe(1);
    mounted.unmount();
    expect(changed.count).toBe(0);
  });

  interface Note {
    readonly id: string;
    readonly enabled: boolean;
  }

  it("passes an object-typed parameter to execute", () => {
    const task = vi.fn();
    const command = RelayCommandOf.builder<Note>().task(task).build();
    const note: Note = { id: "n1", enabled: true };
    function Probe(): JSX.Element {
      const binding = useParameterizedCommand(command, note);
      return <button disabled={!binding.canExecute} onClick={binding.execute}>run</button>;
    }
    render(<Probe />);
    act(() => screen.getByRole("button").click());

    expect(task).toHaveBeenCalledTimes(1);
    expect(task.mock.calls[0]?.[0]).toBe(note);
  });

  it("calls onError with each failure on the command's errors channel", () => {
    // There is no parameterized AsyncRelayCommand in core, so this command
    // exposes the same `errors` channel that AsyncRelayCommand uses.
    const failures = new Subject<unknown>();
    const command: ICommandOf<Note> & { readonly errors: Observable<unknown> } = {
      canExecute: () => true,
      execute: () => undefined,
      canExecuteChanged: new Subject<void>().asObservable(),
      errors: failures.asObservable(),
    };
    const note: Note = { id: "n1", enabled: true };
    const onError = vi.fn();
    function Probe(): JSX.Element {
      useParameterizedCommand(command, note, { onError });
      return <span>bound</span>;
    }
    render(<Probe />);
    const error = new Error("disk full");
    act(() => failures.next(error));

    expect(onError).toHaveBeenCalledTimes(1);
    expect(onError).toHaveBeenCalledWith(error);
  });

  it("re-evaluates canExecute on canExecuteChanged", () => {
    let allowed = false;
    const command = RelayCommandOf.builder<Note>().predicate(() => allowed).task(() => undefined).build();
    const note: Note = { id: "n1", enabled: true };
    function Probe(): JSX.Element {
      const binding = useParameterizedCommand(command, note);
      return <button disabled={!binding.canExecute}>run</button>;
    }
    render(<Probe />);
    const button = screen.getByRole("button") as HTMLButtonElement;
    expect(button.disabled).toBe(true);

    allowed = true;
    act(() => command.raiseCanExecuteChanged());

    expect(button.disabled).toBe(false);
  });

  it("re-evaluates canExecute and execute with the new parameter", () => {
    const task = vi.fn();
    const command = RelayCommandOf.builder<Note>().predicate((note) => note.enabled).task(task).build();
    const disabled: Note = { id: "n1", enabled: false };
    const enabled: Note = { id: "n2", enabled: true };
    function Probe({ note }: { readonly note: Note }): JSX.Element {
      const binding = useParameterizedCommand(command, note);
      return <button disabled={!binding.canExecute} onClick={binding.execute}>run</button>;
    }
    const view = render(<Probe note={disabled} />);
    const button = screen.getByRole("button") as HTMLButtonElement;
    expect(button.disabled).toBe(true);

    view.rerender(<Probe note={enabled} />);
    expect(button.disabled).toBe(false);
    act(() => button.click());

    expect(task).toHaveBeenCalledTimes(1);
    expect(task.mock.calls[0]?.[0]).toBe(enabled);
  });
});

describe("tree children hook", () => {
  class TreeNode extends HierarchicalVM<string, TreeNode> {
    constructor(context: HierarchicalVMConstructionContext<string, TreeNode>) {
      super(context);
    }

    override get type(): ViewModelType {
      return ViewModelType.Component;
    }
  }

  function treeNode(
    hub: IMessageHub,
    model: string,
    children: () => readonly TreeNode[] = () => [],
  ): TreeNode {
    return new HierarchicalVMBuilder<string, TreeNode>()
      .model(model)
      .childrenFactory(children)
      .services(hub, RxDispatcher.immediate())
      .vmFactory((context) => new TreeNode(context))
      .build();
  }

  function ChildLabels({ node }: { readonly node: TreeNode }): JSX.Element {
    const children = useVmChildren(node);
    return <output data-testid="children">{children.map((child) => child.model).join(",")}</output>;
  }

  const labels = (): string | null => screen.getByTestId("children").textContent;

  it("refreshes on add", () => {
    const hub = new MessageHub();
    const root = treeNode(hub, "root");
    render(<ChildLabels node={root} />);
    expect(labels()).toBe("");

    act(() => root.addChild(treeNode(hub, "a")));

    expect(labels()).toBe("a");
  });

  it("refreshes on remove", () => {
    const hub = new MessageHub();
    const root = treeNode(hub, "root");
    const a = treeNode(hub, "a");
    root.addChild(a);
    render(<ChildLabels node={root} />);
    expect(labels()).toBe("a");

    act(() => root.removeChild(a));

    expect(labels()).toBe("");
  });

  it("refreshes the old parent on reparent-away", () => {
    const hub = new MessageHub();
    const oldParent = treeNode(hub, "old");
    const newParent = treeNode(hub, "new");
    const child = treeNode(hub, "child");
    oldParent.addChild(child);
    const published: IMessage[] = [];
    const subscription = hub.messages.subscribe({ next: (message) => published.push(message) });
    render(<ChildLabels node={oldParent} />);
    expect(labels()).toBe("child");

    act(() => newParent.reparentChild(child));

    expect(labels()).toBe("");
    // The core sends nothing from the old parent. The moved child sends its
    // Parent change on the shared hub, and the hook refreshes on that.
    expect(published.filter((message) => message.sender === oldParent)).toEqual([]);
    expect(published.some((message) => message.sender === child && message instanceof PropertyChangedMessage)).toBe(true);
    subscription.unsubscribe();
  });

  it("refreshes on invalidation", () => {
    const hub = new MessageHub();
    let generation = 0;
    const root = treeNode(hub, "root", () => [treeNode(hub, `gen${generation}`)]);
    render(<ChildLabels node={root} />);
    expect(labels()).toBe("gen0");

    generation = 1;
    act(() => root.invalidateChildren());

    expect(labels()).toBe("gen1");
  });

  it("checks a hub message against the child list without scanning it", () => {
    const hub = new MessageHub();
    const root = treeNode(hub, "root");
    for (let index = 0; index < 500; index += 1) root.addChild(treeNode(hub, `c${index}`));
    const outsider = treeNode(hub, "outsider");
    render(<ChildLabels node={root} />);

    // A message from a node that is not a child still has to be checked against
    // the child list. The check must be a set lookup, not a scan of all 500 children.
    const scans = vi.spyOn(Array.prototype, "some");
    try {
      for (let index = 0; index < 20; index += 1) {
        hub.send({ senderName: "outsider", sender: outsider });
      }
      const childListScans = scans.mock.contexts.filter(
        (context) => Array.isArray(context) && context.length === 500,
      );
      expect(childListScans).toHaveLength(0);
    } finally {
      scans.mockRestore();
    }
  });

  it("documents a useVmx recipe that copies the child list", async () => {
    const hub = new MessageHub();
    const store = createVmxStore(hub);
    const root = treeNode(hub, "root");
    const a = treeNode(hub, "a");
    function Recipe(): JSX.Element {
      const children = useVmx(store, () => [...root.children], shallowEqual);
      return <output data-testid="children">{children.map((child) => child.model).join(",")}</output>;
    }
    render(<Recipe />);
    expect(labels()).toBe("");

    await act(async () => { root.addChild(a); await new Promise((resolve) => setTimeout(resolve, 0)); });
    expect(labels()).toBe("a");

    await act(async () => { root.removeChild(a); await new Promise((resolve) => setTimeout(resolve, 0)); });
    expect(labels()).toBe("");
    store.dispose();
  });
});

describe("shallowEqual", () => {
  it("uses Object.is and one-level array/object comparison", () => {
    expect(shallowEqual(Number.NaN, Number.NaN)).toBe(true);
    expect(shallowEqual([1, "a"], [1, "a"])).toBe(true);
    expect(shallowEqual(1, 2)).toBe(false);
    expect(shallowEqual([1], [2])).toBe(false);
    expect(shallowEqual([1], [1, 2])).toBe(false);
    expect(shallowEqual({ a: 1 }, { a: 1 })).toBe(true);
    expect(shallowEqual({ a: 1 }, { a: 2 })).toBe(false);
    expect(shallowEqual({ a: 1 }, { b: 1 })).toBe(false);
    expect(shallowEqual([1], { 0: 1 })).toBe(false);
    // Only plain objects compare by keys; other objects compare by identity.
    expect(shallowEqual(new Date(1), new Date(2))).toBe(false);
    expect(shallowEqual(new Map([[1, 2]]), new Map())).toBe(false);
    expect(shallowEqual(new Set([1]), new Set())).toBe(false);
    expect(shallowEqual(Object.create(null) as object, {})).toBe(true);
  });
});
