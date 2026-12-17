// A recipe shown in docs/content/primitives/viewmodel-families/specialized/form-vm.md.
// `make docs-check` keeps the page equal to the docs-snippet region.
// No conformance ID (a recipe; #379).
import { asyncScheduler, filter, type SchedulerLike } from "rxjs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVMBase,
  DelayedTask,
  FormVM,
  MessageHub,
  PropertyChangedMessage,
  RelayCommand,
  RxDispatcher,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "../../../src/index.js";

interface Signup {
  readonly name: string;
}

interface NameCheck {
  readonly name: string;
  readonly taken: boolean;
}

interface SignupApi {
  isTaken(name: string, signal: AbortSignal): Promise<boolean>;
  save(model: Signup): Promise<void>;
}

// docs-snippet:start async-field-check
class SignupVM extends ComponentVMBase {
  readonly form: FormVM<Signup>;
  readonly nameCheck: AsyncResourceVM<NameCheck>;
  readonly submitCommand: RelayCommand;
  readonly #debounce: DelayedTask;

  constructor(
    api: SignupApi,
    hub: IMessageHub,
    dispatcher: IDispatcher,
    scheduler: SchedulerLike,
  ) {
    super({ name: "signup", hub, dispatcher });
    this.form = this.own(
      new FormVM<Signup>({
        initial: { name: "" },
        persister: (model) => api.save(model),
        hub,
        validators: { name: (m) => (m.name.trim() === "" ? "Required" : null) },
      }),
    );
    this.nameCheck = this.own(
      new AsyncResourceVM<NameCheck>({
        name: "name-check",
        hub,
        dispatcher,
        // The result names the input it checked.
        loader: async (signal) => {
          const name = this.form.model.name;
          return { name, taken: await api.isTaken(name, signal) };
        },
      }),
    );
    this.#debounce = this.own(new DelayedTask(scheduler));
    // An accepted edit and a deny each publish one "model" message.
    const modelChanges = hub.messages.pipe(
      filter(
        (message) =>
          message instanceof PropertyChangedMessage &&
          message.sender === this.form &&
          message.propertyName === "model",
      ),
    );
    this.own(modelChanges.subscribe(() => this.#scheduleCheck()));
    this.submitCommand = this.own(
      RelayCommand.builder()
        .task(() => this.form.approveCommand.execute())
        .predicate(
          () => this.form.approveCommand.canExecute() && this.nameError === null,
        )
        .triggers(this.form.approveCommand.canExecuteChanged)
        .triggers(this.nameCheck.propertyChanged)
        .triggers(modelChanges)
        .build(),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  /** `null` only when a check of the current name says it is free. */
  get nameError(): string | null {
    const { state } = this.nameCheck;
    if (state.status === AsyncResourceStatus.Error) return "Could not check the name";
    if (
      state.status !== AsyncResourceStatus.Ready ||
      state.value.name !== this.form.model.name
    ) {
      return "Checking";
    }
    return state.value.taken ? "Name taken" : null;
  }

  #scheduleCheck(): void {
    this.nameCheck.cancel();
    this.#debounce.schedule(300, () => {
      void this.nameCheck.refresh();
    });
  }
}
// docs-snippet:end async-field-check

function controlledApi() {
  const checks: {
    name: string;
    signal: AbortSignal;
    resolve: (taken: boolean) => void;
    reject: (error: unknown) => void;
  }[] = [];
  const saved: Signup[] = [];
  const api: SignupApi = {
    isTaken: (name, signal) =>
      new Promise<boolean>((resolve, reject) => checks.push({ name, signal, resolve, reject })),
    save: (model) => {
      saved.push(model);
      return Promise.resolve();
    },
  };
  return { api, checks, saved };
}

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

describe("asynchronous field-check recipe", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  const make = () => {
    const { api, checks, saved } = controlledApi();
    const hub = new MessageHub();
    const dispatcher = new RxDispatcher(asyncScheduler, asyncScheduler);
    const vm = new SignupVM(api, hub, dispatcher, asyncScheduler);
    return { vm, hub, checks, saved };
  };

  it("checks once after the last edit and enables submit when the name is free", async () => {
    const { vm, checks, saved } = make();
    vm.form.setModel({ name: "a" });
    await tick(100);
    vm.form.setModel({ name: "ada" });
    await tick(299);
    expect(checks).toHaveLength(0);
    await tick(1);
    expect(checks.map((c) => c.name)).toEqual(["ada"]);
    expect(vm.submitCommand.canExecute()).toBe(false);
    checks[0]!.resolve(false);
    await tick();
    expect(vm.nameError).toBeNull();
    expect(vm.submitCommand.canExecute()).toBe(true);
    vm.submitCommand.execute();
    await tick();
    expect(saved).toEqual([{ name: "ada" }]);
    let changes = 0;
    vm.submitCommand.canExecuteChanged.subscribe(() => (changes += 1));
    vm.form.setModel({ name: "adam" }); // an edit disables submit at once
    expect(changes).toBeGreaterThanOrEqual(1);
    expect(vm.submitCommand.canExecute()).toBe(false);
    vm.dispose();
  });

  it("ignores a late result for an older name", async () => {
    const { vm, checks } = make();
    vm.form.setModel({ name: "ada" });
    await tick(300);
    vm.form.setModel({ name: "bob" });
    expect(checks[0]!.signal.aborted).toBe(true);
    await tick(300);
    checks[1]!.resolve(false);
    await tick();
    checks[0]!.resolve(true); // superseded: ignored
    await tick();
    expect(vm.nameCheck.state).toEqual({
      status: AsyncResourceStatus.Ready,
      value: { name: "bob", taken: false },
    });
    expect(vm.submitCommand.canExecute()).toBe(true);
    vm.dispose();
  });

  it("blocks submit while a check runs and after it fails", async () => {
    const { vm, checks } = make();
    vm.form.setModel({ name: "ada" });
    await tick(300);
    expect(vm.nameError).toBe("Checking");
    expect(vm.submitCommand.canExecute()).toBe(false);
    checks[0]!.reject(new Error("offline"));
    await tick();
    expect(vm.nameError).toBe("Could not check the name");
    expect(vm.submitCommand.canExecute()).toBe(false);
    vm.dispose();
  });

  it("checks the reverted name after a deny", async () => {
    const { vm, checks } = make();
    vm.form.setModel({ name: "ada" });
    await tick(300);
    vm.form.denyCommand.execute();
    expect(checks[0]!.signal.aborted).toBe(true);
    await tick(300);
    expect(checks.map((c) => c.name)).toEqual(["ada", ""]);
    vm.dispose();
  });

  it("publishes nothing after disposal when a check settles late", async () => {
    const { vm, hub, checks } = make();
    vm.form.setModel({ name: "ada" });
    await tick(300);
    vm.dispose();
    const after: unknown[] = [];
    hub.messages.subscribe((message) => after.push(message));
    checks[0]!.resolve(false);
    await tick(1_000);
    expect(after).toEqual([]);
    expect(checks).toHaveLength(1);
  });
});
