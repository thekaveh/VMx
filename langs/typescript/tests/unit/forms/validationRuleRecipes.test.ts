// A recipe shown in docs/content/primitives/viewmodel-families/specialized/form-vm.md.
// `make docs-check` keeps the page equal to the docs-snippet region.
// No conformance ID (a recipe; #381).
import { describe, expect, it, vi } from "vitest";
import { FormVM, type FieldValidator } from "../../../src/index.js";

interface Connection {
  readonly bucket: string;
  readonly region: string;
  readonly endpoint: string;
  readonly customPort: boolean;
  readonly port: number;
}

// docs-snippet:start validation-rules
/** The first failing rule wins; the rules after it do not run. */
function firstError<TM>(...rules: FieldValidator<TM>[]): FieldValidator<TM> {
  return (model) => {
    for (const rule of rules) {
      const error = rule(model);
      if (error != null) return error;
    }
    return null;
  };
}

/** Runs `rule` only while `condition` holds. */
function when<TM>(
  condition: (model: TM) => boolean,
  rule: FieldValidator<TM>,
): FieldValidator<TM> {
  return (model) => (condition(model) ? rule(model) : null);
}

/** One "Required" validator for each named text field. */
function required<TM>(
  fields: readonly (keyof TM & string)[],
  message = "Required",
): Record<string, FieldValidator<TM>> {
  return Object.fromEntries(
    fields.map((field): [string, FieldValidator<TM>] => [
      field,
      (model) => (String(model[field]).trim() === "" ? message : null),
    ]),
  );
}
// docs-snippet:end validation-rules

const initial: Connection = {
  bucket: "",
  region: "",
  endpoint: "",
  customPort: false,
  port: 0,
};

const save = (): Promise<void> => Promise.resolve();

function buildForm(): FormVM<Connection> {
  // docs-snippet:start validation-rules-usage
  const form = new FormVM<Connection>({
    initial,
    persister: save,
    validators: {
      ...required<Connection>(["bucket", "region"]),
      // Fail fast: the URL rule runs only when the field is not empty.
      endpoint: firstError(
        (m) => (m.endpoint.trim() === "" ? "Required" : null),
        (m) => (/^https?:\/\/\S+$/.test(m.endpoint) ? null : "Not a URL"),
      ),
      port: when(
        (m) => m.customPort,
        (m) => (m.port > 0 && m.port < 65_536 ? null : "Out of range"),
      ),
    },
  });
  // docs-snippet:end validation-rules-usage
  return form;
}

describe("validation-rule recipes", () => {
  it("required gives one error per named field; firstError passes a valid value", () => {
    const form = buildForm();
    expect(form.errors).toEqual({ bucket: "Required", region: "Required", endpoint: "Required" });
    form.setModel({ ...form.model, endpoint: "s3.example" });
    expect(form.fieldError("endpoint")).toBe("Not a URL");
    form.setModel({ ...form.model, endpoint: "https://" });
    expect(form.fieldError("endpoint")).toBe("Not a URL");
    form.setModel({ ...form.model, endpoint: "https://s3.example" });
    expect(form.fieldError("endpoint")).toBeUndefined();
    form.dispose();
  });

  it("firstError stops at the first failing rule, and an empty one passes", () => {
    const second = vi.fn((_: Connection) => "second");
    const rule = firstError<Connection>((m) => (m.endpoint === "" ? "first" : null), second);
    expect(rule(initial)).toBe("first");
    expect(second).not.toHaveBeenCalled();
    expect(rule({ ...initial, endpoint: "x" })).toBe("second");
    expect(firstError<Connection>()(initial)).toBeNull();
  });

  it("when runs its rule only while the condition holds", () => {
    const form = buildForm();
    expect(form.fieldError("port")).toBeUndefined();
    form.setModel({ ...form.model, customPort: true });
    expect(form.fieldError("port")).toBe("Out of range");
    form.setModel({ ...form.model, port: 9000 });
    expect(form.fieldError("port")).toBeUndefined();
    form.dispose();
  });

  it("a throwing rule fails the update and leaves the form unchanged", () => {
    const explode = (m: Connection) => {
      if (m.bucket === "boom") throw new Error("rule failed");
      return null;
    };
    const form = new FormVM<Connection>({
      initial: { ...initial, bucket: "b" },
      persister: save,
      validators: { bucket: firstError(explode) },
    });
    expect(() => form.setModel({ ...form.model, bucket: "boom" })).toThrow("rule failed");
    expect(form.model.bucket).toBe("b");
    form.dispose();
  });
});
