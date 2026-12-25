import {
  createApp,
  createSSRApp,
  defineComponent,
  effectScope,
  h,
  nextTick,
  onMounted,
  reactive,
  type ShallowRef,
} from "vue";
import { renderToString } from "vue/server-renderer";
import { describe, expect, it } from "vitest";
import {
  ConstructionStatus,
  ForwardingComponentVM,
  MessageHub,
  PropertyChangedMessage,
  type ComponentVMOf,
} from "@thekaveh/vmx";

import { useVmProperty } from "../src/index.js";
import { countingHub, noteVm } from "./helpers.js";

const TitleView = defineComponent({
  props: { vm: { type: Object, required: true } },
  setup(props) {
    const model = useVmProperty(props.vm as ComponentVMOf<{ title: string }>, "model");
    return () => h("span", model.value.title);
  },
});

function mount(vm: object): { el: HTMLElement; unmount: () => void; renders: () => number } {
  const el = document.createElement("div");
  let renders = 0;
  const app = createApp({ render: () => h(TitleView, { vm, onVnodeUpdated: () => { renders += 1; } }) });
  app.mount(el);
  return { el, unmount: () => app.unmount(), renders: () => renders };
}

describe("useVmProperty", () => {
  it("renders the initial value and a replacement model", async () => {
    const vm = noteVm(new MessageHub(), { title: "a" });
    const view = mount(vm);
    expect(view.el.textContent).toBe("a");
    vm.model = { title: "b" };
    await nextTick();
    expect(view.el.textContent).toBe("b");
    expect(view.renders()).toBe(1);
  });

  it("renders a same-reference republish once", async () => {
    const vm = noteVm(new MessageHub(), { title: "a" });
    const view = mount(vm);
    vm.model.title = "changed in place";
    vm.republishModel();
    await nextTick();
    expect(view.el.textContent).toBe("changed in place");
    expect(view.renders()).toBe(1);
  });

  it("ignores messages for another sender or another property", async () => {
    const hub = new MessageHub();
    const vm = noteVm(hub, { title: "a" });
    const other = noteVm(hub, { title: "x" });
    const view = mount(vm);
    other.model = { title: "y" };
    hub.send(PropertyChangedMessage.create(vm, "note", "hint"));
    await nextTick();
    expect(view.renders()).toBe(0);
  });

  it("follows the VM that a forwarding decorator wraps", async () => {
    const inner = noteVm(new MessageHub(), { title: "a" });
    const view = mount(new ForwardingComponentVM(new ForwardingComponentVM(inner)));
    inner.model = { title: "b" };
    await nextTick();
    expect(view.el.textContent).toBe("b");
  });

  it("binds the raw VM when the input is a Vue proxy", async () => {
    const vm = noteVm(new MessageHub(), { title: "a" });
    const view = mount(reactive({ vm }).vm);
    vm.model = { title: "b" };
    await nextTick();
    expect(view.el.textContent).toBe("b");
  });

  it("re-reads the value just before the first render", () => {
    const vm = noteVm(new MessageHub(), "a");
    const el = document.createElement("div");
    let atSetup: string | undefined;
    const app = createApp({
      setup() {
        const model = useVmProperty(vm, "model");
        atSetup = model.value;
        vm.model = "b";
        return () => h("span", model.value);
      },
    });
    app.mount(el);
    expect(atSetup).toBe("a");
    expect(el.textContent).toBe("b");
    app.unmount();
  });

  it("subscribes at once when called after the component has mounted", () => {
    const hub = countingHub();
    const vm = noteVm(hub, 1);
    let model: Readonly<ShallowRef<number>> | undefined;
    const app = createApp({
      setup() {
        onMounted(() => { model = useVmProperty(vm, "model"); });
        return () => h("i");
      },
    });
    app.mount(document.createElement("div"));
    expect(hub.active()).toBe(1);
    vm.model = 2;
    expect(model?.value).toBe(2);
    app.unmount();
    expect(hub.active()).toBe(0);
  });

  it("releases its hub subscription on unmount and never disposes the VM", () => {
    const hub = countingHub();
    const vm = noteVm(hub, { title: "a" });
    const view = mount(vm);
    expect(hub.active()).toBe(1);
    view.unmount();
    expect(hub.active()).toBe(0);
    expect(vm.status).toBe(ConstructionStatus.Constructed);
  });

  it("releases its subscription when its effect scope stops", () => {
    const hub = countingHub();
    const vm = noteVm(hub, 1);
    const scope = effectScope();
    const value = scope.run(() => useVmProperty(vm, "model"));
    expect(hub.active()).toBe(1);
    vm.model = 2;
    expect(value?.value).toBe(2);
    scope.stop();
    expect(hub.active()).toBe(0);
  });

  it("does not subscribe for an effect scope that stops before the component mounts", () => {
    const hub = countingHub();
    const vm = noteVm(hub, 1);
    const app = createApp({
      setup() {
        const scope = effectScope();
        scope.run(() => useVmProperty(vm, "model"));
        scope.stop();
        return () => h("i");
      },
    });
    app.mount(document.createElement("div"));
    expect(hub.active()).toBe(0);
    app.unmount();
  });

  it("throws a TypeError outside setup() or an effect scope", () => {
    const vm = noteVm(new MessageHub(), 1);
    expect(() => useVmProperty(vm, "model")).toThrow(
      new TypeError("useVmProperty must be called inside setup() or an effect scope"),
    );
  });

  it("leaves no hub subscription after a server render", async () => {
    const hub = countingHub();
    const vm = noteVm(hub, { title: "server" });
    const html = await renderToString(createSSRApp({ render: () => h(TitleView, { vm }) }));
    expect(html).toContain("server");
    expect(hub.active()).toBe(0);
  });
});
