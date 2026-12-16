import {
  validate,
  type GeneratedValidationError,
} from "./consumerConformanceValidator.generated.js";
import schema from "./schemas/consumer-conformance-v1.schema.json" with {
  type: "json",
};
import {
  ConsumerConformanceValidationError,
  type ConsumerConformanceValidationIssue,
} from "./errors.js";
import type { ConsumerConformanceSuite } from "./types.js";

export const consumerConformanceSchema = schema as Readonly<
  Record<string, unknown>
>;

export function parseConsumerConformance(
  input: unknown,
): ConsumerConformanceSuite {
  if (!validate(input)) {
    throw new ConsumerConformanceValidationError(
      (validate.errors ?? []).map(toValidationIssue),
    );
  }
  const suite = input as ConsumerConformanceSuite;
  const duplicateIssues = duplicateCaseIdIssues(suite);
  if (duplicateIssues.length > 0) {
    throw new ConsumerConformanceValidationError(duplicateIssues);
  }
  return suite;
}

function duplicateCaseIdIssues(
  suite: ConsumerConformanceSuite,
): ConsumerConformanceValidationIssue[] {
  const seen = new Set<string>();
  const issues: ConsumerConformanceValidationIssue[] = [];
  suite.cases.forEach((testCase, index) => {
    if (seen.has(testCase.id)) {
      issues.push({
        path: `/cases/${String(index)}/id`,
        keyword: "uniqueCaseId",
        message: `must be unique; ${testCase.id} is already used`,
        schemaPath: "#/$defs/case/properties/id",
      });
    }
    seen.add(testCase.id);
  });
  return issues;
}

function toValidationIssue(
  error: GeneratedValidationError,
): ConsumerConformanceValidationIssue {
  const params = error.params;
  const missing =
    error.keyword === "required" && typeof params["missingProperty"] === "string"
      ? params["missingProperty"]
      : null;
  const additional =
    error.keyword === "additionalProperties" &&
    typeof params["additionalProperty"] === "string"
      ? params["additionalProperty"]
      : null;
  const property = missing ?? additional;
  const path = property === null
    ? error.instancePath || "/"
    : `${error.instancePath}/${escapePointerSegment(property)}`;

  return {
    path,
    keyword: error.keyword,
    message: error.message ?? "schema validation failed",
    schemaPath: error.schemaPath,
  };
}

function escapePointerSegment(value: string): string {
  return value.split("~").join("~0").split("/").join("~1");
}
