# 12. Performance Methodology

VMx keeps a small benchmark suite for the TypeScript, Python, Rust, C#, and
Swift flavors under `benchmarks/`, committed baselines under
`benchmarks/baselines/`, and a comparison tool at `tools/compare-benchmarks.py`.
The suite gives each change a review signal: a person compares a run against the
baseline and looks at any case outside its noise band. It is not a CI gate: CI
runs each harness with `--quick` only to check that it still runs, and never
compares a timing. It promises no absolute speed, and it does not rank
languages. The flavors run different runtimes and harnesses, so only runs of the
same flavor on the same machine are compared.

Nothing in `benchmarks/` ships in a published package, and the harnesses use
no benchmark libraries: each one uses its runtime's own timer and allocator
statistics.

## 12.1. Run The Suite

Run each harness from the repository root on a clean checkout. A report records
whether the working tree was dirty.

```bash
# TypeScript: build the core first; --expose-gc enables the memory probe.
npm --prefix langs/typescript ci
npm --prefix langs/typescript run build
node --expose-gc benchmarks/typescript/run.mjs --out ts.json

# Python
uv run --project langs/python python benchmarks/python/run.py --out py.json

# Rust
cargo run --release --locked --manifest-path benchmarks/rust/Cargo.toml -- --out rust.json

# C#: the harness targets net8.0. With only a newer .NET runtime installed,
# set DOTNET_ROLL_FORWARD=Major.
dotnet run -c Release --project benchmarks/csharp/VMx.Benchmarks.csproj -- --out cs.json

# Swift (macOS)
swift run -c release --package-path benchmarks/swift/VMxBenchmarks VMxBenchmarks --out swift.json
```

All harnesses accept the same options:

| Option          | Effect                                                                 |
| --------------- | ---------------------------------------------------------------------- |
| `--out PATH`    | Write the JSON report to `PATH`; without it the report goes to stdout. |
| `--rounds N`    | Measured rounds per case; default 9.                                   |
| `--warmup N`    | Discarded warm-up rounds per case; default 2.                          |
| `--seed N`      | Seed for generated workload values; default 1.                         |
| `--only PREFIX` | Run only the cases whose id starts with `PREFIX`; skips the probe.     |
| `--quick`       | Smoke run: 5% of the operations, 1 warm-up and 3 measured rounds.      |

A quick run keeps the size that defines a case, such as the 1,000 view-models
of `vm.batch_set` and the 10,000-node hierarchies, and scales only the
repetitions.

On the recording machine (section 12.8), on 2026-12-02, a full run took about
160 seconds for TypeScript, 65 for Python, and 60 for Rust. The Rust time excludes the release
build. Quick runs are for checking that a harness works; never compare one with
a baseline.

## 12.2. Method

- **Warm-up.** Each case runs two discarded rounds before nine measured ones,
  so JIT compilation, interpreter caches, and allocator pools settle first.
- **Iteration.** A case performs a fixed number of operations per round, set
  in its parameters, and its sample is the round's elapsed time divided by that
  count, in nanoseconds per operation. The report keeps every sample along with
  the median, the median absolute deviation (MAD), and `rel_mad`, the MAD divided
  by the median.
- **Order.** Round *r* starts at case *r* mod *n* and continues through the list,
  so no case always runs first or last and drift spreads across all cases.
- **Source lifetime.** Before each round a case builds its sources outside the
  timed region: a fresh hub, its subscribers, and any view-model or observer it
  measures. The timed region contains only the operations. Collection cases
  create each list inside the timed region, because creating and filling a list
  is the workload. The hierarchy build case creates its nodes inside the timed
  region for the same reason; the batch attach case creates its nodes before
  the clock starts and times the one `attach_many` call.
- **Cleanup.** After each round the case unsubscribes, disposes its
  view-models, observers, and hub outside the timed region. TypeScript (with
  `--expose-gc`), Python, and C# collect garbage before each round; Rust and
  Swift free memory deterministically.
- **Seeds.** `property.set` assigns values from a seeded generator, so every
  run assigns the same sequence and every assignment changes the model.

## 12.3. Cases

Case ids are the same in every flavor where the workload exists, so a reader can
line up the same workload across reports without comparing their numbers.

| Case                                                             | Workload                                                                                                    |
| ---------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `hub.send/subscribers=0`, `1`, `100`                             | Send one property-change message to a hub with no, one, or 100 subscribers.                                 |
| `hub.observer/plain`                                             | The same send with nothing observing the hub.                                                               |
| `hub.observer/disconnected` (TS)                                 | `connectReduxDevtools(hub, { extension: null })` attached: disabled observing.                              |
| `hub.observer/active` (TS, Python)                               | An observer that reads each message: `observeHub` in TypeScript.                                            |
| `hub.observer/recorder` (Rust)                                   | A `MessageRecorder` of capacity 1,024 attached (ADR-0141).                                                  |
| `hub.batch/size=100`, `1000`                                     | Bursts of 100 or 1,000 sends inside one `batch` transaction, one subscriber.                                |
| `property.set`                                                   | Assign a new model to a component view-model whose hub has one subscriber.                                  |
| `property.set/idle_components=1000` (TS, Python, Rust)           | The `property.set` workload with 1,000 idle component view-models on the same hub.                          |
| `collection.push/size=…`                                         | Fill an observable list to 1,000, 10,000, or 100,000 items by appending.                                    |
| `collection.insert0/size=…`                                      | Fill a list to 1,000 or 10,000 items by inserting at the front.                                             |
| `lifecycle.construct_dispose`                                    | Build, construct, and dispose a component view-model on a shared hub.                                       |
| `tree.walk-chain/depth=…`                                        | One full walk of a materialized 5,000- or 10,000-level chain (Python, TS).                                  |
| `tree.build-walk-chain/depth=…`                                  | Python: build the chain top-down with `add_child`, then one walk and `depth`.                               |
| `tree.build-walk-depth/depth=…`                                  | TypeScript: build the chain through `childrenFactory`, then one walk and `depth`.                           |
| `vm.batch_set/subscribers=1`, `100`                              | Ten `hub.batch` transactions, each assigning a new model to 1,000 view-models.                              |
| `hierarchical.build/nodes=10000`                                 | Build 10,000 nodes in 100 chains of 100 with `addChild`, then construct each, then dispose each in reverse. |
| `hierarchical.attach_many/order=parents_first`                   | One batch attach of the same 10,000 nodes, each parent listed before its children.                          |
| `hierarchical.attach_many/order=children_first`                  | The same batch attach with the list reversed, each child before its parent.                                 |
| `composite.add/children=1000`, `5000` (TS, Python, Rust)         | Add 1,000 or 5,000 constructed component view-models, in order, to a constructed composite.                 |
| `composite.set_current/children=1000`, `5000` (TS, Python, Rust) | Make a seeded pick of those children the composite's current item, 500 times.                               |
| `derived.diamond` (TS, Python, Rust)                             | Write to source A of a diamond: B and C derive from A, and D from the change streams of B and C.            |
| `rts.plain_copy/units=2000`, `10000` (TS, Python, Rust)          | One tick of a 2,000- or 10,000-unit world, copied into the view buffer without VMx (the control).           |
| `rts.vm_per_entity/units=2000`, `10000` (TS, Python, Rust)       | One tick through a component view-model per unit, per structure, and for the player, all on one hub.        |
| `rts.visible_vms/units=2000`, `10000` (TS, Python, Rust)         | The same tick with view-models only for units 0 to 199, structures 0 to 19, and the player.                 |
| `rts.store_change_set/units=2000`, `10000` (TS, Python, Rust)    | One tick delivered as one change set in one hub message, then a player view-model.                          |

One `rts.*` tick moves every unit, damages one in ten, advances 10 of 60
structures and adds credits; the four `rts.*` families deliver that change to a
view buffer in four ways. `derived.diamond` prints how often D is evaluated per
update.

The cases cover disabled observer overhead (`disconnected` against `plain`),
large subscriber counts (`subscribers=100`), transaction bursts (`hub.batch`),
bursts of view-model assignments (`vm.batch_set`), tree construction and batch
attach in two input orders (`hierarchical.*`), and collection sizes that expose
growth. If an operation's cost rises with the list's size, `collection.push` or
`collection.insert0` shows it as a rising cost per operation across sizes.

The TypeScript `hub.observer` cases reproduce the DevTools pilot
([2026-08-11 pilot](../maintenance/2026-08-11-typescript-devtools-daydreams-pilot.md)):
150,000 messages, two warm-up rounds, rotated order, and the median of nine
rounds. On the recording machine (section 12.8), an active observer costs about
2.7 times a plain send, close to the pilot's 2.7. A disabled connector runs the
same code as `plain`. The two cases still measured a few percent apart, so the
comparison tool compares each case only with itself.

## 12.4. Memory And Queue Probe

Every full run also runs the `lifecycle.memory` probe. It builds, constructs,
and disposes a component view-model over six batches on one hub with one
subscriber: 20,000 cycles per batch in TypeScript, Rust, C#, and Swift, 5,000
in Python. After each batch it sends one message and records how many sent
messages were still undelivered (the queue depth). It then measures retained
memory: V8 `heapUsed` after a forced collection in TypeScript, `tracemalloc`
traced bytes in Python, live bytes from a counting global allocator in Rust,
in C# `GC.GetTotalMemory(true)`, which forces a full collection first, and in
Swift the `size_in_use` that `malloc_zone_statistics` sums over every malloc
zone. The first batch is warm-up, so growth runs from the end of the first
batch to the end of the last.

The probe reports `bounded: true` only when growth stays under its limit and
the queue depth stays zero. The growth limit is 4 MiB in TypeScript and C#,
2 MiB in Python and Swift, and 1 MiB in Rust. A harness exits 1 when its probe
is not bounded.

## 12.5. Report Format

Every harness writes a `vmx-bench/1` JSON report:

| Field             | Contents                                                                                                                                     |
| ----------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| `flavor`          | `typescript`, `python`, `rust`, `csharp`, or `swift`.                                                                                        |
| `commit`, `dirty` | `git rev-parse HEAD` and whether `git status --porcelain` was non-empty.                                                                     |
| `package_version` | The flavor's package version from its manifest; Swift, which has none, reads `VMxVersion.current`.                                           |
| `runtime`         | Runtime name and version: Node and V8, CPython and implementation, rustc, swiftc, or .NET with its target framework and build configuration. |
| `hardware`        | CPU model, logical cores, architecture, and platform; Node and Python add the OS release, and C# and Swift the OS description.               |
| `workload`        | Seed, warm-up and measured rounds, order, `quick`, garbage collection, and any slowdown.                                                     |
| `cases`           | Per case: id, unit, parameters, operation count, median, MAD, `rel_mad`, min, max, samples.                                                  |
| `probes`          | The `lifecycle.memory` result described above.                                                                                               |

## 12.6. Review Thresholds

`tools/compare-benchmarks.py BASELINE CANDIDATE` compares two reports case by
case. Each case's band comes from the variance the two runs measured:

```text
band = max(5%, 4 × max(baseline rel_mad, candidate rel_mad))
```

The tool marks a case `SLOWER` when the candidate's median exceeds the
baseline's by more than the band, and `FASTER` when it is lower by the same
margin. It also lists cases only one report has. It exits 1 when any case is
slower or the candidate's probe is not bounded. It warns when the reports differ
in flavor, CPU, core count, architecture, runtime version, or `--quick`;
`--strict` turns that warning into exit 2. The multiplier and floor can be
changed with `--k` and `--floor`.

Because MAD tracks the median rather than the extremes, one slow round does not
widen the band. Four MADs is wide enough that two consecutive runs on the
2026-10-07 recording machine flagged no case, and narrow enough that an injected
slowdown was flagged in every flavor:

| Flavor     | Runtime              | Bands, run a against run b | Largest drift | Injected slowdown                     | Slowed ratio | Band  | Cases flagged        |
| ---------- | -------------------- | -------------------------- | ------------- | ------------------------------------- | ------------ | ----- | -------------------- |
| TypeScript | Node 22.22.2         | 13.7–37.8%, median 24.3%   | 6.8%          | 300 spins on `hub.send/subscribers=1` | 2.40×        | 13.6% | only the slowed case |
| Python     | CPython 3.11.15      | 6.6–33.2%, median 15.6%    | 6.0%          | 20 spins on `hub.send/subscribers=1`  | 1.26×        | 10.4% | only the slowed case |
| Rust       | rustc 1.94.1 release | 5.0–34.8%, median 11.0%    | 7.2%          | 40 spins on `hub.send/subscribers=1`  | 1.81×        | 16.9% | only the slowed case |

The runs were recorded on 2026-10-07 in a Linux container with a 4-core Intel
Xeon at 2.80 GHz. "Largest drift" is the biggest median change of any case
between the two clean runs; no case left its band. Each slowed run flagged only
the case it slowed. The Python slowdown of 26% sat about 2.5 times above its
band.

To show detection, set `VMX_BENCH_SLOWDOWN="case-id=iterations"`. Each
operation of the named case then adds a fixed spin loop, and the report records
the setting. A harness rejects an id that names no case. Committed baselines
never carry a slowdown.

## 12.7. Baselines

`benchmarks/baselines/` holds one report per flavor, recorded on a clean
checkout of the commit named in the report. Before you compare, check the
baseline's recorded `commit` and `package_version`. The committed baselines
were recorded on 2026-12-02 and record TypeScript 3.31.0, Python 3.30.0, and
Rust 0.37.0. All three record commit `31e3d85f`, the harness commit they were
recorded from. If a merge does not keep that commit on `develop`, fetch it from
its pull request with `git fetch origin refs/pull/<number>/head`. C# and
Swift have no committed baseline yet; record one from the base branch as
described below.
Compare a change against the baseline of its flavor:

```bash
node --expose-gc benchmarks/typescript/run.mjs --out ts.json
python3 tools/compare-benchmarks.py benchmarks/baselines/2026-12-02-typescript.json ts.json
```

A run on another machine is not like for like: the tool warns, and its result
says how this change compares on that machine only. To review a change on your
own machine, record a baseline from the base branch first, then compare the
change against it. To replace a committed baseline, record a full run on a
clean checkout, name the file by date and flavor, and explain in the pull
request why the old one no longer represents the code.

## 12.8. Limits

- The committed baselines are local measurements, not CI measurements. They
  were recorded on 2026-12-02 on one desktop workstation, not on a dedicated
  benchmark machine, a Linux container or a CI runner: Darwin 27.0.0 on arm64,
  an Apple M2 Ultra with 24 logical cores, Node v26.12.1, CPython 3.10.12 and
  rustc 1.99.1. Their bands may be wider than a dedicated machine's would be.
  The method is the same on any machine; only the numbers change.
- The numbers describe the recording machine and these workloads. Applications
  should measure their own message shapes, subscribers, and observers.
