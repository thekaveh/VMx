/** Throws the null-child refusal of a container (internal; not exported from the package). */
export function requireChild(value: unknown): void {
  if (value == null) throw new Error("child must not be null");
}
