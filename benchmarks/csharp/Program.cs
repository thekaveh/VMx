// VMx C# benchmark harness. Method and report format:
// docs/content/performance-methodology.md. Run from the repository root:
//   dotnet run -c Release --project benchmarks/csharp/VMx.Benchmarks.csproj -- --out report.json
//
// The harness uses no benchmark library: Stopwatch times each round and
// GC.GetTotalMemory(forceFullCollection: true) measures retained memory.

using System.Diagnostics;
using System.Globalization;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Hierarchical;
using VMx.Messages;
using VMx.Properties;
using VMx.Services;

namespace VMx.Benchmarks;

internal static class Program
{
    private const string Usage =
        "usage: VMx.Benchmarks [--out PATH] [--rounds N] [--warmup N] [--seed N] [--only PREFIX] [--quick]";

    private static readonly double NanosecondsPerTick = 1e9 / Stopwatch.Frequency;

    private static readonly PropertyChangedMessage<object> Message =
        PropertyChangedMessage<object>.Create(new object(), "bench", "value");

    private static long s_sink;

    private static int Main(string[] args)
    {
        Options options;
        SortedDictionary<string, long> slowdown;
        try
        {
            options = Options.Parse(args);
            slowdown = ParseSlowdown(Environment.GetEnvironmentVariable("VMX_BENCH_SLOWDOWN"));
        }
        catch (UsageException error)
        {
            Console.Error.WriteLine($"error: {error.Message}");
            return 2;
        }

        var scale = options.Quick ? 0.05 : 1.0;
        int Size(int count) => Math.Max(1, RoundHalfUp(count * scale));

        var allCases = new List<Case>
        {
            SendCase(0, Size(150_000)),
            SendCase(1, Size(150_000)),
            SendCase(100, Size(15_000)),
            FilteredCase(1_000, Size(15_000)),
            ObserverCase("plain", Size(150_000)),
            BatchCase(100, Size(100_000)),
            BatchCase(1000, Size(100_000)),
            PropertyCase(Size(100_000), options.Seed),
            PropertyCase(Size(100_000), options.Seed, 1_000),
            CollectionCase("push", 1_000, Size(100_000)),
            CollectionCase("push", 10_000, Size(100_000)),
            CollectionCase("push", 100_000, Size(100_000)),
            CollectionCase("insert0", 1_000, Size(20_000)),
            CollectionCase("insert0", 10_000, Size(20_000)),
            LifecycleCase(Size(20_000)),
            ViewModelBatchCase(1, Size(10)),
            ViewModelBatchCase(100, Size(10)),
            HierarchicalBuildCase(10_000, 100),
            HierarchicalAttachManyCase("parents_first", 10_000, 100),
            HierarchicalAttachManyCase("children_first", 10_000, 100),
            CompositeAddCase(1_000),
            CompositeAddCase(5_000),
            CompositeSetCurrentCase(1_000, Size(500), options.Seed),
            CompositeSetCurrentCase(5_000, Size(500), options.Seed),
            DerivedDiamondCase(Size(100_000)),
            RtsPlainCopyCase(2_000, Size(100)),
            RtsPlainCopyCase(10_000, Size(100)),
            RtsViewModelCase("vm_per_entity", 2_000, Size(3), 2_000, RtsStructures),
            RtsViewModelCase("vm_per_entity", 10_000, Size(3), 10_000, RtsStructures),
            RtsViewModelCase("visible_vms", 2_000, Size(100), 200, 20),
            RtsViewModelCase("visible_vms", 10_000, Size(100), 200, 20),
            RtsStoreChangeSetCase(2_000, Size(100)),
            RtsStoreChangeSetCase(10_000, Size(100)),
        };
        var unknownSlowdown = slowdown.Keys.Where(id => allCases.All(entry => entry.Id != id)).ToList();
        if (unknownSlowdown.Count > 0)
        {
            Console.Error.WriteLine(
                $"error: VMX_BENCH_SLOWDOWN names unknown cases: {string.Join(", ", unknownSlowdown)}");
            return 2;
        }
        var cases = allCases
            .Where(entry => options.Only is null || entry.Id.StartsWith(options.Only, StringComparison.Ordinal))
            .ToList();

        // Round r starts at case r mod n and continues through the list.
        for (var round = 0; round < options.Warmup + options.Rounds; round++)
        {
            for (var offset = 0; offset < cases.Count; offset++)
            {
                var entry = cases[(round + offset) % cases.Count];
                var value = Measure(entry, slowdown.GetValueOrDefault(entry.Id));
                if (round >= options.Warmup) entry.Samples.Add(value);
            }
        }

        var probe = options.Only is null
            ? LifecycleMemoryProbe(6, options.Quick ? 1_000 : 20_000)
            : new JsonObject { ["skipped"] = "--only" };
        var bounded = probe["bounded"]?.GetValue<bool>() != false;

        var root = RepositoryRoot();
        var report = new JsonObject
        {
            ["schema"] = "vmx-bench/1",
            ["flavor"] = "csharp",
            ["timestamp"] = DateTime.UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", CultureInfo.InvariantCulture),
            ["commit"] = RunProcess(root, "git", "rev-parse", "HEAD"),
            ["dirty"] = !string.IsNullOrEmpty(RunProcess(root, "git", "status", "--porcelain")),
            ["package_version"] = PackageVersion(root),
            ["runtime"] = new JsonObject
            {
                ["name"] = "dotnet",
                ["version"] = Environment.Version.ToString(),
                ["description"] = RuntimeInformation.FrameworkDescription,
                ["target_framework"] = AppContext.TargetFrameworkName,
                ["configuration"] = LibraryConfiguration(),
            },
            ["hardware"] = new JsonObject
            {
                ["cpu_model"] = CpuModel(),
                ["logical_cores"] = Environment.ProcessorCount,
                ["arch"] = RuntimeInformation.OSArchitecture.ToString().ToLowerInvariant(),
                ["platform"] = Platform(),
                ["os_description"] = RuntimeInformation.OSDescription,
            },
            ["workload"] = new JsonObject
            {
                ["seed"] = options.Seed,
                ["warmup_rounds"] = options.Warmup,
                ["measured_rounds"] = options.Rounds,
                ["order"] = "rotated: round r starts at case r mod n",
                ["quick"] = options.Quick,
                ["gc_between_cases"] = true,
                ["slowdown"] = new JsonObject(slowdown.Select(
                    pair => KeyValuePair.Create(pair.Key, (JsonNode?)pair.Value))),
            },
            ["cases"] = new JsonArray(cases.Select(entry => (JsonNode?)CaseReport(entry)).ToArray()),
            ["probes"] = new JsonObject { ["lifecycle.memory"] = probe },
        };

        var text = report.ToJsonString(new JsonSerializerOptions
        {
            WriteIndented = true,
            Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
        }) + "\n";
        if (options.Out is not null) File.WriteAllText(options.Out, text);
        else Console.Out.Write(text);
        foreach (var entry in cases)
        {
            var (median, _, relMad, _, _) = Stats(entry.Samples);
            Console.Error.WriteLine(string.Create(
                CultureInfo.InvariantCulture,
                $"{entry.Id,-36} {median,10:F1} ns/op  ±{relMad * 100:F1}%"));
        }
        if (cases.Any(entry => entry.Id == "derived.diamond"))
        {
            Console.Error.WriteLine(string.Create(
                CultureInfo.InvariantCulture,
                $"derived.diamond: {DiamondEvaluationsPerUpdate(100):F2} evaluations of D per update (glitch-free is 1)"));
        }
        if (!bounded)
        {
            Console.Error.WriteLine("lifecycle.memory probe exceeded its bound");
            return 1;
        }
        if (s_sink < 0) Console.Error.Write("");
        return 0;
    }

    // ── Options ──────────────────────────────────────────────────────────────

    private sealed class UsageException(string message) : Exception(message);

    private sealed class Options
    {
        public string? Out { get; private set; }
        public int Rounds { get; private set; } = 9;
        public int Warmup { get; private set; } = 2;
        public long Seed { get; private set; } = 1;
        public string? Only { get; private set; }
        public bool Quick { get; private set; }

        public static Options Parse(string[] args)
        {
            var options = new Options();
            for (var index = 0; index < args.Length; index++)
            {
                var flag = args[index];
                string Value() => index + 1 < args.Length
                    ? args[++index]
                    : throw new UsageException($"{flag} needs a value\n{Usage}");
                switch (flag)
                {
                    case "--out": options.Out = Value(); break;
                    case "--rounds": options.Rounds = Count(flag, Value(), minimum: 1); break;
                    case "--warmup": options.Warmup = Count(flag, Value(), minimum: 0); break;
                    case "--seed": options.Seed = Count(flag, Value(), minimum: 0); break;
                    case "--only": options.Only = Value(); break;
                    case "--quick": options.Quick = true; break;
                    default: throw new UsageException($"unknown argument {flag}\n{Usage}");
                }
            }
            if (options.Quick)
            {
                options.Rounds = 3;
                options.Warmup = 1;
            }
            return options;
        }

        private static int Count(string flag, string text, int minimum) =>
            int.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out var value) && value >= minimum
                ? value
                : throw new UsageException($"{flag} needs an integer of at least {minimum}, not {text}");
    }

    // VMX_BENCH_SLOWDOWN="case-id=iterations" adds a fixed spin per operation to
    // one case, to show that the comparison flags a known regression. Case ids
    // contain "=" themselves, so the count follows the last one.
    private static SortedDictionary<string, long> ParseSlowdown(string? setting)
    {
        var slowdown = new SortedDictionary<string, long>(StringComparer.Ordinal);
        foreach (var entry in (setting ?? "").Split(',', StringSplitOptions.RemoveEmptyEntries))
        {
            var split = entry.LastIndexOf('=');
            if (split <= 0 || !long.TryParse(
                    entry.AsSpan(split + 1), NumberStyles.None, CultureInfo.InvariantCulture, out var iterations))
            {
                throw new UsageException($"VMX_BENCH_SLOWDOWN entry {entry} is not case-id=iterations");
            }
            slowdown[entry[..split]] = iterations;
        }
        return slowdown;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static void Spin(long iterations)
    {
        if (iterations != 0) SpinLoop(iterations);
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static void SpinLoop(long iterations)
    {
        var total = 0L;
        for (var index = 0L; index < iterations; index++) total = (total + index) % 1_000_003;
        s_sink += total;
    }

    // JavaScript's Math.round for the non-negative counts the cases use.
    private static int RoundHalfUp(double value) => (int)Math.Round(value, MidpointRounding.AwayFromZero);

    private static Func<uint> Lcg(long seed)
    {
        var state = unchecked((uint)seed);
        return () => state = unchecked(state * 1664525u + 1013904223u);
    }

    // ── Cases ────────────────────────────────────────────────────────────────

    /// <summary>
    /// One timed workload. <see cref="Prepare"/> builds a round's sources
    /// outside the timed region and returns the round: only
    /// <see cref="Round.Run"/> is timed, and <see cref="Round.Teardown"/> then
    /// releases what the round built.
    /// </summary>
    private sealed class Case(string id, JsonObject parameters, int ops, Func<long, Round> prepare)
    {
        public string Id { get; } = id;
        public JsonObject Params { get; } = parameters;
        public int Ops { get; } = ops;
        public Func<long, Round> Prepare { get; } = prepare;
        public List<double> Samples { get; } = [];
    }

    private readonly record struct Round(Action Run, Action Teardown);

    private static IDisposable[] Subscribe(MessageHub hub, int count)
    {
        var subscriptions = new IDisposable[count];
        for (var index = 0; index < count; index++) subscriptions[index] = hub.Messages.Subscribe(static _ => { });
        return subscriptions;
    }

    private static void Release(IDisposable[] subscriptions, MessageHub hub)
    {
        foreach (var subscription in subscriptions) subscription.Dispose();
        hub.Dispose();
    }

    private static ComponentVM<M> Component<M>(string name, MessageHub hub, M model) =>
        ComponentVM<M>.Builder().Name(name).Services(hub, NullDispatcher.Instance).Model(model).Build();

    private static Case SendCase(int subscribers, int messages) => new(
        $"hub.send/subscribers={subscribers}",
        new JsonObject { ["subscribers"] = subscribers, ["messages"] = messages },
        messages,
        spin =>
        {
            var hub = new MessageHub();
            var subscriptions = Subscribe(hub, subscribers);
            return new Round(
                () =>
                {
                    for (var index = 0; index < messages; index++)
                    {
                        hub.Send(Message);
                        Spin(spin);
                    }
                },
                () => Release(subscriptions, hub));
        });

    // One property change from one of `senders` senders, each with a `value` helper
    // subscription. The sender-keyed route hands each send to its sender's subscriber
    // alone (spec/03 §3.7).
    private static Case FilteredCase(int senders, int messages) => new(
        $"hub.filtered/senders={senders}",
        new JsonObject { ["senders"] = senders, ["messages"] = messages },
        messages,
        spin =>
        {
            var hub = new MessageHub();
            var sources = new object[senders];
            var subscriptions = new IDisposable[senders];
            for (var index = 0; index < senders; index++)
            {
                sources[index] = new object();
                subscriptions[index] = hub.WhenPropertyChanged(sources[index], "value").Subscribe(static _ => { });
            }

            var message = PropertyChangedMessage<object>.Create(sources[senders / 2], "bench", "value");
            return new Round(
                () =>
                {
                    for (var index = 0; index < messages; index++)
                    {
                        hub.Send(message);
                        Spin(spin);
                    }
                },
                () => Release(subscriptions, hub));
        });

    // The same send with nothing observing the hub.
    private static Case ObserverCase(string mode, int messages) => new(
        $"hub.observer/{mode}",
        new JsonObject { ["mode"] = mode, ["messages"] = messages },
        messages,
        spin =>
        {
            var hub = new MessageHub();
            return new Round(
                () =>
                {
                    for (var index = 0; index < messages; index++)
                    {
                        hub.Send(Message);
                        Spin(spin);
                    }
                },
                hub.Dispose);
        });

    private static Case BatchCase(int batchSize, int messages)
    {
        var batches = Math.Max(1, RoundHalfUp((double)messages / batchSize));
        return new Case(
            $"hub.batch/size={batchSize}",
            new JsonObject { ["batch_size"] = batchSize, ["batches"] = batches, ["subscribers"] = 1 },
            batches * batchSize,
            spin =>
            {
                var hub = new MessageHub();
                var subscriptions = Subscribe(hub, 1);
                void Burst()
                {
                    for (var index = 0; index < batchSize; index++)
                    {
                        hub.Send(Message);
                        Spin(spin);
                    }
                }
                Action burst = Burst;
                return new Round(
                    () =>
                    {
                        for (var batch = 0; batch < batches; batch++) hub.Batch(burst);
                    },
                    () => Release(subscriptions, hub));
            });
    }

    // Assignments come from a seeded generator, so every run assigns the same
    // sequence and every assignment changes the model. With `idleComponents`,
    // setup also creates that many view-models on the same hub, never
    // constructed, so the case shows what idle view-models cost a send.
    private static Case PropertyCase(int assignments, long seed, int idleComponents = 0)
    {
        var parameters = new JsonObject { ["assignments"] = assignments, ["subscribers"] = 1 };
        if (idleComponents != 0) parameters["idle_components"] = idleComponents;
        return new Case(
            idleComponents == 0 ? "property.set" : $"property.set/idle_components={idleComponents}",
            parameters,
            assignments,
            spin =>
            {
                var hub = new MessageHub();
                var vm = Component("bench", hub, 0);
                var idle = new ComponentVM<int>[idleComponents];
                for (var index = 0; index < idleComponents; index++) idle[index] = Component($"idle{index}", hub, 0);
                var next = Lcg(seed);
                var values = new int[assignments];
                for (var index = 0; index < assignments; index++) values[index] = index * 2 + (int)(next() % 2) + 1;
                var subscriptions = Subscribe(hub, 1);
                return new Round(
                    () =>
                    {
                        foreach (var value in values)
                        {
                            vm.Model = value;
                            Spin(spin);
                        }
                    },
                    () =>
                    {
                        foreach (var subscription in subscriptions) subscription.Dispose();
                        vm.Dispose();
                        foreach (var entry in idle) entry.Dispose();
                        hub.Dispose();
                    });
            });
    }

    // Creating and filling the list is the workload, so the list is created
    // inside the timed region.
    private static Case CollectionCase(string operation, int length, int totalOps)
    {
        var repetitions = Math.Max(1, RoundHalfUp((double)totalOps / length));
        var push = operation == "push";
        return new Case(
            $"collection.{operation}/size={length}",
            new JsonObject { ["operation"] = operation, ["size"] = length, ["repetitions"] = repetitions },
            repetitions * length,
            spin => new Round(
                () =>
                {
                    for (var repetition = 0; repetition < repetitions; repetition++)
                    {
                        var list = new ObservableList<int>();
                        for (var index = 0; index < length; index++)
                        {
                            if (push) list.Add(index);
                            else list.Insert(0, index);
                            Spin(spin);
                        }
                    }
                },
                static () => { }));
    }

    private static Case LifecycleCase(int cycles) => new(
        "lifecycle.construct_dispose",
        new JsonObject { ["cycles"] = cycles },
        cycles,
        spin =>
        {
            var hub = new MessageHub();
            var subscriptions = Subscribe(hub, 1);
            return new Round(
                () =>
                {
                    for (var cycle = 0; cycle < cycles; cycle++)
                    {
                        var vm = Component("cycle", hub, cycle);
                        vm.Construct();
                        vm.Dispose();
                        Spin(spin);
                    }
                },
                () => Release(subscriptions, hub));
        });

    // A burst of model assignments. Each batch assigns a new model to every one
    // of 1,000 view-models inside one hub.Batch, so the hub publishes when the
    // transaction ends. Values come from a running counter, so each assignment
    // changes the model. Setup builds the view-models outside the timer.
    private static Case ViewModelBatchCase(int subscribers, int batches)
    {
        const int ViewModels = 1_000;
        return new Case(
            $"vm.batch_set/subscribers={subscribers}",
            new JsonObject { ["view_models"] = ViewModels, ["batches"] = batches, ["subscribers"] = subscribers },
            ViewModels * batches,
            spin =>
            {
                var hub = new MessageHub();
                var vms = new ComponentVM<int>[ViewModels];
                for (var index = 0; index < ViewModels; index++) vms[index] = Component($"vm{index}", hub, 0);
                var subscriptions = Subscribe(hub, subscribers);
                return new Round(
                    () =>
                    {
                        for (var batch = 0; batch < batches; batch++)
                        {
                            var offset = batch * ViewModels;
                            hub.Batch(() =>
                            {
                                for (var index = 0; index < ViewModels; index++)
                                {
                                    vms[index].Model = offset + index + 1;
                                    Spin(spin);
                                }
                            });
                        }
                    },
                    () =>
                    {
                        foreach (var subscription in subscriptions) subscription.Dispose();
                        foreach (var vm in vms) vm.Dispose();
                        hub.Dispose();
                    });
            });
    }

    /// <summary>A lazy hierarchy node whose children factory builds no child.</summary>
    private sealed class BenchNode(int model, string name, IMessageHub hub)
        : HierarchicalVM<int, BenchNode>(model, static _ => [], hub, NullDispatcher.Instance, name)
    {
        public override ViewModelType Type => ViewModelType.Component;
    }

    // The hierarchy cases use `chains` chains of `depth` nodes each, so node key
    // k has key k - 1 as its parent, except the first key of each chain, whose
    // parent is null: a direct child of the root (the root's model is -1).
    private static int? ChainParentKey(int key, int depth) => key % depth == 0 ? null : key - 1;

    // Builds `nodes` lazy nodes beneath a root, linking each to its parent with
    // AddChild. Then it constructs every node in build order and disposes every
    // node in reverse. Construct on a lazy node builds no child and dispose does
    // not cascade (spec/18 section 3), so each node costs its own work. The root
    // is built, constructed and disposed too; ops counts the nodes beneath it.
    private static Case HierarchicalBuildCase(int nodes, int chains)
    {
        var depth = nodes / chains;
        return new Case(
            $"hierarchical.build/nodes={nodes}",
            new JsonObject { ["nodes"] = nodes, ["chains"] = chains, ["depth"] = depth },
            nodes,
            spin =>
            {
                var hub = new MessageHub();
                return new Round(
                    () =>
                    {
                        var root = new BenchNode(-1, "root", hub);
                        var built = new List<BenchNode>(nodes + 1) { root };
                        for (var key = 0; key < nodes; key++)
                        {
                            var parent = ChainParentKey(key, depth) is int parentKey ? built[parentKey + 1] : root;
                            var child = new BenchNode(key, $"n{key}", hub);
                            parent.AddChild(child);
                            built.Add(child);
                            Spin(spin);
                        }
                        foreach (var node in built) node.Construct();
                        for (var index = built.Count - 1; index >= 0; index--) built[index].Dispose();
                    },
                    hub.Dispose);
            });
    }

    // One batch attach (spec/18 section 6) of `nodes` detached nodes beneath a
    // root. "parents_first" lists each parent before its children;
    // "children_first" reverses that list. Setup builds the nodes, and the timed
    // run is one AttachMany.
    private static Case HierarchicalAttachManyCase(string order, int nodes, int chains)
    {
        var depth = nodes / chains;
        return new Case(
            $"hierarchical.attach_many/order={order}",
            new JsonObject { ["nodes"] = nodes, ["chains"] = chains, ["depth"] = depth, ["order"] = order },
            nodes,
            spin =>
            {
                var hub = new MessageHub();
                var root = new BenchNode(-1, "root", hub);
                var detached = new BenchNode[nodes];
                for (var key = 0; key < nodes; key++) detached[key] = new BenchNode(key, $"n{key}", hub);
                var items = (BenchNode[])detached.Clone();
                if (order != "parents_first") Array.Reverse(items);
                return new Round(
                    () =>
                    {
                        var result = root.AttachMany(
                            items,
                            static node => node.Model,
                            node => ChainParentKey(node.Model, depth) is int parentKey
                                ? BatchParentKey<int>.For(parentKey)
                                : BatchParentKey<int>.Root);
                        if (result.Added.Count != nodes || result.Rejections.Count != 0)
                        {
                            throw new InvalidOperationException(
                                $"the batch attach did not attach {nodes} nodes cleanly");
                        }
                        for (var index = 0; index < nodes; index++) Spin(spin);
                    },
                    () =>
                    {
                        foreach (var node in detached) node.Dispose();
                        root.Dispose();
                        hub.Dispose();
                    });
            });
    }

    // ── Composite, derived and RTS cases ─────────────────────────────────────

    /// <summary>
    /// A constructed composite "army" on a hub with one subscriber, and
    /// `children` constructed view-models with model i, each on its own hub.
    /// The composite cases time adding them in order, or making a seeded pick
    /// current.
    /// </summary>
    private sealed class Army
    {
        public Army(int children, bool addAll)
        {
            Hub = new MessageHub();
            Subscriptions = Subscribe(Hub, 1);
            Composite = CompositeVM<ComponentVM<int>>.Builder()
                .Name("army")
                .Services(Hub, NullDispatcher.Instance)
                .Children(static () => [])
                .Build();
            Composite.Construct();
            ChildHubs = new MessageHub[children];
            Members = new ComponentVM<int>[children];
            for (var index = 0; index < children; index++)
            {
                ChildHubs[index] = new MessageHub();
                Members[index] = Component($"child{index}", ChildHubs[index], index);
                Members[index].Construct();
            }
            if (addAll)
            {
                foreach (var child in Members) Composite.Add(child);
            }
        }

        public MessageHub Hub { get; }
        public IDisposable[] Subscriptions { get; }
        public CompositeVM<ComponentVM<int>> Composite { get; }
        public MessageHub[] ChildHubs { get; }
        public ComponentVM<int>[] Members { get; }

        // Disposes the composite, then the children (a second dispose is a
        // no-op), their hubs, the subscription and the hub.
        public void Teardown()
        {
            Composite.Dispose();
            foreach (var child in Members) child.Dispose();
            foreach (var childHub in ChildHubs) childHub.Dispose();
            Release(Subscriptions, Hub);
        }
    }

    // Adds `children` constructed view-models, in order, to a constructed
    // composite. The size is not scaled by --quick.
    private static Case CompositeAddCase(int children) => new(
        $"composite.add/children={children}",
        new JsonObject { ["children"] = children, ["subscribers"] = 1 },
        children,
        spin =>
        {
            var army = new Army(children, addAll: false);
            return new Round(
                () =>
                {
                    foreach (var child in army.Members)
                    {
                        army.Composite.Add(child);
                        Spin(spin);
                    }
                },
                army.Teardown);
        });

    // Makes `selections` seeded picks of the composite's members current.
    private static Case CompositeSetCurrentCase(int children, int selections, long seed) => new(
        $"composite.set_current/children={children}",
        new JsonObject { ["children"] = children, ["selections"] = selections, ["subscribers"] = 1 },
        selections,
        spin =>
        {
            var army = new Army(children, addAll: true);
            var next = Lcg(seed);
            var picks = new ComponentVM<int>[selections];
            for (var index = 0; index < selections; index++)
            {
                picks[index] = army.Members[(int)(next() % (uint)children)];
            }
            return new Round(
                () =>
                {
                    foreach (var pick in picks)
                    {
                        army.Composite.Current = pick;
                        Spin(spin);
                    }
                },
                army.Teardown);
        });

    /// <summary>
    /// A diamond: B and C derive from A, and D from B and C. Each write to A
    /// reaches D through both B and C.
    /// </summary>
    private sealed class Diamond : IDisposable
    {
        public Diamond(Func<long, long, long> combine)
        {
            A = new BehaviorSubject<long>(0);
            B = DerivedProperty.From(A, static x => x * 2);
            C = DerivedProperty.From(A, static x => x + 1);
            D = DerivedProperty.From(B.ValueChanged.StartWith(B.Value), C.ValueChanged.StartWith(C.Value), combine);
        }

        public BehaviorSubject<long> A { get; }
        public DerivedProperty<long> B { get; }
        public DerivedProperty<long> C { get; }
        public DerivedProperty<long> D { get; }

        public void Dispose()
        {
            D.Dispose();
            B.Dispose();
            C.Dispose();
        }
    }

    // Writes 1 … updates to the diamond's source A.
    private static Case DerivedDiamondCase(int updates) => new(
        "derived.diamond",
        new JsonObject { ["updates"] = updates },
        updates,
        spin =>
        {
            var diamond = new Diamond(static (b, c) => b + c);
            return new Round(
                () =>
                {
                    for (var value = 1L; value <= updates; value++)
                    {
                        diamond.A.OnNext(value);
                        Spin(spin);
                    }
                },
                diamond.Dispose);
        });

    // How often D is evaluated per write to A: 1 when the diamond is glitch-free.
    // The harness reports it and never gates on it.
    private static double DiamondEvaluationsPerUpdate(int updates)
    {
        var evaluations = 0;
        var diamond = new Diamond((b, c) =>
        {
            evaluations++;
            return b + c;
        });
        evaluations = 0;
        for (var value = 1L; value <= updates; value++) diamond.A.OnNext(value);
        var perUpdate = (double)evaluations / updates;
        diamond.Dispose();
        return perUpdate;
    }

    // The RTS world. Rows are value records, so a view-model compares an
    // assigned row by value and an unchanged row publishes nothing.
    private const int RtsStructures = 60;
    private const int RtsProducing = 10;

    private readonly record struct Unit(int X, int Y, byte Facing, ushort Hp);

    private readonly record struct Structure(int X, int Y, ushort Hp, ushort Progress);

    private readonly record struct Player(int Credits, int Power);

    private sealed class RtsWorld
    {
        public RtsWorld(int units)
        {
            Units = new Unit[units];
            for (var index = 0; index < units; index++)
            {
                Units[index] = new Unit(index % 128 * 32, index / 128 * 32, 0, 500);
            }
            Structures = new Structure[RtsStructures];
            for (var index = 0; index < RtsStructures; index++) Structures[index] = new Structure(index * 64, 0, 1000, 0);
            Player = new Player(5000, 100);
        }

        public Unit[] Units { get; }
        public Structure[] Structures { get; }
        public Player Player { get; set; }
    }

    private static Unit RtsStepUnit(Unit unit, int index, int tick)
    {
        var delta = (index + tick) % 2 == 0 ? 1 : -1;
        return new Unit(
            unit.X + delta,
            unit.Y - delta,
            (byte)((unit.Facing + 1) & 31),
            (index + tick) % 10 == 0 ? (ushort)(unit.Hp - 1) : unit.Hp);
    }

    private static Structure RtsStepStructure(Structure structure) =>
        structure with { Progress = (ushort)(structure.Progress + 1) };

    private static Player RtsStepPlayer(Player player) => player with { Credits = player.Credits + 7 };

    // One simulation tick: every unit moves and turns, one in ten loses a hit
    // point, structures 0 to 9 advance, and the player earns 7 credits.
    private static void RtsStep(RtsWorld world, int tick)
    {
        var units = world.Units;
        for (var index = 0; index < units.Length; index++) units[index] = RtsStepUnit(units[index], index, tick);
        var structures = world.Structures;
        for (var index = 0; index < RtsProducing; index++) structures[index] = RtsStepStructure(structures[index]);
        world.Player = RtsStepPlayer(world.Player);
    }

    /// <summary>The renderer's sprite list: unit rows, structure rows and the credits.</summary>
    private sealed class RtsView(RtsWorld world)
    {
        public Unit[] Units { get; } = (Unit[])world.Units.Clone();
        public Structure[] Structures { get; } = (Structure[])world.Structures.Clone();
        public int Credits { get; set; } = world.Player.Credits;
    }

    private static JsonObject RtsParams(int units, int ticks) =>
        new() { ["units"] = units, ["structures"] = RtsStructures, ["ticks"] = ticks };

    // Control without VMx: step, then copy the changed rows into the view buffer.
    private static Case RtsPlainCopyCase(int units, int ticks) => new(
        $"rts.plain_copy/units={units}",
        RtsParams(units, ticks),
        ticks,
        spin =>
        {
            var world = new RtsWorld(units);
            var view = new RtsView(world);
            return new Round(
                () =>
                {
                    for (var tick = 1; tick <= ticks; tick++)
                    {
                        RtsStep(world, tick);
                        world.Units.AsSpan().CopyTo(view.Units);
                        world.Structures.AsSpan(0, RtsProducing).CopyTo(view.Structures);
                        view.Credits = world.Player.Credits;
                        Spin(spin);
                    }
                },
                static () => { });
        });

    private enum RowKind
    {
        Unit,
        Structure,
        Player,
    }

    /// <summary>Which view buffer row a view-model's model goes to.</summary>
    private readonly record struct Row(RowKind Kind, int Index);

    // One ComponentVM per visible row on one hub. A hub subscriber copies each
    // changed model into the view buffer; equal rows publish nothing. With every
    // row visible this is design (a), with the first rows only design (b). Each
    // tick steps the whole world.
    private static Case RtsViewModelCase(
        string family, int units, int ticks, int visibleUnits, int visibleStructures)
    {
        var unitViewModels = Math.Min(units, visibleUnits);
        var parameters = RtsParams(units, ticks);
        parameters["view_models"] = unitViewModels + visibleStructures + 1;
        return new Case(
            $"rts.{family}/units={units}",
            parameters,
            ticks,
            spin =>
            {
                var world = new RtsWorld(units);
                var view = new RtsView(world);
                var hub = new MessageHub();
                var unitVms = new ComponentVM<Unit>[unitViewModels];
                for (var index = 0; index < unitViewModels; index++)
                {
                    unitVms[index] = Component($"unit{index}", hub, world.Units[index]);
                }
                var structureVms = new ComponentVM<Structure>[visibleStructures];
                for (var index = 0; index < visibleStructures; index++)
                {
                    structureVms[index] = Component($"structure{index}", hub, world.Structures[index]);
                }
                var playerVm = Component("player", hub, world.Player);
                var rows = new Dictionary<object, Row>(ReferenceEqualityComparer.Instance);
                for (var index = 0; index < unitVms.Length; index++) rows[unitVms[index]] = new Row(RowKind.Unit, index);
                for (var index = 0; index < structureVms.Length; index++)
                {
                    rows[structureVms[index]] = new Row(RowKind.Structure, index);
                }
                rows[playerVm] = new Row(RowKind.Player, 0);
                foreach (var vm in unitVms) vm.Construct();
                foreach (var vm in structureVms) vm.Construct();
                playerVm.Construct();
                var subscription = hub.Messages.Subscribe(message =>
                {
                    if (message is not IPropertyChangedMessage<object> { PropertyName: "Model" } changed) return;
                    if (!rows.TryGetValue(changed.SenderObject, out var row)) return;
                    switch (row.Kind)
                    {
                        case RowKind.Unit: view.Units[row.Index] = unitVms[row.Index].Model; break;
                        case RowKind.Structure: view.Structures[row.Index] = structureVms[row.Index].Model; break;
                        default: view.Credits = playerVm.Model.Credits; break;
                    }
                });
                return new Round(
                    () =>
                    {
                        for (var tick = 1; tick <= ticks; tick++)
                        {
                            RtsStep(world, tick);
                            for (var index = 0; index < unitVms.Length; index++)
                            {
                                unitVms[index].Model = world.Units[index];
                            }
                            for (var index = 0; index < structureVms.Length; index++)
                            {
                                structureVms[index].Model = world.Structures[index];
                            }
                            playerVm.Model = world.Player;
                            Spin(spin);
                        }
                    },
                    () =>
                    {
                        subscription.Dispose();
                        foreach (var vm in unitVms) vm.Dispose();
                        foreach (var vm in structureVms) vm.Dispose();
                        playerVm.Dispose();
                        hub.Dispose();
                    });
            });
    }

    private static readonly PropertyChangedMessage<object> TickMessage =
        PropertyChangedMessage<object>.Create(new object(), "world", "tick");

    // Design (c): one pass steps the world and records the changed rows in a
    // plain change set, one hub message tells the subscriber to apply it, and
    // only the credits have a view-model, on its own hub.
    private static Case RtsStoreChangeSetCase(int units, int ticks) => new(
        $"rts.store_change_set/units={units}",
        RtsParams(units, ticks),
        ticks,
        spin =>
        {
            var world = new RtsWorld(units);
            var view = new RtsView(world);
            var unitChanges = new List<(int Index, Unit Row)>(units);
            var structureChanges = new List<(int Index, Structure Row)>(RtsProducing);
            var hub = new MessageHub();
            var subscription = hub.Messages.Subscribe(message =>
            {
                if (message is not IPropertyChangedMessage<object> { PropertyName: "tick" }) return;
                foreach (var (index, row) in unitChanges) view.Units[index] = row;
                foreach (var (index, row) in structureChanges) view.Structures[index] = row;
            });
            var creditsHub = new MessageHub();
            var credits = Component("credits", creditsHub, world.Player);
            credits.Construct();
            return new Round(
                () =>
                {
                    var unitRows = world.Units;
                    var structures = world.Structures;
                    for (var tick = 1; tick <= ticks; tick++)
                    {
                        unitChanges.Clear();
                        structureChanges.Clear();
                        for (var index = 0; index < unitRows.Length; index++)
                        {
                            var row = RtsStepUnit(unitRows[index], index, tick);
                            unitRows[index] = row;
                            unitChanges.Add((index, row));
                        }
                        for (var index = 0; index < RtsProducing; index++)
                        {
                            var row = RtsStepStructure(structures[index]);
                            structures[index] = row;
                            structureChanges.Add((index, row));
                        }
                        world.Player = RtsStepPlayer(world.Player);
                        hub.Send(TickMessage);
                        credits.Model = world.Player;
                        Spin(spin);
                    }
                },
                () =>
                {
                    subscription.Dispose();
                    credits.Dispose();
                    creditsHub.Dispose();
                    hub.Dispose();
                });
        });

    // ── Method ───────────────────────────────────────────────────────────────

    private static void CollectGarbage()
    {
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();
    }

    // One sample: the round's elapsed time divided by its operation count, in
    // nanoseconds per operation. Setup and teardown run outside the clock.
    private static double Measure(Case entry, long spin)
    {
        var round = entry.Prepare(spin);
        CollectGarbage();
        var start = Stopwatch.GetTimestamp();
        round.Run();
        var elapsed = Stopwatch.GetTimestamp() - start;
        round.Teardown();
        return elapsed * NanosecondsPerTick / entry.Ops;
    }

    private static (double Median, double Mad, double RelMad, double Min, double Max) Stats(List<double> samples)
    {
        static double Middle(List<double> values)
        {
            var half = values.Count / 2;
            return values.Count % 2 == 1 ? values[half] : (values[half - 1] + values[half]) / 2;
        }
        var sorted = samples.Order().ToList();
        var median = Middle(sorted);
        var mad = Middle(sorted.Select(value => Math.Abs(value - median)).Order().ToList());
        return (median, mad, median == 0 ? 0 : mad / median, sorted[0], sorted[^1]);
    }

    private static JsonObject CaseReport(Case entry)
    {
        var (median, mad, relMad, min, max) = Stats(entry.Samples);
        return new JsonObject
        {
            ["id"] = entry.Id,
            ["unit"] = "ns/op",
            ["params"] = entry.Params,
            ["ops"] = entry.Ops,
            ["median"] = median,
            ["mad"] = mad,
            ["rel_mad"] = relMad,
            ["min"] = min,
            ["max"] = max,
            ["samples"] = new JsonArray(entry.Samples.Select(value => (JsonNode?)value).ToArray()),
        };
    }

    // ── Probe ────────────────────────────────────────────────────────────────

    // Bounded memory and queue depth over repeated construct/dispose cycles.
    private static JsonObject LifecycleMemoryProbe(int batches, int cyclesPerBatch)
    {
        var hub = new MessageHub();
        var delivered = 0L;
        var subscription = hub.Messages.Subscribe(_ => delivered++);
        var retained = new List<long> { GC.GetTotalMemory(forceFullCollection: true) };
        var maxQueueDepth = 0L;
        for (var batch = 0; batch < batches; batch++)
        {
            for (var cycle = 0; cycle < cyclesPerBatch; cycle++)
            {
                var vm = ComponentVM<int>.Builder()
                    .Name("probe")
                    .Services(hub, NullDispatcher.Instance)
                    .Model(cycle)
                    .Build();
                vm.Construct();
                vm.Dispose();
            }
            var before = delivered;
            hub.Send(Message);
            maxQueueDepth = Math.Max(maxQueueDepth, 1 - (delivered - before));
            retained.Add(GC.GetTotalMemory(forceFullCollection: true));
        }
        subscription.Dispose();
        hub.Dispose();
        // The first batch is warm-up (JIT and runtime caches); growth is measured
        // across the remaining batches, where a per-cycle leak would accumulate.
        var growth = retained[^1] - retained[1];
        const long Limit = 4 * 1024 * 1024;
        return new JsonObject
        {
            ["cycles"] = batches * cyclesPerBatch,
            ["warmup_batches"] = 1,
            ["retained_bytes_samples"] = new JsonArray(retained.Select(value => (JsonNode?)value).ToArray()),
            ["retained_growth_bytes"] = growth,
            ["retained_growth_limit_bytes"] = Limit,
            ["bounded"] = growth < Limit && maxQueueDepth == 0,
            ["max_queue_depth"] = maxQueueDepth,
        };
    }

    // ── Environment ──────────────────────────────────────────────────────────

    private static string? RunProcess(string directory, string file, params string[] arguments)
    {
        try
        {
            var info = new ProcessStartInfo(file)
            {
                WorkingDirectory = directory,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                UseShellExecute = false,
            };
            foreach (var argument in arguments) info.ArgumentList.Add(argument);
            using var process = Process.Start(info);
            if (process is null) return null;
            var errors = process.StandardError.ReadToEndAsync();
            var output = process.StandardOutput.ReadToEnd();
            process.WaitForExit();
            errors.Wait();
            return process.ExitCode == 0 ? output.Trim() : null;
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return null;
        }
    }

    // The repository root, found from the harness's own directory so the report
    // does not depend on the working directory.
    private static string RepositoryRoot()
    {
        var root = RunProcess(AppContext.BaseDirectory, "git", "rev-parse", "--show-toplevel");
        if (root is not null) return root;
        for (var directory = new DirectoryInfo(AppContext.BaseDirectory); directory is not null;
             directory = directory.Parent)
        {
            if (File.Exists(Path.Combine(directory.FullName, LibraryProject))) return directory.FullName;
        }
        return Directory.GetCurrentDirectory();
    }

    private const string LibraryProject = "langs/csharp/src/VMx/VMx.csproj";

    private static string PackageVersion(string root)
    {
        try
        {
            var match = Regex.Match(
                File.ReadAllText(Path.Combine(root, LibraryProject)), "<Version>([^<]+)</Version>");
            if (match.Success) return match.Groups[1].Value.Trim();
        }
        catch (IOException)
        {
        }
        return "unknown";
    }

    // "Debug" when the VMx assembly was built without JIT optimization.
    private static string LibraryConfiguration() =>
        typeof(MessageHub).Assembly.GetCustomAttribute<DebuggableAttribute>()?.IsJITOptimizerDisabled == true
            ? "Debug"
            : "Release";

    private static string Platform() =>
        OperatingSystem.IsLinux() ? "linux"
        : OperatingSystem.IsMacOS() ? "darwin"
        : OperatingSystem.IsWindows() ? "win32"
        : OperatingSystem.IsFreeBSD() ? "freebsd"
        : "unknown";

    private static string CpuModel()
    {
        try
        {
            var line = File.ReadLines("/proc/cpuinfo").FirstOrDefault(
                text => text.StartsWith("model name", StringComparison.Ordinal));
            var split = line?.IndexOf(':') ?? -1;
            if (split >= 0) return line![(split + 1)..].Trim();
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
        }
        // macOS has no /proc/cpuinfo.
        var brand = OperatingSystem.IsMacOS() ? RunProcess(".", "sysctl", "-n", "machdep.cpu.brand_string") : null;
        if (!string.IsNullOrEmpty(brand)) return brand;
        return Environment.GetEnvironmentVariable("PROCESSOR_IDENTIFIER") ?? "unknown";
    }
}
