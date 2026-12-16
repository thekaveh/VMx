import type { JSX } from "react";
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { defer, finalize, Observable } from "rxjs";
import { afterEach, describe, expect, it } from "vitest";
import { FormVM, MessageHub, type IMessage, type IMessageHub } from "@thekaveh/vmx";

import { createVmxStore, useFormVm, type VmxStore } from "../src/index.js";

afterEach(cleanup);

interface Note {
  title: string;
}

function noteForm(hub: IMessageHub, persister: () => Promise<void> = async () => {}): FormVM<Note> {
  return FormVM.builder<Note>()
    .initial({ title: "a" })
    .persister(persister)
    .hub(hub)
    .validator("title", (note: Note) => (note.title === "" ? "required" : undefined))
    .build();
}

function View({ form, store }: { form: FormVM<Note> | null; store: VmxStore }): JSX.Element {
  const state = useFormVm(form, store);
  if (state === null) return <span>none</span>;
  const approveError = state.approveError === undefined ? "-" : String(state.approveError);
  return (
    <span>
      {`${state.model.title}|${state.isDirty}|${state.isValid}|${JSON.stringify(state.errors)}|${approveError}`}
    </span>
  );
}

function hubWithSubscriberCount(): { hub: IMessageHub; subscribers: () => number } {
  const inner = new MessageHub();
  let subscribers = 0;
  return {
    hub: {
      messages: new Observable<IMessage>((subscriber) => {
        subscribers += 1;
        const subscription = inner.messages.subscribe(subscriber);
        return () => {
          subscribers -= 1;
          subscription.unsubscribe();
        };
      }),
      send: (message) => inner.send(message),
    },
    subscribers: () => subscribers,
  };
}

describe("useFormVm", () => {
  it("follows edit, deny and approve, including the validation errors", async () => {
    const hub = new MessageHub();
    const form = noteForm(hub);
    const view = render(<View form={form} store={createVmxStore(hub)} />);
    const text = (): string | null => view.container.textContent;
    expect(text()).toBe("a|false|true|{}|-");

    await act(async () => {
      form.setModel({ title: "" });
    });
    expect(text()).toBe('|true|false|{"title":"required"}|-');

    await act(async () => {
      form.denyCommand.execute();
    });
    expect(text()).toBe("a|false|true|{}|-");

    await act(async () => {
      form.setModel({ title: "b" });
    });
    await act(async () => {
      await form.approveAsync();
    });
    expect(text()).toBe("b|false|true|{}|-");
  });

  it("shows a rejected persister in approveError, clears it on a successful approve, and clears it on a form switch", async () => {
    const hub = new MessageHub();
    let fail = true;
    const form = noteForm(hub, () => (fail ? Promise.reject(new Error("boom")) : Promise.resolve()));
    const store = createVmxStore(hub);
    const view = render(<View form={form} store={store} />);
    const text = (): string | null => view.container.textContent;

    await act(async () => {
      form.setModel({ title: "b" });
    });
    await act(async () => {
      form.approveCommand.execute();
    });
    await waitFor(() => expect(text()).toBe("b|true|true|{}|Error: boom"));

    fail = false;
    await act(async () => {
      form.approveCommand.execute();
    });
    await waitFor(() => expect(text()).toBe("b|false|true|{}|-"));

    await act(async () => {
      form.setModel({ title: "c" });
    });
    await act(async () => {
      form.approveCommand.execute();
    });
    await waitFor(() => expect(text()).toBe("c|false|true|{}|-"));
    view.rerender(<View form={noteForm(hub)} store={store} />);
    expect(text()).toBe("a|false|true|{}|-");
  });

  it("renders a null form as none and binds the form once it is supplied", () => {
    const counted = hubWithSubscriberCount();
    const store = createVmxStore(counted.hub);
    const view = render(<View form={null} store={store} />);
    expect(view.container.textContent).toBe("none");
    expect(counted.subscribers()).toBe(0);

    view.rerender(<View form={noteForm(counted.hub)} store={store} />);
    expect(view.container.textContent).toBe("a|false|true|{}|-");
    expect(counted.subscribers()).toBeGreaterThan(0);
  });

  it("leaves no hub or form subscriber after unmount", () => {
    const counted = hubWithSubscriberCount();
    const form = noteForm(counted.hub);
    let approvedSubscribers = 0;
    let failedSubscribers = 0;
    let changedSubscribers = 0;
    const countedStream = <T,>(source: Observable<T>, count: () => void, uncount: () => void): Observable<T> =>
      defer(() => {
        count();
        return source;
      }).pipe(finalize(uncount));
    const approved = form.onApproved;
    const failed = form.approveErrors;
    const changed = form.errorsChanged;
    Object.defineProperty(form, "onApproved", {
      get: () => countedStream(approved, () => (approvedSubscribers += 1), () => (approvedSubscribers -= 1)),
    });
    Object.defineProperty(form, "approveErrors", {
      get: () => countedStream(failed, () => (failedSubscribers += 1), () => (failedSubscribers -= 1)),
    });
    Object.defineProperty(form, "errorsChanged", {
      get: () => countedStream(changed, () => (changedSubscribers += 1), () => (changedSubscribers -= 1)),
    });

    const store = createVmxStore(counted.hub);
    const view = render(<View form={form} store={store} />);
    expect(counted.subscribers()).toBe(1);
    expect(approvedSubscribers).toBe(1);
    expect(failedSubscribers).toBe(1);
    expect(changedSubscribers).toBe(1);

    view.unmount();
    expect(counted.subscribers()).toBe(0);
    expect(approvedSubscribers).toBe(0);
    expect(failedSubscribers).toBe(0);
    expect(changedSubscribers).toBe(0);
  });
});
