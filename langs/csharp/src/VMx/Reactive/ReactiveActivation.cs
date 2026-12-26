using VMx.Components;
using VMx.Internal;
using VMx.Messages;

namespace VMx.Reactive;

/// <summary>
/// Activation (R4): the steps of R4.1, idempotence and the disposal window
/// (R4.3), and the cascade over registered members, materialized container
/// children and the forwarding decorators that follow a view-model (R3.8, R4.1
/// step 2).
/// </summary>
/// <remarks>
/// The cascade uses an explicit stack, so neither a composite nesting nor a
/// hierarchical subtree is bounded by the call stack (ADR-0247 D3). Step 1,
/// the shadowing check, is TypeScript only (R3.12). Activation runs no user
/// code other than the baselines, and a baseline failure is an error node, so
/// no usage error of a member or a child is collected (R4.1 step 2).
/// </remarks>
internal static class ReactiveActivation
{
    /// <summary>
    /// Activates <paramref name="vm"/>: its ownership identity, then, for a
    /// forwarding decorator, the decorator itself (R3.8). On an identity that
    /// is activated already it activates the decorators that joined it since,
    /// so every trigger that reaches the identity activates them.
    /// </summary>
    internal static void Activate(IComponentVM vm)
    {
        if (vm.GetOwnershipIdentity() is IReactiveHost identity) ActivateHost(identity);
        if (DecoratorHost(vm) is { } decorator) ActivateHost(decorator);
    }

    /// <summary>
    /// Trigger (f) (R4.2): activates the view-model that a hub helper names as
    /// the <paramref name="sender"/>, the canonical ownership identity of a
    /// forwarding decorator (spec/03 §7). A sender that is no VMx view-model
    /// activates nothing. As trigger (b), it is not refused inside a frame.
    /// </summary>
    internal static void ActivateSender(object sender)
    {
        if (SenderIdentity.Of(sender) is IComponentVM vm) Activate(vm);
    }

    /// <summary>Activates <paramref name="host"/> and its cascade, unless there is nothing to activate.</summary>
    internal static void ActivateHost(IReactiveHost host)
    {
        var needed = (!host.IsActivated && !host.DisposalStarted) || host.Registry is { HasPendingDecorators: true };
        if (needed) ReactiveGraph.RunActivation(host, ActivateTree);
    }

    /// <summary>
    /// Adds the hosts of <paramref name="child"/>, a container child or a member, to a
    /// cascade: its ownership identity, then the child itself when it is a
    /// forwarding decorator with registrations (R3.8).
    /// </summary>
    internal static void AddTargets(IComponentVM child, List<IReactiveHost> cascade)
    {
        if (child.GetOwnershipIdentity() is IReactiveHost identity) cascade.Add(identity);
        if (DecoratorHost(child) is { } decorator) cascade.Add(decorator);
    }

    /// <summary>The host of <paramref name="vm"/>: itself, or that of a forwarding decorator that registered (R3.8); otherwise null.</summary>
    internal static IReactiveHost? HostOf(IComponentVM vm) => vm as IReactiveHost ?? DecoratorHost(vm);

    /// <summary>The host of a forwarding decorator that registered, or null (R3.8).</summary>
    private static IReactiveHost? DecoratorHost(IComponentVM vm) => (vm as IComponentVMInternals)?.DecoratorHost;

    /// <summary>
    /// R4.3: a computed registered on an activated host becomes memoized and
    /// announced, and takes its silent baseline at once.
    /// </summary>
    internal static void ActivateLate(DerivedNode node)
    {
        node.EagerPublished = true;
        ReactiveGraph.RunActivation(node, ReactiveGraph.Baseline);
    }

    /// <summary>
    /// Activates <paramref name="root"/> and its cascade depth-first, each host
    /// after the hosts of its cascade (R4.1 step 2). A host that is activated
    /// already, or whose disposal started, is skipped with its cascade; only
    /// the decorators that joined an activated host since are activated.
    /// </summary>
    private static void ActivateTree(IReactiveHost root)
    {
        if (Begin(root) is not { } level) return;
        var stack = new Stack<Level>();
        stack.Push(level);
        while (stack.Count > 0)
        {
            var top = stack.Peek();
            if (top.Next < top.Cascade.Count)
            {
                if (Begin(top.Cascade[top.Next++]) is { } nested) stack.Push(nested);
                continue;
            }
            stack.Pop();
            // Step 3: the baselines in index order, each in its own evaluation
            // frame. One that an earlier baseline brought up to date is not
            // evaluated again; a failing one leaves an error node with no
            // report and no announcement (R16.3).
            foreach (var node in top.Computeds) ReactiveGraph.Baseline(node);
            // Step 4. A failing select is reported and does not stop the activation (R16.5).
            if (top.Host is not { } activated) continue;
            activated.StartAliveReactions();
            // Step 5: the development probe runs on a later task.
            ReactiveDiagnostics.NoteActivation(activated);
        }
    }

    /// <summary>
    /// Marks <paramref name="host"/> activated and returns its level: its
    /// computeds, which take their baselines after its cascade. A host that
    /// is activated already returns only the decorators that joined it since,
    /// also when a cascade reaches it (R3.8, R4.3); each refuses once the
    /// disposal of its identity started. Null when there is nothing to
    /// activate or the host's disposal started (R4.3).
    /// </summary>
    private static Level? Begin(IReactiveHost host)
    {
        if (!host.TryMarkActivated())
        {
            if (host.Registry is not { HasPendingDecorators: true } registry) return null;
            var decorators = new List<IReactiveHost>();
            registry.TakeDecorators(decorators);
            return decorators.Count == 0 ? null : new Level(host: null, Array.Empty<DerivedNode>(), decorators);
        }
        var computeds = host.Registry?.Computeds() ?? Array.Empty<DerivedNode>();
        // From here a read of these computeds is memoized, also from the
        // cascade or from an earlier baseline (R3.9).
        foreach (var node in computeds) node.EagerPublished = true;
        var cascade = new List<IReactiveHost>();
        host.AddCascade(cascade);
        return new Level(host, computeds, cascade);
    }

    /// <summary>One host being activated: its computeds and the rest of its cascade. The host is null when it was activated before.</summary>
    private sealed class Level(IReactiveHost? host, DerivedNode[] computeds, List<IReactiveHost> cascade)
    {
        internal IReactiveHost? Host { get; } = host;

        internal DerivedNode[] Computeds { get; } = computeds;

        internal List<IReactiveHost> Cascade { get; } = cascade;

        internal int Next { get; set; }
    }
}

/// <summary>
/// The stream of a hub helper that names <paramref name="sender"/>: each
/// subscription first activates that sender (R4.2 f). The activation runs
/// before the subscription enters Rx, whose current-thread scheduler would
/// otherwise queue the work of a baseline that uses Rx itself.
/// </summary>
internal sealed class ActivatingObservable<T>(object sender, IObservable<T> source) : IObservable<T>
{
    public IDisposable Subscribe(IObserver<T> observer)
    {
        ThrowHelper.ThrowIfNull(observer, nameof(observer));
        ReactiveActivation.ActivateSender(sender);
        return source.Subscribe(observer);
    }
}
