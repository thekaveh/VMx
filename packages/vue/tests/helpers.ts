import { defer, finalize } from "rxjs";
import { ComponentVMOf, MessageHub, RxDispatcher, type IMessageHub } from "@thekaveh/vmx";

export interface CountingHub extends IMessageHub {
  readonly active: () => number;
}

/** A hub whose `messages` counts live subscriptions. */
export function countingHub(): CountingHub {
  const inner = new MessageHub();
  let active = 0;
  return {
    messages: defer(() => {
      active += 1;
      return inner.messages.pipe(finalize(() => { active -= 1; }));
    }),
    send: (message) => inner.send(message),
    active: () => active,
  };
}

/** A constructed view-model that holds `model`. */
export function noteVm<M>(hub: IMessageHub, model: M): ComponentVMOf<M> {
  const vm = ComponentVMOf.builder<M>()
    .name("note")
    .model(model)
    .services(hub, RxDispatcher.immediate())
    .build();
  vm.construct();
  return vm;
}
