// A recipe shown in docs/content/primitives/viewmodel-families/specialized/form-vm.md.
// `make docs-check` keeps the page equal to the docs-snippet region.
// No conformance ID (a recipe; #380).
import { filter } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  ComponentVMBase,
  FormRevertedMessage,
  FormVM,
  MessageHub,
  NullDispatcher,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "../../../src/index.js";

interface Settings {
  readonly title: string;
  readonly limit: number;
}

// docs-snippet:start field-state
// One key space: a validator key also names the field's dirty and touched state.
const fields = {
  title: (m: Settings) => m.title,
  limit: (m: Settings) => m.limit,
};
type Field = keyof typeof fields;

class SettingsEditorVM extends ComponentVMBase {
  readonly form: FormVM<Settings>;
  readonly #touched = new Set<Field>();
  #limitText: string;
  #limitParseError: string | null = null;

  constructor(
    initial: Settings,
    save: (model: Settings) => Promise<void>,
    hub: IMessageHub,
    dispatcher: IDispatcher,
  ) {
    super({ name: "settings-editor", hub, dispatcher });
    this.form = this.own(
      new FormVM<Settings>({
        initial,
        persister: save,
        hub,
        validators: {
          title: (m) => (m.title.trim() === "" ? "Required" : null),
          limit: (m) => (m.limit < 1 ? "At least 1" : null),
        },
      }),
    );
    this.#limitText = String(initial.limit);
    // An approve or a deny ends the edit session.
    this.own(this.form.onApproved.subscribe(() => this.#endSession()));
    this.own(
      hub.messages
        .pipe(filter((m) => m instanceof FormRevertedMessage && m.sender === this.form))
        .subscribe(() => this.#endSession()),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  /** The field differs from the snapshot, whoever changed it. */
  isDirty(field: Field): boolean {
    const select = fields[field];
    return !Object.is(select(this.form.model), select(this.form.snapshot));
  }

  /** Only `touch` marks a field; a programmatic `setModel` never does. */
  isTouched(field: Field): boolean {
    return this.#touched.has(field);
  }

  /** The view calls this when the user leaves a field. */
  touch(field: Field): void {
    if (this.#touched.has(field)) return;
    this.#touched.add(field);
    this._raisePropertyChanged("touched");
  }

  // A text draft keeps input that does not parse. Only a parsed value
  // reaches the model, so FormVM validates domain values only.
  get limitText(): string {
    return this.#limitText;
  }

  set limitText(text: string) {
    this.#limitText = text;
    const value = Number(text);
    this.#limitParseError =
      text.trim() === "" || !Number.isInteger(value) ? "Enter a whole number" : null;
    if (this.#limitParseError === null) {
      this.form.setModel({ ...this.form.model, limit: value });
    }
    this._raisePropertyChanged("limitText");
  }

  /** The parse error first, then the form's error for the same key. */
  get limitError(): string | null {
    return this.#limitParseError ?? this.form.fieldError("limit") ?? null;
  }

  #endSession(): void {
    this.#touched.clear();
    this.#limitText = String(this.form.model.limit);
    this.#limitParseError = null;
    this._raisePropertyChanged("touched");
    this._raisePropertyChanged("limitText");
  }
}
// docs-snippet:end field-state

describe("field-state recipe", () => {
  const make = () => {
    const saved: Settings[] = [];
    const hub = new MessageHub();
    const vm = new SettingsEditorVM(
      { title: "Inbox", limit: 10 },
      (model) => {
        saved.push(model);
        return Promise.resolve();
      },
      hub,
      NullDispatcher.INSTANCE,
    );
    return { vm, saved };
  };

  it("a changed and restored field is clean again", () => {
    const { vm } = make();
    vm.form.setModel({ ...vm.form.model, title: "Work" });
    expect(vm.isDirty("title")).toBe(true);
    expect(vm.isDirty("limit")).toBe(false);
    vm.form.setModel({ ...vm.form.model, title: "Inbox" });
    expect(vm.isDirty("title")).toBe(false);
    expect(vm.form.isDirty).toBe(false);
    vm.dispose();
  });

  it("a programmatic edit marks no field touched", () => {
    const { vm } = make();
    vm.form.setModel({ title: "Work", limit: 3 });
    expect(vm.isTouched("title")).toBe(false);
    expect(vm.isTouched("limit")).toBe(false);
    const changes: string[] = [];
    vm.propertyChanged.subscribe((name) => changes.push(name));
    vm.touch("title");
    vm.touch("title");
    expect(vm.isTouched("title")).toBe(true);
    expect(changes).toEqual(["touched"]);
    vm.dispose();
  });

  it("a text draft keeps unparsed input out of the model", () => {
    const { vm } = make();
    vm.limitText = "abc";
    expect(vm.form.model.limit).toBe(10);
    expect(vm.limitError).toBe("Enter a whole number");
    expect(vm.form.isValid).toBe(true);
    vm.limitText = "0";
    expect(vm.form.model.limit).toBe(0);
    expect(vm.limitError).toBe("At least 1");
    vm.limitText = "5";
    expect(vm.limitError).toBeNull();
    expect(vm.isDirty("limit")).toBe(true);
    vm.dispose();
  });

  it("a deny ends the session: touched clears and the draft reseeds", () => {
    const { vm } = make();
    vm.touch("limit");
    vm.limitText = "abc";
    vm.limitText = "7";
    vm.form.denyCommand.execute();
    expect(vm.form.model.limit).toBe(10);
    expect(vm.limitText).toBe("10");
    expect(vm.isTouched("limit")).toBe(false);
    expect(vm.isDirty("limit")).toBe(false);
    vm.dispose();
  });

  it("an approve moves the baseline and clears touched", async () => {
    const { vm, saved } = make();
    vm.touch("title");
    vm.form.setModel({ ...vm.form.model, title: "Work" });
    await vm.form.approveAsync();
    expect(saved).toEqual([{ title: "Work", limit: 10 }]);
    expect(vm.isDirty("title")).toBe(false);
    expect(vm.isTouched("title")).toBe(false);
    vm.dispose();
  });
});
