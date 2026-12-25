// The conversation and tool-call trace recipes of hierarchical-family.md (#1712). No conformance ID.
import { describe, expect, it } from "vitest";
import {
  BatchAttachRejectionReason,
  ComponentVMBase,
  ConstructionStatus,
  HierarchicalVM,
  MessageHub,
  MissingParentPolicy,
  NullDispatcher,
  TreeSelection,
  ViewModelType,
  type BatchAttachResult,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

// docs-snippet:start conversation-branches
interface Message {
  readonly role: "system" | "user" | "assistant";
  readonly text: string;
}

/** A message. Its replies, and the edits of a reply, are its children. */
class MessageVM extends HierarchicalVM<Message, MessageVM> {
  constructor(model: Message, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ model, hub, dispatcher, childrenFactory: () => [] });
  }
}

/** A branching conversation and the thread it shows. */
class ConversationVM extends ComponentVMBase {
  readonly root: MessageVM;
  readonly #selection: TreeSelection<MessageVM>;
  /** The last message shown below each message, so a branch switch returns to it. */
  readonly #lastShown = new Map<MessageVM, MessageVM>();

  constructor(system: Message, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "conversation", hub, dispatcher });
    this.root = new MessageVM(system, hub, dispatcher);
    // A node never disposes its children, so this view-model disposes every message.
    // Owned resources go last to first, so this runs after the selection ends.
    this.own(() => this.root.materializedSubtree().forEach((node) => node.dispose()));
    this.#selection = this.own(new TreeSelection<MessageVM>(this.root));
    this.own(this.#selection.currentChanged.subscribe(() => this._notifyPropertyChanged("thread")));
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  /** The shown thread, from the root to the current message. */
  get thread(): readonly MessageVM[] {
    return this.#selection.current?.path ?? [this.root];
  }

  /** Adds a reply under `parent` and shows it. An edit is a reply to the same parent. */
  reply(parent: MessageVM, message: Message): MessageVM {
    const node = new MessageVM(message, this.hub, this._dispatcher);
    parent.addChild(node);
    this.show(node);
    return node;
  }

  show(node: MessageVM): void {
    this.#selection.select(node);
    for (const above of node.path) this.#lastShown.set(above, node);
  }

  /** The zero-based index of `node` among its siblings, and their count. */
  position(node: MessageVM): { index: number; count: number } {
    const siblings = node.parent?.children ?? [node];
    return { index: siblings.indexOf(node), count: siblings.length };
  }

  /** Shows the next (+1) or previous (-1) sibling branch, at its last shown message. */
  switchBranch(node: MessageVM, step: 1 | -1): void {
    const { index, count } = this.position(node);
    const sibling = node.parent?.children[(index + step + count) % count];
    if (sibling !== undefined) this.show(this.#lastShown.get(sibling) ?? sibling);
  }
}
// docs-snippet:end conversation-branches

// docs-snippet:start tool-call-trace
interface StepRecord {
  readonly id: string;
  readonly parentId: string | null;
  readonly tool: string;
  readonly status: "running" | "done" | "failed";
}

/** A tool-call step. A later record for its id updates `stepStatus`. */
class StepVM extends HierarchicalVM<StepRecord, StepVM> {
  #stepStatus: StepRecord["status"];

  constructor(model: StepRecord, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ model, hub, dispatcher, childrenFactory: () => [] });
    this.#stepStatus = model.status;
  }

  get stepStatus(): StepRecord["status"] {
    return this.#stepStatus;
  }

  set stepStatus(value: StepRecord["status"]) {
    if (value === this.#stepStatus) return;
    this.#stepStatus = value;
    this._notifyPropertyChanged("stepStatus");
  }
}

/** Builds the step tree from records that arrive in batches, in any order. */
class TraceVM extends ComponentVMBase {
  readonly root: StepVM;
  readonly #steps = new Map<string, StepVM>();

  constructor(hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "trace", hub, dispatcher });
    const record: StepRecord = { id: "trace", parentId: null, tool: "", status: "running" };
    this.root = new StepVM(record, hub, dispatcher);
    this.#steps.set(record.id, this.root);
    // A node never disposes its children. The map holds every step, waiting ones too.
    this.own(() => this.#steps.forEach((step) => step.dispose()));
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  ingest(records: readonly StepRecord[]): BatchAttachResult<StepVM> {
    const fresh: StepVM[] = [];
    for (const record of records) {
      const known = this.#steps.get(record.id);
      if (known !== undefined) {
        known.stepStatus = record.status; // Never attach a second node for an id.
        continue;
      }
      const step = new StepVM(record, this.hub, this._dispatcher);
      this.#steps.set(record.id, step);
      fresh.push(step);
    }
    const result = this.root.attachMany(fresh, {
      keyOf: (step) => step.model.id,
      parentKeyOf: (step) => step.model.parentId,
      onMissingParent: MissingParentPolicy.Park,
    });
    for (const { item, reason } of result.rejections) {
      // A step whose parent has not arrived waits for a later batch.
      if (reason === BatchAttachRejectionReason.MissingParent) continue;
      // Any other rejection is final. Forget the step, so a corrected record can attach.
      this.#steps.delete(item.model.id);
      item.dispose();
    }
    return result;
  }
}
// docs-snippet:end tool-call-trace

const text = (vm: MessageVM): string => vm.model.text;

const step = (
  id: string,
  parentId: string | null,
  status: StepRecord["status"] = "running",
): StepRecord => ({ id, parentId, tool: id, status });

describe("conversation and trace recipes", () => {
  it("keeps every branch and returns to the last message of a branch", () => {
    const chat = new ConversationVM({ role: "system", text: "s" }, new MessageHub(), NullDispatcher.INSTANCE);
    const changes: string[] = [];
    chat.propertyChanged.subscribe((name) => changes.push(name));
    const u1 = chat.reply(chat.root, { role: "user", text: "u1" });
    chat.reply(u1, { role: "assistant", text: "a1" });
    const edit = chat.reply(chat.root, { role: "user", text: "u1 edited" });
    chat.reply(edit, { role: "assistant", text: "a2" });
    expect(chat.thread.map(text)).toEqual(["s", "u1 edited", "a2"]);
    expect(chat.position(edit)).toEqual({ index: 1, count: 2 });

    chat.switchBranch(edit, -1);
    expect(chat.thread.map(text)).toEqual(["s", "u1", "a1"]);
    chat.switchBranch(u1, 1);
    expect(chat.thread.map(text)).toEqual(["s", "u1 edited", "a2"]);
    expect(chat.root.children.map(text)).toEqual(["u1", "u1 edited"]);
    expect(changes.filter((name) => name === "thread")).toHaveLength(6);

    const messages = chat.root.materializedSubtree();
    chat.dispose();
    expect(messages).toHaveLength(5);
    expect(messages.every((message) => message.status === ConstructionStatus.Disposed)).toBe(true);
    expect(changes.filter((name) => name === "thread")).toHaveLength(6); // Disposal publishes no thread.
  });

  it("attaches out-of-order steps once and updates their status in place", () => {
    const trace = new TraceVM(new MessageHub(), NullDispatcher.INSTANCE);
    const first = trace.ingest([step("search", "plan"), step("plan", null)]);
    const second = trace.ingest([step("fetch", "search"), step("plan", null, "done")]);
    const third = trace.ingest([step("fetch", "search", "failed"), step("search", "plan", "done")]);

    expect([first, second, third].map((r) => [r.duplicates.length, r.rejections.length])).toEqual([[0, 0], [0, 0], [0, 0]]);
    const plan = trace.root.children[0]!;
    const search = plan.children[0]!;
    expect([plan.model.id, search.model.id, search.children[0]!.model.id]).toEqual(["plan", "search", "fetch"]);
    expect([plan.stepStatus, search.stepStatus, search.children[0]!.stepStatus]).toEqual(["done", "done", "failed"]);
    trace.dispose();
    expect([plan, search].map((vm) => vm.status)).toEqual([
      ConstructionStatus.Disposed,
      ConstructionStatus.Disposed,
    ]);
  });

  it("forgets a rejected step, and disposes the steps that still wait", () => {
    const trace = new TraceVM(new MessageHub(), NullDispatcher.INSTANCE);
    const cycle = trace.ingest([step("a", "b"), step("b", "a")]);
    expect(cycle.rejections.map((r) => r.reason)).toEqual([
      BatchAttachRejectionReason.Cycle,
      BatchAttachRejectionReason.Cycle,
    ]);
    expect(cycle.rejections.every((r) => r.item.status === ConstructionStatus.Disposed)).toBe(true);
    trace.ingest([step("a", null), step("b", "a")]);
    expect(trace.root.children.map((vm) => vm.model.id)).toEqual(["a"]);
    expect(trace.root.children[0]!.children.map((vm) => vm.model.id)).toEqual(["b"]);

    trace.ingest([step("trace", null, "done")]);
    expect(trace.root.stepStatus).toBe("done");

    trace.ingest([step("early", "late")]); // The parent arrives in a later batch.
    trace.ingest([step("late", null)]);
    const late = trace.root.children.find((vm) => vm.model.id === "late");
    expect(late?.children.map((vm) => vm.model.id)).toEqual(["early"]);

    const waiting = trace.ingest([step("orphan", "missing")]).orphans;
    expect(waiting.map((vm) => vm.status === ConstructionStatus.Disposed)).toEqual([false]);
    trace.dispose();
    expect(waiting.map((vm) => vm.status === ConstructionStatus.Disposed)).toEqual([true]);
  });
});
