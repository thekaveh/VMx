// Types for consumerConformanceValidator.generated.js. Edit by hand only when
// scripts/generate-conformance-validator.mjs changes its export.
export interface GeneratedValidationError {
  readonly instancePath: string;
  readonly schemaPath: string;
  readonly keyword: string;
  readonly params: Record<string, unknown>;
  readonly message?: string;
}

export interface GeneratedValidator {
  (data: unknown): boolean;
  errors?: GeneratedValidationError[] | null;
}

export declare const validate: GeneratedValidator;
export default validate;
