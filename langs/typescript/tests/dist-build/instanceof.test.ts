/**
 * VMX-024 regression — shared first-party class identity across published
 * entry points.
 *
 * The dual-entry build (`.` and `./notifications`) previously bundled with
 * `splitting:false`, which re-emitted `RelayCommand` into BOTH the main and the
 * notifications bundles. A command obtained from `@thekaveh/vmx/notifications`
 * therefore failed `instanceof RelayCommand` against the class exported from
 * `@thekaveh/vmx`, breaking any consumer that mixed the two entry points.
 *
 * This guarantee can only be proven against the BUILT dist — the source tree
 * shares a single module, so the bug is invisible to source-level tests. The
 * Vitest global setup builds the package before workers start, and this test
 * dynamically imports both built entry points.
 */
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { queueScheduler } from "rxjs";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const pkgRoot = resolve(here, "..", "..");
const distIndex = resolve(pkgRoot, "dist", "index.js");
const distNotifications = resolve(pkgRoot, "dist", "notifications.js");
const require = createRequire(import.meta.url);
const rootSubpath = "@thekaveh/vmx";
const conformanceSubpath = "@thekaveh/vmx/conformance";
const testingSubpath = "@thekaveh/vmx/testing";
const devtoolsSubpath = "@thekaveh/vmx/devtools";

type MainModule = typeof import("../../src/index.js");
type NotificationsModule = typeof import("../../src/notifications/index.js");

describe("VMX-024: shared class identity across published entry points", () => {
  it("a ./notifications command is instanceof RelayCommand from the main entry", async () => {
    const main = (await import(pathToFileURL(distIndex).href)) as MainModule;
    const notifications = (await import(
      pathToFileURL(distNotifications).href
    )) as NotificationsModule;

    const hub = new notifications.NotificationHub();
    const notification = new notifications.Notification(
      notifications.NotificationType.Confirmation,
      "confirm?",
    );
    void hub.post(notification);
    const vm = new notifications.ConfirmationVM(
      notification,
      hub,
      queueScheduler,
    );

    // Before VMX-024 (splitting:true) these were FALSE — each entry point
    // carried its own re-bundled RelayCommand class.
    expect(vm.approveCommand).toBeInstanceOf(main.RelayCommand);
    expect(vm.rejectCommand).toBeInstanceOf(main.RelayCommand);
    expect(vm.dismissCommand).toBeInstanceOf(main.RelayCommand);

    vm.dispose();
    hub.dispose();
  });
});

describe("built consumer conformance entry point", () => {
  it("loads the same public API from ESM and CommonJS", async () => {
    const esm = (await import(conformanceSubpath)) as Record<string, unknown>;
    const commonjs = require(conformanceSubpath) as Record<string, unknown>;

    for (const module of [esm, commonjs]) {
      expect(module["parseConsumerConformance"]).toBeTypeOf("function");
      expect(module["runConsumerConformance"]).toBeTypeOf("function");
      expect(module["adaptCommandTruthTableFixture"]).toBeTypeOf("function");
      expect(module["consumerConformanceSchema"]).toBeTypeOf("object");
    }
  });

  it("adapts the fixture that the package exports under ./fixtures/*", () => {
    const fixture = require("@thekaveh/vmx/fixtures/command-truthtable.json") as unknown;
    const { adaptCommandTruthTableFixture } = require(conformanceSubpath) as {
      adaptCommandTruthTableFixture: (input: unknown) => { cases: unknown[] };
    };

    expect(adaptCommandTruthTableFixture(fixture).cases.length).toBeGreaterThan(0);
  });

  it("keeps conformance tooling and Ajv out of the root entry", async () => {
    const root = (await import(rootSubpath)) as Record<string, unknown>;
    const rootEsm = readFileSync(resolve(pkgRoot, "dist", "index.js"), "utf8");
    const rootCjs = readFileSync(resolve(pkgRoot, "dist", "index.cjs"), "utf8");

    expect(root["runConsumerConformance"]).toBeUndefined();
    expect(rootEsm).not.toContain("Ajv2020");
    expect(rootCjs).not.toContain("Ajv2020");
  });
});

describe("built testing entry point", () => {
  it("loads the same runner-neutral API from ESM and CommonJS", async () => {
    const esm = (await import(testingSubpath)) as Record<string, unknown>;
    const commonjs = require(testingSubpath) as Record<string, unknown>;

    for (const module of [esm, commonjs]) {
      expect(module["RecordingMessageHub"]).toBeTypeOf("function");
      expect(module["ManualDispatcher"]).toBeTypeOf("function");
      expect(module["recordPropertyChanges"]).toBeTypeOf("function");
      expect(module["recordObservableList"]).toBeTypeOf("function");
      expect(module["CommandDouble"]).toBeTypeOf("function");
      expect(module["AsyncCommandDouble"]).toBeTypeOf("function");
      expect(module["createFormHarness"]).toBeTypeOf("function");
    }
  });

  it("keeps testing-only helpers out of the root entry", async () => {
    const root = (await import(rootSubpath)) as Record<string, unknown>;
    const rootEsm = readFileSync(resolve(pkgRoot, "dist", "index.js"), "utf8");
    const rootCjs = readFileSync(resolve(pkgRoot, "dist", "index.cjs"), "utf8");

    expect(root["RecordingMessageHub"]).toBeUndefined();
    expect(root["createFormHarness"]).toBeUndefined();
    expect(rootEsm).not.toContain("RecordingMessageHub");
    expect(rootCjs).not.toContain("RecordingMessageHub");
  });
});

describe("built devtools entry point", () => {
  it("loads the same transport-neutral API from ESM and CommonJS", async () => {
    const esm = (await import(devtoolsSubpath)) as Record<string, unknown>;
    const commonjs = require(devtoolsSubpath) as Record<string, unknown>;

    for (const module of [esm, commonjs]) {
      expect(module["observeHub"]).toBeTypeOf("function");
      expect(module["connectReduxDevtools"]).toBeTypeOf("function");
      expect(module["sanitizeDevtoolsValue"]).toBeTypeOf("function");
    }
  });

  it("keeps canonical built-in action names in packed ESM and CommonJS behavior", async () => {
    interface BuiltHub {
      send(message: unknown): void;
      dispose(): void;
    }
    interface BuiltRoot {
      MessageHub: new () => BuiltHub;
      PropertyChangedMessage: { create(sender: unknown, name: string, property: string): unknown };
    }
    interface BuiltDevtools {
      observeHub(
        hub: BuiltHub,
        sink: (event: { action: Record<string, unknown> }) => void,
      ): { dispose(): void };
    }
    const variants = [
      {
        root: (await import(rootSubpath)) as unknown as BuiltRoot,
        devtools: (await import(devtoolsSubpath)) as unknown as BuiltDevtools,
      },
      {
        root: require(rootSubpath) as BuiltRoot,
        devtools: require(devtoolsSubpath) as BuiltDevtools,
      },
    ];

    for (const { root, devtools } of variants) {
      const hub = new root.MessageHub();
      const actions: Array<Record<string, unknown>> = [];
      const connection = devtools.observeHub(
        hub,
        (event: { action: Record<string, unknown> }) => actions.push(event.action),
      );
      hub.send(root.PropertyChangedMessage.create({}, "VM", "route"));

      expect(actions[0]?.["type"]).toBe("PropertyChangedMessage/VM/route");
      expect(actions[0]?.["messageType"]).toBe("PropertyChangedMessage");
      connection.dispose();
      hub.dispose();
    }
  });

  it("keeps optional observability code out of the root entry", async () => {
    const root = (await import(rootSubpath)) as Record<string, unknown>;
    const rootEsm = readFileSync(resolve(pkgRoot, "dist", "index.js"), "utf8");
    const rootCjs = readFileSync(resolve(pkgRoot, "dist", "index.cjs"), "utf8");

    expect(root["observeHub"]).toBeUndefined();
    expect(root["connectReduxDevtools"]).toBeUndefined();
    expect(rootEsm).not.toContain("connectReduxDevtools");
    expect(rootCjs).not.toContain("connectReduxDevtools");
  });
});
