/**
 * Executable form of the traced-loader recipe in
 * docs/content/flavors/typescript.md (#408). No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  AsyncRelayCommand,
  AsyncResourceStatus,
  AsyncResourceVM,
  MessageHub,
  NullDispatcher,
} from "../../src/index.js";

// docs-snippet:start traced-loader
type Outcome = "ok" | "cancelled" | "error";

/** The application's tracer: an OpenTelemetry span, a log line, a metric. */
type StartSpan = (name: string) => { end(outcome: Outcome, error?: unknown): void };

/**
 * Reports one outcome per call. A rejection named "AbortError", or any end
 * after the signal aborted, is a cancellation, as spec 23 §7 classifies it.
 */
function traced<T>(
  name: string,
  startSpan: StartSpan,
  work: (signal: AbortSignal) => Promise<T>,
): (signal: AbortSignal) => Promise<T> {
  return async (signal) => {
    const span = startSpan(name);
    try {
      const value = await work(signal);
      span.end(signal.aborted ? "cancelled" : "ok");
      return value;
    } catch (error) {
      const aborted = signal.aborted || (error as { name?: unknown } | null)?.name === "AbortError";
      span.end(aborted ? "cancelled" : "error", error);
      throw error;
    }
  };
}
// docs-snippet:end traced-loader

describe("traced loader recipe", () => {
  function tracer() {
    const spans: { name: string; ends: number; outcome?: Outcome }[] = [];
    const startSpan: StartSpan = (name) => {
      const span: { name: string; ends: number; outcome?: Outcome } = { name, ends: 0 };
      spans.push(span);
      return {
        end: (outcome) => {
          span.ends += 1;
          span.outcome = outcome;
        },
      };
    };
    return { spans, startSpan };
  }

  it("reports success, failure and cancellation once each", async () => {
    const { spans, startSpan } = tracer();
    const hub = new MessageHub();
    const dispatcher = NullDispatcher.INSTANCE;
    let next: () => Promise<number> = () => Promise.resolve(1);
    const api = { fetch: (_signal: AbortSignal) => next() };
    // docs-snippet:start traced-loader-use
    const resource = new AsyncResourceVM({
      name: "metrics",
      hub,
      dispatcher,
      loader: traced("metrics.load", startSpan, (signal) => api.fetch(signal)),
    });
    const refresh = AsyncRelayCommand.builder()
      .task(traced("metrics.refresh", startSpan, (signal) => resource.refresh(signal)))
      .build();
    // docs-snippet:end traced-loader-use
    await resource.load();
    next = () => Promise.reject(new Error("offline"));
    await resource.reload();
    expect(resource.state.status).toBe(AsyncResourceStatus.Error);
    let release!: (v: number) => void;
    next = () => new Promise<number>((resolve) => { release = resolve; });
    const pending = resource.reload();
    resource.cancel();
    release(3);
    await pending;
    next = () => Promise.resolve(4);
    await refresh.executeAsync(); // from Error, refresh() reloads
    expect(spans.map((s) => `${s.name}:${s.outcome}`)).toEqual([
      "metrics.load:ok",
      "metrics.load:error",
      "metrics.load:cancelled",
      "metrics.refresh:ok", // the refresh span starts first and contains the load
      "metrics.load:ok",
    ]);
    expect(spans.every((s) => s.ends === 1)).toBe(true);
    resource.dispose();
  });

  it("classifies a rejection by its name when the signal did not abort", async () => {
    const { spans, startSpan } = tracer();
    const { signal } = new AbortController();
    const cancelled = Object.assign(new Error("shared request cancelled"), { name: "AbortError" });
    const timedOut = Object.assign(new Error("timed out"), { name: "TimeoutError" });

    await expect(traced("a", startSpan, () => Promise.reject(cancelled))(signal)).rejects.toBe(cancelled);
    await expect(traced("b", startSpan, () => Promise.reject(timedOut))(signal)).rejects.toBe(timedOut);

    expect(spans.map((s) => `${s.name}:${s.outcome}`)).toEqual(["a:cancelled", "b:error"]);
    expect(spans.every((s) => s.ends === 1)).toBe(true);
  });
});
