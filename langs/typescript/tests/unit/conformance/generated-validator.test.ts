import { execFileSync } from "node:child_process";
import { Ajv2020 } from "ajv/dist/2020.js";
import { describe, expect, it } from "vitest";
import { validate } from "../../../src/conformance/consumerConformanceValidator.generated.js";
import { consumerConformanceSchema } from "../../../src/conformance/schema.js";

const valid = {
  "$schema-version": "1.0.0",
  suite: "demo-vm",
  cases: [{ id: "DEMO-001", description: "d", steps: [{ kind: "invoke", operation: "inc" }] }],
};
const inputs: unknown[] = [
  valid,
  {},
  null,
  "text",
  { ...valid, "$schema-version": "2.0.0" },
  { ...valid, suite: "" },
  { ...valid, extra: true },
  { ...valid, cases: [{ id: "", steps: [{ kind: "unknown" }] }] },
  { ...valid, cases: [{ id: "DEMO-001", steps: [{ kind: "assert-state", path: 3 }] }] },
];

describe("generated consumer conformance validator", () => {
  it("matches a fresh generation from the schema", () => {
    expect(() =>
      execFileSync(process.execPath, ["scripts/generate-conformance-validator.mjs", "--check"]),
    ).not.toThrow();
  });

  it("gives the same result and errors as runtime Ajv", () => {
    const runtime = new Ajv2020({ allErrors: true, strict: true }).compile(consumerConformanceSchema);
    for (const input of inputs) {
      expect(validate(input)).toBe(runtime(input));
      expect(validate.errors ?? null).toEqual(runtime.errors ?? null);
    }
  });
});
