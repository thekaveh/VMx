/**
 * The development switch and the stream-fed error route of the registered reactive state layer (R19.11, R19.13, R16).
 *
 * A VM's diagnostics are on when its hub has development diagnostics on (R19.11). The owner supplies that value. A
 * VM whose hub is not a `MessageHub` takes the Node default: `NODE_ENV` is `development` or `test`. The process-wide
 * override of R19.13 decides for every owner while it is set.
 */
import { reportUnhandled } from "../services/reportUnhandled.js";
import type { NodeOwner } from "./graph.js";

interface ProcessLike {
  readonly env?: Readonly<Record<string, string | undefined>>;
}

const NODE_ENV = (globalThis as { readonly process?: ProcessLike }).process?.env?.["NODE_ENV"];
const NODE_DEVELOPMENT = NODE_ENV === "development" || NODE_ENV === "test";

let developmentOverride: boolean | null = null;

/** Reads a `MessageHub`'s own switch, or null for any other hub. `MessageHub` installs it from its static block. */
let readHubSwitch: (hub: object) => boolean | null = () => null;

/** Installs the reader of a `MessageHub`'s development switch; `MessageHub` calls it from its static block. */
export function setHubDevelopmentDiagnostics(reader: (hub: object) => boolean | null): void {
  readHubSwitch = reader;
}

/**
 * R19.11: the development switch of a view-model whose hub is `hub`: a `MessageHub`'s own option
 * (`MessageHubOptions.developmentDiagnostics`). A `RecordingMessageHub`, a `NullMessageHub` or a custom hub takes the
 * Node default.
 */
export function hubDevelopmentDiagnostics(hub: object): boolean {
  return readHubSwitch(hub) ?? NODE_DEVELOPMENT;
}

/** Overrides the development switch for every owner and every drain (R19.13); `null` restores R19.11. */
export function setReactiveDevelopmentDiagnostics(enabled: boolean | null): void {
  developmentOverride = enabled;
}

/**
 * True while the development diagnostics are on for a drain whose bound owner is `owner` (R19.11). A null owner takes
 * the Node default.
 */
export function developmentDiagnosticsFor(owner: NodeOwner | null): boolean {
  if (developmentOverride !== null) return developmentOverride;
  return owner === null ? NODE_DEVELOPMENT : owner.developmentDiagnostics;
}

/** The TypeScript stream-fed route (ADR-0200): rxjs `config.onUnhandledError`, asynchronously (R16.3, R16.10). */
export function reportStreamFed(error: unknown): void {
  reportUnhandled(error);
}
