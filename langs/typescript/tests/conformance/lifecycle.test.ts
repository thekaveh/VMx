import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import {
  ConstructionStatus,
  StatusTransitionError,
  MessageHub,
  ComponentVM,
  CompositeVM,
  CompositeVMOf,
  GroupVM,
  AggregateVM1,
  AggregateVM2,
  AggregateVM3,
  AggregateVM4,
  AggregateVM5,
  AggregateVM6,
  ComponentVMBase,
  ConstructionStatusChangedMessage,
  ViewModelType,
  type IMessage,
  type IMessageHub,
} from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

const __dirname = dirname(fileURLToPath(import.meta.url));

function makeVM(name = "vm") {
  return ComponentVM.builder()
    .name(name)
    .services(makeHub(), makeDispatcher())
    .build();
}

class DisposeProbeVM extends ComponentVMBase {
  constructor(
    name: string,
    hub: IMessageHub,
    private readonly disposeHook: () => void = () => undefined,
  ) {
    super({ name, hint: "", hub, dispatcher: makeDispatcher() });
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  protected override _onDispose(): void {
    this.disposeHook();
  }
}

class DisposedPublicationFaultHub extends MessageHub {
  constructor(private readonly failure: Error) {
    super({ developmentDiagnostics: false });
  }

  override send(message: IMessage): void {
    if (
      message instanceof ConstructionStatusChangedMessage
      && message.status === ConstructionStatus.Disposed
    ) {
      throw this.failure;
    }
    super.send(message);
  }
}

class StatusPublicationFaultHub extends MessageHub {
  readonly #failures: Array<{
    status: ConstructionStatus;
    remaining: number;
    failure: Error;
  }> = [];

  constructor() {
    super({ developmentDiagnostics: false });
  }

  failNext(status: ConstructionStatus, failure: Error, occurrence = 1): void {
    this.#failures.push({ status, remaining: occurrence, failure });
  }

  override send(message: IMessage): void {
    if (message instanceof ConstructionStatusChangedMessage) {
      const index = this.#failures.findIndex(({ status }) => status === message.status);
      const pending = this.#failures[index];
      if (pending !== undefined && --pending.remaining === 0) {
        this.#failures.splice(index, 1);
        throw pending.failure;
      }
    }
    super.send(message);
  }
}

class HookLeaseProbeVM extends ComponentVMBase {
  constructor(
    hub: MessageHub,
    onConstruct: () => void,
    private readonly onDispose: () => void,
  ) {
    super({
      name: "hook-lease",
      hint: "",
      hub,
      dispatcher: makeDispatcher(),
      onConstruct,
    });
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  protected override _onDispose(): void {
    this.onDispose();
  }
}

// ---------------------------------------------------------------------------
// LIFE-001
// ---------------------------------------------------------------------------

describe("LIFE-001", () => {
  it("construct from Destructed transitions through Constructing to Constructed", () => {
    const hub = makeHub();
    const vm = ComponentVM.builder().name("v").services(hub, makeDispatcher()).build();
    const observed: ConstructionStatus[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof ConstructionStatusChangedMessage) observed.push(m.status);
    });

    vm.construct();

    expect(observed).toEqual([ConstructionStatus.Constructing, ConstructionStatus.Constructed]);
    expect(vm.isConstructed).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// LIFE-002
// ---------------------------------------------------------------------------

describe("LIFE-002", () => {
  it("destruct from Constructed transitions through Destructing to Destructed", () => {
    const hub = makeHub();
    const vm = ComponentVM.builder().name("v").services(hub, makeDispatcher()).build();
    vm.construct();
    const observed: ConstructionStatus[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof ConstructionStatusChangedMessage) observed.push(m.status);
    });

    vm.destruct();

    expect(observed).toEqual([ConstructionStatus.Destructing, ConstructionStatus.Destructed]);
    expect(vm.isConstructed).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// LIFE-003
// ---------------------------------------------------------------------------

describe("LIFE-003", () => {
  it("reconstruct emits the full Destruct then Construct sequence", () => {
    const hub = makeHub();
    const vm = ComponentVM.builder().name("v").services(hub, makeDispatcher()).build();
    vm.construct();
    const observed: ConstructionStatus[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof ConstructionStatusChangedMessage) observed.push(m.status);
    });

    vm.reconstruct();

    expect(observed).toEqual([
      ConstructionStatus.Destructing,
      ConstructionStatus.Destructed,
      ConstructionStatus.Constructing,
      ConstructionStatus.Constructed,
    ]);
  });
});

// ---------------------------------------------------------------------------
// LIFE-004
// ---------------------------------------------------------------------------

describe("LIFE-004", () => {
  it("dispose transitions to Disposed from any state and emits message", () => {
    const states: ConstructionStatus[] = [
      ConstructionStatus.Destructed,
      ConstructionStatus.Constructed,
    ];
    for (const fromStatus of states) {
      const hub = makeHub();
      const vm = ComponentVM.builder().name("v").services(hub, makeDispatcher()).build();
      if (fromStatus === ConstructionStatus.Constructed) vm.construct();
      const observed: ConstructionStatus[] = [];
      hub.messages.subscribe((m) => {
        if (m instanceof ConstructionStatusChangedMessage) observed.push(m.status);
      });

      vm.dispose();

      expect(vm.status).toBe(ConstructionStatus.Disposed);
      expect(observed).toContain(ConstructionStatus.Disposed);
    }
  });

  it("dispose from Constructing and Destructing reaches Disposed and publishes it once", () => {
    for (const state of ["constructing", "destructing"] as const) {
      const hub = makeHub();
      let vm: ComponentVM;
      const builder = ComponentVM.builder().name(`life-004-${state}`).services(hub, makeDispatcher());
      vm = (state === "constructing"
        ? builder.onConstruct(() => vm.dispose())
        : builder.onDestruct(() => vm.dispose())
      ).build();
      const disposed: ConstructionStatus[] = [];
      hub.messages.subscribe((m) => {
        if (m instanceof ConstructionStatusChangedMessage && m.status === ConstructionStatus.Disposed) {
          disposed.push(m.status);
        }
      });

      if (state === "constructing") {
        vm.construct();
      } else {
        vm.construct();
        vm.destruct();
      }

      expect(vm.status).toBe(ConstructionStatus.Disposed);
      expect(disposed).toHaveLength(1);
    }
  });

  it("suppresses a hook when a status observer disposes first", () => {
    for (const phase of [ConstructionStatus.Constructing, ConstructionStatus.Destructing]) {
      const hub = makeHub();
      let hookCalls = 0;
      const vm = ComponentVM.builder()
        .name("observer-dispose")
        .services(hub, makeDispatcher())
        .onConstruct(() => { hookCalls += 1; })
        .onDestruct(() => { hookCalls += 1; })
        .build();
      if (phase === ConstructionStatus.Destructing) vm.construct();
      hookCalls = 0;
      hub.messages.subscribe((message) => {
        if (message instanceof ConstructionStatusChangedMessage && message.status === phase) {
          vm.dispose();
        }
      });

      if (phase === ConstructionStatus.Constructing) vm.construct();
      else vm.destruct();

      expect(vm.status).toBe(ConstructionStatus.Disposed);
      expect(hookCalls).toBe(0);
    }
  });

  it("does not enter reconstruct's construct hook after destruct disposes", () => {
    let constructCalls = 0;
    let disposeDuringDestruct = false;
    let vm: ComponentVM;
    vm = ComponentVM.builder()
      .name("reconstruct-dispose")
      .services(makeHub(), makeDispatcher())
      .onConstruct(() => { constructCalls += 1; })
      .onDestruct(() => { if (disposeDuringDestruct) vm.dispose(); })
      .build();
    vm.construct();
    disposeDuringDestruct = true;

    vm.reconstruct();

    expect(vm.status).toBe(ConstructionStatus.Disposed);
    expect(constructCalls).toBe(1);
  });
});

describe("LIFE-015", () => {
  it("defers terminal cleanup until an admitted hook returns", () => {
    const trace: string[] = [];
    let vm: HookLeaseProbeVM;
    vm = new HookLeaseProbeVM(
      makeHub(),
      () => {
        trace.push("hook:start");
        vm.dispose();
        trace.push("hook:end");
      },
      () => trace.push("cleanup"),
    );

    vm.construct();

    expect(trace).toEqual(["hook:start", "hook:end", "cleanup"]);
    expect(vm.status).toBe(ConstructionStatus.Disposed);
  });

  // ADR-0252: a dispose from the container's own construct hook supersedes the
  // hook. Population is a post-hook container action, so no factory runs, no
  // child attaches, and construct() returns without an error (spec/02 §2.4).
  it("skips CompositeVM population when its construct hook disposes it", () => {
    let factoryCalls = 0;
    let composite!: CompositeVM<ComponentVM>;
    composite = CompositeVM.builder<ComponentVM>()
      .name("life-015-composite")
      .services(makeHub(), makeDispatcher())
      .children(() => {
        factoryCalls += 1;
        return [makeVM("late")];
      })
      .onConstruct(() => composite.dispose())
      .build();

    expect(() => composite.construct()).not.toThrow();

    expect(factoryCalls).toBe(0);
    expect(composite.count).toBe(0);
    expect(composite.status).toBe(ConstructionStatus.Disposed);
  });

  it("skips CompositeVMOf population when its construct hook disposes it", () => {
    let factoryCalls = 0;
    let composite!: CompositeVMOf<string, ComponentVM>;
    composite = CompositeVMOf.builder<string, ComponentVM>()
      .name("life-015-composite-of")
      .services(makeHub(), makeDispatcher())
      .childrenModels(() => {
        factoryCalls += 1;
        return ["late"];
      })
      .childModelToChildViewModel((model) => makeVM(model))
      .onConstruct(() => composite.dispose())
      .build();

    expect(() => composite.construct()).not.toThrow();

    expect(factoryCalls).toBe(0);
    expect(composite.count).toBe(0);
    expect(composite.status).toBe(ConstructionStatus.Disposed);
  });

  it("skips GroupVM population when its construct hook disposes it", () => {
    let factoryCalls = 0;
    let group!: GroupVM<ComponentVM>;
    group = GroupVM.builder<ComponentVM>()
      .name("life-015-group")
      .services(makeHub(), makeDispatcher())
      .children(() => {
        factoryCalls += 1;
        return [makeVM("late")];
      })
      .onConstruct(() => group.dispose())
      .build();

    expect(() => group.construct()).not.toThrow();

    expect(factoryCalls).toBe(0);
    expect(group.count).toBe(0);
    expect(group.status).toBe(ConstructionStatus.Disposed);
  });

  // ADR-0252 §2.4: a dispose that a current publication defers is not an admitted
  // supersession. Population still runs, and its attach is refused with the
  // disposing error. The factory runs once, nothing attaches, and the deferred
  // dispose completes when the publication ends.
  it("refuses CompositeVM population when its construct hook's dispose is deferred by a publication", () => {
    let factoryCalls = 0;
    let composite!: CompositeVM<ComponentVM>;
    let publications = 0;
    let constructError: unknown = null;
    composite = CompositeVM.builder<ComponentVM>()
      .name("life-015-deferred-composite")
      .services(makeHub(), makeDispatcher())
      .children(() => {
        factoryCalls += 1;
        return [makeVM("late")];
      })
      .onConstruct(() => composite.dispose())
      .onCurrentChanged((vm) => {
        publications += 1;
        if (vm === null || publications > 1) return;
        try {
          composite.construct();
        } catch (error) {
          constructError = error;
        }
      })
      .build();
    const kept = makeVM("kept");
    composite.add(kept);

    composite.current = kept;

    expect(constructError).toBeInstanceOf(Error);
    expect((constructError as Error).message).toBe(
      "Cannot attach a child while the container is disposing",
    );
    expect(factoryCalls).toBe(1);
    expect(composite.count).toBe(1);
    expect(composite.status).toBe(ConstructionStatus.Disposed);
  });

  // ADR-0252 §2.4: the same for a GroupVM, deferred by its own membership
  // transaction. The collection-changed event of add() runs inside that transaction.
  it("refuses GroupVM population when its construct hook's dispose is deferred by a membership transaction", () => {
    let factoryCalls = 0;
    let group!: GroupVM<ComponentVM>;
    let notifications = 0;
    let constructError: unknown = null;
    group = GroupVM.builder<ComponentVM>()
      .name("life-015-deferred-group")
      .services(makeHub(), makeDispatcher())
      .children(() => {
        factoryCalls += 1;
        return [makeVM("late")];
      })
      .onConstruct(() => group.dispose())
      .build();
    group.collectionChanged.subscribe(() => {
      notifications += 1;
      if (notifications > 1) return;
      try {
        group.construct();
      } catch (error) {
        constructError = error;
      }
    });

    group.add(makeVM("kept"));

    expect(constructError).toBeInstanceOf(Error);
    expect((constructError as Error).message).toBe(
      "Cannot attach a child while the container is disposing",
    );
    expect(factoryCalls).toBe(1);
    expect(group.count).toBe(1);
    expect(group.status).toBe(ConstructionStatus.Disposed);
  });
});

// ---------------------------------------------------------------------------
// LIFE-005
// ---------------------------------------------------------------------------

describe("LIFE-005", () => {
  it("construct from Disposed raises StatusTransitionError", () => {
    const vm = makeVM();
    vm.dispose();
    expect(() => vm.construct()).toThrow(StatusTransitionError);
    expect(() => vm.construct()).toThrow(/Disposed/);
    expect(() => vm.construct()).toThrow(/construct/);
  });
});

// ---------------------------------------------------------------------------
// LIFE-006
// ---------------------------------------------------------------------------

describe("LIFE-006", () => {
  it("destruct from Disposed raises StatusTransitionError", () => {
    const vm = makeVM();
    vm.dispose();
    expect(() => vm.destruct()).toThrow(StatusTransitionError);
    expect(() => vm.destruct()).toThrow(/Disposed/);
    expect(() => vm.destruct()).toThrow(/destruct/);
  });
});

// ---------------------------------------------------------------------------
// LIFE-007
// ---------------------------------------------------------------------------

describe("LIFE-007", () => {
  it("IsConstructed equals Status == Constructed at every state", () => {
    const vm = makeVM();
    expect(vm.isConstructed).toBe(vm.status === ConstructionStatus.Constructed);
    vm.construct();
    expect(vm.isConstructed).toBe(vm.status === ConstructionStatus.Constructed);
    vm.destruct();
    expect(vm.isConstructed).toBe(vm.status === ConstructionStatus.Constructed);
    vm.dispose();
    expect(vm.isConstructed).toBe(vm.status === ConstructionStatus.Constructed);
  });
});

// ---------------------------------------------------------------------------
// LIFE-008
// ---------------------------------------------------------------------------

describe("LIFE-008", () => {
  it("concurrent operation while transitioning raises", () => {
    // We simulate this by using a construct callback that sets in-flight flag.
    // The simplest test: calling construct() again from within an onConstruct
    // hook while the VM is still Constructing should raise.
    const hub = makeHub();
    let innerError: unknown;
    const vm = ComponentVM.builder()
      .name("v")
      .services(hub, makeDispatcher())
      .onConstruct(() => {
        // At this point the VM is Constructing and in-flight is true.
        // A second construct() call MUST raise.
        try {
          vm.construct();
        } catch (e) {
          innerError = e;
        }
      })
      .build();

    vm.construct();
    expect(innerError).toBeInstanceOf(StatusTransitionError);
  });

  it("destruct re-entry from the destruct hook raises", () => {
    let innerError: unknown;
    const vm = ComponentVM.builder()
      .name("v")
      .services(makeHub(), makeDispatcher())
      .onDestruct(() => {
        try {
          vm.destruct();
        } catch (e) {
          innerError = e;
        }
      })
      .build();
    vm.construct();

    vm.destruct();

    expect(innerError).toBeInstanceOf(StatusTransitionError);
  });
});

// ---------------------------------------------------------------------------
// LIFE-009
// ---------------------------------------------------------------------------

describe("LIFE-009", () => {
  it("construct from Constructed is idempotent (no-op)", () => {
    const hub = makeHub();
    const vm = ComponentVM.builder().name("v").services(hub, makeDispatcher()).build();
    vm.construct();
    const observed: ConstructionStatus[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof ConstructionStatusChangedMessage) observed.push(m.status);
    });

    vm.construct(); // should be no-op

    expect(observed).toHaveLength(0);
    expect(vm.status).toBe(ConstructionStatus.Constructed);
  });
});

// ---------------------------------------------------------------------------
// LIFE-010
// ---------------------------------------------------------------------------

describe("LIFE-010", () => {
  it("destruct from Destructed is idempotent (no-op)", () => {
    const hub = makeHub();
    const vm = ComponentVM.builder().name("v").services(hub, makeDispatcher()).build();
    const observed: ConstructionStatus[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof ConstructionStatusChangedMessage) observed.push(m.status);
    });

    vm.destruct(); // should be no-op

    expect(observed).toHaveLength(0);
    expect(vm.status).toBe(ConstructionStatus.Destructed);
  });
});

// ---------------------------------------------------------------------------
// LIFE-011
// ---------------------------------------------------------------------------

describe("LIFE-011", () => {
  it("Lifecycle transition table matches fixture", () => {
    // Load fixture
    const fixtureDir = join(__dirname, "..", "..", "src", "fixtures");
    const raw = readFileSync(join(fixtureDir, "lifecycle-transitions.json"), "utf-8");
    const data = JSON.parse(raw) as {
      transitions: Array<{
        from: string;
        via: string;
        to_final: string | null;
        legal: boolean;
      }>;
    };

    const invoke = (vm: ComponentVM, op: string): StatusTransitionError | null => {
      try {
        if (op === "construct") vm.construct();
        else if (op === "destruct") vm.destruct();
        else if (op === "reconstruct") vm.reconstruct();
        else if (op === "dispose") vm.dispose();
        else throw new Error(`unknown op '${op}'`);
      } catch (err) {
        if (err instanceof StatusTransitionError) return err;
        throw err;
      }
      return null;
    };

    // Bring a fresh VM to `from`, invoke `op`, return [error, finalStatus].
    // Mid-transition states are reached via the builder's lifecycle hooks,
    // which run while the transition is in flight (the catalog's
    // "controllable hook" allowance).
    const drive = (
      from: string,
      op: string,
    ): [StatusTransitionError | null, ConstructionStatus] => {
      const hub = makeHub();
      let captured: StatusTransitionError | null = null;
      let vm: ComponentVM;

      if (from === "Constructing") {
        vm = ComponentVM.builder()
          .name("v")
          .services(hub, makeDispatcher())
          .onConstruct(() => {
            captured = invoke(vm, op);
          })
          .build();
        vm.construct();
        return [captured, vm.status];
      }
      if (from === "Destructing") {
        vm = ComponentVM.builder()
          .name("v")
          .services(hub, makeDispatcher())
          .onDestruct(() => {
            captured = invoke(vm, op);
          })
          .build();
        vm.construct();
        vm.destruct();
        return [captured, vm.status];
      }

      vm = ComponentVM.builder().name("v").services(hub, makeDispatcher()).build();
      if (from === "Constructed") vm.construct();
      else if (from === "Disposed") vm.dispose();
      // Destructed is the initial state — no action needed.
      return [invoke(vm, op), vm.status];
    };

    for (const row of data.transitions) {
      const [error, final] = drive(row.from, row.via);

      if (row.legal) {
        expect(error, `${row.from} → ${row.via} is legal`).toBeNull();
        if (row.to_final !== null) {
          const expectedFinal = ConstructionStatus[row.to_final as keyof typeof ConstructionStatus];
          expect(final, `${row.from} → ${row.via}`).toBe(expectedFinal);
        }
      } else {
        expect(error, `${row.from} → ${row.via} must raise`).toBeInstanceOf(
          StatusTransitionError,
        );
      }
    }
  });
});

// ---------------------------------------------------------------------------
// LIFE-012
// ---------------------------------------------------------------------------

describe("LIFE-012", () => {
  it("dispose from Disposed emits no message", () => {
    const hub = makeHub();
    const vm = ComponentVM.builder().name("v").services(hub, makeDispatcher()).build();
    vm.dispose();
    const observed: ConstructionStatus[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof ConstructionStatusChangedMessage) observed.push(m.status);
    });

    vm.dispose();

    expect(observed).toHaveLength(0);
    expect(vm.status).toBe(ConstructionStatus.Disposed);
  });
});

// ---------------------------------------------------------------------------
// LIFE-014
// ---------------------------------------------------------------------------

describe("LIFE-014", () => {
  it("a throwing construct/destruct hook rolls Status back (transactional)", () => {
    // construct: hook throws → rollback to Destructed, then recoverable.
    let failConstruct = true;
    const ctorVm = ComponentVM.builder()
      .name("life-014")
      .services(makeHub(), makeDispatcher())
      .onConstruct(() => {
        if (failConstruct) throw new Error("construct hook failed");
      })
      .build();

    expect(() => ctorVm.construct()).toThrow("construct hook failed");
    // Rolled back — not wedged in Constructing.
    expect(ctorVm.status).toBe(ConstructionStatus.Destructed);

    // Recoverable — a non-throwing retry reaches Constructed.
    failConstruct = false;
    ctorVm.construct();
    expect(ctorVm.status).toBe(ConstructionStatus.Constructed);

    // destruct: hook throws → rollback to Constructed, then recoverable.
    let failDestruct = true;
    const dtorVm = ComponentVM.builder()
      .name("life-014b")
      .services(makeHub(), makeDispatcher())
      .onDestruct(() => {
        if (failDestruct) throw new Error("destruct hook failed");
      })
      .build();
    dtorVm.construct();
    expect(dtorVm.status).toBe(ConstructionStatus.Constructed);

    expect(() => dtorVm.destruct()).toThrow("destruct hook failed");
    // Rolled back — not wedged in Destructing.
    expect(dtorVm.status).toBe(ConstructionStatus.Constructed);

    // Recoverable — a non-throwing retry reaches Destructed.
    failDestruct = false;
    dtorVm.destruct();
    expect(dtorVm.status).toBe(ConstructionStatus.Destructed);
  });
});

// ---------------------------------------------------------------------------
// LIFE-013
// ---------------------------------------------------------------------------

describe("LIFE-013", () => {
  it("closes child admission before taking the disposal snapshot", () => {
    const hub = makeHub();
    const late = makeVM("late");
    let parent!: CompositeVM<ComponentVMBase>;
    const child = new DisposeProbeVM("child", hub, () => {
      expect(() => parent.add(late)).toThrow(/disposing/);
    });
    parent = CompositeVM.builder<ComponentVMBase>()
      .name("parent")
      .services(hub, makeDispatcher())
      .children(() => [])
      .build();
    parent.add(child);

    parent.dispose();

    expect(parent.count).toBe(1);
    expect(late.status).toBe(ConstructionStatus.Destructed);
  });

  it("rejects composite and group factory output produced after reentrant disposal", () => {
    const hub = makeHub();
    const lateComposite = makeVM("late-composite");
    let composite!: CompositeVM<ComponentVM>;
    composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, makeDispatcher())
      .children(() => {
        composite.dispose();
        return [lateComposite];
      })
      .build();

    expect(() => composite.construct()).toThrow(/disposing/);
    expect(composite.count).toBe(0);
    expect(lateComposite.status).toBe(ConstructionStatus.Destructed);

    const lateGroup = makeVM("late-group");
    let group!: GroupVM<ComponentVM>;
    group = GroupVM.builder<ComponentVM>()
      .name("group")
      .services(hub, makeDispatcher())
      .children(() => {
        group.dispose();
        return [lateGroup];
      })
      .build();

    expect(() => group.construct()).toThrow(/disposing/);
    expect(group.count).toBe(0);
    expect(lateGroup.status).toBe(ConstructionStatus.Destructed);
  });

  it("dispose on a parent disposes every child depth-first", () => {
    const hub = makeHub();
    const disp = makeDispatcher();

    const gc1 = ComponentVM.builder().name("gc1").services(hub, disp).build();
    const gc2 = ComponentVM.builder().name("gc2").services(hub, disp).build();
    const child = CompositeVM.builder()
      .name("child")
      .services(hub, disp)
      .children(() => [gc1, gc2])
      .build();
    const root = CompositeVM.builder()
      .name("root")
      .services(hub, disp)
      .children(() => [child])
      .build();

    root.construct();

    // Capture disposal order via the hub so we can assert depth-first ordering
    // (grand-children before child before root), matching the C#/Python
    // composite cases and the AggregateVMN case below.
    const disposalOrder: string[] = [];
    hub.messages.subscribe((m) => {
      if (
        m instanceof ConstructionStatusChangedMessage &&
        m.status === ConstructionStatus.Disposed
      ) {
        disposalOrder.push(m.senderName);
      }
    });

    root.dispose();

    expect(gc1.status).toBe(ConstructionStatus.Disposed);
    expect(gc2.status).toBe(ConstructionStatus.Disposed);
    expect(child.status).toBe(ConstructionStatus.Disposed);
    expect(root.status).toBe(ConstructionStatus.Disposed);

    // Depth-first: each grand-child disposes before its parent, which disposes
    // before the root.
    expect(disposalOrder.indexOf("gc1")).toBeLessThan(disposalOrder.indexOf("child"));
    expect(disposalOrder.indexOf("gc2")).toBeLessThan(disposalOrder.indexOf("child"));
    expect(disposalOrder.indexOf("child")).toBeLessThan(disposalOrder.indexOf("root"));
  });

  // LIFE-013 for AggregateVMN: children's Disposed transition must fire BEFORE
  // the aggregate's own Disposed transition. Sibling of the Python parametric
  // test_LIFE_013_aggregate_dispose_children_before_parent and the C#
  // LIFE_013_AggregateVMN_Children_Disposed_Before_Parent Theory. Locks in the
  // cross-flavor invariant a Python regression violated for every arity.
  it.each([1, 2, 3, 4, 5, 6])(
    "AggregateVM%d disposes every child slot before disposing itself",
    (arity) => {
      const hub = makeHub();
      const disp = makeDispatcher();
      const aggName = `agg${arity}`;
      const child = (n: number) =>
        ComponentVM.builder().name(`c${n}`).services(hub, disp).build();

      const disposalOrder: string[] = [];
      hub.messages.subscribe((m) => {
        if (
          m instanceof ConstructionStatusChangedMessage &&
          m.status === ConstructionStatus.Disposed
        ) {
          disposalOrder.push(m.senderName);
        }
      });

      let agg: ComponentVMBase;
      switch (arity) {
        case 1:
          agg = AggregateVM1.builder<ComponentVM>()
            .name(aggName).services(hub, disp)
            .component1(() => child(1)).build();
          break;
        case 2:
          agg = AggregateVM2.builder<ComponentVM, ComponentVM>()
            .name(aggName).services(hub, disp)
            .component1(() => child(1)).component2(() => child(2)).build();
          break;
        case 3:
          agg = AggregateVM3.builder<ComponentVM, ComponentVM, ComponentVM>()
            .name(aggName).services(hub, disp)
            .component1(() => child(1)).component2(() => child(2))
            .component3(() => child(3)).build();
          break;
        case 4:
          agg = AggregateVM4.builder<ComponentVM, ComponentVM, ComponentVM, ComponentVM>()
            .name(aggName).services(hub, disp)
            .component1(() => child(1)).component2(() => child(2))
            .component3(() => child(3)).component4(() => child(4)).build();
          break;
        case 5:
          agg = AggregateVM5.builder<ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM>()
            .name(aggName).services(hub, disp)
            .component1(() => child(1)).component2(() => child(2))
            .component3(() => child(3)).component4(() => child(4))
            .component5(() => child(5)).build();
          break;
        case 6:
          agg = AggregateVM6.builder<
            ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM
          >()
            .name(aggName).services(hub, disp)
            .component1(() => child(1)).component2(() => child(2))
            .component3(() => child(3)).component4(() => child(4))
            .component5(() => child(5)).component6(() => child(6)).build();
          break;
        default:
          throw new Error(`unsupported arity ${arity}`);
      }
      agg.construct();

      agg.dispose();

      for (let n = 1; n <= arity; n++) {
        const childName = `c${n}`;
        expect(disposalOrder).toContain(childName);
        expect(disposalOrder.indexOf(childName)).toBeLessThan(
          disposalOrder.indexOf(aggName),
        );
      }
    },
  );

  it.each(["composite", "group", "aggregate"] as const)(
    "%s finishes every child and parent teardown before rethrowing the first failure",
    (kind) => {
      const hub = makeHub();
      const firstError = new Error("first dispose failure");
      const secondError = new Error("second dispose failure");
      const first = new DisposeProbeVM("first", hub, () => { throw firstError; });
      const second = new DisposeProbeVM("second", hub, () => { throw secondError; });
      let parent: ComponentVMBase;

      if (kind === "composite") {
        parent = CompositeVM.builder<ComponentVMBase>()
          .name("parent").services(hub, makeDispatcher()).children(() => [first, second]).build();
      } else if (kind === "group") {
        parent = GroupVM.builder<ComponentVMBase>()
          .name("parent").services(hub, makeDispatcher()).children(() => [first, second]).build();
      } else {
        parent = AggregateVM2.builder<ComponentVMBase, ComponentVMBase>()
          .name("parent").services(hub, makeDispatcher())
          .component1(() => first).component2(() => second).build();
      }
      parent.construct();

      let thrown: unknown;
      try {
        parent.dispose();
      } catch (error) {
        thrown = error;
      }

      expect(thrown).toBe(firstError);
      expect(first.status).toBe(ConstructionStatus.Disposed);
      expect(second.status).toBe(ConstructionStatus.Disposed);
      expect(parent.status).toBe(ConstructionStatus.Disposed);
    },
  );

  it("finishes base stream teardown after a throwing disposal hook", () => {
    const hookError = new Error("hook failed");
    const vm = new DisposeProbeVM("probe", makeHub(), () => { throw hookError; });
    let completed = false;
    vm.propertyChanged.subscribe({ complete: () => { completed = true; } });

    let thrown: unknown;
    try {
      vm.dispose();
    } catch (error) {
      thrown = error;
    }

    expect(thrown).toBe(hookError);
    expect(completed).toBe(true);
  });

  it("finishes terminal cleanup while preserving a disposal publication failure", () => {
    const publicationError = new Error("disposed publication failed");
    const cleanupError = new Error("cleanup failed");
    let cleanupCalls = 0;
    const vm = new DisposeProbeVM(
      "probe",
      new DisposedPublicationFaultHub(publicationError),
      () => {
        cleanupCalls += 1;
        throw cleanupError;
      },
    );

    let thrown: unknown;
    try {
      vm.dispose();
    } catch (error) {
      thrown = error;
    }

    expect(thrown).toBe(publicationError);
    expect(vm.status).toBe(ConstructionStatus.Disposed);
    expect(cleanupCalls).toBe(1);
    expect(() => vm.dispose()).not.toThrow();
    expect(cleanupCalls).toBe(1);
  });

  it.each([false, true])(
    "rolls back a failed Constructing publication and preserves its first error (background=%s)",
    (background) => {
      const hub = new StatusPublicationFaultHub();
      const publicationError = new Error("constructing publication failed");
      const rollbackError = new Error("construct rollback publication failed");
      const vm = ComponentVM.builder()
        .name("probe")
        .services(hub, makeDispatcher())
        .background(background)
        .build();
      hub.failNext(ConstructionStatus.Constructing, publicationError);
      hub.failNext(ConstructionStatus.Destructed, rollbackError);

      let thrown: unknown;
      try {
        vm.construct();
      } catch (error) {
        thrown = error;
      }

      expect(thrown).toBe(publicationError);
      expect(vm.status).toBe(ConstructionStatus.Destructed);
      expect(() => vm.construct()).not.toThrow();
      expect(vm.status).toBe(ConstructionStatus.Constructed);
    },
  );

  it("rolls back failed Destructing and second reconstruct Constructing publications", () => {
    const hub = new StatusPublicationFaultHub();
    const vm = ComponentVM.builder()
      .name("probe")
      .services(hub, makeDispatcher())
      .build();
    vm.construct();

    const destructError = new Error("destructing publication failed");
    hub.failNext(ConstructionStatus.Destructing, destructError);
    expect(() => vm.destruct()).toThrow(destructError);
    expect(vm.status).toBe(ConstructionStatus.Constructed);

    const reconstructDestructError = new Error("reconstruct destructing publication failed");
    hub.failNext(ConstructionStatus.Destructing, reconstructDestructError);
    expect(() => vm.reconstruct()).toThrow(reconstructDestructError);
    expect(vm.status).toBe(ConstructionStatus.Constructed);

    const reconstructError = new Error("reconstruct constructing publication failed");
    hub.failNext(ConstructionStatus.Constructing, reconstructError);
    expect(() => vm.reconstruct()).toThrow(reconstructError);
    expect(vm.status).toBe(ConstructionStatus.Destructed);
    expect(() => vm.construct()).not.toThrow();
    expect(vm.status).toBe(ConstructionStatus.Constructed);
  });
});
