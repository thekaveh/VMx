// A recipe shown in docs/content/primitives/viewmodel-families/specialized/form-vm.md.
// `make docs-check` keeps the page equal to the docs-snippet region.
// No conformance ID (a recipe; #382).
import { describe, expect, it } from "vitest";
import { FormVM, type ModelValidator } from "../../../src/index.js";

// docs-snippet:start standard-schema
// The part of the Standard Schema v1 interface that the adapter reads.
interface StandardIssue {
  readonly message: string;
  readonly path?: ReadonlyArray<PropertyKey | { readonly key: PropertyKey }> | undefined;
}
type StandardResult =
  | { readonly value: unknown; readonly issues?: undefined }
  | { readonly issues: ReadonlyArray<StandardIssue> };
interface StandardSchemaV1 {
  readonly "~standard": {
    readonly version: 1;
    readonly vendor: string;
    readonly validate: (value: unknown) => StandardResult | Promise<StandardResult>;
  };
}

/**
 * A model validator from a schema. A key is the issue path joined with
 * dots ("address.city", "tags.1"); an issue without a path has the key "".
 * The first issue for a key wins.
 */
function schemaValidator<TM>(schema: StandardSchemaV1): ModelValidator<TM> {
  return (model) => {
    const result = schema["~standard"].validate(model);
    if ("then" in result) {
      throw new Error("FormVM validators are synchronous; this schema is asynchronous");
    }
    const errors = new Map<string, string>();
    for (const issue of result.issues ?? []) {
      const key = (issue.path ?? [])
        .map((segment) => String(typeof segment === "object" ? segment.key : segment))
        .join(".");
      if (!errors.has(key)) errors.set(key, issue.message);
    }
    return Object.fromEntries(errors);
  };
}
// docs-snippet:end standard-schema

interface Contact {
  readonly name: string;
  readonly address: { readonly city: string };
  readonly tags: readonly string[];
}

const contactSchema: StandardSchemaV1 = {
  "~standard": {
    version: 1,
    vendor: "test",
    validate: (value) => {
      const contact = value as Contact;
      const issues: StandardIssue[] = [];
      if (contact.name.trim() === "") issues.push({ message: "Required", path: ["name"] });
      if (contact.name.length > 5) issues.push({ message: "Too long", path: ["name"] });
      if (contact.address.city === "") {
        issues.push({ message: "Required", path: ["address", { key: "city" }] });
      }
      contact.tags.forEach((tag, index) => {
        if (tag === "") issues.push({ message: "Empty tag", path: ["tags", index] });
      });
      if (contact.name !== "" && contact.name === contact.address.city) {
        issues.push({ message: "Name and city must differ" });
      }
      return issues.length === 0 ? { value } : { issues };
    },
  },
};

const save = (): Promise<void> => Promise.resolve();
const valid: Contact = { name: "Ada", address: { city: "Rome" }, tags: ["a"] };

describe("Standard Schema recipe", () => {
  it("maps nested and indexed issue paths to dotted keys", () => {
    const form = new FormVM<Contact>({
      initial: { name: "", address: { city: "" }, tags: ["a", ""] },
      persister: save,
      modelValidator: schemaValidator(contactSchema),
    });
    expect(form.errors).toEqual({
      name: "Required",
      "address.city": "Required",
      "tags.1": "Empty tag",
    });
    form.setModel(valid);
    expect(form.isValid).toBe(true);
    form.dispose();
  });

  it("keys a form-level issue with the empty string", () => {
    const form = new FormVM<Contact>({
      initial: { ...valid, name: "Romeoo", address: { city: "Romeoo" } },
      persister: save,
      modelValidator: schemaValidator(contactSchema),
    });
    expect(form.errors).toEqual({ name: "Too long", "": "Name and city must differ" });
    form.dispose();
  });

  it("keeps the first issue when two issues share a key", () => {
    // Six spaces: blank, so "Required", and longer than 5, so "Too long".
    const errors = schemaValidator<Contact>(contactSchema)({ ...valid, name: "      " });
    expect(errors).toEqual({ name: "Required" });
  });

  it("keeps a __proto__ path as an ordinary key", () => {
    const schema: StandardSchemaV1 = {
      "~standard": {
        version: 1,
        vendor: "test",
        validate: () => ({ issues: [{ message: "Bad", path: ["__proto__"] }] }),
      },
    };
    const errors = schemaValidator<Contact>(schema)(valid);
    expect(Object.keys(errors)).toEqual(["__proto__"]);
  });

  it("refuses an asynchronous schema when the form is built", () => {
    const schema: StandardSchemaV1 = {
      "~standard": {
        version: 1,
        vendor: "test",
        validate: (value) => Promise.resolve({ value }),
      },
    };
    expect(
      () =>
        new FormVM<Contact>({
          initial: valid,
          persister: save,
          modelValidator: schemaValidator(schema),
        }),
    ).toThrow("asynchronous");
  });

  it("refuses a schema that returns a thenable that is not a native Promise", () => {
    const thenable = {
      then: (resolve: (result: StandardResult) => void) => resolve({ value: valid }),
    };
    const schema: StandardSchemaV1 = {
      "~standard": {
        version: 1,
        vendor: "test",
        validate: () => thenable as unknown as Promise<StandardResult>,
      },
    };
    expect(
      () =>
        new FormVM<Contact>({
          initial: valid,
          persister: save,
          modelValidator: schemaValidator(schema),
        }),
    ).toThrow("asynchronous");
  });
});
